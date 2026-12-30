//! The records (M4 design 2): one SQLite file per user with the quarantine entries, the action
//! log and the receipts; a manifest beside each item folder; and the reconcile that makes the
//! records and the disk agree after a crash or a lost database.
//!
//! The order is always: record first, then change the disk (write-ahead). A move is `moving`
//! before the rename and `held` after it; a restore `restoring` → `restored`; a purge
//! `purging` → `deleted` or `partial`. Reconcile settles every in-between state from what is
//! on disk, and rebuilds lost rows from the manifests.
//!
//! When the database cannot be opened or written, quarantine, restore and purge are all
//! refused: nothing moves without a record. A broken file is moved aside, never deleted.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, Connection, ErrorCode, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::fsops::{self, FsError, Handle};
use super::guard::{self, DiskWrite, UserFolder};
use crate::core::paths;

pub const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE schema_version(version INTEGER NOT NULL);
CREATE TABLE quarantine(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    original_path TEXT NOT NULL,
    item_name TEXT NOT NULL,
    day TEXT NOT NULL,
    is_dir INTEGER NOT NULL,
    size_logical INTEGER NOT NULL,
    size_exclusive INTEGER,
    file_id TEXT NOT NULL,
    moved_at INTEGER NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('moving', 'held', 'restoring', 'purging',
        'partial', 'restored', 'deleted', 'missing', 'orphan')),
    remaining_bytes INTEGER,
    restore_path TEXT,
    note TEXT
);
CREATE TABLE action_log(
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('quarantine', 'restore', 'purge', 'refused',
        'reconcile')),
    path TEXT NOT NULL,
    size_bytes INTEGER,
    result TEXT NOT NULL CHECK (result IN ('ok', 'refused', 'failed', 'partial')),
    error TEXT,
    detail TEXT
);
CREATE TABLE receipts(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at INTEGER NOT NULL,
    entry_ids TEXT NOT NULL,
    expected_bytes INTEGER,
    measured_bytes INTEGER,
    failed_items INTEGER NOT NULL,
    free_before INTEGER,
    free_after INTEGER,
    note TEXT
);
INSERT INTO schema_version(version) VALUES (1);
";

const TABLES: [&str; 4] = ["schema_version", "quarantine", "action_log", "receipts"];

// ----- errors -----

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The database cannot be opened or written (locked, no disk space, …): every quarantine,
    /// restore and purge is refused.
    Unavailable(String),
    /// Made by a newer ClearCache; left as it is and refused.
    Newer(i64),
    /// The entry is not in a state that allows the step (or does not exist).
    State { id: i64, status: Option<Status> },
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Unavailable(e) => {
                write!(
                    f,
                    "기록을 열거나 쓸 수 없어 격리·복원·완전 삭제를 막았습니다: {e}"
                )
            }
            StoreError::Newer(v) => write!(
                f,
                "더 새 버전의 ClearCache가 만든 기록입니다(버전 {v}). 앱을 업데이트하세요"
            ),
            StoreError::State { id, status: None } => write!(f, "격리 기록 {id}이 없습니다"),
            StoreError::State {
                id,
                status: Some(s),
            } => write!(
                f,
                "격리 기록 {id}의 상태({})로는 할 수 없습니다",
                s.as_str()
            ),
        }
    }
}

fn db(e: rusqlite::Error) -> StoreError {
    StoreError::Unavailable(e.to_string())
}

// ----- values -----

/// Where an entry stands. `Orphan` is an item folder found without a record or manifest
/// ("기록 없는 항목"): its original place is unknown, so it can be purged but not restored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Moving,
    Held,
    Restoring,
    Purging,
    Partial,
    Restored,
    Deleted,
    Missing,
    Orphan,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Moving => "moving",
            Status::Held => "held",
            Status::Restoring => "restoring",
            Status::Purging => "purging",
            Status::Partial => "partial",
            Status::Restored => "restored",
            Status::Deleted => "deleted",
            Status::Missing => "missing",
            Status::Orphan => "orphan",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [
            Status::Moving,
            Status::Held,
            Status::Restoring,
            Status::Purging,
            Status::Partial,
            Status::Restored,
            Status::Deleted,
            Status::Missing,
            Status::Orphan,
        ]
        .into_iter()
        .find(|x| x.as_str() == s)
    }
}

/// What a move records before it happens. Paths are text: a name that is not valid Unicode
/// cannot be recorded, so such an item is not quarantined (T4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEntry {
    /// Long-name form (S12).
    pub original_path: String,
    /// The single name the item has inside its item folder (its original name).
    pub item_name: String,
    /// The day folder, `YYYY-MM-DD`.
    pub day: String,
    pub is_dir: bool,
    pub size_logical: u64,
    pub size_exclusive: Option<u64>,
    /// `fsops::FileId::to_hex`: volume serial and file ID.
    pub file_id: String,
    /// Unix seconds.
    pub moved_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: i64,
    pub item: NewEntry,
    pub status: Status,
    pub remaining_bytes: Option<u64>,
    /// Where a restore is taking it (set with `restoring`).
    pub restore_path: Option<String>,
    pub note: Option<String>,
}

impl Entry {
    /// The item folder's name inside the day folder.
    pub fn folder_name(&self) -> OsString {
        OsString::from(self.id.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Quarantine,
    Restore,
    Purge,
    Refused,
    Reconcile,
}

impl Action {
    fn as_str(self) -> &'static str {
        match self {
            Action::Quarantine => "quarantine",
            Action::Restore => "restore",
            Action::Purge => "purge",
            Action::Refused => "refused",
            Action::Reconcile => "reconcile",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Refused,
    Failed,
    Partial,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::Refused => "refused",
            Outcome::Failed => "failed",
            Outcome::Partial => "partial",
        }
    }
}

/// One line of `action_log`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub action: Action,
    pub path: String,
    pub size_bytes: Option<u64>,
    pub outcome: Outcome,
    pub error: Option<String>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedAction {
    pub at: i64,
    pub action: String,
    pub path: String,
    pub size_bytes: Option<u64>,
    pub result: String,
    pub error: Option<String>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Receipt {
    pub id: i64,
    pub at: i64,
    pub entry_ids: Vec<i64>,
    /// Shown as an estimate; the measured value is the free-space difference.
    pub expected_bytes: Option<u64>,
    pub measured_bytes: Option<i64>,
    pub failed_items: u64,
    pub free_before: Option<u64>,
    pub free_after: Option<u64>,
    pub note: Option<String>,
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Today in local time, `YYYY-MM-DD`: the day folder of a new item.
pub fn local_day() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}

/// `%LOCALAPPDATA%\ClearCache\clearcache.db`; debug builds use `clearcache-debug.db`.
pub fn default_db_path() -> Option<PathBuf> {
    let name = if cfg!(debug_assertions) {
        "clearcache-debug.db"
    } else {
        "clearcache.db"
    };
    Some(
        paths::known_folder(paths::KnownFolder::LocalAppData)?
            .join("ClearCache")
            .join(name),
    )
}

fn u(v: Option<i64>) -> Option<u64> {
    v.map(|x| x.max(0) as u64)
}

fn i(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

// ----- the database -----

pub struct Store {
    conn: Connection,
    /// Tests: this many next `transition` calls fail as an unwritable database would (eng
    /// review A6).
    #[cfg(test)]
    pub(crate) fail_transitions: std::cell::Cell<u32>,
}

/// An open store, and where a broken file was moved if it had to be.
pub struct Opened {
    pub store: Store,
    pub moved_aside: Option<PathBuf>,
}

enum OpenError {
    /// Not a database, damaged, or not ours: moved aside and made anew.
    Broken(String),
    Fail(StoreError),
}

fn classify(e: rusqlite::Error) -> OpenError {
    match &e {
        rusqlite::Error::SqliteFailure(f, _)
            if matches!(f.code, ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) =>
        {
            OpenError::Broken(e.to_string())
        }
        _ => OpenError::Fail(db(e)),
    }
}

impl Store {
    /// Opens `path`, creating it with the schema when new. A file that is not a database, is
    /// damaged or has other tables is moved aside (`<name>.broken-<unix time>`) and a new one is
    /// made; reconcile then rebuilds the entries from the manifests. A locked or unreadable
    /// file and a newer schema are refused and left as they are.
    pub fn open(path: &Path) -> Result<Opened, StoreError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| StoreError::Unavailable(e.to_string()))?;
        }
        match Self::try_open(path) {
            Ok(store) => Ok(Opened {
                store,
                moved_aside: None,
            }),
            Err(OpenError::Fail(e)) => Err(e),
            Err(OpenError::Broken(_)) => {
                let aside = move_aside(path)?;
                let store = Self::try_open(path).map_err(|e| match e {
                    OpenError::Fail(e) => e,
                    OpenError::Broken(why) => StoreError::Unavailable(why),
                })?;
                Ok(Opened {
                    store,
                    moved_aside: Some(aside),
                })
            }
        }
    }

    fn try_open(path: &Path) -> Result<Store, OpenError> {
        let conn = Connection::open(path).map_err(classify)?;
        conn.busy_timeout(Duration::from_secs(5))
            .map_err(classify)?;
        // A committed record is on disk before the move it describes.
        conn.pragma_update(None, "synchronous", "FULL")
            .map_err(classify)?;
        let check: String = conn
            .query_row("PRAGMA quick_check", [], |r| r.get(0))
            .map_err(classify)?;
        if check != "ok" {
            return Err(OpenError::Broken(check));
        }
        let names: Vec<String> = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            )
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .map_err(classify)?;
        if names.is_empty() {
            conn.execute_batch(&format!("BEGIN; {SCHEMA} COMMIT;"))
                .map_err(classify)?;
        } else if names.len() != TABLES.len()
            || !TABLES.iter().all(|t| names.iter().any(|n| n == t))
        {
            return Err(OpenError::Broken(format!("알 수 없는 표: {names:?}")));
        }
        let versions: Vec<i64> = conn
            .prepare("SELECT version FROM schema_version")
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .map_err(classify)?;
        match versions.as_slice() {
            [SCHEMA_VERSION] => Ok(Store {
                conn,
                #[cfg(test)]
                fail_transitions: Default::default(),
            }),
            [v] if *v > SCHEMA_VERSION => Err(OpenError::Fail(StoreError::Newer(*v))),
            other => Err(OpenError::Broken(format!("스키마 버전: {other:?}"))),
        }
    }

    // ----- entries -----

    /// Records a move about to happen (`moving`) and returns its id, which is never reused
    /// (AUTOINCREMENT), so a restore or purge given an id cannot reach another item.
    pub fn begin_move(&self, e: &NewEntry) -> Result<i64, StoreError> {
        self.insert(None, e, Status::Moving, None)
    }

    /// Re-creates a lost row with its own id (from a manifest or an item folder).
    pub fn insert_rebuilt(
        &self,
        id: i64,
        e: &NewEntry,
        status: Status,
        note: &str,
    ) -> Result<(), StoreError> {
        self.insert(Some(id), e, status, Some(note)).map(|_| ())
    }

    fn insert(
        &self,
        id: Option<i64>,
        e: &NewEntry,
        status: Status,
        note: Option<&str>,
    ) -> Result<i64, StoreError> {
        self.conn
            .execute(
                "INSERT INTO quarantine(id, original_path, item_name, day, is_dir, size_logical,
                    size_exclusive, file_id, moved_at, status, note)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    id,
                    e.original_path,
                    e.item_name,
                    e.day,
                    e.is_dir,
                    i(e.size_logical),
                    e.size_exclusive.map(i),
                    e.file_id,
                    e.moved_at,
                    status.as_str(),
                    note,
                ],
            )
            .map_err(db)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Moves entry `id` from one of `from` to `to`; refused (and nothing written) when it is in
    /// any other state. `remaining` and `note` replace the stored values.
    pub fn transition(
        &self,
        id: i64,
        from: &[Status],
        to: Status,
        remaining: Option<u64>,
        note: Option<&str>,
    ) -> Result<(), StoreError> {
        #[cfg(test)]
        if self.fail_transitions.get() > 0 {
            self.fail_transitions.set(self.fail_transitions.get() - 1);
            return Err(StoreError::Unavailable("시험용 쓰기 실패".into()));
        }
        let current = self.status(id)?;
        if !current.is_some_and(|s| from.contains(&s)) {
            return Err(StoreError::State {
                id,
                status: current,
            });
        }
        let n = self
            .conn
            .execute(
                "UPDATE quarantine SET status = ?2, remaining_bytes = ?3, note = ?4
                 WHERE id = ?1 AND status = ?5",
                params![
                    id,
                    to.as_str(),
                    remaining.map(i),
                    note,
                    current.map(Status::as_str)
                ],
            )
            .map_err(db)?;
        if n != 1 {
            return Err(StoreError::State {
                id,
                status: self.status(id)?,
            });
        }
        Ok(())
    }

    /// `held` → `restoring`, recording where it goes, so reconcile can find it there.
    pub fn begin_restore(&self, id: i64, restore_path: &str) -> Result<(), StoreError> {
        let n = self
            .conn
            .execute(
                "UPDATE quarantine SET status = 'restoring', restore_path = ?2
                 WHERE id = ?1 AND status = 'held'",
                params![id, restore_path],
            )
            .map_err(db)?;
        if n != 1 {
            return Err(StoreError::State {
                id,
                status: self.status(id)?,
            });
        }
        Ok(())
    }

    /// Removes the row of a move that did not happen (failed rename, or a crash before it).
    pub fn forget_move(&self, id: i64) -> Result<(), StoreError> {
        let n = self
            .conn
            .execute(
                "DELETE FROM quarantine WHERE id = ?1 AND status = 'moving'",
                params![id],
            )
            .map_err(db)?;
        if n != 1 {
            return Err(StoreError::State {
                id,
                status: self.status(id)?,
            });
        }
        Ok(())
    }

    fn status(&self, id: i64) -> Result<Option<Status>, StoreError> {
        let s: Option<String> = self
            .conn
            .query_row(
                "SELECT status FROM quarantine WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)?;
        Ok(s.as_deref().and_then(Status::parse))
    }

    pub fn get(&self, id: i64) -> Result<Option<Entry>, StoreError> {
        self.conn
            .query_row(
                &format!("{ENTRY_SELECT} WHERE id = ?1"),
                params![id],
                entry_from_row,
            )
            .optional()
            .map_err(db)
    }

    /// Every entry, oldest first.
    pub fn entries(&self) -> Result<Vec<Entry>, StoreError> {
        self.conn
            .prepare(&format!("{ENTRY_SELECT} ORDER BY id"))
            .and_then(|mut s| s.query_map([], entry_from_row)?.collect())
            .map_err(db)
    }

    /// Makes the next new id greater than `id` (after rows were rebuilt from item folders, or
    /// folders exist whose rows are gone), so a new item folder never meets an old one.
    pub fn bump_sequence(&self, id: i64) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction().map_err(db)?;
        let seq: Option<i64> = tx
            .query_row(
                "SELECT seq FROM sqlite_sequence WHERE name = 'quarantine'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)?;
        match seq {
            Some(s) if s >= id => {}
            Some(_) => {
                tx.execute(
                    "UPDATE sqlite_sequence SET seq = ?1 WHERE name = 'quarantine'",
                    params![id],
                )
                .map_err(db)?;
            }
            None => {
                tx.execute(
                    "INSERT INTO sqlite_sequence(name, seq) VALUES ('quarantine', ?1)",
                    params![id],
                )
                .map_err(db)?;
            }
        }
        tx.commit().map_err(db)
    }

    // ----- log and receipts -----

    pub fn log(&self, l: &LogEntry) -> Result<(), StoreError> {
        self.conn
            .execute(
                "INSERT INTO action_log(at, action, path, size_bytes, result, error, detail)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    now_unix(),
                    l.action.as_str(),
                    l.path,
                    l.size_bytes.map(i),
                    l.outcome.as_str(),
                    l.error,
                    l.detail
                ],
            )
            .map(|_| ())
            .map_err(db)
    }

    /// The log, oldest first.
    pub fn logs(&self) -> Result<Vec<LoggedAction>, StoreError> {
        self.conn
            .prepare(
                "SELECT at, action, path, size_bytes, result, error, detail FROM action_log
                 ORDER BY id",
            )
            .and_then(|mut s| {
                s.query_map([], |r| {
                    Ok(LoggedAction {
                        at: r.get(0)?,
                        action: r.get(1)?,
                        path: r.get(2)?,
                        size_bytes: u(r.get(3)?),
                        result: r.get(4)?,
                        error: r.get(5)?,
                        detail: r.get(6)?,
                    })
                })?
                .collect()
            })
            .map_err(db)
    }

    pub fn add_receipt(&self, r: &Receipt) -> Result<i64, StoreError> {
        let ids = serde_json::to_string(&r.entry_ids)
            .map_err(|e| StoreError::Unavailable(e.to_string()))?;
        self.conn
            .execute(
                "INSERT INTO receipts(at, entry_ids, expected_bytes, measured_bytes, failed_items,
                    free_before, free_after, note)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    r.at,
                    ids,
                    r.expected_bytes.map(i),
                    r.measured_bytes,
                    i(r.failed_items),
                    r.free_before.map(i),
                    r.free_after.map(i),
                    r.note
                ],
            )
            .map_err(db)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// The receipts, newest first.
    pub fn receipts(&self) -> Result<Vec<Receipt>, StoreError> {
        self.conn
            .prepare(
                "SELECT id, at, entry_ids, expected_bytes, measured_bytes, failed_items,
                    free_before, free_after, note FROM receipts ORDER BY id DESC",
            )
            .and_then(|mut s| {
                s.query_map([], |r| {
                    let ids: String = r.get(2)?;
                    Ok(Receipt {
                        id: r.get(0)?,
                        at: r.get(1)?,
                        entry_ids: serde_json::from_str(&ids).unwrap_or_default(),
                        expected_bytes: u(r.get(3)?),
                        measured_bytes: r.get(4)?,
                        failed_items: u(r.get(5)?).unwrap_or(0),
                        free_before: u(r.get(6)?),
                        free_after: u(r.get(7)?),
                        note: r.get(8)?,
                    })
                })?
                .collect()
            })
            .map_err(db)
    }
}

const ENTRY_SELECT: &str = "SELECT id, original_path, item_name, day, is_dir, size_logical,
    size_exclusive, file_id, moved_at, status, remaining_bytes, restore_path, note FROM quarantine";

fn entry_from_row(r: &Row) -> rusqlite::Result<Entry> {
    let status: String = r.get(9)?;
    Ok(Entry {
        id: r.get(0)?,
        item: NewEntry {
            original_path: r.get(1)?,
            item_name: r.get(2)?,
            day: r.get(3)?,
            is_dir: r.get(4)?,
            size_logical: u(r.get(5)?).unwrap_or(0),
            size_exclusive: u(r.get(6)?),
            file_id: r.get(7)?,
            moved_at: r.get(8)?,
        },
        // The CHECK constraint keeps other values out.
        status: Status::parse(&status).unwrap_or(Status::Orphan),
        remaining_bytes: u(r.get(10)?),
        restore_path: r.get(11)?,
        note: r.get(12)?,
    })
}

/// Renames `path` (and a journal beside it) to `<name>.broken-<unix time>[-n]`.
fn move_aside(path: &Path) -> Result<PathBuf, StoreError> {
    let name = path
        .file_name()
        .ok_or_else(|| StoreError::Unavailable(path.display().to_string()))?
        .to_string_lossy()
        .into_owned();
    let stamp = now_unix();
    let mut n = 0;
    let aside = loop {
        let candidate = if n == 0 {
            path.with_file_name(format!("{name}.broken-{stamp}"))
        } else {
            path.with_file_name(format!("{name}.broken-{stamp}-{n}"))
        };
        if !candidate.exists() {
            break candidate;
        }
        n += 1;
    };
    std::fs::rename(path, &aside).map_err(|e| StoreError::Unavailable(e.to_string()))?;
    // A journal SQLite did not settle itself goes with it (the store never uses WAL).
    let journal = path.with_file_name(format!("{name}-journal"));
    if journal.exists() {
        let to = aside.with_file_name(format!(
            "{}-journal",
            aside.file_name().unwrap_or_default().to_string_lossy()
        ));
        std::fs::rename(&journal, &to).map_err(|e| StoreError::Unavailable(e.to_string()))?;
    }
    Ok(aside)
}

// ----- manifests -----

/// Written beside the item folder (`<day>\<id>.json`, eng review A5) before the move and never
/// rewritten; the database alone holds the state. Rebuilds a lost row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub id: i64,
    pub original_path: String,
    pub item_name: String,
    pub day: String,
    pub is_dir: bool,
    pub size_logical: u64,
    pub size_exclusive: Option<u64>,
    pub file_id: String,
    pub moved_at: i64,
    pub app_version: String,
}

impl Manifest {
    pub fn new(id: i64, e: &NewEntry) -> Self {
        Self {
            version: 1,
            id,
            original_path: e.original_path.clone(),
            item_name: e.item_name.clone(),
            day: e.day.clone(),
            is_dir: e.is_dir,
            size_logical: e.size_logical,
            size_exclusive: e.size_exclusive,
            file_id: e.file_id.clone(),
            moved_at: e.moved_at,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    fn entry(&self) -> NewEntry {
        NewEntry {
            original_path: self.original_path.clone(),
            item_name: self.item_name.clone(),
            day: self.day.clone(),
            is_dir: self.is_dir,
            size_logical: self.size_logical,
            size_exclusive: self.size_exclusive,
            file_id: self.file_id.clone(),
            moved_at: self.moved_at,
        }
    }
}

fn manifest_name(id: i64) -> OsString {
    OsString::from(format!("{id}.json"))
}

const MANIFEST_MAX: u64 = 64 * 1024;

pub fn write_manifest(w: &DiskWrite, day_dir: &Handle, m: &Manifest) -> Result<(), FsError> {
    let bytes = serde_json::to_vec_pretty(m).map_err(|e| FsError::Other(e.to_string()))?;
    fsops::create_file_in(w, day_dir, &manifest_name(m.id), &bytes)
}

pub fn read_manifest(day_dir: &Handle, id: i64) -> Result<Manifest, String> {
    let bytes = fsops::read_file_in(day_dir, &manifest_name(id), MANIFEST_MAX)
        .map_err(|e| e.to_string())?;
    let m: Manifest = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if m.id != id {
        return Err(format!("매니페스트의 id({})가 폴더 이름과 다름", m.id));
    }
    Ok(m)
}

/// After an item left its folder for good (restored or purged): removes the empty item folder
/// and its manifest. Something still inside keeps the folder (and its manifest). The caller
/// must not hold the item folder open itself.
pub fn remove_container(w: &DiskWrite, day_dir: &Handle, id: i64) -> Result<(), FsError> {
    match fsops::remove_empty_dir(w, day_dir, OsStr::new(&id.to_string())) {
        Ok(()) | Err(FsError::NotFound) => {}
        Err(e) => return Err(e),
    }
    match fsops::delete_tree(w, day_dir, &manifest_name(id), &mut |_| {}) {
        Ok(r) if r.complete() => Ok(()),
        Ok(r) => Err(r
            .errors
            .into_iter()
            .next()
            .map(|(_, e)| e)
            .unwrap_or(FsError::Other("manifest".into()))),
        Err(FsError::NotFound) => Ok(()),
        Err(e) => Err(e),
    }
}

// ----- reconcile -----

/// What reconcile changed, one line per entry (also written to `action_log`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    pub changes: Vec<(i64, String)>,
}

/// Whether an item is where a record says, by name and file ID.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Found {
    Same,
    /// Something else by that name.
    Other,
    Absent,
    /// Could not be looked at; the entry is left as it is.
    Unknown(String),
}

fn look(parent: &Handle, name: &str, file_id: &str) -> Found {
    match fsops::open_in(parent, OsStr::new(name), fsops::Access::Look) {
        Ok(h) => match fsops::info(&h) {
            Ok(i) if i.id.to_hex() == file_id => Found::Same,
            Ok(_) => Found::Other,
            Err(e) => Found::Unknown(e.to_string()),
        },
        Err(FsError::NotFound) => Found::Absent,
        Err(e) => Found::Unknown(e.to_string()),
    }
}

/// Looks for the item at `path` (an original place or a restore target).
fn look_at(path: &str, file_id: &str) -> Found {
    let p = Path::new(path);
    let (Some(parent), Some(name)) = (p.parent(), p.file_name()) else {
        return Found::Unknown(format!("경로가 아님: {path}"));
    };
    match fsops::hold_chain(parent) {
        Ok(chain) => look(chain.dir(), &name.to_string_lossy(), file_id),
        Err(FsError::NotFound) => Found::Absent,
        Err(e) => Found::Unknown(e.to_string()),
    }
}

/// The day folder and item folder of `e`, each when it exists. The day folder alone still
/// lets the manifest of an item folder that is gone be removed.
type Places = (Option<Handle>, Option<Handle>);

fn container(folder: &UserFolder, e: &Entry) -> Result<Places, FsError> {
    if !guard::is_day(&e.item.day) {
        return Ok((None, None));
    }
    let day = match fsops::hold_dir_in(folder.dir(), OsStr::new(&e.item.day)) {
        Ok(h) => h,
        Err(FsError::NotFound) => return Ok((None, None)),
        Err(err) => return Err(err),
    };
    match fsops::hold_dir_in(&day, &e.folder_name()) {
        Ok(c) => Ok((Some(day), Some(c))),
        Err(FsError::NotFound) => Ok((Some(day), None)),
        Err(err) => Err(err),
    }
}

fn note_change(
    report: &mut ReconcileReport,
    store: &Store,
    id: i64,
    path: &str,
    what: String,
    ok: bool,
) -> Result<(), StoreError> {
    report.changes.push((id, what.clone()));
    store.log(&LogEntry {
        action: Action::Reconcile,
        path: path.to_string(),
        size_bytes: None,
        outcome: if ok { Outcome::Ok } else { Outcome::Failed },
        error: None,
        detail: Some(format!("#{id} {what}")),
    })
}

/// Step 1 of reconcile: item folders without a row get one back (from their manifest, or as
/// `orphan`), and the id sequence moves past every item folder, so a new item never takes the
/// number of one already in the quarantine folder. Also run before every quarantine job and
/// by the quarantine screen, as the records can be lost while the app runs (M4 audit Q-2).
pub fn adopt_unlisted(store: &Store, folder: &UserFolder) -> Result<ReconcileReport, StoreError> {
    let mut report = ReconcileReport::default();
    let mut note = |store: &Store, id: i64, path: &str, what: String, ok: bool| {
        note_change(&mut report, store, id, path, what, ok)
    };
    let known: HashMap<i64, String> = store
        .entries()?
        .into_iter()
        .map(|e| (e.id, e.item.day))
        .collect();
    let mut max_id = 0i64;
    let days = fsops::list(folder.dir()).map_err(|e| StoreError::Unavailable(e.to_string()))?;
    for day in days.iter().filter(|d| d.is_dir()) {
        let Some(day_name) = day.name.to_str().filter(|n| guard::is_day(n)) else {
            continue;
        };
        let Ok(day_dir) = fsops::hold_dir_in(folder.dir(), &day.name) else {
            note(
                store,
                0,
                day_name,
                format!("날짜 폴더를 열지 못함: {day_name}"),
                false,
            )?;
            continue;
        };
        let Ok(items) = fsops::list(&day_dir) else {
            note(
                store,
                0,
                day_name,
                format!("날짜 폴더를 읽지 못함: {day_name}"),
                false,
            )?;
            continue;
        };
        for item in items.iter().filter(|x| x.is_dir()) {
            let Some(id) = item
                .name
                .to_str()
                .filter(|n| !n.starts_with('0'))
                .and_then(|n| n.parse::<i64>().ok())
                .filter(|id| *id > 0)
            else {
                continue;
            };
            max_id = max_id.max(id);
            match known.get(&id) {
                Some(day) if day == day_name => continue,
                // Only when the records were lost and remade before this ran (audit Q-2): left
                // as it is, and noted so it can be found.
                Some(day) => {
                    note(
                        store,
                        id,
                        day_name,
                        format!(
                            "번호가 {day}의 기록과 겹쳐 {day_name}\\{id} 항목을 기록에 올리지 못함 (확인 필요)"
                        ),
                        false,
                    )?;
                    continue;
                }
                None => {}
            }
            match read_manifest(&day_dir, id) {
                Ok(m) => {
                    store.insert_rebuilt(id, &m.entry(), Status::Held, "기록을 다시 만듦")?;
                    note(
                        store,
                        id,
                        &m.original_path,
                        "매니페스트로 기록을 다시 만듦".into(),
                        true,
                    )?;
                }
                Err(why) => {
                    let inside = fsops::hold_dir_in(&day_dir, &item.name)
                        .and_then(|c| fsops::list(&c))
                        .unwrap_or_default();
                    let item_name = match inside.as_slice() {
                        [one] => one.name.to_string_lossy().into_owned(),
                        _ => String::new(),
                    };
                    let e = NewEntry {
                        original_path: String::new(),
                        item_name,
                        day: day_name.to_string(),
                        is_dir: inside.first().is_some_and(|x| x.is_dir()),
                        size_logical: 0,
                        size_exclusive: None,
                        file_id: String::new(),
                        moved_at: 0,
                    };
                    store.insert_rebuilt(id, &e, Status::Orphan, "기록 없는 항목")?;
                    note(store, id, "", format!("기록 없는 항목 ({why})"), true)?;
                }
            }
        }
    }
    if max_id > 0 {
        store.bump_sequence(max_id)?;
    }
    Ok(report)
}

/// Makes the records and the user's quarantine folder agree (M4 design 2), at start-up and
/// after a failed record update. First item folders without a row get one back (from their
/// manifest, or as `orphan`); then every unfinished or held entry is settled from the disk:
///
/// - `moving`: in its folder with the same file ID → `held`; still at its original place → the
///   row and the empty folder go (stopped before the move); neither → `missing`.
/// - `restoring`: in its folder → `held`; at the restore target → `restored`; else `missing`.
/// - `purging`: → `partial` with what is left measured, or `deleted` when nothing is.
/// - `held` / `partial` / `orphan` whose folder or item is gone → `missing`.
///
/// Anything that cannot be looked at is left as it is and noted.
pub fn reconcile(
    store: &Store,
    w: &DiskWrite,
    folder: &UserFolder,
) -> Result<ReconcileReport, StoreError> {
    // 1. Item folders without a row.
    let mut report = adopt_unlisted(store, folder)?;
    let mut note = |store: &Store, id: i64, path: &str, what: String, ok: bool| {
        note_change(&mut report, store, id, path, what, ok)
    };

    // 2. Rows against the disk.
    for e in store.entries()? {
        let path = e.item.original_path.clone();
        let (day_dir, inside) = match e.status {
            Status::Restored | Status::Deleted | Status::Missing => continue,
            _ => match container(folder, &e) {
                Ok(places) => places,
                Err(err) => {
                    note(
                        store,
                        e.id,
                        &path,
                        format!("격리 폴더를 열지 못해 그대로 둠: {err}"),
                        false,
                    )?;
                    continue;
                }
            },
        };
        let in_folder = match &inside {
            Some(c) if !e.item.item_name.is_empty() => look(c, &e.item.item_name, &e.item.file_id),
            _ => Found::Absent,
        };
        let purge_left = match (&inside, e.status) {
            (None, _) => Ok((0, 0)),
            (Some(c), Status::Purging) => fsops::tree_bytes(c),
            _ => Ok((0, 0)),
        };
        let container_found = inside.is_some();
        // Let go of the item folder so it can be removed below.
        drop(inside);
        // Removes the emptied item folder and manifest; what could not go is noted.
        let cleanup = || match &day_dir {
            Some(d) => remove_container(w, d, e.id).err().map(|x| x.to_string()),
            None => None,
        };
        match e.status {
            Status::Moving => match in_folder {
                Found::Same => {
                    store.transition(e.id, &[Status::Moving], Status::Held, None, None)?;
                    note(store, e.id, &path, "옮겨진 뒤 멈춤 → 보관 중".into(), true)?;
                }
                Found::Other => {
                    store.transition(
                        e.id,
                        &[Status::Moving],
                        Status::Orphan,
                        None,
                        Some("파일 ID가 기록과 다름"),
                    )?;
                    note(
                        store,
                        e.id,
                        &path,
                        "파일 ID가 기록과 다름 → 기록 없는 항목".into(),
                        true,
                    )?;
                }
                Found::Unknown(why) => {
                    note(
                        store,
                        e.id,
                        &path,
                        format!("확인하지 못해 그대로 둠: {why}"),
                        false,
                    )?;
                }
                Found::Absent => match look_at(&path, &e.item.file_id) {
                    Found::Same | Found::Other => {
                        let left = cleanup();
                        store.forget_move(e.id)?;
                        let what = match left {
                            None => "옮기기 전에 멈춤 → 기록 지움".to_string(),
                            Some(err) => {
                                format!("옮기기 전에 멈춤 → 기록 지움, 빈 폴더 남음: {err}")
                            }
                        };
                        note(store, e.id, &path, what, true)?;
                    }
                    Found::Absent => {
                        store.transition(
                            e.id,
                            &[Status::Moving],
                            Status::Missing,
                            None,
                            Some("옮기는 중 사라짐"),
                        )?;
                        note(
                            store,
                            e.id,
                            &path,
                            "격리 폴더에도 원래 위치에도 없음 → 찾을 수 없음".into(),
                            true,
                        )?;
                    }
                    Found::Unknown(why) => {
                        note(
                            store,
                            e.id,
                            &path,
                            format!("원래 위치를 확인하지 못해 그대로 둠: {why}"),
                            false,
                        )?;
                    }
                },
            },
            Status::Restoring => match in_folder {
                Found::Same => {
                    store.transition(e.id, &[Status::Restoring], Status::Held, None, None)?;
                    note(store, e.id, &path, "복원 전에 멈춤 → 보관 중".into(), true)?;
                }
                Found::Unknown(why) => {
                    note(
                        store,
                        e.id,
                        &path,
                        format!("확인하지 못해 그대로 둠: {why}"),
                        false,
                    )?;
                }
                Found::Other | Found::Absent => {
                    let target = e.restore_path.clone().unwrap_or_default();
                    match look_at(&target, &e.item.file_id) {
                        Found::Same => {
                            let left = cleanup();
                            store.transition(
                                e.id,
                                &[Status::Restoring],
                                Status::Restored,
                                None,
                                left.as_deref(),
                            )?;
                            note(
                                store,
                                e.id,
                                &path,
                                format!("복원된 뒤 멈춤 → 복원됨 ({target})"),
                                true,
                            )?;
                        }
                        Found::Unknown(why) => {
                            note(
                                store,
                                e.id,
                                &path,
                                format!("복원 위치를 확인하지 못해 그대로 둠: {why}"),
                                false,
                            )?;
                        }
                        Found::Other | Found::Absent => {
                            store.transition(
                                e.id,
                                &[Status::Restoring],
                                Status::Missing,
                                None,
                                Some("복원 중 사라짐"),
                            )?;
                            note(
                                store,
                                e.id,
                                &path,
                                "복원 중 사라짐 → 찾을 수 없음".into(),
                                true,
                            )?;
                        }
                    }
                }
            },
            Status::Purging => match purge_left {
                Ok((0, 0)) => {
                    let rest = cleanup();
                    store.transition(
                        e.id,
                        &[Status::Purging],
                        Status::Deleted,
                        None,
                        rest.as_deref(),
                    )?;
                    note(
                        store,
                        e.id,
                        &path,
                        "지우는 중 멈춤, 남은 것 없음 → 삭제됨".into(),
                        true,
                    )?;
                }
                Ok((bytes, unreadable)) => {
                    // A folder not looked into makes the size unknown, not smaller (audit Q-3).
                    let why = (unreadable > 0).then(|| {
                        format!("읽지 못한 폴더 {unreadable}개, 확인된 남은 {bytes}바이트")
                    });
                    store.transition(
                        e.id,
                        &[Status::Purging],
                        Status::Partial,
                        (unreadable == 0).then_some(bytes),
                        why.as_deref(),
                    )?;
                    note(
                        store,
                        e.id,
                        &path,
                        format!("지우는 중 멈춤 → 일부 삭제됨, 남은 {bytes}바이트"),
                        true,
                    )?;
                }
                Err(err) => {
                    store.transition(
                        e.id,
                        &[Status::Purging],
                        Status::Partial,
                        None,
                        Some(&err.to_string()),
                    )?;
                    note(
                        store,
                        e.id,
                        &path,
                        format!("지우는 중 멈춤 → 일부 삭제됨, 남은 크기 모름: {err}"),
                        true,
                    )?;
                }
            },
            Status::Held | Status::Partial | Status::Orphan => {
                let gone = match e.status {
                    Status::Held => matches!(in_folder, Found::Absent),
                    _ => !container_found,
                };
                if gone {
                    store.transition(
                        e.id,
                        &[e.status],
                        Status::Missing,
                        None,
                        Some("격리함 밖에서 지워졌거나 옮겨졌습니다"),
                    )?;
                    note(
                        store,
                        e.id,
                        &path,
                        "격리함에서 사라짐 → 찾을 수 없음".into(),
                        true,
                    )?;
                } else if e.status == Status::Held && in_folder == Found::Other {
                    store.transition(
                        e.id,
                        &[Status::Held],
                        Status::Orphan,
                        None,
                        Some("파일 ID가 기록과 다름"),
                    )?;
                    note(
                        store,
                        e.id,
                        &path,
                        "파일 ID가 기록과 다름 → 기록 없는 항목".into(),
                        true,
                    )?;
                }
            }
            Status::Restored | Status::Deleted | Status::Missing => {}
        }
    }
    Ok(report)
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
