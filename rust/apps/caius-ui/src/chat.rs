//! Conversation, cards, composer and side panels.
use crate::add::{AddMenu, Attached};
use crate::bridge::{artifact_url, ask};
use crate::extras::ModelPick;
use crate::files::{self, FilesPanel};
use crate::icons::{Flame, Icon};
use crate::shell::{MenuButton, NewButton, PhoneTop};
use crate::*;
use caius_protocol::Decision;
use caius_types::{Block, Mode, Risk};
use gloo_timers::future::TimeoutFuture;
use wasm_bindgen_futures::JsFuture;

/// Messages kept in the page at first, and added at a time.
const PAGE: usize = 60;

/// Pasted text larger than this becomes an attached .txt file, not text in the box.
const PASTE_LIMIT: usize = 100 * 1024;

/// Inline `code` and **bold**. Everything becomes text nodes, so model output can never
/// inject markup or load remote images (SEC-03).
fn inline(t: &str) -> Vec<AnyView> {
    let mut out = vec![];
    for (i, part) in t.split('`').enumerate() {
        if i % 2 == 1 {
            out.push(view! { <code>{part.to_string()}</code> }.into_any());
        } else {
            for (j, b) in part.split("**").enumerate() {
                out.push(if j % 2 == 1 {
                    view! { <strong>{b.to_string()}</strong> }.into_any()
                } else {
                    b.to_string().into_any()
                });
            }
        }
    }
    out
}

fn rich(t: &str) -> Vec<AnyView> {
    let mut out = vec![];
    for (i, part) in t.split("```").enumerate() {
        if i % 2 == 1 {
            let body = part.split_once('\n').map_or(part, |x| x.1);
            let (code, copied) = (body.trim_end().to_string(), RwSignal::new(false));
            let text = code.clone();
            let copy = move |_| {
                let done = window().navigator().clipboard().write_text(&text);
                spawn_local(async move { copied.set(JsFuture::from(done).await.is_ok()) });
            };
            out.push(view! {
                <div class="code"><button class="ib" title="Copy" aria-label=move || if copied.get() { "Copied" } else { "Copy the code" } on:click=copy>{move || view! { <Icon name=if copied.get() { "check" } else { "copy" }/> }}</button><pre>{code}</pre></div>
            }.into_any());
        } else {
            for p in part.split("\n\n").filter(|p| !p.trim().is_empty()) {
                let head = p.trim_start().trim_start_matches('#');
                out.push(if p.trim_start().starts_with('#') && !p.trim().contains('\n') {
                    view! { <h2>{inline(head.trim())}</h2> }.into_any()
                } else {
                    view! { <p>{inline(p.trim_matches('\n'))}</p> }.into_any()
                });
            }
        }
    }
    out
}

/// Press and hold for 1.2 s; letting go drains it (POL-09). Works with Space and Enter too.
#[component]
fn Hold(label: &'static str, done: Callback<()>) -> impl IntoView {
    let held = RwSignal::new(false);
    let turn = RwSignal::new(0u32);
    let start = move || {
        if held.get_untracked() {
            return;
        }
        held.set(true);
        turn.update(|t| *t += 1);
        let mine = turn.get_untracked();
        spawn_local(async move {
            TimeoutFuture::new(1200).await;
            if held.try_get_untracked() == Some(true) && turn.get_untracked() == mine {
                held.set(false);
                done.run(());
            }
        });
    };
    let is_key = |k: &str| k == " " || k == "Enter";
    view! {
        <button class="btn danger hold" class:held=held aria-description="Press and hold to confirm"
            on:pointerdown=move |_| start() on:pointerup=move |_| held.set(false) on:pointerleave=move |_| held.set(false) on:blur=move |_| held.set(false)
            on:keydown=move |e| if is_key(&e.key()) { e.prevent_default(); start() } on:keyup=move |_| held.set(false)>
            {label}
        </button>
    }
}

#[component]
fn CardView(card: Card) -> impl IntoView {
    let app = expect_context::<App>();
    let text = RwSignal::new(String::new());
    let some = move || Some(text.get_untracked()).filter(|t| !t.trim().is_empty());
    match card {
        Card::Approval(a) => {
            let risky = matches!(a.risk, Risk::Destructive | Risk::Secret);
            let hold = a.risk == Risk::Destructive;
            let (id, hash) = (a.id.clone(), a.args_hash.clone());
            let answer = Callback::new(move |d: Decision| {
                app.act(M::Approve {
                    approval: id.clone(),
                    decision: d,
                    note: some().filter(|_| d == Decision::Reject),
                    args_hash: hash.clone(),
                })
            });
            view! {
                <section class="card" class:risky=risky aria-live="assertive" aria-label="Approval needed">
                    <h2>{a.summary.clone()}</h2>
                    <pre>{a.detail.clone()}</pre>
                    <p class="soft">{format!("Risk: {}. Asking because {}. Folder: {}", a.risk.as_str(), a.why, a.cwd)}</p>
                    {(!a.model_reason.is_empty()).then(|| view! { <p class="soft">{format!("The model says: \u{201c}{}\u{201d}", a.model_reason)}</p> })}
                    <div class="row">
                        {if hold {
                            view! { <Hold label="Hold to allow once" done=Callback::new(move |()| answer.run(Decision::AllowOnce))/> }.into_any()
                        } else {
                            view! {
                                <button class="btn go" on:click=move |_| answer.run(Decision::AllowOnce)>"Allow once"</button>
                                <button class="btn" on:click=move |_| answer.run(Decision::AllowSession)>"Allow for this session"</button>
                            }.into_any()
                        }}
                        <button class="btn" on:click=move |_| answer.run(Decision::Reject)>"Reject"</button>
                        <input style="flex:1;min-width:160px" aria-label="Note for a rejection" placeholder="Why not? (optional, sent with Reject)" prop:value=text on:input=move |e| text.set(event_target_value(&e))/>
                    </div>
                </section>
            }.into_any()
        }
        Card::Plan(run, p) => {
            let (r1, r2) = (run.clone(), run);
            let list = |title: &'static str, v: Vec<String>| {
                (!v.is_empty()).then(|| view! { <p><strong>{title}": "</strong>{v.join(", ")}</p> })
            };
            view! {
                <section class="card" aria-live="polite" aria-label="Plan">
                    <h2>{p.goal.clone()}</h2>
                    <ol>{p.steps.iter().map(|s| view! { <li>{s.clone()}</li> }).collect_view()}</ol>
                    {list("Files", p.files.clone())}{list("Risks", p.risks.clone())}
                    <p><strong>"Check: "</strong>{p.verification.clone()}</p>
                    // A plan-only run is over by now: its plan can be read but not approved.
                    {move || if app.running.get() { let (r1, r2) = (r1.clone(), r2.clone()); view! {
                        <div class="row">
                            <button class="btn go" on:click=move |_| app.act(M::ApprovePlan { run: r1.clone(), approve: true, edits: some() })>"Approve"</button>
                            <button class="btn" on:click=move |_| app.act(M::ApprovePlan { run: r2.clone(), approve: false, edits: some() })>"Reject"</button>
                            <input style="flex:1;min-width:160px" aria-label="Changes to the plan" placeholder="Changes to the plan (optional)" prop:value=text on:input=move |e| text.set(event_target_value(&e))/>
                        </div>
                    }.into_any() } else { view! { <button class="btn" on:click=move |_| app.card.set(None)>"Close"</button> }.into_any() }}
                </section>
            }.into_any()
        }
        Card::Question(id, q, options) => {
            let send = Callback::new(move |answer: String| app.act(M::AnswerQuestion { question: id.clone(), answer }));
            view! {
                <section class="card" aria-live="assertive" aria-label="Question">
                    <h2>{q}</h2>
                    <div class="row">{options.into_iter().map(|o| { let o2 = o.clone(); view! { <button class="btn" on:click=move |_| send.run(o2.clone())>{o}</button> } }).collect_view()}</div>
                    <form on:submit=move |e| { e.prevent_default(); if let Some(t) = some() { send.run(t) } } style="margin-bottom:0">
                        <input aria-label="Your answer" placeholder="Or write your own answer and press Enter" prop:value=text on:input=move |e| text.set(event_target_value(&e))/>
                    </form>
                </section>
            }.into_any()
        }
    }
}

/// Copy text to the clipboard. Used by the buttons under each message.
fn copy_text(text: String) {
    let done = window().navigator().clipboard().write_text(&text);
    spawn_local(async move {
        let _ = JsFuture::from(done).await;
    });
}

/// Read a reply aloud with the browser's speech voice. Nothing is sent anywhere.
fn read_aloud(text: &str) {
    let code = format!(
        "speechSynthesis.cancel();speechSynthesis.speak(new SpeechSynthesisUtterance({}));",
        serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into())
    );
    let _ = js_sys::eval(&code);
}

/// The row under a message: copy, and for replies read aloud and a local thumbs up or down.
fn message_actions(text: RwSignal<String>, reply: bool) -> AnyView {
    let liked = RwSignal::new(None::<bool>);
    view! {
        <div class="msg-actions" class:you-acts=!reply>
            <button class="ib" title="Copy" aria-label="Copy" on:click=move |_| copy_text(text.get_untracked())><Icon name="copy"/></button>
            {reply.then(|| view! {
                <button class="ib" title="Read aloud" aria-label="Read aloud" on:click=move |_| read_aloud(&text.get_untracked())><Icon name="speaker"/></button>
                <button class="ib" class:on=move || liked.get() == Some(true) title="Good answer" aria-label="Good answer" aria-pressed=move || (liked.get() == Some(true)).to_string() on:click=move |_| liked.update(|v| *v = if *v == Some(true) { None } else { Some(true) })><Icon name="thumb-up"/></button>
                <button class="ib" class:on=move || liked.get() == Some(false) title="Bad answer" aria-label="Bad answer" aria-pressed=move || (liked.get() == Some(false)).to_string() on:click=move |_| liked.update(|v| *v = if *v == Some(false) { None } else { Some(false) })><Icon name="thumb-down"/></button>
            })}
        </div>
    }
    .into_any()
}

fn item(i: Item) -> AnyView {
    let t = i.text;
    match i.kind {
        Kind::You => {
            let typed = RwSignal::new(t.with_untracked(|t| caius_types::split_attachments(t).1));
            view! {
                <div class="you">{move || {
                    let (files, said) = t.with(|t| caius_types::split_attachments(t));
                    view! {
                        {(!files.is_empty()).then(|| view! { <span class="sent">{files.into_iter().map(|n| view! { <span class="chip"><Icon name="file"/>{n}</span> }).collect_view()}</span> })}
                        {said}
                    }
                }}</div>
                {message_actions(typed, false)}
            }
            .into_any()
        }
        Kind::Said => {
            let plain = RwSignal::new(t.with_untracked(|t| t.clone()));
            view! {
                <div class="said">{move || t.with(|t| rich(t))}</div>
                {message_actions(plain, true)}
            }
            .into_any()
        }
        Kind::Note => view! { <div class="note">{t}</div> }.into_any(),
        Kind::Bad => view! { <div class="bad" role="alert">{t}</div> }.into_any(),
        Kind::Report => view! { <pre class="report">{t}</pre> }.into_any(),
        Kind::Artifact(id, name, version) => {
            let app = expect_context::<App>();
            let (n, note) = (name.clone(), format!("Version {version}. Open the preview."));
            // The preview shows here in the conversation, in the same isolated frame as the side panel.
            let src = RwSignal::new(String::new());
            let (for_frame, title) = (id.clone(), name.clone());
            spawn_local(async move {
                // On the phone the artifact lives in the Rust engine, not in the browser-side workspace copy.
                let url = if bridge::web() && !bridge::phone() {
                    web::artifact_url(&for_frame, None)
                } else {
                    artifact_url(&for_frame).await
                };
                drop(src.try_set(url));
            });
            view! {
                <div class="made-card">
                    <button class="made" on:click=move |_| app.panel.set(Some(Panel::Artifact(id.clone(), n.clone())))>
                        <Icon name="file"/><span class="text"><strong>{name}</strong><span class="soft">{note}</span></span><Icon name="right"/>
                    </button>
                    <iframe class="made-preview" title=title sandbox="allow-scripts allow-forms allow-modals" src=src></iframe>
                </div>
            }
            .into_any()
        }
        Kind::Files(list) => {
            let app = expect_context::<App>();
            view! {
                <section class="report" aria-label="Files changed in this session">
                    <p class="soft">"Changed in this session so far:"</p>
                    {list.into_iter().map(|(p, k)| {
                        let deleted = k == "deleted";
                        let (p2, label) = (p.clone(), format!("{k}  {p}"));
                        view! {
                            <div class="entry">
                                <div class="mono">{label}</div>
                                {(!deleted).then(|| view! {
                                    <button class="btn" on:click=move |_| files::download(app, app.id().unwrap_or_default(), p2.clone())>"Download"</button>
                                })}
                            </div>
                        }
                    }).collect_view()}
                </section>
            }
            .into_any()
        }
        Kind::Tool { summary, .. } => {
            let st = move || match i.status.get() {
                None => ("Running", "st-run"),
                Some(ToolStatus::Ok) => ("Done", "st-ok"),
                Some(ToolStatus::Error) => ("Failed", "st-err"),
                Some(ToolStatus::Denied) => ("Refused", "st-no"),
            };
            view! {
                <details class="tool">
                    <summary><span class="mono">{summary}</span><span class=move || st().1>{move || st().0}</span></summary>
                    <pre>{move || t.with(|t| if t.is_empty() { "No output yet.".to_string() } else { t.clone() })}</pre>
                </details>
            }.into_any()
        }
    }
}

#[component]
fn SidePanel(panel: Panel) -> impl IntoView {
    let app = expect_context::<App>();
    let close = move || view! { <button class="ib" aria-label="Close the panel" on:click=move |_| app.panel.set(None)><Icon name="close"/></button> };
    match panel {
        Panel::Artifact(id, name) => {
            let src = RwSignal::new(String::new());
            let version = RwSignal::new(None::<usize>);
            let (id2, mark) = (id.clone(), id.clone());
            let tools = bridge::web().then(|| view! { <library::Tools id=id.clone() version=version in_chat=true/> });
            Effect::new(move |_| {
                let (id, v) = (id2.clone(), version.get());
                spawn_local(async move {
                    let url = if bridge::web() { web::artifact_url(&id, v) } else { artifact_url(&id).await };
                    drop(src.try_set(url));
                });
            });
            view! {
                <aside class="panel">
                    <div class="bar"><h1>{name.clone()}</h1>{tools}{close()}</div>
                    // Scripts run only inside this isolated frame, without network or app access (ART-02, ART-03).
                    <iframe title=name data-artifact=mark sandbox="allow-scripts allow-forms allow-modals" src=src></iframe>
                </aside>
            }
            .into_any()
        }
        Panel::Cowork => view! { <cowork::Side/> }.into_any(),
        Panel::Files => view! {
            <aside class="panel">
                <div class="bar"><h1>"Files"</h1>{close()}</div>
                <div class="body"><FilesPanel/></div>
            </aside>
        }
        .into_any(),
        Panel::Changes(v) => {
            let cp = v["checkpoint"].as_str().map(str::to_string);
            let undo = move |cp: String, path: Option<String>, force: bool| {
                spawn_local(async move {
                    match ask(M::Revert { checkpoint: cp, paths: path.map(|p| vec![p]), force }).await {
                        Ok(r) if r["needs_force"].is_array() => {
                            let files: Vec<&str> =
                                r["needs_force"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                            app.bad(format!(
                                "Not undone. {} Files: {}",
                                r["note"].as_str().unwrap_or(""),
                                files.join(", ")
                            ));
                        }
                        Ok(r) => {
                            app.note(format!("Files put back. {}", r["note"].as_str().unwrap_or("")));
                            app.panel.set(None);
                        }
                        Err(e) => app.bad(e),
                    }
                })
            };
            let files = v["files"].as_array().cloned().unwrap_or_default();
            let diff = v["diff"].as_str().unwrap_or("").to_string();
            let cp2 = cp.clone();
            view! {
                <aside class="panel">
                    <div class="bar"><h1>"Changes"</h1>
                        {cp2.filter(|_| !files.is_empty()).map(|c| view! { <button class="btn" on:click=move |_| undo(c.clone(), None, false)>"Undo all"</button> })}
                        {close()}
                    </div>
                    <div class="body">
                        {files.is_empty().then(|| view! { <p class="soft">"No files changed since the last checkpoint."</p> })}
                        {files.iter().map(|f| {
                            let p = f["path"].as_str().unwrap_or("").to_string();
                            let (c, p2) = (cp.clone().unwrap_or_default(), p.clone());
                            view! { <div class="entry"><div class="mono">{f["kind"].as_str().unwrap_or("").to_string()}" "{p}</div><button class="btn" on:click=move |_| undo(c.clone(), Some(p2.clone()), false)>"Undo"</button></div> }
                        }).collect_view()}
                        <div class="diff">{diff.lines().take(4000).map(|l| {
                            let c = if l.starts_with("+++") || l.starts_with("---") || l.starts_with("@@") || l.starts_with("diff ") { "h" } else if l.starts_with('+') { "a" } else if l.starts_with('-') { "d" } else { "" };
                            view! { <div class=c>{if l.is_empty() { " ".to_string() } else { l.to_string() }}</div> }
                        }).collect_view()}</div>
                    </div>
                </aside>
            }.into_any()
        }
    }
}

impl App {
    /// Send what is in the message box, in the open chat or a new one.
    pub fn send(self) {
        let app = self;
        let add::Compose { files: attachments, folder, plan, .. } = app.compose;
        let text = app.draft.get_untracked();
        let files = attachments.get_untracked();
        if (text.trim().is_empty() && files.is_empty()) || app.busy.get_untracked() {
            return;
        }
        app.busy.set(true);
        app.jump.set(app.prefs.jump.now.get_untracked());
        app.flash.set(None);
        let plan_only = plan.get_untracked();
        let no_web = !app.prefs.web.now.get_untracked();
        let (cowork, level) = (app.cowork.get_untracked(), app.level.get_untracked());
        let mut content: Vec<Block> = files.iter().flat_map(Attached::blocks).collect();
        if !text.trim().is_empty() {
            content.push(Block::Text { text: text.clone() });
        }
        spawn_local(async move {
            let id = match app.id() {
                Some(id) => Ok(id),
                None => {
                    let f = folder.get_untracked().trim().to_string();
                    let mode = if f.is_empty() { Mode::Chat } else { Mode::Code };
                    match ask(M::CreateSession {
                        project: app.compose.project.get_untracked(),
                        mode,
                        cwd: (!f.is_empty()).then_some(f),
                        incognito: false,
                    })
                    .await
                    {
                        Ok(s) => {
                            let id = s["id"].as_str().unwrap_or("").to_string();
                            if let Some(design) = app.compose.design.get_untracked()
                                && let Err(e) = ask(M::SetDesign { session: id.clone(), design: Some(design) }).await
                            {
                                app.toast(format!("The design system is not used: {e}"));
                            }
                            if bridge::web() {
                                web::with(|s| s.set_cowork(&id, cowork));
                                if cowork && level == Level::Auto {
                                    let _ =
                                        ask(M::SetLevel { session: id.clone(), level, confirm: String::new() }).await;
                                }
                            }
                            app.open(id.clone()).await;
                            Ok(id)
                        }
                        Err(e) => Err(e),
                    }
                }
            };
            let r = match id {
                Ok(session) => {
                    ask(M::SendMessage { session, content, plan_only, non_interactive: false, no_web }).await
                }
                Err(e) => Err(e),
            };
            match r {
                // Input is cleared only once the daemon has the message (UI-14).
                Ok(v) => {
                    app.draft.set(String::new());
                    attachments.set(vec![]);
                    plan.set(false);
                    if v["started"] == false {
                        app.note("Queued. Caius reads it at the next step.");
                    }
                }
                Err(e) => app.bad(e),
            }
            app.busy.set(false);
        });
    }
}

/// Put the cursor at the end of the message box.
pub fn focus_box() {
    request_animation_frame(|| {
        if let Some(b) = document().get_element_by_id("message") {
            let b: web_sys::HtmlTextAreaElement = b.unchecked_into();
            let end = b.value().encode_utf16().count() as u32;
            let _ = b.focus();
            let _ = b.set_selection_range(end, end);
        }
    });
}

fn greeting(hour: u32) -> &'static str {
    match hour {
        5..=11 => "Good morning!",
        12..=17 => "Good afternoon!",
        _ => "Good evening!",
    }
}

/// Requests to start from. Choosing one fills the message box, ready to finish.
#[component]
fn Starters() -> impl IntoView {
    let app = expect_context::<App>();
    let all = [
        ("sparkle", "sparkles", "Create a professional poster", "Create a professional poster for "),
        ("code", "code", "Write a Python script for me", "Write a Python script that "),
        ("bulb", "bulb", "Explain something simply", "Explain quantum computing simply"),
    ];
    view! {
        <div class="starters">
            {all.into_iter().map(|(light, dark, label, text)| view! {
                <button on:click=move |_| { app.draft.set(text.into()); focus_box() }>
                    <span class="mark on-light"><Icon name=light/></span><span class="mark on-dark"><Icon name=dark/></span>
                    <span class="text">{label}</span><Icon name="right"/>
                </button>
            }).collect_view()}
        </div>
    }
}

/// Dictation. Speech becomes text on this device and lands in the message box, unsent.
#[component]
pub fn VoiceButton() -> impl IntoView {
    let app = expect_context::<App>();
    let on = RwSignal::new(false);
    let work = RwSignal::new(None::<String>);
    on_cleanup(move || {
        if on.try_get_untracked() == Some(true) {
            spawn_local(bridge::listen_cancel());
        }
    });
    let press = move |_| {
        if work.with_untracked(Option::is_some) {
            return;
        }
        spawn_local(async move {
            if !on.get_untracked() {
                app.flash.set(None);
                match bridge::listen_start().await {
                    Ok(()) => on.set(true),
                    Err(e) => app.toast(e),
                }
                return;
            }
            on.set(false);
            work.set(Some("Listening back\u{2026}".into()));
            let size = app.prefs.voice.now.get_untracked();
            let r = bridge::listen_stop(&size, move |t| drop(work.try_set(Some(t)))).await;
            let _ = work.try_set(None);
            match r {
                Ok(t) if t.is_empty() => app.toast("Nothing was heard."),
                Ok(t) => {
                    app.draft.update(|d| {
                        if !d.is_empty() && !d.ends_with([' ', '\n']) {
                            d.push(' ');
                        }
                        d.push_str(&t);
                    });
                    focus_box();
                }
                Err(e) => app.toast(e),
            }
        });
    };
    view! {
        <button class="ib mic" class:live=on aria-pressed=move || on.get().to_string() disabled=move || work.with(Option::is_some) title="Dictate" on:click=press
            aria-label=move || if on.get() { "Stop and write down what you said" } else { "Dictate a message" }>{move || view! { <Icon name=if on.get() { "stop" } else { "mic" }/> }}</button>
        {move || work.get().or_else(|| on.get().then(|| "Listening. Press the button again to finish.".into())).map(|t| view! { <p class="hearing soft" role="status"><span class="dot"></span>{t}</p> })}
    }
}

#[component]
pub fn Chat() -> impl IntoView {
    let app = expect_context::<App>();
    app.load_default();
    let add::Compose { files: attachments, folder, plan, .. } = app.compose;
    let (busy, jump) = (app.busy, app.jump);
    let confirm = RwSignal::new(None::<String>);
    let log = NodeRef::<leptos::html::Div>::new();
    let picker = NodeRef::<leptos::html::Input>::new();
    let home = Memo::new(move |_| app.session.with(Option::is_none) && app.items.with(Vec::is_empty));
    // The browser and the Android app keep the name with the chats. It is asked for once.
    let name = app.name;
    let known = RwSignal::new(false);
    if bridge::web() {
        spawn_local(async move {
            web::ready().await;
            // The workspace keeps the name too. Use it when this phone has no cached copy.
            if let Some(saved) = web::with(|s| s.name.clone()).filter(|n| !n.is_empty())
                && name.get_untracked().is_empty()
            {
                name.set(saved.clone());
                bridge::remember("name", &saved);
            }
            known.set(true);
        });
    } else {
        // The desktop app keeps the name on this computer, so it is known at once.
        known.set(true);
    }
    let ready = move || !app.draft.with(|t| t.trim().is_empty()) || attachments.with(|a| !a.is_empty());

    let send = move || app.send();
    let attach = move |_| {
        let chosen = files::chosen(picker);
        spawn_local(async move {
            for f in chosen {
                match files::read_upload(f).await {
                    Ok(x) => app.attach(x),
                    Err(e) => app.toast(e),
                }
            }
            focus_box();
        });
    };
    // Long chats keep only their latest messages in the page and load the others on the way up.
    let window_size = RwSignal::new(PAGE);
    let hidden = move || {
        if app.prefs.dynamic.now.get() { app.items.with(Vec::len).saturating_sub(window_size.get()) } else { 0 }
    };
    let earlier = move || {
        let Some(d) = log.get_untracked() else { return };
        // Keep what is being read in place while messages appear above it.
        let below = d.scroll_height() - d.scroll_top();
        window_size.update(|n| *n += PAGE);
        request_animation_frame(move || d.set_scroll_top(d.scroll_height() - below));
    };
    let scrolled = move |_| {
        if hidden() > 0 && log.get_untracked().is_some_and(|d| d.scroll_top() < 80) {
            earlier();
        }
    };
    // Follow new output only while the reader is at the end, and start each chat at its end.
    let shown = StoredValue::new(None::<String>);
    Effect::new(move |_| {
        let n = app.items.with(|v| v.last().map(|i| i.text.with(String::len)).map(|n| n + v.len()));
        app.card.track();
        if let (Some(d), Some(_)) = (log.get(), n) {
            let fresh = shown.get_value() != app.id();
            if fresh {
                window_size.set(PAGE);
            }
            let sent = jump.get_untracked();
            jump.set(false);
            if sent || fresh || d.scroll_height() - d.scroll_top() - d.client_height() < 160 {
                shown.set_value(app.id());
                request_animation_frame(move || d.set_scroll_top(d.scroll_height()));
            }
        }
    });
    let set_level = move |l: Level, phrase: &str| {
        if let Some(session) = app.id() {
            let confirm_text = phrase.to_string();
            spawn_local(async move {
                match ask(M::SetLevel { session, level: l, confirm: confirm_text }).await {
                    Ok(_) => {
                        app.level.set(l);
                        confirm.set(None);
                    }
                    Err(e) => app.bad(e),
                }
            });
        }
    };
    let title = move || {
        app.session.with(|s| {
            let id = s.as_ref().map(|s| s["id"].clone()).unwrap_or_default();
            app.sessions.with(|v| {
                v.iter()
                    .find(|x| x["id"] == id)
                    .and_then(|x| x["title"].as_str())
                    .filter(|t| !t.is_empty())
                    .unwrap_or("New chat")
                    .to_string()
            })
        })
    };
    let armed = RwSignal::new(false);
    let delete = move |_| {
        if !armed.get_untracked() {
            armed.set(true);
            return;
        }
        armed.set(false);
        let Some(session) = app.id() else { return };
        spawn_local(async move {
            match ask(M::DeleteSession { session }).await {
                Ok(_) => {
                    app.new_chat();
                    app.refresh();
                }
                Err(e) => app.bad(e),
            }
        });
    };
    // Nothing visible is happening yet: no text is arriving and no card waits.
    let thinking = move || {
        app.running.get()
            && app.card.with(Option::is_none)
            && app.checklist.with(Vec::is_empty)
            && app.items.with(|v| v.last().is_none_or(|i| matches!(i.kind, Kind::You | Kind::Note)))
    };
    let stop = move || app.running.get() && !ready();
    view! {
        <main class="main" class:home=home>
            <Show when=move || home.get()><PhoneTop/></Show>
            <Show when=move || !home.get()>
                <div class="bar">
                    <span class="phone"><MenuButton/></span>
                    {move || app.project().filter(|_| app.session.with(Option::is_some)).map(|id| {
                        let name = app.project_name(&id);
                        view! { <button class="of-project" title="Open the project" on:click=move |_| app.show_project(id.clone())>{name}</button><span class="soft">"/"</span> }
                    })}
                    <h1>{title}</h1>
                    <Show when=move || app.cowork.get() && app.session.with(Option::is_some)>
                        <button class="btn quiet" on:click=move |_| app.panel.update(|p| *p = if *p == Some(Panel::Cowork) { None } else { Some(Panel::Cowork) })>"Progress"</button>
                    </Show>
                    <Show when=move || app.session.with(Option::is_some)>
                        <button class="btn quiet" on:click=move |_| app.panel.set(Some(Panel::Files))>"Files"</button>
                    </Show>
                    <Show when=move || app.session.with(|s| s.as_ref().is_some_and(|s| s["mode"] == "code"))>
                        <button class="btn quiet" on:click=move |_| if let Some(session) = app.id() { spawn_local(async move {
                            match ask(M::Diff { session }).await { Ok(v) => app.panel.set(Some(Panel::Changes(v))), Err(e) => app.bad(e) }
                        }) }>"Changes"</button>
                    </Show>
                    <Show when=move || app.session.with(Option::is_some)>
                        <button class="ib" class:danger=armed title="Delete chat" aria-label=move || if armed.get() { "Click again to delete this chat" } else { "Delete this chat" } on:blur=move |_| armed.set(false) on:click=delete>
                            <Icon name="trash"/><Show when=move || armed.get()><span>"Delete?"</span></Show>
                        </button>
                    </Show>
                    <span class="phone"><NewButton/></span>
                </div>
            </Show>
            <Show when=move || app.level.get() == Level::Full><div class="full" role="status">"Full access: every command runs without asking. "<button class="btn" on:click=move |_| set_level(Level::Ask, "")>"Turn off"</button></div></Show>
            <Show when=move || app.online.get() == Some(false)><div class="offline" role="status">"Not connected to Caius. Trying again. Running tasks are not affected."</div></Show>
            <Show when=move || home.get()>
                <div class="hero">
                    <Flame/>
                    <h1>{move || {
                        let hour = js_sys::Date::new_0().get_hours();
                        match name.get() {
                            n if n.is_empty() => greeting(hour).to_string(),
                            n => format!("{}, {n}", greeting(hour)),
                        }
                    }}</h1>
                    <p>"How can I help you today?"</p>
                    <Show when=move || known.get() && name.get().is_empty()><Onboarding app=app/></Show>
                </div>
            </Show>
            <Show when=move || !home.get()>
                <div class="talk" node_ref=log role="log" aria-label="Conversation" on:scroll=scrolled>
                    <Show when=move || hidden() != 0><button class="btn small earlier" on:click=move |_| earlier()>{move || format!("Show earlier messages ({})", hidden())}</button></Show>
                    <For each=move || app.items.with(|v| v[hidden()..].to_vec()) key=|i| (i.id, i.text) let:i>{item(i)}</For>
                    <Show when=thinking><p class="thinking" role="status">"Thinking..."</p></Show>
                    <Show when=move || !app.checklist.with(Vec::is_empty) && app.panel.get() != Some(Panel::Cowork)>
                        <ul class="steps" aria-label="Progress">{move || app.checklist.get().into_iter().map(|c| view! { <li class:done=c.done><span class="tick">{c.done.then(|| view! { <Icon name="check"/> })}</span>{c.text}</li> }).collect_view()}</ul>
                    </Show>
                </div>
            </Show>
            {move || app.card.get().map(|c| view! { <CardView card=c/> })}
            <div class="dock">
                <Show when=move || app.flash.with(Option::is_some)><p class="flash" role="alert">{move || app.flash.get()}</p></Show>
                {move || {
                    // What a chat that has not started will be made with.
                    let next = app.session.with(Option::is_none);
                    let project = app.compose.project.get().filter(|_| next).map(|id| ("box", app.project_name(&id), Callback::new(move |()| app.choose_project(None))));
                    let place = Some(folder.get()).filter(|f| next && !f.is_empty()).map(|f| ("folder", f, Callback::new(move |()| folder.set(String::new()))));
                    let design = app.compose.design.get().filter(|_| next).map(|id| ("palette", app.design_name(&id), Callback::new(move |()| app.compose.design.set(None))));
                    let with: Vec<_> = [project, place, design].into_iter().flatten().collect();
                    let files = attachments.get();
                    (!with.is_empty() || !files.is_empty()).then(|| view! {
                        <div class="chips">
                            {with.into_iter().map(|(icon, name, drop)| {
                                let remove = format!("Remove {name}");
                                view! { <span class="chip"><Icon name=icon/>{name}<button aria-label=remove on:click=move |_| drop.run(())><Icon name="close"/></button></span> }
                            }).collect_view()}
                            {files.into_iter().enumerate().map(|(i, f)| {
                                let remove = format!("Remove {}", f.name);
                                let mark = match &f.picture {
                                    Some((kind, data)) => view! { <img src=format!("data:{kind};base64,{data}") alt=""/> }.into_any(),
                                    None => view! { <Icon name="file"/> }.into_any(),
                                };
                                view! { <span class="chip">{mark}{f.name}<button aria-label=remove on:click=move |_| attachments.update(|a| if i < a.len() { drop(a.remove(i)) })><Icon name="close"/></button></span> }
                            }).collect_view()}
                        </div>
                    })
                }}
                <div class="box">
                    <div class="host add"><AddMenu upload=Callback::new(move |()| if let Some(p) = picker.get_untracked() { p.click() })/></div>
                    <input type="file" multiple hidden node_ref=picker on:change=attach/>
                    <textarea id="message" rows="1" aria-label="Message" placeholder="Message Caius..." prop:value=app.draft on:input=move |e| { app.flash.set(None); app.draft.set(event_target_value(&e)) }
                        on:paste=move |e| {
                            let text = e.clipboard_data().and_then(|d| d.get_data("text").ok()).unwrap_or_default();
                            if text.len() > PASTE_LIMIT {
                                e.prevent_default();
                                let n = attachments.with_untracked(Vec::len) + 1;
                                app.attach(Attached { name: format!("pasted-{n}.txt"), text, picture: None });
                            }
                        }
                        on:keydown=move |e| if e.key() == "Enter" && !e.shift_key() && !e.is_composing() { e.prevent_default(); send() }></textarea>
                    <VoiceButton/>
                    <button class="send" disabled=busy aria-label=move || if stop() { "Stop" } else { "Send" } on:click=move |_| {
                        if stop() { if let Some(session) = app.id() { app.act(M::Interrupt { session }) } } else if ready() { send() } else { focus_box() }
                    }>{move || view! { <Icon name=if stop() { "stop" } else { "up" }/> }}</button>
                </div>
                <div class="meta">
                    {bridge::web().then(|| view! { <cowork::Switch/> })}
                    // Only where there is something to plan: in a chat, or before one that works in a folder.
                    <Show when=move || app.session.with(Option::is_some) || !folder.with(String::is_empty)>
                        <button class="plan" aria-pressed=move || plan.get().to_string() title="Look around and propose a plan, change nothing" on:click=move |_| plan.update(|p| *p = !*p)><Icon name="plan"/>"Plan only"</button>
                    </Show>
                    <Show when=move || app.session.with(Option::is_some)>
                        <label>"Permissions"
                            <select prop:value=move || match app.level.get() { Level::Ask => "ask", Level::Auto => "auto", Level::Full => "full" }
                                on:change=move |e| match event_target_value(&e).as_str() { "auto" => set_level(Level::Auto, ""), "full" => confirm.set(Some(String::new())), _ => set_level(Level::Ask, "") }>
                                <option value="ask">"Ask first"</option><option value="auto">"Auto"</option><option value="full">"Full access"</option>
                            </select>
                        </label>
                        {move || app.meter.get().map(|(u, a)| view! { <span class="num">{match u * 100 / a.max(1) { 0 => "Context less than 1% used".to_string(), n => format!("Context about {n}% used") }}</span> })}
                        {move || confirm.with(Option::is_some).then(|| view! {
                            <form on:submit=move |e| { e.prevent_default(); set_level(Level::Full, &confirm.get_untracked().unwrap_or_default()) }>
                                <input aria-label="Confirm full access" placeholder="Type: I understand" on:input=move |e| confirm.set(Some(event_target_value(&e)))/>
                                <button class="btn danger" type="submit">"Allow everything"</button>
                                <button class="btn" type="button" on:click=move |_| confirm.set(None)>"Cancel"</button>
                            </form>
                        })}
                    </Show>
                    <div class="pick"><ModelPick/></div>
                </div>
                <Show when=move || app.cowork.get()><cowork::Setup/></Show>
            </div>
            <Show when=move || home.get()>{move || if app.cowork.get() { view! { <cowork::Ideas/> }.into_any() } else { view! { <Starters/> }.into_any() }}</Show>
        </main>
        {move || app.panel.get().map(|p| view! { <SidePanel panel=p/> })}
    }
}

#[cfg(test)]
mod tests {
    use super::greeting;

    #[test]
    fn the_greeting_fits_the_hour() {
        assert_eq!(
            [4, 5, 12, 18, 23].map(greeting),
            ["Good evening!", "Good morning!", "Good afternoon!", "Good evening!", "Good evening!"]
        );
    }
}

/// The first visit asks what to call the person. The answer is kept with the chats.
#[component]
fn Onboarding(app: App) -> impl IntoView {
    let draft = RwSignal::new(String::new());
    let keep = move || {
        let n: String = draft.get_untracked().trim().chars().take(40).collect();
        if n.is_empty() {
            return;
        }
        app.set_name(n);
    };
    view! {
        <form class="onboard" on:submit=move |e| { e.prevent_default(); keep(); }>
            <p>"What should Caius call you?"</p>
            <input aria-label="Your name" maxlength="40" placeholder="Your name" prop:value=draft on:input=move |e| draft.set(event_target_value(&e))/>
            <button class="btn" type="submit">"Continue"</button>
        </form>
    }
}
