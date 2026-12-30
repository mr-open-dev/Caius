//! One run: the model loop, limits, retries, compaction and the closing report.
use crate::calls::Call;
use crate::*;
use caius_provider::{ModelEvent, ModelRequest, Turn};
use caius_tools::Tool;
use futures::StreamExt;
use rand::RngExt;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    pub plan_only: bool,
    pub non_interactive: bool,
    /// The user switched web search off.
    pub no_web: bool,
    /// Limits a routine to these tools. `None` means no extra limit.
    pub only_tools: Option<Vec<String>>,
}

pub(crate) struct Evidence {
    pub item: EvidenceItem,
    /// Value of `Run::changes` when it was produced.
    pub at: u32,
}

/// State shared by the main loop, parallel tool calls and subagents of one run.
pub(crate) struct Run {
    pub engine: Arc<Engine>,
    pub session: Session,
    pub live: Arc<Live>,
    pub cfg: Config,
    pub user_rules: Vec<caius_policy::Rule>,
    pub project_rules: Vec<caius_policy::Rule>,
    pub trusted: bool,
    pub id: Id,
    pub cancel: CancellationToken,
    pub opts: RunOptions,
    pub builtins: Vec<Arc<dyn Tool>>,
    pub mcp: Vec<(String, ToolSpec)>,
    /// Tools of connected apps. Their specs are part of `mcp`.
    pub apps: Vec<crate::apps::AppTool>,
    pub state: Mutex<RunState>,
    pub plan: Mutex<Option<Plan>>,
    pub written: Mutex<HashSet<PathBuf>>,
    pub checkpoint: tokio::sync::Mutex<Option<(Id, String, String)>>,
    pub evidence: Mutex<Vec<Evidence>>,
    pub changes: Mutex<u32>,
    pub prompts: tokio::sync::Mutex<()>,
    model: Mutex<Model>,
    spent: Mutex<Option<i64>>,
    calls_left: Mutex<u32>,
    pub user_msg: Id,
}

#[derive(Clone)]
struct Model {
    provider: Arc<dyn ModelProvider>,
    name: String,
    window: u32,
    max_out: u32,
}

/// Why a loop ended early.
pub(crate) enum Stop {
    Cancelled,
    Limit(String),
    PlanOnly,
    Failed(EngineError),
}
impl<E: Into<EngineError>> From<E> for Stop {
    fn from(e: E) -> Self {
        match e.into() {
            EngineError::Provider(ProviderError::Cancelled) | EngineError::Tool(caius_tools::ToolError::Cancelled) => {
                Stop::Cancelled
            }
            e => Stop::Failed(e),
        }
    }
}

struct Reply {
    text: String,
    calls: Vec<Call>,
    truncated: bool,
}

/// Rebuild the model's view of a session: last summary, then newer messages.
/// Tool calls that never got a result (a crash) receive one, because APIs reject gaps.
pub(crate) fn history(msgs: &[Message]) -> Vec<Turn> {
    let mut turns = vec![];
    let mut from = 0;
    for m in msgs {
        for b in &m.blocks {
            if let Block::Summary { text, upto } = b {
                from = *upto;
                turns = vec![Turn {
                    role: Role::User,
                    blocks: vec![Block::Text { text: format!("Summary of the earlier conversation:\n{text}") }],
                }];
            }
        }
    }
    let mut open: Vec<String> = vec![];
    let close = |open: &mut Vec<String>, turns: &mut Vec<Turn>| {
        if !open.is_empty() {
            let blocks = open
                .drain(..)
                .map(|id| Block::ToolResult {
                    id,
                    content: "No result: the run was interrupted.".into(),
                    is_error: true,
                })
                .collect();
            turns.push(Turn { role: Role::Tool, blocks });
        }
    };
    for m in msgs.iter().filter(|m| m.seq > from && m.role != Role::System) {
        if m.role == Role::Tool {
            open.retain(|id| !m.blocks.iter().any(|b| matches!(b, Block::ToolResult { id: r, .. } if r == id)));
        } else {
            close(&mut open, &mut turns);
        }
        for b in &m.blocks {
            if let Block::ToolUse { id, .. } = b {
                open.push(id.clone());
            }
        }
        turns.push(Turn { role: m.role, blocks: m.blocks.clone() });
    }
    close(&mut open, &mut turns);
    turns
}

fn turns_tokens(t: &[Turn]) -> u32 {
    t.iter().flat_map(|t| &t.blocks).map(Block::token_estimate).sum()
}

fn rules(r: &[caius_config::Rule]) -> Vec<caius_policy::Rule> {
    r.iter()
        .map(|r| caius_policy::Rule {
            effect: match r.effect {
                caius_config::Effect::Allow => caius_policy::Effect::Allow,
                caius_config::Effect::Ask => caius_policy::Effect::Ask,
                caius_config::Effect::Deny => caius_policy::Effect::Deny,
            },
            tool: r.tool.clone(),
            pattern: r.pattern.clone(),
        })
        .collect()
}

impl Engine {
    /// Start a run, or queue the message if one is active (AG-08). Returns at once.
    pub fn send(self: &Arc<Self>, session: &str, content: Vec<Block>, opts: RunOptions) -> Result<bool> {
        if content.is_empty() || content.iter().any(|b| !matches!(b, Block::Text { .. } | Block::Image { .. })) {
            return invalid("a message needs text or images, and nothing else");
        }
        let s = self.store.session(session)?;
        let live = self.live(&s)?;
        let cancel = CancellationToken::new();
        {
            let mut c = lock(&live.cancel);
            if c.is_some() {
                lock(&live.queue).push_back(content);
                return Ok(false);
            }
            *c = Some(cancel.clone());
        }
        let me = self.clone();
        let no_web = opts.no_web;
        tokio::spawn(async move {
            // The inner task isolates panics, so a bug cannot leave the session stuck as busy.
            let (e, s2, l) = (me.clone(), s.clone(), live.clone());
            let r = tokio::spawn(async move { e.run(s2, l, content, opts, cancel).await }).await;
            let failure = match r {
                Ok(Ok(())) => None,
                Ok(Err(e)) => Some(e.to_string()),
                Err(_) => Some("internal error; see the log".to_string()),
            };
            let _ = me.store.set_status(&s.id, "idle");
            *lock(&live.cancel) = None;
            if let Some(m) = failure {
                me.emit(
                    &s.id,
                    &live,
                    ServerEvent::Error { code: "run_failed".into(), message: m.clone(), retryable: false },
                );
                me.emit(
                    &s.id,
                    &live,
                    ServerEvent::RunFinished { run: String::new(), reason: StopReason::Failed, detail: m },
                );
            }
            // A message that arrived in the last moment still gets its own run.
            let next = lock(&live.queue).pop_front();
            if let Some(n) = next {
                let _ = me.send(&s.id, n, RunOptions { no_web, ..Default::default() });
            }
        });
        Ok(true)
    }

    fn model_for(&self, provider: &str, model: &str) -> Result<(Arc<dyn ModelProvider>, String)> {
        if provider.is_empty() || model.is_empty() {
            return invalid(
                "no model is set up yet. Add one with `caius provider add`, for example: caius provider add local --kind ollama --url http://127.0.0.1:11434 --model <name>",
            );
        }
        Ok(((self.providers)(provider)?, model.to_string()))
    }

    async fn run(
        self: Arc<Self>,
        s: Session,
        live: Arc<Live>,
        content: Vec<Block>,
        opts: RunOptions,
        cancel: CancellationToken,
    ) -> Result<()> {
        let project = s.cwd.as_ref().map(|_| live.ctx.root.clone());
        let Loaded { config: cfg, project_rules, warnings } = self.config(project.as_deref())?;
        let text = content
            .iter()
            .filter_map(|b| if let Block::Text { text } = b { Some(text.as_str()) } else { None })
            .collect::<Vec<_>>()
            .join("\n");
        let notice = |t: String| self.emit(&s.id, &live, ServerEvent::Notice { text: t });

        self.emit(&s.id, &live, ServerEvent::UserMessage { text: text.clone() });
        // What the user wrote names the chat, finds memories and calls skills. Attached files do not.
        let (files, said) = split_attachments(&text);
        let text = if said.is_empty() { files.join(", ") } else { said };
        let (mut ctx_text, used) = prompt::turn_context(&self, &s, &live, &cfg, &text).await?;
        if opts.no_web {
            ctx_text.push_str("\nWeb search is switched off by the user. If the task needs it, say so.\n");
        }
        let mut blocks = vec![Block::Context { text: ctx_text }];
        if let Some((name, body)) = self.named_skill(project.as_deref(), &text)? {
            notice(format!("Using the skill {name}."));
            blocks.push(Block::Context { text: body });
        }
        blocks.extend(content);
        let user_msg = self.store.add_message(&s.id, Role::User, &blocks)?.id;
        if s.title.is_empty() {
            self.store.set_title(&s.id, clip(text.lines().next().unwrap_or("New chat"), 80))?;
        }
        let id = self.store.create_run(&s.id, &text)?;
        self.store.set_status(&s.id, "running")?;
        self.emit(&s.id, &live, ServerEvent::RunStarted { run: id.clone() });
        for w in warnings {
            notice(w);
        }
        if !used.is_empty() {
            let ids: Vec<Id> = used.iter().map(|m| m.id.clone()).collect();
            self.store.touch_memories(&ids)?;
            self.emit(
                &s.id,
                &live,
                ServerEvent::MemoryUsed {
                    ids,
                    facts: used.iter().map(|m| format!("{}: {}", m.subject, m.fact)).collect(),
                },
            );
        }

        let (p, m) = (s.provider.as_ref().unwrap_or(&cfg.model.provider), s.model.as_ref().unwrap_or(&cfg.model.model));
        let fin = |reason: StopReason, detail: String| {
            self.emit(&s.id, &live, ServerEvent::RunFinished { run: id.clone(), reason, detail })
        };
        let setup = async {
            let (provider, name) = self.model_for(p, m)?;
            // These warnings are about the setup, so once per session is enough.
            let first = lock(&live.system).is_none();
            let model = self
                .describe(provider, name, s.mode, &|t| {
                    if first {
                        notice(t)
                    }
                })
                .await;
            let (mut mcp, notes) = self.mcp_tools(&cfg).await?;
            notes.into_iter().for_each(&notice);
            // Trouble with Composio must not stop a chat that does not need it.
            let apps = self.apps.tools().await.unwrap_or_else(|e| {
                notice(format!("Connected apps are not available in this run. {e}"));
                vec![]
            });
            mcp.extend(apps.iter().map(|a| (crate::apps::SERVER.to_string(), a.spec())));
            Ok::<_, EngineError>((model, mcp, apps))
        };
        let (model, mcp, apps) = match setup.await {
            Ok(x) => x,
            Err(e) => {
                self.store.set_run_state(&id, RunState::Failed)?;
                let code = if let EngineError::Provider(p) = &e { p.code() } else { "setup" };
                self.emit(
                    &s.id,
                    &live,
                    ServerEvent::Error { code: code.into(), message: e.to_string(), retryable: false },
                );
                fin(StopReason::Failed, e.to_string());
                return Ok(());
            }
        };

        // Only one run at a time may write to a folder (BG-03).
        let folder = lock(&self.folders).entry(live.ctx.root.clone()).or_default().clone();
        let _guard = if s.mode == Mode::Code && !opts.plan_only {
            match folder.clone().try_lock_owned() {
                Ok(g) => Some(g),
                Err(_) => {
                    notice("Another task is working in this folder. Waiting for it to finish.".into());
                    tokio::select! { g = folder.lock_owned() => Some(g), () = cancel.cancelled() => None }
                }
            }
        } else {
            None
        };

        let run = Run {
            user_rules: rules(&cfg.permissions.rules),
            project_rules: rules(&project_rules),
            trusted: s.cwd.is_none() || self.store.is_trusted(&live.ctx.root.to_string_lossy())?,
            engine: self.clone(),
            live: live.clone(),
            id: id.clone(),
            cancel,
            builtins: caius_tools::builtin(),
            mcp,
            apps,
            state: Mutex::new(RunState::Queued),
            plan: Mutex::default(),
            written: Mutex::default(),
            checkpoint: Default::default(),
            evidence: Mutex::default(),
            changes: Mutex::default(),
            prompts: Default::default(),
            model: Mutex::new(model),
            spent: Mutex::new(Some(0)),
            calls_left: Mutex::new(cfg.limits.model_calls),
            user_msg,
            opts,
            session: s.clone(),
            cfg,
        };
        run.go(RunState::Working);
        let r = run.main(&text).await;
        // A run that ends at a limit leaves a handoff for the next AI, whoever makes it.
        let stopped = match &r {
            Err(Stop::Limit(m)) => Some(m.clone()),
            Err(Stop::Failed(EngineError::Provider(e))) => crate::auto_handoff::hard_stop(e),
            _ => None,
        };
        let (state, reason, mut detail) = match r {
            Ok(()) => (RunState::Done, StopReason::Done, String::new()),
            Err(Stop::PlanOnly) => (RunState::Done, StopReason::PlanOnly, "Plan only; nothing was changed.".into()),
            Err(Stop::Cancelled) => (
                RunState::Interrupted,
                StopReason::Interrupted,
                "Stopped by you. What was written so far is kept.".into(),
            ),
            Err(Stop::Limit(m)) => {
                (RunState::LimitReached, StopReason::LimitReached, format!("{m} Send \"continue\" to go on."))
            }
            Err(Stop::Failed(e)) => {
                let (code, retryable) =
                    if let EngineError::Provider(p) = &e { (p.code(), p.retryable()) } else { ("run_failed", false) };
                run.emit(ServerEvent::Error { code: code.into(), message: e.to_string(), retryable });
                (RunState::Failed, StopReason::Failed, e.to_string())
            }
        };
        let (report, items) = run.report().await;
        if !report.is_empty() {
            detail = format!("{detail}{}{report}", if detail.is_empty() { "" } else { "\n" });
        }
        if let Some(why) = stopped.filter(|_| run.session.cwd.is_some() && !run.session.incognito) {
            match run.auto_handoff(&why, &items) {
                Ok(f) => run.notice(format!("Wrote {} so that the next AI can go on from here.", f.display())),
                Err(e) => run.notice(format!("The handoff could not be written: {e}")),
            }
        }
        if state == RunState::Done {
            run.go(RunState::Verifying);
        }
        run.go(state);
        self.store.finish_run(&id, reason.as_str(), &json!(items))?;
        fin(reason, detail);
        Ok(())
    }

    /// Look up limits and warn about weak setups (PRV-07, PRV-17).
    async fn describe(
        &self,
        provider: Arc<dyn ModelProvider>,
        name: String,
        mode: Mode,
        notice: &impl Fn(String),
    ) -> Model {
        let caps = provider.capabilities(&name).await.unwrap_or_default();
        if caps.tools == Some(false) {
            notice(format!(
                "{name} does not support tools, so it can only talk; it cannot read files or run commands."
            ));
        }
        let window = caps.context_window.unwrap_or(32_768);
        if mode == Mode::Code && window < 16_384 {
            notice(format!(
                "The context is only {window} tokens. Code mode needs at least 16384 to work well; set `context_window` for this provider."
            ));
        } else if caps.context_window.is_none() {
            notice(format!(
                "The provider does not report a context size; assuming {window} tokens. Set `context_window` in the config to change it."
            ));
        }
        let max_out = caps.max_output.unwrap_or(8192).min(window / 4);
        Model { provider, name, window, max_out }
    }

    /// One request without tools, for summaries.
    async fn ask_once(
        &self,
        m: &Model,
        system: &str,
        text: String,
        cancel: &CancellationToken,
    ) -> std::result::Result<String, ProviderError> {
        let req = ModelRequest {
            model: m.name.clone(),
            system: system.into(),
            turns: vec![Turn { role: Role::User, blocks: vec![Block::Text { text }] }],
            tools: vec![],
            max_tokens: m.max_out.min(4096),
            prompt_caching: false,
        };
        let mut st = m.provider.stream(req, cancel.clone()).await?;
        let mut out = String::new();
        while let Some(e) = st.next().await {
            if let ModelEvent::TextDelta(t) = e? {
                out.push_str(&t);
            }
        }
        if cancel.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        Ok(out)
    }

    fn summary_model(&self, cfg: &Config, s: &Session) -> Result<(Arc<dyn ModelProvider>, String)> {
        match (&cfg.model.small_provider, &cfg.model.small_model) {
            (Some(p), Some(m)) if !p.is_empty() && !m.is_empty() => self.model_for(p, m),
            _ => self.model_for(
                s.provider.as_ref().unwrap_or(&cfg.model.provider),
                s.model.as_ref().unwrap_or(&cfg.model.model),
            ),
        }
    }

    /// Summarise a session with the handoff template (CTX-07).
    async fn summarize(&self, s: &Session, cfg: &Config, cancel: &CancellationToken) -> Result<String> {
        let (provider, name) = self.summary_model(cfg, s)?;
        let caps = provider.capabilities(&name).await.unwrap_or_default();
        let window = caps.context_window.unwrap_or(32_768);
        let m = Model { provider, name, window, max_out: 4096.min(window / 4) };
        let mut t = String::new();
        for turn in history(&self.store.messages(&s.id)?) {
            for b in &turn.blocks {
                let line = match b {
                    Block::Text { text } | Block::Summary { text, .. } => format!("{}: {text}", turn.role.as_str()),
                    Block::ToolUse { name, input, .. } => {
                        format!("tool call {name}: {}", clip(&input.to_string(), 600))
                    }
                    Block::ToolResult { content, is_error, .. } => {
                        format!("tool result{}: {}", if *is_error { " (error)" } else { "" }, clip(content, 1200))
                    }
                    _ => continue,
                };
                t.push_str(&line);
                t.push('\n');
            }
        }
        // Keep the newest part if even the shortened transcript is too long.
        let room = (window.saturating_sub(m.max_out + 1000) as usize) * 3;
        let t = &t[t.ceil_char_boundary(t.len().saturating_sub(room))..];
        let out = self
            .ask_once(&m, prompt::HANDOFF, format!("Transcript:\n{}", prompt::untrusted("conversation", t)), cancel)
            .await?;
        if out.trim().is_empty() {
            return invalid("the model returned an empty summary; nothing was changed");
        }
        Ok(out)
    }

    /// Replace old history with a summary. Originals stay stored and searchable (CTX-06).
    pub(crate) async fn compact_now(
        &self,
        s: &Session,
        cfg: &Config,
        plan: Option<&Plan>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let msgs = self.store.messages(&s.id)?;
        let Some(last) = msgs.last() else { return invalid("there is nothing to compact yet") };
        let mut text = self.summarize(s, cfg, cancel).await?;
        // CTX-08: these two are copied, never paraphrased.
        if let Some(u) = msgs.iter().rev().find(|m| m.role == Role::User && !m.text().is_empty()) {
            text.push_str(&format!("\n\nThe user's last request, word for word:\n{}", u.text()));
        }
        if let Some(p) = plan {
            text.push_str(&format!("\n\nThe approved plan:\n{}", serde_json::to_string_pretty(p).unwrap_or_default()));
        }
        self.store.add_message(&s.id, Role::System, &[Block::Summary { text, upto: last.seq }])?;
        Ok(())
    }

    /// `/compact`
    pub async fn compact(&self, session: &str) -> Result<()> {
        let s = self.store.session(session)?;
        let live = self.live(&s)?;
        if lock(&live.cancel).is_some() {
            return invalid("a task is running; stop it first");
        }
        let cfg = self.config(s.cwd.as_ref().map(|_| live.ctx.root.as_path()))?.config;
        self.compact_now(&s, &cfg, None, &CancellationToken::new()).await?;
        self.emit(
            &s.id,
            &live,
            ServerEvent::Notice {
                text: "Older messages were summarised. The originals are still stored and searchable.".into(),
            },
        );
        Ok(())
    }

    /// `/handoff`: write HANDOFF.md and open a fresh session that starts from it (CTX-10).
    pub async fn handoff(&self, session: &str) -> Result<(Session, Option<PathBuf>)> {
        let s = self.store.session(session)?;
        let live = self.live(&s)?;
        let cfg = self.config(s.cwd.as_ref().map(|_| live.ctx.root.as_path()))?.config;
        let body = self.summarize(&s, &cfg, &CancellationToken::new()).await?;
        let doc = format!("# Handoff: {}\n\n{body}\n", jiff::ZonedDateTime::now().strftime("%Y-%m-%d"));
        let file = s.cwd.as_ref().map(|_| live.ctx.root.join("HANDOFF.md"));
        if let Some(f) = &file {
            if f.exists() {
                let old =
                    f.with_file_name(format!("HANDOFF.{}.md", jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S")));
                std::fs::rename(f, old).map_err(StoreError::from)?;
            }
            std::fs::write(f, &doc).map_err(StoreError::from)?;
        }
        let n = self.store.create_session(s.project_id.as_deref(), s.mode, s.cwd.as_deref(), s.incognito)?;
        self.store.add_message(&n.id, Role::System, &[Block::Summary { text: doc, upto: 0 }])?;
        self.store.set_title(&n.id, &format!("{} (continued)", s.title))?;
        Ok((n, file))
    }
}

impl Run {
    pub fn emit(&self, e: ServerEvent) {
        self.engine.emit(&self.session.id, &self.live, e);
    }
    pub fn notice(&self, t: impl Into<String>) {
        self.emit(ServerEvent::Notice { text: t.into() });
    }

    /// The single place where run state changes (PRO-07).
    pub fn go(&self, to: RunState) {
        let mut st = lock(&self.state);
        if *st == to {
            return;
        }
        if !st.can_go(to) {
            tracing::error!("refused run state change {:?} -> {to:?}", *st);
            return;
        }
        *st = to;
        if let Err(e) = self.engine.store.set_run_state(&self.id, to) {
            tracing::warn!("run state not stored: {e}");
        }
        self.emit(ServerEvent::StateChanged { run: self.id.clone(), state: to });
    }

    async fn main(&self, text: &str) -> std::result::Result<(), Stop> {
        let sys = lock(&self.live.system).clone();
        let system = match sys {
            Some(s) => s,
            None => {
                let s = prompt::system(&self.engine, &self.session, &self.live, &self.cfg, text)?;
                *lock(&self.live.system) = Some(s.clone());
                s
            }
        };
        let system = if self.opts.plan_only {
            format!(
                "{system}\n\nThis turn is plan-only: investigate, then call propose_plan. You cannot change anything."
            )
        } else {
            system
        };
        let mut nudged = false;
        loop {
            self.agent_loop(&system, None, false).await?;
            if nudged
                || self.session.mode == Mode::Chat
                || self.opts.plan_only
                || lock(&self.written).is_empty()
                || self.fresh_evidence()
            {
                return Ok(());
            }
            // One reminder; after that the report says "unverified" (VER-01).
            nudged = true;
            let t = "[Caius] You changed files, but no test, build or lint has run since the last change. Run the narrowest useful check now. If none exists or it is not possible, say plainly that the change is unverified.";
            self.engine.store.add_message(&self.session.id, Role::User, &[Block::Context { text: t.into() }])?;
        }
    }

    fn fresh_evidence(&self) -> bool {
        let now = *lock(&self.changes);
        lock(&self.evidence).iter().any(|e| e.at == now)
    }

    fn tool_specs(&self, sub: Option<&HashSet<&str>>) -> Vec<ToolSpec> {
        let mut v: Vec<ToolSpec> = vec![];
        for t in &self.builtins {
            let s = t.spec();
            // Chat mode has no project folder. It gets web tools and shell commands; a command runs in
            // the chat's own scratch folder and still asks for permission under the usual rules.
            if self.session.mode == Mode::Code || s.name.starts_with("web_") || s.name == "run_command" {
                v.push(s);
            }
        }
        v.extend(own::specs(&self.session, &self.cfg, sub.is_some()));
        if sub.is_none() && !self.mcp.is_empty() {
            let lazy = self.cfg.tokens.lazy_tools && self.mcp.len() > self.cfg.tokens.lazy_threshold;
            let full = |(s, t): &(String, ToolSpec)| ToolSpec {
                name: crate::apps::tool_name(s, &t.name),
                description: if s == crate::apps::SERVER {
                    clip(&t.description, 1000).to_string()
                } else {
                    format!("[MCP server {s}] {}", clip(&t.description, 1000))
                },
                schema: t.schema.clone(),
            };
            if lazy {
                v.push(own::find_tools());
                let loaded = lock(&self.live.loaded);
                v.extend(loaded.iter().filter_map(|n| self.mcp.iter().map(full).find(|t| t.name == *n)));
            } else {
                v.extend(self.mcp.iter().map(full));
            }
        }
        v.retain(|t| {
            !(self.opts.no_web && t.name.starts_with("web_"))
                && sub.is_none_or(|s| s.contains(t.name.as_str()))
                && self.opts.only_tools.as_ref().is_none_or(|o| o.contains(&t.name))
        });
        v
    }

    /// Model call, tools, repeat. With `sub`, history is private and nothing is stored.
    pub async fn agent_loop(
        &self,
        system: &str,
        sub: Option<(&str, &HashSet<&str>)>,
        nested: bool,
    ) -> std::result::Result<String, Stop> {
        let started = Instant::now();
        let mut private: Vec<Turn> = sub
            .iter()
            .map(|(t, _)| Turn { role: Role::User, blocks: vec![Block::Text { text: t.to_string() }] })
            .collect();
        let (mut last_sig, mut same, mut errors, mut compacted) = (String::new(), 0u32, 0u32, false);
        loop {
            if self.cancel.is_cancelled() {
                return Err(Stop::Cancelled);
            }
            {
                let mut left = lock(&self.calls_left);
                if *left == 0 {
                    return Err(Stop::Limit(format!(
                        "Reached the limit of {} model calls for one run.",
                        self.cfg.limits.model_calls
                    )));
                }
                *left -= 1;
            }
            if started.elapsed() > Duration::from_secs(self.cfg.limits.wall_minutes * 60) {
                return Err(Stop::Limit(format!(
                    "Reached the time limit of {} minutes.",
                    self.cfg.limits.wall_minutes
                )));
            }
            if let (Some(max), Some(s)) = (self.cfg.limits.cost_micros, *lock(&self.spent))
                && s >= max
            {
                return Err(Stop::Limit("Reached the cost limit for one run.".into()));
            }
            // Messages sent meanwhile are read at the next step (AG-08).
            if !nested {
                loop {
                    let Some(q) = lock(&self.live.queue).pop_front() else { break };
                    let t: String = q
                        .iter()
                        .filter_map(|b| if let Block::Text { text } = b { Some(text.as_str()) } else { None })
                        .collect();
                    self.engine.store.add_message(&self.session.id, Role::User, &q)?;
                    self.emit(ServerEvent::UserMessage { text: t });
                }
            }
            let tools = self.tool_specs(sub.map(|s| s.1));
            let turns = if nested { private.clone() } else { history(&self.engine.store.messages(&self.session.id)?) };
            let m = lock(&self.model).clone();
            let fixed = estimate_tokens(system)
                + tools
                    .iter()
                    .map(|t| estimate_tokens(&t.description) + estimate_tokens(&t.schema.to_string()))
                    .sum::<u32>();
            let used = fixed + turns_tokens(&turns);
            let available = m.window.saturating_sub(m.max_out + m.window / 20).max(1);
            if !nested {
                self.emit(ServerEvent::ContextMeter { used, available, estimated: true });
                if self.cfg.tokens.compaction
                    && !compacted
                    && turns.len() > 2
                    && f64::from(used) > f64::from(available) * 0.75
                {
                    self.compact().await?;
                    compacted = true;
                    continue;
                }
            }
            let req = ModelRequest {
                model: m.name.clone(),
                system: system.into(),
                turns,
                tools: tools.clone(),
                max_tokens: m.max_out,
                prompt_caching: self.cfg.tokens.prompt_caching,
            };
            let reply = match self.ask(req, nested).await {
                Err(Stop::Failed(EngineError::Provider(ProviderError::ContextTooLong(_)))) if !compacted && !nested => {
                    self.compact().await?;
                    compacted = true;
                    continue;
                }
                r => r?,
            };
            let mut blocks = vec![];
            if !reply.text.is_empty() {
                blocks.push(Block::Text { text: reply.text.clone() });
            }
            blocks.extend(reply.calls.iter().map(|c| Block::ToolUse {
                id: c.id.clone(),
                name: c.name.clone(),
                input: c.input.clone().unwrap_or_else(|_| json!({})),
            }));
            if !blocks.is_empty() {
                if nested {
                    private.push(Turn { role: Role::Assistant, blocks });
                } else {
                    self.engine.store.add_message(&self.session.id, Role::Assistant, &blocks)?;
                }
            }
            if reply.calls.is_empty() {
                if reply.truncated {
                    self.notice("The reply was cut at the output limit.");
                }
                // A message queued during the last reply continues this run.
                if !nested && !lock(&self.live.queue).is_empty() {
                    continue;
                }
                return Ok(reply.text);
            }
            let names: HashSet<String> = tools.iter().map(|t| t.name.clone()).collect();
            let results = self.execute(&reply.calls, &names, &tools, nested).await;
            let cancelled = self.cancel.is_cancelled();
            for r in &results {
                if let Block::ToolResult { is_error, .. } = r {
                    errors = if *is_error { errors + 1 } else { 0 };
                }
            }
            if nested {
                private.push(Turn { role: Role::Tool, blocks: results });
            } else {
                self.engine.store.add_message(&self.session.id, Role::Tool, &results)?;
            }
            if cancelled {
                return Err(Stop::Cancelled);
            }
            if self.opts.plan_only && lock(&self.plan).is_some() {
                return Err(Stop::PlanOnly);
            }
            let sig: String = reply
                .calls
                .iter()
                .map(|c| format!("{}{}", c.name, c.input.as_ref().map(Value::to_string).unwrap_or_default()))
                .collect();
            // Polling a background task with the same arguments is normal.
            same = if sig == last_sig && reply.calls.iter().any(|c| c.name != "task_output") { same + 1 } else { 1 };
            last_sig = sig;
            if same >= self.cfg.limits.repeated_calls {
                return Err(Stop::Limit(format!(
                    "Stopped because the same action was repeated {same} times: {}. Tell me how you want to proceed.",
                    reply.calls[0].name
                )));
            }
            if errors >= self.cfg.limits.tool_errors {
                return Err(Stop::Limit(format!(
                    "Stopped after {errors} tool errors in a row. A fresh start with /handoff often helps."
                )));
            }
        }
    }

    async fn compact(&self) -> std::result::Result<(), Stop> {
        self.notice("The conversation is getting long; summarising older messages.");
        let plan = lock(&self.plan).clone();
        self.engine.compact_now(&self.session, &self.cfg, plan.as_ref(), &self.cancel).await?;
        Ok(())
    }

    /// One model call with visible retries (PRV-10) and optional fallback.
    async fn ask(&self, mut req: ModelRequest, nested: bool) -> std::result::Result<Reply, Stop> {
        let mut tries = 0;
        let mut fell_back = false;
        loop {
            let m = lock(&self.model).clone();
            req.model = m.name.clone();
            let mut got = String::new();
            match self.stream_once(&m, req.clone(), nested, &mut got).await {
                Ok(r) => return Ok(r),
                Err(ProviderError::Cancelled) => {
                    self.keep_partial(&got, "stopped by the user", nested);
                    return Err(Stop::Cancelled);
                }
                Err(e) if !got.is_empty() => {
                    self.keep_partial(&got, "the connection was lost here", nested);
                    return Err(Stop::Failed(e.into()));
                }
                Err(e) if e.retryable() && tries < 4 => {
                    tries += 1;
                    let wait = match &e {
                        ProviderError::RateLimited { retry_after: Some(s), .. } if *s <= 300 => Duration::from_secs(*s),
                        ProviderError::RateLimited { retry_after: Some(_), .. } => return Err(Stop::Failed(e.into())),
                        _ => Duration::from_millis((500 << tries) + rand::rng().random_range(0..500)),
                    };
                    self.notice(format!(
                        "{e}. Trying again in {:.0} s (attempt {} of 5).",
                        wait.as_secs_f32().max(1.0),
                        tries + 1
                    ));
                    tokio::select! { () = tokio::time::sleep(wait) => {}, () = self.cancel.cancelled() => return Err(Stop::Cancelled) }
                }
                Err(e) if e.retryable() && !fell_back => {
                    fell_back = true;
                    tries = 0;
                    if !self.fall_back(&m).await? {
                        return Err(Stop::Failed(e.into()));
                    }
                }
                Err(e) => return Err(Stop::Failed(e.into())),
            }
        }
    }

    async fn fall_back(&self, from: &Model) -> std::result::Result<bool, Stop> {
        let c = &self.cfg.model;
        let (Some(p), Some(m)) = (&c.fallback_provider, &c.fallback_model) else { return Ok(false) };
        let (provider, name) = self.engine.model_for(p, m)?;
        if from.provider.is_local() && !provider.is_local() && !c.fallback_allow_hosted {
            self.notice("The local model failed. The fallback is a hosted model, and you have not allowed sending local chats there, so it was not used.");
            return Ok(false);
        }
        // PRV-14: the new model gets the facts the engine is sure of.
        let plan = lock(&self.plan).clone();
        let ev: Vec<String> =
            lock(&self.evidence).iter().map(|e| format!("- `{}`: {}", e.item.command, e.item.summary)).collect();
        let t = format!(
            "[Caius] The model changed from {} to {name} in the middle of this task. Continue it.\nPlan: {}\nChecks run so far:\n{}",
            from.name,
            plan.map(|p| p.steps.join("; ")).unwrap_or_else(|| "none".into()),
            if ev.is_empty() { "- none".into() } else { ev.join("\n") }
        );
        self.engine.store.add_message(&self.session.id, Role::User, &[Block::Context { text: t }])?;
        self.notice(format!("{} is not answering. Switching to the fallback model {name}.", from.name));
        let model = self.engine.describe(provider, name, self.session.mode, &|t| self.notice(t)).await;
        *lock(&self.model) = model;
        Ok(true)
    }

    fn keep_partial(&self, text: &str, why: &str, nested: bool) {
        if !text.is_empty() && !nested {
            let _ = self.engine.store.add_message(
                &self.session.id,
                Role::Assistant,
                &[Block::Text { text: format!("{text}\n[{why}]") }],
            );
        }
    }

    async fn stream_once(
        &self,
        m: &Model,
        req: ModelRequest,
        nested: bool,
        got: &mut String,
    ) -> std::result::Result<Reply, ProviderError> {
        let est_in: u32 = estimate_tokens(&req.system) + turns_tokens(&req.turns);
        let mut st = m.provider.stream(req, self.cancel.clone()).await?;
        let mut r = Reply { text: String::new(), calls: vec![], truncated: false };
        let (mut usage, mut done) = (None, false);
        loop {
            let e = tokio::select! {
                e = st.next() => e,
                () = self.cancel.cancelled() => return Err(ProviderError::Cancelled),
            };
            let Some(e) = e else { break };
            match e? {
                ModelEvent::TextDelta(t) => {
                    got.push_str(&t);
                    if !nested {
                        self.emit(ServerEvent::TextDelta { run: self.id.clone(), text: t });
                    }
                }
                ModelEvent::ThinkingDelta(t) if !nested => {
                    self.emit(ServerEvent::ThinkingDelta { run: self.id.clone(), text: t })
                }
                ModelEvent::ThinkingDelta(_) => {}
                ModelEvent::ToolCall { id, name, input } => r.calls.push(Call { id, name, input }),
                ModelEvent::Usage(u) => usage = Some(u),
                ModelEvent::Stop { truncated } => {
                    r.truncated = truncated;
                    done = true;
                }
            }
        }
        if !done {
            return Err(if self.cancel.is_cancelled() {
                ProviderError::Cancelled
            } else {
                ProviderError::Network("the reply ended early".into())
            });
        }
        r.text = got.clone();
        let u = usage.unwrap_or(Usage {
            input_tokens: est_in.into(),
            output_tokens: estimate_tokens(got).into(),
            estimated: true,
            ..Default::default()
        });
        // Prices are per million tokens, so tokens * price is already in millionths (TOK-17).
        let cost = self.cfg.prices.get(&m.name).map(|p| {
            (u.input_tokens as f64 * p.input
                + u.cache_write as f64 * p.cache_write
                + u.cache_read as f64 * p.cache_read
                + u.output_tokens as f64 * p.output)
                .round() as i64
        });
        {
            let mut s = lock(&self.spent);
            *s = s.zip(cost).map(|(a, b)| a + b);
        }
        if let Err(e) = self.engine.store.add_usage(Some(&self.id), m.provider.id(), &m.name, &u, cost) {
            tracing::warn!("usage not stored: {e}");
        }
        self.emit(ServerEvent::UsageUpdated { run: self.id.clone(), usage: u, cost_micros: cost });
        Ok(r)
    }

    /// Completion report built from real results, not from the model's words (spec 19.3).
    async fn report(&self) -> (String, Vec<EvidenceItem>) {
        let now = *lock(&self.changes);
        let items: Vec<EvidenceItem> =
            lock(&self.evidence).iter().map(|e| EvidenceItem { stale: e.at != now, ..e.item.clone() }).collect();
        let cp = self.checkpoint.lock().await.clone();
        let Some((id, kind, reference)) = cp else { return (String::new(), items) };
        let root = &self.live.ctx.root;
        let changed = match checkpoint::changes(root, &kind, &reference).await {
            Ok(c) => c,
            Err(e) => {
                self.notice(format!("Could not list the changed files: {e}"));
                vec![]
            }
        };
        if changed.is_empty() {
            return (String::new(), items);
        }
        let warnings = checkpoint::full_diff(root, &kind, &reference)
            .await
            .map(|d| checkpoint::weakened_tests(&d))
            .unwrap_or_default();
        self.emit(ServerEvent::Evidence { run: self.id.clone(), items: items.clone(), warnings: warnings.clone() });
        let mut out = String::new();
        let fresh: Vec<&EvidenceItem> = items.iter().filter(|i| !i.stale).collect();
        for i in &fresh {
            out.push_str(&format!(
                "{}: {} -> exit {} ({})\n",
                if i.exit_code == Some(0) { "Verified" } else { "FAILED" },
                i.command,
                i.exit_code.map_or("none".into(), |c| c.to_string()),
                i.summary
            ));
        }
        if fresh.is_empty() {
            out.push_str("Not verified: no test, build or lint ran after the last change.\n");
        }
        for w in warnings {
            out.push_str(&format!("Check this: {w}\n"));
        }
        out.push_str("Files:\n");
        for c in changed.iter().take(50) {
            out.push_str(&format!("  {} {}\n", c.kind, c.path));
        }
        out.push_str(&format!("Undo: checkpoint {id}"));
        (out, items)
    }
}
