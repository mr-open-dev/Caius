//! Shows the handoff at work: a sample run fills the context of a model, the watch from
//! `caius-handoff` decides when it is time, and the ledger writes the file.
use crate::{icons::Icon, web};
use caius_handoff::{Change, Event, Ledger, Limit, Place, Signal as Say, Watch};
use leptos::prelude::*;

const WINDOW: f64 = 200_000.0;

struct Step {
    what: &'static str,
    detail: &'static str,
    tokens: f64,
    event: Event,
}

fn steps() -> Vec<Step> {
    let s = |what, detail, tokens, event| Step { what, detail, tokens, event };
    let file = |path: &str, change| Event::File { path: path.into(), change };
    let run = |line: &str, exit, summary: &str| Event::Command {
        line: line.into(),
        exit: Some(exit),
        summary: summary.into(),
    };
    vec![
        s("You", "Let the phone app keep messages while it is offline and send them later.", 9_000.0, Event::User { text: "Let the phone app keep messages while it is offline and send them later.".into() }),
        s("Plan", "4 steps", 6_000.0, Event::Plan { steps: vec!["Store unsent messages in the local database".into(), "Send them when the connection is back".into(), "Show unsent messages in the chat".into(), "Test losing the connection halfway".into()] }),
        s("Read", "rust-android/src/store.rs", 21_000.0, Event::Assistant { text: "The store already has a table for chats, so the queue can live beside it.".into() }),
        s("Decided", "One table in SQLite, not a file per message", 4_000.0, Event::Decision { choice: "Keep the queue in a table called outbox".into(), reason: "It is saved together with the chat, so a crash cannot lose one and keep the other".into(), rejected: Some("one file per message".into()) }),
        s("Added", "rust-android/src/outbox.rs", 17_000.0, file("rust-android/src/outbox.rs", Change::Added)),
        s("Edited", "rust-android/src/store.rs", 14_000.0, file("rust-android/src/store.rs", Change::Edited)),
        s("Ran", "cargo test -p caius-android outbox", 12_000.0, run("cargo test -p caius-android outbox", 0, "6 passed")),
        s("Done", "Store unsent messages in the local database", 3_000.0, Event::StepDone { index: 0 }),
        s("Edited", "rust-android/src/net.rs", 24_000.0, file("rust-android/src/net.rs", Change::Edited)),
        s("Ran", "cargo test -p caius-android", 26_000.0, run("cargo test -p caius-android", 101, "resend_keeps_order FAILED: message 3 arrived before message 2")),
        s("Tried", "Waiting for each answer before the next message", 15_000.0, Event::Failed { what: "Waiting for each answer before sending the next message".into(), error: "keeps the order, but 40 messages take 12 seconds".into() }),
        s("Read", "rust/crates/caius-remote/src/lib.rs", 27_000.0, Event::Assistant { text: "The remote side can sort by a sequence number. I will add seq to the outbox table and to the message.".into() }),
        s("Edited", "rust-android/src/outbox.rs", 25_000.0, file("rust-android/src/outbox.rs", Change::Edited)),
        s("Edited", "rust/crates/caius-protocol/src/lib.rs", 22_000.0, file("rust/crates/caius-protocol/src/lib.rs", Change::Edited)),
    ]
}

#[derive(Clone, Default)]
struct Run {
    at: usize,
    used: f64,
    watch: Watch,
    ledger: Ledger,
    say: Option<Say>,
    file: Option<String>,
}

fn place() -> Place {
    Place { when: "just now".into(), project: "caius".into(), branch: Some("offline-queue".into()), commit: Some("6d88247".into()), session: "sample".into(), model: "the first AI".into(), map: Some("- Open first: `rust-android/src/outbox.rs`, then `rust-android/src/net.rs`\n- Map of the project: `.caius/map.md`".into()) }
}

fn finish(r: &mut Run, why: &str) {
    r.file = Some(r.ledger.document(&place(), why));
}

fn advance(r: &mut Run) {
    let all = steps();
    let Some(s) = all.get(r.at).filter(|_| r.file.is_none()) else { return };
    r.ledger.note(s.event.clone());
    r.used += s.tokens;
    r.at += 1;
    let say = r.watch.observe(Limit::Context, r.used, WINDOW);
    if let Say::Write { why, .. } = &say {
        finish(r, &why.clone());
    }
    r.say = Some(say);
}

#[component]
pub fn HandoffPage() -> impl IntoView {
    let run = RwSignal::new(Run::default());
    let playing = RwSignal::new(false);
    let copied = RwSignal::new(false);
    // Start a few steps in, so there is something to look at.
    run.update(|r| (0..5).for_each(|_| advance(r)));
    let handle = set_interval_with_handle(
        move || {
            if playing.get_untracked() {
                run.update(advance);
                if run.with_untracked(|r| r.file.is_some()) {
                    playing.set(false);
                }
            }
        },
        std::time::Duration::from_millis(900),
    );
    on_cleanup(move || {
        if let Ok(h) = handle {
            h.clear();
        }
    });
    let done = Signal::derive(move || run.with(|r| r.file.is_some()));
    let share = move || run.with(|r| r.used / WINDOW * 100.0);
    let left = move || {
        run.with(|r| match (&r.file, r.watch.fullest().and_then(|f| f.2)) {
            (Some(_), _) => "The file is written and the run has stopped.".to_string(),
            (_, Some(n)) => format!("About {} more steps like the last ones fit.", n.floor()),
            _ => String::new(),
        })
    };
    view! {
        <div class="split">
            <section class="run">
                <header class="head"><h1>"Handoff"</h1><p class="soft">"Before a limit ends the run, Caius writes HANDOFF.md for the next AI. This is a sample run on the real code."</p></header>
                <div class="meter" class:full=done>
                    <div class="meter-line"><b class="num">{move || format!("{:.0}%", share())}</b><span class="soft num">{move || format!("{:.0}k of 200k tokens used", run.with(|r| r.used) / 1000.0)}</span></div>
                    <div class="track" role="progressbar" aria-label="Context used" aria-valuenow=move || share().round().to_string()><div style:width=move || format!("{:.1}%", share())></div><i style="left:75%"></i><i style="left:90%"></i></div>
                    <p class="soft">{left}</p>
                </div>
                <div class="row">
                    <button class="btn go" disabled=done on:click=move |_| playing.update(|p| *p = !*p)>{move || if playing.get() { view! { <Icon name="pause"/> }.into_any() } else { view! { <Icon name="play"/> }.into_any() }}{move || if playing.get() { "Pause" } else { "Let it run" }}</button>
                    <button class="btn" disabled=done on:click=move |_| run.update(|r| {
                        // A provider that has had enough answers no more questions, so no model can write this file.
                        if let Say::Write { why, .. } = r.watch.refused("rate_limited", "You have reached your usage limit", Some(7200)) { finish(r, &why); }
                    })>"Use up the plan"</button>
                    <button class="btn quiet" on:click=move |_| { playing.set(false); run.set(Run::default()); run.update(advance); }>"Start over"</button>
                </div>
                <ol class="steps">{move || {
                    let r = run.get();
                    let n = r.at;
                    steps().into_iter().take(n).enumerate().rev().map(|(i, s)| view! { <li class:new=i + 1 == n><b>{s.what}</b><span>{s.detail}</span><small class="num">{format!("+{:.0}k", s.tokens / 1000.0)}</small></li> }).collect_view()
                }}</ol>
            </section>
            <section class="paper">
                {move || match run.with(|r| r.file.clone()) {
                    Some(t) => { let c = t.clone(); view! {
                        <header class="paper-head"><h2>"HANDOFF.md"</h2><span class="soft">"written without asking a model"</span><button class="btn" on:click=move |_| { web::copy(&c); copied.set(true); }><Icon name="copy"/>{move || if copied.get() { "Copied" } else { "Copy" }}</button></header>
                        <pre class="doc">{t.lines().filter(|l| !l.starts_with("<!--")).collect::<Vec<_>>().join("\n")}</pre>
                    }.into_any() }
                    None => view! { <div class="paper-none"><h2>"HANDOFF.md is not written yet"</h2><p class="soft">"Let it run, or use up the plan to see what happens when the provider stops answering."</p></div> }.into_any(),
                }}
            </section>
        </div>
    }
}
