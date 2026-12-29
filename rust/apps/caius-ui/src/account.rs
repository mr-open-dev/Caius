//! Account of the web version: plans, API keys, own providers and local AI.
use crate::cloud::{self, LINK, LOCAL, Provider};
use crate::extras::pretty;
use crate::icons::Icon;
use crate::settings::Top;
use crate::shell::Pop;
use crate::*;
use caius_wire::Format;
use gloo_timers::future::TimeoutFuture;
use std::collections::HashSet;

/// A sheet in front of the page.
#[derive(Clone, PartialEq)]
pub enum Sheet {
    /// Own provider. A key that does not name its maker comes along.
    Custom(String),
    /// A specific format, name and base URL already chosen.
    CustomPreset(Format, &'static str, &'static str),
    Omni,
    /// A plan, by the name Caius Link has for it.
    Plan(&'static str),
}

/// (name in Caius Link, name, what it is, picture)
const PLANS: [(&str, &str, &str, &str); 3] = [
    (
        "codex",
        "Codex",
        "ChatGPT Free, Plus or Pro",
        r##"<path fill="currentColor" d="M22.3 9.8a6 6 0 0 0-.5-4.9 6 6 0 0 0-6.5-2.9A6 6 0 0 0 5 4.200a6 6 0 0 0-4 2.900 6 6 0 0 0 .7 7.100 6 6 0 0 0 .5 4.900 6 6 0 0 0 6.500 2.900 6 6 0 0 0 4.500 2 6 6 0 0 0 5.800-4.200 6 6 0 0 0 4-2.900 6 6 0 0 0-.700-7.100zM13.200 22.400a4.500 4.500 0 0 1-2.900-1l.200-.100 4.800-2.800a.8.8 0 0 0 .400-.700v-6.700l2 1.200v5.600a4.500 4.500 0 0 1-4.500 4.500zm-9.700-4.100a4.500 4.500 0 0 1-.500-3l.100.100 4.800 2.800a.8.8 0 0 0 .800 0l5.800-3.400v2.300L9.700 19.900a4.500 4.500 0 0 1-6.200-1.600zM2.300 7.900a4.500 4.500 0 0 1 2.400-2v5.700a.8.8 0 0 0 .400.700l5.800 3.300-2 1.200-4.800-2.800A4.500 4.500 0 0 1 2.300 7.900zm16.600 3.900-5.800-3.400L15.100 7.200l4.800 2.800a4.500 4.500 0 0 1-.700 8.100v-5.700a.8.8 0 0 0-.400-.700zm2-3-.100-.100-4.800-2.800a.8.8 0 0 0-.800 0L9.400 9.200V6.900l4.800-2.800a4.500 4.500 0 0 1 6.700 4.700zM8.300 12.900l-2-1.200V6.100a4.500 4.500 0 0 1 7.400-3.500l-.100.100-4.800 2.800a.8.8 0 0 0-.400.700zm1.100-2.400L12 9l2.600 1.500v3L12 15l-2.600-1.500z"/>"##,
    ),
    (
        "claude",
        "Claude Code",
        "Claude Pro or Max",
        r##"<rect width="24" height="24" rx="5" fill="#d3a27f"/><path fill="#1c1410" d="M9 6.500h2.400l4.300 11h-2.400l-.900-2.400H8L7.100 17.500H4.700zm2.700 6.600-1.500-4.100-1.500 4.100zM13.600 6.500h2.300l4.300 11h-2.300z"/>"##,
    ),
    (
        "antigravity",
        "Antigravity",
        "Google AI Pro or Ultra",
        r##"<defs><linearGradient id="agy" x1="0" x2="1" y1="1" y2="0"><stop stop-color="#4b7bf5"/><stop offset=".5" stop-color="#7f6df2"/><stop offset="1" stop-color="#e8715c"/></linearGradient></defs><path fill="url(#agy)" d="M12 1c.7 6.300 4.700 10.300 11 11-6.300.700-10.300 4.700-11 11-.700-6.300-4.700-10.300-11-11 6.300-.700 10.300-4.700 11-11z"/>"##,
    ),
];

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

fn size(context: u32) -> String {
    match context {
        0 => "Context size not told".into(),
        n if n >= 1_000_000 => format!("{}M context", n / 1_000_000),
        n => format!("{}K context", n / 1000),
    }
}

impl App {
    /// Use a model for the open chat and for new ones.
    pub fn use_model(self, provider: String, model: String) {
        let to = Some((provider.clone(), model.clone()));
        web::with(|s| s.choose(self.id().as_deref(), to.clone()));
        web::save(0.0);
        self.live.set(to);
        self.session.update(|s| {
            if let Some(s) = s {
                (s["provider"], s["model"]) = (provider.into(), model.into());
            }
        });
    }
    /// After a change of providers: keep the chosen model if it is still there, else take the first.
    pub fn settle_model(self) {
        let all = self.cloud.choices();
        let now = web::with(|s| s.chosen()).flatten();
        let there = now.as_ref().is_some_and(|(p, m)| all.iter().any(|c| c.provider == *p && c.model.id == *m));
        if there {
            return self.live.set(now);
        }
        // A plan on this computer may just not be running, so it is not forgotten.
        if now.as_ref().is_some_and(|n| n.0.starts_with("link-"))
            && self.cloud.link.with_untracked(Option::is_none)
            && all.is_empty()
        {
            return self.live.set(now);
        }
        match all.into_iter().next() {
            Some(c) => {
                web::with(|s| s.choose(None, Some((c.provider.clone(), c.model.id.clone()))));
                self.live.set(Some((c.provider, c.model.id)));
            }
            None => {
                web::with(|s| s.choose(None, None));
                self.live.set(None);
            }
        }
        web::save(0.0);
    }
}

/// The model below the message box.
#[component]
pub fn Pick() -> impl IntoView {
    let app = expect_context::<App>();
    let now = move || {
        let of_chat = app.session.with(|s| {
            let s = s.as_ref()?;
            Some((s["provider"].as_str()?.to_string(), s["model"].as_str()?.to_string()))
        });
        of_chat.or_else(|| app.live.get())
    };
    let short = |m: &str| pretty(m.rsplit('/').next().unwrap_or(m));
    view! {
        <div class="host">
            <button class="model" aria-haspopup="dialog" aria-expanded=move || (app.menu.get() == Menu::Model).to_string() on:click=move |_| app.toggle(Menu::Model)>
                <span class="text">{move || now().map_or_else(|| "Connect a model".to_string(), |n| short(&n.1))}</span><Icon name="down"/>
            </button>
            <Pop kind=Menu::Model label="Choose a model">
                {move || {
                    let all = app.cloud.choices();
                    if all.is_empty() {
                        return view! { <p class="soft">"Replies are samples until you connect a model."</p> }.into_any();
                    }
                    let mut of = String::new();
                    all.into_iter().map(|c| {
                        let head = (of != c.of).then(|| c.of.clone());
                        of = c.of.clone();
                        let on = now().is_some_and(|n| n.0 == c.provider && n.1 == c.model.id);
                        let name = short(&c.model.id);
                        let title = c.model.id.clone();
                        view! {
                            {head.map(|h| view! { <p class="soft of">{h}</p> })}
                            <button class="item" aria-pressed=on.to_string() title=title on:click=move |_| { app.menu.set(Menu::None); app.use_model(c.provider.clone(), c.model.id.clone()) }><span class="text">{name}</span>{on.then(|| view! { <Icon name="check"/> })}</button>
                        }
                    }).collect_view().into_any()
                }}
                <hr/>
                <button class="item" on:click=move |_| app.go(Page::Account)><Icon name="plus"/><span class="text">"Add a model"</span></button>
            </Pop>
        </div>
    }
}

pub fn plan_format(id: &str) -> Format {
    match id {
        "claude" => Format::Anthropic,
        "antigravity" => Format::Gemini,
        _ => Format::OpenaiResponses,
    }
}

pub fn plan_defaults(id: &str) -> (&'static str, Format, &'static str) {
    match id {
        "claude" => ("Anthropic", Format::Anthropic, "https://api.anthropic.com/v1"),
        "antigravity" => ("Google Gemini", Format::Gemini, "https://generativelanguage.googleapis.com/v1beta"),
        _ => ("OpenAI", Format::OpenaiResponses, "https://api.openai.com/v1"),
    }
}

fn leave_plan(cloud: crate::cloud::Cloud, app: App, id: &'static str) {
    spawn_local(async move {
        if let Err(e) = cloud::link("POST", &format!("agents/{id}/disconnect")).await {
            app.toast(e.unwrap_or_else(|| "Caius Link is not running on this device.".into()));
        }
        cloud.look().await;
        app.settle_model();
    });
}

#[component]
fn Plans() -> impl IntoView {
    let app = expect_context::<App>();
    let cloud = app.cloud;
    view! {
        <section class="rows-card" aria-label="Subscriptions">
            {PLANS.into_iter().map(|(id, name, what, art)| {
                let on = move || bridge::android() && app.cloud.providers.with(|v| v.iter().any(|p| p.format == plan_format(id)));
                let me = Memo::new(move |_| cloud.link.with(|l| l.as_ref()?["agents"].as_array()?.iter().find(|a| a["id"] == id).cloned()));
                let link_on = move || me.with(|m| m.as_ref().is_some_and(|m| m["signed_in"] == true));
                let sub = move || if bridge::android() {
                    if on() {
                        let names: Vec<String> = app.cloud.providers.with(|v| v.iter().filter(|p| p.format == plan_format(id)).map(|p| p.name.clone()).collect());
                        format!("Connected on this device: {}", names.join(", "))
                    } else { what.to_string() }
                } else {
                    match me.get() {
                        Some(m) if m["signed_in"] == true => {
                            let (who, plan) = (s(&m, "account"), s(&m, "plan"));
                            let who = if who.is_empty() { "Connected".to_string() } else { format!("Connected as {who}") };
                            let plan = plan.chars().next().map(|c| c.to_uppercase().to_string() + &plan[c.len_utf8()..]);
                            plan.map_or(who.clone(), |p| format!("{who} \u{b7} {p}"))
                        }
                        Some(m) if m["doing"] == "install" => "Installing\u{2026}".into(),
                        Some(m) if m["doing"] == "login" => "Finish signing in in your browser".into(),
                        _ => what.to_string(),
                    }
                };
                view! {
                    <div class="acc-row">
                        <span class="acc-icon"><svg viewBox="0 0 24 24" aria-hidden="true" inner_html=art></svg></span>
                        <span class="acc-text"><strong>{name}</strong><small>{sub}</small></span>
                        {move || {
                            let connected = if bridge::android() { on() } else { link_on() };
                            if connected {
                                if bridge::android() {
                                    view! { <button class="pill go" on:click=move |_| app.sheet.set(Some(Sheet::Plan(id)))>"Manage"</button> }.into_any()
                                } else {
                                    view! { <button class="pill off" on:click=move |_| leave_plan(cloud, app, id)>"Disconnect"</button> }.into_any()
                                }
                            } else {
                                view! { <button class="pill go" on:click=move |_| app.sheet.set(Some(Sheet::Plan(id)))>"Connect"</button> }.into_any()
                            }
                        }}
                    </div>
                }
            }).collect_view()}
        </section>
    }
}

#[component]
fn KeyBox() -> impl IntoView {
    let app = expect_context::<App>();
    let key = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let told = RwSignal::new(None::<String>);
    let add = move |e: leptos::ev::SubmitEvent| {
        e.prevent_default();
        let k = key.get_untracked().trim().to_string();
        if k.is_empty() || busy.get_untracked() {
            return;
        }
        // A key is only sent to a company it names. Otherwise the user says whose it is.
        if caius_wire::detect(&k).is_none() {
            key.set(String::new());
            return app.sheet.set(Some(Sheet::Custom(k)));
        }
        busy.set(true);
        told.set(None);
        spawn_local(async move {
            let r = cloud::call("ai/add", Some(json!({"auto": true, "key": k}))).await;
            busy.set(false);
            match r {
                Ok(v) => {
                    key.set(String::new());
                    app.toast(format!("{} is connected.", s(&v, "name")));
                    app.cloud.load().await;
                    app.settle_model();
                }
                Err(e) => told.set(Some(e)),
            }
        });
    };
    let ready = move || !key.with(|k| k.trim().is_empty()) && !busy.get();
    view! {
        <section class="rows-card keybox">
            <form on:submit=add>
                <label class="keyfield"><Icon name="key"/><input type="password" aria-label="API key" placeholder="Paste an API key" autocomplete="off" spellcheck="false" prop:value=key on:input=move |e| { told.set(None); key.set(event_target_value(&e)) }/></label>
                <button class="wide-pill" type="submit" disabled=move || !ready()>{move || if busy.get() { "Checking\u{2026}" } else { "Add key" }}</button>
                {move || told.get().map(|e| view! { <p class="bad" role="alert">{e}</p> })}
            </form>
            <button class="acc-link" on:click=move |_| app.sheet.set(Some(Sheet::Custom(String::new())))><Icon name="server"/><span class="text">"Custom provider"</span><Icon name="right"/></button>
        </section>
    }
}

/// The models a local server lists now.
async fn local_models(p: &Provider) -> Result<Value, String> {
    if bridge::android() {
        return cloud::call("local/models", Some(json!({"base": p.base, "key": p.key}))).await;
    }
    let port = p.base.split("/local/").nth(1).and_then(|r| r.split('/').next());
    let gone = || format!("{} does not answer. Is it running on this device?", p.name);
    let mut h = vec![];
    if p.base.starts_with(LINK) {
        h.push(("authorization", format!("Bearer {}", cloud::code())));
        if !p.key.is_empty() {
            h.push(("x-local-key", p.key.clone()));
        }
    } else if !p.key.is_empty() {
        h.push(("authorization", format!("Bearer {}", p.key)));
    }
    let url = match port {
        Some(port) => format!("{LINK}/local/{port}/v1/models"),
        None => caius_wire::models_url(p.format, &p.base),
    };
    let r = cloud::fetch(&url, "GET", &h, None, None).await.map_err(|_| gone())?;
    let v: Value = serde_json::from_str(&cloud::text(&r).await).unwrap_or_default();
    if !r.ok() {
        return Err(caius_wire::trouble(&v).unwrap_or_else(gone));
    }
    serde_json::to_value(caius_wire::models(p.format, &v)).map_err(|e| e.to_string())
}

/// Save a server of this device with the models it lists.
pub async fn add_local(app: App, name: &str, port: u16, key: String, through_link: bool) -> Result<(), String> {
    let base = if through_link && !bridge::android() {
        format!("{LINK}/local/{port}/v1")
    } else {
        format!("http://127.0.0.1:{port}/v1")
    };
    let mut p = Provider {
        id: String::new(),
        name: name.into(),
        format: Format::OpenaiChat,
        base,
        local: true,
        tail: String::new(),
        key,
        models: vec![],
    };
    if let Some(old) = app.cloud.providers.with_untracked(|v| v.iter().find(|x| x.local && x.name == name).cloned()) {
        p.id = old.id;
    }
    let mut models = local_models(&p).await?;
    if let Some(m) = models.as_array_mut() {
        // OmniRoute chooses by itself behind this name.
        if port == 20128 {
            m.retain(|m| m["id"] != "auto");
            m.insert(0, json!({"id": "auto", "context": 128_000, "thinks": false, "on": true}));
        }
        if m.is_empty() {
            return Err(format!("{name} runs, but it has no model yet. Download one in {name} first."));
        }
    }
    let v = json!({"id": p.id, "name": name, "format": p.format, "base": p.base, "key": p.key, "local": true, "models": models});
    let made = cloud::call("ai/add", Some(v)).await?;
    app.cloud.load().await;
    let first = made["models"].as_array().and_then(|m| m.iter().find(|m| m["on"] == true)).map(|m| s(m, "id"));
    if let Some(m) = first {
        app.use_model(s(&made, "id"), m);
    }
    Ok(())
}

#[component]
fn ProviderCard(p: Provider, open: RwSignal<HashSet<String>>) -> impl IntoView {
    let app = expect_context::<App>();
    let (armed, busy) = (RwSignal::new(false), RwSignal::new(false));
    let id = StoredValue::new(p.id.clone());
    // Kept by the page, not by the card: a switched model re-draws the cards, and the list stays open.
    let all = Memo::new(move |_| open.with(|s| s.contains(&id.get_value())));
    let all_set = move |on: bool| {
        let key = id.get_value();
        open.update(|s| {
            if on {
                s.insert(key);
            } else {
                s.remove(&key);
            }
        });
    };
    let me = StoredValue::new(p.clone());
    let done = move |r: Result<Value, String>| async move {
        match r {
            Ok(_) => {
                app.cloud.load().await;
                app.settle_model();
            }
            Err(e) => app.toast(e),
        }
        let _ = busy.try_set(false);
    };
    let refresh = move |_| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            let mut v = json!({"id": id.get_value()});
            if me.with_value(|p| p.local) {
                match local_models(&me.get_value()).await {
                    Ok(m) => v["models"] = m,
                    Err(e) => return done(Err(e)).await,
                }
            }
            done(cloud::call("ai/refresh", Some(v)).await).await;
        });
    };
    let remove = move |_| {
        if !armed.get_untracked() {
            return armed.set(true);
        }
        spawn_local(async move { done(cloud::call("ai/remove", Some(json!({"id": id.get_value()}))).await).await });
    };
    let switch = move |model: String, on: bool| {
        // Shown at once. The server follows.
        app.cloud.providers.update(|v| {
            if let Some(m) =
                v.iter_mut().find(|p| p.id == id.get_value()).and_then(|p| p.models.iter_mut().find(|m| m.id == model))
            {
                m.on = on;
            }
        });
        app.settle_model();
        spawn_local(async move {
            if let Err(e) =
                cloud::call("ai/switch", Some(json!({"id": id.get_value(), "model": model, "on": on}))).await
            {
                app.toast(e);
            }
        });
    };
    let where_ = if p.base.starts_with(LINK) { "This device, through Caius Link".to_string() } else { p.base.clone() };
    let key = if p.tail.is_empty() { "No key needed".into() } else { format!("Key ending in {}", p.tail) };
    let (n, count) = (p.name.clone(), p.models.len());
    let mut models = p.models;
    // What is switched on comes first.
    models.sort_by_key(|m| !m.on);
    view! {
        <section class="rows-card provider" aria-label=n>
            <div class="acc-row"><Icon name=if p.local { "chip" } else { "key" }/>
                <span class="acc-text"><span class="name">{p.name}</span><small>{format!("{where_} \u{b7} {key} \u{b7} Active")}</small></span>
                <button class="ib" class:spin=busy aria-label="Look for new models" title="Look for new models" on:click=refresh><Icon name="refresh"/></button>
                <button class="ib danger" aria-label=move || if armed.get() { "Click again to remove" } else { "Remove" } title="Remove" on:blur=move |_| armed.set(false) on:click=remove><Icon name="trash"/>{move || armed.get().then_some("Remove?")}</button>
            </div>
            {move || models.iter().take(if all.get() { usize::MAX } else { 6 }).map(|m| {
                let name = m.id.clone();
                view! {
                    <label class="acc-row model-row"><span class="acc-text"><span class="name">{m.id.clone()}</span><small>{format!("{} \u{b7} {}", size(m.context), if m.thinks { "Can think first" } else { "No thinking levels" })}</small></span>
                        <input class="toggle" type="checkbox" role="switch" prop:checked=m.on on:change=move |e| switch(name.clone(), event_target_checked(&e))/></label>
                }
            }).collect_view()}
            {move || (count > 6 && !all.get()).then(|| view! { <button class="acc-link more-models" on:click=move |_| all_set(true)><span class="text">{format!("Show all {count} models")}</span><Icon name="down"/></button> })}
        </section>
    }
}

/// Servers that run on this device.
#[component]
fn LocalAi() -> impl IntoView {
    let app = expect_context::<App>();
    let cloud = app.cloud;
    let found = RwSignal::new(None::<Vec<(String, u16, bool)>>);
    let busy = RwSignal::new(false);
    let told = RwSignal::new(None::<String>);
    let scan = move |_| {
        busy.set(true);
        told.set(None);
        spawn_local(async move {
            let mut out: Vec<(String, u16, bool)> = vec![];
            if bridge::android() {
                match cloud::call("local/scan", Some(json!({}))).await {
                    Ok(v) => {
                        out = v["servers"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|s| {
                                (
                                    s["name"].as_str().unwrap_or("Server").to_string(),
                                    s["port"].as_u64().unwrap_or(11434) as u16,
                                    false,
                                )
                            })
                            .collect();
                        if out.is_empty() {
                            told.set(Some("No local AI server answered on this phone. Start Ollama or llama.cpp on this device (for example in Termux on port 11434), or type its address below.".into()));
                        }
                    }
                    Err(e) => told.set(Some(e)),
                }
                found.set(Some(out));
                busy.set(false);
                return;
            }
            if cloud.look().await {
                let up = cloud.link.with_untracked(|l| l.as_ref().map(|l| l["local"].clone())).unwrap_or_default();
                out.extend(
                    LOCAL
                        .iter()
                        .filter(|(port, _)| up.as_array().is_some_and(|a| a.iter().any(|x| x["port"] == *port)))
                        .map(|(p, n)| (n.to_string(), *p, true)),
                );
            } else {
                for (port, name) in LOCAL.iter().filter(|l| l.0 != 20128) {
                    let ok = cloud::fetch(&format!("http://127.0.0.1:{port}/v1/models"), "GET", &[], None, None)
                        .await
                        .is_ok_and(|r| r.ok());
                    if ok {
                        out.push((name.to_string(), *port, false));
                    }
                }
            }
            if out.is_empty() {
                told.set(Some("Nothing answered. Start Ollama or LM Studio on this device. If it already runs, start Caius Link too: it lets this page reach it without extra settings.".into()));
            }
            found.set(Some(out));
            busy.set(false);
        });
    };
    let add = move |name: String, port: u16, through: bool| {
        spawn_local(async move {
            match add_local(app, &name, port, String::new(), through).await {
                Ok(()) => app.toast(format!("{name} is connected.")),
                Err(e) => told.set(Some(e)),
            }
        });
    };
    let omni = move || cloud.link.with(|l| l.as_ref().is_some_and(|l| l["omniroute"]["running"] == true));
    view! {
        <section class="rows-card" aria-label="Local AI">
            <div class="acc-row"><span class="acc-icon"><Icon name="route"/></span>
                <span class="acc-text"><strong>"OmniRoute"</strong><small>{move || if omni() { "Running on this device" } else { "Free models from many companies behind one address. Set up with one tap." }}</small></span>
                <button class="pill go" on:click=move |_| app.sheet.set(Some(Sheet::Omni))>{move || if bridge::android() { "Open".to_string() } else if omni() { "Open".to_string() } else { "Set up".to_string() }}</button></div>
            <div class="acc-row"><span class="acc-icon"><Icon name="chip"/></span>
                <span class="acc-text"><strong>"Ollama, LM Studio and others"</strong><small>"Models that run on this device. Your chats stay here."</small></span>
                <button class="pill" disabled=busy on:click=scan>{move || if busy.get() { "Looking\u{2026}" } else { "Find" }}</button></div>
            {move || found.get().map(|v| v.into_iter().map(|(name, port, through)| view! {
                <div class="acc-row found"><span class="acc-text"><span class="name">{name.clone()}</span><small>{format!("Answers at 127.0.0.1:{port}")}</small></span><button class="pill go" on:click={ let n = name.clone(); move |_| add(n.clone(), port, through) }>"Add"</button></div>
            }).collect_view())}
            {bridge::android().then(|| {
                let addr = RwSignal::new(String::new());
                view! {
                    <div class="local-add">
                        <label>"Add a model server on your Wi-Fi or in Termux"<input inputmode="url" placeholder="http://192.168.1.50:11434/v1" prop:value=addr on:input=move |e| addr.set(event_target_value(&e))/></label>
                        <button class="pill" on:click=move |_| {
                            let b = addr.get_untracked().trim().to_string();
                            if b.is_empty() { return; }
                            spawn_local(async move {
                                match cloud::call("ai/add", Some(json!({"format": caius_wire::Format::OpenaiChat, "name": b.clone(), "base": b, "key": "", "local": true}))).await {
                                    Ok(_) => { app.cloud.load().await; app.settle_model(); addr.set(String::new()); app.toast("Local model added."); }
                                    Err(e) => told.set(Some(e)),
                                }
                            });
                        }>"Add"</button>
                    </div>
                }
            })}
            {move || told.get().map(|t| view! { <p class="soft told" role="status">{t}</p> })}
        </section>
    }
}

#[component]
pub fn Account() -> impl IntoView {
    let app = expect_context::<App>();
    let cloud = app.cloud;
    spawn_local(async move { cloud.load().await });
    let expanded = RwSignal::new(HashSet::<String>::new());
    view! {
        <main class="page sheet-page account">
            <Top page=Page::Account/>
            <h2 class="cap">"Subscriptions"</h2>
            <p class="soft">"Connect your Claude, ChatGPT or Google AI subscription."</p>
            <Plans/>
            <h2 class="cap">"Models & API keys"</h2>
            <p class="soft">"Add an API key from a model provider. Its newest models appear here, and the ones you switch on show in the model menu."</p>
            <KeyBox/>
            {move || match cloud.ready.get() {
                None => view! { <div class="skel"></div> }.into_any(),
                Some(Err(e)) => view! { <p class="bad" role="alert">{e}</p> }.into_any(),
                Some(Ok(())) => cloud.providers.get().into_iter().map(|p| view! { <ProviderCard p=p open=expanded/> }).collect_view().into_any(),
            }}
            <p class="soft sealed"><Icon name="shield"/>"Keys are encrypted with AES-256. The key that opens them is made from a cookie only this browser has, so nobody can read them from the database."</p>
            <h2 class="cap">"Local AI"</h2>
            <p class="soft">"Use models on this device, or let Caius set up a free gateway for you."</p>
            <LocalAi/>
            <h2 class="cap">"You"</h2>
            <section class="rows-card you-card">
                <label class="acc-row"><span class="acc-text"><strong>"Your name"</strong><small>"Shown at the bottom of the sidebar"</small></span>
                    <input class="short" maxlength="40" prop:value=app.name on:input=move |e| { app.set_name(event_target_value(&e)) }/></label>
                <div class="acc-row"><span class="acc-text"><strong>"Your chats"</strong><small>"Save them as one Markdown file"</small></span>
                    <button class="pill" on:click=move |_| files::save_all(app)>"Download"</button></div>
            </section>
        </main>
    }
}

/// The frame of a sheet: title, close, content.
#[component]
pub fn Full(title: String, children: Children) -> impl IntoView {
    let app = expect_context::<App>();
    let label = title.clone();
    view! {
        <div class="full-sheet" role="dialog" aria-modal="true" aria-label=label>
            <div class="full-in">
                <header><h1>{title}</h1><button class="round" aria-label="Close" on:click=move |_| app.sheet.set(None)><Icon name="close"/></button></header>
                {children()}
            </div>
        </div>
    }
}

#[component]
pub fn Custom(key: String, #[prop(optional)] preset: Option<(Format, &'static str, &'static str)>) -> impl IntoView {
    let app = expect_context::<App>();
    let (f0, n0, b0) = preset.unwrap_or((Format::OpenaiChat, "", ""));
    let format = RwSignal::new(f0);
    let (name, base, key_now) =
        (RwSignal::new(n0.to_string()), RwSignal::new(b0.to_string()), RwSignal::new(key.clone()));
    let (model, context) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let (shown, more, busy) = (RwSignal::new(false), RwSignal::new(false), RwSignal::new(false));
    let told = RwSignal::new(None::<String>);
    let ready = move || !base.with(|b| b.trim().is_empty()) && !busy.get();
    let save = move |e: leptos::ev::SubmitEvent| {
        e.prevent_default();
        if !ready() {
            return;
        }
        busy.set(true);
        told.set(None);
        let digits: String =
            context.get_untracked().to_lowercase().replace('k', "000").chars().filter(char::is_ascii_digit).collect();
        let v = json!({
            "format": format.get_untracked(), "name": name.get_untracked(), "base": base.get_untracked(), "key": key_now.get_untracked(),
            "model": model.get_untracked().trim(), "context": digits.parse::<u32>().unwrap_or(0),
        });
        spawn_local(async move {
            match cloud::call("ai/add", Some(v)).await {
                Ok(v) => {
                    app.cloud.load().await;
                    app.settle_model();
                    app.toast(format!("{} is connected.", s(&v, "name")));
                    app.sheet.set(None);
                }
                Err(e) => {
                    if e.contains("no models") {
                        more.set(true);
                    }
                    told.set(Some(e));
                    busy.set(false);
                }
            }
        });
    };
    view! {
        <Full title="Custom provider".into()>
            <p class="soft lead">{if key.is_empty() { "Connect a model using its public HTTPS address." } else { "Your key does not say which company made it. Tell Caius where it belongs, so it is sent nowhere else." }}</p>
            <form class="custom" on:submit=save>
                <p class="cap" id="api-format">"API format"</p>
                <div class="rows-card" role="radiogroup" aria-labelledby="api-format">
                    {Format::ALL.into_iter().map(|f| {
                        let (maker, api) = f.label();
                        view! { <button type="button" class="acc-row choice" role="radio" aria-checked=move || (format.get() == f).to_string() on:click=move |_| format.set(f)><span class="acc-text"><b>{maker}</b>" "{api}</span><span class="radio"><Icon name="check"/></span></button> }
                    }).collect_view()}
                </div>
                <div class="rows-card fields">
                    <label>"Provider name"<input placeholder="My provider" maxlength="60" prop:value=name on:input=move |e| name.set(event_target_value(&e))/></label>
                    <label>"Base URL"<input inputmode="url" required autocomplete="off" spellcheck="false" placeholder=move || format.get().example() prop:value=base on:input=move |e| base.set(event_target_value(&e))/></label>
                    <label>"API key"<span class="with-eye"><input type=move || if shown.get() { "text" } else { "password" } autocomplete="off" spellcheck="false" placeholder="Paste an API key" prop:value=key_now on:input=move |e| key_now.set(event_target_value(&e))/>
                        <button type="button" class="ib" aria-label=move || if shown.get() { "Hide the key" } else { "Show the key" } on:click=move |_| shown.update(|s| *s = !*s)>{move || view! { <Icon name=if shown.get() { "eye-off" } else { "eye" }/> }}</button></span></label>
                </div>
                <div class="rows-card">
                    <button type="button" class="acc-link fold" aria-expanded=move || more.get().to_string() on:click=move |_| more.update(|m| *m = !*m)><span class="text">"Model and context"</span><span class="soft">"Optional"</span><Icon name="down"/></button>
                    {move || more.get().then(|| view! { <div class="fields in">
                        <label>"Model name"<input placeholder="Only if the provider has no list" autocomplete="off" spellcheck="false" prop:value=model on:input=move |e| model.set(event_target_value(&e))/></label>
                        <label>"Context size in tokens"<input placeholder="128K" inputmode="numeric" prop:value=context on:input=move |e| context.set(event_target_value(&e))/></label>
                    </div> })}
                </div>
                <p class="soft sealed"><Icon name="shield"/>"Only connect providers you trust. Your key and requests go to this address."</p>
                {move || told.get().map(|e| view! { <p class="bad" role="alert">{e}</p> })}
                <button class="wide-pill" type="submit" disabled=move || !ready()>{move || if busy.get() { "Connecting\u{2026}" } else { "Connect provider" }}</button>
            </form>
        </Full>
    }
}

/// How one kind of device starts Caius Link.
#[derive(Clone, Copy, PartialEq)]
enum Os {
    Windows,
    Mac,
    Linux,
    Android,
    Ios,
}

fn this_os() -> Os {
    let ua = window().navigator().user_agent().unwrap_or_default();
    let touch = js_sys::Reflect::get(&window().navigator(), &"maxTouchPoints".into())
        .ok()
        .and_then(|n| n.as_f64())
        .unwrap_or(0.0)
        > 1.0;
    if ua.contains("Android") {
        Os::Android
    } else if ua.contains("iPhone") || ua.contains("iPad") || (ua.contains("Macintosh") && touch) {
        Os::Ios
    } else if ua.contains("Windows") {
        Os::Windows
    } else if ua.contains("Mac") {
        Os::Mac
    } else {
        Os::Linux
    }
}

/// Bring Caius Link onto this device and notice when it runs. Ends by itself.
#[component]
pub fn LinkSetup() -> impl IntoView {
    let app = expect_context::<App>();
    let cloud = app.cloud;
    let os = RwSignal::new(this_os());
    let (copied, began) = (RwSignal::new(false), RwSignal::new(false));
    let origin = window().location().origin().unwrap_or_default();
    let line = StoredValue::new(format!("curl -fsSL \"{origin}/setup/unix?code={}\" | sh", cloud::code()));
    // Ask from time to time whether the helper has arrived. Asking also brings up the browser's
    // question whether this page may reach the device, so it starts only after a tap.
    spawn_local(async move {
        while os.try_get_untracked().is_some() {
            if began.try_get_untracked() == Some(true) && cloud.look().await {
                return;
            }
            TimeoutFuture::new(1800).await;
        }
    });
    let copy = move |_| {
        began.set(true);
        let done = window().navigator().clipboard().write_text(&line.get_value());
        spawn_local(async move { copied.set(wasm_bindgen_futures::JsFuture::from(done).await.is_ok()) });
    };
    let paste = move || {
        view! {
            <div class="copyline"><code>{line.get_value()}</code><button class="btn" on:click=copy>{move || if copied.get() { "Copied" } else { "Copy" }}</button></div>
        }
    };
    let all = [(Os::Windows, "Windows"), (Os::Mac, "Mac"), (Os::Linux, "Linux"), (Os::Android, "Android")];
    view! {
        {bridge::framed().then(|| { let here = window().location().href().unwrap_or_default(); view! {
            <p class="through warn"><Icon name="shield"/><span>"Browsers do not let an embedded page reach your device. "<a href=here target="_blank" rel="noopener">"Open Caius in its own tab"</a>" and continue there."</span></p>
        } })}
        <div class="seg os" role="group" aria-label="Your device">{all.into_iter().map(|(o, n)| view! { <button aria-pressed=move || (os.get() == o).to_string() on:click=move |_| os.set(o)>{n}</button> }).collect_view()}</div>
        {move || match os.get() {
            Os::Ios => view! { <p>"iPhones and iPads do not allow programs like this. Open Caius on a computer or an Android device to set it up there."</p> }.into_any(),
            Os::Windows => view! {
                <ol class="how"><li><span>"Download the setup file."</span><a class="btn go" href=format!("/setup/windows?code={}", cloud::code()) download="Caius Setup.cmd" on:click=move |_| began.set(true)><Icon name="download"/>"Caius Setup.cmd"</a></li>
                    <li><span>"Open it. If Windows warns you about an unknown app, choose More info, then Run anyway. You see this because Caius is not signed yet."</span></li></ol>
            }.into_any(),
            Os::Mac => view! { <ol class="how"><li><span>"Open Terminal: press \u{2318} and Space, type Terminal, press Enter."</span></li><li><span>"Paste this line and press Enter."</span>{paste()}</li></ol> }.into_any(),
            Os::Linux => view! { <ol class="how"><li><span>"Open a terminal, paste this line and press Enter."</span>{paste()}</li></ol> }.into_any(),
            Os::Android => view! { <ol class="how"><li><span>"Install Termux. The version in the Play Store is too old, so take it from "<a href="https://f-droid.org/packages/com.termux/" target="_blank" rel="noopener">"F-Droid"</a>"."</span></li><li><span>"Open Termux, paste this line and press Enter."</span>{paste()}</li><li><span>"Come back here and keep Termux open."</span></li></ol> }.into_any(),
        }}
        {move || began.get().then(|| view! { <p class="waiting" role="status"><span class="dot"></span>"Waiting for this device. If your browser asks whether Caius may reach other apps on it, allow it."</p> })}
        <p class="soft fine">"Caius Link is a small program made for this. It listens on this device only and answers only this website, with a code that only this browser has."</p>
    }
}

/// Connect a plan through its maker's own program.
#[component]
pub fn Plan(id: &'static str) -> AnyView {
    if bridge::android() {
        return android_plan(id);
    }
    plan_desktop(id)
}

fn plan_desktop(id: &'static str) -> AnyView {
    let app = expect_context::<App>();
    let cloud = app.cloud;
    let (_, name, _, _) = PLANS.into_iter().find(|p| p.0 == id).unwrap_or(PLANS[0]);
    let maker = match id {
        "claude" => "Anthropic",
        "codex" => "OpenAI",
        _ => "Google",
    };
    let up = Memo::new(move |_| cloud.link.with(Option::is_some));
    let me = Memo::new(move |_| {
        cloud
            .link
            .with(|l| l.as_ref()?["agents"].as_array()?.iter().find(|a| a["id"] == id).cloned())
            .unwrap_or_default()
    });
    let asked = RwSignal::new(false);
    let start = move || {
        asked.set(true);
        spawn_local(async move {
            if let Err(Some(e)) = cloud::link("POST", &format!("agents/{id}/connect")).await {
                app.toast(e);
            }
            // Follow the installation and the sign-in until they end.
            while up.try_get_untracked().is_some() {
                TimeoutFuture::new(1500).await;
                cloud.look().await;
                let Some(m) = me.try_get_untracked() else { return };
                if m["signed_in"] == true {
                    app.settle_model();
                    app.toast(format!("{name} is connected."));
                    if let Some(first) = m["models"][0].as_str() {
                        app.use_model(format!("link-{id}"), first.into());
                    }
                    return app.sheet.set(None);
                }
                if s(&m, "doing").is_empty() && !s(&m, "error").is_empty() {
                    return asked.set(false);
                }
            }
        });
    };
    spawn_local(async move {
        if bridge::recall("linked").is_some() {
            cloud.look().await;
        }
    });
    view! {
        <Full title=format!("Connect {name}")>
            <p class="soft lead">{format!("{name} runs on your own computer, as {maker}\u{2019}s official program. You sign in on {maker}\u{2019}s page, and the sign-in stays in that program: Caius never sees or stores it.")}</p>
            {move || if !up.get() { view! { <h2>"First, start Caius Link"</h2><LinkSetup/> }.into_any() } else {
                let m = me.get();
                let (doing, url, error) = (s(&m, "doing"), s(&m, "url"), s(&m, "error"));
                let step = match doing.as_str() {
                    "install" => format!("Installing {name} from {maker}. This can take a minute."),
                    "login" => format!("Sign in on the page of {maker} that has just opened."),
                    _ if m["installed"] == true => format!("{name} is installed on this computer. Sign in to use your plan."),
                    _ => format!("{name} is not installed yet. Caius installs it with {maker}\u{2019}s own installer and then opens the sign-in."),
                };
                view! {
                    <section class="rows-card step-card"><p>{step}</p>
                        {(!error.is_empty()).then(|| view! { <p class="bad" role="alert">{error}</p> })}
                        {if asked.get() && !doing.is_empty() { view! { <p class="waiting" role="status"><span class="dot"></span>{if doing == "login" { "Waiting for you to finish signing in." } else { "Working\u{2026}" }}</p> }.into_any() }
                            else { view! { <button class="wide-pill" on:click=move |_| start()>{format!("Sign in with {maker}")}</button> }.into_any() }}
                        {(!url.is_empty() && doing == "login").then(|| view! { <a class="btn" href=url target="_blank" rel="noopener">"The page did not open? Open it here"</a> })}
                    </section>
                    <p class="soft fine">{format!("Chats with a plan answer in words and can make artifacts. Your files and connected apps need an API key or a local model. What {name} may be used for is up to {maker}\u{2019}s terms.")}</p>
                }.into_any()
            }}
        </Full>
    }.into_any()
}

fn android_plan(id: &'static str) -> AnyView {
    let app = expect_context::<App>();
    let name = PLANS.iter().find(|p| p.0 == id).map(|p| p.1).unwrap_or("Plan");
    let (maker, format, default_base) = plan_defaults(id);
    let (key, busy, told) = (RwSignal::new(String::new()), RwSignal::new(false), RwSignal::new(None::<String>));
    let (omni_busy, omni_told) = (RwSignal::new(false), RwSignal::new(None::<String>));
    let (copied, connected) = (RwSignal::new(false), RwSignal::new(false));
    let cmd_text = "pkg install -y nodejs python build-essential\nnpm install -g omniroute\nomniroute".to_string();

    let save_key = move |_| {
        let k = key.get_untracked().trim().to_string();
        if k.is_empty() || busy.get_untracked() {
            return;
        }
        busy.set(true);
        told.set(None);
        spawn_local(async move {
            let r =
                cloud::call("ai/add", Some(json!({"format": format, "name": maker, "base": default_base, "key": k})))
                    .await;
            busy.set(false);
            match r {
                Ok(v) => {
                    key.set(String::new());
                    app.cloud.load().await;
                    app.settle_model();
                    connected.set(true);
                    app.toast(format!("{} is connected on this phone.", s(&v, "name")));
                    app.sheet.set(None);
                }
                Err(e) => told.set(Some(e)),
            }
        });
    };
    let connect_omni = move |_| {
        omni_busy.set(true);
        omni_told.set(None);
        spawn_local(async move {
            let res = cloud::call("local/models", Some(json!({"base": "http://127.0.0.1:20128/v1", "key": ""}))).await;
            omni_busy.set(false);
            match res {
                Ok(m) => {
                    let mut models = m.as_array().cloned().unwrap_or_default();
                    models.retain(|x| x["id"] != "auto");
                    models.insert(0, json!({"id": "auto", "context": 128000, "thinks": false, "on": true}));
                    match cloud::call("ai/add", Some(json!({"name": "OmniRoute", "format": caius_wire::Format::OpenaiChat, "base": "http://127.0.0.1:20128/v1", "key": "", "local": true, "models": models}))).await {
                        Ok(v) => {
                            app.cloud.load().await;
                            app.settle_model();
                            app.use_model(s(&v, "id"), "auto".into());
                            omni_told.set(Some(format!("{} is connected through OmniRoute on this phone.", s(&v, "name"))));
                            app.sheet.set(None);
                        }
                        Err(e) => omni_told.set(Some(e)),
                    }
                }
                Err(_) => omni_told.set(Some("OmniRoute is not answering at 127.0.0.1:20128 yet. Run the commands in Termux, leave Termux open, then tap here again.".into())),
            }
        });
    };
    let copy = {
        let cmd = cmd_text.clone();
        move |_| {
            copied.set(true);
            let done = window().navigator().clipboard().write_text(&cmd);
            spawn_local(async move {
                let _ = wasm_bindgen_futures::JsFuture::from(done).await;
            });
        }
    };

    view! {
        <Full title=format!("Connect {name}")>
            <p class="soft lead">"Everything runs on this phone. Choose how you want {name} to answer your messages."</p>

            <section class="rows-card" style="padding:16px">
                <h2 style="margin-top:0">"Use your subscription on this phone"</h2>
                <p class="soft" style="font-size:14px">
                    {format!("Plans like {name} sign in on the company's own website. On Android the clean way to do that on the phone itself is OmniRoute: it runs in Termux, shows the official sign-in in your browser, and gives Caius one local address. Caius never sees your plan's password or token.")}
                </p>
                <ol class="how">
                    <li><span>"Install Termux from F-Droid (Google Play's build is too old)."</span>
                        <button class="btn small" on:click=move |_| bridge::open_page("https://f-droid.org/packages/com.termux/")>"Open Termux on F-Droid"</button></li>
                    <li><span>"Open Termux and run these lines one after another. Keep Termux open while you use your plan."</span>
                        <div class="copyline"><code style="white-space:pre">{cmd_text.clone()}</code><button class="btn small" on:click=copy>{move || if copied.get() { "Copied" } else { "Copy" }}</button></div></li>
                    <li><span>"Open OmniRoute in your browser, go to Providers, find the plan and sign in on its official page."</span>
                        <button class="btn small" on:click=move |_| bridge::open_page("http://127.0.0.1:20128/dashboard")>"Open OmniRoute dashboard"</button></li>
                    <li><span>"Once it is running on this phone, connect it to Caius here."</span>
                        <button class="wide-pill" disabled=omni_busy on:click=connect_omni>{move || if omni_busy.get() { "Checking\u{2026}" } else { "Connect OmniRoute on this phone" }}</button></li>
                </ol>
                {move || omni_told.get().map(|t| view! { <p class="soft" role="status">{t}</p> })}
            </section>

            <section class="rows-card" style="padding:16px">
                <h2 style="margin-top:0">"Or use an {maker} API key right now"</h2>
                <p class="soft" style="font-size:14px">"Works immediately on this phone, with no Termux. Chats and tools can use your connected apps too. Your key is encrypted with Android Keystore."</p>
                <input type="password" placeholder="Paste your API key" aria-label="API key" autocomplete="off" prop:value=key on:input=move |e| key.set(event_target_value(&e)) style="margin-bottom:12px;min-height:50px"/>
                <button class="wide-pill" disabled=busy on:click=save_key>{move || if busy.get() { "Checking\u{2026}" } else { "Add key and connect" }}</button>
                {move || told.get().map(|e| view! { <p class="bad" role="alert">{e}</p> })}
                <div style="margin-top:10px"><button class="btn small quiet" on:click=move |_| app.sheet.set(Some(Sheet::CustomPreset(format, maker, default_base)))>"More options (custom URL, model and context)"</button></div>
            </section>
            {move || connected.get().then(|| view! { <p class="good">"Connected."</p> })}
        </Full>
    }
    .into_any()
}

#[component]
pub fn Sheets() -> impl IntoView {
    let app = expect_context::<App>();
    move || {
        app.sheet.get().map(|s| match s {
            Sheet::Custom(k) => view! { <Custom key=k/> }.into_any(),
            Sheet::CustomPreset(f, n, b) => view! { <Custom key=String::new() preset=(f, n, b)/> }.into_any(),
            Sheet::Omni if bridge::android() => view! { <omni::AndroidOmni/> }.into_any(),
            Sheet::Omni => view! { <omni::Setup/> }.into_any(),
            Sheet::Plan(id) => view! { <Plan id=id/> }.into_any(),
        })
    }
}
