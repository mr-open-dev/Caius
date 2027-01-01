//! Sidebar, search, and the account menu.
use crate::bridge::ask;
use crate::icons::{Flame, Icon};
use crate::*;

/// Show the menu `kind` above everything else; a click outside closes it.
#[component]
pub fn Pop(kind: Menu, label: &'static str, children: ChildrenFn) -> impl IntoView {
    let app = expect_context::<App>();
    view! {
        <Show when=move || app.menu.get() == kind>
            <div class="scrim" on:click=move |_| app.menu.set(Menu::None)></div>
            <div class="pop" role="dialog" aria-label=label>{children()}</div>
        </Show>
    }
}

#[component]
pub fn MenuButton() -> impl IntoView {
    let app = expect_context::<App>();
    view! { <button class="ib" aria-label="Open the menu" on:click=move |_| app.drawer.set(true)><Icon name="menu"/></button> }
}

#[component]
pub fn NewButton() -> impl IntoView {
    let app = expect_context::<App>();
    view! { <button class="ib" aria-label="New chat" on:click=move |_| app.new_chat()><Icon name="new"/></button> }
}

/// Header of the start screen on a phone.
#[component]
pub fn PhoneTop() -> impl IntoView {
    view! {
        <header class="phone-top">
            <MenuButton/>
            <NewButton/>
        </header>
    }
}

/// `words`: with labels, or icons only as on the Appearance page.
#[component]
pub fn ThemePick(words: bool) -> impl IntoView {
    let app = expect_context::<App>();
    view! {
        <div class="seg" class:icons=!words role="group" aria-label="Theme">
            {[(Theme::System, "system", "System"), (Theme::Light, "sun", "Light"), (Theme::Dark, "moon", "Dark")].into_iter().map(|(t, icon, label)| view! {
                <button title=label aria-label=label aria-pressed=move || (app.theme.get() == t).to_string() on:click=move |_| app.set_theme(t)><Icon name=icon/>{words.then_some(label)}</button>
            }).collect_view()}
        </div>
    }
}

/// Name and account menu.
#[component]
pub fn UserRow() -> impl IntoView {
    let app = expect_context::<App>();
    let kind = Menu::User;
    let initial = move || app.name.with(|n| n.trim().chars().next().map(|c| c.to_uppercase().to_string()));
    let links = [
        (!bridge::phone() && !bridge::android()).then_some((Page::Devices, "phone", "Connect a phone")),
        Some((if bridge::web() { Page::Account } else { Page::Providers }, "sparkle", "Models")),
    ];
    view! {
        <div class="user">
            <div class="host">
                <button class="who" aria-haspopup="dialog" aria-expanded=move || (app.menu.get() == kind).to_string() on:click=move |_| app.toggle(kind)>
                    <span class="face">{move || initial().unwrap_or_else(|| "?".into())}</span>
                    <span class="text">{app.name}</span>
                    <Icon name="down"/>
                </button>
                <Pop kind=kind label="Account">
                    <ThemePick words=true/>
                    {links.into_iter().flatten().map(|(p, icon, label)| view! {
                        <button class="item" on:click=move |_| app.go(p)><Icon name=icon/><span class="text">{label}</span></button>
                    }).collect_view()}
                    <button class="item" on:click=move |_| { app.menu.set(Menu::None); files::save_chats(app) }><Icon name="download"/><span class="text">"Download chats"</span></button>
                </Pop>
            </div>
        </div>
    }
}

pub fn title_of(s: &Value) -> String {
    s["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("Untitled").to_string()
}

#[component]
pub fn Sidebar() -> impl IntoView {
    let app = expect_context::<App>();
    let nav = move |here: fn(Page) -> bool, p: Page, icon: &'static str, label: &'static str| {
        view! {
            <button class="nav" title=label aria-current=move || here(app.page.get()).to_string() on:click=move |_| app.go(p)>
                <Icon name=icon/><span class="text">{label}</span>
            </button>
        }
    };
    view! {
        <Show when=move || app.drawer.get()><div class="veil" on:click=move |_| app.drawer.set(false)></div></Show>
        <aside class="side" class:open=app.drawer aria-label="Navigation">
            <div class="side-top">
                <button class="logo" aria-label="Caius, new chat" on:click=move |_| app.new_chat()><Flame/></button>
                <button class="ib" aria-label=move || if app.rail.get() { "Expand the sidebar" } else { "Collapse the sidebar" } on:click=move |_| app.fold()><Icon name="panel"/></button>
            </div>
            <nav aria-label="Main">
                <button class="nav new" title="New chat" aria-current=move || (app.page.get() == Page::Chat && app.session.with(Option::is_none)).to_string() on:click=move |_| app.new_chat()>
                    <Icon name="plus"/><span class="text">"New chat"</span>
                </button>
                <button class="nav" title="Search" aria-haspopup="dialog" on:click=move |_| { app.drawer.set(false); app.menu.set(Menu::Search) }>
                    <Icon name="search"/><span class="text">"Search"</span>
                </button>
                {nav(|p| p == Page::Projects, Page::Projects, "folder", "Projects")}
                {nav(|p| p == Page::Library, Page::Library, "cards", "Artifacts")}
                {nav(|p| p == Page::Plugins, Page::Plugins, "plugin", "Plugins")}
                <hr/>
                {nav(Page::is_setting, Page::Settings, "gear", "Settings")}
            </nav>
            <section class="recent" aria-label="Recent chats">
                <h2>"Recent chats"</h2>
                <div class="list">
                    <Show when=move || app.sessions.with(Vec::is_empty)><p class="soft none">"Your chats appear here."</p></Show>
                    <For each=move || app.sessions.get() key=|s| (s["id"].to_string(), s["title"].to_string(), s["status"].to_string()) let:s>
                        {
                            let id = s["id"].as_str().unwrap_or("").to_string();
                            let (id2, busy, title) = (id.clone(), s["status"] == "running", title_of(&s));
                            let hint = title.clone();
                            view! {
                                <button class="chat" title=hint
                                    aria-current=move || (app.page.get() == Page::Chat && app.session.with(|s| s.as_ref().is_some_and(|s| s["id"] == id2.as_str()))).to_string()
                                    on:click=move |_| spawn_local(app.open(id.clone()))>
                                    <Icon name="chat"/><span class="text">{title}</span>
                                    {busy.then(|| view! { <span class="dot" role="img" aria-label="Working"></span> })}
                                </button>
                            }
                        }
                    </For>
                </div>
            </section>
            <UserRow/>
        </aside>
    }
}

/// Find a chat by its title or by what was said in it.
#[component]
pub fn Search() -> impl IntoView {
    let app = expect_context::<App>();
    let query = RwSignal::new(String::new());
    let found = RwSignal::new(None::<Result<Vec<Value>, String>>);
    let field = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if let Some(f) = field.get() {
            let _ = f.focus();
        }
    });
    Effect::new(move |_| {
        let q = query.get();
        spawn_local(async move {
            let text = Some(q.trim().to_string()).filter(|q| !q.is_empty());
            let r = ask(M::ListSessions { query: text, limit: Some(30) }).await;
            // A slow answer to an older query must not replace a newer one.
            if query.try_get_untracked() == Some(q) {
                found.set(Some(r.map(|v| v.as_array().cloned().unwrap_or_default())));
            }
        });
    });
    let first = move || found.get_untracked()?.ok()?.first()?["id"].as_str().map(str::to_string);
    view! {
        <div class="modal" on:click=move |_| app.menu.set(Menu::None)>
            <div class="sheet" role="dialog" aria-modal="true" aria-label="Search chats" on:click=|e| e.stop_propagation()>
                <form on:submit=move |e| { e.prevent_default(); if let Some(id) = first() { app.menu.set(Menu::None); spawn_local(app.open(id)) } }>
                    <Icon name="search"/>
                    <input node_ref=field aria-label="Search chats" placeholder="Search chats" autocomplete="off" prop:value=query on:input=move |e| query.set(event_target_value(&e))/>
                    <button class="ib" type="button" aria-label="Close search" on:click=move |_| app.menu.set(Menu::None)><Icon name="close"/></button>
                </form>
                <div class="hits">
                    {move || match found.get() {
                        None => ().into_any(),
                        Some(Err(e)) => view! { <p class="bad">{e}</p> }.into_any(),
                        Some(Ok(v)) if v.is_empty() => view! { <p class="soft none">"No chat matches. Try another word."</p> }.into_any(),
                        Some(Ok(v)) => v.into_iter().map(|s| {
                            let id = s["id"].as_str().unwrap_or("").to_string();
                            view! { <button class="item" on:click=move |_| { app.menu.set(Menu::None); spawn_local(app.open(id.clone())) }><Icon name="chat"/><span class="text">{title_of(&s)}</span></button> }
                        }).collect_view().into_any(),
                    }}
                </div>
            </div>
        </div>
    }
}
