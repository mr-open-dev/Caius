//! The new pages of Caius, running on the real crates in WebAssembly. Each page is one file and talks
//! to the outside through plain values and callbacks, so it can move into `apps/caius-ui` as it is.
#![forbid(unsafe_code)]

mod browser;
mod handoff;
mod icons;
mod map;
mod memory;
mod web;

use icons::Icon;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Browser,
    Map,
    Handoff,
    Memory,
}

const PAGES: [(Page, &str, &str); 4] = [
    (Page::Browser, "globe", "Browser"),
    (Page::Map, "map", "Project map"),
    (Page::Handoff, "handoff", "Handoff"),
    (Page::Memory, "memory", "Memory"),
];

#[component]
fn App() -> impl IntoView {
    let start = web::hash();
    let page = RwSignal::new(PAGES.iter().find(|p| p.1 == start).map_or(Page::Browser, |p| p.0));
    let dark = RwSignal::new(web::prefers_dark());
    Effect::new(move |_| web::theme(dark.get()));
    view! {
        <div class="shell">
            <div class="side">
                <div class="side-top">
                    <svg class="flame" viewBox="0 0 24 27" aria-label="Caius"><path d="M10.6 0c.5 4.700 6.600 7.200 6.200 11.700-.300 2.700-3.300 3.900-5.900 5.300-2.200 1.200-3.400 2.700-2.900 4.500.400 1.500 2 2.300 3.500 1.800 1.700-.600 1.900-2.400 2.500-4.300.900-2.900 3.700-5.500 7.300-5.200 1.700.200 2.700 1.500 2.700 3.600C24 23 19 27 12 27S0 22.500 0 16.500C0 9.900 7.300 5.800 10.600 0Z"/></svg>
                    <button class="ib" aria-label="Light or dark" title="Light or dark" on:click=move |_| dark.update(|d| *d = !*d)><Icon name="theme"/></button>
                </div>
                <nav aria-label="Pages">
                    {PAGES.map(|(p, icon, name)| view! {
                        <button class="nav" aria-current=move || (page.get() == p).then_some("page") on:click=move |_| { page.set(p); web::set_hash(icon); }><Icon name=icon/><span>{name}</span></button>
                    })}
                </nav>
            </div>
            // All pages stay alive, so an open website is still there after a look at the map.
            <main class="stage">
                <div class="view" class:off=move || page.get() != Page::Browser><browser::BrowserPage dark shown=Signal::derive(move || page.get() == Page::Browser)/></div>
                <div class="view" class:off=move || page.get() != Page::Map><map::MapPage/></div>
                <div class="view" class:off=move || page.get() != Page::Handoff><handoff::HandoffPage/></div>
                <div class="view" class:off=move || page.get() != Page::Memory><memory::Sample/></div>
            </main>
        </div>
    }
}

/// Puts the interface into the element with this id.
#[wasm_bindgen]
pub fn start(id: &str) -> Result<(), JsValue> {
    std::panic::set_hook(Box::new(|i| web_sys::console::error_1(&i.to_string().into())));
    caius_browse::clock::set_source(web::now);
    let to = web::element(id).ok_or("no such element")?;
    leptos::mount::mount_to(to, App).forget();
    Ok(())
}
