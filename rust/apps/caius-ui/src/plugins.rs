//! Plugins: apps connected through Composio, and MCP servers the user adds by hand.
//! Every app, icon, description and tool on this page comes from Composio.
use crate::bridge::ask;
use crate::extras::McpExtra;
use crate::icons::Icon;
use crate::settings::Top;
use crate::shell::Pop;
use crate::*;
use caius_composio::{Account, Effect as Does, Tool};
use caius_protocol::AppPermission as Perm;
use gloo_timers::future::TimeoutFuture;
use std::collections::{BTreeMap, HashMap};

const KEY_PAGE: &str = "https://dashboard.composio.dev/~/project/settings/api-keys";

/// How far a sign-in got. Only Composio's own answer makes it `Done` or `Failed`.
#[derive(Clone, PartialEq)]
pub enum Try {
    Starting,
    Waiting { account: String, url: String },
    Done,
    Cancelled,
    Failed(String),
}

/// Survives visits to other pages, so a sign-in in the browser is never lost.
#[derive(Clone, Copy)]
pub struct Plug {
    pub key: RwSignal<Option<bool>>,
    accounts: RwSignal<Vec<Account>>,
    tries: RwSignal<HashMap<String, Try>>,
    /// Apps seen so far, by slug.
    known: RwSignal<BTreeMap<String, Value>>,
    /// The app whose page is open.
    open: RwSignal<Option<String>>,
    /// Apps chosen under "Connect together" that still need their own sign-in.
    queue: RwSignal<Vec<String>>,
    /// The browser came back: (account, whether the app said yes).
    returned: RwSignal<Option<(String, bool)>>,
}

fn t(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

impl Plug {
    pub fn new() -> Plug {
        Plug {
            key: RwSignal::new(None),
            accounts: RwSignal::default(),
            tries: RwSignal::default(),
            known: RwSignal::default(),
            open: RwSignal::default(),
            queue: RwSignal::default(),
            returned: RwSignal::default(),
        }
    }
    pub fn came_back(&self, account: String, ok: bool) {
        self.returned.set(Some((account, ok)));
    }
    fn active(&self, slug: &str) -> Option<Account> {
        self.accounts.with(|v| v.iter().find(|a| a.app == slug && a.status == "ACTIVE").cloned())
    }
    fn attempt(&self, slug: &str) -> Option<Try> {
        self.tries.with(|t| t.get(slug).cloned())
    }
    fn note(&self, slug: &str, t: Option<Try>) {
        self.tries.update(|m| match t {
            Some(t) => drop(m.insert(slug.into(), t)),
            None => drop(m.remove(slug)),
        });
    }
    fn learn(&self, list: &[Value]) {
        self.known.update(|k| list.iter().for_each(|a| drop(k.insert(t(a, "slug"), a.clone()))));
    }
    fn name(&self, slug: &str) -> String {
        self.known.with(|k| k.get(slug).map(|a| t(a, "name"))).filter(|n| !n.is_empty()).unwrap_or_else(|| slug.into())
    }

    async fn load_accounts(self) -> Result<(), String> {
        let v = ask(M::ComposioConnections).await?;
        let list: Vec<Account> = serde_json::from_value(v).map_err(|e| e.to_string())?;
        // Connected apps may be far down the list, so look up the ones not seen yet.
        for a in list.iter().filter(|a| a.status == "ACTIVE") {
            if self.known.with_untracked(|k| k.contains_key(&a.app)) {
                continue;
            }
            let m = M::ComposioApps { search: a.app.clone(), category: String::new(), cursor: String::new() };
            if let Ok(v) = ask(m).await {
                let hit: Vec<Value> = v["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|x| x["slug"] == a.app.as_str())
                    .cloned()
                    .collect();
                self.learn(&hit);
            }
        }
        self.accounts.set(list);
        Ok(())
    }
}

/// Start a sign-in. Call it straight from a click, or the browser blocks the new tab.
fn connect(app: App, slug: String) {
    let p = app.plug;
    if matches!(p.tries.with_untracked(|t| t.get(&slug).cloned()), Some(Try::Starting | Try::Waiting { .. })) {
        return;
    }
    bridge::prepare_page();
    p.note(&slug, Some(Try::Starting));
    p.returned.set(None);
    spawn_local(async move {
        let r = ask(M::ComposioConnect { slug: slug.clone(), callback: bridge::callback() }).await;
        let (url, account) = match r {
            Ok(v) => (t(&v, "url"), t(&v, "account")),
            Err(e) => {
                bridge::abandon_page();
                return p.note(&slug, Some(Try::Failed(e)));
            }
        };
        p.note(&slug, Some(Try::Waiting { account: account.clone(), url: url.clone() }));
        bridge::open_page(&url);
        watch(app, slug, account).await;
    });
}

/// Ask Composio until the sign-in has an end. Links live for ten minutes.
async fn watch(app: App, slug: String, account: String) {
    let p = app.plug;
    for _ in 0..440 {
        TimeoutFuture::new(1500).await;
        let mine = matches!(p.tries.with_untracked(|t| t.get(&slug).cloned()), Some(Try::Waiting { account: a, .. }) if a == account);
        if !mine {
            return;
        }
        let refused = p.returned.with_untracked(|r| r.as_ref().is_some_and(|r| r.0 == account && !r.1));
        // Offline for a moment, for example while the phone switches apps: ask again.
        let Ok(v) = ask(M::ComposioAccount { id: account.clone() }).await else { continue };
        let reason = Some(t(&v, "reason")).filter(|r| !r.is_empty());
        let end = match v["status"].as_str().unwrap_or("") {
            "ACTIVE" => Try::Done,
            "FAILED" => Try::Failed(reason.unwrap_or_else(|| "The app refused the sign-in.".into())),
            "EXPIRED" | "INACTIVE" | "REVOKED" => {
                Try::Failed(reason.unwrap_or_else(|| "The sign-in link ran out before it was used.".into()))
            }
            _ if refused => {
                Try::Failed(reason.unwrap_or_else(|| "The sign-in was not completed in the browser.".into()))
            }
            _ => continue,
        };
        // The user may have cancelled while the question was on its way.
        if p.attempt_untracked(&slug) != Some(Try::Waiting { account: account.clone(), url: p.url_of(&slug) }) {
            return;
        }
        bridge::focus();
        if end == Try::Done {
            app.toast(format!("{} is connected.", p.name(&slug)));
            let _ = p.load_accounts().await;
        }
        return p.note(&slug, Some(end));
    }
    p.note(&slug, Some(Try::Failed("The sign-in link ran out before it was used.".into())));
}

impl Plug {
    fn attempt_untracked(&self, slug: &str) -> Option<Try> {
        self.tries.with_untracked(|t| t.get(slug).cloned())
    }
    fn url_of(&self, slug: &str) -> String {
        match self.attempt_untracked(slug) {
            Some(Try::Waiting { url, .. }) => url,
            _ => String::new(),
        }
    }
}

/// Stop waiting and remove the half-made connection at Composio.
fn cancel(app: App, slug: String) {
    if let Some(Try::Waiting { account, .. }) = app.plug.attempt_untracked(&slug) {
        app.plug.note(&slug, Some(Try::Cancelled));
        spawn_local(async move {
            let _ = ask(M::ComposioDisconnect { id: account }).await;
        });
    }
}

#[component]
fn AppIcon(name: String, logo: String) -> impl IntoView {
    let broken = RwSignal::new(logo.is_empty());
    let letter = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    view! {
        <span class="app-icon" aria-hidden="true">
            {move || if broken.get() { letter.clone().into_any() } else { view! { <img src=logo.clone() alt="" loading="lazy" on:error=move |_| broken.set(true)/> }.into_any() }}
        </span>
    }
}

/// The button at the end of a line, or on top of an app's page.
#[component]
fn ConnectButton(slug: String, no_auth: bool) -> impl IntoView {
    let app = expect_context::<App>();
    let p = app.plug;
    move || {
        let (s, s2) = (slug.clone(), slug.clone());
        if no_auth {
            return view! { <span class="state">"No sign-in needed"</span> }.into_any();
        }
        if p.active(&slug).is_some() {
            return view! { <span class="state on"><Icon name="check"/>"Connected"</span> }.into_any();
        }
        match p.attempt(&slug) {
            Some(Try::Starting) => view! { <button class="btn small" disabled>"Starting\u{2026}"</button> }.into_any(),
            Some(Try::Waiting { .. }) => {
                view! { <button class="btn small" on:click=move |_| cancel(app, s2.clone())>"Cancel"</button> }
                    .into_any()
            }
            Some(Try::Failed(_)) => {
                view! { <button class="btn small" on:click=move |_| connect(app, s.clone())>"Try again"</button> }
                    .into_any()
            }
            _ => view! { <button class="btn small" on:click=move |_| connect(app, s.clone())>"Connect"</button> }
                .into_any(),
        }
    }
}

/// What a sign-in is doing or how it ended, in words.
#[component]
fn TryNote(slug: String) -> impl IntoView {
    let p = expect_context::<App>().plug;
    move || {
        let class = if matches!(p.attempt(&slug), Some(Try::Failed(_))) { "try bad" } else { "try soft" };
        let text = match p.attempt(&slug)? {
            Try::Starting => "Asking Composio for a sign-in page\u{2026}".to_string(),
            Try::Waiting { url, .. } => {
                return Some(view! {
                    <p class="try soft" role="status"><span class="dot"></span>"Finish signing in in your browser. "<button class="link" on:click=move |_| bridge::open_page(&url)>"Open the page again"</button></p>
                }.into_any());
            }
            Try::Done => return None,
            Try::Cancelled => "Cancelled. Nothing was connected.".into(),
            Try::Failed(e) => format!("Not connected. {e}"),
        };
        Some(view! { <p class=class role="status">{text}</p> }.into_any())
    }
}

#[component]
fn AppLine(a: Value) -> impl IntoView {
    let p = expect_context::<App>().plug;
    let (slug, name) = (t(&a, "slug"), t(&a, "name"));
    let mark = slug.clone();
    let (go, label) = (slug.clone(), format!("Open {name}"));
    view! {
        <div class="app-line" data-app=mark>
            <button class="app-open" aria-label=label on:click=move |_| p.open.set(Some(go.clone()))>
                <AppIcon name=name.clone() logo=t(&a, "logo")/>
                <span class="app-text"><strong>{name}</strong><span class="soft">{t(&a, "description")}</span></span>
            </button>
            <ConnectButton slug=slug.clone() no_auth=a["no_auth"] == true/>
            <TryNote slug=slug/>
        </div>
    }
}

/// Entering the key, with how to get one. Also used to replace it.
#[component]
fn KeyCard() -> impl IntoView {
    let app = expect_context::<App>();
    let key = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let told = RwSignal::new(None::<String>);
    let save = move |e: leptos::ev::SubmitEvent| {
        e.prevent_default();
        let k = key.get_untracked().trim().to_string();
        if k.is_empty() || busy.get_untracked() {
            return;
        }
        busy.set(true);
        told.set(None);
        spawn_local(async move {
            match ask(M::ComposioKey { key: Some(k) }).await {
                Ok(_) => {
                    key.set(String::new());
                    app.plug.key.set(Some(true));
                }
                Err(e) => told.set(Some(e)),
            }
            let _ = busy.try_set(false);
        });
    };
    let place = if bridge::phone() {
        "It is encrypted with Android Keystore and stays on this phone."
    } else if bridge::desktop() {
        "It is kept in your system\u{2019}s keychain. You can also enter env:NAME to read it from a variable."
    } else {
        "It is kept in a protected cookie of this browser. The server stores no copy."
    };
    view! {
        <section class="key-card" aria-label="Composio API key">
            <h2>"Connect your apps"</h2>
            <p class="soft">"Caius reaches Gmail, GitHub, Slack and many other apps through Composio, with your own API key."</p>
            <ol>
                <li>"Open "<button class="link" on:click=move |_| bridge::open_page(KEY_PAGE)>"API keys in the Composio dashboard"</button>" and sign in."</li>
                <li>"Copy a project API key."</li>
                <li>"Paste it here."</li>
            </ol>
            <form class="key-form" on:submit=save>
                <input type="password" aria-label="Composio API key" placeholder="Composio API key" autocomplete="off" prop:value=key on:input=move |e| key.set(event_target_value(&e))/>
                <button class="btn go" type="submit" disabled=busy>{move || if busy.get() { "Checking\u{2026}" } else { "Save" }}</button>
            </form>
            {move || told.get().map(|e| view! { <p class="bad" role="alert">{e}</p> })}
            <p class="soft fine">{place}</p>
        </section>
    }
}

#[derive(Clone, PartialEq)]
enum Tab {
    All,
    Connected,
    Category(String),
}

#[component]
fn Catalog() -> impl IntoView {
    let app = expect_context::<App>();
    let p = app.plug;
    let q = RwSignal::new(String::new());
    let tab = RwSignal::new(Tab::All);
    let groups = RwSignal::new(Vec::<(String, String)>::new());
    let list = RwSignal::new(None::<Result<Vec<Value>, String>>);
    let next = RwSignal::new(String::new());
    let more = RwSignal::new(false);
    // Answers to older questions are dropped.
    let turn = RwSignal::new(0u32);
    let load = move |fresh: bool, wait: u32| {
        turn.update(|n| *n += 1);
        let mine = turn.get_untracked();
        let (search, category) = (
            q.get_untracked().trim().to_string(),
            match tab.get_untracked() {
                Tab::Category(c) => c,
                _ => String::new(),
            },
        );
        let cursor = if fresh { String::new() } else { next.get_untracked() };
        if fresh {
            list.set(None);
        } else {
            more.set(true);
        }
        spawn_local(async move {
            TimeoutFuture::new(wait).await;
            if turn.try_get_untracked() != Some(mine) {
                return;
            }
            let r = ask(M::ComposioApps { search, category, cursor }).await;
            if turn.try_get_untracked() != Some(mine) {
                return;
            }
            more.set(false);
            match r {
                Ok(v) => {
                    let got = v["items"].as_array().cloned().unwrap_or_default();
                    p.learn(&got);
                    next.set(t(&v, "next"));
                    list.update(|l| match l {
                        Some(Ok(all)) if !fresh => all.extend(got),
                        _ => *l = Some(Ok(got)),
                    });
                }
                Err(e) => list.set(Some(Err(e))),
            }
        });
    };
    load(true, 0);
    spawn_local(async move {
        if let Ok(v) = ask(M::ComposioCategories).await {
            let g = v.as_array().into_iter().flatten().map(|c| (t(c, "id"), t(c, "name"))).collect();
            let _ = groups.try_set(g);
        }
        let _ = p.load_accounts().await;
    });
    let pick = move |to: Tab| {
        tab.set(to.clone());
        if to != Tab::Connected {
            load(true, 0);
        }
    };
    let tab_button = move |to: Tab, name: String| {
        let to2 = to.clone();
        view! { <button aria-pressed=move || (tab.get() == to2).to_string() on:click=move |_| pick(to.clone())>{name}</button> }
    };
    let lines = |v: Vec<Value>| v.into_iter().map(|a| view! { <AppLine a=a/> }).collect_view();
    let connected = move || {
        let q = q.get().trim().to_lowercase();
        let on: Vec<String> =
            p.accounts.with(|v| v.iter().filter(|a| a.status == "ACTIVE").map(|a| a.app.clone()).collect());
        p.known.with(|k| {
            k.values()
                .filter(|a| on.contains(&t(a, "slug")) && t(a, "name").to_lowercase().contains(&q))
                .cloned()
                .collect::<Vec<_>>()
        })
    };
    view! {
        <label class="find"><Icon name="search"/><input data-search placeholder="Search apps" aria-label="Search apps" autocomplete="off" on:input=move |e| { q.set(event_target_value(&e)); if tab.get_untracked() != Tab::Connected { load(true, 300) } }/></label>
        <div class="tabs" role="group" aria-label="Categories">
            {tab_button(Tab::All, "All".into())}
            {tab_button(Tab::Connected, "Connected".into())}
            {move || groups.get().into_iter().map(|(id, name)| tab_button(Tab::Category(id), name)).collect_view()}
        </div>
        {move || {
            if tab.get() == Tab::Connected {
                let v = connected();
                return if v.is_empty() { view! { <p class="soft none">"No connected app here yet."</p> }.into_any() } else { view! { <div class="apps">{lines(v)}</div> }.into_any() };
            }
            match list.get() {
                None => view! { <div aria-label="Loading apps"><div class="skel"></div><div class="skel"></div><div class="skel"></div></div> }.into_any(),
                Some(Err(e)) => view! { <div><p class="bad" role="alert">{e}</p><button class="btn" on:click=move |_| load(true, 0)>"Try again"</button></div> }.into_any(),
                Some(Ok(v)) if v.is_empty() => view! { <p class="soft none">"No app matches. Try another word."</p> }.into_any(),
                Some(Ok(mut v)) => {
                    // Composio sorts by use, so the first ones are its most popular apps.
                    let plain = tab.get() == Tab::All && q.with(|q| q.trim().is_empty());
                    let top: Vec<Value> = if plain { v.drain(..6.min(v.len())).collect() } else { vec![] };
                    view! {
                        {(!top.is_empty()).then(|| view! { <h2>"Recommended"<small>"Most used on Composio"</small></h2><div class="apps">{lines(top)}</div> })}
                        {(plain && !v.is_empty()).then(|| view! { <h2>"All apps"</h2> })}
                        <div class="apps">{lines(v)}</div>
                        {move || (!next.get().is_empty()).then(|| view! { <button class="btn more" disabled=more on:click=move |_| load(false, 0)>{move || if more.get() { "Loading\u{2026}" } else { "Show more" }}</button> })}
                    }.into_any()
                }
            }
        }}
    }
}

fn word(p: Perm) -> &'static str {
    match p {
        Perm::Allow => "Allow",
        Perm::Ask => "Ask",
        Perm::Block => "Block",
    }
}

#[component]
fn Permissions(tools: Vec<Tool>) -> impl IntoView {
    let chosen = RwSignal::new(None::<BTreeMap<String, Perm>>);
    let told = RwSignal::new(None::<String>);
    let find = RwSignal::new(String::new());
    spawn_local(async move {
        match ask(M::ComposioPermissions).await {
            Ok(v) => drop(chosen.try_set(serde_json::from_value(v).ok())),
            Err(e) => drop(told.try_set(Some(format!("Your choices could not be loaded: {e}")))),
        }
    });
    let choose = move |list: Vec<(String, Perm)>, to: Perm| {
        spawn_local(async move {
            for (tool, normal) in list {
                let permission = (to != normal).then_some(to);
                match ask(M::ComposioPermission { tool: tool.clone(), permission }).await {
                    Ok(_) => {
                        told.set(None);
                        chosen.update(|c| {
                            let c = c.get_or_insert_default();
                            match permission {
                                Some(p) => drop(c.insert(tool, p)),
                                None => drop(c.remove(&tool)),
                            }
                        });
                    }
                    Err(e) => return told.set(Some(e)),
                }
            }
        });
    };
    let seg = move |label: String, list: Vec<(String, Perm)>| {
        view! {
            <div class="seg perm" role="group" aria-label=label>
                {[Perm::Allow, Perm::Ask, Perm::Block].into_iter().map(|to| {
                    let (l, l2) = (list.clone(), list.clone());
                    let on = move || chosen.with(|c| c.as_ref().is_some_and(|c| l.iter().all(|(t, n)| c.get(t).unwrap_or(n) == &to)));
                    view! { <button aria-pressed=move || on().to_string() disabled=move || chosen.with(Option::is_none) on:click=move |_| choose(l2.clone(), to)>{word(to)}</button> }
                }).collect_view()}
            </div>
        }
    };
    let total = tools.len();
    view! {
        <h2>"Permissions"</h2>
        <p class="soft">"Reading is allowed. Sending, changing and deleting ask you first. Change it for any tool."</p>
        {move || told.get().map(|e| view! { <p class="bad" role="alert">{e}</p> })}
        {(total > 12).then(|| view! { <label class="find"><Icon name="search"/><input placeholder="Search tools" aria-label="Search tools" autocomplete="off" on:input=move |e| find.set(event_target_value(&e))/></label> })}
        {[(Does::Read, "Read"), (Does::Change, "Send and change"), (Does::Delete, "Delete")].into_iter().filter_map(|(does, title)| {
            let mine: Vec<Tool> = tools.iter().filter(|t| t.effect == does).cloned().collect();
            if mine.is_empty() { return None }
            let all: Vec<(String, Perm)> = mine.iter().map(|t| (t.slug.clone(), t.permission)).collect();
            let open = RwSignal::new(20usize);
            Some(view! {
                <section class="tools">
                    <div class="tools-head"><h3>{title}" "<span class="soft num">{mine.len()}</span></h3>{seg(format!("All tools under {title}"), all)}</div>
                    {move || {
                        let q = find.get().trim().to_lowercase();
                        let hits: Vec<Tool> = mine.iter().filter(|t| q.is_empty() || t.name.to_lowercase().contains(&q) || t.description.to_lowercase().contains(&q)).cloned().collect();
                        let rest = hits.len().saturating_sub(open.get());
                        view! {
                            {hits.into_iter().take(open.get()).map(|t| view! {
                                <div class="tool-line" data-tool=t.slug.clone()><span class="app-text"><strong>{t.name.clone()}</strong><span class="soft">{t.description.clone()}</span></span>{seg(t.name.clone(), vec![(t.slug.clone(), t.permission)])}</div>
                            }).collect_view()}
                            {(rest > 0).then(|| view! { <button class="btn small" on:click=move |_| open.update(|n| *n += 100)>{format!("Show {rest} more")}</button> })}
                        }
                    }}
                </section>
            })
        }).collect_view()}
    }
}

/// Related apps, each with its own sign-in and consent.
#[component]
fn Together(related: Vec<Value>) -> impl IntoView {
    let app = expect_context::<App>();
    let p = app.plug;
    let marked = RwSignal::new(Vec::<String>::new());
    let start = move |_| {
        let mut list = marked.get_untracked();
        if list.is_empty() {
            return;
        }
        marked.set(vec![]);
        let first = list.remove(0);
        p.queue.set(list);
        connect(app, first);
    };
    let slugs: Vec<String> = related.iter().map(|a| t(a, "slug")).collect();
    let left = move || slugs.iter().any(|s| p.active(s).is_none());
    view! {
        <h2>"Connect together"</h2>
        <p class="soft">"Apps people use alongside this one. Each opens its own sign-in and asks for its own consent."</p>
        <div class="apps">{related.into_iter().map(|a| {
            let (slug, name) = (t(&a, "slug"), t(&a, "name"));
            let (s1, s2, s3) = (slug.clone(), slug.clone(), slug.clone());
            view! {
                <label class="app-line mark" data-app=slug.clone()>
                    <span class="app-open"><AppIcon name=name.clone() logo=t(&a, "logo")/><span class="app-text"><strong>{name}</strong><span class="soft">{t(&a, "description")}</span></span></span>
                    {move || if p.active(&s1).is_some() { view! { <span class="state on"><Icon name="check"/>"Connected"</span> }.into_any() } else {
                        let (s, s4) = (s2.clone(), s2.clone());
                        view! { <input type="checkbox" prop:checked=move || marked.with(|m| m.contains(&s4)) on:change=move |e| { let on = event_target_checked(&e); marked.update(|m| { m.retain(|x| *x != s); if on { m.push(s.clone()) } }) }/> }.into_any()
                    }}
                    <TryNote slug=s3/>
                </label>
            }
        }).collect_view()}</div>
        {move || left().then(|| view! { <button class="btn" disabled=move || marked.with(Vec::is_empty) on:click=start>{move || match marked.with(Vec::len) { 0 | 1 => "Connect selected".to_string(), n => format!("Connect {n} apps") }}</button> })}
    }
}

/// The next app of "Connect together". A click is needed for each, so nobody consents by accident.
#[component]
fn NextUp() -> impl IntoView {
    let app = expect_context::<App>();
    let p = app.plug;
    move || {
        let busy = p.tries.with(|t| t.values().any(|x| matches!(x, Try::Starting | Try::Waiting { .. })));
        let slug = p.queue.with(|q| q.first().cloned()).filter(|_| !busy)?;
        let name = p.name(&slug);
        Some(view! {
            <section class="next" role="status">
                <span class="what">{format!("Next: {name}")}<small>"It opens its own sign-in."</small></span>
                <button class="btn small" on:click=move |_| p.queue.update(|q| drop(q.remove(0)))>"Skip"</button>
                <button class="btn go small" on:click=move |_| { p.queue.update(|q| drop(q.remove(0))); connect(app, slug.clone()) }>"Continue"</button>
            </section>
        })
    }
}

#[component]
fn AppPage(slug: String) -> impl IntoView {
    let app = expect_context::<App>();
    let p = app.plug;
    let data = RwSignal::new(None::<Result<Value, String>>);
    let told = RwSignal::new(None::<String>);
    let armed = RwSignal::new(false);
    let s = slug.clone();
    let load = move || {
        let slug = s.clone();
        data.set(None);
        spawn_local(async move {
            let r = ask(M::ComposioApp { slug }).await;
            if let Ok(v) = &r {
                p.learn(std::slice::from_ref(&v["app"]));
                p.learn(v["related"].as_array().map_or(&[], |v| v));
            }
            let _ = data.try_set(Some(r));
            let _ = p.load_accounts().await;
        });
    };
    load();
    let leave = {
        let slug = slug.clone();
        move |_| {
            if !armed.get_untracked() {
                return armed.set(true);
            }
            armed.set(false);
            let Some(a) =
                p.accounts.with_untracked(|v| v.iter().find(|a| a.app == slug && a.status == "ACTIVE").cloned())
            else {
                return;
            };
            let slug = slug.clone();
            spawn_local(async move {
                match ask(M::ComposioDisconnect { id: a.id }).await {
                    Ok(_) => {
                        p.note(&slug, None);
                        app.toast(format!("{} is disconnected.", p.name(&slug)));
                        if let Err(e) = p.load_accounts().await {
                            let _ = told.try_set(Some(e));
                        }
                    }
                    Err(e) => told.set(Some(e)),
                }
            });
        }
    };
    let on = {
        let slug = slug.clone();
        Memo::new(move |_| p.active(&slug).is_some())
    };
    // A connection that worked once and does not any more.
    let stale = {
        let slug = slug.clone();
        move || {
            p.accounts
                .with(|v| {
                    v.iter()
                        .find(|a| a.app == slug && matches!(a.status.as_str(), "EXPIRED" | "INACTIVE" | "REVOKED"))
                        .cloned()
                })
                .filter(|_| !on.get())
        }
    };
    view! {
        <button class="btn quiet small back" on:click=move |_| p.open.set(None)><Icon name="left"/>"All apps"</button>
        {move || match data.get() {
            None => view! { <div aria-label="Loading"><div class="skel"></div><div class="skel"></div></div> }.into_any(),
            Some(Err(e)) => { let load = load.clone(); view! { <div><p class="bad" role="alert">{e}</p><button class="btn" on:click=move |_| load()>"Try again"</button></div> }.into_any() }
            Some(Ok(v)) => {
                let a = &v["app"];
                let tools: Vec<Tool> = serde_json::from_value(v["tools"].clone()).unwrap_or_default();
                let related = v["related"].as_array().cloned().unwrap_or_default();
                let (slug, leave, stale) = (slug.clone(), leave.clone(), stale.clone());
                let no_auth = a["no_auth"] == true;
                let s2 = slug.clone();
                view! {
                    <div class="app-head">
                        <AppIcon name=t(a, "name") logo=t(a, "logo")/>
                        <div class="what"><h2>{t(a, "name")}</h2><p class="soft">{t(a, "description")}</p></div>
                        {move || if on.get() { let leave = leave.clone(); view! { <span class="state on"><Icon name="check"/>"Connected"</span><button class="btn small" class:danger=armed on:blur=move |_| armed.set(false) on:click=leave>{move || if armed.get() { "Click again to disconnect" } else { "Disconnect" }}</button> }.into_any() }
                            else { view! { <ConnectButton slug=s2.clone() no_auth=no_auth/> }.into_any() }}
                    </div>
                    <TryNote slug=slug/>
                    {move || stale().map(|a| view! { <p class="try bad" role="status">{format!("The last connection is {}. {} Connect again to use this app.", a.status.to_lowercase(), a.reason)}</p> })}
                    {move || told.get().map(|e| view! { <p class="bad" role="alert">{e}</p> })}
                    {(!related.is_empty()).then(|| view! { <Together related=related/> })}
                    {(!tools.is_empty()).then(|| view! { <Permissions tools=tools/> })}
                }.into_any()
            }
        }}
    }
}

/// Turn an `mcpServers` file, as other apps use it, into requests. Values that hold a secret
/// go to the keychain when the server is saved.
fn from_json(raw: &str) -> Result<Vec<M>, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("This is not valid JSON: {e}"))?;
    let map = [&v["mcpServers"], &v["servers"], &v["mcp"]["servers"], &v]
        .into_iter()
        .find_map(|x| x.as_object().filter(|o| !o.is_empty() && o.values().all(Value::is_object)))
        .ok_or("No servers found. The file should have an \u{201c}mcpServers\u{201d} object.")?;
    let words = |v: &Value| -> BTreeMap<String, String> {
        v.as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()
    };
    map.iter()
        .map(|(name, s)| {
            let clean: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
            let url = s["url"].as_str().or(s["serverUrl"].as_str()).map(str::to_string);
            let command = s["command"].as_str().filter(|_| url.is_none()).map(str::to_string);
            if url.is_none() && command.is_none() {
                return Err(format!("\u{201c}{name}\u{201d} has neither a command nor a url."));
            }
            Ok(M::McpAdd {
                name: clean,
                command,
                args: s["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.as_str().map(str::to_string))
                    .collect(),
                url,
                token: None,
                headers: words(&s["headers"]),
                env: words(&s["env"]),
            })
        })
        .collect()
}

#[component]
pub fn AddMcp(json: bool, done: Callback<()>) -> impl IntoView {
    let app = expect_context::<App>();
    let form = RwSignal::new(BTreeMap::<&'static str, String>::new());
    let told = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let set = move |k: &'static str, v: String| form.update(|f| drop(f.insert(k, v)));
    let save = move |e: leptos::ev::SubmitEvent| {
        e.prevent_default();
        let get = |k: &str| form.with_untracked(|f| f.get(k).cloned().unwrap_or_default().trim().to_string());
        let list = if json {
            from_json(&get("json"))
        } else {
            let url = get("url");
            // Without a name, the server's host names it.
            let host = url.split("//").nth(1).unwrap_or("").split(['/', ':']).next().unwrap_or("").replace('.', "-");
            Ok(vec![M::McpAdd {
                name: Some(get("name")).filter(|n| !n.is_empty()).unwrap_or(host),
                command: None,
                args: vec![],
                url: Some(url),
                token: Some(get("token")).filter(|t| !t.is_empty()),
                headers: pages::parse_headers(&get("headers")),
                env: BTreeMap::new(),
            }])
        };
        let list = match list {
            Ok(l) => l,
            Err(e) => return told.set(Some(e)),
        };
        busy.set(true);
        spawn_local(async move {
            let (n, mut bad) = (list.len(), vec![]);
            for m in list {
                if let Err(e) = ask(m).await {
                    bad.push(e);
                }
            }
            let _ = busy.try_set(false);
            done.run(());
            if bad.is_empty() {
                app.menu.set(Menu::None);
                app.toast(format!(
                    "Added {n} MCP server{}. Turn it on below after checking it.",
                    if n == 1 { "" } else { "s" }
                ));
            } else {
                told.set(Some(bad.join(" ")));
            }
        });
    };
    let title = if json { "Import MCP from JSON" } else { "Add MCP via URL" };
    view! {
        <div class="modal" on:click=move |_| app.menu.set(Menu::None)>
            <section class="sheet dialog" role="dialog" aria-modal="true" aria-label=title on:click=|e| e.stop_propagation()>
                <header class="top"><span></span><h1>{title}</h1><button class="ib" aria-label="Close" on:click=move |_| app.menu.set(Menu::None)><Icon name="close"/></button></header>
                <form on:submit=save>
                    {if json { view! {
                        <label>"Paste the configuration"<textarea class="field mono" rows="9" autofocus placeholder="{ \"mcpServers\": { \"docs\": { \"url\": \"https://...\" } } }" on:input=move |e| set("json", event_target_value(&e))></textarea></label>
                        <p class="soft fine">"A server with a command is a program that runs on your computer with your rights. Keys in it move to your keychain."</p>
                    }.into_any() } else { view! {
                        <label>"URL"<input type="url" required autofocus placeholder="https://example.com/mcp" on:input=move |e| set("url", event_target_value(&e))/></label>
                        <label>"Name (optional)"<input placeholder="team-docs" on:input=move |e| set("name", event_target_value(&e))/></label>
                        <label>"Token (optional)"<input type="password" autocomplete="off" placeholder="env:NAME, or a token" on:input=move |e| set("token", event_target_value(&e))/></label>
                        <label>"Headers (optional), one per line"<textarea class="field mono" rows="2" placeholder="x-api-key=env:MY_KEY" on:input=move |e| set("headers", event_target_value(&e))></textarea></label>
                    }.into_any() }}
                    {move || told.get().map(|e| view! { <p class="bad" role="alert">{e}</p> })}
                    <div class="row end"><button class="btn" type="button" on:click=move |_| app.menu.set(Menu::None)>"Cancel"</button><button class="btn go" type="submit" disabled=busy>"Add"</button></div>
                </form>
            </section>
        </div>
    }
}

/// The short list in the + menu: connected apps, and switches for MCP servers.
#[component]
pub fn Quick() -> impl IntoView {
    let app = expect_context::<App>();
    let p = app.plug;
    let servers = RwSignal::new(None::<Vec<Value>>);
    let load = move || {
        spawn_local(async move {
            // The servers of the computer are not shown to a phone. An empty list says enough.
            let v = ask(M::McpList).await.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
            let _ = servers.try_set(Some(v));
        });
    };
    load();
    spawn_local(async move {
        if let Ok(v) = ask(M::ComposioStatus).await {
            p.key.set(Some(v["has_key"] == true));
            if v["has_key"] == true {
                let _ = p.load_accounts().await;
            }
        }
    });
    let flip = move |name: String, enabled: bool| {
        spawn_local(async move {
            if let Err(e) = ask(M::McpEnable { name, enabled }).await {
                app.toast(e);
            }
            load();
        });
    };
    let go = move |slug: Option<String>| {
        p.open.set(slug);
        app.go(Page::Plugins);
    };
    let active = move || -> Vec<String> {
        p.accounts.with(|v| v.iter().filter(|a| a.status == "ACTIVE").map(|a| a.app.clone()).collect())
    };
    view! {
        {move || active().into_iter().map(|slug| {
            let logo = p.known.with(|k| k.get(&slug).map(|v| t(v, "logo"))).unwrap_or_default();
            let name = p.name(&slug);
            view! { <button class="item" on:click=move |_| go(Some(slug.clone()))><AppIcon name=name.clone() logo=logo/><span class="text">{name}</span><span class="value">"Connected"</span></button> }
        }).collect_view()}
        {move || servers.get().map(|v| v.into_iter().map(|x| {
            let (name, on) = (t(&x["server"], "name"), x["server"]["enabled"] == true);
            let label = name.clone();
            view! { <button class="item" role="switch" aria-checked=on.to_string() on:click=move |_| flip(name.clone(), !on)><Icon name="link"/><span class="text">{label}</span>{if on { view! { <span class="tick-on"><Icon name="check"/></span> }.into_any() } else { view! { <span class="value">"Off"</span> }.into_any() }}</button> }
        }).collect_view())}
        {move || (active().is_empty() && servers.with(|s| s.as_ref().is_some_and(Vec::is_empty))).then(|| view! { <p class="soft none">"No app or MCP server yet."</p> })}
        <hr/>
        <button class="item" on:click=move |_| go(None)><Icon name="gear"/><span class="text">"Manage plugins"</span><Icon name="right"/></button>
    }
}

#[component]
// Not used by the router any more: Plugins now opens the same page as the web version (connect::Plugins).
#[allow(dead_code)]
pub fn Plugins() -> impl IntoView {
    let app = expect_context::<App>();
    let p = app.plug;
    let refresh = RwSignal::new(0_u64);
    let trouble = RwSignal::new(None::<String>);
    let armed = RwSignal::new(false);
    // The phone signs in with its own key; chats run on the computer with the computer's key.
    let computer = RwSignal::new(None::<bool>);
    spawn_local(async move {
        match ask(M::ComposioStatus).await {
            Ok(v) => p.key.set(Some(v["has_key"] == true)),
            Err(e) => drop(trouble.try_set(Some(e))),
        }
        if bridge::phone()
            && let Ok(v) = bridge::ask_computer(M::ComposioStatus).await
        {
            let _ = computer.try_set(Some(v["has_key"] == true));
        }
    });
    let forget = move |_| {
        if !armed.get_untracked() {
            return armed.set(true);
        }
        armed.set(false);
        spawn_local(async move {
            match ask(M::ComposioKey { key: None }).await {
                Ok(_) => {
                    p.accounts.set(vec![]);
                    p.tries.set(HashMap::new());
                    p.open.set(None);
                    p.key.set(Some(false));
                }
                Err(e) => trouble.set(Some(e)),
            }
        });
    };
    let added = Callback::new(move |()| refresh.update(|n| *n += 1));
    view! {
        <main class="page sheet-page plugins">
            <Top page=Page::Plugins/>
            {move || p.open.get().is_none().then(|| view! {
                <div class="plug-head"><p class="soft">"Let Caius use your apps and tools."</p>
                    <div class="host pick"><button class="btn small" aria-haspopup="dialog" on:click=move |_| app.toggle(Menu::Create)>"Create"<Icon name="down"/></button>
                        <Pop kind=Menu::Create label="Create">
                            <button class="item" on:click=move |_| app.menu.set(Menu::McpUrl)><Icon name="link"/><span class="text">"Add MCP via URL"</span></button>
                            <button class="item" on:click=move |_| app.menu.set(Menu::McpJson)><Icon name="braces"/><span class="text">"Import MCP from JSON"</span></button>
                        </Pop>
                    </div>
                </div>
            })}
            {move || trouble.get().map(|e| view! { <p class="bad" role="alert">{e}</p> })}
            {move || (p.key.get() == Some(true)).then(|| view! {
                <p class="through"><Icon name="shield"/><span>"Connected apps go through Composio, a separate online service. Your requests and the data in them pass through its servers."</span></p>
            })}
            {move || (p.key.get() == Some(true) && computer.get() == Some(false)).then(|| view! {
                <p class="through warn"><Icon name="system"/><span>"Your computer has no Composio key yet, so chats cannot use these apps. Add the same key under Plugins on the computer."</span></p>
            })}
            <NextUp/>
            {move || match (p.key.get(), p.open.get()) {
                (None, _) if trouble.with(Option::is_some) => ().into_any(),
                (None, _) => view! { <div class="skel"></div> }.into_any(),
                (Some(false), _) => view! { <KeyCard/> }.into_any(),
                (Some(true), Some(slug)) => view! { <AppPage slug=slug/> }.into_any(),
                (Some(true), None) => view! { <h2 class="first">"Connect apps"</h2><Catalog/> }.into_any(),
            }}
            {move || p.open.get().is_none().then(|| view! {
                <h2 id="mcp">"MCP servers"</h2>
                {if bridge::phone() { view! { <p class="soft">"MCP servers run on your computer. Add and switch them on there."</p> }.into_any() } else { view! {
                    <p class="soft">"Servers you add yourself. They work without Composio and start switched off."</p>
                    <McpExtra refresh=refresh/>
                }.into_any() }}
                {(p.key.get() == Some(true)).then(|| view! {
                    <div class="line"><span class="what">"Composio key"<small>"Saved. Removing it here does not disconnect your apps at Composio."</small></span>
                        <button class="btn small" class:danger=armed on:blur=move |_| armed.set(false) on:click=forget>{move || if armed.get() { "Click again to remove" } else { "Remove key" }}</button></div>
                })}
            })}
            {move || matches!(app.menu.get(), Menu::McpUrl | Menu::McpJson).then(|| view! { <AddMcp json=app.menu.get_untracked() == Menu::McpJson done=added/> })}
        </main>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_the_files_other_apps_use() {
        let raw = r#"{"mcpServers": {"my docs": {"url": "https://a.b/mcp", "headers": {"x": "env:K"}}, "fs": {"command": "npx", "args": ["-y", "fs"], "env": {"T": "1"}}}}"#;
        let v = from_json(raw).unwrap();
        assert!(
            matches!(&v[0], M::McpAdd { name, command: Some(c), args, env, .. } if name == "fs" && c == "npx" && args.len() == 2 && env["T"] == "1")
        );
        assert!(
            matches!(&v[1], M::McpAdd { name, url: Some(_), headers, .. } if name == "my-docs" && headers["x"] == "env:K")
        );
        assert_eq!(from_json(r#"{"a": {"command": "x"}}"#).unwrap().len(), 1);
        for bad in ["", "[]", "{}", r#"{"mcpServers": {"a": {}}}"#, r#"{"a": 1}"#] {
            assert!(from_json(bad).is_err(), "{bad}");
        }
    }
}
