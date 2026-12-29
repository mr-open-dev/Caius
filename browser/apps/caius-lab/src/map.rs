//! The project map: the diagram for people, the text for the model, and the way into the code.
use crate::{icons::Icon, web};
use caius_map::draw::{self, Drawing};
use caius_map::{ProjectMap, Proof, SourceFile, tokens};
use leptos::prelude::*;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{JsFuture, spawn_local};

type Map = Arc<ProjectMap>;

const CAIUS: &str = include_str!("../assets/caius.json");
const FAST: &str = include_str!("../assets/fast-anything.json");

fn load(json: &str) -> Map {
    Arc::new(serde_json::from_str(json).unwrap_or_default())
}

pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.into() } else { format!("{}\u{2026}", s.chars().take(n - 1).collect::<String>()) }
}

/// The diagram as SVG. With a chosen part, its neighbours stay bright and the rest steps back.
fn picture(m: &ProjectMap, d: &Drawing, chosen: Option<usize>) -> String {
    let near = |p: usize| {
        chosen.is_none_or(|c| c == p || d.lines.iter().any(|l| l.from == c && l.to == p || l.to == c && l.from == p))
    };
    let mut s = String::new();
    for l in &d.lines {
        let on = chosen.is_some_and(|c| l.from == c || l.to == c);
        let class = format!(
            "ln{}{}{}",
            if l.guessed { " guess" } else { "" },
            if on { " on" } else { "" },
            if chosen.is_some() && !on { " dim" } else { "" }
        );
        s.push_str(&format!(
            "<path class=\"{class}\" d=\"{}\" stroke-width=\"{:.2}\"/>",
            l.d,
            1.0 + (l.weight as f32).ln().max(0.0) * 0.3
        ));
    }
    for b in &d.boxes {
        let p = &m.parts[b.part];
        let class = format!(
            "bx {}{}{}",
            p.kind,
            if chosen == Some(b.part) { " on" } else { "" },
            if near(b.part) { "" } else { " dim" }
        );
        s.push_str(&format!(
            "<g class=\"{class}\" data-p=\"{}\" tabindex=\"0\" role=\"button\" aria-label=\"{}\"><rect x=\"{:.1}\" y=\"{:.1}\" width=\"{}\" height=\"{}\" rx=\"11\"/><text class=\"nm\" x=\"{:.1}\" y=\"{:.1}\">{}</text><text class=\"ct\" x=\"{:.1}\" y=\"{:.1}\">{} {}, {} lines</text></g>",
            b.part, esc(&p.name), b.x, b.y, draw::BOX_W, draw::BOX_H, b.x + 14.0, b.y + 25.0, esc(&short(&p.name, 20)), b.x + 14.0, b.y + 43.0, p.files.len(), if p.files.len() == 1 { "file" } else { "files" }, thousands(p.lines as usize)
        ));
    }
    s
}

fn part_at(t: Option<web_sys::EventTarget>) -> Option<usize> {
    let e = t?.dyn_into::<web_sys::Element>().ok()?;
    e.closest("[data-p]").ok().flatten()?.get_attribute("data-p")?.parse().ok()
}

/// Reads a folder the person picked. The files stay in this page.
async fn read(list: web_sys::FileList) -> Option<(String, Vec<SourceFile>)> {
    let mut out = vec![];
    let mut name = String::from("project");
    for i in 0..list.length() {
        let f = list.get(i)?;
        let path =
            js_sys::Reflect::get(&f, &"webkitRelativePath".into()).ok().and_then(|p| p.as_string()).unwrap_or_default();
        let (root, rel) = path.split_once('/').unwrap_or(("project", &path));
        let skip = rel.split('/').any(|p| {
            p.starts_with('.') || matches!(p, "node_modules" | "target" | "dist" | "build" | "vendor" | "__pycache__")
        }) || rel.ends_with(".min.js")
            || rel.ends_with("lock.json")
            || rel.ends_with(".lock");
        if skip || f.size() > 512_000.0 || caius_map::language(rel) == caius_map::Lang::Other || out.len() > 6000 {
            continue;
        }
        name = root.to_string();
        if let Some(text) = JsFuture::from(f.text()).await.ok().and_then(|t| t.as_string()) {
            out.push(SourceFile { path: rel.to_string(), text });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Some((name, out))
}

#[component]
fn Chips(label: &'static str, ids: Vec<usize>, map: Map, chosen: RwSignal<Option<usize>>) -> impl IntoView {
    (!ids.is_empty()).then(|| view! {
        <div class="chips"><span class="soft">{label}</span>{ids.into_iter().map(|i| { let n = map.parts[i].name.clone(); view! { <button on:click=move |_| chosen.set(Some(i))>{n}</button> } }).collect_view()}</div>
    })
}

#[component]
fn Details(map: Map, part: usize, chosen: RwSignal<Option<usize>>) -> impl IntoView {
    let p = map.parts[part].clone();
    let mut down: Vec<_> = map.part_links.iter().filter(|l| l.from == part).cloned().collect();
    let mut up: Vec<_> = map.part_links.iter().filter(|l| l.to == part).cloned().collect();
    down.sort_by_key(|l| std::cmp::Reverse(l.weight));
    up.sort_by_key(|l| std::cmp::Reverse(l.weight));
    let proof = down
        .iter()
        .find(|l| l.proof == Proof::Stated && l.example.2 > 0)
        .map(|l| format!("{} line {} uses {}", map.files[l.example.0].path, l.example.2, map.parts[l.to].name));
    let files: Vec<_> = p.files.iter().take(14).map(|i| map.files[*i].clone()).collect();
    let more = p.files.len().saturating_sub(files.len());
    view! {
        <div class="det">
            <header><h2>{p.name.clone()}</h2><button class="ib" aria-label="Close" on:click=move |_| chosen.set(None)><Icon name="close"/></button></header>
            <p class="mono soft">{if p.dir.is_empty() { "./".to_string() } else { p.dir.clone() }}</p>
            {p.about.clone().map(|a| view! { <p>{a}</p> })}
            <Chips label="Uses" ids=down.iter().map(|l| l.to).collect() map=map.clone() chosen/>
            <Chips label="Used by" ids=up.iter().map(|l| l.from).collect() map=map.clone() chosen/>
            {proof.map(|t| view! { <p class="proof">{t}</p> })}
            <ul class="files">{files.into_iter().map(|f| {
                let name = f.path.strip_prefix(&p.dir).unwrap_or(&f.path).trim_start_matches('/').to_string();
                let syms: Vec<_> = f.symbols.iter().take(14).cloned().collect();
                let none = syms.is_empty();
                view! { <li><details><summary class:none=none><span>{name}</span><small class="num">{thousands(f.lines as usize)}</small></summary>
                    {f.about.clone().map(|a| view! { <p class="soft">{a}</p> })}
                    <ul>{syms.into_iter().map(|s| view! { <li><small class="num">{s.line}</small><code>{s.signature}</code></li> }).collect_view()}</ul></details></li> }
            }).collect_view()}</ul>
            {(more > 0).then(|| view! { <p class="soft">{format!("and {more} more files")}</p> })}
        </div>
    }
}

#[component]
pub fn MapPage() -> impl IntoView {
    let map = RwSignal::new(load(CAIUS));
    let which = RwSignal::new(0usize);
    let chosen = RwSignal::new(None::<usize>);
    let text_view = RwSignal::new(false);
    let (budget, task, find) = (RwSignal::new(4000usize), RwSignal::new(String::new()), RwSignal::new(String::new()));
    let (note, copied) = (RwSignal::new(String::new()), RwSignal::new(false));
    let drawing = Memo::new(move |_| Same(Arc::new(draw::place(&map.get())), Arc::as_ptr(&map.get()) as usize));
    let pick = move |i: usize, m: Map| {
        chosen.set(None);
        find.set(String::new());
        which.set(i);
        map.set(m);
    };
    let text = Memo::new(move |_| map.get().for_model(budget.get(), &task.get()));
    let open = move |e: web_sys::Event| {
        let Some(input) = e.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) else { return };
        let Some(list) = input.files() else { return };
        note.set("Reading the folder".into());
        spawn_local(async move {
            if let Some((name, files)) = read(list).await.filter(|f| !f.1.is_empty()) {
                let t = web::now();
                let m = ProjectMap::build(&name, &files);
                note.set(format!("{} files mapped in {:.0} ms, here in this page", files.len(), web::now() - t));
                pick(2, Arc::new(m));
            } else {
                note.set("This folder has no source files that the map can read.".into());
            }
        });
    };
    // Leptos does not know this attribute: it lets a person pick a folder instead of files.
    let picker = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if let Some(i) = picker.get() {
            let _ = i.set_attribute("webkitdirectory", "");
        }
    });
    let hits = move || {
        let q = find.get();
        let m = map.get();
        (q.trim().len() > 1).then(|| {
            m.find(q.trim(), 8)
                .into_iter()
                .map(|(f, s)| (m.files[f].part, m.files[f].path.clone(), s.line, s.signature.clone()))
                .collect::<Vec<_>>()
        })
    };
    view! {
        <div class="mapper">
            <header class="map-head">
                <h1>"Project map"</h1>
                <div class="seg" role="group" aria-label="Project">
                    <button aria-pressed=move || (which.get() == 0).to_string() on:click=move |_| { note.set(String::new()); pick(0, load(CAIUS)); }>"Caius"</button>
                    <button aria-pressed=move || (which.get() == 1).to_string() on:click=move |_| { note.set(String::new()); pick(1, load(FAST)); }>"fast-anything"</button>
                    {move || (which.get() == 2).then(|| view! { <button aria-pressed="true">{map.get().name.clone()}</button> })}
                </div>
                <label class="btn folder"><Icon name="folder"/>"Map your own folder"<input type="file" multiple=true node_ref=picker on:change=open/></label>
                <div class="seg right" role="group" aria-label="View">
                    <button aria-pressed=move || (!text_view.get()).to_string() on:click=move |_| text_view.set(false)>"Diagram"</button>
                    <button aria-pressed=move || text_view.get().to_string() on:click=move |_| text_view.set(true)>"What the AI reads"</button>
                </div>
            </header>
            <p class="cost">{move || { let m = map.get(); view! {
                "Reading all "{thousands(m.files.len())}" files would cost the AI about "<b class="num">{thousands(m.source_tokens())}</b>" tokens. The map costs "<b class="num good">{thousands(tokens(text.get().len()))}</b>"."
                <span class="soft">{" "}{note}</span>
            } }}</p>
            {move || if text_view.get() { view! {
                <div class="reads"><div class="reads-bar">
                        <input class="in" placeholder="What is the task? Files that fit it move up." aria-label="Task" prop:value=task on:input=move |e| task.set(event_target_value(&e))/>
                        <div class="seg" role="group" aria-label="Size">{[2000usize, 4000, 8000].map(|n| view! { <button aria-pressed=move || (budget.get() == n).to_string() on:click=move |_| budget.set(n)>{format!("{}k tokens", n / 1000)}</button> })}</div>
                        <button class="btn" on:click=move |_| { web::copy(&text.get_untracked()); copied.set(true); }><Icon name="copy"/>{move || if copied.get() { "Copied" } else { "Copy" }}</button>
                    </div><pre class="doc">{text}</pre></div>
            }.into_any() } else { view! {
                <div class="canvas-row">
                    <div class="drawing">
                        <svg viewBox=move || { let d = drawing.get().0; format!("0 0 {:.0} {:.0}", d.w, d.h) } style:min-width=move || format!("{:.0}px", drawing.get().0.w * 0.7) style:max-width=move || format!("{:.0}px", drawing.get().0.w * 1.15)
                            inner_html=move || picture(&map.get(), &drawing.get().0, chosen.get())
                            on:click=move |e| chosen.set(part_at(e.target()))
                            on:keydown=move |e| if matches!(e.key().as_str(), "Enter" | " ") { e.prevent_default(); chosen.set(part_at(e.target())); }></svg>
                    </div>
                    <aside class="pane">
                        <label class="find"><Icon name="search"/><input class="in" type="search" placeholder="Find a function or type" aria-label="Find a function or type" prop:value=find on:input=move |e| find.set(event_target_value(&e))/></label>
                        {move || match (hits(), chosen.get()) {
                            (Some(h), _) if h.is_empty() => view! { <p class="soft">"Nothing public has this name."</p> }.into_any(),
                            (Some(h), _) => view! { <ul class="hits">{h.into_iter().map(|(part, path, line, sig)| view! { <li><button on:click=move |_| { chosen.set(Some(part)); find.set(String::new()); }><code>{sig}</code><small>{format!("{path}:{line}")}</small></button></li> }).collect_view()}</ul> }.into_any(),
                            (_, Some(part)) => view! { <Details map=map.get() part chosen/> }.into_any(),
                            _ => view! { <div class="how"><p>"Choose a part to see its files, what it declares and what depends on it."</p><p class="soft">"An arrow points to what is used. Dashed lines are inferred from a name that only one file declares. Outlined in blue: programs that can be started."</p></div> }.into_any(),
                        }}
                    </aside>
                </div>
            }.into_any() }}
        </div>
    }
}

/// A drawing with the map it belongs to. Two are equal if they show the same map.
#[derive(Clone)]
struct Same(Arc<Drawing>, usize);
impl PartialEq for Same {
    fn eq(&self, o: &Self) -> bool {
        self.1 == o.1
    }
}
