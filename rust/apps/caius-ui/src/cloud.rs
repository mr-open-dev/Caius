//! What the web version keeps on its server (provider keys, the Composio sign-in) and what
//! Caius Link offers on this computer. A key of an online service never reaches this page.
use crate::*;
use caius_types::ToolSpec;
use caius_wire::{self as wire, Format, Model};
use serde::Deserialize;
use std::cell::Cell;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortSignal, Response};

/// Where Caius Link listens.
pub const LINK: &str = "http://127.0.0.1:20129";
/// Local servers people run: (port, name).
pub const LOCAL: [(u16, &str); 5] =
    [(11434, "Ollama"), (1234, "LM Studio"), (8080, "llama.cpp"), (1337, "Jan"), (20128, "OmniRoute")];

#[derive(Clone, PartialEq, Deserialize)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub format: Format,
    pub base: String,
    #[serde(default)]
    pub local: bool,
    #[serde(default)]
    pub tail: String,
    /// Only for servers on this computer, which the page calls itself.
    #[serde(default)]
    pub key: String,
    pub models: Vec<Model>,
}

#[derive(Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Composio {
    pub linked: bool,
    pub email: Option<String>,
    pub name: Option<String>,
}

/// One model that can be chosen.
#[derive(Clone, PartialEq)]
pub struct Choice {
    pub provider: String,
    pub of: String,
    pub model: Model,
}

#[derive(Clone, Copy)]
pub struct Cloud {
    /// `None` until the server has answered once.
    pub ready: RwSignal<Option<Result<(), String>>>,
    pub providers: RwSignal<Vec<Provider>>,
    pub composio: RwSignal<Composio>,
    /// Apps of the visitor's own Composio account, as Composio last reported them.
    pub apps: RwSignal<Vec<Value>>,
    /// The last answer of Caius Link. `None`: it does not run.
    pub link: RwSignal<Option<Value>>,
    tools: RwSignal<Option<Vec<ToolSpec>>>,
}

thread_local! {
    static HERE: Cell<Option<Cloud>> = const { Cell::new(None) };
}

/// The same signals for code that runs outside of a component.
pub fn here() -> Option<Cloud> {
    HERE.get()
}

/// The words of a failed request.
fn lost(_: JsValue) -> String {
    "The server could not be reached. Check your connection and try again.".into()
}

pub async fn fetch(
    url: &str,
    method: &str,
    headers: &[(&str, String)],
    body: Option<&str>,
    stop: Option<&AbortSignal>,
) -> Result<Response, JsValue> {
    let init = web_sys::RequestInit::new();
    init.set_method(method);
    let h = js_sys::Object::new();
    for (k, v) in headers {
        js_sys::Reflect::set(&h, &(*k).into(), &v.into())?;
    }
    init.set_headers(&h);
    if let Some(b) = body {
        init.set_body(&b.into());
    }
    init.set_signal(stop);
    if url.starts_with("http://127.0.0.1") {
        // Tells newer browsers that this request stays on the device.
        js_sys::Reflect::set(&init, &"targetAddressSpace".into(), &"loopback".into())?;
    }
    let w = web_sys::window().ok_or(JsValue::NULL)?;
    Ok(JsFuture::from(w.fetch_with_str_and_init(url, &init)).await?.unchecked_into())
}

pub async fn text(r: &Response) -> String {
    match r.text() {
        Ok(t) => JsFuture::from(t).await.ok().and_then(|t| t.as_string()).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

/// The desktop app: providers are kept by the Caius program on this computer. It stores keys,
/// lists models and adds providers; switching single models and removing providers come later.
async fn on_computer(path: &str, body: Option<Value>) -> Result<Value, String> {
    use caius_protocol::ClientMsg;
    use serde_json::json;
    let b = body.unwrap_or(Value::Null);
    let text = |k: &str| b[k].as_str().unwrap_or("").trim().to_string();
    match path {
        "me" => {
            let list = bridge::ask(ClientMsg::ProviderList).await?;
            let mut providers = vec![];
            for p in list["providers"].as_array().cloned().unwrap_or_default() {
                let name = p["name"].as_str().unwrap_or("").to_string();
                let base = p["base_url"].as_str().unwrap_or("").to_string();
                let kind = p["kind"].as_str().unwrap_or("");
                let ids: Vec<String> = bridge::ask(ClientMsg::ProviderModels { name: name.clone() })
                    .await
                    .ok()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                let models: Vec<Value> = ids
                    .iter()
                    .take(400)
                    .enumerate()
                    .map(|(i, id)| json!({"id": id, "context": 0, "thinks": false, "on": i < 3}))
                    .collect();
                let format = if kind == "anthropic" { "anthropic" } else { "openai_chat" };
                let local = p["cost"].as_str().unwrap_or("").starts_with("free");
                providers.push(json!({
                    "id": name, "name": name, "format": format, "base": base,
                    "local": local, "tail": "", "models": models,
                }));
            }
            Ok(json!({ "providers": providers }))
        }
        "ai/add" => {
            let key = text("key");
            let (format, base, typed) = if b["auto"] == true {
                let Some((n, f, base)) = wire::detect(&key) else {
                    return Err("This key does not say which company made it. Choose the provider yourself.".into());
                };
                let format = serde_json::to_value(f).unwrap_or(Value::Null);
                (format.as_str().unwrap_or("").to_string(), base.to_string(), n.to_string())
            } else {
                (b["format"].as_str().unwrap_or("").to_string(), text("base"), text("name"))
            };
            let kind = match format.as_str() {
                "openai_chat" | "openai_responses" => "openai_compatible",
                "anthropic" => "anthropic",
                _ => return Err("Not supported in the desktop app yet. Use OpenAI-compatible or Anthropic.".into()),
            };
            if base.is_empty() {
                return Err("Enter a base URL.".into());
            }
            let host = base.split("://").nth(1).unwrap_or("").split(['/', ':']).next().unwrap_or("").to_string();
            let name = if typed.is_empty() { host } else { typed };
            bridge::ask(ClientMsg::ProviderAdd {
                name: name.clone(),
                kind: kind.into(),
                base_url: base,
                key: (!key.is_empty()).then_some(key),
                model: text("model"),
            })
            .await?;
            Ok(json!({ "name": name }))
        }
        _ => Err("This is not available in the desktop app yet.".into()),
    }
}

/// Ask this website's server. The desktop app has no such server: there the same calls go to the
/// Caius program on this computer (see `on_computer`).
pub async fn call(path: &str, body: Option<Value>) -> Result<Value, String> {
    if bridge::desktop() {
        return on_computer(path, body).await;
    }
    let h = [("x-caius", "1".to_string()), ("content-type", "application/json".into())];
    let (method, raw) = (if body.is_some() { "POST" } else { "GET" }, body.map(|b| b.to_string()));
    let r = fetch(&format!("/api/cloud/{path}"), method, &h, raw.as_deref(), None).await.map_err(lost)?;
    let v: Value = serde_json::from_str(&text(&r).await).unwrap_or_default();
    if r.ok() { Ok(v) } else { Err(v["error"].as_str().unwrap_or("The server could not do this. Try again.").into()) }
}

/// The code that pairs this browser with Caius Link. Made once, kept here.
pub fn code() -> String {
    bridge::recall("link").unwrap_or_else(|| {
        let c: String = caius_types::new_id().chars().filter(|c| *c != '-').take(24).collect();
        bridge::remember("link", &c);
        c
    })
}

/// Ask Caius Link. `Err(None)`: it does not run, or the browser does not let this page reach it.
pub async fn link(method: &str, path: &str) -> Result<Value, Option<String>> {
    let h = [("authorization", format!("Bearer {}", code()))];
    let r = fetch(&format!("{LINK}/{path}"), method, &h, None, None).await.map_err(|_| None)?;
    let v: Value = serde_json::from_str(&text(&r).await).unwrap_or_default();
    if r.ok() { Ok(v) } else { Err(Some(v["error"].as_str().unwrap_or("Caius Link could not do this.").into())) }
}

impl Cloud {
    pub fn new() -> Cloud {
        let c = Cloud {
            ready: RwSignal::default(),
            providers: RwSignal::default(),
            composio: RwSignal::default(),
            apps: RwSignal::default(),
            link: RwSignal::default(),
            tools: RwSignal::default(),
        };
        HERE.set(Some(c));
        c
    }

    pub async fn load(self) {
        match call("me", None).await {
            Ok(v) => {
                self.providers.set(serde_json::from_value(v["providers"].clone()).unwrap_or_default());
                self.composio.set(serde_json::from_value(v["composio"].clone()).unwrap_or_default());
                self.apps.set(v["apps"].as_array().cloned().unwrap_or_default());
                self.tools.set(None);
                self.ready.set(Some(Ok(())));
            }
            Err(e) => self.ready.set(Some(Err(e))),
        }
        // Only someone who has set the helper up is asked for access to this device.
        if bridge::recall("link").is_some() && bridge::recall("linked").is_some() {
            self.look().await;
        }
    }

    /// See whether Caius Link runs and what it offers.
    pub async fn look(self) -> bool {
        let r = link("GET", "status").await.ok();
        let up = r.is_some();
        if up {
            bridge::remember("linked", "1");
        }
        if self.link.with_untracked(|l| *l != r) {
            self.link.set(r);
        }
        up
    }

    /// Programs of this computer that are signed in to a plan.
    fn plans(v: Option<&Value>) -> Vec<Provider> {
        let list = v.map(|v| &v["agents"]).and_then(Value::as_array);
        list.into_iter()
            .flatten()
            .filter(|a| a["signed_in"] == true)
            .map(|a| Provider {
                id: format!("link-{}", a["id"].as_str().unwrap_or("")),
                name: a["name"].as_str().unwrap_or("").into(),
                format: Format::OpenaiChat,
                base: format!("{LINK}/v1"),
                local: true,
                tail: String::new(),
                key: String::new(),
                models: a["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|m| m.as_str())
                    .map(|m| Model { id: m.into(), context: 200_000, thinks: false, on: true })
                    .collect(),
            })
            .collect()
    }

    /// Every model that is switched on.
    pub fn choices(&self) -> Vec<Choice> {
        let mut all = self.link.with(|l| Cloud::plans(l.as_ref()));
        all.extend(self.providers.get());
        all.into_iter()
            .flat_map(|p| {
                let (id, name) = (p.id, p.name);
                p.models.into_iter().filter(|m| m.on).map(move |m| Choice {
                    provider: id.clone(),
                    of: name.clone(),
                    model: m,
                })
            })
            .collect()
    }

    pub fn provider(&self, id: &str) -> Option<Provider> {
        let find = |v: &[Provider]| v.iter().find(|p| p.id == id).cloned();
        self.providers
            .with_untracked(|v| find(v))
            .or_else(|| self.link.with_untracked(|l| find(&Cloud::plans(l.as_ref()))))
    }

    pub fn connected(&self) -> Vec<String> {
        self.apps.with(|a| {
            a.iter().filter(|a| a["active"] == true).filter_map(|a| a["slug"].as_str().map(str::to_string)).collect()
        })
    }

    /// The tools of the visitor's own Composio account. Asked once, and only when needed.
    pub async fn tools(self) -> Result<Vec<ToolSpec>, String> {
        if let Some(t) = self.tools.get_untracked() {
            return Ok(t);
        }
        let v = call("composio/tools", Some(json!({}))).await?;
        let word = |v: &Value| v.as_str().unwrap_or("").to_string();
        let t: Vec<ToolSpec> = v
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| ToolSpec {
                name: word(&t["name"]),
                description: word(&t["description"]),
                schema: t["inputSchema"].clone(),
            })
            .collect();
        self.tools.set(Some(t.clone()));
        Ok(t)
    }

    /// Send a request to a model. Servers on this computer are called directly; for the others
    /// this website's server adds the key.
    pub async fn ask(self, p: &Provider, model: &str, body: Value, stop: &AbortSignal) -> Result<Response, String> {
        let r = if p.local && !bridge::android() {
            let mut h = wire::headers(p.format, &p.key);
            if p.base.starts_with(LINK) {
                h.retain(|h| h.0 != "authorization");
                h.push(("authorization", format!("Bearer {}", code())));
                if !p.key.is_empty() {
                    h.push(("x-local-key", p.key.clone()));
                }
            }
            let url = wire::run_url(p.format, &p.base, model);
            fetch(&url, "POST", &h, Some(&body.to_string()), Some(stop))
                .await
                .map_err(|_| format!("{} does not answer. Is it running on this device?", p.name))?
        } else {
            let h = [("x-caius", "1".to_string()), ("content-type", "application/json".into())];
            let all = json!({"provider": p.id, "model": model, "body": body}).to_string();
            fetch("/api/cloud/ai/run", "POST", &h, Some(&all), Some(stop)).await.map_err(lost)?
        };
        if r.ok() {
            return Ok(r);
        }
        let v: Value = serde_json::from_str(&text(&r).await).unwrap_or_default();
        Err(wire::trouble(&v).unwrap_or_else(|| format!("{} answered with an error ({}).", p.name, r.status())))
    }
}

/// Reads a streamed body piece by piece.
pub struct Stream(web_sys::ReadableStreamDefaultReader);

impl Stream {
    pub fn of(r: &Response) -> Option<Stream> {
        Some(Stream(r.body()?.get_reader().unchecked_into()))
    }
    /// `Ok(None)` at the end.
    pub async fn next(&self) -> Result<Option<Vec<u8>>, String> {
        let broken = |_| "The connection to the model was lost.".to_string();
        let v = JsFuture::from(self.0.read()).await.map_err(broken)?;
        if js_sys::Reflect::get(&v, &"done".into()).map_err(broken)?.is_truthy() {
            return Ok(None);
        }
        let bytes: js_sys::Uint8Array = js_sys::Reflect::get(&v, &"value".into()).map_err(broken)?.unchecked_into();
        Ok(Some(bytes.to_vec()))
    }
}
