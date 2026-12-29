//! The Caius interface, for the desktop window and for a browser page. It holds no state of its own beyond what is on screen:
//! everything lives in the daemon and is rebuilt from its events.
#![forbid(unsafe_code)]

mod account;
mod add;
mod artifact;
mod bridge;
mod chat;
mod cloud;
mod connect;
mod cowork;
mod engine;
mod extras;
mod files;
mod fire;
mod gallery;
mod icons;
mod library;
mod live;
mod omni;
mod pages;
mod plugins;
mod prefs;
mod projects;
mod samples;
mod settings;
mod shell;
mod web;

use bridge::{Signal, ask};
use caius_protocol::{ClientMsg as M, ServerEvent as E, ServerMsg, ToolStatus};
use caius_types::{ApprovalView, ChecklistItem, Level, Plan};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, closure::Closure};

#[derive(Clone, PartialEq)]
pub enum Kind {
    You,
    Said,
    Note,
    Bad,
    Report,
    Tool {
        call: String,
        summary: String,
    },
    /// Files the session changed: (path, kind).
    Files(Vec<(String, String)>),
    /// A page the session made: (id, name, version).
    Artifact(String, String, i64),
}

/// One entry of the conversation. Text is a signal, so streaming updates one node only.
#[derive(Clone)]
pub struct Item {
    pub id: usize,
    pub kind: Kind,
    pub text: RwSignal<String>,
    pub status: RwSignal<Option<ToolStatus>>,
}

#[derive(Clone, PartialEq)]
pub enum Card {
    Approval(Box<ApprovalView>),
    Plan(String, Plan),
    Question(String, String, Vec<String>),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Chat,
    Projects,
    Library,
    Settings,
    Account,
    Appearance,
    Memory,
    Capabilities,
    Notifications,
    Privacy,
    Wellbeing,
    Code,
    Plugins,
    Providers,
    Devices,
    Routines,
}

impl Page {
    /// Pages grouped under Settings.
    pub fn is_setting(self) -> bool {
        !matches!(self, Page::Chat | Page::Projects | Page::Library | Page::Plugins)
    }
    /// The part of Caius a page belongs to. Going from one to another lights the fire.
    fn part(self) -> Page {
        if self.is_setting() { Page::Settings } else { self }
    }
}

/// The one menu or dialog that is open.
#[derive(Clone, Copy, PartialEq)]
pub enum Menu {
    None,
    User,
    Model,
    Add,
    Search,
    Create,
    McpUrl,
    McpJson,
    Sort,
    NewProject,
    Design,
    /// The library: whose artifacts to show, and what to make.
    Who,
    New,
    /// The three dots of a page.
    More,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Theme {
    Light,
    Dark,
    System,
}

fn system_dark() -> Option<web_sys::MediaQueryList> {
    window().match_media("(prefers-color-scheme: dark)").ok().flatten()
}

/// Below this width the sidebar is a drawer. Keep in step with style.css.
pub fn narrow() -> bool {
    window().match_media("(max-width: 860px)").ok().flatten().is_some_and(|m| m.matches())
}

#[derive(Clone, PartialEq)]
pub enum Panel {
    Changes(Value),
    Artifact(String, String),
    Files,
    /// Progress, results and context of a task.
    Cowork,
}

#[derive(Clone, Copy)]
pub struct App {
    pub page: RwSignal<Page>,
    pub sessions: RwSignal<Vec<Value>>,
    pub session: RwSignal<Option<Value>>,
    pub items: RwSignal<Vec<Item>>,
    pub card: RwSignal<Option<Card>>,
    pub checklist: RwSignal<Vec<ChecklistItem>>,
    pub panel: RwSignal<Option<Panel>>,
    pub level: RwSignal<Level>,
    pub running: RwSignal<bool>,
    pub meter: RwSignal<Option<(u32, u32)>>,
    pub online: RwSignal<Option<bool>>,
    pub seq: RwSignal<i64>,
    pub theme: RwSignal<Theme>,
    pub system_dark: RwSignal<bool>,
    pub menu: RwSignal<Menu>,
    /// The sidebar on a phone.
    pub drawer: RwSignal<bool>,
    /// The sidebar shows icons only.
    pub rail: RwSignal<bool>,
    pub name: RwSignal<String>,
    /// Text in the message box. It survives visits to other pages.
    pub draft: RwSignal<String>,
    pub compose: add::Compose,
    pub projects: RwSignal<Option<Result<Vec<Value>, String>>>,
    /// The project whose page is open.
    pub open_project: RwSignal<Option<String>>,
    pub designs: RwSignal<Vec<Value>>,
    /// The design system in the form. `None` while writing a new one.
    pub editing: RwSignal<Option<Value>>,
    /// A problem on the start screen, where there is no conversation to show it in.
    pub flash: RwSignal<Option<String>>,
    pub pairing: RwSignal<Option<(String, String, String)>>,
    pub prefs: prefs::Prefs,
    pub plug: plugins::Plug,
    /// Short notes at the edge of the window: (number, text).
    pub toasts: RwSignal<Vec<(u32, String)>>,
    /// (provider, model) used for new sessions.
    pub default_model: RwSignal<(String, String)>,
    pub cloud: cloud::Cloud,
    pub connect: connect::Connect,
    /// (provider, model) of a connected model. `None`: replies are samples.
    pub live: RwSignal<Option<(String, String)>>,
    pub cowork: RwSignal<bool>,
    /// The folder of this computer that is open to Caius.
    pub folder: RwSignal<Option<String>>,
    /// The steps of the last task. They stay after it has ended.
    pub steps: RwSignal<Vec<ChecklistItem>>,
    pub sheet: RwSignal<Option<account::Sheet>>,
    /// The artifact that fills the window.
    pub look: RwSignal<Option<library::Look>>,
    pub tab: RwSignal<library::Tab>,
    /// A message is on its way.
    pub busy: RwSignal<bool>,
    /// Set by sending, so the next message is scrolled into view.
    pub jump: RwSignal<bool>,
}

impl App {
    /// The only place a name is set. The sidebar, greeting, settings and Account all read `name`,
    /// and the name is also kept in the workspace so it survives a restart.
    pub fn set_name(self, n: String) {
        bridge::remember("name", &n);
        web::with(|s| s.name = n.clone());
        web::save(0.0);
        self.name.set(n);
    }

    fn new() -> App {
        let theme = match bridge::recall("theme").as_deref() {
            Some("light") => Theme::Light,
            Some("dark") => Theme::Dark,
            _ => Theme::System,
        };
        let name = bridge::recall("name").unwrap_or_else(|| if bridge::desktop() { "You" } else { "" }.into());
        let prefs = prefs::Prefs::load();
        App {
            page: RwSignal::new(Page::Chat),
            sessions: RwSignal::default(),
            session: RwSignal::default(),
            items: RwSignal::default(),
            card: RwSignal::default(),
            checklist: RwSignal::default(),
            panel: RwSignal::default(),
            level: RwSignal::default(),
            running: RwSignal::new(false),
            meter: RwSignal::default(),
            online: RwSignal::new(None),
            seq: RwSignal::new(0),
            theme: RwSignal::new(theme),
            system_dark: RwSignal::new(system_dark().is_some_and(|m| m.matches())),
            menu: RwSignal::new(Menu::None),
            drawer: RwSignal::new(false),
            rail: RwSignal::new(bridge::recall("rail").as_deref() == Some("1")),
            name: RwSignal::new(name),
            draft: RwSignal::default(),
            compose: add::Compose::new(prefs.folder.now.get_untracked()),
            projects: RwSignal::default(),
            open_project: RwSignal::default(),
            designs: RwSignal::default(),
            editing: RwSignal::default(),
            flash: RwSignal::default(),
            pairing: RwSignal::default(),
            prefs,
            plug: plugins::Plug::new(),
            toasts: RwSignal::default(),
            default_model: RwSignal::default(),
            cloud: cloud::Cloud::new(),
            connect: connect::Connect::new(),
            live: RwSignal::default(),
            cowork: RwSignal::new(false),
            folder: RwSignal::default(),
            steps: RwSignal::default(),
            sheet: RwSignal::default(),
            look: RwSignal::default(),
            tab: RwSignal::new(library::Tab::Artifacts),
            busy: RwSignal::new(false),
            jump: RwSignal::new(false),
        }
    }
    pub fn id(&self) -> Option<String> {
        self.session.with_untracked(|s| s.as_ref()?["id"].as_str().map(str::to_string))
    }
    fn push(&self, kind: Kind, text: String) {
        self.items.update(|v| {
            let id = v.len();
            v.push(Item { id, kind, text: RwSignal::new(text), status: RwSignal::new(None) });
        });
    }
    pub fn bad(&self, t: impl Into<String>) {
        if self.session.with_untracked(Option::is_none) {
            self.flash.set(Some(t.into()));
        } else {
            self.push(Kind::Bad, t.into());
        }
    }

    pub fn dark(&self) -> bool {
        match self.theme.get() {
            Theme::Light => false,
            Theme::Dark => true,
            Theme::System => self.system_dark.get(),
        }
    }
    pub fn set_theme(&self, t: Theme) {
        self.theme.set(t);
        let word = match t {
            Theme::Light => "light",
            Theme::Dark => "dark",
            Theme::System => "system",
        };
        bridge::remember("theme", word);
    }
    pub fn toggle(&self, m: Menu) {
        self.menu.update(|now| *now = if *now == m { Menu::None } else { m });
    }
    pub fn go(&self, p: Page) {
        if self.page.get_untracked().part() != p.part() {
            fire::sweep();
        }
        self.sheet.set(None);
        self.menu.set(Menu::None);
        if p == Page::Projects {
            self.open_project.set(None);
        } else {
            // The page of a project has to be gone first, or it would draw its list once more
            // while it is being taken away.
            let app = *self;
            request_animation_frame(move || {
                if app.page.get_untracked() != Page::Projects {
                    app.open_project.set(None);
                }
            });
        }
        self.drawer.set(false);
        // Setting the same page again would build it twice.
        if self.page.get_untracked() != p {
            self.page.set(p);
        }
    }
    pub fn show_project(&self, id: String) {
        if self.page.get_untracked() == Page::Projects {
            fire::sweep();
        }
        self.go(Page::Projects);
        self.open_project.set(Some(id));
    }
    /// One step back, for Android's Back button. False if there is nothing left to leave.
    pub fn back(&self) -> bool {
        let page = self.page.get_untracked();
        if self.menu.get_untracked() != Menu::None {
            self.menu.set(Menu::None);
        } else if self.sheet.with_untracked(Option::is_some) {
            self.sheet.set(None);
        } else if self.look.with_untracked(Option::is_some) {
            self.look.set(None);
        } else if self.drawer.get_untracked() {
            self.drawer.set(false);
        } else if page == Page::Projects && self.open_project.with_untracked(Option::is_some) {
            self.open_project.set(None);
        } else if page != Page::Chat {
            self.go(settings::place(page).1.unwrap_or(Page::Chat));
        } else if self.panel.with_untracked(Option::is_some) {
            self.panel.set(None);
        } else {
            return false;
        }
        true
    }
    /// The button at the top of the sidebar.
    pub fn fold(&self) {
        if narrow() {
            self.drawer.set(false);
        } else {
            self.rail.update(|r| *r = !*r);
            bridge::remember("rail", if self.rail.get_untracked() { "1" } else { "0" });
        }
    }
    /// Empty the conversation view.
    fn clear(&self) {
        self.items.set(vec![]);
        self.card.set(None);
        self.checklist.set(vec![]);
        self.steps.set(vec![]);
        self.panel.set(None);
        self.running.set(false);
        self.meter.set(None);
        self.seq.set(0);
        self.level.set(Level::Ask);
        self.flash.set(None);
    }
    /// Forget the open chat without leaving the page.
    pub fn empty_chat(&self) {
        self.session.set(None);
        self.compose.reset(self.prefs.folder.now.get_untracked());
        self.clear();
    }
    /// Show a short note. It leaves by itself unless the user asked for notes to stay.
    pub fn toast(&self, t: impl Into<String>) {
        let id = self.toasts.with_untracked(|v| v.last().map_or(1, |l| l.0 + 1));
        self.toasts.update(|v| v.push((id, t.into())));
        let app = *self;
        if self.prefs.popups.now.get_untracked() != "stay" {
            spawn_local(async move {
                gloo_timers::future::TimeoutFuture::new(6000).await;
                app.toasts.update(|v| v.retain(|t| t.0 != id));
            });
        }
    }
    /// Tell the user that an answer is needed while they look elsewhere.
    fn wants(&self, what: &str) {
        if self.prefs.notify_ask.now.get_untracked() {
            bridge::notify("Caius needs your answer", what);
        }
    }
    pub fn new_chat(&self) {
        self.empty_chat();
        self.cowork.set(false);
        self.go(Page::Chat);
        if !narrow() {
            chat::focus_box();
        }
    }
    pub fn note(&self, t: impl Into<String>) {
        self.push(Kind::Note, t.into());
    }
    fn tool(&self, call: &str) -> Option<Item> {
        self.items.with_untracked(|v| {
            v.iter().rev().find(|i| matches!(&i.kind, Kind::Tool { call: c, .. } if c == call)).cloned()
        })
    }

    /// Send a request whose reply does not matter, showing any error in the conversation.
    pub fn act(self, m: M) {
        spawn_local(async move {
            if let Err(e) = ask(m).await {
                self.bad(e);
            }
        });
    }

    /// Read the default provider and model from the daemon.
    pub fn load_default(self) {
        spawn_local(async move {
            if let Ok(v) = ask(M::ProviderList).await {
                let p = v["default"]["provider"].as_str().unwrap_or("").to_string();
                let m = v["default"]["model"].as_str().unwrap_or("").to_string();
                self.default_model.set((p, m));
            }
        });
    }

    pub fn refresh(self) {
        spawn_local(async move {
            if let Ok(v) = ask(M::ListSessions { query: None, limit: Some(60) }).await {
                self.sessions.set(v.as_array().cloned().unwrap_or_default());
            }
        });
    }

    pub async fn open(self, id: String) {
        match ask(M::GetSession { session: id.clone() }).await {
            Ok(v) => {
                self.clear();
                self.level.set(serde_json::from_value(v["level"].clone()).unwrap_or_default());
                self.session.set(Some(v["session"].clone()));
                self.cowork.set(v["session"]["cowork"] == true);
                if self.cowork.get_untracked() && !narrow() {
                    self.panel.set(Some(Panel::Cowork));
                }
                self.go(Page::Chat);
                // Events rebuild the view, including a card that still waits for an answer.
                self.act(M::Subscribe { session: id, since_seq: 0 });
            }
            Err(e) => self.bad(e),
        }
    }

    fn message(self, m: ServerMsg) {
        match m {
            ServerMsg::Event { session, seq, event }
                if Some(&session) == self.id().as_ref() && seq > self.seq.get_untracked() =>
            {
                self.seq.set(seq);
                self.event(event);
            }
            ServerMsg::PairingRequest { pairing, device_name, check_code } => {
                self.pairing.set(Some((pairing, device_name, check_code)));
                self.page.set(Page::Devices);
            }
            _ => {}
        }
    }

    fn event(self, e: E) {
        match e {
            E::UserMessage { text } => self.push(Kind::You, text),
            E::RunStarted { .. } => {
                self.running.set(true);
                self.refresh();
            }
            E::TextDelta { text, .. } => {
                let last = self.items.with_untracked(|v| v.last().filter(|i| i.kind == Kind::Said).map(|i| i.text));
                match last {
                    Some(t) => t.update(|t| t.push_str(&text)),
                    None => self.push(Kind::Said, text),
                }
            }
            E::ToolStarted { call, summary, .. } => self.push(Kind::Tool { call, summary }, String::new()),
            E::ToolOutput { call, chunk, .. } => {
                if let Some(i) = self.tool(&call) {
                    i.text.update(|t| {
                        t.push_str(&chunk);
                        let cut = t.ceil_char_boundary(t.len().saturating_sub(40_000));
                        t.drain(..cut);
                    });
                }
            }
            E::ToolFinished { call, status, preview, .. } => {
                if let Some(i) = self.tool(&call) {
                    i.status.set(Some(status));
                    if status != ToolStatus::Ok || i.text.with_untracked(String::is_empty) {
                        i.text.set(preview);
                    }
                }
            }
            E::ApprovalNeeded { approval } => {
                self.wants(&approval.summary);
                self.card.set(Some(Card::Approval(Box::new(approval))));
            }
            E::ApprovalResolved { decision, by, .. } => {
                self.card.set(None);
                self.note(format!(
                    "{} by {by}",
                    if decision == caius_protocol::Decision::Reject { "Rejected" } else { "Approved" }
                ));
            }
            E::PlanProposed { run, plan } => {
                self.wants(&plan.goal);
                self.card.set(Some(Card::Plan(run, plan)));
            }
            E::PlanResolved { approved, .. } => {
                // Keep an approved plan readable after its card closes.
                if let Some(Card::Plan(_, p)) = self.card.get_untracked().filter(|_| approved) {
                    let steps: Vec<String> =
                        p.steps.iter().enumerate().map(|(i, s)| format!("{}. {s}", i + 1)).collect();
                    self.push(Kind::Said, format!("## {}\n\n{}", p.goal, steps.join("\n")));
                }
                self.card.set(None);
                self.note(if approved { "Plan approved" } else { "Plan rejected" });
            }
            E::QuestionAsked { question, text, options } => {
                self.wants(&text);
                self.card.set(Some(Card::Question(question, text, options)))
            }
            E::QuestionAnswered { answer, .. } => {
                self.card.set(None);
                self.note(format!("You answered: {answer}"));
            }
            E::Checklist { items, .. } => {
                self.steps.set(items.clone());
                self.checklist.set(items);
            }
            E::MemorySaved { subject, fact, .. } => {
                self.note(format!("Memory saved: {subject}: {fact}. Change it under Your Caius."))
            }
            E::MemoryUsed { facts, .. } => self.note(format!("Memories used: {}", facts.join(" · "))),
            E::ContextMeter { used, available, .. } => self.meter.set(Some((used, available))),
            E::ArtifactCreated { id, name, version } => {
                // On a phone the page would cover the chat, so it opens on request there.
                if !narrow() && !self.cowork.get_untracked() {
                    self.panel.set(Some(Panel::Artifact(id.clone(), name.clone())));
                }
                self.push(Kind::Artifact(id, name, version), String::new());
            }
            E::Notice { text } => self.note(text),
            E::Error { message, .. } => self.bad(message),
            E::RunFinished { detail, .. } => {
                self.running.set(false);
                if self.prefs.notify_done.now.get_untracked() {
                    bridge::notify(
                        "Caius is finished",
                        if detail.is_empty() { "The answer is ready." } else { &detail },
                    );
                }
                self.checklist.set(vec![]);
                // A plan-only run leaves its plan on screen to read.
                if !matches!(self.card.get_untracked(), Some(Card::Plan(..))) || detail.starts_with("Stopped") {
                    self.card.set(None);
                }
                let shown = self.items.with_untracked(|v| {
                    v.last().is_some_and(|i| i.kind == Kind::Bad && i.text.get_untracked() == detail)
                });
                if !detail.is_empty() && !shown {
                    self.push(Kind::Report, detail);
                }
                files::push_changed(self);
                self.refresh();
            }
            E::StateChanged { .. }
            | E::ThinkingDelta { .. }
            | E::Evidence { .. }
            | E::Checkpoint { .. }
            | E::UsageUpdated { .. } => {}
        }
    }
}

#[component]
fn Root() -> impl IntoView {
    let app = App::new();
    provide_context(app);
    spawn_local(async move {
        bridge::on_message(move |s| match s {
            Signal::Online(on) => {
                app.online.set(Some(on));
                if on {
                    app.refresh();
                    app.load_default();
                    app.load_projects();
                    app.load_designs();
                    // Continue exactly where the view stopped.
                    if let Some(id) = app.id() {
                        app.act(M::Subscribe { session: id, since_seq: app.seq.get_untracked() });
                    }
                }
            }
            Signal::Msg(m) => app.message(*m),
            Signal::Returned(_, ok) if bridge::web() => app.composio_back(ok),
            Signal::Returned(account, ok) => app.plug.came_back(account, ok),
            Signal::Code(code, state) => app.composio_code(code, state),
        })
        .await;
        // The first "online" may have fired before the listener existed.
        match ask(M::Status).await {
            Ok(_) => {
                app.online.set(Some(true));
                app.refresh();
                app.load_default();
                app.load_projects();
                app.load_designs();
            }
            Err(_) => app.online.set(Some(false)),
        }
        if bridge::web() {
            app.cloud.load().await;
            app.settle_model();
        }
    });
    fire::open(app);
    if bridge::web() {
        bridge::on_artifact(move |raw| async move {
            let v: Value = serde_json::from_str(&raw).unwrap_or_default();
            let word = |k: &str| v[k].as_str().unwrap_or("").to_string();
            let r = if word("what") == "complete" {
                app.toast("This artifact is asking your model.");
                live::complete("You answer for a small app inside a page. Give only what it asks for.", &word("prompt"))
                    .await
                    .map(Value::from)
            } else {
                let r = web::with(|s| s.store(&word("artifact"), &word("what"), &word("key"), &word("value")));
                web::save(900.0);
                r.unwrap_or_else(|| Err("Caius is still starting.".into()))
            };
            match r {
                Ok(v) => json!({"value": v}).to_string(),
                Err(e) => json!({"error": e}).to_string(),
            }
        });
    }
    Effect::new(move |_| {
        if let Some(e) = document().document_element() {
            let _ = e.set_attribute("data-theme", if app.dark() { "dark" } else { "light" });
        }
    });
    if let Some(m) = system_dark() {
        let m2 = m.clone();
        let f = Closure::<dyn FnMut()>::new(move || app.system_dark.set(m2.matches()));
        let _ = m.add_event_listener_with_callback("change", f.as_ref().unchecked_ref());
        f.forget();
    }
    app.prefs.apply();
    bridge::on_back(move || app.back());
    // Count minutes only while the window is in front.
    spawn_local(async move {
        let mut minutes = 0;
        loop {
            gloo_timers::future::TimeoutFuture::new(60_000).await;
            minutes += u32::from(!document().hidden());
            let every = app.prefs.breaks.now.get_untracked().parse().unwrap_or(0);
            if every > 0 && minutes >= every {
                minutes = 0;
                app.toast("Time for a short break? Look away from the screen and stretch.");
            }
        }
    });
    let keys = window_event_listener(leptos::ev::keydown, move |e| {
        let typing = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).is_some_and(|t| {
            matches!(t.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT") || t.has_attribute("contenteditable")
        });
        let plain = !typing && !e.ctrl_key() && !e.meta_key() && !e.alt_key() && e.key().chars().count() == 1;
        if plain && e.key() != " " && app.prefs.keys.now.get_untracked() && app.menu.get_untracked() == Menu::None {
            if e.key() == "/" {
                e.prevent_default();
                match document().query_selector("[data-search]").ok().flatten() {
                    Some(f) => drop(f.unchecked_into::<web_sys::HtmlElement>().focus()),
                    None => app.menu.set(Menu::Search),
                }
            } else if app.page.get_untracked() == Page::Chat
                && let Some(b) = document().get_element_by_id("message")
            {
                // The key itself then lands in the message box.
                let _ = b.unchecked_into::<web_sys::HtmlElement>().focus();
            }
        } else if e.key() == "Escape" {
            if app.menu.get_untracked() != Menu::None {
                app.menu.set(Menu::None);
            } else if app.look.with_untracked(Option::is_some) {
                app.look.set(None);
            } else if app.sheet.with_untracked(Option::is_some) {
                app.sheet.set(None);
            } else {
                app.drawer.set(false);
            }
        } else if e.key().eq_ignore_ascii_case("k") && (e.ctrl_key() || e.meta_key()) {
            e.prevent_default();
            app.toggle(Menu::Search);
        }
    });
    on_cleanup(move || keys.remove());
    view! {
        <div class="shell" class:rail=app.rail>
            <shell::Sidebar/>
            {move || match app.page.get() {
                Page::Chat => view! { <chat::Chat/> }.into_any(),
                Page::Settings => view! { <settings::Home/> }.into_any(),
                Page::Account if bridge::web() => view! { <account::Account/> }.into_any(),
                Page::Providers => view! { <account::Account/> }.into_any(),
                Page::Account => view! { <settings::Account/> }.into_any(),
                Page::Library => view! { <library::Library/> }.into_any(),
                Page::Appearance => view! { <settings::Appearance/> }.into_any(),
                Page::Capabilities => view! { <settings::Capabilities/> }.into_any(),
                Page::Notifications => view! { <settings::Notifications/> }.into_any(),
                Page::Privacy => view! { <settings::Privacy/> }.into_any(),
                Page::Wellbeing => view! { <settings::Wellbeing/> }.into_any(),
                Page::Code => view! { <settings::Code/> }.into_any(),
                Page::Projects => view! { <projects::Projects/> }.into_any(),
                Page::Plugins if bridge::web() => view! { <connect::Plugins/> }.into_any(),
                Page::Plugins => view! { <plugins::Plugins/> }.into_any(),
                p => view! { <pages::Data page=p/> }.into_any(),
            }}
            <Show when=move || app.menu.get() == Menu::Search><shell::Search/></Show>
            <Show when=move || app.menu.get() == Menu::NewProject><projects::NewProject/></Show>
            <Show when=move || app.menu.get() == Menu::Design><add::DesignForm/></Show>
            <account::Sheets/>
            <library::Viewer/>
            <div class="toasts" aria-live="polite">
                <For each=move || app.toasts.get() key=|t| t.0 let:t>
                    <div class="toast"><span>{t.1}</span><button class="ib" aria-label="Dismiss" on:click=move |_| app.toasts.update(|v| v.retain(|x| x.0 != t.0))><icons::Icon name="close"/></button></div>
                </For>
            </div>
        </div>
    }
}

#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn complain(text: &str);
}

fn main() {
    // Without this, a crash in the browser says nothing but \u{201c}unreachable\u{201d}.
    std::panic::set_hook(Box::new(|i| complain(&format!("Caius crashed: {i}"))));
    // A page that hosts the interface provides `#caius`; the desktop window uses its body.
    match document().get_element_by_id("caius") {
        Some(e) => {
            e.set_inner_html("");
            leptos::mount::mount_to(e.unchecked_into(), Root).forget();
        }
        None => leptos::mount::mount_to_body(Root),
    }
}
