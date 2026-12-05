//! SQLite persistence for transfers (plan §7 `store/index.rs`, P2 slice only: `transfers`).
//!
//! ponytail: a `Mutex<Connection>` on the calling thread rather than a `spawn_blocking` actor —
//! the v1 CLI is synchronous and every statement is a single-row upsert. Upgrade path: dedicated
//! writer thread when the UI fans out concurrent readers.

use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::provider::{ContentHash, ItemCapabilities, ItemKind, RemoteFile};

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

/// A cached remote account row (`accounts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub provider_kind: String,
    pub display_name: String,
    pub sync_cursor: Option<String>,
    pub updated_at: i64,
}

/// A cached `items` row; the shape search and folder listing return.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub account_id: String,
    pub item_id: String,
    pub parent_id: Option<String>,
    pub name: String,
    /// "file" | "folder"
    pub kind: String,
    pub size: Option<u64>,
    pub mime_type: Option<String>,
    pub modified_at: Option<i64>,
    pub fetched_at: i64,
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
        db.pragma_update(None, "foreign_keys", "ON").map_err(|e| e.to_string())?;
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

    // --- accounts + items cache (P3, plan §7) ---

    /// Creates or refreshes the account row; keeps the existing `sync_cursor` on conflict.
    pub fn upsert_account(&self, id: &str, provider_kind: &str, display_name: &str) -> Result<(), String> {
        self.conn()
            .execute(
                "INSERT INTO accounts (id, provider_kind, display_name, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET display_name = ?3, updated_at = ?4",
                params![id, provider_kind, display_name, now()],
            )
            .map_err(|e| format!("upsert account: {e}"))?;
        Ok(())
    }

    pub fn account(&self, id: &str) -> Result<Option<Account>, String> {
        self.conn()
            .query_row(
                "SELECT id, provider_kind, display_name, sync_cursor, updated_at FROM accounts WHERE id = ?1",
                [id],
                row_to_account,
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn sync_cursor(&self, account_id: &str) -> Result<Option<String>, String> {
        self.conn()
            .query_row("SELECT sync_cursor FROM accounts WHERE id = ?1", [account_id], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string())
            .map(|o| o.flatten())
    }

    pub fn set_sync_cursor(&self, account_id: &str, cursor: Option<&str>) -> Result<(), String> {
        self.conn()
            .execute(
                "UPDATE accounts SET sync_cursor = ?2, updated_at = ?3 WHERE id = ?1",
                params![account_id, cursor, now()],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Applies one `poll_changes` page to the cache. Returns `(upserts, removes, needs_reset)`.
    pub fn apply_changes(
        &self,
        account_id: &str,
        changes: &[crate::provider::ChangeEvent],
    ) -> Result<(usize, usize, bool), String> {
        let (mut ups, mut rem) = (0usize, 0usize);
        let mut reset = false;
        for change in changes {
            match change {
                crate::provider::ChangeEvent::Upsert(f) => {
                    self.upsert_items(account_id, std::slice::from_ref(f))?;
                    ups += 1;
                }
                crate::provider::ChangeEvent::Remove(id) => {
                    self.remove_item(account_id, &id.0)?;
                    rem += 1;
                }
                crate::provider::ChangeEvent::ResetRequired => reset = true,
            }
        }
        Ok((ups, rem, reset))
    }

    /// Upserts a batch of cached items in one transaction; FTS stays in sync via triggers.
    pub fn upsert_items(&self, account_id: &str, items: &[RemoteFile]) -> Result<(), String> {
        let mut conn = self.conn();
        let ts = now();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO items (account_id, item_id, parent_id, name, kind, size, mime_type,
                         created_at, modified_at, hash_alg, hash_val, etag, trashed, is_cloud_native,
                         capabilities, fetched_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                     ON CONFLICT(account_id, item_id) DO UPDATE SET
                         parent_id = excluded.parent_id, name = excluded.name, kind = excluded.kind,
                         size = excluded.size, mime_type = excluded.mime_type,
                         created_at = excluded.created_at, modified_at = excluded.modified_at,
                         hash_alg = excluded.hash_alg, hash_val = excluded.hash_val,
                         etag = excluded.etag, trashed = excluded.trashed,
                         is_cloud_native = excluded.is_cloud_native,
                         capabilities = excluded.capabilities, fetched_at = excluded.fetched_at",
                )
                .map_err(|e| e.to_string())?;
            for it in items {
                let (alg, val) = hash_parts(it.hash.as_ref());
                stmt.execute(params![
                    account_id,
                    it.id.0,
                    it.parent_id.as_ref().map(|p| p.0.clone()),
                    it.name,
                    kind_str(it.kind),
                    it.size.map(|s| s as i64),
                    it.mime_type,
                    it.created_at.map(|d| d.timestamp()),
                    it.modified_at.map(|d| d.timestamp()),
                    alg,
                    val,
                    it.etag,
                    it.trashed as i64,
                    it.is_cloud_native as i64,
                    caps_bits(it.capabilities),
                    ts,
                ])
                .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Non-trashed children of `parent` (`None` = root), name-ordered — the cache-first list.
    pub fn list_items(&self, account_id: &str, parent: Option<&str>) -> Result<Vec<Item>, String> {
        const COLS: &str = "SELECT account_id, item_id, parent_id, name, kind, size, mime_type, modified_at, fetched_at FROM items";
        let conn = self.conn();
        if let Some(p) = parent {
            let mut stmt = conn
                .prepare(&format!("{COLS} WHERE account_id = ?1 AND parent_id = ?2 AND trashed = 0 ORDER BY name"))
                .map_err(|e| e.to_string())?;
            let rows = stmt.query_map(params![account_id, p], row_to_item);
            rows.map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())
        } else {
            let mut stmt = conn
                .prepare(&format!("{COLS} WHERE account_id = ?1 AND parent_id IS NULL AND trashed = 0 ORDER BY name"))
                .map_err(|e| e.to_string())?;
            let rows = stmt.query_map(params![account_id], row_to_item);
            rows.map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())
        }
    }

    /// Drops one cached item (delete/trash reconciliation); FTS rows follow the trigger.
    pub fn remove_item(&self, account_id: &str, item_id: &str) -> Result<(), String> {
        self.conn()
            .execute(
                "DELETE FROM items WHERE account_id = ?1 AND item_id = ?2",
                params![account_id, item_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Drops every cached item for an account (cursor `ResetRequired` → full re-list).
    pub fn clear_items(&self, account_id: &str) -> Result<(), String> {
        self.conn()
            .execute("DELETE FROM items WHERE account_id = ?1", [account_id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Instant FTS5 prefix search over the local cache (`items_fts`).
    pub fn search(&self, account_id: &str, query: &str, limit: usize) -> Result<Vec<Item>, String> {
        let q = fts_query(query);
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn();
        let mut stmt = conn
            .prepare(
                "SELECT i.account_id, i.item_id, i.parent_id, i.name, i.kind, i.size, i.mime_type,
                        i.modified_at, i.fetched_at
                 FROM items_fts f JOIN items i ON i.rowid = f.rowid
                 WHERE items_fts MATCH ?1 AND f.account_id = ?2 AND i.trashed = 0
                 ORDER BY rank LIMIT ?3",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![q, account_id, limit as i64], row_to_item);
        rows.map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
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

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS accounts (
    id              TEXT PRIMARY KEY,
    provider_kind   TEXT NOT NULL,
    display_name    TEXT NOT NULL,
    sync_cursor     TEXT,
    quota_used      INTEGER,
    quota_total     INTEGER,
    updated_at      INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS items (
    account_id      TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    item_id         TEXT NOT NULL,
    parent_id       TEXT,
    name            TEXT NOT NULL,
    kind            TEXT NOT NULL CHECK (kind IN ('file', 'folder')),
    size            INTEGER,
    mime_type       TEXT,
    created_at      INTEGER,
    modified_at     INTEGER,
    hash_alg        TEXT,
    hash_val        TEXT,
    etag            TEXT,
    trashed         INTEGER NOT NULL DEFAULT 0,
    is_cloud_native INTEGER NOT NULL DEFAULT 0,
    capabilities    INTEGER NOT NULL,
    fetched_at      INTEGER NOT NULL,
    PRIMARY KEY (account_id, item_id)
);
CREATE INDEX IF NOT EXISTS idx_items_parent ON items (account_id, parent_id, trashed, name);
CREATE VIRTUAL TABLE IF NOT EXISTS items_fts USING fts5(
    account_id UNINDEXED,
    item_id UNINDEXED,
    name,
    content='items',
    content_rowid='rowid'
);
CREATE TRIGGER IF NOT EXISTS items_ai AFTER INSERT ON items BEGIN
    INSERT INTO items_fts(rowid, account_id, item_id, name)
    VALUES (new.rowid, new.account_id, new.item_id, new.name);
END;
CREATE TRIGGER IF NOT EXISTS items_ad AFTER DELETE ON items BEGIN
    INSERT INTO items_fts(items_fts, rowid, account_id, item_id, name)
    VALUES ('delete', old.rowid, old.account_id, old.item_id, old.name);
END;
CREATE TRIGGER IF NOT EXISTS items_au AFTER UPDATE ON items BEGIN
    INSERT INTO items_fts(items_fts, rowid, account_id, item_id, name)
    VALUES ('delete', old.rowid, old.account_id, old.item_id, old.name);
    INSERT INTO items_fts(rowid, account_id, item_id, name)
    VALUES (new.rowid, new.account_id, new.item_id, new.name);
END;
CREATE TABLE IF NOT EXISTS transfers (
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

fn row_to_account(r: &rusqlite::Row<'_>) -> rusqlite::Result<Account> {
    Ok(Account {
        id: r.get(0)?,
        provider_kind: r.get(1)?,
        display_name: r.get(2)?,
        sync_cursor: r.get(3)?,
        updated_at: r.get(4)?,
    })
}

fn row_to_item(r: &rusqlite::Row<'_>) -> rusqlite::Result<Item> {
    Ok(Item {
        account_id: r.get(0)?,
        item_id: r.get(1)?,
        parent_id: r.get(2)?,
        name: r.get(3)?,
        kind: r.get(4)?,
        size: r.get::<_, Option<i64>>(5)?.map(|v| v as u64),
        mime_type: r.get(6)?,
        modified_at: r.get(7)?,
        fetched_at: r.get(8)?,
    })
}

fn kind_str(k: ItemKind) -> &'static str {
    match k {
        ItemKind::File => "file",
        ItemKind::Folder => "folder",
    }
}

fn caps_bits(c: ItemCapabilities) -> i64 {
    (c.can_download as i64)
        | ((c.can_delete as i64) << 1)
        | ((c.can_trash as i64) << 2)
        | ((c.can_upload_children as i64) << 3)
}

fn hash_parts(h: Option<&ContentHash>) -> (Option<String>, Option<String>) {
    match h {
        Some(ContentHash::Md5(b)) => (Some("md5".into()), Some(hex_bytes(b))),
        Some(ContentHash::Sha256(b)) => (Some("sha256".into()), Some(hex_bytes(b))),
        Some(ContentHash::ETag(s)) => (Some("etag".into()), Some(s.clone())),
        None => (None, None),
    }
}

fn hex_bytes(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// FTS5 phrase-prefix query: split words, quote each (double internal quotes), suffix `*`.
fn fts_query(q: &str) -> String {
    q.split_whitespace()
        .map(|t| {
            let t = t.replace('"', "\"\"");
            format!("\"{t}\"*")
        })
        .collect::<Vec<_>>()
        .join(" ")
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
    use crate::provider::{ChangeEvent, ItemCapabilities, ItemId, ItemKind, RemoteFile};

    fn tmp_store() -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("osdrive-test-{}", new_id()));
        let path = dir.join("t.sqlite");
        (Store::open(&path).expect("open"), dir)
    }

    fn rf(id: &str, name: &str, parent: Option<&str>, kind: ItemKind) -> RemoteFile {
        RemoteFile {
            id: ItemId(id.into()),
            name: name.into(),
            kind,
            parent_id: parent.map(|p| ItemId(p.into())),
            trashed: false,
            is_cloud_native: false,
            capabilities: ItemCapabilities::default(),
            size: Some(10),
            mime_type: Some("text/plain".into()),
            created_at: None,
            modified_at: None,
            hash: None,
            etag: None,
        }
    }

    #[test]
    fn cached_folder_lists_and_fts_search_sees_it() {
        let (store, dir) = tmp_store();
        store.upsert_account("acct", "gdrive", "me").expect("acct");
        store
            .upsert_items(
                "acct",
                &[
                    rf("f1", "Projects", None, ItemKind::Folder),
                    rf("d1", "report-final.txt", None, ItemKind::File),
                    rf("d2", "budget.xlsx", Some("f1"), ItemKind::File),
                ],
            )
            .expect("items");

        // Cache-first listing: only root children, rendered well under 50 ms.
        let t0 = std::time::Instant::now();
        let root = store.list_items("acct", None).expect("list root");
        let list_ms = t0.elapsed();
        assert!(list_ms < std::time::Duration::from_millis(50), "cached list took {list_ms:?}");
        assert_eq!(root.len(), 2, "root has Projects + report-final.txt");
        assert!(root.iter().any(|i| i.item_id == "d1"));

        // FTS prefix search hits the cached row, also sub-50 ms.
        let t1 = std::time::Instant::now();
        let hits = store.search("acct", "repo", 10).expect("search");
        let search_ms = t1.elapsed();
        assert!(search_ms < std::time::Duration::from_millis(50), "fts search took {search_ms:?}");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item_id, "d1");

        // Deleting the item drops it from both list and FTS (via trigger).
        store.remove_item("acct", "d1").expect("remove");
        assert!(store.search("acct", "repo", 10).expect("search").is_empty());
        assert!(store.list_items("acct", None).expect("list").iter().all(|i| i.item_id != "d1"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sync_cursor_persists_across_reopen() {
        let (store, dir) = tmp_store();
        store.upsert_account("acct", "gdrive", "me").expect("acct");
        assert_eq!(store.sync_cursor("acct").expect("cursor"), None);
        store.set_sync_cursor("acct", Some("cur-123")).expect("set");
        let path = store.path().to_path_buf();
        drop(store);

        let reopened = Store::open(&path).expect("reopen");
        assert_eq!(reopened.sync_cursor("acct").expect("cursor").as_deref(), Some("cur-123"));
        let acct = reopened.account("acct").expect("acct").expect("present");
        assert_eq!(acct.sync_cursor.as_deref(), Some("cur-123"));
        assert_eq!(acct.provider_kind, "gdrive");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn fts_query_escapes_quotes_and_builds_prefix_terms() {
        assert_eq!(fts_query("a b"), "\"a\"* \"b\"*");
        // Internal quotes are doubled (FTS5 phrase escaping), never a raw injection.
        assert_eq!(fts_query("say \"hi\""), "\"say\"* \"\"\"hi\"\"\"*");
        assert!(fts_query("   ").is_empty());
    }

    #[test]
    fn apply_changes_upserts_removes_and_flags_reset() {
        let (store, dir) = tmp_store();
        store.upsert_account("acct", "gdrive", "me").expect("acct");
        store
            .upsert_items("acct", &[rf("keep", "keep.txt", None, ItemKind::File)])
            .expect("seed");

        let page = vec![
            ChangeEvent::Upsert(rf("new", "fresh.txt", None, ItemKind::File)),
            ChangeEvent::Remove(ItemId("keep".into())),
            ChangeEvent::ResetRequired,
        ];
        let (ups, rem, reset) = store.apply_changes("acct", &page).expect("apply");
        assert_eq!((ups, rem, reset), (1, 1, true), "one upsert, one remove, reset flagged");
        let root = store.list_items("acct", None).expect("list");
        assert_eq!(root.len(), 1, "upserted item present, removed item gone");
        assert_eq!(root[0].item_id, "new");
        // FTS followed both the insert and the delete (external-content triggers).
        assert_eq!(store.search("acct", "fresh", 10).expect("search").len(), 1);
        assert!(store.search("acct", "keep", 10).expect("search").is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn trashed_items_are_hidden_from_list_and_search() {
        let (store, dir) = tmp_store();
        store.upsert_account("acct", "gdrive", "me").expect("acct");
        let mut gone = rf("t1", "temporary.txt", None, ItemKind::File);
        gone.trashed = true;
        store.upsert_items("acct", &[gone]).expect("items");
        assert!(store.list_items("acct", None).expect("list").is_empty());
        assert!(store.search("acct", "temp", 10).expect("search").is_empty());
        let _ = std::fs::remove_dir_all(dir);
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
