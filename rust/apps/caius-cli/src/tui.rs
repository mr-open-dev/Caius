//! Interactive terminal view.
use crate::print::{clean, usage};
use anyhow::Result;
use caius_client::{Client, Events};
use caius_protocol::{ClientMsg as M, Decision, ServerEvent as E, ServerMsg, ToolStatus};
use caius_types::{ApprovalView, Block, ChecklistItem, Level, Plan, Risk};
use crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
use futures::StreamExt;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block as Frame_, Borders, Clear, Paragraph};
use serde_json::Value;
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthChar;

const CONNECT: &str = "Connect a model. Run this in another terminal, then type caius stop here:\n\
  caius provider add local --kind ollama --url http://127.0.0.1:11434 --model MODEL\n\
  caius provider add claude --kind anthropic --url https://api.anthropic.com --model MODEL --key-env ANTHROPIC_API_KEY\n\
A key is never typed into a file: export the variable first (for example export ANTHROPIC_API_KEY=...).";

/// Commands that run the same subcommand of `caius`, so the terminal view accepts what the README lists.
const CLI_COMMANDS: &[&str] = &[
    "/provider",
    "/mcp",
    "/skill",
    "/doctor",
    "/stop",
    "/device",
    "/remote",
    "/project",
    "/routine",
    "/session",
    "/artifact",
    "/export",
    "/decision",
];

/// Runs `caius` with these arguments and returns what it printed. No shell, and no input, so it cannot wait for a prompt.
async fn run_cli(args: Vec<String>) -> String {
    let out = tokio::task::spawn_blocking(move || {
        let exe = std::env::current_exe()?;
        std::process::Command::new(exe).args(&args).stdin(std::process::Stdio::null()).output()
    })
    .await;
    match out {
        Ok(Ok(o)) => {
            let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            let t = clean(text.trim());
            if t.is_empty() { "Done.".into() } else { t }
        }
        Ok(Err(e)) => format!("Could not run caius: {e}"),
        Err(e) => format!("Could not run caius: {e}"),
    }
}

const HELP: &str = "\
/plan TEXT    investigate and plan, change nothing
/attach FILE  add an image or text file     /edit TEXT    replace your last message in a new branch
/diff         show what changed            /undo [FILE]  put files back
/model P M    provider and model           /mode         new session, chat or code
/connect      how to add a model
/provider, /mcp, /skill, /doctor, /stop, /device, /remote, /project, /routine, /session, /artifact, /export, /decision
                same as the caius command, e.g. /mcp add --url URL
/level L      ask, auto or full            /permissions  show level and rules
/trust        trust this folder            /fork         branch this session
/bg           leave it running, start new  /sessions     list sessions
/open ID      open a session               /memory       what Caius remembers
/compact      summarise older messages     /handoff      write HANDOFF.md, start fresh
/usage        tokens and cost              /quit
Enter send · Alt+Enter new line · Esc stop the run · PgUp/PgDn scroll · Ctrl+O show tool output";

enum Item {
    User(String),
    Said(String),
    Tool { call: String, name: String, summary: String, status: Option<ToolStatus>, out: String },
    Note(String),
    Bad(String),
    Report(String),
}

enum Card {
    Approval { a: Box<ApprovalView>, note: Option<String> },
    Plan { run: String, plan: Plan, edits: Option<String> },
    Question { id: String, text: String, options: Vec<String> },
}

struct App {
    c: Client,
    session: String,
    title: String,
    mode: String,
    cwd: String,
    level: Level,
    link: &'static str,
    items: Vec<Item>,
    /// The flame above the logo on the empty screen.
    fire: crate::fire::Fire,
    /// Whether the flame moves. It stays still when NO_COLOR is set.
    flame: bool,
    card: Option<Card>,
    /// Keys are ignored for a moment, so typing cannot answer a card that just appeared.
    card_since: Instant,
    typed: String,
    input: String,
    cursor: usize,
    /// Lines scrolled up from the bottom.
    up: usize,
    running: bool,
    started: Instant,
    checklist: Vec<ChecklistItem>,
    meter: Option<(u32, u32)>,
    tokens: (u64, u64),
    show_output: bool,
    seq: i64,
    /// Attachments for the next message.
    pending: Vec<Block>,
    /// Other sessions at work.
    others: usize,
    quit: bool,
}

/// Wrap by display width.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut out = vec![];
    for l in text.split('\n') {
        let (mut cur, mut w, mut space) = (String::new(), 0, None);
        for ch in l.replace('\t', "    ").chars() {
            let cw = ch.width().unwrap_or(0);
            if w + cw > width {
                // Break at the last space when there is one.
                let rest = match space.take() {
                    Some(i) => cur.split_off(i),
                    None => String::new(),
                };
                out.push(std::mem::replace(&mut cur, rest.trim_start().to_string()));
                w = cur.chars().filter_map(|c| c.width()).sum();
            }
            if ch == ' ' && !cur.trim().is_empty() {
                space = Some(cur.len());
            }
            cur.push(ch);
            w += cw;
        }
        out.push(cur);
    }
    out
}

fn risk_color(r: Risk) -> Color {
    match r {
        Risk::Destructive | Risk::Secret => Color::Red,
        Risk::Outbound | Risk::Execute => Color::Yellow,
        _ => Color::Cyan,
    }
}

impl App {
    fn note(&mut self, s: impl Into<String>) {
        self.items.push(Item::Note(clean(&s.into())));
    }
    fn bad(&mut self, s: impl std::fmt::Display) {
        self.items.push(Item::Bad(clean(&format!("{s:#}"))));
    }
    fn show_card(&mut self, c: Card) {
        self.card = Some(c);
        self.card_since = Instant::now();
        self.typed.clear();
        self.up = 0;
    }

    async fn open(&mut self, s: &Value) -> Result<()> {
        let id = s["id"].as_str().unwrap_or("").to_string();
        let full = self.c.ask(M::GetSession { session: id.clone() }).await?;
        self.session = id.clone();
        self.title = clean(s["title"].as_str().unwrap_or(""));
        self.mode = s["mode"].as_str().unwrap_or("chat").into();
        self.cwd = clean(s["cwd"].as_str().unwrap_or(""));
        self.level = serde_json::from_value(full["level"].clone()).unwrap_or_default();
        self.items.clear();
        self.checklist.clear();
        (self.card, self.running, self.seq, self.meter, self.tokens, self.up) = (None, false, 0, None, (0, 0), 0);
        // Replaying events rebuilds the view, including a card that still waits for an answer.
        self.c.ask(M::Subscribe { session: id, since_seq: 0 }).await?;
        Ok(())
    }

    fn event(&mut self, e: E) {
        match e {
            E::UserMessage { text } => {
                let (files, said) = caius_types::split_attachments(&text);
                let text = files.iter().map(|f| format!("[{f}]")).chain([said]).collect::<Vec<_>>().join(" ");
                if self.title.is_empty() {
                    self.title = clean(text.lines().next().unwrap_or(""));
                }
                self.items.push(Item::User(clean(&text)));
            }
            E::RunStarted { .. } => (self.running, self.started) = (true, Instant::now()),
            E::TextDelta { text, .. } => {
                let t = clean(&text);
                if let Some(Item::Said(s)) = self.items.last_mut() {
                    s.push_str(&t)
                } else {
                    self.items.push(Item::Said(t))
                }
            }
            E::ToolStarted { call, name, summary, .. } => {
                self.items.push(Item::Tool { call, name, summary: clean(&summary), status: None, out: String::new() })
            }
            E::ToolOutput { call, chunk, .. } => {
                if let Some(Item::Tool { out, .. }) =
                    self.items.iter_mut().rev().find(|i| matches!(i, Item::Tool { call: c, .. } if *c == call))
                {
                    out.push_str(&clean(&chunk));
                    let cut = out.ceil_char_boundary(out.len().saturating_sub(20_000));
                    out.drain(..cut);
                }
            }
            E::ToolFinished { call, status, preview, .. } => {
                if let Some(Item::Tool { out, status: s, .. }) =
                    self.items.iter_mut().rev().find(|i| matches!(i, Item::Tool { call: c, .. } if *c == call))
                {
                    *s = Some(status);
                    if out.is_empty() || status != ToolStatus::Ok {
                        *out = clean(&preview);
                    }
                }
            }
            E::ApprovalNeeded { approval } => self.show_card(Card::Approval { a: Box::new(approval), note: None }),
            E::ApprovalResolved { approval, decision, by } => {
                if matches!(&self.card, Some(Card::Approval { a, .. }) if a.id == approval) {
                    self.card = None;
                }
                self.note(format!("{} by {by}", if decision == Decision::Reject { "Rejected" } else { "Approved" }));
            }
            E::PlanProposed { run, plan } => {
                self.items.push(Item::Report(plan_text(&plan)));
                self.show_card(Card::Plan { run, plan, edits: None });
            }
            E::PlanResolved { .. } => self.card = None,
            E::QuestionAsked { question, text, options } => self.show_card(Card::Question {
                id: question,
                text: clean(&text),
                options: options.iter().map(|o| clean(o)).collect(),
            }),
            E::QuestionAnswered { answer, .. } => {
                self.card = None;
                self.note(format!("You answered: {answer}"));
            }
            E::Checklist { items, .. } => self.checklist = items,
            E::MemorySaved { id, subject, fact } => self.note(format!(
                "Memory saved: {subject}: {fact}  (undo: caius memory forget {})",
                &id[..8.min(id.len())]
            )),
            E::MemoryUsed { facts, .. } => self.note(format!("Used {} memories: {}", facts.len(), facts.join(" · "))),
            E::ContextMeter { used, available, .. } => self.meter = Some((used, available)),
            E::ArtifactCreated { name, version, .. } => self.note(format!("Artifact saved: {name}, version {version}")),
            E::UsageUpdated { usage: u, .. } => {
                self.tokens.0 += u.input_tokens + u.cache_read + u.cache_write;
                self.tokens.1 += u.output_tokens;
            }
            E::Notice { text } => self.note(text),
            E::Error { message, .. } => self.bad(message),
            E::RunFinished { detail, .. } => {
                (self.running, self.card) = (false, None);
                self.checklist.clear();
                if !detail.is_empty() && !matches!(self.items.last(), Some(Item::Bad(b)) if *b == detail) {
                    self.items.push(Item::Report(clean(&detail)));
                }
            }
            E::StateChanged { .. } | E::ThinkingDelta { .. } | E::Evidence { .. } | E::Checkpoint { .. } => {}
        }
    }

    async fn ask(&mut self, m: M) -> Option<Value> {
        match self.c.ask(m).await {
            Ok(v) => Some(v),
            Err(e) => {
                self.bad(e);
                None
            }
        }
    }

    async fn say(&mut self, text: String, plan_only: bool) {
        let mut content = self.pending.clone();
        content.push(Block::Text { text: text.clone() });
        let m =
            M::SendMessage { session: self.session.clone(), content, plan_only, non_interactive: false, no_web: false };
        let r = self.ask(m).await;
        if r.is_some() {
            self.pending.clear();
        }
        match r {
            Some(v) if v["started"] == false => self.note("Queued; Caius reads it at the next step."),
            Some(_) => {}
            // Never lose what the user wrote (UI-14).
            None => (self.input, self.cursor) = (text.clone(), text.len()),
        }
    }

    async fn submit(&mut self) {
        let text = std::mem::take(&mut self.input);
        self.cursor = 0;
        self.up = 0;
        let t = text.trim();
        if t.is_empty() {
            return;
        }
        if !t.starts_with('/') {
            return self.say(t.into(), false).await;
        }
        let (cmd, arg) = t.split_once(' ').map_or((t, ""), |(c, a)| (c, a.trim()));
        let session = self.session.clone();
        match cmd {
            "/help" => self.items.push(Item::Report(HELP.into())),
            "/quit" | "/exit" => self.quit = true,
            "/plan" if !arg.is_empty() => self.say(arg.into(), true).await,
            "/plan" => self.note("Write what to plan after /plan."),
            "/attach" => match attachment(arg) {
                Ok(b) => {
                    self.pending.push(b);
                    self.note(format!("Attached {arg} to your next message."));
                }
                Err(e) => self.bad(e),
            },
            "/edit" if arg.is_empty() => self.note("Write the new version of your last message after /edit."),
            "/edit" => {
                let Some(v) = self.ask(M::GetSession { session: session.clone() }).await else { return };
                let ms = v["messages"].as_array().cloned().unwrap_or_default();
                let mine = ms.iter().rposition(|m| m["role"] == "user" && m["blocks"].as_array().is_some_and(|b| b.iter().any(|b| b["kind"] == "text")));
                // Branch just before that message; the old version stays in its own session.
                let new = match mine {
                    None => return self.note("There is no message to edit yet."),
                    Some(0) => self.ask(M::CreateSession { project: v["session"]["project_id"].as_str().map(Into::into), mode: if self.mode == "code" { caius_types::Mode::Code } else { caius_types::Mode::Chat }, cwd: (!self.cwd.is_empty()).then(|| self.cwd.clone()), incognito: v["session"]["incognito"] == true }).await,
                    Some(i) => self.ask(M::Fork { session, at_message: ms[i - 1]["id"].as_str().map(Into::into), worktree: false }).await,
                };
                if let Some(s) = new {
                    self.reopen(&s).await;
                    self.say(arg.into(), false).await;
                }
            }
            "/diff" => {
                if let Some(v) = self.ask(M::Diff { session }).await {
                    let d = clean(v["diff"].as_str().unwrap_or(""));
                    self.items.push(Item::Report(if d.is_empty() { "No changes in the latest checkpoint.".into() } else { d }));
                }
            }
            "/undo" => {
                let (arg, force) = arg.strip_suffix("--force").map_or((arg, false), |a| (a.trim(), true));
                if let Some(cp) = self.ask(M::Checkpoints { session }).await {
                    let Some(id) = cp[0]["id"].as_str() else { return self.note("There is nothing to undo in this session.") };
                    let paths = (!arg.is_empty()).then(|| vec![arg.to_string()]);
                    if let Some(v) = self.ask(M::Revert { checkpoint: id.into(), paths, force }).await {
                        let list = |k: &str| v[k].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
                        if v["needs_force"].is_array() {
                            self.bad(format!("Not undone. {} Files: {}. To discard them: /undo {arg} --force", v["note"].as_str().unwrap_or(""), list("needs_force")));
                        } else {
                            self.note(format!("Put back: {}. {}", if list("reverted").is_empty() { "nothing".into() } else { list("reverted") }, v["note"].as_str().unwrap_or("")));
                        }
                    }
                }
            }
            "/model" => match arg.split_once(' ') {
                Some((p, m)) => {
                    if self.ask(M::SetModel { session, provider: p.into(), model: m.trim().into() }).await.is_some() {
                        self.note(format!("The next message uses {m} from {p}."));
                    }
                }
                None => {
                    if let Some(v) = self.ask(M::ProviderList).await {
                        let names: Vec<&str> = v["providers"].as_array().into_iter().flatten().filter_map(|p| p["name"].as_str()).collect();
                        self.note(format!("Default: {} / {}. Providers: {}. Change with /model PROVIDER MODEL.", v["default"]["provider"].as_str().unwrap_or("none"), v["default"]["model"].as_str().unwrap_or("none"), names.join(", ")));
                    }
                }
            },
            "/level" => {
                let (l, confirm) = arg.split_once(' ').unwrap_or((arg, ""));
                match serde_json::from_value::<Level>(l.into()) {
                    Ok(level) => {
                        if level == Level::Full && confirm != "I understand" {
                            self.bad("Full access runs every command without asking, for this session only. To confirm, type: /level full I understand");
                        } else if self.ask(M::SetLevel { session, level, confirm: confirm.into() }).await.is_some() {
                            self.level = level;
                        }
                    }
                    Err(_) => self.note("Levels: ask, auto, full."),
                }
            }
            "/permissions" => self.note(format!("Level: {:?}. Rules live in the config file under [[permissions.rules]]; a project can only add stricter ones. Destructive, outbound and secret actions always ask at `ask` and `auto`.", self.level)),
            "/trust" => {
                if self.cwd.is_empty() {
                    self.note("This session has no folder.");
                } else if self.ask(M::TrustFolder { path: self.cwd.clone(), trusted: true }).await.is_some() {
                    self.note("Folder trusted. At level `auto`, its builds and tests now run without asking.");
                }
            }
            "/fork" => {
                if let Some(s) = self.ask(M::Fork { session, at_message: None, worktree: arg == "worktree" }).await {
                    self.reopen(&s).await;
                }
            }
            "/bg" | "/new" | "/mode" => {
                let mode = match arg {
                    "chat" => "chat",
                    "code" => "code",
                    _ if cmd == "/mode" => if self.mode == "chat" { "code" } else { "chat" },
                    _ => &self.mode,
                };
                let cwd = (mode == "code").then(|| if self.cwd.is_empty() { std::env::current_dir().unwrap_or_default().to_string_lossy().into_owned() } else { self.cwd.clone() });
                let m = M::CreateSession { project: None, mode: if mode == "code" { caius_types::Mode::Code } else { caius_types::Mode::Chat }, cwd, incognito: false };
                if let Some(s) = self.ask(m).await {
                    self.reopen(&s).await;
                    if cmd == "/bg" {
                        self.note(format!("The other session keeps running. Go back with /open {}", &session[..8]));
                    }
                }
            }
            "/sessions" => {
                if let Some(v) = self.ask(M::ListSessions { query: (!arg.is_empty()).then(|| arg.into()), limit: Some(20) }).await {
                    let l: Vec<String> = v.as_array().into_iter().flatten().map(|s| format!("{}  {:<4} {:<8} {}", &s["id"].as_str().unwrap_or("        ")[..8], s["mode"].as_str().unwrap_or(""), s["status"].as_str().unwrap_or(""), clean(s["title"].as_str().unwrap_or("")))).collect();
                    self.items.push(Item::Report(if l.is_empty() { "No sessions found.".into() } else { l.join("\n") }));
                }
            }
            "/open" => {
                if let Some(v) = self.ask(M::GetSession { session: arg.into() }).await {
                    self.reopen(&v["session"]).await;
                }
            }
            "/compact" => {
                self.note("Summarising...");
                self.ask(M::Compact { session }).await;
            }
            "/handoff" => {
                if let Some(v) = self.ask(M::Handoff { session }).await {
                    self.reopen(&v["session"]).await;
                    self.note(format!("Fresh session started from the handoff{}.", v["file"].as_str().map(|f| format!(" in {f}")).unwrap_or_default()));
                }
            }
            "/memory" => {
                if let Some(v) = self.ask(M::MemoryList { project: None, history: false }).await {
                    let l: Vec<String> = v.as_array().into_iter().flatten().map(|m| format!("{}  {}{}: {}  ({}, {})", &m["id"].as_str().unwrap_or("        ")[..8], if m["pinned"] == true { "pinned " } else { "" }, m["subject"].as_str().unwrap_or(""), m["fact"].as_str().unwrap_or(""), m["scope"].as_str().unwrap_or(""), m["origin"].as_str().unwrap_or(""))).collect();
                    self.items.push(Item::Report(if l.is_empty() { "Nothing remembered yet.".into() } else { clean(&format!("{}\nChange with: caius memory edit|pin|forget ID", l.join("\n"))) }));
                }
            }
            "/usage" => {
                if let Some(v) = self.ask(M::UsageSummary { session: Some(session) }).await {
                    self.items.push(Item::Report(usage(&v)));
                }
            }
            "/connect" => {
                let mut text = String::from(CONNECT);
                if let Some(v) = self.ask(M::ProviderList).await {
                    let names: Vec<&str> = v["providers"].as_array().into_iter().flatten().filter_map(|p| p["name"].as_str()).collect();
                    if names.is_empty() {
                        text.push_str("\nNo model is added yet.");
                    } else {
                        text.push_str(&format!("\nAdded now: {}. Use one with /model PROVIDER MODEL.", names.join(", ")));
                    }
                }
                self.items.push(Item::Report(text));
            }
            _ if CLI_COMMANDS.contains(&cmd) => {
                let mut args = vec![cmd[1..].to_string()];
                args.extend(arg.split_whitespace().map(String::from));
                let out = run_cli(args).await;
                self.items.push(Item::Report(out));
            }
            _ => self.note(format!("There is no command {cmd}. Type /help for the list.")),
        }
    }

    async fn reopen(&mut self, s: &Value) {
        if let Err(e) = self.open(s).await {
            self.bad(e);
        }
    }

    async fn card_key(&mut self, k: KeyEvent) {
        if self.card_since.elapsed() < Duration::from_millis(600) {
            return;
        }
        let Some(card) = &mut self.card else { return };
        let typing = |buf: &mut String| match k.code {
            KeyCode::Char(c) => buf.push(c),
            KeyCode::Backspace => {
                buf.pop();
            }
            _ => {}
        };
        let msg = match card {
            Card::Approval { a, note } => {
                let answer = |decision, note: Option<String>| {
                    Some(M::Approve { approval: a.id.clone(), decision, note, args_hash: a.args_hash.clone() })
                };
                if let Some(n) = note {
                    match k.code {
                        KeyCode::Enter => answer(Decision::Reject, Some(n.clone())),
                        _ => {
                            typing(n);
                            None
                        }
                    }
                } else if a.risk == Risk::Destructive {
                    // POL-09: terminals cannot see a held key reliably, so a typed word takes its place.
                    match k.code {
                        KeyCode::Enter if self.typed == "yes" => answer(Decision::AllowOnce, None),
                        KeyCode::Enter => answer(Decision::Reject, None),
                        _ => {
                            typing(&mut self.typed);
                            None
                        }
                    }
                } else {
                    match k.code {
                        KeyCode::Char('y') => answer(Decision::AllowOnce, None),
                        KeyCode::Char('s') => answer(Decision::AllowSession, None),
                        KeyCode::Char('n') => answer(Decision::Reject, None),
                        KeyCode::Char('r') => {
                            *note = Some(String::new());
                            None
                        }
                        _ => None,
                    }
                }
            }
            Card::Plan { run, edits, .. } => match edits {
                Some(e) if k.code == KeyCode::Enter => {
                    Some(M::ApprovePlan { run: run.clone(), approve: true, edits: Some(e.clone()) })
                }
                Some(e) => {
                    typing(e);
                    None
                }
                None => match k.code {
                    KeyCode::Char('y') => Some(M::ApprovePlan { run: run.clone(), approve: true, edits: None }),
                    KeyCode::Char('n') => Some(M::ApprovePlan { run: run.clone(), approve: false, edits: None }),
                    KeyCode::Char('e') => {
                        *edits = Some(String::new());
                        None
                    }
                    _ => None,
                },
            },
            Card::Question { id, options, .. } => match k.code {
                KeyCode::Char(c)
                    if self.typed.is_empty()
                        && c.to_digit(10).is_some_and(|d| d >= 1 && d as usize <= options.len()) =>
                {
                    let i = c.to_digit(10).unwrap_or(1) as usize - 1;
                    Some(M::AnswerQuestion { question: id.clone(), answer: options[i].clone() })
                }
                KeyCode::Enter if !self.typed.trim().is_empty() => {
                    Some(M::AnswerQuestion { question: id.clone(), answer: self.typed.clone() })
                }
                _ => {
                    typing(&mut self.typed);
                    None
                }
            },
        };
        if let Some(m) = msg {
            self.card = None;
            self.ask(m).await;
        }
    }

    async fn key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('c' | 'd') if ctrl => {
                // The daemon keeps running, so quitting never kills a task.
                self.quit = true;
                return;
            }
            KeyCode::Char('o') if ctrl => return self.show_output = !self.show_output,
            KeyCode::PageUp => return self.up += 10,
            KeyCode::PageDown => return self.up = self.up.saturating_sub(10),
            KeyCode::Esc => {
                if self.running {
                    let session = self.session.clone();
                    self.ask(M::Interrupt { session }).await;
                }
                return;
            }
            _ => {}
        }
        if self.card.is_some() {
            return self.card_key(k).await;
        }
        let prev = |s: &str, i: usize| s[..i].char_indices().next_back().map_or(0, |x| x.0);
        match k.code {
            KeyCode::Enter if k.modifiers.contains(KeyModifiers::ALT) => self.insert("\n"),
            KeyCode::Enter => self.submit().await,
            KeyCode::Char('u') if ctrl => (self.input, self.cursor) = (String::new(), 0),
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = self.input.len(),
            KeyCode::Char(c) if !ctrl => self.insert(c.encode_utf8(&mut [0; 4])),
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor = prev(&self.input, self.cursor);
                self.input.remove(self.cursor);
            }
            KeyCode::Delete if self.cursor < self.input.len() => {
                self.input.remove(self.cursor);
            }
            KeyCode::Left => self.cursor = prev(&self.input, self.cursor),
            KeyCode::Right => self.cursor += self.input[self.cursor..].chars().next().map_or(0, char::len_utf8),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.input.len(),
            _ => {}
        }
    }

    fn insert(&mut self, s: &str) {
        self.input.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    fn lines(&self, w: usize) -> Vec<Line<'static>> {
        let dim = Style::new().add_modifier(Modifier::DIM);
        let mut out: Vec<Line> = vec![];
        if self.items.is_empty() && self.flame {
            for row in self.fire.rows() {
                let mut spans = vec![Span::raw("  ")];
                spans.extend(row.spans);
                out.push(Line::from(spans));
            }
        }
        let mut push = |text: &str, first: &str, rest: &str, st: Style| {
            for (i, l) in wrap(text, w.saturating_sub(first.chars().count())).into_iter().enumerate() {
                out.push(Line::from(vec![
                    Span::styled(if i == 0 { first.to_string() } else { rest.to_string() }, dim),
                    Span::styled(l, st),
                ]));
            }
        };
        if self.items.is_empty() {
            let title = Style::new().bold();
            for l in crate::fire::WORD {
                push(l, "  ", "  ", title);
            }
            push("one assistant for chat and code, on your own computer.", "  ", "  ", dim);
            let place =
                if self.cwd.is_empty() { "Conversation only.".into() } else { format!("Working in {}", self.cwd) };
            push(&format!("{place}\nAsk something, or type /help."), "  ", "  ", dim);
        }
        for i in &self.items {
            match i {
                Item::User(t) => {
                    push("", "", "", dim);
                    push(t, "> ", "  ", Style::new().bold());
                }
                Item::Said(t) => push(t.trim_matches('\n'), "  ", "  ", Style::new()),
                Item::Note(t) => push(t, "  - ", "    ", dim),
                Item::Bad(t) => push(t, "  ! ", "    ", Style::new().fg(Color::Red)),
                Item::Report(t) => {
                    for l in t.lines() {
                        let c = if l.starts_with("FAILED")
                            || l.starts_with("Check this")
                            || (l.starts_with('-') && !l.starts_with("- "))
                        {
                            Style::new().fg(Color::Red)
                        } else if l.starts_with("Verified") || l.starts_with('+') {
                            Style::new().fg(Color::Green)
                        } else if l.starts_with("Not verified") {
                            Style::new().fg(Color::Yellow)
                        } else {
                            Style::new()
                        };
                        push(l, "  | ", "  | ", c);
                    }
                }
                Item::Tool { name, summary, status, out: o, .. } => {
                    let (mark, st) = match status {
                        None => ("running", Style::new().fg(Color::Cyan)),
                        Some(ToolStatus::Ok) => ("done", dim),
                        Some(ToolStatus::Error) => ("failed", Style::new().fg(Color::Red)),
                        Some(ToolStatus::Denied) => ("refused", Style::new().fg(Color::Yellow)),
                    };
                    push(&format!("[{mark}] {summary}"), "  ", "    ", st);
                    let live = status.is_none() && name == "run_command";
                    let n = if self.show_output {
                        200
                    } else if live || *status == Some(ToolStatus::Error) {
                        6
                    } else {
                        0
                    };
                    let ls: Vec<&str> = o.lines().collect();
                    for l in &ls[ls.len().saturating_sub(n)..] {
                        push(l, "      ", "      ", dim);
                    }
                }
            }
        }
        if !self.checklist.is_empty() {
            push("", "", "", dim);
            for c in &self.checklist {
                push(&clean(&c.text), if c.done { "  [x] " } else { "  [ ] " }, "      ", Style::new());
            }
        }
        out
    }

    fn card_view(&self, w: usize) -> Option<(String, Color, Vec<Line<'static>>)> {
        let mut v: Vec<Line> = vec![];
        let mut add = |s: &str, st: Style| v.extend(wrap(&clean(s), w).into_iter().map(|l| Line::styled(l, st)));
        let bold = Style::new().bold();
        let dim = Style::new().add_modifier(Modifier::DIM);
        let (title, color) = match self.card.as_ref()? {
            Card::Approval { a, note } => {
                add(&a.summary, bold);
                let ls: Vec<&str> = a.detail.lines().collect();
                add(&ls[..ls.len().min(14)].join("\n"), Style::new().fg(risk_color(a.risk)));
                if ls.len() > 14 {
                    // Never let someone approve text they could not see without saying so.
                    add(&format!("[{} more lines are not shown here]", ls.len() - 14), Style::new().fg(Color::Yellow));
                }
                add(&format!("In {}. Asking because {}.", a.cwd, a.why), dim);
                if !a.model_reason.is_empty() {
                    add(&format!("The model says: \"{}\"", a.model_reason), dim);
                }
                match note {
                    Some(n) => add(&format!("Why not? {n}_   (Enter to reject)"), bold),
                    None if a.risk == Risk::Destructive => add(
                        &format!(
                            "This may not be reversible. Type yes and Enter to allow once, or just Enter to reject: {}_",
                            self.typed
                        ),
                        bold,
                    ),
                    None => add("y allow once · s allow for this session · n reject · r reject with a note", bold),
                }
                (format!(" {} ", a.risk.as_str()), risk_color(a.risk))
            }
            Card::Plan { plan, edits, .. } => {
                add(
                    &format!("{} ({} steps, {} files; full plan above)", plan.goal, plan.steps.len(), plan.files.len()),
                    Style::new(),
                );
                match edits {
                    Some(e) => add(&format!("Your changes: {e}_   (Enter to approve with them)"), bold),
                    None => add("y approve · e approve with changes · n reject", bold),
                }
                (" plan ".into(), Color::Cyan)
            }
            Card::Question { text, options, .. } => {
                add(text, bold);
                for (i, o) in options.iter().enumerate() {
                    add(&format!("{}  {o}", i + 1), Style::new());
                }
                add(&format!("Press a number, or type an answer: {}_", self.typed), dim);
                (" question ".into(), Color::Cyan)
            }
        };
        Some((title, color, v))
    }

    fn draw(&self, f: &mut ratatui::Frame) {
        let full = self.level == Level::Full;
        let inp = wrap(&self.input, (f.area().width as usize).saturating_sub(4));
        let card = self.card_view((f.area().width as usize).saturating_sub(4));
        let card_h = card.as_ref().map_or(0, |c| (c.2.len() as u16 + 2).min(f.area().height * 2 / 3));
        let [head, banner, body, card_a, input, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(u16::from(full)),
            Constraint::Min(1),
            Constraint::Length(card_h),
            Constraint::Length((inp.len() as u16).min(8) + 2),
            Constraint::Length(1),
        ])
        .areas(f.area());
        let bold = Style::new().bold();
        f.render_widget(
            Line::from(vec![
                Span::styled(" caius ", bold.reversed()),
                Span::raw(format!(" {} ", self.mode)),
                Span::styled(self.title.clone(), Style::new().add_modifier(Modifier::DIM)),
            ]),
            head,
        );
        if full {
            f.render_widget(
                Paragraph::new(" FULL ACCESS: every command runs without asking. /level ask turns it off. ")
                    .style(Style::new().bg(Color::Red).fg(Color::White).bold()),
                banner,
            );
        }
        let lines = self.lines(body.width as usize);
        let h = body.height as usize;
        let up = self.up.min(lines.len().saturating_sub(h));
        let end = lines.len() - up;
        f.render_widget(Paragraph::new(lines[end.saturating_sub(h)..end].to_vec()), body);
        if let Some((title, color, v)) = card {
            f.render_widget(Clear, card_a);
            // Keep the choices visible: they are at the bottom.
            let skip = v.len().saturating_sub(card_h.saturating_sub(2) as usize);
            f.render_widget(
                Paragraph::new(v[skip..].to_vec())
                    .block(Frame_::new().borders(Borders::ALL).border_style(Style::new().fg(color)).title(title)),
                card_a,
            );
        }
        let shown = inp.len().saturating_sub(8);
        f.render_widget(
            Paragraph::new(inp[shown..].join("\n"))
                .block(Frame_::new().borders(Borders::ALL).border_style(Style::new().add_modifier(Modifier::DIM))),
            input,
        );
        if self.card.is_none() {
            let before = wrap(&self.input[..self.cursor], (f.area().width as usize).saturating_sub(4));
            let x: usize = before.last().map_or(0, |l| l.chars().filter_map(|c| c.width()).sum());
            f.set_cursor_position((
                input.x + 1 + x as u16,
                input.y + 1 + (before.len() - 1).saturating_sub(shown) as u16,
            ));
        }
        let mut st = vec![match self.level {
            Level::Ask => "asks first".to_string(),
            Level::Auto => "auto".into(),
            Level::Full => "full access".into(),
        }];
        if self.running {
            st.push(format!("working {} s, Esc stops", self.started.elapsed().as_secs()));
        }
        if let Some((u, a)) = self.meter {
            st.push(format!("context about {}%", u * 100 / a.max(1)));
        }
        if self.tokens.0 > 0 {
            st.push(format!("{} in, {} out", self.tokens.0, self.tokens.1));
        }
        if self.others > 0 {
            st.push(format!("{} other running, /sessions", self.others));
        }
        if !self.pending.is_empty() {
            st.push(format!("{} attached", self.pending.len()));
        }
        if self.link != "local" {
            st.push(format!("remote ({})", self.link));
        }
        if up > 0 {
            st.push(format!("{up} lines below"));
        }
        f.render_widget(Line::styled(format!(" {}", st.join(" · ")), Style::new().add_modifier(Modifier::DIM)), foot);
    }
}

/// Images become image blocks; anything else must be readable text.
fn attachment(path: &str) -> Result<Block> {
    let p = std::path::Path::new(path);
    let b = std::fs::read(p).map_err(|e| anyhow::anyhow!("cannot read {path}: {e}"))?;
    if b.len() > 4 * 1024 * 1024 {
        anyhow::bail!("{path} is over 4 MB");
    }
    let media = match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => {
            let t = String::from_utf8(b).map_err(|_| anyhow::anyhow!("{path} is neither an image nor text"))?;
            return Ok(Block::Text { text: caius_types::attachment(path, &t) });
        }
    };
    Ok(Block::Image {
        media_type: media.into(),
        data: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b),
    })
}

fn plan_text(p: &Plan) -> String {
    let mut s = format!("Plan: {}\n", p.goal);
    p.steps.iter().enumerate().for_each(|(i, x)| s.push_str(&format!("{}. {x}\n", i + 1)));
    for (k, v) in [("Files", &p.files), ("Risks", &p.risks)] {
        if !v.is_empty() {
            s.push_str(&format!("{k}: {}\n", v.join(", ")));
        }
    }
    s.push_str(&format!("Check: {}", p.verification));
    clean(&s)
}

async fn reconnect(
    paths: &caius_config::Paths,
    remote: Option<&str>,
    session: &str,
    since_seq: i64,
) -> Option<(Client, Events, &'static str)> {
    for i in 0..8 {
        tokio::time::sleep(Duration::from_millis(500 << i.min(3))).await;
        let r = match remote {
            Some(n) => {
                tokio::time::timeout(Duration::from_secs(15), Client::remote(paths, n)).await.ok().and_then(Result::ok)
            }
            None => Client::local(paths, false).await.ok().map(|(c, e)| (c, e, "local")),
        };
        if let Some((c, e, k)) = r
            && c.ask(M::Subscribe { session: session.into(), since_seq }).await.is_ok()
        {
            return Some((c, e, k));
        }
    }
    None
}

pub async fn run(
    c: Client,
    mut ev: Events,
    session: Value,
    prompt: Option<String>,
    link: &'static str,
    remote: Option<String>,
    paths: caius_config::Paths,
) -> Result<()> {
    let now = Instant::now();
    let mut a = App {
        c,
        session: String::new(),
        title: String::new(),
        mode: String::new(),
        cwd: String::new(),
        level: Level::Ask,
        link,
        items: vec![],
        card: None,
        card_since: now,
        typed: String::new(),
        input: String::new(),
        cursor: 0,
        up: 0,
        running: false,
        started: now,
        checklist: vec![],
        meter: None,
        tokens: (0, 0),
        show_output: false,
        seq: 0,
        pending: vec![],
        others: 0,
        quit: false,
        fire: crate::fire::Fire::new(),
        flame: std::env::var_os("NO_COLOR").is_none(),
    };
    a.open(&session).await?;
    if let Some(p) = prompt {
        a.say(p, false).await;
    }
    let mut term = ratatui::init();
    let _ = crossterm::execute!(std::io::stdout(), EnableBracketedPaste);
    let mut keys = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    // The flame moves about fourteen times a second, only while the empty screen is shown.
    let mut flame = tokio::time::interval(Duration::from_millis(70));
    flame.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut ticks = 0u32;
    let r = loop {
        if let Err(e) = term.draw(|f| a.draw(f)) {
            break Err(e.into());
        }
        tokio::select! {
            k = keys.next() => match k {
                Some(Ok(Event::Key(k))) if k.kind != KeyEventKind::Release => a.key(k).await,
                Some(Ok(Event::Paste(p))) if a.card.is_none() => a.insert(&clean(&p)),
                Some(Ok(_)) => {}
                Some(Err(e)) => break Err(e.into()),
                None => break Ok(()),
            },
            m = ev.recv() => match m {
                None => {
                    // REM-09: reconnect and continue from the last event seen.
                    a.link = "offline, reconnecting";
                    let _ = term.draw(|f| a.draw(f));
                    match reconnect(&paths, remote.as_deref(), &a.session, a.seq).await {
                        Some((c, e, kind)) => {
                            (a.c, ev, a.link) = (c, e, kind);
                            a.note("Connection restored.");
                        }
                        None => break Err(anyhow::anyhow!("the connection was lost and could not be restored. A task on the computer may still be running; open it again with: caius --resume {}", a.session)),
                    }
                }
                Some(m) => {
                    let mut next = Some(m);
                    // Draw once for a burst of events.
                    while let Some(m) = next {
                        if let ServerMsg::Event { session, seq, event } = m && session == a.session && seq > a.seq {
                            a.seq = seq;
                            a.event(event);
                        }
                        next = ev.try_recv().ok();
                    }
                }
            },
            _ = flame.tick(), if a.items.is_empty() && a.flame => a.fire.step(),
            _ = tick.tick() => {
                ticks += 1;
                if ticks.is_multiple_of(10) && remote.is_none() && let Ok(v) = a.c.ask(M::Status).await {
                    a.others = v["running"].as_array().map_or(0, |r| r.iter().filter(|x| **x != a.session.as_str()).count());
                }
            }
        }
        if a.quit {
            break Ok(());
        }
    };
    let _ = crossterm::execute!(std::io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    if a.running {
        println!("The task keeps running. Come back with: caius --resume {}", a.session);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::wrap;

    #[test]
    fn wrapping_keeps_words_and_counts_width() {
        assert_eq!(wrap("one two three", 8), ["one two", "three"]);
        assert_eq!(wrap("abcdefghijkl", 8), ["abcdefgh", "ijkl"]);
        assert_eq!(wrap("漢字漢字漢字", 8), ["漢字漢字", "漢字"]);
        assert_eq!(wrap("a\n\nb", 8), ["a", "", "b"]);
    }
}
