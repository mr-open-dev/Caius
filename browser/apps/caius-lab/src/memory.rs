//! The memory page: everything Caius remembers, as sentences that can be changed where they stand.
//!
//! `MemoryPage` shows the rows of `ClientMessage::MemoryList` and sends one `Act` per click. It keeps
//! no copy of its own, so the daemon stays the only owner of the data.
use crate::icons::Icon;
use leptos::prelude::*;
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Add {
        subject: String,
        fact: String,
        project: bool,
    },
    Edit {
        id: String,
        fact: String,
    },
    Pin {
        id: String,
        pinned: bool,
    },
    Forget {
        id: String,
    },
    /// Brings back what was forgotten a moment ago.
    Restore {
        row: Value,
    },
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

/// Where a memory is shown. Pinned ones come first, because they go along with every message.
fn shelf(v: &Value) -> usize {
    match (v["pinned"] == true, v["scope"].as_str().unwrap_or("")) {
        (true, _) => 0,
        (_, "project") => 2,
        (_, "session") => 3,
        _ => 1,
    }
}

const SHELVES: [(&str, &str); 4] = [
    ("Always in mind", "Pinned. These go along with every message."),
    ("About you and how you work", "Used when they fit what you ask, in every project."),
    ("This project", "Used only here."),
    ("This chat", "Gone when the chat ends."),
];

fn from(v: &Value) -> &'static str {
    match v["origin"].as_str().unwrap_or("") {
        "user_said" | "user_stated" => "You said this",
        "imported" => "Imported",
        _ => "Worked out by Caius",
    }
}

fn used(v: &Value) -> String {
    match v["use_count"].as_u64().unwrap_or(0) {
        0 => "not used yet".into(),
        1 => "used once".into(),
        n => format!("used {n} times"),
    }
}

/// "tests: run with nextest" becomes subject and fact. Without a colon the first words are the subject.
fn split(text: &str) -> (String, String) {
    let t = text.trim();
    if let Some((a, b)) = t.split_once(": ").filter(|(a, _)| a.len() < 40 && a.split_whitespace().count() < 5) {
        return (a.trim().into(), b.trim().into());
    }
    let words: Vec<&str> = t.split_whitespace().filter(|w| w.len() > 3).take(3).collect();
    (if words.is_empty() { "note".into() } else { words.join(" ").to_lowercase() }, t.into())
}

#[component]
fn Row(row: Value, on: Callback<Act>) -> impl IntoView {
    let editing = RwSignal::new(false);
    let (id, fact, pinned) = (s(&row, "id"), s(&row, "fact"), row["pinned"] == true);
    let draft = RwSignal::new(fact.clone());
    let (pin, bin, save) = (id.clone(), id.clone(), id);
    let old = StoredValue::new(fact.clone());
    let keep = move || {
        editing.set(false);
        let new = draft.get_untracked().trim().to_string();
        if !new.is_empty() && new != old.get_value() {
            on.run(Act::Edit { id: save.clone(), fact: new });
        } else {
            draft.set(old.get_value());
        }
    };
    let keep = StoredValue::new(keep);
    view! {
        <li class="fact">
            <div class="fact-body">
                {move || if editing.get() { view! {
                    <textarea class="in" rows="2" aria-label="Change this memory" autofocus prop:value=draft on:input=move |e| draft.set(event_target_value(&e))
                        on:blur=move |_| keep.with_value(|k| k()) on:keydown=move |e| match e.key().as_str() {
                            "Enter" if !e.shift_key() => { e.prevent_default(); keep.with_value(|k| k()); }
                            "Escape" => { draft.set(old.get_value()); editing.set(false); }
                            _ => {}
                        }></textarea>
                }.into_any() } else { view! { <p class="fact-text">{old.get_value()}</p> }.into_any() }}
                <p class="fact-from">{s(&row, "subject")}<i></i>{from(&row)}<i></i>{used(&row)}</p>
            </div>
            <div class="fact-acts">
                <button class="ib" class:on=pinned aria-pressed=pinned.to_string() aria-label="Always in mind" title="Always in mind" on:click=move |_| on.run(Act::Pin { id: pin.clone(), pinned: !pinned })><Icon name="pin"/></button>
                <button class="ib" aria-label="Change" title="Change" on:click=move |_| editing.set(true)><Icon name="edit"/></button>
                <button class="ib" aria-label="Forget" title="Forget" on:click=move |_| on.run(Act::Forget { id: bin.clone() })><Icon name="bin"/></button>
            </div>
        </li>
    }
}

#[component]
pub fn MemoryPage(
    #[prop(into)] rows: Signal<Vec<Value>>,
    on: Callback<Act>,
    #[prop(into)] project: String,
) -> impl IntoView {
    let (find, new, here) = (RwSignal::new(String::new()), RwSignal::new(String::new()), RwSignal::new(false));
    let gone = RwSignal::new(None::<Value>);
    // Forgetting is one click because it can be taken back.
    let act = Callback::new(move |a: Act| {
        if let Act::Forget { id } = &a {
            gone.set(rows.get_untracked().into_iter().find(|r| s(r, "id") == *id));
        } else {
            gone.set(None);
        }
        on.run(a);
    });
    let add = move || {
        let (subject, fact) = split(&new.get_untracked());
        if !fact.is_empty() {
            act.run(Act::Add { subject, fact, project: here.get_untracked() });
            new.set(String::new());
        }
    };
    let shown = move || {
        let q = find.get().to_lowercase();
        let mut v: Vec<Value> = rows
            .get()
            .into_iter()
            .filter(|r| {
                r["superseded_by"].is_null()
                    && (q.is_empty() || format!("{} {}", s(r, "subject"), s(r, "fact")).to_lowercase().contains(&q))
            })
            .collect();
        v.sort_by_key(|r| std::cmp::Reverse(r["use_count"].as_u64().unwrap_or(0)));
        v
    };
    let project = StoredValue::new(project);
    view! {
        <div class="mem">
            <header class="mem-head"><h1>"Memory"</h1>
                <label class="find"><Icon name="search"/><input class="in" type="search" placeholder="Search" aria-label="Search memories" prop:value=find on:input=move |e| find.set(event_target_value(&e))/></label></header>
            <form class="mem-add" on:submit=move |e| { e.prevent_default(); add(); }>
                <input class="in" placeholder="Remember that..." aria-label="Something to remember" prop:value=new on:input=move |e| new.set(event_target_value(&e))/>
                <div class="seg" role="group" aria-label="Where it counts">
                    <button type="button" aria-pressed=move || (!here.get()).to_string() on:click=move |_| here.set(false)>"Everywhere"</button>
                    <button type="button" aria-pressed=move || here.get().to_string() on:click=move |_| here.set(true)>{project.get_value()}</button>
                </div>
                <button class="btn go" disabled=move || new.get().trim().is_empty()>"Save"</button>
            </form>
            {move || {
                let all = shown();
                if all.is_empty() {
                    let t = if find.get().is_empty() { "Nothing is remembered yet. Write something above, or tell Caius in a chat." } else { "No memory has these words." };
                    return view! { <p class="mem-none">{t}</p> }.into_any();
                }
                SHELVES.iter().enumerate().filter_map(|(i, (name, about))| {
                    let part: Vec<Value> = all.iter().filter(|r| shelf(r) == i).cloned().collect();
                    (!part.is_empty()).then(|| view! {
                        <section class="shelf"><h2>{if i == 2 { project.get_value() } else { name.to_string() }}</h2><p class="soft">{*about}</p>
                            <ul>{part.into_iter().map(|row| view! { <Row row on=act/> }).collect_view()}</ul></section>
                    })
                }).collect_view().into_any()
            }}
            {move || gone.get().map(|row| view! {
                <div class="toast" role="status"><span>"Forgotten"</span><button class="btn quiet" on:click=move |_| { on.run(Act::Restore { row: row.clone() }); gone.set(None); }>"Undo"</button></div>
            })}
        </div>
    }
}

/// The page with sample rows, for the preview. In Caius the rows come from the daemon.
#[component]
pub fn Sample() -> impl IntoView {
    let row = |id: &str, subject: &str, fact: &str, scope: &str, origin: &str, n: u32, pinned: bool| json!({"id": id, "subject": subject, "fact": fact, "scope": scope, "origin": origin, "use_count": n, "pinned": pinned, "superseded_by": null});
    let rows = RwSignal::new(vec![
        row("1", "answer style", "Keep answers short and in plain words.", "global", "user_said", 41, true),
        row("2", "platforms", "Everything has to run on Linux, macOS and Windows.", "global", "user_said", 18, true),
        row("3", "language", "Prefers Rust over TypeScript when both would do.", "global", "user_said", 12, false),
        row("4", "review", "Wants to see the preview before the code.", "global", "model_inferred", 5, false),
        row(
            "5",
            "tests",
            "Run the tests with cargo test --locked. They need no key and no network.",
            "project",
            "model_inferred",
            23,
            false,
        ),
        row(
            "6",
            "interface",
            "The interface is Leptos and compiles to WebAssembly with cargo xtask ui.",
            "project",
            "imported",
            9,
            false,
        ),
        row(
            "7",
            "benchmarks",
            "Speed is measured with fast-anything on GitHub Actions.",
            "project",
            "user_said",
            3,
            false,
        ),
    ]);
    let next = StoredValue::new(100);
    let on = Callback::new(move |a: Act| {
        rows.update(|v| match a {
            Act::Add { subject, fact, project } => {
                next.update_value(|n| *n += 1);
                v.insert(
                    0,
                    row(
                        &next.get_value().to_string(),
                        &subject,
                        &fact,
                        if project { "project" } else { "global" },
                        "user_said",
                        0,
                        false,
                    ),
                );
            }
            Act::Edit { id, fact } => {
                v.iter_mut().filter(|r| r["id"] == id.as_str()).for_each(|r| r["fact"] = fact.clone().into())
            }
            Act::Pin { id, pinned } => {
                v.iter_mut().filter(|r| r["id"] == id.as_str()).for_each(|r| r["pinned"] = pinned.into())
            }
            Act::Forget { id } => v.retain(|r| r["id"] != id.as_str()),
            Act::Restore { row } => v.push(row),
        });
    });
    view! { <MemoryPage rows on project="This project"/> }
}
