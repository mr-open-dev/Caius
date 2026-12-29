//! SQLite storage, migrations and full-text search.
//!
//! Never run VACUUM on this database: the FTS tables refer to implicit rowids.
#![forbid(unsafe_code)]

use caius_types::*;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter, types::Value as Sql};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("storage: {0}")]
    Io(#[from] std::io::Error),
    #[error("stored data is damaged: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0} not found")]
    NotFound(&'static str),
    #[error("{0}")]
    Invalid(String),
}
pub type Result<T> = std::result::Result<T, StoreError>;

const MIGRATIONS: &[&str] =
    &[include_str!("m1.sql"), include_str!("m2.sql"), include_str!("m3.sql"), include_str!("m4.sql")];
/// Tool results above this many bytes go to blob files (DB-04).
const BLOB_LIMIT: usize = 16 * 1024;

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    blobs: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Session {
    pub id: Id,
    pub project_id: Option<Id>,
    pub mode: Mode,
    pub title: String,
    pub parent_id: Option<Id>,
    pub status: String,
    pub cwd: Option<String>,
    pub incognito: bool,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub updated_at: i64,
    /// The design system the user chose for this chat.
    pub design_id: Option<Id>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Memory {
    pub id: Id,
    pub scope: String,
    pub project_id: Option<Id>,
    pub session_id: Option<Id>,
    pub subject: String,
    pub fact: String,
    pub origin: String,
    pub source_msg: Option<Id>,
    pub superseded_by: Option<Id>,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub use_count: i64,
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServer {
    pub name: String,
    pub transport: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub secret_ref: Option<String>,
    pub enabled: bool,
    pub tools_hash: Option<String>,
    pub disabled_tools: Vec<String>,
    /// Header name to reference (`env:NAME` or `keychain:...`). Values are never stored.
    pub headers: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: Id,
    pub name: String,
    pub public_key: String,
    pub scopes: Vec<String>,
    pub paired_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Routine {
    pub id: Id,
    pub name: String,
    pub cron: String,
    pub prompt: String,
    pub tools: Vec<String>,
    pub cwd: String,
    pub enabled: bool,
    pub run_missed: bool,
    pub last_run_at: Option<i64>,
}

const SESSION_COLS: &str =
    "id, project_id, mode, title, parent_id, status, cwd, incognito, provider, model, updated_at, design_id";
fn session_row(r: &Row) -> rusqlite::Result<Session> {
    Ok(Session {
        id: r.get(0)?,
        project_id: r.get(1)?,
        mode: if r.get::<_, String>(2)? == "code" { Mode::Code } else { Mode::Chat },
        title: r.get(3)?,
        parent_id: r.get(4)?,
        status: r.get(5)?,
        cwd: r.get(6)?,
        incognito: r.get(7)?,
        provider: r.get(8)?,
        model: r.get(9)?,
        updated_at: r.get(10)?,
        design_id: r.get(11)?,
    })
}

const MEM_COLS: &str = "m.id, m.scope, m.project_id, m.session_id, m.subject, m.fact, m.origin, m.source_msg, m.superseded_by, m.created_at, m.last_used_at, m.use_count, m.pinned";
fn mem_row(r: &Row) -> rusqlite::Result<Memory> {
    Ok(Memory {
        id: r.get(0)?,
        scope: r.get(1)?,
        project_id: r.get(2)?,
        session_id: r.get(3)?,
        subject: r.get(4)?,
        fact: r.get(5)?,
        origin: r.get(6)?,
        source_msg: r.get(7)?,
        superseded_by: r.get(8)?,
        created_at: r.get(9)?,
        last_used_at: r.get(10)?,
        use_count: r.get(11)?,
        pinned: r.get(12)?,
    })
}

/// Turn free text into a safe FTS5 OR-query of quoted words. `None` if nothing is searchable.
pub fn fts_query(text: &str) -> Option<String> {
    const STOP: &[&str] = &[
        "the", "and", "for", "you", "are", "this", "that", "with", "what", "how", "can", "please", "was", "is", "to",
        "of", "in", "it", "my", "me", "do", "we", "on", "an", "or", "be",
    ];
    let mut words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 1)
        .map(str::to_lowercase)
        .filter(|w| !STOP.contains(&w.as_str()))
        .collect();
    words.sort();
    words.dedup();
    words.truncate(48);
    (!words.is_empty()).then(|| words.iter().map(|w| format!("\"{w}\"")).collect::<Vec<_>>().join(" OR "))
}

impl Store {
    pub fn open(db: &Path, blobs: &Path) -> Result<Store> {
        std::fs::create_dir_all(blobs)?;
        let mut conn = Connection::open(db)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL; PRAGMA secure_delete = ON; PRAGMA cache_size = -1024;")?;
        let have: usize = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
        if have > MIGRATIONS.len() {
            return Err(StoreError::Invalid(format!(
                "the database is from a newer Caius (schema {have}); this one knows schema {}. Update Caius.",
                MIGRATIONS.len()
            )));
        }
        if have > 0 && have < MIGRATIONS.len() {
            // DB-02: consistent copy before any migration.
            let bak = db.with_extension(format!("v{have}.bak"));
            let _ = std::fs::remove_file(&bak);
            conn.execute("VACUUM INTO ?1", [bak.to_string_lossy()])?;
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(have) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)?;
            tx.commit()?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(db, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(Store { conn: Arc::new(Mutex::new(conn)), blobs: blobs.to_path_buf() })
    }

    fn c(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Run a query and return rows as JSON objects. For listings and exports only.
    fn rows(&self, sql: &str, p: Vec<Sql>) -> Result<Vec<Value>> {
        let c = self.c();
        let mut st = c.prepare(sql)?;
        let names: Vec<String> = st.column_names().map(|s| s.to_string()).collect();
        let out = st
            .query_map(params_from_iter(p), |r| {
                let mut m = Map::new();
                for (i, n) in names.iter().enumerate() {
                    let v = match r.get::<_, Sql>(i)? {
                        Sql::Null => Value::Null,
                        Sql::Integer(i) => json!(i),
                        Sql::Real(f) => json!(f),
                        Sql::Text(s) => json!(s),
                        Sql::Blob(b) => json!(b.len()),
                    };
                    m.insert(n.clone(), v);
                }
                Ok(Value::Object(m))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(out)
    }

    // ---- blobs ----
    pub fn put_blob(&self, data: &[u8]) -> Result<String> {
        let h = blake3::hash(data).to_hex().to_string();
        let p = self.blobs.join(&h);
        if !p.exists() {
            std::fs::write(&p, data)?;
        }
        Ok(h)
    }
    pub fn get_blob(&self, hash: &str) -> Result<Vec<u8>> {
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(StoreError::NotFound("log"));
        }
        std::fs::read(self.blobs.join(hash)).map_err(|_| StoreError::NotFound("log"))
    }

    // ---- sessions ----
    pub fn create_session(
        &self,
        project: Option<&str>,
        mode: Mode,
        cwd: Option<&str>,
        incognito: bool,
    ) -> Result<Session> {
        let (id, now) = (new_id(), now_ms());
        self.c().execute(
            "INSERT INTO session(id, project_id, mode, cwd, incognito, created_at, updated_at) VALUES (?1,?2,?3,?4,?5,?6,?6)",
            params![id, project, mode.as_str(), cwd, incognito, now],
        )?;
        self.session(&id)
    }
    pub fn session(&self, id: &str) -> Result<Session> {
        self.c()
            .query_row(&format!("SELECT {SESSION_COLS} FROM session WHERE id = ?1"), [id], session_row)
            .optional()?
            .ok_or(StoreError::NotFound("session"))
    }
    pub fn list_sessions(&self, query: Option<&str>, limit: u32) -> Result<Vec<Session>> {
        let c = self.c();
        let q = query.and_then(fts_query);
        if query.is_some() && q.is_none() {
            return Ok(vec![]);
        }
        let sql = match q {
            Some(_) => format!(
                "SELECT {SESSION_COLS} FROM session WHERE id IN (SELECT m.session_id FROM block_fts f JOIN block b ON b.rowid=f.rowid JOIN message m ON m.id=b.message_id WHERE block_fts MATCH ?1 AND b.kind != 'context') ORDER BY updated_at DESC LIMIT ?2"
            ),
            None => format!("SELECT {SESSION_COLS} FROM session WHERE ?1 IS NULL ORDER BY updated_at DESC LIMIT ?2"),
        };
        let mut st = c.prepare(&sql)?;
        let r = st.query_map(params![q, limit], session_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(r)
    }
    pub fn set_title(&self, id: &str, title: &str) -> Result<()> {
        self.c().execute("UPDATE session SET title=?2 WHERE id=?1", params![id, title])?;
        Ok(())
    }
    pub fn set_status(&self, id: &str, status: &str) -> Result<()> {
        self.c().execute("UPDATE session SET status=?2, updated_at=?3 WHERE id=?1", params![id, status, now_ms()])?;
        Ok(())
    }
    pub fn set_model(&self, id: &str, provider: &str, model: &str) -> Result<()> {
        self.c().execute("UPDATE session SET provider=?2, model=?3 WHERE id=?1", params![id, provider, model])?;
        Ok(())
    }
    /// DB-06: rows, search entries (by trigger) and blobs no longer referenced.
    pub fn delete_session(&self, id: &str) -> Result<()> {
        self.c().execute("DELETE FROM session WHERE id=?1", [id])?;
        self.sweep_blobs()
    }
    fn sweep_blobs(&self) -> Result<()> {
        let used: std::collections::HashSet<String> = {
            let c = self.c();
            let mut st = c.prepare("SELECT DISTINCT full_ref FROM block WHERE full_ref IS NOT NULL")?;
            st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        // Recent blobs may belong to a run whose message is not written yet.
        let recent = std::time::Duration::from_secs(3600);
        for e in std::fs::read_dir(&self.blobs)?.flatten() {
            let young =
                e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|a| a < recent);
            let running = young && self.any_running()?;
            if !used.contains(e.file_name().to_string_lossy().as_ref()) && !running {
                let _ = std::fs::remove_file(e.path());
            }
        }
        Ok(())
    }
    fn any_running(&self) -> Result<bool> {
        Ok(self.c().query_row("SELECT EXISTS(SELECT 1 FROM session WHERE status='running')", [], |r| r.get(0))?)
    }

    // ---- messages ----
    pub fn add_message(&self, session: &str, role: Role, blocks: &[Block]) -> Result<Message> {
        let refs: Vec<Option<String>> = blocks
            .iter()
            .map(|b| match b {
                Block::ToolResult { content, .. } if content.len() > BLOB_LIMIT => {
                    self.put_blob(content.as_bytes()).map(Some)
                }
                Block::Image { data, .. } => self.put_blob(data.as_bytes()).map(Some),
                _ => Ok(None),
            })
            .collect::<Result<_>>()?;
        let mut c = self.c();
        let tx = c.transaction()?;
        let seq: i64 =
            tx.query_row("SELECT COALESCE(MAX(seq),0)+1 FROM message WHERE session_id=?1", [session], |r| r.get(0))?;
        let (id, now) = (new_id(), now_ms());
        tx.execute("INSERT INTO message VALUES (?1,?2,?3,?4,?5)", params![id, session, seq, role.as_str(), now])?;
        for (i, (b, full)) in blocks.iter().zip(refs).enumerate() {
            let mut v = serde_json::to_value(b)?;
            if full.is_some() {
                // The row keeps a searchable preview; the blob has everything.
                for key in ["content", "data"] {
                    if let Some(Value::String(s)) = v.get_mut(key) {
                        s.truncate(clip(s, if key == "data" { 0 } else { 2000 }).len());
                    }
                }
            }
            tx.execute(
                "INSERT INTO block VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![new_id(), id, i as i64, b.kind(), v.to_string(), full, b.token_estimate()],
            )?;
        }
        tx.execute("UPDATE session SET updated_at=?2 WHERE id=?1", params![session, now])?;
        tx.commit()?;
        Ok(Message { id, seq, role, blocks: blocks.to_vec(), created_at: now })
    }

    pub fn messages(&self, session: &str) -> Result<Vec<Message>> {
        type Raw = (String, i64, String, i64, Option<String>, Option<String>);
        let raw: Vec<Raw> = {
            let c = self.c();
            let mut st = c.prepare(
                "SELECT m.id, m.seq, m.role, m.created_at, b.body, b.full_ref FROM message m LEFT JOIN block b ON b.message_id=m.id WHERE m.session_id=?1 ORDER BY m.seq, b.idx",
            )?;
            st.query_map([session], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut out: Vec<Message> = vec![];
        for (id, seq, role, created_at, body, full) in raw {
            if out.last().is_none_or(|m| m.id != id) {
                out.push(Message { id, seq, role: Role::parse(&role), blocks: vec![], created_at });
            }
            let Some(body) = body else { continue };
            let mut b: Block = serde_json::from_str(&body)?;
            if let Some(h) = full
                && let Ok(bytes) = self.get_blob(&h)
            {
                match &mut b {
                    Block::ToolResult { content, .. } => *content = String::from_utf8_lossy(&bytes).into_owned(),
                    Block::Image { data, .. } => *data = String::from_utf8_lossy(&bytes).into_owned(),
                    _ => {}
                }
            }
            if let Some(m) = out.last_mut() {
                m.blocks.push(b);
            }
        }
        Ok(out)
    }

    /// FRK-01: copy history up to and including `at` into a new session.
    pub fn fork(&self, session: &str, at: Option<&str>, cwd: Option<&str>) -> Result<Session> {
        let s = self.session(session)?;
        let msgs = self.messages(session)?;
        let end = match at {
            Some(id) => msgs.iter().position(|m| m.id == id).ok_or(StoreError::NotFound("message"))? + 1,
            None => msgs.len(),
        };
        let new = self.create_session(s.project_id.as_deref(), s.mode, cwd.or(s.cwd.as_deref()), s.incognito)?;
        for m in &msgs[..end] {
            // Sequence numbers restart at 1 without gaps, so summaries stay valid.
            self.add_message(&new.id, m.role, &m.blocks)?;
        }
        self.c().execute(
            "UPDATE session SET parent_id=?2, fork_point=?3, title=?4, provider=?5, model=?6, design_id=?7 WHERE id=?1",
            params![new.id, session, at, format!("{} (fork)", s.title), s.provider, s.model, s.design_id],
        )?;
        self.session(&new.id)
    }

    // ---- events ----
    pub fn add_event(&self, session: &str, seq: i64, body: &str) -> Result<()> {
        self.c().prepare_cached("INSERT INTO event VALUES (?1,?2,?3)")?.execute(params![session, seq, body])?;
        Ok(())
    }
    pub fn last_event_seq(&self, session: &str) -> Result<i64> {
        Ok(self.c().query_row("SELECT COALESCE(MAX(seq),0) FROM event WHERE session_id=?1", [session], |r| r.get(0))?)
    }
    pub fn events_after(&self, session: &str, seq: i64) -> Result<Vec<(i64, String)>> {
        let c = self.c();
        let mut st = c.prepare("SELECT seq, body FROM event WHERE session_id=?1 AND seq>?2 ORDER BY seq")?;
        let r =
            st.query_map(params![session, seq], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(r)
    }

    // ---- runs ----
    pub fn create_run(&self, session: &str, goal: &str) -> Result<Id> {
        let id = new_id();
        self.c().execute(
            "INSERT INTO run(id, session_id, state, goal, started_at) VALUES (?1,?2,'queued',?3,?4)",
            params![id, session, goal, now_ms()],
        )?;
        Ok(id)
    }
    pub fn set_run_state(&self, run: &str, s: RunState) -> Result<()> {
        self.c().execute(
            "UPDATE run SET state=?2, ended_at=CASE WHEN ?3 THEN ?4 ELSE ended_at END WHERE id=?1",
            params![run, s.as_str(), s.is_final(), now_ms()],
        )?;
        Ok(())
    }
    pub fn finish_run(&self, run: &str, reason: &str, evidence: &Value) -> Result<()> {
        self.c().execute(
            "UPDATE run SET stop_reason=?2, evidence=?3 WHERE id=?1",
            params![run, reason, evidence.to_string()],
        )?;
        Ok(())
    }
    pub fn set_run_plan(&self, run: &str, plan: &Plan) -> Result<()> {
        self.c().execute("UPDATE run SET plan=?2 WHERE id=?1", params![run, serde_json::to_string(plan)?])?;
        Ok(())
    }
    pub fn runs(&self, session: &str) -> Result<Vec<Value>> {
        self.rows("SELECT * FROM run WHERE session_id=?1 ORDER BY started_at", vec![session.to_string().into()])
    }
    /// PRO-08: runs cut off by a restart are marked, never silently resumed.
    pub fn recover(&self) -> Result<usize> {
        let c = self.c();
        let n = c.execute(
            "UPDATE run SET state='interrupted', stop_reason='daemon restarted', ended_at=?1 WHERE state NOT IN ('done','failed','cancelled','interrupted','limit_reached')",
            [now_ms()],
        )?;
        c.execute("UPDATE session SET status='idle' WHERE status!='idle'", [])?;
        c.execute(
            "UPDATE approval SET state='rejected', decided_by='restart', decided_at=?1 WHERE state='pending'",
            [now_ms()],
        )?;
        Ok(n)
    }

    // ---- approvals ----
    pub fn add_approval(&self, a: &ApprovalView) -> Result<()> {
        self.c().execute(
            "INSERT INTO approval(id, run_id, tool, summary, detail, risk, created_at, expires_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![a.id, a.run, a.tool, a.summary, a.detail, a.risk.as_str(), now_ms(), a.expires_at],
        )?;
        Ok(())
    }
    pub fn resolve_approval(&self, id: &str, state: &str, by: &str) -> Result<()> {
        self.c().execute(
            "UPDATE approval SET state=?2, decided_by=?3, decided_at=?4 WHERE id=?1",
            params![id, state, by, now_ms()],
        )?;
        Ok(())
    }

    // ---- checkpoints ----
    pub fn add_checkpoint(&self, id: &str, run: &str, kind: &str, reference: &str) -> Result<()> {
        self.c()
            .execute("INSERT INTO checkpoint VALUES (?1,?2,?3,?4,?5)", params![id, run, kind, reference, now_ms()])?;
        Ok(())
    }
    pub fn checkpoints(&self, session: &str) -> Result<Vec<Value>> {
        self.rows(
            "SELECT c.*, r.goal FROM checkpoint c JOIN run r ON r.id=c.run_id WHERE r.session_id=?1 ORDER BY c.created_at DESC, c.rowid DESC",
            vec![session.to_string().into()],
        )
    }
    /// (kind, reference, session id)
    pub fn checkpoint(&self, id: &str) -> Result<(String, String, Id)> {
        self.c()
            .query_row(
                "SELECT c.kind, c.reference, r.session_id FROM checkpoint c JOIN run r ON r.id=c.run_id WHERE c.id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or(StoreError::NotFound("checkpoint"))
    }

    // ---- trust ----
    pub fn set_trusted(&self, path: &str, trusted: bool) -> Result<()> {
        if trusted {
            self.c().execute("INSERT OR REPLACE INTO trusted_folder VALUES (?1,?2)", params![path, now_ms()])?;
        } else {
            self.c().execute("DELETE FROM trusted_folder WHERE path=?1", [path])?;
        }
        Ok(())
    }
    pub fn is_trusted(&self, path: &str) -> Result<bool> {
        Ok(self.c().query_row("SELECT EXISTS(SELECT 1 FROM trusted_folder WHERE path=?1)", [path], |r| r.get(0))?)
    }

    // ---- memory ----
    pub fn insert_memory(&self, m: &Memory) -> Result<()> {
        self.c().execute(
            "INSERT INTO memory(id, scope, project_id, session_id, subject, fact, origin, source_msg, confidence, created_at, pinned) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![m.id, m.scope, m.project_id, m.session_id, m.subject, m.fact, m.origin, m.source_msg, if m.origin == "model_inferred" { "inferred" } else { "stated" }, m.created_at, m.pinned],
        )?;
        Ok(())
    }
    /// Mark active facts with the same subject and scope as replaced by `new` (MEM-09).
    pub fn supersede(&self, new: &Memory) -> Result<Vec<Id>> {
        let c = self.c();
        let mut st = c.prepare(
            "UPDATE memory SET superseded_by=?1 WHERE id!=?1 AND superseded_by IS NULL AND lower(subject)=lower(?2) AND scope=?3 AND project_id IS ?4 AND session_id IS ?5 RETURNING id",
        )?;
        let r = st
            .query_map(params![new.id, new.subject, new.scope, new.project_id, new.session_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(r)
    }
    pub fn memory(&self, id: &str) -> Result<Memory> {
        self.c()
            .query_row(&format!("SELECT {MEM_COLS} FROM memory m WHERE m.id=?1"), [id], mem_row)
            .optional()?
            .ok_or(StoreError::NotFound("memory"))
    }
    pub fn memories(&self, project: Option<&str>, history: bool) -> Result<Vec<Memory>> {
        let c = self.c();
        let mut st = c.prepare(&format!(
            "SELECT {MEM_COLS} FROM memory m WHERE (?1 IS NULL OR m.project_id IS ?1 OR m.scope='global') AND (?2 OR m.superseded_by IS NULL) ORDER BY m.pinned DESC, m.created_at DESC"
        ))?;
        let r = st.query_map(params![project, history], mem_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(r)
    }
    /// Active facts visible to a session that match `query` or are pinned, with text rank (higher is better).
    pub fn memory_candidates(
        &self,
        query: &str,
        project: Option<&str>,
        session: Option<&str>,
    ) -> Result<Vec<(Memory, f64)>> {
        let q = fts_query(query).unwrap_or_else(|| "\"\"".into());
        let c = self.c();
        let scope = "m.superseded_by IS NULL AND (m.scope='global' OR (m.scope='project' AND m.project_id IS ?2) OR (m.scope='session' AND m.session_id IS ?3))";
        let mut st = c.prepare(&format!(
            "SELECT {MEM_COLS}, -bm25(memory_fts, 2.0, 1.0) FROM memory_fts JOIN memory m ON m.rowid=memory_fts.rowid WHERE memory_fts MATCH ?1 AND {scope} \
             UNION ALL SELECT {MEM_COLS}, 0.0 FROM memory m WHERE m.pinned=1 AND ?1 IS NOT NULL AND {scope}"
        ))?;
        let all: Vec<(Memory, f64)> = st
            .query_map(params![q, project, session], |r| Ok((mem_row(r)?, r.get(13)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut out: Vec<(Memory, f64)> = vec![];
        for (m, s) in all {
            if !out.iter().any(|(o, _)| o.id == m.id) {
                out.push((m, s));
            }
        }
        Ok(out)
    }
    pub fn touch_memories(&self, ids: &[Id]) -> Result<()> {
        let c = self.c();
        for id in ids {
            c.execute("UPDATE memory SET use_count=use_count+1, last_used_at=?2 WHERE id=?1", params![id, now_ms()])?;
        }
        Ok(())
    }
    pub fn update_memory(&self, id: &str, fact: &str) -> Result<()> {
        self.changed(self.c().execute("UPDATE memory SET fact=?2 WHERE id=?1", params![id, fact])?, "memory")
    }
    pub fn pin_memory(&self, id: &str, pinned: bool) -> Result<()> {
        self.changed(self.c().execute("UPDATE memory SET pinned=?2 WHERE id=?1", params![id, pinned])?, "memory")
    }
    /// Removes the fact and the older versions it replaced (MEM-07).
    pub fn forget_memory(&self, id: &str) -> Result<()> {
        let n = self.c().execute(
            "WITH RECURSIVE chain(id) AS (SELECT ?1 UNION SELECT m.id FROM memory m JOIN chain ON m.superseded_by=chain.id) DELETE FROM memory WHERE id IN chain",
            [id],
        )?;
        self.changed(n, "memory")
    }
    fn changed(&self, n: usize, what: &'static str) -> Result<()> {
        if n == 0 { Err(StoreError::NotFound(what)) } else { Ok(()) }
    }

    // ---- decisions ----
    pub fn add_decision(
        &self,
        project: Option<&str>,
        topic: &str,
        choice: &str,
        status: &str,
        reason: &str,
    ) -> Result<Id> {
        let id = new_id();
        let c = self.c();
        if status == "chosen" {
            c.execute("UPDATE decision SET status='replaced' WHERE status='chosen' AND lower(topic)=lower(?1) AND project_id IS ?2", params![topic, project])?;
        }
        c.execute(
            "INSERT INTO decision VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![id, project, topic, choice, status, reason, now_ms()],
        )?;
        Ok(id)
    }
    pub fn decisions(&self, project: Option<&str>) -> Result<Vec<Value>> {
        self.rows(
            "SELECT * FROM decision WHERE project_id IS ?1 OR project_id IS NULL ORDER BY created_at DESC LIMIT 200",
            vec![project.map(str::to_string).into()],
        )
    }

    // ---- projects ----
    pub fn create_project(&self, name: &str, instructions: &str, root: Option<&str>) -> Result<Id> {
        let (id, now) = (new_id(), now_ms());
        self.c().execute(
            "INSERT INTO project(id,name,root_path,instructions,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?5)",
            params![id, name, root, instructions, now],
        )?;
        Ok(id)
    }
    /// All projects, the last used first, with the number of their chats and files.
    pub fn projects(&self) -> Result<Vec<Value>> {
        self.rows(
            "SELECT p.*, (SELECT count(*) FROM session WHERE project_id=p.id) AS chats, \
             (SELECT count(DISTINCT name) FROM project_file WHERE project_id=p.id) AS files, \
             max(p.updated_at, coalesce((SELECT max(updated_at) FROM session WHERE project_id=p.id), 0)) AS active_at \
             FROM project p WHERE archived_at IS NULL ORDER BY active_at DESC",
            vec![],
        )
    }
    pub fn project_file_names(&self, id: &str) -> Result<Vec<String>> {
        let c = self.c();
        let mut st = c.prepare("SELECT DISTINCT name FROM project_file WHERE project_id=?1 ORDER BY name")?;
        let r = st.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(r)
    }
    pub fn project_sessions(&self, id: &str) -> Result<Vec<Session>> {
        let c = self.c();
        let mut st = c.prepare(&format!(
            "SELECT {SESSION_COLS} FROM session WHERE project_id=?1 ORDER BY updated_at DESC LIMIT 500"
        ))?;
        let r = st.query_map([id], session_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(r)
    }
    /// Change what is given and keep the rest.
    pub fn update_project(&self, id: &str, name: Option<&str>, instructions: Option<&str>) -> Result<()> {
        let n = self.c().execute(
            "UPDATE project SET name=coalesce(?2, name), instructions=coalesce(?3, instructions), updated_at=?4 WHERE id=?1",
            params![id, name, instructions, now_ms()],
        )?;
        self.changed(n, "project")
    }
    pub fn remove_project_file(&self, project: &str, name: &str) -> Result<()> {
        let n = self.c().execute("DELETE FROM project_file WHERE project_id=?1 AND name=?2", params![project, name])?;
        self.changed(n, "file")
    }
    /// Move a chat into a project, or out of one.
    pub fn set_project(&self, session: &str, project: Option<&str>) -> Result<()> {
        let n = self.c().execute("UPDATE session SET project_id=?2 WHERE id=?1", params![session, project])?;
        self.changed(n, "session")
    }

    // ---- design systems ----
    pub fn designs(&self) -> Result<Vec<Value>> {
        self.rows("SELECT id, name, rules, updated_at FROM design ORDER BY lower(name)", vec![])
    }
    /// (name, rules)
    pub fn design(&self, id: &str) -> Result<(String, String)> {
        self.c()
            .query_row("SELECT name, rules FROM design WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .ok_or(StoreError::NotFound("design system"))
    }
    /// Add a design system, or replace the one with this id.
    pub fn save_design(&self, id: Option<&str>, name: &str, rules: &str) -> Result<Id> {
        let now = now_ms();
        if let Some(id) = id {
            let n = self.c().execute(
                "UPDATE design SET name=?2, rules=?3, updated_at=?4 WHERE id=?1",
                params![id, name, rules, now],
            )?;
            return self.changed(n, "design system").map(|()| id.to_string());
        }
        let id = new_id();
        self.c().execute("INSERT INTO design VALUES (?1,?2,?3,?4,?4)", params![id, name, rules, now])?;
        Ok(id)
    }
    /// Chats that use it go on without one.
    pub fn delete_design(&self, id: &str) -> Result<()> {
        let n = self.c().execute("DELETE FROM design WHERE id=?1", [id])?;
        self.changed(n, "design system")
    }
    pub fn set_design(&self, session: &str, design: Option<&str>) -> Result<()> {
        let n = self.c().execute("UPDATE session SET design_id=?2 WHERE id=?1", params![session, design])?;
        self.changed(n, "session")
    }
    pub fn project_for_root(&self, root: &str) -> Result<Option<Id>> {
        Ok(self.c().query_row("SELECT id FROM project WHERE root_path=?1", [root], |r| r.get(0)).optional()?)
    }
    pub fn project_instructions(&self, id: &str) -> Result<String> {
        self.c()
            .query_row("SELECT instructions FROM project WHERE id=?1", [id], |r| r.get(0))
            .optional()?
            .ok_or(StoreError::NotFound("project"))
    }
    /// PJ-03: store in overlapping line chunks indexed by FTS5. Replaces a file of the same name.
    pub fn add_project_file(&self, project: &str, name: &str, text: &str) -> Result<usize> {
        let mut c = self.c();
        let tx = c.transaction()?;
        tx.execute("DELETE FROM project_file WHERE project_id=?1 AND name=?2", params![project, name])?;
        let lines: Vec<&str> = text.lines().collect();
        let mut n = 0;
        let mut start = 0;
        while start < lines.len() {
            let end = (start + 40).min(lines.len());
            tx.execute(
                "INSERT INTO project_file(project_id,name,idx,body) VALUES (?1,?2,?3,?4)",
                params![project, name, start as i64 + 1, lines[start..end].join("\n")],
            )?;
            n += 1;
            if end == lines.len() {
                break;
            }
            start = end - 5;
        }
        tx.commit()?;
        Ok(n)
    }
    /// (file name, first line, text)
    pub fn search_project_files(&self, project: &str, query: &str, limit: u32) -> Result<Vec<(String, i64, String)>> {
        let Some(q) = fts_query(query) else { return Ok(vec![]) };
        let c = self.c();
        let mut st = c.prepare("SELECT p.name, p.idx, p.body FROM project_file_fts f JOIN project_file p ON p.id=f.rowid WHERE project_file_fts MATCH ?1 AND p.project_id=?2 ORDER BY rank LIMIT ?3")?;
        let r = st
            .query_map(params![q, project, limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(r)
    }
    /// PJ-06: exact counts of what deletion removes.
    pub fn project_contents(&self, id: &str) -> Result<Value> {
        self.rows(
            "SELECT p.name, (SELECT count(*) FROM session WHERE project_id=p.id) AS sessions, (SELECT count(*) FROM memory WHERE project_id=p.id) AS memories, (SELECT count(*) FROM decision WHERE project_id=p.id) AS decisions, (SELECT count(DISTINCT name) FROM project_file WHERE project_id=p.id) AS files FROM project p WHERE p.id=?1",
            vec![id.to_string().into()],
        )?
        .pop()
        .ok_or(StoreError::NotFound("project"))
    }
    pub fn delete_project(&self, id: &str) -> Result<()> {
        self.c().execute("DELETE FROM project WHERE id=?1", [id])?;
        self.sweep_blobs()
    }

    // ---- MCP ----
    pub fn upsert_mcp(&self, s: &McpServer) -> Result<()> {
        self.c().execute(
            "INSERT INTO mcp_server(id,name,transport,command,args_json,url,secret_ref,enabled,tools_hash,disabled_tools,headers_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11) \
             ON CONFLICT(name) DO UPDATE SET transport=?3, command=?4, args_json=?5, url=?6, secret_ref=?7, enabled=?8, tools_hash=?9, disabled_tools=?10, headers_json=?11",
            params![new_id(), s.name, s.transport, s.command, serde_json::to_string(&s.args)?, s.url, s.secret_ref, s.enabled, s.tools_hash, serde_json::to_string(&s.disabled_tools)?, serde_json::to_string(&s.headers)?],
        )?;
        Ok(())
    }
    pub fn mcp_servers(&self) -> Result<Vec<McpServer>> {
        let c = self.c();
        let mut st = c.prepare("SELECT name,transport,command,args_json,url,secret_ref,enabled,tools_hash,disabled_tools,headers_json FROM mcp_server ORDER BY name")?;
        let r = st
            .query_map([], |r| {
                Ok(McpServer {
                    name: r.get(0)?,
                    transport: r.get(1)?,
                    command: r.get(2)?,
                    args: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(),
                    url: r.get(4)?,
                    secret_ref: r.get(5)?,
                    enabled: r.get(6)?,
                    tools_hash: r.get(7)?,
                    disabled_tools: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default(),
                    headers: serde_json::from_str(&r.get::<_, String>(9)?).unwrap_or_default(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(r)
    }
    pub fn mcp_server(&self, name: &str) -> Result<McpServer> {
        self.mcp_servers()?.into_iter().find(|s| s.name == name).ok_or(StoreError::NotFound("MCP server"))
    }
    pub fn remove_mcp(&self, name: &str) -> Result<()> {
        self.changed(self.c().execute("DELETE FROM mcp_server WHERE name=?1", [name])?, "MCP server")
    }

    // ---- skills ----
    /// Enabled only while the files still hash to what the user approved.
    pub fn skill_enabled(&self, path: &str, hash: &str) -> Result<Option<bool>> {
        Ok(self
            .c()
            .query_row("SELECT enabled, hash FROM skill_state WHERE path=?1", [path], |r| {
                Ok(r.get::<_, bool>(0)? && r.get::<_, String>(1)? == hash)
            })
            .optional()?)
    }
    pub fn set_skill(
        &self,
        name: &str,
        path: &str,
        hash: &str,
        enabled: bool,
        source: Option<&str>,
        commit: Option<&str>,
    ) -> Result<()> {
        self.c().execute(
            "INSERT INTO skill_state VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(path) DO UPDATE SET hash=?3, enabled=?4, source=COALESCE(?5,source), commit_id=COALESCE(?6,commit_id)",
            params![name, path, hash, enabled, source, commit],
        )?;
        Ok(())
    }
    pub fn remove_skill(&self, path: &str) -> Result<()> {
        self.c().execute("DELETE FROM skill_state WHERE path=?1", [path])?;
        Ok(())
    }

    // ---- devices ----
    pub fn add_device(&self, name: &str, key: &str, scopes: &[String]) -> Result<Id> {
        let id = new_id();
        self.c().execute(
            "INSERT INTO device(id,name,public_key,scopes,paired_at) VALUES (?1,?2,?3,?4,?5) ON CONFLICT(public_key) DO UPDATE SET name=?2, scopes=?4, paired_at=?5, revoked_at=NULL",
            params![id, name, key, serde_json::to_string(scopes)?, now_ms()],
        )?;
        Ok(self.c().query_row("SELECT id FROM device WHERE public_key=?1", [key], |r| r.get(0))?)
    }
    pub fn devices(&self) -> Result<Vec<Device>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id,name,public_key,scopes,paired_at,last_seen_at,revoked_at FROM device ORDER BY paired_at",
        )?;
        let r = st
            .query_map([], |r| {
                Ok(Device {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    public_key: r.get(2)?,
                    scopes: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(),
                    paired_at: r.get(4)?,
                    last_seen_at: r.get(5)?,
                    revoked_at: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(r)
    }
    /// The device with this key if paired and not revoked (REM-03).
    pub fn active_device(&self, key: &str) -> Result<Option<Device>> {
        let d = self.devices()?.into_iter().find(|d| d.public_key == key && d.revoked_at.is_none());
        if let Some(d) = &d {
            self.c().execute("UPDATE device SET last_seen_at=?2 WHERE id=?1", params![d.id, now_ms()])?;
        }
        Ok(d)
    }
    pub fn revoke_device(&self, id: &str) -> Result<()> {
        self.changed(self.c().execute("UPDATE device SET revoked_at=?2 WHERE id=?1", params![id, now_ms()])?, "device")
    }

    // ---- routines ----
    pub fn add_routine(&self, r: &Routine) -> Result<()> {
        self.c().execute(
            "INSERT INTO routine(id,name,trigger_kind,trigger_spec,prompt,permissions,enabled,last_run_at,cwd,run_missed) VALUES (?1,?2,'cron',?3,?4,?5,?6,?7,?8,?9)",
            params![r.id, r.name, r.cron, r.prompt, serde_json::to_string(&r.tools)?, r.enabled, r.last_run_at, r.cwd, r.run_missed],
        )?;
        Ok(())
    }
    pub fn routines(&self) -> Result<Vec<Routine>> {
        let c = self.c();
        let mut st = c.prepare("SELECT id,name,trigger_spec,prompt,permissions,cwd,enabled,run_missed,last_run_at FROM routine ORDER BY name")?;
        let r = st
            .query_map([], |r| {
                Ok(Routine {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    cron: r.get(2)?,
                    prompt: r.get(3)?,
                    tools: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
                    cwd: r.get(5)?,
                    enabled: r.get(6)?,
                    run_missed: r.get(7)?,
                    last_run_at: r.get(8)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(r)
    }
    pub fn enable_routine(&self, id: &str, on: bool) -> Result<()> {
        // Enabling starts the clock now, so an old schedule does not fire at once.
        self.changed(
            self.c().execute("UPDATE routine SET enabled=?2, last_run_at=?3 WHERE id=?1", params![id, on, now_ms()])?,
            "routine",
        )
    }
    pub fn mark_routine(&self, id: &str, at: i64) -> Result<()> {
        self.c().execute("UPDATE routine SET last_run_at=?2 WHERE id=?1", params![id, at])?;
        Ok(())
    }
    pub fn start_routine_run(&self, routine: &str, session: &str) -> Result<Id> {
        let id = new_id();
        self.c().execute(
            "INSERT INTO routine_run(id,routine_id,session_id,started_at) VALUES (?1,?2,?3,?4)",
            params![id, routine, session, now_ms()],
        )?;
        Ok(id)
    }
    pub fn end_routine_run(&self, id: &str, result: &str) -> Result<()> {
        self.c().execute("UPDATE routine_run SET ended_at=?2, result=?3 WHERE id=?1", params![id, now_ms(), result])?;
        Ok(())
    }
    pub fn routine_history(&self, id: &str) -> Result<Vec<Value>> {
        self.rows(
            "SELECT * FROM routine_run WHERE routine_id=?1 ORDER BY started_at DESC LIMIT 100",
            vec![id.to_string().into()],
        )
    }

    // ---- usage ----
    pub fn add_usage(
        &self,
        run: Option<&str>,
        provider: &str,
        model: &str,
        u: &Usage,
        cost: Option<i64>,
    ) -> Result<()> {
        self.c().execute(
            "INSERT INTO usage VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                new_id(),
                run,
                provider,
                model,
                u.input_tokens as i64,
                u.cache_write as i64,
                u.cache_read as i64,
                u.output_tokens as i64,
                cost,
                u.estimated,
                now_ms()
            ],
        )?;
        Ok(())
    }
    /// Totals per model for the last 30 days, or for one session. `unpriced` counts calls with unknown cost.
    pub fn usage_summary(&self, session: Option<&str>) -> Result<Vec<Value>> {
        self.rows(
            "SELECT u.provider, u.model, count(*) AS calls, sum(u.input_tokens) AS input, sum(u.cache_write) AS cache_write, sum(u.cache_read) AS cache_read, sum(u.output_tokens) AS output, sum(u.cost_micros) AS cost_micros, sum(u.cost_micros IS NULL) AS unpriced, max(u.estimated) AS estimated \
             FROM usage u LEFT JOIN run r ON r.id=u.run_id WHERE (?1 IS NULL AND u.created_at > ?2) OR r.session_id = ?1 GROUP BY u.provider, u.model ORDER BY calls DESC",
            vec![session.map(str::to_string).into(), (now_ms() - 30 * 86_400_000).into()],
        )
    }

    // ---- artifacts ----
    pub fn add_artifact(&self, session: &str, name: &str, kind: &str, body: &str) -> Result<(Id, i64)> {
        let c = self.c();
        let v: i64 = c.query_row(
            "SELECT COALESCE(MAX(version),0)+1 FROM artifact WHERE session_id=?1 AND name=?2",
            params![session, name],
            |r| r.get(0),
        )?;
        let id = new_id();
        c.execute(
            "INSERT INTO artifact VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![id, session, name, kind, v, body, now_ms()],
        )?;
        Ok((id, v))
    }
    pub fn artifacts(&self, session: &str) -> Result<Vec<Value>> {
        self.rows("SELECT id,name,kind,version,created_at,length(body) AS size FROM artifact WHERE session_id=?1 ORDER BY name, version", vec![session.to_string().into()])
    }
    /// The newest version of every artifact, the latest first. Private chats keep theirs to themselves.
    pub fn all_artifacts(&self) -> Result<Vec<Value>> {
        self.rows(
            "SELECT a.id, a.name, a.kind, a.version, a.created_at, a.session_id, s.title AS chat FROM artifact a JOIN session s ON s.id=a.session_id \
             WHERE NOT s.incognito AND a.version=(SELECT max(version) FROM artifact b WHERE b.session_id=a.session_id AND b.name=a.name) \
             ORDER BY a.created_at DESC, a.name LIMIT 200",
            vec![],
        )
    }
    pub fn artifact(&self, id: &str) -> Result<Value> {
        self.rows("SELECT * FROM artifact WHERE id=?1", vec![id.to_string().into()])?
            .pop()
            .ok_or(StoreError::NotFound("artifact"))
    }

    /// DB-05: write everything as JSON, plus chats as Markdown.
    pub fn export_all(&self, dir: &Path) -> Result<usize> {
        std::fs::create_dir_all(dir.join("chats"))?;
        for t in [
            "project",
            "design",
            "session",
            "memory",
            "decision",
            "mcp_server",
            "device",
            "routine",
            "routine_run",
            "usage",
            "artifact",
            "checkpoint",
            "run",
            "approval",
            "project_file",
        ] {
            let rows = self.rows(&format!("SELECT * FROM {t}"), vec![])?;
            std::fs::write(dir.join(format!("{t}.json")), serde_json::to_string_pretty(&rows)?)?;
        }
        let sessions = self.list_sessions(None, u32::MAX)?;
        for s in &sessions {
            let msgs = self.messages(&s.id)?;
            let mut md =
                format!("# {}\n\nMode: {}\n", if s.title.is_empty() { "Untitled" } else { &s.title }, s.mode.as_str());
            for m in &msgs {
                let t = m.text();
                if !t.is_empty() {
                    md.push_str(&format!("\n## {}\n\n{t}\n", m.role.as_str()));
                }
            }
            std::fs::write(dir.join("chats").join(format!("{}.md", s.id)), md)?;
            std::fs::write(dir.join("chats").join(format!("{}.json", s.id)), serde_json::to_string_pretty(&msgs)?)?;
        }
        Ok(sessions.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("t.db"), &d.path().join("blobs")).unwrap();
        (d, s)
    }
    fn text(t: &str) -> Vec<Block> {
        vec![Block::Text { text: t.into() }]
    }

    #[test]
    fn migrates_v1_with_backup_and_keeps_data() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("t.db");
        {
            let c = Connection::open(&db).unwrap();
            c.execute_batch(MIGRATIONS[0]).unwrap();
            c.execute_batch("PRAGMA user_version=1; INSERT INTO session(id,mode,title,created_at,updated_at) VALUES('a','chat','old',1,1);").unwrap();
        }
        let s = Store::open(&db, &d.path().join("blobs")).unwrap();
        assert_eq!(s.session("a").unwrap().title, "old");
        assert!(d.path().join("t.v1.bak").exists());
    }

    #[test]
    fn fts_stays_in_sync_on_insert_and_delete() {
        let (_d, s) = store();
        let a = s.create_session(None, Mode::Chat, None, false).unwrap();
        s.add_message(&a.id, Role::User, &text("the zebra crossing")).unwrap();
        assert_eq!(s.list_sessions(Some("zebra"), 10).unwrap().len(), 1);
        assert!(s.list_sessions(Some("\" OR ("), 10).unwrap().is_empty(), "query syntax is inert");
        s.delete_session(&a.id).unwrap();
        assert!(s.list_sessions(Some("zebra"), 10).unwrap().is_empty());
        s.c().execute("INSERT INTO block_fts(block_fts) VALUES('integrity-check')", []).unwrap();
        s.c().execute("INSERT INTO memory_fts(memory_fts) VALUES('integrity-check')", []).unwrap();
    }

    #[test]
    fn large_results_live_in_blobs_and_are_deleted() {
        let (d, s) = store();
        let a = s.create_session(None, Mode::Code, Some("/x"), false).unwrap();
        let big = "é".repeat(20_000);
        s.add_message(
            &a.id,
            Role::Tool,
            &[Block::ToolResult { id: "1".into(), content: big.clone(), is_error: false }],
        )
        .unwrap();
        assert_eq!(std::fs::read_dir(d.path().join("blobs")).unwrap().count(), 1);
        assert!(
            matches!(&s.messages(&a.id).unwrap()[0].blocks[0], Block::ToolResult { content, .. } if *content == big)
        );
        s.delete_session(&a.id).unwrap();
        assert_eq!(std::fs::read_dir(d.path().join("blobs")).unwrap().count(), 0);
    }

    #[test]
    fn fork_copies_up_to_a_message() {
        let (_d, s) = store();
        let a = s.create_session(None, Mode::Chat, None, false).unwrap();
        let m = s.add_message(&a.id, Role::User, &text("one")).unwrap();
        s.add_message(&a.id, Role::Assistant, &text("two")).unwrap();
        let f = s.fork(&a.id, Some(&m.id), None).unwrap();
        assert_eq!(s.messages(&f.id).unwrap().len(), 1);
        assert_eq!(f.parent_id, Some(a.id));
    }

    #[test]
    fn mcp_headers_round_trip_by_reference_only() {
        let (_d, s) = store();
        let mut h = std::collections::BTreeMap::new();
        h.insert("x-consumer-api-key".to_string(), "env:COMPOSIO_API_KEY".to_string());
        s.upsert_mcp(&McpServer {
            name: "c".into(),
            transport: "http".into(),
            command: None,
            args: vec![],
            url: Some("https://connect.composio.dev/mcp".into()),
            secret_ref: None,
            enabled: false,
            tools_hash: None,
            disabled_tools: vec![],
            headers: h,
        })
        .unwrap();
        let back = s.mcp_server("c").unwrap();
        assert_eq!(back.headers["x-consumer-api-key"], "env:COMPOSIO_API_KEY");
        assert!(!back.enabled, "new servers start switched off");
    }

    #[test]
    fn restart_interrupts_runs() {
        let (_d, s) = store();
        let a = s.create_session(None, Mode::Chat, None, false).unwrap();
        let r = s.create_run(&a.id, "g").unwrap();
        s.set_run_state(&r, RunState::Working).unwrap();
        assert_eq!(s.recover().unwrap(), 1);
        assert_eq!(s.runs(&a.id).unwrap()[0]["state"], "interrupted");
    }

    #[test]
    fn projects_hold_chats_files_and_instructions() {
        let (_d, s) = store();
        let p = s.create_project("Site", "Be brief.", None).unwrap();
        let a = s.create_session(None, Mode::Chat, None, false).unwrap();
        s.set_project(&a.id, Some(&p)).unwrap();
        s.add_project_file(&p, "b.txt", "two").unwrap();
        s.add_project_file(&p, "a.txt", &"line\n".repeat(100)).unwrap();
        let all = s.projects().unwrap();
        assert_eq!((&all[0]["chats"], &all[0]["files"]), (&json!(1), &json!(2)));
        assert_eq!(s.project_file_names(&p).unwrap(), ["a.txt", "b.txt"]);
        assert_eq!(s.project_sessions(&p).unwrap()[0].id, a.id);
        s.update_project(&p, None, Some("Be kind.")).unwrap();
        assert_eq!(
            (s.project_instructions(&p).unwrap().as_str(), &s.projects().unwrap()[0]["name"]),
            ("Be kind.", &json!("Site"))
        );
        s.remove_project_file(&p, "a.txt").unwrap();
        assert!(s.remove_project_file(&p, "a.txt").is_err());
        s.set_project(&a.id, None).unwrap();
        s.delete_project(&p).unwrap();
        assert!(s.session(&a.id).is_ok(), "a chat that left the project stays");
        assert!(s.update_project(&p, Some("x"), None).is_err());
    }

    #[test]
    fn a_deleted_design_leaves_its_chats_alone() {
        let (_d, s) = store();
        let d = s.save_design(None, "Acme", "Blue.").unwrap();
        assert_eq!(s.save_design(Some(&d), "Acme", "Red.").unwrap(), d);
        assert_eq!(s.design(&d).unwrap(), ("Acme".into(), "Red.".into()));
        let a = s.create_session(None, Mode::Chat, None, false).unwrap();
        s.set_design(&a.id, Some(&d)).unwrap();
        assert_eq!(s.fork(&a.id, None, None).unwrap().design_id.as_deref(), Some(d.as_str()));
        s.delete_design(&d).unwrap();
        assert_eq!(s.session(&a.id).unwrap().design_id, None);
        assert!(s.save_design(Some(&d), "Acme", "").is_err());
    }

    #[test]
    fn the_artifact_list_shows_newest_versions_of_public_chats() {
        let (_d, s) = store();
        let (a, b) = (
            s.create_session(None, Mode::Chat, None, false).unwrap(),
            s.create_session(None, Mode::Chat, None, true).unwrap(),
        );
        s.add_artifact(&a.id, "page.html", "html", "1").unwrap();
        let (id, _) = s.add_artifact(&a.id, "page.html", "html", "2").unwrap();
        s.add_artifact(&b.id, "secret.html", "html", "3").unwrap();
        let all = s.all_artifacts().unwrap();
        assert_eq!((all.len(), all[0]["id"].as_str()), (1, Some(id.as_str())));
    }

    #[test]
    fn project_files_are_searched_not_pasted() {
        let (_d, s) = store();
        let p = s.create_project("p", "", None).unwrap();
        let body = (0..200)
            .map(|i| if i == 150 { "the launch code word is walrus".into() } else { format!("line {i}") })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(s.add_project_file(&p, "notes.txt", &body).unwrap() > 3);
        let hit = s.search_project_files(&p, "walrus?", 5).unwrap();
        assert!(hit.len() <= 2 && hit[0].2.contains("walrus"));
    }
}

/// Measurements for docs/HANDOFF.md: `cargo test --release -p caius-store -- --ignored --nocapture`
#[cfg(test)]
mod perf {
    use super::*;

    #[test]
    #[ignore = "measurement, not a check"]
    fn search_100k_messages() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("t.db"), &d.path().join("b")).unwrap();
        let a = s.create_session(None, Mode::Chat, None, false).unwrap();
        {
            let mut c = s.c();
            let tx = c.transaction().unwrap();
            for i in 0..100_000 {
                tx.execute("INSERT INTO message VALUES (?1,?2,?3,'user',0)", params![format!("m{i}"), a.id, i])
                    .unwrap();
                let body = format!(
                    "{{\"kind\":\"text\",\"text\":\"message {i} talks about topic{} and storage engines in general\"}}",
                    i % 5000
                );
                tx.execute(
                    "INSERT INTO block VALUES (?1,?2,0,'text',?3,NULL,0)",
                    params![format!("b{i}"), format!("m{i}"), body],
                )
                .unwrap();
            }
            tx.commit().unwrap();
        }
        for q in ["topic42", "storage engines"] {
            let t = std::time::Instant::now();
            let n = s.list_sessions(Some(q), 20).unwrap().len();
            println!("search `{q}`: {n} sessions in {:?}", t.elapsed());
        }
    }
}
