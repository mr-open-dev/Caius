//! The browser panel. The page is laid out and painted by `caius-browse`; this file only shows the
//! picture, passes on the mouse and the keyboard, and turns marks into questions.
//!
//! In Caius the engine runs in the daemon and has the whole web. In this preview it runs inside a web
//! page, which may only load from servers that allow it.
use crate::{icons::Icon, web};
use caius_browse::mark::{Mark, Rect};
use caius_browse::policy::typed;
use caius_browse::review::Finding;
use caius_browse::{FontContext, Modifiers, Page, View};
use leptos::html::{Canvas, Div};
use leptos::prelude::*;
use std::cell::RefCell;
use url::Url;
use wasm_bindgen_futures::spawn_local;

const DEMO: &str = include_str!("../assets/demo.html");
const DEMO_URL: &str = "http://localhost:5173/";
const PHONE: u32 = 390;

thread_local! {
    static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
    static FONTS: RefCell<Option<FontContext>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Page) -> R) -> Option<R> {
    PAGE.with(|p| p.try_borrow_mut().ok().and_then(|mut p| p.as_mut().map(f)))
}

fn fonts() -> FontContext {
    FONTS.with(|f| {
        f.borrow_mut()
            .get_or_insert_with(|| {
                caius_browse::fonts(
                    include_bytes!("../assets/inter.ttf").to_vec(),
                    include_bytes!("../assets/serif.ttf").to_vec(),
                    include_bytes!("../assets/mono.ttf").to_vec(),
                )
            })
            .clone()
    })
}

/// Styles for a README, which GitHub sends without any.
const README: &str = "body{max-width:860px;margin:0 auto;padding:28px 32px 60px;font:16px/1.6 system-ui,sans-serif;color:#1f2328;background:#fff}h1,h2{border-bottom:1px solid #d1d9e0;padding-bottom:.3em}a{color:#0969da;text-decoration:none}img{max-width:100%}code{background:#eff1f3;border-radius:6px;padding:.2em .4em;font-size:85%}pre{background:#f6f8fa;border-radius:6px;padding:16px;overflow:auto}pre code{background:none;padding:0}table{border-collapse:collapse}td,th{border:1px solid #d1d9e0;padding:6px 13px}svg{display:none}";

/// Pictures in a README are named relative to the repository.
fn absolute(html: &str, base: &str) -> String {
    let mut out = String::with_capacity(html.len());
    for (i, part) in html.split("src").enumerate() {
        if i > 0 {
            out.push_str("src");
            let (key, rest) = part.split_once('"').unwrap_or((part, ""));
            if matches!(key, "=" | "set=") && !rest.starts_with("http") && !rest.starts_with("data:") {
                out.push_str(&format!("{key}\"{base}{}", rest.trim_start_matches(['.', '/'])));
                continue;
            }
        }
        out.push_str(part);
    }
    out
}

/// Finds a way to the page that works from inside a web page.
async fn get(url: &Url) -> Result<(Vec<u8>, String), String> {
    let path: Vec<&str> = url.path().trim_matches('/').split('/').collect();
    let host = url.host_str().unwrap_or("");
    if host.ends_with("wikipedia.org") && path.first() == Some(&"wiki") && path.len() > 1 {
        let r = web::fetch(&format!("https://{host}/api/rest_v1/page/html/{}", path[1..].join("%2F")), "").await?;
        return if r.status == 200 {
            Ok((r.bytes, "text/html".into()))
        } else {
            Err(format!("Wikipedia answered {}.", r.status))
        };
    }
    if host == "github.com" && path.len() == 2 {
        let r = web::fetch(
            &format!("https://api.github.com/repos/{}/{}/readme", path[0], path[1]),
            "application/vnd.github.html+json",
        )
        .await?;
        if r.status != 200 {
            return Err(format!("GitHub answered {}. It allows 60 requests an hour from one address.", r.status));
        }
        let html = format!(
            "<!doctype html><html lang=en><meta name=viewport content='width=device-width'><title>{}/{}</title><style>{README}</style><body>{}",
            path[0],
            path[1],
            absolute(
                &String::from_utf8_lossy(&r.bytes),
                &format!("https://raw.githubusercontent.com/{}/{}/HEAD/", path[0], path[1])
            )
        );
        return Ok((html.into_bytes(), "text/html".into()));
    }
    let r = web::fetch(url.as_str(), "").await?;
    Ok((r.bytes, r.mime))
}

fn level(l: &str) -> &'static str {
    match l {
        "high" => "Fix this",
        "medium" => "Look at this",
        _ => "Small thing",
    }
}

#[derive(Clone)]
enum Panel {
    Start,
    Marked { mark: Mark, picture: String },
    Asked { mark: Mark, picture: String, question: String },
    Checked(Vec<Finding>),
    Paste,
}

#[component]
pub fn BrowserPage(dark: RwSignal<bool>, #[prop(into)] shown: Signal<bool>) -> impl IntoView {
    let canvas = NodeRef::<Canvas>::new();
    let stage = NodeRef::<Div>::new();
    let (address, title, status) =
        (RwSignal::new(String::new()), RwSignal::new(String::new()), RwSignal::new(String::new()));
    let (marking, phone, busy) = (RwSignal::new(false), RwSignal::new(false), RwSignal::new(false));
    let panel = RwSignal::new(Panel::Start);
    let hover = RwSignal::new(None::<(Rect, String)>);
    let from = RwSignal::new(None::<(f32, f32)>);
    let past = RwSignal::new((vec![], 0usize));
    let question = RwSignal::new(String::new());
    let paste = RwSignal::new(String::new());
    let _ = dark;

    // Many events, one picture: paint at most once per frame of the screen.
    let queued = StoredValue::new(false);
    let draw = move || {
        if !queued.get_value() {
            queued.set_value(true);
            request_animation_frame(move || {
                queued.set_value(false);
                if let (Some(c), Some(f)) = (canvas.get_untracked(), with(Page::frame)) {
                    web::draw(&c, &f);
                }
            });
        }
    };
    let size = move || {
        let r =
            stage.get_untracked().map(|s| (s.client_width() as u32, s.client_height() as u32)).unwrap_or((900, 640));
        let w = if phone.get_untracked() { PHONE.min(r.0.max(300)) } else { r.0 };
        (w.max(280), r.1.max(240))
    };
    let view = move || {
        let (width, height) = size();
        View { width, height, scale: web::scale(), dark: false, fonts: Some(fonts()) }
    };
    let show = move |mut p: Page, took: f64| {
        p.layout();
        title.set(p.title());
        address.set(p.url.to_string());
        PAGE.with(|x| *x.borrow_mut() = Some(p));
        status.set(if took >= 1.0 { format!("Ready in {took:.0} ms") } else { String::new() });
        hover.set(None);
        from.set(None);
        draw();
    };
    // Loads what the page asks for, a few rounds: a style sheet can ask for a font.
    let fill = move || {
        spawn_local(async move {
            for _ in 0..5 {
                let Some(list) = with(|p| p.wanted()).filter(|l| !l.is_empty()) else { break };
                let jobs = list.into_iter().take(80).map(|w| async move {
                    match web::fetch(w.url.as_str(), "").await {
                        Ok(g) if g.status < 400 => w.done(g.bytes),
                        _ => w.fail("not available in the preview"),
                    }
                });
                futures(jobs).await;
                draw();
            }
        });
    };
    let open = move |to: Url, remember: bool| {
        marking.set(false);
        panel.set(Panel::Start);
        if remember {
            past.update(|(list, at)| {
                if !list.is_empty() {
                    list.truncate(*at + 1);
                }
                list.push(to.clone());
                *at = list.len() - 1;
            });
        }
        if to.as_str() == DEMO_URL {
            let t = web::now();
            let mut p = Page::new(DEMO, to, view());
            p.start_scripts_offline(3000.0);
            return show(p, web::now() - t);
        }
        busy.set(true);
        address.set(to.to_string());
        spawn_local(async move {
            let got = get(&to).await;
            let t = web::now();
            let p = match got {
                Ok((bytes, mime)) => Page::from_bytes(&bytes, &mime, to, view()),
                Err(e) if e == "blocked" => Page::message(
                    "This site cannot be opened in the preview",
                    "It does not let other web pages read it, and this preview is a web page. The desktop program has no such limit. Wikipedia articles and GitHub projects work here.",
                    to,
                    view(),
                ),
                Err(e) => Page::message("This page did not open", &e, to, view()),
            };
            show(p, web::now() - t);
            busy.set(false);
            fill();
        });
    };
    let go = move |text: &str| {
        if let Some(u) = typed(text, "https://en.wikipedia.org/wiki/{q}") {
            // Searching: Wikipedia is the one encyclopedia that a web page may read.
            let u = Url::parse(&u.as_str().replace('+', "_")).unwrap_or(u);
            open(u, true);
        }
    };
    let step = move |by: i32| {
        let (list, at) = past.get_untracked();
        let to = at as i32 + by;
        if let Some(u) = usize::try_from(to).ok().and_then(|i| list.get(i).cloned()) {
            past.update(|p| p.1 = to as usize);
            open(u, false);
        }
    };
    let follow = move || {
        if let Some(way) = with(Page::take_way).flatten() {
            open(way.url, true);
        } else {
            fill();
            draw();
        }
    };

    // First page, and a new layout whenever the panel changes its size.
    Effect::new(move |_| {
        if shown.get() && stage.get().is_some() && past.with_untracked(|p| p.0.is_empty()) {
            request_animation_frame(move || open(Url::parse(DEMO_URL).unwrap_or_else(|_| caius_browse::blank()), true));
        }
    });
    let fit = move || {
        let (w, h) = size();
        if with(|p| {
            let v = p.view();
            if (v.width, v.height) == (w, h) {
                false
            } else {
                let s = v.scale;
                p.resize(w, h, s);
                true
            }
        }) == Some(true)
        {
            hover.set(None);
            draw();
        }
    };
    Effect::new(move |_| {
        phone.track();
        request_animation_frame(fit);
    });
    let timer = set_interval_with_handle(
        move || {
            if shown.get_untracked() {
                fit();
                if with(Page::tick) == Some(true) {
                    draw();
                }
            }
        },
        std::time::Duration::from_millis(250),
    );
    on_cleanup(move || {
        if let Ok(t) = timer {
            t.clear();
        }
    });

    let spot = move |e: &web_sys::MouseEvent| (e.offset_x() as f32, e.offset_y() as f32);
    let marked = move |m: Mark| {
        let picture = with(|p| web::picture(&p.picture_of(&m).png())).unwrap_or_default();
        hover.set(Some((m.rect, m.label.clone())));
        question.set(String::new());
        marking.set(false);
        panel.set(Panel::Marked { mark: m, picture });
    };
    let down = move |e: web_sys::PointerEvent| {
        let (x, y) = spot(&e);
        if marking.get_untracked() {
            from.set(Some((x, y)));
        } else {
            hover.set(None);
            with(|p| p.press(x, y));
            draw();
        }
    };
    let moved = move |e: web_sys::PointerEvent| {
        let (x, y) = spot(&e);
        if let Some((fx, fy)) = from.get_untracked() {
            let r = [fx.min(x), fy.min(y), (x - fx).abs(), (y - fy).abs()];
            if r[2] > 6.0 || r[3] > 6.0 {
                hover.set(Some((r, String::new())));
            }
        } else if marking.get_untracked() {
            hover.set(with(|p| p.element_at(x, y, 0)).flatten().map(|(_, r, l)| (r, l)));
        } else {
            with(|p| p.hover(x, y));
            draw();
        }
    };
    let up = move |e: web_sys::PointerEvent| {
        let (x, y) = spot(&e);
        if let Some((fx, fy)) = from.get_untracked() {
            from.set(None);
            let (w, h) = ((x - fx).abs(), (y - fy).abs());
            let m =
                with(
                    |p| if w > 6.0 && h > 6.0 { p.mark_area([fx.min(x), fy.min(y), w, h]) } else { p.mark_at(x, y, 0) },
                )
                .flatten();
            if let Some(m) = m {
                marked(m);
            }
        } else if !marking.get_untracked() {
            with(|p| p.release(x, y));
            follow();
        }
    };
    let check = move |_| {
        marking.set(false);
        hover.set(None);
        if let Some(f) = with(|p| p.review()) {
            panel.set(Panel::Checked(f));
        }
    };
    let point = move |f: &Finding| {
        let r = with(|p| {
            let n = p.find(&f.selector)?;
            p.show(n);
            p.rect(n)
        })
        .flatten();
        hover.set(r.map(|r| (r, String::new())));
        draw();
    };
    let ask = move |mark: Mark, picture: String| {
        let q = question.get_untracked().trim().to_string();
        panel.set(Panel::Asked { mark, picture, question: if q.is_empty() { "What is this?".into() } else { q } });
    };
    let start = move |name: &'static str, about: &'static str, to: &'static str| {
        view! {
            <li><button on:click=move |_| go(to)><b>{name}</b><span>{about}</span></button></li>
        }
    };

    view! {
        <div class="web">
            <div class="web-main">
                <form class="web-bar" on:submit=move |e| { e.prevent_default(); go(&address.get_untracked()); }>
                    <button type="button" class="ib" aria-label="Back" disabled=move || past.with(|p| p.1 == 0) on:click=move |_| step(-1)><Icon name="left"/></button>
                    <button type="button" class="ib" aria-label="Forward" disabled=move || past.with(|p| p.1 + 1 >= p.0.len()) on:click=move |_| step(1)><Icon name="right"/></button>
                    <button type="button" class="ib" aria-label="Reload" on:click=move |_| step(0)><Icon name="again"/></button>
                    <input class="in address" aria-label="Address" placeholder="Search Wikipedia or type an address" spellcheck="false" prop:value=address on:input=move |e| address.set(event_target_value(&e)) on:focus={move |e| event_target::<web_sys::HtmlInputElement>(&e).select()}/>
                    <button type="button" class="ib" class:on=phone aria-pressed=move || phone.get().to_string() aria-label="Phone width" title="Phone width" on:click=move |_| phone.update(|p| *p = !*p)><Icon name="phone"/></button>
                    <button type="button" class="btn" on:click=check><Icon name="check"/>"Check page"</button>
                    <button type="button" class="btn" class:go=marking aria-pressed=move || marking.get().to_string() on:click=move |_| { marking.update(|m| *m = !*m); hover.set(None); }><Icon name="mark"/>"Mark"</button>
                </form>
                <div class="web-stage" node_ref=stage class:phone=phone>
                    <div class="sheet" class:marking=marking tabindex="0" aria-label=move || format!("Website: {}", title.get()) role="application" on:pointerdown=down on:pointermove=moved on:pointerup=up
                        on:pointerleave=move |_| { if from.get_untracked().is_none() && marking.get_untracked() { hover.set(None); } }
                        on:wheel=move |e| { e.prevent_default(); hover.set(None); let (x, y) = spot(&e); with(|p| p.wheel(x, y, e.delta_x(), e.delta_y())); draw(); }
                        on:keydown=move |e| {
                            if e.key() == "Escape" { marking.set(false); hover.set(None); return; }
                            if e.ctrl_key() || e.meta_key() || e.key() == "Tab" { return; }
                            e.prevent_default();
                            let mut m = Modifiers::empty();
                            m.set(Modifiers::SHIFT, e.shift_key());
                            with(|p| p.key(&e.key(), m));
                            follow();
                        }>
                        <canvas node_ref=canvas></canvas>
                        {move || hover.get().map(|(r, l)| view! { <div class="ring" style=format!("left:{}px;top:{}px;width:{}px;height:{}px", r[0], r[1], r[2], r[3])>{(!l.is_empty()).then(|| view! { <span class:below={r[1] < 26.0}>{l}</span> })}</div> })}
                    </div>
                    <Show when=move || busy.get()><div class="loading">"Loading"</div></Show>
                </div>
            </div>
            <aside class="pane ask">
                {move || match panel.get() {
                    Panel::Start => view! {
                        <div class="how"><h2>"Ask about any part of a page"</h2><p class="soft">"Press Mark, then click something or draw a box around it. Check page looks for things that are hard to read, hard to tap or broken."</p>
                            <button class="btn go" on:click=move |_| marking.set(true)><Icon name="mark"/>{move || if marking.get() { "Now click or draw on the page" } else { "Mark something" }}</button></div>
                        <h3>"Open"</h3><ul class="places">
                            {start("Sample app", "A packing list with working scripts and a few mistakes", DEMO_URL)}
                            {start("fast-anything", "Its page on GitHub, live", "https://github.com/EL4CTEO/fast-anything")}
                            {start("Rust on Wikipedia", "A long article, live", "https://en.wikipedia.org/wiki/Rust_(programming_language)")}
                            <li><button on:click=move |_| panel.set(Panel::Paste)><b>"Your own HTML"</b><span>"Paste a page of the app you are building"</span></button></li></ul>
                        <p class="soft num foot">{status}</p>
                    }.into_any(),
                    Panel::Paste => view! {
                        <div class="how"><h2>"Your own HTML"</h2><textarea class="in" rows="12" aria-label="HTML" placeholder="<h1>Hello</h1>" prop:value=paste on:input=move |e| paste.set(event_target_value(&e))></textarea>
                            <div class="row"><button class="btn go" on:click=move |_| {
                                let t = web::now();
                                let mut p = Page::new(&paste.get_untracked(), Url::parse("http://localhost/").unwrap_or_else(|_| caius_browse::blank()), view());
                                p.start_scripts_offline(3000.0);
                                show(p, web::now() - t);
                                panel.set(Panel::Start);
                                fill();
                            }>"Show it"</button><button class="btn quiet" on:click=move |_| panel.set(Panel::Start)>"Back"</button></div></div>
                    }.into_any(),
                    Panel::Marked { mark, picture } => {
                        let (m, p) = (StoredValue::new(mark.clone()), StoredValue::new(picture.clone()));
                        view! {
                            <div class="marked"><img src=picture alt="The marked part"/><h2>{mark.label.clone()}</h2><code>{mark.selector.clone()}</code>
                                <ul class="facts">{mark.facts.iter().cloned().map(|f| { let bad = f.contains("BELOW") || f.contains("Smaller") || f.contains(" no "); view! { <li class:bad=bad>{f}</li> } }).collect_view()}</ul>
                                <form on:submit=move |e| { e.prevent_default(); ask(m.get_value(), p.get_value()); }>
                                    <textarea class="in" rows="3" autofocus aria-label="Your question" placeholder="What do you want to know or change?" prop:value=question on:input=move |e| question.set(event_target_value(&e))
                                        on:keydown=move |e| if e.key() == "Enter" && !e.shift_key() { e.prevent_default(); ask(m.get_value(), p.get_value()); }></textarea>
                                    <div class="row"><button class="btn go">"Ask"</button><button type="button" class="btn quiet" on:click=move |_| { panel.set(Panel::Start); hover.set(None); }>"Cancel"</button></div></form></div>
                        }.into_any()
                    }
                    Panel::Asked { mark, picture, question } => {
                        let text = mark.message(&question);
                        let copy = text.clone();
                        view! {
                            <div class="marked"><div class="said"><img src=picture alt="The marked part"/><p>{question}</p></div>
                                <p class="soft">"No model is connected in this preview, so nobody answers here. In Caius this message goes to your model together with the picture:"</p>
                                <pre class="sent">{text}</pre>
                                <div class="row"><button class="btn" on:click=move |_| web::copy(&copy)><Icon name="copy"/>"Copy message"</button><button class="btn quiet" on:click=move |_| { panel.set(Panel::Start); hover.set(None); marking.set(true); }>"Mark something else"</button></div></div>
                        }.into_any()
                    }
                    Panel::Checked(list) => {
                        let n = list.len();
                        view! {
                            <div class="how"><h2>{if n == 0 { "Nothing found".to_string() } else if n == 1 { "1 thing found".into() } else { format!("{n} things found") }}</h2>
                                <p class="soft">{if n == 0 { "Contrast, sizes, names, headings, width and errors are fine." } else { "Measured in the layout. Click one to see where it is." }}</p></div>
                            <ul class="found">{list.into_iter().map(|f| { let g = f.clone(); let none = f.selector.is_empty(); view! { <li><button disabled=none on:click=move |_| point(&g)><i class=f.level></i><span>{f.what.clone()}<small>{level(f.level)}</small></span></button></li> } }).collect_view()}</ul>
                            <button class="btn quiet" on:click=move |_| { panel.set(Panel::Start); hover.set(None); }>"Back"</button>
                        }.into_any()
                    }
                }}
            </aside>
        </div>
    }
}

/// Runs all jobs at once and waits for the last one.
async fn futures(jobs: impl Iterator<Item = impl Future<Output = ()> + 'static>) {
    let all: js_sys::Array = jobs
        .map(|j| {
            wasm_bindgen_futures::future_to_promise(async move {
                j.await;
                Ok(wasm_bindgen::JsValue::UNDEFINED)
            })
        })
        .collect();
    let _ = wasm_bindgen_futures::JsFuture::from(js_sys::Promise::all(&all)).await;
}
