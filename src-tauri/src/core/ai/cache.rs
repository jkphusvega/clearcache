//! AI verdicts kept for 30 days (plan D11, E6). Its own file, `ai-cache.db`, so a broken or
//! old cache is simply made anew and never touches the quarantine records in `clearcache.db`
//! (E12). Nothing here is needed: without the file the app judges again when asked.
//!
//! A verdict is used again only for the same folder (path, case folded), the same model, at
//! most 30 days old, and while the folder's size and file count are both within half to twice
//! what they were when it was judged.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};

use super::response::Answer;
use crate::core::paths;
use crate::core::rules::Grade;

pub const MAX_AGE_SECS: i64 = 30 * 86_400;
const VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE verdicts (
    path TEXT NOT NULL,
    model TEXT NOT NULL,
    grade TEXT NOT NULL,
    name TEXT NOT NULL,
    reason TEXT NOT NULL,
    restore_hint TEXT NOT NULL,
    confidence REAL NOT NULL,
    size INTEGER NOT NULL,
    files INTEGER NOT NULL,
    judged_at INTEGER NOT NULL,
    PRIMARY KEY (path, model)
);
PRAGMA user_version = 1;
";

/// `%LOCALAPPDATA%\ClearCache\ai-cache.db`; debug builds use `ai-cache-debug.db`.
pub fn default_path() -> Option<PathBuf> {
    let name = if cfg!(debug_assertions) {
        "ai-cache-debug.db"
    } else {
        "ai-cache.db"
    };
    Some(
        paths::known_folder(paths::KnownFolder::LocalAppData)?
            .join("ClearCache")
            .join(name),
    )
}

/// The cache key of a folder path: separators, verbatim prefix and case folded away.
pub fn key(path: &str) -> String {
    paths::norm(Path::new(path))
}

/// A cached verdict and how many whole days ago it was made.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub answer: Answer,
    pub days: i64,
}

pub struct Cache {
    conn: Connection,
}

impl Cache {
    /// Opens the cache at `path`, making it when new. A file that is damaged, not a database
    /// or of another version is deleted and made anew. `None` when even that fails (locked,
    /// no access): the app then works without a cache.
    pub fn open(path: &Path, now: i64) -> Option<Cache> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok()?;
        }
        let cache = match Self::try_open(path) {
            Ok(c) => c,
            Err(Retry::No) => return None,
            Err(Retry::Remake) => {
                let journal =
                    path.with_file_name(format!("{}-journal", path.file_name()?.to_string_lossy()));
                std::fs::remove_file(path).ok()?;
                let _ = std::fs::remove_file(journal);
                Self::try_open(path).ok()?
            }
        };
        cache.prune(now);
        Some(cache)
    }

    #[cfg(test)]
    pub(crate) fn in_memory() -> Cache {
        let conn = Connection::open_in_memory().unwrap();
        Self::init(conn).ok().unwrap()
    }

    fn try_open(path: &Path) -> Result<Cache, Retry> {
        let conn = Connection::open(path).map_err(|e| retry(&e))?;
        conn.busy_timeout(Duration::from_secs(2))
            .map_err(|e| retry(&e))?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Cache, Retry> {
        let check: String = conn
            .query_row("PRAGMA quick_check", [], |r| r.get(0))
            .map_err(|e| retry(&e))?;
        if check != "ok" {
            return Err(Retry::Remake);
        }
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|e| retry(&e))?;
        let tables: Vec<String> = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            )
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .map_err(|e| retry(&e))?;
        match (version, tables.as_slice()) {
            (0, []) => conn
                .execute_batch(&format!("BEGIN; {SCHEMA} COMMIT;"))
                .map_err(|e| retry(&e))?,
            (VERSION, [t]) if t == "verdicts" => {}
            _ => return Err(Retry::Remake),
        }
        Ok(Cache { conn })
    }

    /// Drops verdicts too old to use.
    fn prune(&self, now: i64) {
        let _ = self.conn.execute(
            "DELETE FROM verdicts WHERE judged_at < ?1",
            params![now - MAX_AGE_SECS],
        );
    }

    /// The verdict for `key` and `model` if it may be used for a folder of `size` bytes and
    /// `files` files now.
    pub fn get(&self, key: &str, model: &str, size: u64, files: u64, now: i64) -> Option<Hit> {
        let row = self
            .conn
            .query_row(
                "SELECT grade, name, reason, restore_hint, confidence, size, files, judged_at
                 FROM verdicts WHERE path = ?1 AND model = ?2",
                params![key, model],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, f64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                    ))
                },
            )
            .optional()
            .ok()??;
        let (grade, name, reason, restore_hint, confidence, then_size, then_files, at) = row;
        let age = now - at;
        if !(0..=MAX_AGE_SECS).contains(&age)
            || !near(size, then_size.max(0) as u64)
            || !near(files, then_files.max(0) as u64)
        {
            return None;
        }
        Some(Hit {
            answer: Answer {
                grade: grade_from(&grade)?,
                name,
                reason,
                restore_hint,
                confidence,
                answered: true,
            },
            days: age / 86_400,
        })
    }

    /// Keeps a real answer (one the AI gave, not a "missing from the reply" stand-in). Returns
    /// whether it was written; a failed write only means the folder is asked about again.
    pub fn put(&self, key: &str, model: &str, a: &Answer, size: u64, files: u64, now: i64) -> bool {
        if !a.answered {
            return false;
        }
        self.conn
            .execute(
                "INSERT OR REPLACE INTO verdicts
                 (path, model, grade, name, reason, restore_hint, confidence, size, files, judged_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    key,
                    model,
                    grade_str(a.grade),
                    a.name,
                    a.reason,
                    a.restore_hint,
                    a.confidence,
                    i(size),
                    i(files),
                    now
                ],
            )
            .is_ok()
    }
}

enum Retry {
    /// Damaged, not ours or another version: delete and make anew.
    Remake,
    /// Locked or unreadable: leave it and work without a cache.
    No,
}

fn retry(e: &rusqlite::Error) -> Retry {
    match e {
        rusqlite::Error::SqliteFailure(f, _)
            if matches!(
                f.code,
                rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt
            ) =>
        {
            Retry::Remake
        }
        _ => Retry::No,
    }
}

/// Whether `now` is within half to twice `then` (E6).
fn near(now: u64, then: u64) -> bool {
    let (now, then) = (now as u128, then as u128);
    now * 2 >= then && now <= then * 2
}

fn i(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn grade_str(g: Grade) -> &'static str {
    match g {
        Grade::Safe => "safe",
        Grade::LikelySafe => "likely_safe",
        Grade::UserData => "user_data",
        Grade::Unknown => "unknown",
    }
}

fn grade_from(s: &str) -> Option<Grade> {
    Some(match s {
        "safe" => Grade::Safe,
        "likely_safe" => Grade::LikelySafe,
        "user_data" => Grade::UserData,
        "unknown" => Grade::Unknown,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::testzone::fixture;

    const NOW: i64 = 1_800_000_000;
    const M: &str = "gemini-3.8-flash";

    fn answer() -> Answer {
        Answer {
            grade: Grade::LikelySafe,
            name: "게임 런처 캐시".into(),
            reason: "다시 받는 파일".into(),
            restore_hint: "런처가 다시 받습니다".into(),
            confidence: 0.9,
            answered: true,
        }
    }

    #[test]
    fn m5_cache_round_trip_and_days() {
        let c = Cache::in_memory();
        let k = key(r"C:\Games\Launcher\cache");
        assert!(c.put(&k, M, &answer(), 2_000, 10, NOW - 3 * 86_400 - 5));
        let hit = c.get(&k, M, 2_000, 10, NOW).unwrap();
        assert_eq!(hit.answer, answer());
        assert_eq!(hit.days, 3);
        // Same folder written another way.
        assert!(c
            .get(&key(r"c:/games/launcher/CACHE/"), M, 2_000, 10, NOW)
            .is_some());
    }

    #[test]
    fn m5_cache_misses_other_model_old_or_changed_folders() {
        let c = Cache::in_memory();
        let k = key(r"C:\x\big");
        c.put(&k, M, &answer(), 1_000, 100, NOW);
        assert!(c.get(&k, "other-model", 1_000, 100, NOW).is_none());
        assert!(c.get(&key(r"C:\x\other"), M, 1_000, 100, NOW).is_none());
        // 30 days is still fine, a second more is not; a verdict from the future is not used.
        assert!(c.get(&k, M, 1_000, 100, NOW + MAX_AGE_SECS).is_some());
        assert!(c.get(&k, M, 1_000, 100, NOW + MAX_AGE_SECS + 1).is_none());
        assert!(c.get(&k, M, 1_000, 100, NOW - 1).is_none());
        // Size and file count within half to twice.
        for (size, files, ok) in [
            (500, 100, true),
            (2_000, 100, true),
            (499, 100, false),
            (2_001, 100, false),
            (1_000, 50, true),
            (1_000, 200, true),
            (1_000, 49, false),
            (1_000, 201, false),
        ] {
            assert_eq!(
                c.get(&k, M, size, files, NOW).is_some(),
                ok,
                "{size} {files}"
            );
        }
    }

    #[test]
    fn m5_cache_keeps_only_real_answers() {
        let c = Cache::in_memory();
        let k = key(r"C:\x\big");
        assert!(!c.put(
            &k,
            M,
            &Answer::none("AI 응답에 이 폴더가 없었습니다."),
            1,
            1,
            NOW
        ));
        assert!(c.get(&k, M, 1, 1, NOW).is_none());
        // A newer answer replaces the old one.
        c.put(&k, M, &answer(), 1, 1, NOW);
        let unsure = Answer {
            grade: Grade::Unknown,
            reason: "AI도 확실하지 않음: 모름".into(),
            ..answer()
        };
        c.put(&k, M, &unsure, 1, 1, NOW + 10);
        assert_eq!(c.get(&k, M, 1, 1, NOW + 10).unwrap().answer, unsure);
    }

    #[test]
    fn m5_near_edges() {
        assert!(near(0, 0));
        assert!(!near(1, 0));
        assert!(!near(0, 1));
        assert!(near(u64::MAX, u64::MAX));
    }

    #[test]
    fn m5_cache_file_reopens_prunes_and_remakes_broken() {
        let fx = fixture();
        let path = fx.path().join(r"c\ai-cache.db");
        let c = Cache::open(&path, NOW).unwrap();
        c.put(
            &key(r"C:\x\old"),
            M,
            &answer(),
            1,
            1,
            NOW - MAX_AGE_SECS - 1,
        );
        c.put(&key(r"C:\x\new"), M, &answer(), 1, 1, NOW);
        drop(c);
        let c = Cache::open(&path, NOW).unwrap();
        let n: i64 = c
            .conn
            .query_row("SELECT COUNT(*) FROM verdicts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "the old verdict is pruned on open");
        assert!(c.get(&key(r"C:\x\new"), M, 1, 1, NOW).is_some());
        drop(c);

        // Not a database: made anew, empty.
        std::fs::write(
            &path,
            "this is not sqlite at all, just some text to fill a page.",
        )
        .unwrap();
        let c = Cache::open(&path, NOW).unwrap();
        assert!(c.get(&key(r"C:\x\new"), M, 1, 1, NOW).is_none());
        drop(c);

        // A database of another shape: made anew too.
        std::fs::remove_file(&path).unwrap();
        let other = Connection::open(&path).unwrap();
        other
            .execute_batch("CREATE TABLE something (x); PRAGMA user_version = 7;")
            .unwrap();
        drop(other);
        let c = Cache::open(&path, NOW).unwrap();
        assert!(c.put(&key(r"C:\x\new"), M, &answer(), 1, 1, NOW));
    }
}
