//! Your library: everything made and said, in one place. Artifacts are at its centre: they can be
//! opened, changed in a chat, shared by link, saved as files, and followed through their versions.
use crate::artifact::{ending, label};
use crate::gallery;
use crate::icons::Icon;
use crate::shell::{Pop, title_of};
use crate::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Recents,
    Artifacts,
    Chats,
    Plugins,
}

/// What the viewer shows: an artifact by its id, or an example by its number.
#[derive(Clone, PartialEq)]
pub enum Look {
    Own(String),
    Example(usize),
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

fn page_url(html: &str) -> String {
    format!("data:text/html;charset=utf-8,{}", String::from(js_sys::encode_uri_component(html)))
}

impl App {
    /// Start a chat with a message that is ready to finish or to send.
    pub fn draft_chat(self, text: &str, send: bool) {
        self.new_chat();
        self.draft.set(text.into());
        if send { self.send() } else { chat::focus_box() }
    }
    /// Put an example into the user's own artifacts, in a chat of its own.
    fn adopt(self, i: usize) {
        let Some(g) = gallery::ALL.get(i) else { return };
        spawn_local(async move {
            let Ok(v) = bridge::ask(M::CreateSession {
                project: None,
                mode: caius_types::Mode::Chat,
                cwd: None,
                incognito: false,
            })
            .await
            else {
                return;
            };
            let session = s(&v, "id");
            let made = web::with(|st| {
                let (id, version) = st.make(&session, g.name, g.kind, g.body.to_string());
                st.adopted(&session, g.name, g.kind, g.body);
                st.push(&session, E::ArtifactCreated { id, name: g.name.into(), version })
            });
            if made.is_some() {
                web::save(0.0);
                self.look.set(None);
                self.open(session).await;
                self.refresh();
                self.toast("This is yours now. Say what should change.");
                chat::focus_box();
            }
        });
    }
}

#[component]
fn Fan() -> impl IntoView {
    let app = expect_context::<App>();
    view! {
        <div class="fan">{gallery::ALL.iter().take(5).enumerate().map(|(i, g)| {
            let src = page_url(&artifact::page(g.kind, g.name, g.body));
            view! { <button class="fan-card" aria-label=format!("Open the example {}", g.name) on:click=move |_| app.look.set(Some(Look::Example(i)))><span class="shot"><iframe src=src tabindex="-1" aria-hidden="true" sandbox="allow-scripts"></iframe></span><span class="fan-name">{g.name}</span></button> }
        }).collect_view()}</div>
    }
}

#[component]
fn Start() -> impl IntoView {
    let app = expect_context::<App>();
    let explore = RwSignal::new(false);
    let surprise = move |_| {
        let i = (js_sys::Math::random() * gallery::SURPRISE.len() as f64) as usize;
        app.draft_chat(gallery::SURPRISE[i.min(gallery::SURPRISE.len() - 1)], app.live.with_untracked(Option::is_some));
    };
    view! {
        <section class="make">
            <Fan/>
            <h2>"Make something"</h2><p class="soft">"A doc, slides, or any app you can describe."</p>
            <div class="row"><button class="btn tile" on:click=surprise><Icon name="gift"/>"Surprise me"</button><button class="btn quiet" aria-expanded=move || explore.get().to_string() on:click=move |_| explore.update(|e| *e = !*e)>"Explore"<Icon name="arrow"/></button></div>
            {move || if explore.get() { view! {
                <div class="shelf">{gallery::ALL.iter().enumerate().map(|(i, g)| { let src = page_url(&artifact::page(g.kind, g.name, g.body)); view! {
                    <button class="art" on:click=move |_| app.look.set(Some(Look::Example(i)))><span class="shot"><iframe src=src tabindex="-1" aria-hidden="true" sandbox="allow-scripts"></iframe></span><strong>{g.name}</strong><span class="soft">{format!("{} \u{b7} Example", g.what)}</span></button>
                } }).collect_view()}</div>
            }.into_any() } else { view! {
                <div class="ideas">{gallery::START.into_iter().map(|(icon, title, kind, ask)| view! {
                    <button on:click=move |_| app.draft_chat(ask, false)><span class="idea-icon" data-kind=kind><Icon name=icon/></span><span class="acc-text"><strong>{title}</strong><small>{kind}</small></span></button>
                }).collect_view()}</div>
            }.into_any() }}
        </section>
    }
}

#[component]
fn Artifacts(find: RwSignal<String>) -> impl IntoView {
    let app = expect_context::<App>();
    let list = RwSignal::new(None::<Vec<Value>>);
    let (shared, by_name) = (RwSignal::new(false), RwSignal::new(false));
    Effect::new(move |_| {
        // Read again whenever the viewer closes, because it can change things.
        app.look.track();
        spawn_local(async move {
            let v = bridge::ask(M::ArtifactList).await.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
            let _ = list.try_set(Some(v));
        });
    });
    let new = move |text: &'static str| {
        app.menu.set(Menu::None);
        app.draft_chat(text, false)
    };
    let shown = move || {
        let q = find.get().trim().to_lowercase();
        let mut v = list.get().unwrap_or_default();
        v.retain(|a| {
            (q.is_empty() || s(a, "name").to_lowercase().contains(&q)) && (!shared.get() || a["shared"].is_string())
        });
        if by_name.get() {
            v.sort_by_key(|a| s(a, "name").to_lowercase());
        } else {
            v.sort_by_key(|a| std::cmp::Reverse(a["updated_at"].as_i64().unwrap_or(0)));
        }
        v
    };
    view! {
        <div class="lib-tools">
            <div class="host pick"><button class="btn quiet" aria-haspopup="dialog" on:click=move |_| app.toggle(Menu::Who)>{move || if shared.get() { "Shared" } else { "Anyone" }}<Icon name="down"/></button>
                <Pop kind=Menu::Who label="Show">{[(false, "Anyone"), (true, "Shared by link")].into_iter().map(|(v, w)| view! { <button class="item" on:click=move |_| { shared.set(v); app.menu.set(Menu::None) }><span class="text">{w}</span>{move || (shared.get() == v).then(|| view! { <Icon name="check"/> })}</button> }).collect_view()}</Pop></div>
            <button class="ib" aria-pressed=move || by_name.get().to_string() aria-label="Sort by name" title=move || if by_name.get() { "Sorted by name" } else { "Sorted by date" } on:click=move |_| by_name.update(|b| *b = !*b)><Icon name="filter"/></button>
            <div class="host pick"><button class="btn ink" aria-haspopup="dialog" on:click=move |_| app.toggle(Menu::New)>"New"<Icon name="down"/></button>
                <Pop kind=Menu::New label="New artifact">
                    {[("cards", "App", "Build an app that "), ("note", "Doc", "Write a document about "), ("easel", "Slides", "Make a slide deck about "), ("palette", "Design", "Design a page for "), ("sparkle", "Chart or data story", "Make an interactive chart from these numbers:\n\n")].into_iter().map(|(i, w, t)| view! { <button class="item" on:click=move |_| new(t)><Icon name=i/><span class="text">{w}</span></button> }).collect_view()}
                </Pop></div>
        </div>
        {move || {
            let v = shown();
            if list.with(Option::is_none) { return view! { <div class="skel tall"></div> }.into_any() }
            if v.is_empty() && (!find.with(String::is_empty) || shared.get()) { return view! { <p class="soft none">"Nothing here matches."</p> }.into_any() }
            if v.is_empty() { return view! { <Start/> }.into_any() }
            view! {
                <div class="shelf">{v.into_iter().map(|a| {
                    let (id, kind) = (s(&a, "id"), s(&a, "kind"));
                    let src = web::artifact_url(&id, None);
                    let versions = match a["version"].as_u64().unwrap_or(1) { 1 => String::new(), n => format!(" \u{b7} Version {n}") };
                    let link = if a["shared"].is_string() { " \u{b7} Shared" } else { "" };
                    view! { <button class="art" on:click=move |_| app.look.set(Some(Look::Own(id.clone())))><span class="shot"><iframe src=src tabindex="-1" aria-hidden="true" sandbox="allow-scripts"></iframe></span><strong>{s(&a, "name")}</strong><span class="soft">{format!("{}{versions}{link}", label(&kind))}</span></button> }
                }).collect_view()}</div>
                <Start/>
            }.into_any()
        }}
    }
}

#[component]
fn Chats(find: RwSignal<String>, few: bool) -> impl IntoView {
    let app = expect_context::<App>();
    move || {
        let q = find.get().trim().to_lowercase();
        let v: Vec<Value> = app
            .sessions
            .get()
            .into_iter()
            .filter(|c| title_of(c).to_lowercase().contains(&q))
            .take(if few { 6 } else { 200 })
            .collect();
        if v.is_empty() {
            return view! { <p class="soft none">"No chats here yet."</p> }.into_any();
        }
        v.into_iter()
            .map(|c| {
                let id = s(&c, "id");
                let icon = if c["cowork"] == true { "route" } else { "chat" };
                view! { <button class="lib-row" on:click=move |_| spawn_local(app.open(id.clone()))><Icon name=icon/><span class="text">{title_of(&c)}</span><span class="value">{projects::when(&c["updated_at"])}</span></button> }
            })
            .collect_view()
            .into_any()
    }
}

#[component]
pub fn Library() -> impl IntoView {
    let app = expect_context::<App>();
    let find = RwSignal::new(String::new());
    let tab = app.tab;
    app.connect.load();
    let tabs =
        [(Tab::Recents, "Recents"), (Tab::Artifacts, "Artifacts"), (Tab::Chats, "Chats"), (Tab::Plugins, "Plugins")];
    view! {
        <main class="page library">
            <projects::PhoneLine/>
            <header class="lib-head"><h1>"Your library"</h1>
                <label class="lib-find"><Icon name="search"/><input data-search placeholder="Search" aria-label="Search your library" autocomplete="off" prop:value=find on:input=move |e| find.set(event_target_value(&e))/></label></header>
            <div class="lib-tabs" role="tablist">{tabs.into_iter().map(|(t, w)| view! { <button role="tab" aria-selected=move || (tab.get() == t).to_string() on:click=move |_| if tab.get_untracked() != t { fire::sweep(); tab.set(t) }>{w}</button> }).collect_view()}</div>
            {move || match tab.get() {
                Tab::Artifacts => view! { <Artifacts find=find/> }.into_any(),
                Tab::Chats => view! { <div class="lib-list"><Chats find=find few=false/></div> }.into_any(),
                Tab::Recents => view! { <h2>"Chats"</h2><div class="lib-list"><Chats find=find few=true/></div><h2>"Artifacts"</h2><Artifacts find=find/> }.into_any(),
                Tab::Plugins => view! {
                    <div class="lib-list">{move || {
                        let q = find.get().trim().to_lowercase();
                        let on: Vec<String> = app.cloud.connected().into_iter().filter(|x| app.connect.name(x).to_lowercase().contains(&q)).collect();
                        if on.is_empty() { return view! { <p class="soft none">"No connected app here yet."</p> }.into_any() }
                        on.into_iter().map(|x| view! { <button class="lib-row" on:click=move |_| app.go(Page::Plugins)><Icon name="plug"/><span class="text">{app.connect.name(&x)}</span><span class="value">"Connected"</span></button> }).collect_view().into_any()
                    }}</div>
                    <button class="btn" on:click=move |_| app.go(Page::Plugins)><Icon name="plus"/>"Add plugins"</button>
                }.into_any(),
            }}
        </main>
    }
}

/// What can be done with an artifact. The same row is used beside a chat and in the library.
#[component]
pub fn Tools(id: String, version: RwSignal<Option<usize>>, in_chat: bool) -> impl IntoView {
    let app = expect_context::<App>();
    let id = StoredValue::new(id);
    let info = RwSignal::new(Value::Null);
    let load = move || {
        spawn_local(async move {
            if let Ok(v) = bridge::ask(M::Artifact { id: id.get_value() }).await {
                let _ = info.try_set(v);
            }
        })
    };
    load();
    let armed = RwSignal::new(false);
    let get = move |k: &str| info.with_untracked(|v| s(v, k));
    let share = move |_| {
        spawn_local(async move {
            if bridge::android() {
                let kind = get("kind");
                let text = if kind == "doc" || kind == "code" {
                    get("body")
                } else {
                    artifact::page(&kind, &get("name"), &get("body"))
                };
                let body = json!({"title": get("name"), "text": text}).to_string();
                if crate::cloud::fetch(
                    "/android/share",
                    "POST",
                    &[("content-type", "application/json".to_string())],
                    Some(&body),
                    None,
                )
                .await
                .is_ok()
                {
                    return app.toast("Opening sharing on this phone\u{2026}");
                }
                return app.toast("Could not open sharing.");
            }
            let on = info.with_untracked(|v| v["shared"].is_string());
            let body = if on { String::new() } else { artifact::page(&get("kind"), &get("name"), &get("body")) };
            let v =
                json!({"source": web::source(&id.get_value()), "name": get("name"), "kind": get("kind"), "body": body})
                    .to_string();
            let h = [("x-caius", "1".to_string()), ("content-type", "application/json".into())];
            let r = cloud::fetch("/api/caius/publish", "POST", &h, Some(&v), None).await;
            let Some(r) = r.ok().filter(|r| r.ok()) else { return app.toast("This could not be shared. Try again.") };
            let v: Value = serde_json::from_str(&cloud::text(&r).await).unwrap_or_default();
            let link = v["id"].as_str().map(str::to_string);
            web::with(|s| s.artifact(&id.get_value()).map(|a| a.shared = link.clone()));
            web::save(0.0);
            load();
            match link {
                Some(l) => {
                    let url = format!("{}/a/{l}", window().location().origin().unwrap_or_default());
                    let copied =
                        wasm_bindgen_futures::JsFuture::from(window().navigator().clipboard().write_text(&url))
                            .await
                            .is_ok();
                    app.toast(if copied {
                        "Anyone with the link can open it. The link is copied.".to_string()
                    } else {
                        format!("Anyone with this link can open it: {url}")
                    });
                }
                None => app.toast("The link no longer works."),
            }
        });
    };
    let save = move |_| {
        let kind = get("kind");
        let (body, mime) = match kind.as_str() {
            "doc" | "code" => (get("body"), "text/plain"),
            "svg" => (get("body"), "image/svg+xml"),
            _ => (artifact::page(&kind, &get("name"), &get("body")), "text/html"),
        };
        files::save(
            &format!("{}.{}", get("name"), ending(&kind)),
            &format!("data:{mime};charset=utf-8,{}", String::from(js_sys::encode_uri_component(&body))),
        );
    };
    let copy = move |_| {
        let done = window().navigator().clipboard().write_text(&get("body"));
        spawn_local(async move {
            app.toast(if wasm_bindgen_futures::JsFuture::from(done).await.is_ok() {
                "Copied."
            } else {
                "Your browser did not allow copying."
            })
        });
    };
    let edit = move |_| {
        app.look.set(None);
        spawn_local(async move {
            app.open(get("session")).await;
            chat::focus_box();
        });
    };
    let delete = move |_| {
        if !armed.get_untracked() {
            return armed.set(true);
        }
        web::with(|s| s.drop_artifact(&id.get_value()));
        web::save(0.0);
        app.look.set(None);
        app.panel.set(None);
        app.toast("Deleted.");
    };
    view! {
        <div class="art-tools">
            {move || { let n = info.with(|v| v["older"].as_u64().unwrap_or(0)) as usize; (n > 0).then(|| view! {
                <select aria-label="Version" on:change=move |e| version.set(event_target_value(&e).parse().ok().filter(|v| *v <= n))>{(1..=n + 1).rev().map(|v| view! { <option value=v.to_string()>{if v == n + 1 { format!("Version {v} (latest)") } else { format!("Version {v}") }}</option> }).collect_view()}</select>
            }) }}
            {(!in_chat).then(|| view! { <button class="btn small go" on:click=edit><Icon name="edit"/>"Edit with Caius"</button> })}
            <button class="btn small" on:click=share><Icon name="link"/>{move || if info.with(|v| v["shared"].is_string()) { "Stop sharing" } else { "Share" }}</button>
            <button class="ib" aria-label="Download" title="Download" on:click=save><Icon name="download"/></button>
            <button class="ib" aria-label="Copy the source" title="Copy the source" on:click=copy><Icon name="copy"/></button>
            <button class="ib" class:danger=armed aria-label=move || if armed.get() { "Tap again to delete" } else { "Delete" } title="Delete" on:blur=move |_| armed.set(false) on:click=delete><Icon name="trash"/>{move || armed.get().then_some("Delete?")}</button>
        </div>
    }
}

/// One artifact over the whole window.
#[component]
pub fn Viewer() -> impl IntoView {
    let app = expect_context::<App>();
    move || {
        app.look.get().map(|l| {
            let version = RwSignal::new(None::<usize>);
            let close = move || view! { <button class="ib" aria-label="Close" on:click=move |_| app.look.set(None)><Icon name="close"/></button> };
            match l {
                Look::Own(id) => {
                    let name = web::with(|s| s.artifact(&id).map(|a| a.name.clone())).flatten().unwrap_or_default();
                    let (i1, i2) = (id.clone(), id.clone());
                    view! { <div class="viewer" role="dialog" aria-modal="true" aria-label=name.clone()><header class="bar"><h1>{name.clone()}</h1><Tools id=id version=version in_chat=false/>{close()}</header>
                        <iframe title=name.clone() data-artifact=i1 sandbox="allow-scripts allow-forms allow-modals allow-popups" src=move || web::artifact_url(&i2, version.get())></iframe></div> }.into_any()
                }
                Look::Example(i) => {
                    let g = &gallery::ALL[i.min(gallery::ALL.len() - 1)];
                    let src = page_url(&artifact::page(g.kind, g.name, g.body));
                    view! { <div class="viewer" role="dialog" aria-modal="true" aria-label=g.name><header class="bar"><h1>{g.name}<span class="soft">" Example"</span></h1>
                        <div class="art-tools"><button class="btn small" on:click=move |_| { app.look.set(None); app.draft_chat(g.ask, false) }>"Ask for one like it"</button><button class="btn small go" on:click=move |_| app.adopt(i)>"Make it mine"</button></div>{close()}</header>
                        <iframe title=g.name sandbox="allow-scripts allow-forms" src=src></iframe></div> }.into_any()
                }
            }
        })
    }
}
