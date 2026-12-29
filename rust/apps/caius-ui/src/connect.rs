//! Plugins of the web version. Every person signs in to their own Composio account, and every
//! app is connected inside it. There is no key to copy: Composio's sign-in page opens in a small
//! window, and what it returns is stored encrypted on the server.
use crate::cloud;
use crate::extras::McpExtra;
use crate::icons::Icon;
use crate::plugins::AddMcp;
use crate::shell::Pop;
use crate::*;
use caius_composio::Effect as Does;
use caius_protocol::AppPermission as Perm;
use gloo_timers::future::TimeoutFuture;
use std::collections::HashMap;

/// One app of Composio's public list.
#[derive(Clone, PartialEq)]
pub struct Entry {
    pub slug: String,
    pub name: String,
    pub about: String,
    group: String,
    count: u64,
    /// 1: Composio brings the sign-in. 2: none is needed. 0: the app needs a key or an own OAuth app.
    auth: u64,
    tools: Vec<String>,
}

/// One line of the file scripts/composio-apps.mjs writes.
type Raw = (String, String, String, String, u64, u64, Vec<String>);

#[derive(Clone, PartialEq)]
pub enum Try {
    /// Composio itself asks who the user is.
    SignIn,
    Starting,
    Waiting(String),
    Cancelled,
    Failed(String),
}

const BLOCKED: &str =
    "Your browser blocked the small window. Allow pop-ups for Caius, or open Caius in its own tab, then try again.";

/// Survives visits to other pages, so a sign-in in the small window is never lost.
#[derive(Clone, Copy)]
pub struct Connect {
    pub all: RwSignal<Vec<Entry>>,
    tries: RwSignal<HashMap<String, Try>>,
    open: RwSignal<Option<String>>,
    /// Show only connections.
    mine: RwSignal<bool>,
    /// The app that goes on when the sign-in to Composio is done.
    next: RwSignal<Option<String>>,
}

const GROUPS: [&str; 9] =
    ["All", "Productivity", "Communication", "Creativity", "Business", "Development", "Finance", "Research", "Travel"];
/// (picture, words, apps)
const SETS: [(&str, &str, &[&str]); 4] = [
    (
        "googledrive",
        "Bring email, documents, and calendars together.",
        &["gmail", "googlecalendar", "googledrive", "googledocs", "googlesheets", "outlook", "one_drive"],
    ),
    (
        "slack",
        "Stay on top of team discussions and updates.",
        &["slack", "microsoft_teams", "discord", "googlemeet", "zoom"],
    ),
    (
        "notion",
        "Keep notes, tasks and plans in one place.",
        &["notion", "linear", "trello", "asana", "clickup", "todoist", "airtable"],
    ),
    ("github", "Follow issues, reviews and releases.", &["github", "gitlab", "jira", "linear", "sentry", "vercel"]),
];

impl Connect {
    pub fn new() -> Connect {
        Connect {
            all: RwSignal::default(),
            tries: RwSignal::default(),
            open: RwSignal::default(),
            mine: RwSignal::new(false),
            next: RwSignal::default(),
        }
    }
    /// The list comes from a file of this website, so searching works before anyone signs in.
    pub fn load(self) {
        if self.all.with_untracked(|a| !a.is_empty()) {
            return;
        }
        spawn_local(async move {
            let Ok(r) = cloud::fetch("/caius/apps.json", "GET", &[], None, None).await else { return };
            let raw: Vec<Raw> = serde_json::from_str(&cloud::text(&r).await).unwrap_or_default();
            self.all.set(
                raw.into_iter()
                    .map(|(slug, name, about, group, count, auth, tools)| Entry {
                        slug,
                        name,
                        about,
                        group,
                        count,
                        auth,
                        tools,
                    })
                    .collect(),
            );
        });
    }
    fn set(&self, slug: &str, t: Option<Try>) {
        self.tries.update(|m| match t {
            Some(t) => drop(m.insert(slug.into(), t)),
            None => drop(m.remove(slug)),
        });
    }
    fn is(&self, slug: &str) -> Option<Try> {
        self.tries.with(|t| t.get(slug).cloned())
    }
    fn now(&self, slug: &str) -> Option<Try> {
        self.tries.with_untracked(|t| t.get(slug).cloned())
    }
    pub fn name(&self, slug: &str) -> String {
        self.all.with(|a| a.iter().find(|e| e.slug == slug).map(|e| e.name.clone())).unwrap_or_else(|| slug.into())
    }
}

impl App {
    /// The sign-in to Composio came back.
    pub fn composio_back(self, ok: bool) {
        let c = self.connect;
        if bridge::android() {
            spawn_local(async move {
                self.cloud.load().await;
                let next = c.next.get_untracked();
                c.next.set(None);
                if ok && self.cloud.composio.with_untracked(|c| c.linked) {
                    self.toast("Your Composio account is linked.");
                    if let Some(slug) = next {
                        link(self, slug).await;
                    }
                } else if !ok && let Some(slug) = next {
                    c.set(&slug, Some(Try::Cancelled));
                }
            });
            return;
        }
        let next = c.next.get_untracked();
        c.next.set(None);
        if !ok {
            bridge::close_page();
            if let Some(slug) = next {
                c.set(&slug, Some(Try::Failed("You did not finish the sign-in to Composio.".into())));
            }
            return;
        }
        spawn_local(async move {
            self.cloud.load().await;
            self.toast("Your Composio account is linked.");
            match next {
                // The same small window goes on to the app.
                Some(slug) => link(self, slug).await,
                None => bridge::close_page(),
            }
        });
    }
    /// The small window could not finish by itself, because Caius runs inside a frame.
    pub fn composio_code(self, code: String, state: String) {
        spawn_local(async move {
            match cloud::call("composio/finish", Some(json!({"code": code, "state": state}))).await {
                Ok(_) => self.composio_back(true),
                Err(e) => {
                    self.toast(e);
                    self.composio_back(false);
                }
            }
        });
    }
}

/// Connect an app. Call it straight from a tap, or the browser blocks the small window.
fn connect(app: App, slug: String) {
    let c = app.connect;
    if matches!(c.now(&slug), Some(Try::SignIn | Try::Starting | Try::Waiting(_))) {
        return;
    }
    bridge::prepare_page();
    if !bridge::page_open() {
        return c.set(&slug, Some(Try::Failed(BLOCKED.into())));
    }
    if app.cloud.composio.with_untracked(|c| c.linked) {
        spawn_local(link(app, slug));
    } else {
        sign_in(app, Some(slug));
    }
}

/// Open Composio's own sign-in. `next` is connected afterwards.
fn sign_in(app: App, next: Option<String>) {
    let c = app.connect;
    c.next.set(next.clone());
    if let Some(s) = &next {
        c.set(s, Some(Try::SignIn));
    }
    spawn_local(async move {
        let gone = |why: String| {
            c.next.set(None);
            match &next {
                Some(s) => c.set(s, Some(Try::Failed(why))),
                None => app.toast(why),
            }
        };
        match cloud::call("composio/login", Some(json!({}))).await {
            Ok(v) => bridge::sign_in(v["url"].as_str().unwrap_or("")),
            Err(e) => {
                bridge::close_page();
                return gone(e);
            }
        }
        // If the window closes and nothing came back, stop waiting. The account may still have
        // been linked there, so that is checked first.
        for _ in 0..600 {
            TimeoutFuture::new(1000).await;
            if c.next.get_untracked() != next || app.cloud.composio.with_untracked(|c| c.linked) {
                return;
            }
            if bridge::android() {
                TimeoutFuture::new(1500).await;
                app.cloud.load().await;
                if app.cloud.composio.with_untracked(|c| c.linked) {
                    // composio_back or the user returning to Caius continues to the app itself.
                    return;
                }
                continue;
            }
            if !bridge::page_open() {
                TimeoutFuture::new(2500).await;
                app.cloud.load().await;
                if app.cloud.composio.with_untracked(|c| c.linked) {
                    c.next.set(None);
                    if let Some(s) = &next {
                        // A new window needs a new tap.
                        c.set(s, None);
                        app.toast(format!("Your Composio account is linked. Now tap {} again.", c.name(s)));
                    }
                    return;
                }
                if c.next.get_untracked() == next && !bridge::page_open() {
                    return gone("The sign-in to Composio was not finished.".into());
                }
            }
        }
    });
}

/// Get a Connect Link from the user's own account, open it, and wait until Composio says it is done.
async fn link(app: App, slug: String) {
    let c = app.connect;
    c.set(&slug, Some(Try::Starting));
    let v = match cloud::call("composio/connect", Some(json!({"slug": slug}))).await {
        Ok(v) => v,
        Err(e) => {
            bridge::close_page();
            app.cloud.load().await;
            return c.set(&slug, Some(Try::Failed(e)));
        }
    };
    let Some(url) = v["url"].as_str().map(str::to_string) else {
        bridge::close_page();
        app.cloud.load().await;
        app.toast(format!("{} is connected.", c.name(&slug)));
        return c.set(&slug, None);
    };
    c.set(&slug, Some(Try::Waiting(url.clone())));
    bridge::open_page(&url);
    // Each question is a call on the user's quota, so they become rarer.
    let mut closed = 0;
    for n in 0..60u32 {
        TimeoutFuture::new(if closed > 0 { 1500 } else { (2500 + n * 400).min(8000) }).await;
        if c.now(&slug) != Some(Try::Waiting(url.clone())) {
            return;
        }
        let r = cloud::call("composio/check", Some(json!({"slugs": [slug]}))).await;
        // The answer may have come too late: the user cancelled.
        if c.now(&slug) != Some(Try::Waiting(url.clone())) {
            return;
        }
        let one = r.ok().and_then(|v| v[0].as_object().cloned()).unwrap_or_default();
        if one.get("active") == Some(&Value::Bool(true)) {
            bridge::close_page();
            bridge::focus();
            app.cloud.load().await;
            app.toast(format!("{} is connected.", c.name(&slug)));
            return c.set(&slug, None);
        }
        if one.get("failed") == Some(&Value::Bool(true)) {
            bridge::close_page();
            return c.set(&slug, Some(Try::Failed("The app refused the sign-in.".into())));
        }
        if !bridge::page_open() && !bridge::android() {
            closed += 1;
            if closed > 3 {
                return c.set(&slug, Some(Try::Cancelled));
            }
        }
    }
    c.set(&slug, Some(Try::Failed("The sign-in link ran out before it was used.".into())));
}

fn disconnect(app: App, slug: String) {
    let c = app.connect;
    c.set(&slug, Some(Try::Starting));
    spawn_local(async move {
        let r = cloud::call("composio/disconnect", Some(json!({"slug": slug}))).await;
        app.cloud.load().await;
        match r {
            Ok(_) => {
                c.set(&slug, None);
                app.toast(format!("{} is disconnected.", c.name(&slug)));
            }
            Err(e) => c.set(&slug, Some(Try::Failed(e))),
        }
    });
}

#[component]
fn Logo(slug: String, name: String) -> impl IntoView {
    let broken = RwSignal::new(false);
    let letter = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    view! { <span class="plug-icon" aria-hidden="true">{move || if broken.get() { letter.clone().into_any() } else { view! { <img src=format!("https://logos.composio.dev/api/{slug}") alt="" loading="lazy" on:error=move |_| broken.set(true)/> }.into_any() }}</span> }
}

/// What a sign-in is doing or how it ended.
#[component]
fn Note(slug: String) -> impl IntoView {
    let c = expect_context::<App>().connect;
    move || {
        let s2 = slug.clone();
        let stop = move |_| {
            bridge::close_page();
            c.next.set(None);
            c.set(&s2, Some(Try::Cancelled));
        };
        Some(match c.is(&slug)? {
            Try::SignIn => view! { <p class="plug-note" role="status"><span class="dot"></span>"Sign in to your own Composio account in the small window. A free one is enough. "<button class="link" on:click=stop>"Cancel"</button></p> }.into_any(),
            Try::Starting => view! { <p class="plug-note" role="status"><span class="dot"></span>"Asking your Composio account\u{2026}"</p> }.into_any(),
            Try::Waiting(url) => view! { <p class="plug-note" role="status"><span class="dot"></span>"Allow the access in the small window. "<button class="link" on:click=move |_| bridge::open_page(&url)>"Open it again"</button>" or "<button class="link" on:click=stop>"cancel"</button></p> }.into_any(),
            Try::Cancelled => view! { <p class="plug-note">"Not finished. Nothing was connected."</p> }.into_any(),
            Try::Failed(e) => view! { <p class="plug-note bad" role="alert">{e}</p> }.into_any(),
        })
    }
}

#[component]
fn Line(e: Entry) -> impl IntoView {
    let app = expect_context::<App>();
    let c = app.connect;
    let slug = StoredValue::new(e.slug.clone());
    let on = Memo::new(move |_| slug.try_get_value().is_some_and(|s| app.cloud.connected().contains(&s)));
    let busy = move || {
        matches!(slug.try_get_value().and_then(|s| c.is(&s)), Some(Try::SignIn | Try::Starting | Try::Waiting(_)))
    };
    let (label, open_label) = (e.name.clone(), format!("Open {}", e.name));
    let free = e.auth == 2;
    view! {
        <article class="plug-row" data-app=e.slug.clone()>
            <button class="plug-open" aria-label=open_label on:click=move |_| c.open.set(Some(slug.get_value()))>
                <Logo slug=e.slug.clone() name=e.name.clone()/><span class="plug-text"><strong>{e.name}</strong><span>{e.about}</span></span>
            </button>
            {move || if on.get() || free { view! { <span class="plug-on" role="img" aria-label=if free { "No sign-in needed" } else { "Connected" }><Icon name="check"/></span> }.into_any() }
                else if busy() { view! { <span class="plug-on"><span class="ring"></span></span> }.into_any() }
                else { view! { <button class="plug-add" aria-label=format!("Connect {label}") on:click=move |_| connect(app, slug.get_value())><Icon name="plus"/></button> }.into_any() }}
            <Note slug=e.slug.clone()/>
        </article>
    }
}

/// Finds an app by name first, then by what it does.
fn search(all: &[Entry], q: &str, group: &str) -> Vec<Entry> {
    let q = q.trim().to_lowercase();
    let mut v: Vec<(u8, &Entry)> = all
        .iter()
        .filter(|e| group == "All" || e.group == group)
        .filter_map(|e| {
            let n = e.name.to_lowercase();
            let rank = match () {
                () if q.is_empty() || n == q => 0,
                () if n.starts_with(&q) => 1,
                () if n.contains(&q) || e.slug.contains(&q.replace(' ', "")) => 2,
                () if e.about.to_lowercase().contains(&q) => 3,
                () => return None,
            };
            Some((rank, e))
        })
        .collect();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1.clone()).collect()
}

#[component]
fn Catalog() -> impl IntoView {
    let app = expect_context::<App>();
    let c = app.connect;
    let (q, group, many) = (RwSignal::new(String::new()), RwSignal::new("All"), RwSignal::new(40usize));
    let set = RwSignal::new(None::<usize>);
    let hits = Memo::new(move |_| {
        c.all.with(|all| match set.get() {
            Some(i) if q.with(String::is_empty) => {
                SETS[i].2.iter().filter_map(|s| all.iter().find(|e| e.slug == *s).cloned()).collect()
            }
            _ => search(all, &q.get(), group.get()),
        })
    });
    view! {
        <div class="sets" role="group" aria-label="Collections">{SETS.into_iter().enumerate().map(|(i, (slug, words, _))| view! {
            <button aria-pressed=move || (set.get() == Some(i)).to_string() on:click=move |_| { group.set("All"); set.update(|s| *s = if *s == Some(i) { None } else { Some(i) }) }><Logo slug=slug.into() name=slug.into()/><span>{words}</span></button>
        }).collect_view()}</div>
        <label class="plug-find"><Icon name="search"/><input data-search placeholder="Search" aria-label="Search apps" autocomplete="off" on:input=move |e| { many.set(40); q.set(event_target_value(&e)) }/></label>
        <div class="tabs groups" role="group" aria-label="Categories">{GROUPS.into_iter().map(|g| view! { <button aria-pressed=move || (group.get() == g && set.get().is_none()).to_string() on:click=move |_| { set.set(None); many.set(40); group.set(g) }>{g}</button> }).collect_view()}</div>
        {move || if c.all.with(Vec::is_empty) { view! { <div class="skel tall"></div><div class="skel tall"></div><div class="skel tall"></div> }.into_any() } else if hits.with(Vec::is_empty) { view! { <p class="soft none">"No app matches. Try another word."</p> }.into_any() } else { ().into_any() }}
        <div class="plug-list"><For each=move || hits.with(|h| h.iter().take(many.get()).cloned().collect::<Vec<_>>()) key=|e| e.slug.clone() let:e><Line e=e/></For></div>
        {move || { let n = hits.with(Vec::len); (n > many.get()).then(|| view! { <button class="btn more" on:click=move |_| many.update(|m| *m += 60)>{format!("Show more ({} apps)", n)}</button> }) }}
    }
}

/// The user's own account and everything connected in it.
#[component]
fn Mine() -> impl IntoView {
    let app = expect_context::<App>();
    let c = app.connect;
    let refresh = RwSignal::new(0u64);
    let busy = RwSignal::new(false);
    let armed = RwSignal::new(false);
    let check = move |_| {
        let slugs = app
            .cloud
            .apps
            .with_untracked(|a| a.iter().filter_map(|a| a["slug"].as_str().map(str::to_string)).collect::<Vec<_>>());
        busy.set(true);
        spawn_local(async move {
            if let Err(e) = cloud::call("composio/check", Some(json!({"slugs": slugs}))).await {
                app.toast(e);
            }
            app.cloud.load().await;
            let _ = busy.try_set(false);
        });
    };
    let leave = move |_| {
        if !armed.get_untracked() {
            return armed.set(true);
        }
        spawn_local(async move {
            let _ = cloud::call("composio/logout", Some(json!({}))).await;
            app.cloud.load().await;
            c.mine.set(false);
        });
    };
    view! {
        <section class="plug-account"><Logo slug="composio".into() name="Composio".into()/>
            <span class="plug-text"><strong>"Your Composio account"</strong><span>{move || app.cloud.composio.with(|c| match (&c.email, c.linked) { (Some(e), true) => format!("Signed in as {e}"), (_, true) => "Signed in".into(), _ => "Not linked. A free account is enough, and nothing has to be copied.".into() })}</span></span>
            {move || if app.cloud.composio.with(|c| c.linked) { view! { <button class="btn small" class:danger=armed on:blur=move |_| armed.set(false) on:click=leave>{move || if armed.get() { "Tap again" } else { "Sign out" }}</button> }.into_any() }
                else { view! { <button class="btn small go" on:click=move |_| { bridge::prepare_page(); if bridge::page_open() { sign_in(app, None) } else { app.toast(BLOCKED) } }>"Sign in"</button> }.into_any() }}
        </section>
        <div class="plug-sub"><h2>"Active connections"</h2>{move || app.cloud.apps.with(|a| !a.is_empty()).then(|| view! { <button class="btn small" disabled=busy on:click=check>{move || if busy.get() { "Checking\u{2026}" } else { "Check again" }}</button> })}</div>
        {move || {
            let on = app.cloud.connected();
            if on.is_empty() { return view! { <p class="soft">"No app is connected yet. Tap the plus next to an app to add it."</p> }.into_any() }
            on.into_iter().map(|slug| {
                let (name, s1, s2) = (c.name(&slug), slug.clone(), slug.clone());
                let who = app.cloud.apps.with(|a| a.iter().find(|a| a["slug"] == slug.as_str()).and_then(|a| a["accounts"][0]["label"].as_str().map(str::to_string))).unwrap_or_default();
                view! {
                    <article class="plug-row" data-app=slug.clone()>
                        <button class="plug-open" on:click=move |_| { c.mine.set(false); c.open.set(Some(s1.clone())) }><Logo slug=slug.clone() name=name.clone()/><span class="plug-text"><strong>{name}</strong><span>{if who.is_empty() { "Connected".to_string() } else { who }}</span></span></button>
                        <button class="btn small" on:click=move |_| disconnect(app, s2.clone())>"Disconnect"</button><Note slug=slug.clone()/>
                    </article>
                }
            }).collect_view().into_any()
        }}
        <h2>"MCP servers"</h2><p class="soft">"Servers you add yourself. They run in the desktop app."</p>
        <McpExtra refresh=refresh/>
    }
}

/// What Caius may do with one app, by the kind of action.
#[component]
fn Rights(slug: String) -> impl IntoView {
    let slug = StoredValue::new(slug);
    let turn = RwSignal::new(0u32);
    let key = move |d: Does| format!("{}:{}", slug.get_value(), live::word(d));
    let get = move |d: Does| {
        turn.track();
        web::with(|s| s.permissions.get(&key(d)).copied()).flatten().unwrap_or(d.default_permission())
    };
    let set = move |d: Does, p: Perm| {
        web::with(|s| s.permissions.insert(key(d), p));
        web::save(0.0);
        turn.update(|t| *t += 1);
    };
    let kinds = [
        (Does::Read, "Read", "Search and open things"),
        (Does::Change, "Send and change", "Write, send, move, update"),
        (Does::Delete, "Delete", "Remove things"),
    ];
    view! {
        <h2>"What Caius may do"</h2>
        <div class="rows-card">{kinds.into_iter().map(|(d, name, note)| view! {
            <div class="acc-row"><span class="acc-text"><strong>{name}</strong><small>{note}</small></span>
                <div class="seg perm" role="group" aria-label=name>{[(Perm::Allow, "Allow"), (Perm::Ask, "Ask"), (Perm::Block, "Block")].into_iter().map(|(p, w)| view! { <button aria-pressed=move || (get(d) == p).to_string() on:click=move |_| set(d, p)>{w}</button> }).collect_view()}</div></div>
        }).collect_view()}</div>
    }
}

#[component]
fn One(slug: String) -> impl IntoView {
    let app = expect_context::<App>();
    let c = app.connect;
    let slug = StoredValue::new(slug);
    let on = Memo::new(move |_| slug.try_get_value().is_some_and(|s| app.cloud.connected().contains(&s)));
    let armed = RwSignal::new(false);
    move || {
        let slug_now = slug.try_get_value().unwrap_or_default();
        let Some(e) = c.all.with(|a| a.iter().find(|e| e.slug == slug_now).cloned()) else {
            return view! { <div class="skel tall"></div> }.into_any();
        };
        let near = SETS.iter().find(|s| s.2.contains(&e.slug.as_str())).map(|s| s.2).unwrap_or(&[]);
        let near: Vec<Entry> = c.all.with(|a| {
            near.iter()
                .filter(|n| **n != e.slug)
                .filter_map(|n| a.iter().find(|x| x.slug == **n).cloned())
                .take(4)
                .collect()
        });
        view! {
            <div class="plug-one"><Logo slug=e.slug.clone() name=e.name.clone()/><div class="what"><h2>{e.name.clone()}</h2><p class="soft">{e.about.clone()}</p></div>
                {move || if on.get() { view! { <button class="pill off" on:blur=move |_| armed.set(false) on:click=move |_| if armed.get_untracked() { armed.set(false); disconnect(app, slug.get_value()) } else { armed.set(true) }>{move || if armed.get() { "Tap again" } else { "Disconnect" }}</button> }.into_any() }
                    else { view! { <button class="pill go" on:click=move |_| connect(app, slug.get_value())>"Connect"</button> }.into_any() }}
            </div>
            <Note slug=e.slug.clone()/>
            {(e.auth == 0).then(|| view! { <p class="soft">"Composio asks for this app\u{2019}s own key or sign-in on its page. It stays in your Composio account."</p> })}
            <Rights slug=e.slug.clone()/>
            {(!e.tools.is_empty()).then(|| view! { <h2>"What it can do"<small>{format!("{} actions", e.count)}</small></h2><ul class="can">{e.tools.iter().map(|t| view! { <li>{t.clone()}</li> }).collect_view()}</ul> })}
            {(!near.is_empty()).then(|| view! { <h2>"Goes well with"</h2><div class="plug-list">{near.into_iter().map(|e| view! { <Line e=e/> }).collect_view()}</div> })}
        }.into_any()
    }
}

#[component]
pub fn Plugins() -> impl IntoView {
    let app = expect_context::<App>();
    let c = app.connect;
    c.load();
    spawn_local(async move { app.cloud.load().await });
    let back = move |_| {
        if c.open.get_untracked().is_some() {
            c.open.set(None);
        } else if c.mine.get_untracked() {
            c.mine.set(false);
        } else {
            app.go(Page::Chat);
        }
    };
    view! {
        <main class="page plugs">
            <header class="plug-top"><button class="round" aria-label="Back" on:click=back><Icon name="left"/></button>
                <h1>{move || if c.mine.get() { "Connections" } else { "Plugins" }}</h1>
                <div class="host pick"><button class="round" aria-label="More" aria-haspopup="dialog" on:click=move |_| app.toggle(Menu::More)><Icon name="dots"/></button>
                    <Pop kind=Menu::More label="More">
                        <p class="soft">{move || app.cloud.composio.with(|c| match (&c.email, c.linked) { (Some(e), true) => format!("Composio: {e}"), (_, true) => "Composio is linked".into(), _ => "Apps run in your own free Composio account.".into() })}</p>
                        <button class="item" on:click=move |_| { app.menu.set(Menu::None); c.open.set(None); c.mine.set(true) }><Icon name="link"/><span class="text">"Account and connections"</span></button>
                    </Pop></div>
            </header>
            {move || match (c.open.get(), c.mine.get()) {
                (Some(slug), _) => view! { <One slug=slug/> }.into_any(),
                (None, true) => view! { <Mine/> }.into_any(),
                (None, false) => view! {
                    <div class="plug-do"><button class="btn" on:click=move |_| c.mine.set(true)>"Manage connectors"</button>
                        <div class="host pick"><button class="btn" aria-haspopup="dialog" on:click=move |_| app.toggle(Menu::Create)>"Create"<Icon name="down"/></button>
                            <Pop kind=Menu::Create label="Create">
                                <button class="item" on:click=move |_| app.menu.set(Menu::McpUrl)><Icon name="link"/><span class="text">"Add MCP via URL"</span></button>
                                <button class="item" on:click=move |_| app.menu.set(Menu::McpJson)><Icon name="braces"/><span class="text">"Import MCP from JSON"</span></button>
                            </Pop></div></div>
                    <Catalog/>
                }.into_any(),
            }}
            {move || matches!(app.menu.get(), Menu::McpUrl | Menu::McpJson).then(|| view! { <AddMcp json=app.menu.get_untracked() == Menu::McpJson done=Callback::new(move |()| c.mine.set(true))/> })}
        </main>
    }
}

/// The short list in the + menu.
#[component]
pub fn Quick() -> impl IntoView {
    let app = expect_context::<App>();
    let c = app.connect;
    c.load();
    let go = move |slug: Option<String>| {
        app.go(Page::Plugins);
        c.mine.set(false);
        c.open.set(slug);
    };
    view! {
        {move || app.cloud.connected().into_iter().map(|slug| { let name = c.name(&slug); view! { <button class="item" on:click={ let s = slug.clone(); move |_| go(Some(s.clone())) }><Logo slug=slug.clone() name=name.clone()/><span class="text">{name}</span><span class="value">"Connected"</span></button> } }).collect_view()}
        {move || app.cloud.connected().is_empty().then(|| view! { <p class="soft none">"No app is connected yet."</p> })}
        <hr/>
        <button class="item" on:click=move |_| go(None)><Icon name="plus"/><span class="text">"Add an app"</span><Icon name="right"/></button>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_before_descriptions() {
        let e = |slug: &str, name: &str, about: &str, group: &str| Entry {
            slug: slug.into(),
            name: name.into(),
            about: about.into(),
            group: group.into(),
            count: 1,
            auth: 1,
            tools: vec![],
        };
        let all = [
            e("outlook", "Outlook", "Mail, not Gmail", "Productivity"),
            e("gmail", "Gmail", "Mail", "Productivity"),
            e("github", "GitHub", "Code", "Development"),
        ];
        let names = |q, g| search(&all, q, g).into_iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(names("gmail", "All"), ["Gmail", "Outlook"]);
        assert_eq!(names("", "Development"), ["GitHub"]);
        assert!(names("zzz", "All").is_empty());
    }
}
