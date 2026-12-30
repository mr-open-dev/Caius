//! The memory page: everything Caius remembers, as sentences that can be changed where they stand.
//!
//! `MemoryPage` shows the rows of `ClientMessage::MemoryList` and sends one `Act` per click. It keeps
//! no copy of its own, so the daemon stays the only owner of the data.
use crate::App;
use crate::bridge::ask;
use crate::icons::Icon;
use caius_protocol::ClientMsg as M;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::Value;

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
                <button class="mem-ib" class:on=pinned aria-pressed=pinned.to_string() aria-label="Always in mind" title="Always in mind" on:click=move |_| on.run(Act::Pin { id: pin.clone(), pinned: !pinned })><Icon name="pin"/></button>
                <button class="mem-ib" aria-label="Change" title="Change" on:click=move |_| editing.set(true)><Icon name="edit"/></button>
                <button class="mem-ib" aria-label="Forget" title="Forget" on:click=move |_| on.run(Act::Forget { id: bin.clone() })><Icon name="trash"/></button>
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
                <label class="mem-find"><Icon name="search"/><input class="in" type="search" placeholder="Search" aria-label="Search memories" prop:value=find on:input=move |e| find.set(event_target_value(&e))/></label></header>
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
                        <section class="mem-shelf"><h2>{if i == 2 { project.get_value() } else { name.to_string() }}</h2><p class="soft">{*about}</p>
                            <ul>{part.into_iter().map(|row| view! { <Row row on=act/> }).collect_view()}</ul></section>
                    })
                }).collect_view().into_any()
            }}
            {move || gone.get().map(|row| view! {
                <div class="mem-toast" role="status"><span>"Forgotten"</span><button class="btn quiet" on:click=move |_| { on.run(Act::Restore { row: row.clone() }); gone.set(None); }>"Undo"</button></div>
            })}
        </div>
    }
}

/// The memory page in the app. It loads the rows from the daemon and sends each action as the matching message.
#[component]
pub fn Memory() -> impl IntoView {
    let app = expect_context::<App>();
    let rows = RwSignal::new(Vec::<Value>::new());
    let problem = RwSignal::new(None::<String>);
    let open = app.open_project;
    let load = move || {
        spawn_local(async move {
            match ask(M::MemoryList { project: None, history: false }).await {
                Ok(v) => {
                    rows.set(v.as_array().cloned().unwrap_or_default());
                    problem.set(None);
                }
                Err(e) => problem.set(Some(e)),
            }
        })
    };
    load();
    let on = Callback::new(move |a: Act| {
        let msg = match a {
            Act::Add { subject, fact, project } => M::MemoryAdd {
                subject,
                fact,
                project: if project { open.get_untracked() } else { None },
            },
            Act::Edit { id, fact } => M::MemoryEdit { id, fact },
            Act::Pin { id, pinned } => M::MemoryPin { id, pinned },
            Act::Forget { id } => M::MemoryForget { id },
            Act::Restore { row } => M::MemoryAdd { subject: s(&row, "subject"), fact: s(&row, "fact"), project: None },
        };
        spawn_local(async move {
            if let Err(e) = ask(msg).await {
                problem.set(Some(e));
            }
            load();
        });
    });
    let name = open.get_untracked().unwrap_or_else(|| "This project".into());
    view! {
        {move || problem.get().map(|e| view! { <p class="mem-none" role="alert">{e}</p> })}
        <MemoryPage rows=Signal::derive(move || rows.get()) on=on project=name/>
    }
}
