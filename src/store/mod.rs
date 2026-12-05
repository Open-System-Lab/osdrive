//! SQLite persistence for transfers (plan §7 `store/index.rs`, P2 slice only: `transfers`).
//!
//! ponytail: a `Mutex<Connection>` on the calling thread rather than a `spawn_blocking` actor —
//! the v1 CLI is synchronous and every statement is a single-row upsert. Upgrade path: dedicated
//! writer thread when the UI fans out concurrent readers.

use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Upload,
    Download,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Upload => "upload",
            Kind::Download => "download",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Queued,
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Queued => "queued",
            State::Running => "running",
            State::Paused => "paused",
            State::Completed => "completed",
            State::Failed => "failed",
            State::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Transfer {
    pub id: String,
    pub kind: Kind,
    /// Upload: local file path. Download: remote item id.
    pub source: String,
    /// Upload: parent folder id ("" = root). Download: destination path.
    pub dest: String,
    pub size: Option<u64>,
    pub bytes_done: u64,
    pub state: State,
    /// Drive resumable session URI (upload) or source etag guard (download).
    pub resume_token: Option<String>,
    pub error: Option<String>,
    pub updated_at: i64,
}

pub struct Store {
    db: Mutex<Connection>,
    path: PathBuf,
}

impl Store {
    /// `$OSDRIVE_DB`, else `<data dir>/osdrive.sqlite`.
    pub fn open_default() -> Result<Self, String> {
        Self::open(&db_path()?)
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
            }
        }
        let db = Connection::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
        // WAL + NORMAL: survives process death, tolerates an OS crash losing only the tail.
        db.pragma_update(None, "journal_mode", "WAL").map_err(|e| e.to_string())?;
        db.pragma_update(None, "synchronous", "NORMAL").map_err(|e| e.to_string())?;
        db.execute_batch(SCHEMA).map_err(|e| format!("schema: {e}"))?;
        Ok(Self { db: Mutex::new(db), path: path.to_path_buf() })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn create(&self, kind: Kind, source: &str, dest: &str, size: Option<u64>) -> Result<String, String> {
        let id = new_id();
        let now = now();
        self.conn()
            .execute(
                "INSERT INTO transfers (id, kind, source, dest, size, bytes_done, state, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0, 'queued', ?6, ?6)",
                params![id, kind.as_str(), source, dest, size.map(|s| s as i64), now],
            )
            .map_err(|e| format!("insert transfer: {e}"))?;
        Ok(id)
    }

    pub fn list(&self) -> Result<Vec<Transfer>, String> {
        let conn = self.conn();
        let mut stmt = conn.prepare(SELECT_ORDERED).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], row_to_transfer)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    pub fn get(&self, id: &str) -> Result<Option<Transfer>, String> {
        self.conn()
            .query_row(SELECT_BY_ID, [id], row_to_transfer)
            .optional()
            .map_err(|e| e.to_string())
    }

    /// Oldest queued/running job — running rows are the leftovers of a killed process.
    pub fn next_unfinished(&self) -> Result<Option<Transfer>, String> {
        self.conn()
            .query_row(
                "SELECT id, kind, source, dest, size, bytes_done, state, resume_token, error, updated_at
                 FROM transfers WHERE state IN ('queued','running') ORDER BY created_at LIMIT 1",
                [],
                row_to_transfer,
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn set_state(&self, id: &str, state: State, error: Option<&str>) -> Result<(), String> {
        self.conn()
            .execute(
                "UPDATE transfers SET state = ?2, error = ?3, updated_at = ?4 WHERE id = ?1",
                params![id, state.as_str(), error, now()],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Durable checkpoint after every chunk: bytes on disk + opaque resume cursor.
    pub fn checkpoint(&self, id: &str, bytes_done: u64, resume_token: Option<&str>) -> Result<(), String> {
        self.conn()
            .execute(
                "UPDATE transfers SET bytes_done = ?2, resume_token = COALESCE(?3, resume_token),
                 updated_at = ?4 WHERE id = ?1",
                params![id, bytes_done as i64, resume_token, now()],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_size(&self, id: &str, size: u64) -> Result<(), String> {
        self.conn()
            .execute("UPDATE transfers SET size = ?2 WHERE id = ?1", params![id, size as i64])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }
}

const SELECT_BY_ID: &str =
    "SELECT id, kind, source, dest, size, bytes_done, state, resume_token, error, updated_at
     FROM transfers WHERE id = ?1";
const SELECT_ORDERED: &str =
    "SELECT id, kind, source, dest, size, bytes_done, state, resume_token, error, updated_at
     FROM transfers ORDER BY created_at";

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS transfers (
    id           TEXT PRIMARY KEY,
    kind         TEXT NOT NULL CHECK (kind IN ('upload', 'download')),
    source       TEXT NOT NULL,
    dest         TEXT NOT NULL,
    size         INTEGER,
    bytes_done   INTEGER NOT NULL DEFAULT 0,
    state        TEXT NOT NULL CHECK (state IN ('queued','running','paused','completed','failed','cancelled')),
    resume_token TEXT,
    error        TEXT,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_transfers_state ON transfers (state, created_at);";

fn row_to_transfer(r: &rusqlite::Row<'_>) -> rusqlite::Result<Transfer> {
    let kind: String = r.get(1)?;
    let state: String = r.get(6)?;
    Ok(Transfer {
        id: r.get(0)?,
        kind: match kind.as_str() {
            "upload" => Kind::Upload,
            "download" => Kind::Download,
            other => return Err(rusqlite::Error::InvalidColumnType(1, other.into(), rusqlite::types::Type::Text)),
        },
        source: r.get(2)?,
        dest: r.get(3)?,
        size: r.get::<_, Option<i64>>(4)?.map(|v| v as u64),
        bytes_done: r.get::<_, i64>(5)? as u64,
        state: match state.as_str() {
            "queued" => State::Queued,
            "running" => State::Running,
            "paused" => State::Paused,
            "completed" => State::Completed,
            "failed" => State::Failed,
            "cancelled" => State::Cancelled,
            other => return Err(rusqlite::Error::InvalidColumnType(6, other.into(), rusqlite::types::Type::Text)),
        },
        resume_token: r.get(7)?,
        error: r.get(8)?,
        updated_at: r.get(9)?,
    })
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// `<LocalDataDir>/osdrive/osdrive.sqlite` — no `directories` crate for one path.
fn db_path() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("OSDRIVE_DB").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(p));
    }
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or_else(|| "HOME is not set; pass --db <path> or set OSDRIVE_DB".to_string())?;
    Ok(base.join("osdrive").join("osdrive.sqlite"))
}

/// 16 random bytes as hex — a UUID without the crate.
fn new_id() -> String {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).expect("os rng");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_store() -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("osdrive-test-{}", new_id()));
        let path = dir.join("t.sqlite");
        (Store::open(&path).expect("open"), dir)
    }

    #[test]
    fn transfer_survives_reopen_with_checkpoint_and_token() {
        let (store, dir) = tmp_store();
        let id = store.create(Kind::Upload, "/tmp/a.bin", "root", Some(60 << 20)).expect("create");
        store.checkpoint(&id, 24 << 20, Some("https://upload.example/session/1")).expect("ckpt");
        store.set_state(&id, State::Running, None).expect("state");
        let path = store.path().to_path_buf();
        drop(store);

        // Fresh connection = fresh process.
        let reopened = Store::open(&path).expect("reopen");
        let got = reopened.get(&id).expect("get").expect("present after restart");
        assert_eq!(got.state, State::Running);
        assert_eq!(got.bytes_done, 24 << 20);
        assert_eq!(got.resume_token.as_deref(), Some("https://upload.example/session/1"));
        assert_eq!(got.size, Some(60 << 20));
        assert_eq!(reopened.list().expect("list").len(), 1);
        drop(reopened);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn next_unfinished_picks_running_leftover_then_queued() {
        let (store, dir) = tmp_store();
        let a = store.create(Kind::Upload, "/tmp/a", "root", Some(1)).expect("a");
        let b = store.create(Kind::Download, "REMOTE1", "/tmp/b", None).expect("b");
        store.set_state(&a, State::Completed, None).expect("a done");
        assert_eq!(store.next_unfinished().expect("next").map(|t| t.id), Some(b.clone()));
        store.set_state(&b, State::Running, None).expect("b run");
        assert_eq!(store.next_unfinished().expect("next2").map(|t| t.id), Some(b));
        let _ = std::fs::remove_dir_all(dir);
    }
}
