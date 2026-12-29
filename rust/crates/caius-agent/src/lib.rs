//! The agent engine: sessions, the model loop, approvals, plans, evidence and compaction.
#![forbid(unsafe_code)]

pub mod apps;
mod auto_handoff;
mod calls;
mod own;
mod prompt;
mod run;

use caius_config::{Config, Loaded, Paths};
use caius_mcp::{Manager, Transport};
use caius_protocol::{Decision, ServerEvent};
use caius_provider::{ModelProvider, ProviderError};
use caius_store::{McpServer, Session, Store, StoreError};
use caius_tools::{Background, Ctx, checkpoint};
use caius_types::*;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::{broadcast, oneshot};
use tokio_util::sync::CancellationToken;

pub use run::RunOptions;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Config(#[from] caius_config::ConfigError),
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error(transparent)]
    Tool(#[from] caius_tools::ToolError),
    #[error(transparent)]
    Mcp(#[from] caius_mcp::McpError),
    #[error("{0}")]
    Invalid(String),
}
pub type Result<T> = std::result::Result<T, EngineError>;
pub(crate) fn invalid<T>(s: impl Into<String>) -> Result<T> {
    Err(EngineError::Invalid(s.into()))
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Builds a provider by its configured name.
pub type ProviderFactory =
    Arc<dyn Fn(&str) -> std::result::Result<Arc<dyn ModelProvider>, ProviderError> + Send + Sync>;

#[derive(Debug, Clone)]
pub struct SessionEvent {
    pub session: Id,
    pub seq: i64,
    pub event: ServerEvent,
}

/// In-memory state of a session that has been used since the daemon started.
pub(crate) struct Live {
    pub ctx: Arc<Ctx>,
    pub level: Mutex<Level>,
    /// Keys the user allowed for this session.
    pub allowed: Mutex<HashSet<String>>,
    pub cancel: Mutex<Option<CancellationToken>>,
    pub queue: Mutex<VecDeque<Vec<Block>>>,
    pub seq: Mutex<i64>,
    pub index: Mutex<caius_index::Index>,
    pub mapper: Mutex<caius_map::Mapper>,
    /// MCP tools revealed by `find_tools`, in load order (MCP-14).
    pub loaded: Mutex<Vec<String>>,
    /// Frozen so the prompt prefix stays byte-stable (TOK-01).
    pub system: Mutex<Option<String>>,
}

/// Approved or not, with the user's changes.
type PlanAnswer = oneshot::Sender<(bool, Option<String>)>;
/// A skill and whether it is switched on.
pub type SkillState = (caius_skills::Skill, bool);

struct PendingApproval {
    args_hash: String,
    tx: oneshot::Sender<(Decision, Option<String>, String)>,
}

pub struct Engine {
    pub store: Store,
    pub paths: Paths,
    pub mcp: Manager,
    pub apps: apps::Apps,
    providers: ProviderFactory,
    helper: Option<PathBuf>,
    live: Mutex<HashMap<Id, Arc<Live>>>,
    events: broadcast::Sender<SessionEvent>,
    approvals: Mutex<HashMap<Id, PendingApproval>>,
    plans: Mutex<HashMap<Id, PlanAnswer>>,
    questions: Mutex<HashMap<Id, oneshot::Sender<String>>>,
    /// One writer per folder at a time (BG-03).
    folders: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
}

impl Engine {
    pub fn new(store: Store, paths: Paths, providers: ProviderFactory, helper: Option<PathBuf>) -> Arc<Engine> {
        Arc::new(Engine {
            store,
            apps: apps::Apps::new(&paths),
            paths,
            mcp: Manager::default(),
            providers,
            helper,
            live: Mutex::default(),
            events: broadcast::channel(4096).0,
            approvals: Mutex::default(),
            plans: Mutex::default(),
            questions: Mutex::default(),
            folders: Mutex::default(),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SessionEvent> {
        self.events.subscribe()
    }

    pub fn config(&self, project: Option<&Path>) -> Result<Loaded> {
        Ok(caius_config::load(&self.paths, project)?)
    }

    /// Store, number and broadcast an event. The lock keeps numbers and order aligned (PRO-03).
    pub(crate) fn emit(&self, session: &str, live: &Live, event: ServerEvent) {
        let mut seq = lock(&live.seq);
        *seq += 1;
        match serde_json::to_string(&event) {
            Ok(s) => {
                if let Err(e) = self.store.add_event(session, *seq, &s) {
                    tracing::warn!("event not stored: {e}");
                }
            }
            Err(e) => tracing::warn!("event not encoded: {e}"),
        }
        let _ = self.events.send(SessionEvent { session: session.into(), seq: *seq, event });
    }

    pub(crate) fn live(&self, s: &Session) -> Result<Arc<Live>> {
        if let Some(l) = lock(&self.live).get(&s.id) {
            return Ok(l.clone());
        }
        let root = match &s.cwd {
            Some(c) => std::fs::canonicalize(c)
                .map_err(|e| EngineError::Invalid(format!("the folder {c} cannot be opened: {e}")))?,
            None => {
                let d = self.paths.data.join("scratch").join(&s.id);
                std::fs::create_dir_all(&d).map_err(StoreError::from)?;
                std::fs::canonicalize(d).map_err(StoreError::from)?
            }
        };
        let cfg = self.config(Some(&root))?.config;
        let tmp = std::env::temp_dir().join(format!("caius-{}", &s.id[..8.min(s.id.len())]));
        std::fs::create_dir_all(&tmp).map_err(StoreError::from)?;
        let ctx = Ctx {
            root,
            seen: Mutex::default(),
            helper: self.helper.clone(),
            extra_write: cfg.sandbox.extra_write.clone(),
            tmp,
            output_cap: cfg.tokens.tool_output_cap,
            max_timeout_s: cfg.limits.command_timeout_max_s,
            strip_env: self.key_env(&cfg)?,
            unchanged_notes: cfg.tokens.unchanged_file_notes,
            background: Arc::new(Background::default()),
            blobs: self.paths.blobs(),
            searxng: cfg.search.searxng_url.clone(),
        };
        let live = Arc::new(Live {
            ctx: Arc::new(ctx),
            level: Mutex::new(cfg.permissions.level),
            allowed: Mutex::default(),
            cancel: Mutex::default(),
            queue: Mutex::default(),
            seq: Mutex::new(self.store.last_event_seq(&s.id)?),
            index: Mutex::default(),
            mapper: Mutex::default(),
            loaded: Mutex::default(),
            system: Mutex::default(),
        });
        Ok(lock(&self.live).entry(s.id.clone()).or_insert(live).clone())
    }

    /// Environment variables that hold Caius's own keys; children never see them (TL-23).
    fn key_env(&self, cfg: &Config) -> Result<Vec<String>> {
        let mut v: Vec<String> = cfg
            .providers
            .values()
            .filter_map(|p| p.api_key_ref.as_deref())
            .chain(self.store.mcp_servers()?.iter().filter_map(|m| m.secret_ref.as_deref()))
            .filter_map(|r| r.strip_prefix("env:").map(str::to_string))
            .collect();
        v.extend(
            self.store
                .mcp_servers()?
                .iter()
                .flat_map(|m| m.headers.values())
                .filter_map(|r| r.strip_prefix("env:").map(str::to_string)),
        );
        v.extend(["ANTHROPIC_API_KEY".into(), "OPENAI_API_KEY".into()]);
        Ok(v)
    }

    // ---- user actions ----

    pub fn create_session(
        &self,
        project: Option<&str>,
        mode: Mode,
        cwd: Option<&str>,
        incognito: bool,
    ) -> Result<Session> {
        let cwd = match (mode, cwd) {
            (Mode::Code, None) => return invalid("code mode needs a folder"),
            (_, Some(c)) => {
                let p = std::fs::canonicalize(c)
                    .map_err(|e| EngineError::Invalid(format!("the folder {c} cannot be opened: {e}")))?;
                if !p.is_dir() {
                    return invalid(format!("{c} is not a folder"));
                }
                Some(p.to_string_lossy().into_owned())
            }
            (Mode::Chat, None) => None,
        };
        // Code memory belongs to the folder's project, which is created on first use.
        let project = match (project, &cwd) {
            (Some(p), _) => Some(p.to_string()),
            (None, Some(c)) if mode == Mode::Code => Some(match self.store.project_for_root(c)? {
                Some(p) => p,
                None => self.store.create_project(
                    &Path::new(c).file_name().map_or(c.clone(), |n| n.to_string_lossy().into_owned()),
                    "",
                    Some(c),
                )?,
            }),
            _ => None,
        };
        Ok(self.store.create_session(project.as_deref(), mode, cwd.as_deref(), incognito)?)
    }

    pub fn interrupt(&self, session: &str) -> bool {
        let Some(l) = lock(&self.live).get(session).cloned() else { return false };
        lock(&l.queue).clear();
        let c = lock(&l.cancel).clone();
        if let Some(c) = &c {
            c.cancel();
        }
        c.is_some()
    }

    pub fn approve(&self, id: &str, decision: Decision, note: Option<String>, args_hash: &str, by: &str) -> Result<()> {
        let mut m = lock(&self.approvals);
        let Some(p) = m.get(id) else {
            return invalid("this request is no longer waiting; it expired or was already answered");
        };
        // POL-11 and REM-12: an answer only counts for the exact arguments that were shown.
        if p.args_hash != args_hash {
            return invalid("the request changed since it was shown; nothing was approved");
        }
        if let Some(p) = m.remove(id) {
            let _ = p.tx.send((decision, note, by.into()));
        }
        Ok(())
    }

    pub fn approve_plan(&self, run: &str, ok: bool, edits: Option<String>) -> Result<()> {
        match lock(&self.plans).remove(run) {
            Some(tx) => {
                let _ = tx.send((ok, edits));
                Ok(())
            }
            None => invalid("no plan is waiting for this run"),
        }
    }

    pub fn answer(&self, id: &str, text: String) -> Result<()> {
        match lock(&self.questions).remove(id) {
            Some(tx) => {
                let _ = tx.send(text);
                Ok(())
            }
            None => invalid("this question is no longer waiting"),
        }
    }

    /// POL-02, POL-04: only a user action reaches this; the model has no tool for it.
    pub fn set_level(&self, session: &str, level: Level, confirm: &str) -> Result<()> {
        if level == Level::Full && confirm != "I understand" {
            return invalid(
                "full access runs every command without asking. Type exactly `I understand` to turn it on for this session.",
            );
        }
        let s = self.store.session(session)?;
        *lock(&self.live(&s)?.level) = level;
        Ok(())
    }
    pub fn level(&self, session: &str) -> Result<Level> {
        let s = self.store.session(session)?;
        let l = *lock(&self.live(&s)?.level);
        Ok(l)
    }

    pub fn delete_session(&self, id: &str) -> Result<()> {
        self.interrupt(id);
        if let Some(l) = lock(&self.live).remove(id) {
            l.ctx.background.stop_all();
            let _ = std::fs::remove_dir_all(&l.ctx.tmp);
        }
        let _ = std::fs::remove_dir_all(self.paths.data.join("scratch").join(id));
        Ok(self.store.delete_session(id)?)
    }

    pub async fn fork(&self, session: &str, at: Option<&str>, worktree: bool) -> Result<Session> {
        let s = self.store.session(session)?;
        let mut cwd = None;
        if worktree {
            let Some(c) = &s.cwd else { return invalid("this session has no folder") };
            let d = self.paths.data.join("worktrees").join(&new_id()[..8]);
            std::fs::create_dir_all(self.paths.data.join("worktrees")).map_err(StoreError::from)?;
            let o = tokio::process::Command::new("git")
                .args(["worktree", "add", "--detach"])
                .arg(&d)
                .current_dir(c)
                .output()
                .await
                .map_err(StoreError::from)?;
            if !o.status.success() {
                return invalid(format!("cannot create a worktree: {}", String::from_utf8_lossy(&o.stderr).trim()));
            }
            cwd = Some(d.to_string_lossy().into_owned());
        }
        Ok(self.store.fork(session, at, cwd.as_deref())?)
    }

    /// Diff of everything since the first checkpoint of the latest run that made one.
    pub async fn diff(&self, session: &str) -> Result<Value> {
        let s = self.store.session(session)?;
        let live = self.live(&s)?;
        let all = self.store.checkpoints(session)?;
        let Some(c) = all.first() else { return Ok(json!({"files":[], "diff":"", "checkpoint":null})) };
        let (k, r) = (c["kind"].as_str().unwrap_or(""), c["reference"].as_str().unwrap_or(""));
        let files = checkpoint::changes(&live.ctx.root, k, r).await?;
        Ok(json!({"files": files, "diff": checkpoint::full_diff(&live.ctx.root, k, r).await?, "checkpoint": c["id"]}))
    }

    pub async fn revert(&self, id: &str, paths: Option<&[String]>, force: bool) -> Result<Value> {
        let (kind, reference, session) = self.store.checkpoint(id)?;
        let s = self.store.session(&session)?;
        let live = self.live(&s)?;
        if lock(&live.cancel).is_some() {
            return invalid("a task is still running in this session; stop it first");
        }
        let root = &live.ctx.root;
        // UND-06: files whose content is not what Caius last saw were touched by someone else.
        let edited: Vec<String> = checkpoint::changes(root, &kind, &reference)
            .await?
            .into_iter()
            .filter(|c| paths.is_none_or(|p| p.contains(&c.path)))
            .filter(|c| {
                let p = root.join(&c.path);
                let known = lock(&live.ctx.seen).get(&p).copied();
                std::fs::read(&p).is_ok_and(|b| known != Some(blake3::hash(&b)))
            })
            .map(|c| c.path)
            .collect();
        if !edited.is_empty() && !force {
            return Ok(
                json!({"reverted": [], "needs_force": edited, "note": "These files hold changes Caius did not write itself (yours, or made by a command). Reverting would discard them."}),
            );
        }
        let done = checkpoint::revert(root, &kind, &reference, paths).await?;
        for p in &done {
            lock(&live.ctx.seen).remove(&root.join(p));
        }
        Ok(
            json!({"reverted": done, "note": "Only files were restored. Effects of commands on networks, databases or installed packages cannot be undone."}),
        )
    }

    pub fn subscribe_from(&self, session: &str, since: i64) -> Result<Vec<SessionEvent>> {
        Ok(self
            .store
            .events_after(session, since)?
            .into_iter()
            .filter_map(|(seq, b)| {
                serde_json::from_str(&b).ok().map(|event| SessionEvent { session: session.into(), seq, event })
            })
            .collect())
    }

    pub fn running(&self) -> Vec<Id> {
        lock(&self.live).iter().filter(|(_, l)| lock(&l.cancel).is_some()).map(|(id, _)| id.clone()).collect()
    }

    pub async fn shutdown(&self) {
        for id in self.running() {
            self.interrupt(&id);
        }
        for l in lock(&self.live).values() {
            l.ctx.background.stop_all();
        }
        self.mcp.stop_all().await;
    }

    // ---- projects and design systems ----

    /// Move a chat into a project, or out of one. Its next message follows the new instructions.
    pub fn set_project(&self, session: &str, project: Option<&str>) -> Result<()> {
        self.store.set_project(session, project)?;
        self.renew_prompts(|s| s.id == session);
        Ok(())
    }
    pub fn set_design(&self, session: &str, design: Option<&str>) -> Result<()> {
        self.store.set_design(session, design)?;
        self.renew_prompts(|s| s.id == session);
        Ok(())
    }
    /// Something in the frozen system prompt of these chats changed, so build it again next time.
    pub fn renew_prompts(&self, which: impl Fn(&Session) -> bool) {
        let live: Vec<(Id, Arc<Live>)> = lock(&self.live).iter().map(|(id, l)| (id.clone(), l.clone())).collect();
        for (id, l) in live {
            if self.store.session(&id).is_ok_and(|s| which(&s)) {
                *lock(&l.system) = None;
            }
        }
    }

    // ---- MCP ----

    pub fn transport(s: &McpServer) -> Result<Transport> {
        // Header values of a web server, or the environment of a local one.
        let values = s
            .headers
            .iter()
            .map(|(k, r)| caius_config::resolve_secret(r).map(|v| (k.clone(), v)))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(match (&s.command, &s.url) {
            (Some(c), _) => Transport::Stdio { command: c.clone(), args: s.args.clone(), env: values },
            (None, Some(u)) => {
                let token = s.secret_ref.as_deref().map(caius_config::resolve_secret).transpose()?;
                Transport::Http { url: u.clone(), token, headers: values }
            }
            _ => return invalid("this MCP server has neither a command nor a URL"),
        })
    }

    /// Start a server, approve its current tools and enable it. Called only for a user action.
    pub async fn mcp_enable(&self, name: &str) -> Result<Vec<ToolSpec>> {
        let mut s = self.store.mcp_server(name)?;
        self.mcp.stop(name).await;
        let cfg = self.config(None)?.config;
        let tools = self.mcp.connect(name, &Self::transport(&s)?, &self.key_env(&cfg)?).await?;
        s.enabled = true;
        s.tools_hash = Some(caius_mcp::tools_hash(&tools));
        self.store.upsert_mcp(&s)?;
        Ok(tools)
    }

    /// Tools of all enabled servers as (server, spec), plus messages for the user.
    pub(crate) async fn mcp_tools(&self, cfg: &Config) -> Result<(Vec<(String, ToolSpec)>, Vec<String>)> {
        let (mut out, mut notes) = (vec![], vec![]);
        for mut s in self.store.mcp_servers()?.into_iter().filter(|s| s.enabled) {
            let tools = match Self::transport(&s) {
                Ok(t) => self.mcp.connect(&s.name, &t, &self.key_env(cfg)?).await.map_err(EngineError::from),
                Err(e) => Err(e),
            };
            match tools {
                Err(e) => notes.push(format!("{e}. Its tools are not available in this run.")),
                Ok(t) if s.tools_hash.as_deref() != Some(&caius_mcp::tools_hash(&t)) => {
                    s.enabled = false;
                    self.store.upsert_mcp(&s)?;
                    self.mcp.stop(&s.name).await;
                    notes.push(format!("MCP server `{}` changed its tool definitions, so it was switched off. Review it and run `caius mcp enable {}` to accept the change.", s.name, s.name));
                }
                Ok(t) => out
                    .extend(t.into_iter().filter(|t| !s.disabled_tools.contains(&t.name)).map(|t| (s.name.clone(), t))),
            }
        }
        Ok((out, notes))
    }

    // ---- skills ----

    /// The skill a message starts with, as in `/review the last change`. Naming it is the user's
    /// consent to load its text; its commands still go through the normal permission checks.
    pub(crate) fn named_skill(&self, project: Option<&Path>, text: &str) -> Result<Option<(String, String)>> {
        let Some(name) = text.trim_start().strip_prefix('/').and_then(|t| t.split_whitespace().next()) else {
            return Ok(None);
        };
        let found = self.skills(project)?.0.into_iter().find(|(s, _)| s.name == name);
        let Some((s, _)) = found else { return Ok(None) };
        let body = s.body().map_err(|e| EngineError::Invalid(e.to_string()))?;
        Ok(Some((
            s.name.clone(),
            format!(
                "The user asked for the skill `{}`. Its folder is {}. Follow it:\n\n{body}",
                s.name,
                s.path.display()
            ),
        )))
    }

    /// Skills with their enabled state. Project skills need approval of their exact files (SK-06).
    pub fn skills(&self, project: Option<&Path>) -> Result<(Vec<SkillState>, Vec<String>)> {
        let (found, errs) = caius_skills::discover(&self.paths.config.join("skills"), project);
        let mut out = vec![];
        for s in found {
            let on = match self.store.skill_enabled(&s.path.to_string_lossy(), &s.hash)? {
                Some(on) => on,
                None => s.origin == caius_skills::Origin::Bundled,
            };
            out.push((s, on));
        }
        Ok((out, errs))
    }
}

impl Engine {
    /// Tools of one enabled server, with whether each is switched on.
    pub async fn mcp_tools_of(&self, name: &str) -> Result<Value> {
        let s = self.store.mcp_server(name)?;
        if !s.enabled {
            return invalid("switch the server on first");
        }
        let cfg = self.config(None)?.config;
        let tools = self.mcp.connect(name, &Self::transport(&s)?, &self.key_env(&cfg)?).await?;
        Ok(json!(tools.iter().map(|t| json!({"name": t.name, "description": clip(&t.description, 200), "enabled": !s.disabled_tools.contains(&t.name)})).collect::<Vec<_>>()))
    }

    /// Files and folders under `path` (default: the project), or a name search.
    pub fn workspace_list(&self, session: &str, path: Option<&str>, query: Option<&str>) -> Result<Value> {
        let s = self.store.session(session)?;
        let live = self.live(&s)?;
        let base = caius_tools::resolve(&live.ctx, path.unwrap_or("."))?.0;
        if !base.is_dir() {
            return invalid("that is not a folder");
        }
        let entries = caius_tools::workspace::list(&live.ctx, &base, query)?;
        Ok(
            json!({"root": live.ctx.root.display().to_string(), "path": caius_tools::rel(&live.ctx, &base), "entries": entries}),
        )
    }

    /// One file, with secrets masked. Credential files are refused.
    pub fn workspace_file(&self, session: &str, path: &str) -> Result<Value> {
        let s = self.store.session(session)?;
        let live = self.live(&s)?;
        let r = caius_tools::workspace::read(&live.ctx, path)?;
        serde_json::to_value(r).map_err(|e| EngineError::Invalid(e.to_string()))
    }

    /// Write an existing, non-credential text file after an explicit user action.
    /// This is deliberately separate from model tool calls, which use the policy engine.
    pub fn workspace_write(&self, session: &str, path: &str, text: &str, confirm: &str) -> Result<Value> {
        if confirm != "I confirm overwrite" {
            return invalid("confirm the exact file overwrite with `I confirm overwrite`");
        }
        let s = self.store.session(session)?;
        let live = self.live(&s)?;
        let (p, inside) = caius_tools::resolve(&live.ctx, path)?;
        if !inside {
            return invalid(format!("{path} is outside the project folder"));
        }
        if !p.is_file() {
            return invalid(format!("{path} is not an existing file"));
        }
        if caius_types::secret::is_secret_path(&p.to_string_lossy()) {
            return invalid("credential files cannot be edited here");
        }
        let old = std::fs::read_to_string(&p).map_err(|e| EngineError::Invalid(format!("cannot read {path}: {e}")))?;
        if !caius_types::secret::redact_tokens(&old).1.is_empty() {
            return invalid("this file contains a credential; refusing to overwrite a redacted copy");
        }
        std::fs::write(&p, text).map_err(|e| EngineError::Invalid(format!("cannot write {path}: {e}")))?;
        lock(&live.ctx.seen).insert(p.clone(), blake3::hash(text.as_bytes()));
        Ok(json!({"path": caius_tools::rel(&live.ctx, &p), "bytes": text.len()}))
    }
}

#[cfg(test)]
mod tests;
