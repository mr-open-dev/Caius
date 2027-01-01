//! Writes `HANDOFF.md` on its own when a run is about to hit a limit, so that the next AI, of any
//! maker, can go on where this one stopped.
//!
//! Caius already has `/handoff`, which asks the model for a summary. That cannot work when the model
//! is what ran out: a used-up plan answers nothing, and a full window has no room for the question.
//! So this crate keeps a ledger of what really happened, taken from the events of the run, and writes
//! the file from that. No model call is needed. When there is still room, a summary by the model can be
//! added with [`Ledger::add_summary`].
//!
//! [`Watch`] says when. [`Ledger`] knows what. [`save`] writes the file.
#![forbid(unsafe_code)]

mod secrets;
mod watch;

pub use secrets::hide;
pub use watch::{Limit, Rules, Signal, Watch};

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

pub const FILE: &str = "HANDOFF.md";
/// First line of a file that this crate wrote. A handoff written by hand does not have it.
const MARK: &str = "<!-- written by caius-handoff";

/// What happens in a run, in the words of the engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    User { text: String },
    Assistant { text: String },
    Plan { steps: Vec<String> },
    StepDone { index: usize },
    File { path: String, change: Change },
    Command { line: String, exit: Option<i32>, summary: String },
    Decision { choice: String, reason: String, rejected: Option<String> },
    Failed { what: String, error: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Added,
    Edited,
    Deleted,
}

#[derive(Debug, Clone, Serialize)]
struct Ran {
    line: String,
    exit: Option<i32>,
    summary: String,
    /// Number of file changes before this command. Later changes make the result old.
    at: u32,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Ledger {
    asked: Vec<String>,
    said: String,
    plan: Vec<(String, bool)>,
    files: BTreeMap<String, (Option<Change>, u32)>,
    changes: u32,
    ran: Vec<Ran>,
    decided: Vec<(String, String, Option<String>)>,
    failed: Vec<(String, String, u32)>,
    summary: Option<String>,
}

/// What the engine knows about the place the work happens in. Everything is optional.
#[derive(Debug, Clone, Default)]
pub struct Place {
    /// Date and time, as text for people.
    pub when: String,
    pub project: String,
    pub branch: Option<String>,
    pub commit: Option<String>,
    /// Session id, so that a file from the same session is replaced instead of kept.
    pub session: String,
    /// Model that did the work.
    pub model: String,
    /// Lines from the project map: which file to open first.
    pub map: Option<String>,
}

fn clip(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.len() <= max { s.to_string() } else { format!("{}...", s[..s.floor_char_boundary(max)].trim_end()) }
}

fn one_line(s: &str, max: usize) -> String {
    clip(&s.split_whitespace().collect::<Vec<_>>().join(" "), max)
}

fn is_check(line: &str) -> bool {
    ["test", "build", "check", "clippy", "lint", "tsc", "pytest", "vitest", "jest", "fmt", "typecheck", "verify"]
        .iter()
        .any(|w| line.contains(w))
}

impl Ledger {
    pub fn note(&mut self, e: Event) {
        match e {
            Event::User { text } if !text.trim().is_empty() => self.asked.push(text),
            Event::Assistant { text } if !text.trim().is_empty() => self.said = text,
            Event::User { .. } | Event::Assistant { .. } => {}
            Event::Plan { steps } => {
                let done: Vec<String> = self.plan.iter().filter(|p| p.1).map(|p| p.0.clone()).collect();
                self.plan = steps.into_iter().map(|s| (s.clone(), done.contains(&s))).collect();
            }
            Event::StepDone { index } => {
                if let Some(p) = self.plan.get_mut(index) {
                    p.1 = true;
                }
            }
            Event::File { path, change } => {
                self.changes += 1;
                let e = self.files.entry(path).or_insert((None, 0));
                // A file made in this run stays "added", however often it is edited.
                e.0 = Some(match (e.0, change) {
                    (Some(Change::Added), Change::Edited) => Change::Added,
                    _ => change,
                });
                e.1 += 1;
            }
            Event::Command { line, exit, summary } => {
                // Only the last result of a command counts.
                self.ran.retain(|r| r.line != line);
                if exit == Some(0) {
                    self.failed.retain(|f| f.0 != line);
                }
                self.ran.push(Ran { line, exit, summary, at: self.changes });
            }
            Event::Decision { choice, reason, rejected } => self.decided.push((choice, reason, rejected)),
            Event::Failed { what, error } => match self.failed.iter_mut().find(|f| f.0 == what && f.1 == error) {
                Some(f) => f.2 += 1,
                None => self.failed.push((what, error, 1)),
            },
        }
    }

    /// Words of the model, used as an addition to the facts, never instead of them.
    pub fn add_summary(&mut self, text: impl Into<String>) {
        self.summary = Some(text.into());
    }

    pub fn is_empty(&self) -> bool {
        self.asked.is_empty() && self.files.is_empty() && self.ran.is_empty()
    }

    fn next_steps(&self) -> Vec<String> {
        let mut out = vec![];
        if let Some(r) = self.ran.iter().rev().find(|r| r.exit.is_some_and(|c| c != 0)) {
            out.push(format!(
                "Fix what makes `{}` fail (exit {}): {}",
                one_line(&r.line, 120),
                r.exit.unwrap_or(1),
                one_line(&r.summary, 200)
            ));
        }
        out.extend(self.plan.iter().filter(|p| !p.1).map(|p| one_line(&p.0, 240)));
        match self.ran.iter().rev().find(|r| is_check(&r.line)) {
            Some(r) if r.at < self.changes => {
                out.push(format!("Run `{}` again: files changed after its last run.", one_line(&r.line, 120)))
            }
            None if self.changes > 0 => {
                out.push("Run the tests or the build: nothing has been checked since the files changed.".into())
            }
            _ => {}
        }
        if self.plan.is_empty() && self.ran.iter().all(|r| r.exit == Some(0)) {
            // Without a plan nobody wrote down what is left, and it would be wrong to call it done.
            out.insert(
                0,
                "Go on with the latest request. No plan was recorded, so compare it with the files first.".into(),
            );
        }
        if out.is_empty() {
            out.push("Ask the user what comes next. Everything that was planned is done.".into());
        }
        out
    }

    /// The document. `why` says which limit ended the run.
    pub fn document(&self, place: &Place, why: &str) -> String {
        let mut o = format!(
            "{MARK} session={} -->\n# Handoff: {}\n\n",
            place.session,
            if place.project.is_empty() { "project" } else { &place.project }
        );
        let mut head = vec![];
        if !place.when.is_empty() {
            head.push(format!("Written {}", place.when));
        }
        if !place.model.is_empty() {
            head.push(format!("by {}", place.model));
        }
        o.push_str(&format!(
            "{}. {}\n",
            if head.is_empty() { "Written automatically".into() } else { head.join(" ") },
            why.trim()
        ));
        o.push_str("\nYou are the next AI on this work. Read this file, open the files under \"Where to look\", then go on with \"Next steps\". The facts below were recorded while the work happened; they are not a summary by a model.\n");

        o.push_str("\n## 1. Goal\n\n");
        match self.asked.as_slice() {
            [] => o.push_str("Not recorded.\n"),
            [only] => o.push_str(&format!("{}\n", quote(only, 2500))),
            [first, .., last] => {
                o.push_str(&format!(
                    "First request, word for word:\n\n{}\n\nLatest request, word for word:\n\n{}\n",
                    quote(first, 2000),
                    quote(last, 2000)
                ));
                if self.asked.len() > 2 {
                    o.push_str("\nIn between:\n");
                    for a in self.asked[1..self.asked.len() - 1].iter().rev().take(6).rev() {
                        o.push_str(&format!("- {}\n", one_line(a, 200)));
                    }
                }
            }
        }

        o.push_str("\n## 2. Done and verified (with commands)\n\n");
        let done: Vec<&(String, bool)> = self.plan.iter().filter(|p| p.1).collect();
        done.iter().for_each(|p| o.push_str(&format!("- [x] {}\n", one_line(&p.0, 240))));
        let good: Vec<&Ran> = self.ran.iter().filter(|r| r.exit == Some(0) && is_check(&r.line)).collect();
        for r in &good {
            let old = if r.at < self.changes { ". **Old:** files changed after this run" } else { "" };
            o.push_str(&format!("- `{}` passed: {}{old}\n", one_line(&r.line, 160), one_line(&r.summary, 160)));
        }
        if good.is_empty() {
            o.push_str("- Nothing was verified by a command.\n");
        }

        o.push_str("\n## 3. In progress\n\n");
        let open: Vec<&(String, bool)> = self.plan.iter().filter(|p| !p.1).collect();
        if let Some(p) = open.first() {
            o.push_str(&format!("Working on: {}\n\n", one_line(&p.0, 300)));
        }
        if self.files.is_empty() {
            o.push_str("No files were changed.\n");
        } else {
            o.push_str("Files changed in this session:\n");
            for (path, (change, times)) in self.files.iter().take(60) {
                let word = match change {
                    Some(Change::Added) => "added",
                    Some(Change::Deleted) => "deleted",
                    _ => "edited",
                };
                o.push_str(&format!(
                    "- `{path}` ({word}{})\n",
                    if *times > 1 { format!(", {times} times") } else { String::new() }
                ));
            }
            if self.files.len() > 60 {
                o.push_str(&format!("- and {} more\n", self.files.len() - 60));
            }
        }
        if !self.said.is_empty() {
            o.push_str(&format!("\nLast words of the previous AI (unchecked):\n\n{}\n", quote(&self.said, 1200)));
        }

        o.push_str("\n## 4. Decisions made, and options rejected\n\n");
        if self.decided.is_empty() {
            o.push_str("None recorded.\n");
        }
        for (choice, reason, no) in &self.decided {
            let no = no.as_ref().map(|r| format!(" Rejected: {}.", one_line(r, 200))).unwrap_or_default();
            o.push_str(&format!("- {}: {}.{no}\n", one_line(choice, 200), one_line(reason, 300).trim_end_matches('.')));
        }

        o.push_str("\n## 5. Problems and what was already tried\n\n");
        let bad: Vec<&Ran> = self.ran.iter().filter(|r| r.exit != Some(0)).collect();
        if bad.is_empty() && self.failed.is_empty() {
            o.push_str("None recorded.\n");
        }
        for r in bad.iter().rev().take(8).rev() {
            let code = r.exit.map_or("did not finish".into(), |c| format!("exit {c}"));
            o.push_str(&format!("- `{}` failed ({code}): {}\n", one_line(&r.line, 160), one_line(&r.summary, 300)));
        }
        for (what, error, n) in self.failed.iter().rev().take(8).rev() {
            let n = if *n > 1 { format!(" ({n} times)") } else { String::new() };
            o.push_str(&format!("- {}{n}: {}\n", one_line(what, 160), one_line(error, 300)));
        }

        o.push_str("\n## 6. Next steps\n\n");
        for (i, s) in self.next_steps().iter().take(6).enumerate() {
            o.push_str(&format!("{}. {s}\n", i + 1));
        }

        if place.branch.is_some() || place.commit.is_some() || place.map.is_some() {
            o.push_str("\n## Where to look\n\n");
            if let Some(b) = &place.branch {
                o.push_str(&format!(
                    "- Git branch `{b}`{}\n",
                    place.commit.as_ref().map(|c| format!(", last commit `{c}`")).unwrap_or_default()
                ));
            }
            if let Some(m) = &place.map {
                o.push_str(m.trim_end());
                o.push('\n');
            }
        }
        if let Some(s) = &self.summary {
            o.push_str(&format!("\n## Notes by the previous AI\n\n{}\n", clip(s, 6000)));
        }
        hide(&o)
    }
}

fn quote(s: &str, max: usize) -> String {
    clip(s, max).lines().map(|l| format!("> {l}\n")).collect::<String>().trim_end().to_string()
}

/// Writes the file. A handoff of another session, or one written by hand, is kept beside it as
/// `HANDOFF.<stamp>.md`. The file is swapped in as a whole, so a crash never leaves half of it.
pub fn save(root: &Path, document: &str, session: &str, stamp: &str) -> io::Result<PathBuf> {
    let file = root.join(FILE);
    if let Ok(old) = std::fs::read_to_string(&file) {
        let ours =
            old.starts_with(MARK) && old.lines().next().is_some_and(|l| l.contains(&format!("session={session} ")));
        if !ours {
            std::fs::rename(&file, root.join(format!("HANDOFF.{stamp}.md")))?;
        }
    }
    let tmp = root.join(".HANDOFF.md.new");
    std::fs::write(&tmp, document)?;
    std::fs::rename(&tmp, &file)?;
    Ok(file)
}

/// First message for the next AI, when a project has a handoff.
pub fn resume(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join(FILE)).ok()?;
    Some(format!(
        "Another AI worked on this project and stopped at a limit. Its handoff is below. Check what it says against the files before you rely on it, then go on with \"Next steps\".\n\n{}",
        clip(&text, 24_000)
    ))
}

/// Line for AGENTS.md or CLAUDE.md, so that tools other than Caius find the handoff too.
pub const POINTER: &str = "If HANDOFF.md exists, read it before anything else: another AI stopped there. If .caius/map.md exists, use it to find files instead of searching.";

#[cfg(test)]
mod tests;
