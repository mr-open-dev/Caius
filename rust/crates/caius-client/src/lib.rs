//! Connection to a daemon: local WebSocket or remote iroh stream, same messages.
//! Shared by the terminal and desktop apps.
#![forbid(unsafe_code)]

use anyhow::{Context, Result, anyhow, bail};
use caius_config::Paths;
use caius_protocol::{ClientMsg, EndpointInfo, Envelope, ServerMsg};
use futures::{SinkExt, StreamExt};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

type Waiting = Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value, String>>>>>;

#[derive(Clone)]
pub struct Client {
    out: mpsc::Sender<String>,
    waiting: Waiting,
}

/// Everything that is not a reply. The channel closes when the connection drops.
pub type Events = mpsc::UnboundedReceiver<ServerMsg>;

fn route(raw: &str, waiting: &Waiting, ev: &mpsc::UnboundedSender<ServerMsg>) {
    let Ok(e) = serde_json::from_str::<Envelope<ServerMsg>>(raw) else { return };
    let mut w = waiting.lock().unwrap_or_else(|e| e.into_inner());
    match e.body {
        ServerMsg::Reply { to, data } => {
            if let Some(tx) = w.remove(&to) {
                let _ = tx.send(Ok(data));
            }
        }
        ServerMsg::Fail { to, message, .. } => {
            if let Some(tx) = w.remove(&to) {
                let _ = tx.send(Err(message));
            }
        }
        m => {
            let _ = ev.send(m);
        }
    }
}

impl Client {
    pub async fn ask(&self, m: ClientMsg) -> Result<Value> {
        let e = Envelope::new(m);
        let (tx, rx) = oneshot::channel();
        self.waiting.lock().unwrap_or_else(|e| e.into_inner()).insert(e.id.clone(), tx);
        self.out.send(serde_json::to_string(&e)?).await.map_err(|_| anyhow!("the connection to Caius closed"))?;
        rx.await.map_err(|_| anyhow!("the connection to Caius closed"))?.map_err(|m| anyhow!(m))
    }

    async fn dial(i: &EndpointInfo) -> Result<(Client, Events)> {
        let mut r = format!("ws://127.0.0.1:{}/ws", i.port).into_client_request()?;
        r.headers_mut().insert("authorization", format!("Bearer {}", i.token).parse()?);
        let (ws, _) = tokio_tungstenite::connect_async(r).await?;
        let (mut tx, mut rx) = ws.split();
        let (out, mut out_rx) = mpsc::channel::<String>(64);
        let (ev_tx, ev) = mpsc::unbounded_channel();
        let waiting = Waiting::default();
        let w = waiting.clone();
        tokio::spawn(async move {
            while let Some(m) = out_rx.recv().await {
                if tx.send(Message::Text(m.into())).await.is_err() {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            while let Some(Ok(m)) = rx.next().await {
                if let Message::Text(t) = m {
                    route(&t, &w, &ev_tx);
                }
            }
            w.lock().unwrap_or_else(|e| e.into_inner()).clear();
        });
        Ok((Client { out, waiting }, ev))
    }

    /// Connect to the local daemon, starting it if needed (ARC-07).
    /// Every program using this must run the daemon when called with `serve`.
    pub async fn local(paths: &Paths, autostart: bool) -> Result<(Client, Events)> {
        let info =
            || -> Option<EndpointInfo> { serde_json::from_slice(&std::fs::read(paths.endpoint_file()).ok()?).ok() };
        if let Some(i) = info()
            && let Ok(c) = Self::dial(&i).await
        {
            return Ok(c);
        }
        if !autostart {
            bail!("the Caius daemon is not running");
        }
        paths.ensure()?;
        let mut cmd = std::process::Command::new(std::env::current_exe()?);
        // glibc keeps one heap per thread by default; two are plenty and hold less memory.
        cmd.arg("serve")
            .env("MALLOC_ARENA_MAX", "2")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::fs::File::create(paths.logs.join("start.log"))?);
        // Its own process group, so Ctrl-C in this terminal does not stop running tasks (ARC-02).
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.spawn().context("cannot start the daemon")?;
        // Poll often: the daemon usually answers within tens of milliseconds, and a long pause here
        // is paid on every cold start. The total wait is still about ten seconds.
        for _ in 0..2000 {
            tokio::time::sleep(Duration::from_millis(5)).await;
            if let Some(i) = info()
                && let Ok(c) = Self::dial(&i).await
            {
                return Ok(c);
            }
            if let Some(s) = child.try_wait()?
                && !s.success()
            {
                bail!(
                    "the daemon stopped at start: {}",
                    std::fs::read_to_string(paths.logs.join("start.log")).unwrap_or_default().trim()
                );
            }
        }
        bail!("the daemon did not start in time; see {}", paths.logs.display())
    }

    /// Connect to a paired computer using an already configured device endpoint.
    ///
    /// Android uses this entry point with its Keystore-backed key and private
    /// computer list. Keeping the transport here also means local and remote
    /// clients route replies and events through exactly the same code.
    pub async fn remote_with_endpoint(
        ep: caius_remote::RemoteEndpoint,
        addr: caius_remote::RemoteAddr,
    ) -> Result<(Client, Events, &'static str)> {
        let (conn, mut r, mut w) = caius_remote::connect(&ep, addr).await?;
        let kind = caius_remote::path_kind(&conn);
        let (out, mut out_rx) = mpsc::channel::<String>(64);
        let (ev_tx, ev) = mpsc::unbounded_channel();
        let waiting = Waiting::default();
        let wt = waiting.clone();
        tokio::spawn(async move {
            while let Some(m) = out_rx.recv().await {
                if w.write(m.as_bytes()).await.is_err() {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            // The endpoint and connection live as long as this task.
            let _keep = (ep, conn);
            while let Ok(Some(b)) = r.read().await {
                route(&String::from_utf8_lossy(&b), &wt, &ev_tx);
            }
            wt.lock().unwrap_or_else(|e| e.into_inner()).clear();
        });
        Ok((Client { out, waiting }, ev, kind))
    }

    /// Connect to a paired computer.
    pub async fn remote(paths: &Paths, name: &str) -> Result<(Client, Events, &'static str)> {
        let f = paths.data.join("computers.json");
        let all: HashMap<String, caius_remote::RemoteAddr> =
            std::fs::read(&f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let addr = all.get(name).cloned().with_context(|| {
            format!("no paired computer called `{name}`; pair with `caius remote pair <code> --name {name}`")
        })?;
        let ep = device_endpoint(paths).await?;
        Self::remote_with_endpoint(ep, addr).await
    }
}

async fn device_endpoint(paths: &Paths) -> Result<caius_remote::RemoteEndpoint> {
    let f = paths.data.join("device.key");
    let key: [u8; 32] = match std::fs::read(&f) {
        Ok(b) => b.try_into().map_err(|_| anyhow!("{} is damaged", f.display()))?,
        Err(_) => {
            let k = caius_remote::new_key();
            caius_config::write_private(&f, &k)?;
            k
        }
    };
    let relay = caius_config::load(paths, None)?.config.remote.relay;
    caius_remote::bind(&key, &relay).await
}

/// Pair this machine as a remote control for another one.
pub async fn pair(paths: &Paths, code: &str, name: &str, device: &str) -> Result<()> {
    paths.ensure()?;
    let inv = caius_remote::Invite::decode(code)?;
    let ep = device_endpoint(paths).await?;
    caius_remote::pair(&ep, &inv, device, |c| {
        println!("Check code: {c}\nCompare it with the computer, then confirm there.")
    })
    .await?;
    let f = paths.data.join("computers.json");
    let mut all: HashMap<String, caius_remote::RemoteAddr> =
        std::fs::read(&f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    all.insert(name.into(), inv.addr);
    caius_config::write_private(&f, &serde_json::to_vec_pretty(&all)?)?;
    ep.close().await;
    Ok(())
}
