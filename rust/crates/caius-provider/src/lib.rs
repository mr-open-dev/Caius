//! Model adapters behind one trait: Anthropic, OpenAI-compatible and Ollama (PRV-01).
#![forbid(unsafe_code)]

mod convert;

use async_trait::async_trait;
use caius_config::{ProviderCfg, ProviderKind};
use caius_types::{Block, Role, ToolSpec, Usage};
use eventsource_stream::Eventsource;
use futures::{Stream, StreamExt, stream::BoxStream};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, thiserror::Error)]
pub enum ProviderError {
    #[error("the provider rejected the key ({0}). Check the key for this provider.")]
    Auth(String),
    #[error("model not found: {0}. Run `caius provider models <name>` to see what is available.")]
    ModelNotFound(String),
    #[error("rate limited: {message}")]
    RateLimited { retry_after: Option<u64>, message: String },
    #[error("the provider is overloaded or failing: {0}")]
    Unavailable(String),
    #[error("the conversation is too long for this model: {0}")]
    ContextTooLong(String),
    #[error("network problem: {0}")]
    Network(String),
    #[error("the provider refused the request: {0}")]
    BadRequest(String),
    #[error("{0}")]
    Config(String),
    #[error("cancelled")]
    Cancelled,
}

impl ProviderError {
    pub fn retryable(&self) -> bool {
        matches!(self, Self::RateLimited { .. } | Self::Unavailable(_) | Self::Network(_))
    }
    pub fn code(&self) -> &'static str {
        match self {
            Self::Auth(_) => "provider_auth",
            Self::ModelNotFound(_) => "model_not_found",
            Self::RateLimited { .. } => "rate_limited",
            Self::Unavailable(_) => "provider_unavailable",
            Self::ContextTooLong(_) => "context_too_long",
            Self::Network(_) => "network",
            Self::BadRequest(_) => "bad_request",
            Self::Config(_) => "config",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Capabilities {
    /// `None` means the provider does not say.
    pub tools: Option<bool>,
    pub images: Option<bool>,
    pub prompt_caching: bool,
    pub context_window: Option<u32>,
    pub max_output: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct Turn {
    pub role: Role,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Default)]
pub struct ModelRequest {
    pub model: String,
    pub system: String,
    pub turns: Vec<Turn>,
    pub tools: Vec<ToolSpec>,
    pub max_tokens: u32,
    pub prompt_caching: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModelEvent {
    TextDelta(String),
    ThinkingDelta(String),
    /// A complete tool call. `Err` holds unparseable argument text.
    ToolCall {
        id: String,
        name: String,
        input: Result<Value, String>,
    },
    Usage(Usage),
    /// `true` when output was cut at the token limit.
    Stop {
        truncated: bool,
    },
}

pub type EventStream = BoxStream<'static, Result<ModelEvent, ProviderError>>;

#[async_trait]
pub trait ModelProvider: Send + Sync {
    fn id(&self) -> &str;
    /// Runs on this computer, so nothing leaves it.
    fn is_local(&self) -> bool;
    async fn list_models(&self) -> Result<Vec<String>, ProviderError>;
    async fn capabilities(&self, model: &str) -> Result<Capabilities, ProviderError>;
    async fn stream(&self, request: ModelRequest, cancel: CancellationToken) -> Result<EventStream, ProviderError>;
}

pub struct HttpProvider {
    name: String,
    cfg: ProviderCfg,
    key: Option<String>,
    http: reqwest::Client,
}

/// Build a provider. The key is resolved by the caller so it never sits in config types.
pub fn build(name: &str, cfg: &ProviderCfg, key: Option<String>) -> Result<HttpProvider, ProviderError> {
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(600))
        .redirect(reqwest::redirect::Policy::custom(|a| {
            // PRV-06: never carry a key to another origin.
            let same = a.previous().last().is_some_and(|p| p.origin() == a.url().origin());
            if same && a.previous().len() < 5 { a.follow() } else { a.stop() }
        }))
        .build()
        .map_err(|e| ProviderError::Config(e.to_string()))?;
    let mut cfg = cfg.clone();
    cfg.base_url = cfg.base_url.trim_end_matches('/').to_string();
    url::Url::parse(&cfg.base_url).map_err(|e| ProviderError::Config(format!("base URL `{}`: {e}", cfg.base_url)))?;
    Ok(HttpProvider { name: name.into(), cfg, key, http })
}

/// Turn a failed response into a typed error with the provider's real message.
async fn fail(r: reqwest::Response) -> ProviderError {
    let status = r.status();
    let retry_after = r
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<f64>().ok())
        .map(|s| s.ceil() as u64);
    let body = r.text().await.unwrap_or_default();
    let msg = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|v| {
            let e = v.get("error").unwrap_or(&v);
            e.get("message").or(Some(e)).and_then(Value::as_str).map(str::to_string)
        })
        .unwrap_or_else(|| caius_types::clip(&body, 500).to_string());
    let msg = caius_types::secret::redact(&format!("HTTP {}: {msg}", status.as_u16()));
    let low = msg.to_lowercase();
    match status.as_u16() {
        401 | 403 => ProviderError::Auth(msg),
        429 => ProviderError::RateLimited { retry_after, message: msg },
        404 => ProviderError::ModelNotFound(msg),
        413 => ProviderError::ContextTooLong(msg),
        400 | 422
            if [
                "context length",
                "context window",
                "too long",
                "maximum context",
                "too many tokens",
                "context_length",
            ]
            .iter()
            .any(|k| low.contains(k)) =>
        {
            ProviderError::ContextTooLong(msg)
        }
        300..=399 => ProviderError::Config(format!(
            "{msg}: the server redirected to another host; the key was not sent there. Fix the base URL."
        )),
        408 | 500..=599 => ProviderError::Unavailable(msg),
        _ => ProviderError::BadRequest(msg),
    }
}

fn net(e: reqwest::Error) -> ProviderError {
    let mut s = e.without_url().to_string();
    if s.is_empty() {
        s = "connection failed".into();
    }
    ProviderError::Network(s)
}

impl HttpProvider {
    fn auth(&self, r: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let r = if self.cfg.kind == ProviderKind::Anthropic { r.header("anthropic-version", "2023-06-01") } else { r };
        match (&self.key, self.cfg.kind) {
            (Some(k), ProviderKind::Anthropic) => r.header("x-api-key", k),
            (Some(k), _) => r.bearer_auth(k),
            (None, _) => r,
        }
    }
    async fn get(&self, path: &str) -> Result<Value, ProviderError> {
        let r = self
            .auth(self.http.get(format!("{}{path}", self.cfg.base_url)))
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(net)?;
        if !r.status().is_success() {
            return Err(fail(r).await);
        }
        r.json().await.map_err(net)
    }
}

#[async_trait]
impl ModelProvider for HttpProvider {
    fn id(&self) -> &str {
        &self.name
    }
    fn is_local(&self) -> bool {
        // OmniRoute may forward a request to a hosted upstream even when the
        // gateway itself is listening on loopback.
        self.cfg.kind != ProviderKind::OmniRoute && self.cfg.is_loopback()
    }

    async fn list_models(&self) -> Result<Vec<String>, ProviderError> {
        let (path, list, field) = match self.cfg.kind {
            ProviderKind::Anthropic => ("/v1/models?limit=100", "data", "id"),
            ProviderKind::OpenaiCompatible | ProviderKind::OmniRoute => ("/models", "data", "id"),
            ProviderKind::Ollama => ("/api/tags", "models", "name"),
        };
        let v = self.get(path).await?;
        Ok(v[list].as_array().into_iter().flatten().filter_map(|m| m[field].as_str().map(str::to_string)).collect())
    }

    async fn capabilities(&self, model: &str) -> Result<Capabilities, ProviderError> {
        let mut c = Capabilities {
            context_window: self.cfg.context_window,
            max_output: self.cfg.max_output,
            ..Default::default()
        };
        match self.cfg.kind {
            ProviderKind::Anthropic => {
                (c.tools, c.images, c.prompt_caching) = (Some(true), Some(true), true);
                c.context_window = c.context_window.or(Some(200_000));
            }
            ProviderKind::OpenaiCompatible | ProviderKind::OmniRoute => {}
            ProviderKind::Ollama => {
                let r = self
                    .http
                    .post(format!("{}/api/show", self.cfg.base_url))
                    .json(&json!({"model": model}))
                    .send()
                    .await
                    .map_err(net)?;
                if !r.status().is_success() {
                    return Err(fail(r).await);
                }
                let v: Value = r.json().await.map_err(net)?;
                if let Some(caps) = v["capabilities"].as_array() {
                    let has = |x: &str| caps.iter().any(|c| c == x);
                    (c.tools, c.images) = (Some(has("tools")), Some(has("vision")));
                }
                // The model's maximum is not what it runs with. Ask what is loaded (PRV-16).
                if c.context_window.is_none()
                    && let Ok(ps) = self.get("/api/ps").await
                {
                    c.context_window = ps["models"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|m| m["name"] == model || m["model"] == model)
                        .and_then(|m| m["context_length"].as_u64())
                        .map(|n| n as u32);
                }
            }
        }
        Ok(c)
    }

    async fn stream(&self, req: ModelRequest, cancel: CancellationToken) -> Result<EventStream, ProviderError> {
        let b = &self.cfg.base_url;
        let (url, body) = match self.cfg.kind {
            ProviderKind::Anthropic => (format!("{b}/v1/messages"), convert::anthropic(&req)),
            ProviderKind::OpenaiCompatible | ProviderKind::OmniRoute => {
                (format!("{b}/chat/completions"), convert::openai(&req))
            }
            ProviderKind::Ollama => (format!("{b}/api/chat"), convert::ollama(&req, self.cfg.context_window)),
        };
        let send = self.auth(self.http.post(url)).json(&body).send();
        let r = tokio::select! {
            r = send => r.map_err(net)?,
            () = cancel.cancelled() => return Err(ProviderError::Cancelled),
        };
        if !r.status().is_success() {
            return Err(fail(r).await);
        }
        let (tx, rx) = mpsc::channel(64);
        let bytes = r.bytes_stream();
        let kind = self.cfg.kind;
        tokio::spawn(async move {
            let work = async {
                let res = match kind {
                    ProviderKind::Anthropic => read_anthropic(bytes, &tx).await,
                    ProviderKind::OpenaiCompatible | ProviderKind::OmniRoute => read_openai(bytes, &tx).await,
                    ProviderKind::Ollama => read_ollama(bytes, &tx).await,
                };
                if let Err(e) = res {
                    let _ = tx.send(Err(e)).await;
                }
            };
            tokio::select! { () = work => {}, () = cancel.cancelled() => {}, () = tx.closed() => {} }
        });
        Ok(futures::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|e| (e, rx)) }).boxed())
    }
}

type Tx = mpsc::Sender<Result<ModelEvent, ProviderError>>;

async fn emit(tx: &Tx, e: ModelEvent) {
    // A closed receiver is handled by the select in `stream`.
    let _ = tx.send(Ok(e)).await;
}

fn parse_args(s: &str) -> Result<Value, String> {
    if s.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(s)
        .map_err(|e| format!("tool arguments are not valid JSON ({e}): {}", caius_types::clip(s, 400)))
}

fn stream_error(v: &Value) -> ProviderError {
    let e = &v["error"];
    let msg = e["message"].as_str().or(e.as_str()).unwrap_or("unknown stream error").to_string();
    match e["type"].as_str() {
        Some("overloaded_error" | "api_error") => ProviderError::Unavailable(msg),
        Some("rate_limit_error") => ProviderError::RateLimited { retry_after: None, message: msg },
        _ => ProviderError::BadRequest(msg),
    }
}

const CUT: &str = "the connection closed before the reply was complete";

/// Some gateways prefix their event stream with a UTF-8 byte order mark, and `eventsource-stream`
/// panics on one (RUSTSEC-2026-0733, and no release with the fix at the time of writing). Drop the mark
/// here, before the parser sees a byte of it. Only the head is examined: a mark further along is data.
/// Bytes are held back only while they could still turn out to be the start of one, so a mark split
/// across two frames is caught too, and a stream that never gets past a partial mark loses nothing.
fn without_bom<B: AsRef<[u8]>>(
    s: impl Stream<Item = reqwest::Result<B>> + Send,
) -> impl Stream<Item = reqwest::Result<Vec<u8>>> + Send {
    const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
    futures::stream::unfold((Box::pin(s), false, Vec::new()), |(mut s, seen, mut held)| async move {
        loop {
            let chunk = match s.next().await {
                Some(Ok(b)) => b,
                Some(Err(e)) => return Some((Err(e), (s, seen, held))),
                None if held.is_empty() => return None,
                None => {
                    // The stream stopped while a partial mark was still held: hand it over as data.
                    let out = std::mem::take(&mut held);
                    return Some((Ok(out), (s, seen, held)));
                }
            };
            held.extend_from_slice(chunk.as_ref());
            if !seen {
                if held.len() < BOM.len() && BOM.starts_with(&held[..]) {
                    continue; // still possible: wait for the rest
                }
                if held.starts_with(&BOM) {
                    held.drain(..BOM.len());
                }
            }
            return Some((Ok(std::mem::take(&mut held)), (s, true, held)));
        }
    })
}

async fn read_anthropic<B: AsRef<[u8]>>(
    s: impl Stream<Item = reqwest::Result<B>> + Send,
    tx: &Tx,
) -> Result<(), ProviderError> {
    let mut s = Box::pin(without_bom(s).eventsource());
    let mut call: Option<(String, String, String)> = None;
    let (mut usage, mut truncated) = (Usage::default(), false);
    while let Some(ev) = s.next().await {
        let ev = ev.map_err(|e| ProviderError::Network(e.to_string()))?;
        let Ok(v) = serde_json::from_str::<Value>(&ev.data) else { continue };
        match v["type"].as_str().unwrap_or("") {
            "message_start" => {
                let u = &v["message"]["usage"];
                usage.input_tokens = u["input_tokens"].as_u64().unwrap_or(0);
                usage.cache_write = u["cache_creation_input_tokens"].as_u64().unwrap_or(0);
                usage.cache_read = u["cache_read_input_tokens"].as_u64().unwrap_or(0);
            }
            "content_block_start" if v["content_block"]["type"] == "tool_use" => {
                let b = &v["content_block"];
                call = Some((
                    b["id"].as_str().unwrap_or("").into(),
                    b["name"].as_str().unwrap_or("").into(),
                    String::new(),
                ));
            }
            "content_block_delta" => {
                let d = &v["delta"];
                if let Some(t) = d["text"].as_str() {
                    emit(tx, ModelEvent::TextDelta(t.into())).await;
                } else if let Some(t) = d["thinking"].as_str() {
                    emit(tx, ModelEvent::ThinkingDelta(t.into())).await;
                } else if let (Some(p), Some(c)) = (d["partial_json"].as_str(), call.as_mut()) {
                    c.2.push_str(p);
                }
            }
            "content_block_stop" => {
                if let Some((id, name, args)) = call.take() {
                    emit(tx, ModelEvent::ToolCall { id, name, input: parse_args(&args) }).await;
                }
            }
            "message_delta" => {
                usage.output_tokens = v["usage"]["output_tokens"].as_u64().unwrap_or(usage.output_tokens);
                truncated = v["delta"]["stop_reason"] == "max_tokens";
            }
            "message_stop" => {
                emit(tx, ModelEvent::Usage(usage)).await;
                emit(tx, ModelEvent::Stop { truncated }).await;
                return Ok(());
            }
            "error" => return Err(stream_error(&v)),
            _ => {}
        }
    }
    Err(ProviderError::Network(CUT.into()))
}

async fn read_openai<B: AsRef<[u8]>>(
    s: impl Stream<Item = reqwest::Result<B>> + Send,
    tx: &Tx,
) -> Result<(), ProviderError> {
    let mut s = Box::pin(without_bom(s).eventsource());
    let mut calls: Vec<(u64, String, String, String)> = vec![];
    let mut finish: Option<String> = None;
    while let Some(ev) = s.next().await {
        let ev = ev.map_err(|e| ProviderError::Network(e.to_string()))?;
        if ev.data.trim() == "[DONE]" {
            finish.get_or_insert_with(|| "stop".into());
            break;
        }
        let Ok(v) = serde_json::from_str::<Value>(&ev.data) else { continue };
        if v.get("error").is_some_and(|e| !e.is_null()) {
            return Err(stream_error(&v));
        }
        let c = &v["choices"][0];
        if let Some(t) = c["delta"]["content"].as_str().filter(|t| !t.is_empty()) {
            emit(tx, ModelEvent::TextDelta(t.into())).await;
        }
        if let Some(t) =
            c["delta"]["reasoning_content"].as_str().or(c["delta"]["reasoning"].as_str()).filter(|t| !t.is_empty())
        {
            emit(tx, ModelEvent::ThinkingDelta(t.into())).await;
        }
        for t in c["delta"]["tool_calls"].as_array().into_iter().flatten() {
            let idx = t["index"].as_u64().unwrap_or(calls.len() as u64);
            if !calls.iter().any(|x| x.0 == idx) {
                calls.push((idx, String::new(), String::new(), String::new()));
            }
            if let Some(slot) = calls.iter_mut().find(|x| x.0 == idx) {
                if let Some(id) = t["id"].as_str().filter(|s| !s.is_empty()) {
                    slot.1 = id.into();
                }
                slot.2.push_str(t["function"]["name"].as_str().unwrap_or(""));
                match &t["function"]["arguments"] {
                    Value::String(a) => slot.3.push_str(a),
                    // Some servers send an object instead of a string.
                    o @ Value::Object(_) => slot.3 = o.to_string(),
                    _ => {}
                }
            }
        }
        if let Some(f) = c["finish_reason"].as_str() {
            finish = Some(f.into());
        }
        if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
            let cached = u["prompt_tokens_details"]["cached_tokens"].as_u64().unwrap_or(0);
            emit(
                tx,
                ModelEvent::Usage(Usage {
                    input_tokens: u["prompt_tokens"].as_u64().unwrap_or(0).saturating_sub(cached),
                    cache_read: cached,
                    output_tokens: u["completion_tokens"].as_u64().unwrap_or(0),
                    ..Default::default()
                }),
            )
            .await;
        }
    }
    let Some(finish) = finish else { return Err(ProviderError::Network(CUT.into())) };
    for (i, id, name, args) in calls {
        let id = if id.is_empty() { format!("call_{i}_{}", caius_types::new_id()) } else { id };
        emit(tx, ModelEvent::ToolCall { id, name, input: parse_args(&args) }).await;
    }
    emit(tx, ModelEvent::Stop { truncated: finish == "length" }).await;
    Ok(())
}

async fn read_ollama<B: AsRef<[u8]>>(
    s: impl Stream<Item = reqwest::Result<B>> + Send,
    tx: &Tx,
) -> Result<(), ProviderError> {
    let mut s = Box::pin(s);
    let mut buf: Vec<u8> = vec![];
    while let Some(chunk) = s.next().await {
        buf.extend_from_slice(chunk.map_err(net)?.as_ref());
        while let Some(i) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=i).collect();
            let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
            if v.get("error").is_some() {
                return Err(stream_error(&v));
            }
            let m = &v["message"];
            if let Some(t) = m["thinking"].as_str().filter(|t| !t.is_empty()) {
                emit(tx, ModelEvent::ThinkingDelta(t.into())).await;
            }
            if let Some(t) = m["content"].as_str().filter(|t| !t.is_empty()) {
                emit(tx, ModelEvent::TextDelta(t.into())).await;
            }
            for t in m["tool_calls"].as_array().into_iter().flatten() {
                let f = &t["function"];
                let input =
                    if let Some(s) = f["arguments"].as_str() { parse_args(s) } else { Ok(f["arguments"].clone()) };
                emit(
                    tx,
                    ModelEvent::ToolCall {
                        id: format!("call_{}", caius_types::new_id()),
                        name: f["name"].as_str().unwrap_or("").into(),
                        input,
                    },
                )
                .await;
            }
            if v["done"] == true {
                let n = |k: &str| v[k].as_u64().unwrap_or(0);
                emit(
                    tx,
                    ModelEvent::Usage(Usage {
                        input_tokens: n("prompt_eval_count"),
                        output_tokens: n("eval_count"),
                        ..Default::default()
                    }),
                )
                .await;
                emit(tx, ModelEvent::Stop { truncated: v["done_reason"] == "length" }).await;
                return Ok(());
            }
        }
    }
    Err(ProviderError::Network(CUT.into()))
}

/// Names of tools by call id, needed by APIs that want the name on results.
pub(crate) fn call_names(turns: &[Turn]) -> HashMap<&str, &str> {
    turns
        .iter()
        .flat_map(|t| &t.blocks)
        .filter_map(|b| if let Block::ToolUse { id, name, .. } = b { Some((id.as_str(), name.as_str())) } else { None })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_partial_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn cfg(kind: ProviderKind, url: &str) -> ProviderCfg {
        ProviderCfg { kind, base_url: url.into(), api_key_ref: None, context_window: Some(8192), max_output: None }
    }
    fn req() -> ModelRequest {
        ModelRequest {
            model: "m".into(),
            system: "sys".into(),
            turns: vec![Turn { role: Role::User, blocks: vec![Block::Text { text: "hi".into() }] }],
            tools: vec![ToolSpec { name: "t".into(), description: "d".into(), schema: json!({"type":"object"}) }],
            max_tokens: 100,
            prompt_caching: true,
        }
    }
    async fn collect(p: &HttpProvider) -> Vec<Result<ModelEvent, ProviderError>> {
        p.stream(req(), CancellationToken::new()).await.unwrap().collect().await
    }
    async fn serve(p: &str, body: &str) -> MockServer {
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(p))
            .respond_with(ResponseTemplate::new(200).set_body_raw(body.as_bytes().to_vec(), "text/event-stream"))
            .mount(&s)
            .await;
        s
    }

    #[tokio::test]
    async fn anthropic_stream() {
        let s = MockServer::start().await;
        let body = [
            r#"{"type":"message_start","message":{"usage":{"input_tokens":5,"cache_read_input_tokens":7}}}"#,
            r#"{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hé"}}"#,
            r#"{"type":"content_block_start","content_block":{"type":"tool_use","id":"a","name":"t"}}"#,
            r#"{"type":"content_block_delta","delta":{"type":"input_json_delta","partial_json":"{\"x\":"}}"#,
            r#"{"type":"content_block_delta","delta":{"type":"input_json_delta","partial_json":"1}"}}"#,
            r#"{"type":"content_block_stop"}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":9}}"#,
            r#"{"type":"message_stop"}"#,
        ]
        .map(|l| format!("data: {l}\n\n"))
        .concat();
        Mock::given(path("/v1/messages"))
            .and(header("x-api-key", "k"))
            .and(body_partial_json(json!({"stream": true, "system": [{"cache_control": {"type": "ephemeral"}}]})))
            .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
            .mount(&s)
            .await;
        let p = build("a", &cfg(ProviderKind::Anthropic, &s.uri()), Some("k".into())).unwrap();
        let ev: Vec<_> = collect(&p).await.into_iter().map(Result::unwrap).collect();
        assert_eq!(ev[0], ModelEvent::TextDelta("Hé".into()));
        assert_eq!(ev[1], ModelEvent::ToolCall { id: "a".into(), name: "t".into(), input: Ok(json!({"x":1})) });
        assert_eq!(
            ev[2],
            ModelEvent::Usage(Usage { input_tokens: 5, cache_read: 7, output_tokens: 9, ..Default::default() })
        );
    }


    #[tokio::test]
    async fn without_bom_drops_a_mark_at_the_head_only() {
        fn stream(chunks: Vec<Vec<u8>>) -> impl Stream<Item = reqwest::Result<Vec<u8>>> + Send {
            let items: Vec<reqwest::Result<Vec<u8>>> = chunks.into_iter().map(Ok).collect();
            futures::stream::iter(items)
        }
        async fn join(chunks: Vec<Vec<u8>>) -> Vec<u8> {
            let mut s = Box::pin(without_bom(stream(chunks)));
            let mut out = vec![];
            while let Some(item) = s.next().await {
                out.extend_from_slice(&item.unwrap());
            }
            out
        }
        let bom = vec![0xEFu8, 0xBB, 0xBF];
        let head = join(vec!["data: 1\n\n".into()]).await;
        assert_eq!(head, "data: 1\n\n".as_bytes().to_vec());
        let marked = join(vec![bom.clone(), "data: 2\n\n".into()]).await;
        assert_eq!(marked, "data: 2\n\n".as_bytes().to_vec());
        // A mark that arrives in pieces is still one mark.
        let split = join(vec![vec![0xEFu8], vec![0xBB], vec![0xBF], "x".into()]).await;
        assert_eq!(split, b"x".to_vec());
        // Inside the stream the same bytes are data, not a mark.
        let tail = join(vec!["a".into(), [bom.as_slice(), b"bc"].concat()]).await;
        assert_eq!(tail, [b"a".to_vec(), bom, b"bc".to_vec()].concat());
    }

    #[tokio::test]
    async fn anthropic_stream_with_a_mark_at_the_head() {
        let s = MockServer::start().await;
        let body = [
            r#"{"type":"message_start","message":{"usage":{}}}"#,
            r#"{"type":"content_block_delta","delta":{"type":"text_delta","text":"ok"}}"#,
            r#"{"type":"message_stop"}"#,
        ]
        .map(|l| format!("data: {l}\n\n"))
        .concat();
        let marked = format!("\u{feff}{body}");
        Mock::given(path("/v1/messages"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(marked, "text/event-stream"))
            .mount(&s)
            .await;
        let p = build("a", &cfg(ProviderKind::Anthropic, &s.uri()), Some("k".into())).unwrap();
        let ev: Vec<_> = collect(&p).await.into_iter().map(Result::unwrap).collect();
        assert_eq!(ev[0], ModelEvent::TextDelta("ok".into()));
    }
    #[tokio::test]
    async fn openai_stream_with_split_tool_call_and_bad_json() {
        let s = serve(
            "/chat/completions",
            "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c\",\"function\":{\"name\":\"t\",\"arguments\":\"{\\\"a\\\"\"}}]}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n",
        )
        .await;
        let p = build("o", &cfg(ProviderKind::OpenaiCompatible, &s.uri()), None).unwrap();
        let ev = collect(&p).await;
        assert_eq!(ev[0].as_ref().unwrap(), &ModelEvent::TextDelta("ok".into()));
        assert!(
            matches!(ev[1].as_ref().unwrap(), ModelEvent::ToolCall { input: Err(e), .. } if e.contains("not valid JSON"))
        );
    }

    #[tokio::test]
    async fn omniroute_uses_openai_compatible_streaming() {
        let s = serve(
            "/chat/completions",
            "data: {\"choices\":[{\"delta\":{\"content\":\"routed\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        )
        .await;
        let p = build("omniroute", &cfg(ProviderKind::OmniRoute, &s.uri()), Some("key".into())).unwrap();
        assert!(!p.is_local());
        let ev: Vec<_> = collect(&p).await.into_iter().map(Result::unwrap).collect();
        assert_eq!(ev[0], ModelEvent::TextDelta("routed".into()));
    }

    #[tokio::test]
    async fn dropped_connection_is_reported_after_partial_text() {
        let s = serve("/chat/completions", "data: {\"choices\":[{\"delta\":{\"content\":\"par\"}}]}\n\n").await;
        let p = build("o", &cfg(ProviderKind::OpenaiCompatible, &s.uri()), None).unwrap();
        let ev = collect(&p).await;
        assert!(ev[0].is_ok() && matches!(ev[1], Err(ProviderError::Network(_))));
    }

    #[tokio::test]
    async fn ollama_stream() {
        let s = serve(
            "/api/chat",
            "{\"message\":{\"content\":\"yo\"}}\n{\"message\":{\"content\":\"\",\"tool_calls\":[{\"function\":{\"name\":\"t\",\"arguments\":{\"q\":2}}}]}}\n{\"done\":true,\"prompt_eval_count\":3,\"eval_count\":4}\n",
        )
        .await;
        let p = build("l", &cfg(ProviderKind::Ollama, &s.uri()), None).unwrap();
        let ev: Vec<_> = collect(&p).await.into_iter().map(Result::unwrap).collect();
        assert!(matches!(&ev[1], ModelEvent::ToolCall { input: Ok(v), .. } if v["q"] == 2));
        assert!(matches!(ev[2], ModelEvent::Usage(u) if u.input_tokens == 3 && u.output_tokens == 4));
    }

    #[tokio::test]
    async fn errors_are_typed_and_keys_do_not_follow_redirects() {
        let evil = MockServer::start().await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200)).expect(0).mount(&evil).await;
        for (status, hdr, check) in [
            (401, None, "provider_auth"),
            (404, None, "model_not_found"),
            (429, Some(("retry-after", "7".to_string())), "rate_limited"),
            (529, None, "provider_unavailable"),
            (307, Some(("location", evil.uri())), "config"),
        ] {
            let s = MockServer::start().await;
            let mut r = ResponseTemplate::new(status).set_body_json(json!({"error":{"message":"why"}}));
            if let Some((k, v)) = hdr {
                r = r.insert_header(k, v.as_str());
            }
            Mock::given(method("POST")).respond_with(r).mount(&s).await;
            let p = build("a", &cfg(ProviderKind::Anthropic, &s.uri()), Some("k".into())).unwrap();
            let e = p.stream(req(), CancellationToken::new()).await.err().unwrap();
            assert_eq!(e.code(), check);
            assert!(e.to_string().contains("why"));
            if let ProviderError::RateLimited { retry_after, .. } = e {
                assert_eq!(retry_after, Some(7));
            }
        }
    }
}
