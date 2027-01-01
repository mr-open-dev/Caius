//! Writes HANDOFF.md when a limit ends a run. The facts come from the stored messages, not from a
//! model, because the model may be exactly what ran out.
use crate::run::Run;
use crate::*;
use caius_handoff::{Change, Event, Ledger, Place, Signal, Watch};
use std::collections::HashMap;

/// What happened in a session, read back from its messages.
fn ledger(msgs: &[Message], plan: Option<&Plan>, evidence: &[EvidenceItem]) -> Ledger {
    let mut l = Ledger::default();
    let mut calls: HashMap<&str, (&str, &Value)> = HashMap::new();
    for m in msgs {
        match m.role {
            Role::User => l.note(Event::User { text: m.text() }),
            Role::Assistant => l.note(Event::Assistant { text: m.text() }),
            _ => {}
        }
        for b in &m.blocks {
            match b {
                Block::ToolUse { id, name, input } => {
                    calls.insert(id, (name, input));
                }
                Block::ToolResult { id, content, is_error } => {
                    let Some((name, input)) = calls.remove(id.as_str()) else { continue };
                    let arg = |k: &str| input[k].as_str().unwrap_or("").to_string();
                    let first = content.lines().find(|l| !l.trim().is_empty()).unwrap_or("").to_string();
                    match (name, is_error) {
                        ("write_file", false) => l.note(Event::File { path: arg("path"), change: Change::Added }),
                        ("edit_file", false) => l.note(Event::File { path: arg("path"), change: Change::Edited }),
                        ("run_command", _) => {
                            let line = arg("command");
                            let seen = evidence.iter().rev().find(|e| e.command == line);
                            let exit = seen.and_then(|e| e.exit_code).or((!is_error).then_some(0));
                            l.note(Event::Command { line, exit, summary: seen.map_or(first, |e| e.summary.clone()) });
                        }
                        (_, true) => l.note(Event::Failed {
                            what: format!("{name} {}", arg("path")).trim().into(),
                            error: first,
                        }),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(p) = plan {
        l.note(Event::Plan { steps: p.steps.clone() });
    }
    l
}

/// Why this error means that nobody will answer for a while, or nothing if a retry is enough.
pub(crate) fn hard_stop(e: &ProviderError) -> Option<String> {
    let (message, wait) = match e {
        ProviderError::RateLimited { retry_after, message } => (message.clone(), *retry_after),
        e => (e.to_string(), None),
    };
    match Watch::default().refused(e.code(), &message, wait) {
        Signal::Write { why, .. } => Some(why),
        _ => None,
    }
}

impl Run {
    pub(crate) fn auto_handoff(&self, why: &str, evidence: &[EvidenceItem]) -> Result<PathBuf> {
        let root = &self.live.ctx.root;
        let l = ledger(&self.engine.store.messages(&self.session.id)?, lock(&self.plan).as_ref(), evidence);
        let now = jiff::ZonedDateTime::now();
        let head = std::fs::read_to_string(root.join(".git/HEAD")).unwrap_or_default();
        let place = Place {
            when: now.strftime("%Y-%m-%d %H:%M").to_string(),
            project: root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            branch: head.trim().strip_prefix("ref: refs/heads/").map(Into::into),
            commit: None,
            session: self.session.id.clone(),
            model: self.session.model.clone().unwrap_or_else(|| self.cfg.model.model.clone()),
            map: Some("- Map of the project: `.caius/map.md`".into()),
        };
        let name = place.project.clone();
        let map = lock(&self.live.mapper).update(&name, &caius_map::read_folder(root));
        caius_map::write_files(root, &map, 4000).map_err(StoreError::from)?;
        let doc = l.document(&place, why);
        Ok(caius_handoff::save(root, &doc, &self.session.id, &now.strftime("%Y%m%d-%H%M%S").to_string())
            .map_err(StoreError::from)?)
    }
}
