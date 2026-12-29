//! The Caius daemon: owns all state and execution (ARC-01). Every interface is a client.
#![forbid(unsafe_code)]

mod admin;
mod client;
mod local;
mod remote;
mod routines;

use anyhow::{Context, Result, bail};
use caius_agent::Engine;
use caius_config::Paths;
pub use caius_protocol::EndpointInfo;
use caius_protocol::ServerMsg;
use caius_provider::{ModelProvider, ProviderError};
use caius_store::Store;
use caius_types::{Id, secret};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

pub struct Daemon {
    pub engine: Arc<Engine>,
    pub stop: CancellationToken,
    pub(crate) remote: Mutex<Option<caius_remote::RemoteEndpoint>>,
    pub(crate) invites: Mutex<HashMap<Id, remote::Pending>>,
    /// Open connections by device key, closed on revoke (REM-06).
    pub(crate) conns: Mutex<HashMap<String, Vec<caius_remote::RemoteConnection>>>,
    /// Messages for every local client.
    pub(crate) notify: broadcast::Sender<ServerMsg>,
    /// Set once the local socket listens.
    pub(crate) port: std::sync::OnceLock<u16>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Builds providers from the current config, so edits apply to the next run.
fn provider_factory(paths: Paths) -> caius_agent::ProviderFactory {
    provider_factory_with_keys(paths, None)
}

/// Resolves a secret reference without exposing it in configuration or logs.
pub type SecretResolver = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Build providers without reading secrets from the OS keychain. The Android
/// bridge supplies decrypted Keystore values here and stores no key in config.
pub fn provider_factory_with_keys(paths: Paths, keys: Option<SecretResolver>) -> caius_agent::ProviderFactory {
    Arc::new(move |name: &str| {
        let bad = |e: String| ProviderError::Config(e);
        let cfg = caius_config::load(&paths, None).map_err(|e| bad(e.to_string()))?.config;
        let p = cfg
            .providers
            .get(name)
            .ok_or_else(|| bad(format!("no provider called `{name}`; see `caius provider list`")))?;
        let key = match p.api_key_ref.as_deref() {
            Some(reference) => match keys.as_ref().and_then(|get| get(reference)) {
                Some(key) => Some(key),
                None => Some(caius_config::resolve_secret(reference).map_err(|e| bad(e.to_string()))?),
            },
            None => None,
        };
        Ok(Arc::new(caius_provider::build(name, p, key)?) as Arc<dyn ModelProvider>)
    })
}

impl Daemon {
    pub fn new(
        paths: Paths,
        providers: Option<caius_agent::ProviderFactory>,
        helper: Option<PathBuf>,
    ) -> Result<Arc<Daemon>> {
        paths.ensure()?;
        let store = Store::open(&paths.db(), &paths.blobs())?;
        let n = store.recover()?;
        if n > 0 {
            tracing::info!("{n} runs were cut off by the last shutdown and are marked interrupted");
        }
        let factory = providers.unwrap_or_else(|| provider_factory(paths.clone()));
        Ok(Arc::new(Daemon {
            engine: Engine::new(store, paths, factory, helper),
            stop: CancellationToken::new(),
            remote: Mutex::default(),
            invites: Mutex::default(),
            conns: Mutex::default(),
            notify: broadcast::channel(64).0,
            port: std::sync::OnceLock::new(),
        }))
    }

    /// Where a browser returns after signing in to an app. Only this computer can open it.
    pub(crate) fn callback_url(&self) -> Option<String> {
        self.port.get().map(|p| format!("http://127.0.0.1:{p}{}", local::CALLBACK))
    }

    /// Serve until `stop` is cancelled.
    pub async fn serve(self: &Arc<Self>) -> Result<()> {
        let paths = self.engine.paths.clone();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.context("cannot listen on 127.0.0.1")?;
        let token: [u8; 32] = rand::random();
        let info = EndpointInfo {
            port: listener.local_addr()?.port(),
            token: blake3_hex(&token),
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").into(),
        };
        caius_config::write_private(&paths.endpoint_file(), &serde_json::to_vec(&info)?)?;
        let _ = self.port.set(info.port);
        tracing::info!("listening on 127.0.0.1:{}", info.port);

        let cfg = self.engine.config(None)?.config;
        if cfg.remote.enabled {
            // Remote trouble must not stop local work.
            if let Err(e) = self.start_remote(&cfg.remote.relay).await {
                tracing::error!("remote access is off: {e:#}");
            }
        }
        tokio::spawn(routines::ticker(self.clone()));
        let r = local::serve(self.clone(), listener, info).await;
        self.engine.shutdown().await;
        let ep = lock(&self.remote).take();
        if let Some(ep) = ep {
            ep.close().await;
        }
        let _ = std::fs::remove_file(paths.endpoint_file());
        r
    }
}

fn blake3_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Log writer that hides keys and tokens (LOG-02).
struct Redacting<W>(W);
impl<W: Write> Write for Redacting<W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.write_all(secret::redact(&String::from_utf8_lossy(b)).as_bytes())?;
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

/// Run the daemon in this process until it is told to stop.
pub fn run() -> Result<()> {
    let paths = Paths::detect()?;
    paths.ensure()?;
    // ARC-03: one daemon per user. The lock disappears with the process, so crashes leave nothing stale.
    let lock_file =
        std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(paths.data.join("daemon.lock"))?;
    if lock_file.try_lock().is_err() {
        bail!("a Caius daemon is already running for this user");
    }
    let logs = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("caiusd")
        .filename_suffix("log")
        .max_log_files(7)
        .build(&paths.logs)?;
    let filter = tracing_subscriber::EnvFilter::try_from_env("CAIUS_LOG")
        .unwrap_or_else(|_| "warn,caiusd=info,caius_agent=info".into());
    let logs = Mutex::new(Redacting(logs));
    tracing_subscriber::fmt().json().with_env_filter(filter).with_writer(logs).init();

    let helper = caius_sandbox::protection().filesystem.then(std::env::current_exe).transpose()?;
    // One worker is enough for a chat and a few tools; each extra thread costs memory.
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build()?;
    rt.block_on(async {
        let d = Daemon::new(paths, None, helper)?;
        let stop = d.stop.clone();
        tokio::spawn(async move {
            shutdown_signal().await;
            stop.cancel();
        });
        d.serve().await
    })
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let Ok(mut t) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) else { return };
        tokio::select! { _ = t.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_hide_keys() {
        let mut w = Redacting(Vec::new());
        w.write_all(b"calling with Authorization: Bearer abcdef0123456789abcdef and sk-abcdefghijklmnopqrstu").unwrap();
        let s = String::from_utf8(w.0).unwrap();
        assert!(!s.contains("abcdef") && s.contains("redacted"), "{s}");
    }
}
