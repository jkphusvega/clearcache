//! Purge (M4 design 5, S1, S5, S8): quarantined entries are deleted for good, by handle, and
//! a receipt records what the disk got back. Takes record ids, like restore (eng review D4);
//! the screen calls it only after its confirmation modal.
//!
//! ```text
//! gate:  token ─ records ─ quarantine folder ─ job flag ─ free space before
//! entry: held / partial / orphan ─ day folder and item folder held (no link) ─ purging
//!        ─ the item folder deleted post-order, each entry opened from its parent's handle:
//!          a link is deleted as a link, no file's contents are opened (S1, S8)
//!        ─ nothing left: deleted, manifest removed │ something left: partial with the size
//!          left (S5), a later purge goes on from there
//! after: free space again ─ receipt: estimate, measured difference, failures
//! ```
//!
//! An entry that cannot be purged is skipped with the reason and the next goes on. There is no
//! stop: a purge cut short leaves `purging`, which reconcile turns into `partial` or `deleted`.

use serde::Serialize;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;

use super::fsops::{self, FsError, Handle};
use super::guard::{self, DiskWrite, UserFolder};
use super::store::{self, Action, Entry, LogEntry, Outcome, Receipt, Status, Store};
use super::{Env, Flow, Point, Refused};
use crate::core::session::ScanSession;

/// The receipt's caution (design doc "격리와 영수증").
pub const RECEIPT_NOTE: &str =
    "측정 중 다른 활동(업데이트, 페이지 파일, 동기화)이 있으면 차이가 달라질 수 있습니다";

/// Sent as entries go: how many entries of the current item are gone, and how many items wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Progress {
    pub entry_id: i64,
    pub deleted: u64,
    pub items_left: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum PurgeOutcome {
    Deleted {
        deleted: u64,
    },
    /// Something stayed (S5): recorded `partial` with what is left; purging it again goes on.
    /// `remaining_bytes` is `None` when a folder that stayed could not be looked into.
    Partial {
        deleted: u64,
        failed: u64,
        remaining_bytes: Option<u64>,
        first_error: Option<String>,
    },
    Skipped {
        why: PurgeSkip,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum PurgeSkip {
    NotFound,
    /// Not `held`, `partial` or `orphan` (restored, deleted, missing, or in a move).
    NotPurgeable {
        status: Status,
    },
    /// Its item folder is not in the quarantine folder any more: recorded `missing`.
    Gone,
    Failed {
        error: String,
    },
}

impl std::fmt::Display for PurgeSkip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PurgeSkip::NotFound => f.write_str("격리 기록이 없습니다"),
            PurgeSkip::NotPurgeable { status } => {
                write!(f, "완전 삭제할 수 없는 상태입니다({})", status.as_str())
            }
            PurgeSkip::Gone => f.write_str("격리함에 없습니다(찾을 수 없음으로 기록)"),
            PurgeSkip::Failed { error } => write!(f, "지우지 못함: {error}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PurgeReport {
    pub items: Vec<(i64, PurgeOutcome)>,
    /// Written when at least one entry was started; `None` when every one was skipped.
    pub receipt: Option<Receipt>,
}

/// Purges the entries `entry_ids` (repeats are ignored). The whole call is refused only at the
/// gate; each entry's result is in the report, and everything is logged.
pub fn purge(
    session: &Arc<ScanSession>,
    env: &Env,
    entry_ids: &[i64],
    on_progress: &mut dyn FnMut(Progress),
) -> Result<PurgeReport, Refused> {
    let w = guard::begin().map_err(Refused::Guard)?;
    let store = Store::open(&env.db).map_err(Refused::Store)?.store;
    let out = run(session, env, &w, &store, entry_ids, on_progress);
    if let Err(e) = &out {
        let _ = store.log(&LogEntry {
            action: Action::Refused,
            path: String::new(),
            size_bytes: None,
            outcome: Outcome::Refused,
            error: Some(e.to_string()),
            detail: Some(format!("완전 삭제 {entry_ids:?}")),
        });
    }
    out
}

fn run(
    session: &Arc<ScanSession>,
    env: &Env,
    w: &DiskWrite,
    store: &Store,
    entry_ids: &[i64],
    on_progress: &mut dyn FnMut(Progress),
) -> Result<PurgeReport, Refused> {
    let folder = guard::open_user_folder(w, &env.root).map_err(Refused::Guard)?;
    let _job = session.begin_job().map_err(Refused::Busy)?;
    let free_before = fsops::free_space(folder.path()).ok();

    let mut seen = HashSet::new();
    let ids: Vec<i64> = entry_ids
        .iter()
        .copied()
        .filter(|id| seen.insert(*id))
        .collect();
    let mut items = Vec::new();
    let mut started = Vec::new();
    let mut expected = 0u64;
    let mut failed = 0u64;
    for (n, &id) in ids.iter().enumerate() {
        let left = ids.len() - n - 1;
        let outcome = match one(env, w, store, &folder, id, left, on_progress) {
            Ok(done) => {
                started.push(id);
                expected += done.expected;
                if let PurgeOutcome::Partial { failed: f, .. } = &done.outcome {
                    failed += f;
                }
                done.outcome
            }
            Err(why) => {
                // Failed before anything was deleted: still a failure on the receipt (audit
                // note 4). Refusals (not found, not purgeable, gone) are not.
                if matches!(why, PurgeSkip::Failed { .. }) {
                    failed += 1;
                }
                let path = store
                    .get(id)
                    .ok()
                    .flatten()
                    .map(|e| e.item.original_path)
                    .unwrap_or_default();
                let _ = store.log(&LogEntry {
                    action: Action::Refused,
                    path,
                    size_bytes: None,
                    outcome: match why {
                        PurgeSkip::Failed { .. } => Outcome::Failed,
                        _ => Outcome::Refused,
                    },
                    error: Some(why.to_string()),
                    detail: Some(format!("완전 삭제 #{id}")),
                });
                PurgeOutcome::Skipped { why }
            }
        };
        items.push((id, outcome));
    }

    let receipt = (!started.is_empty()).then(|| {
        let free_after = fsops::free_space(folder.path()).ok();
        let mut r = Receipt {
            id: 0,
            at: store::now_unix(),
            entry_ids: started,
            expected_bytes: Some(expected),
            measured_bytes: match (free_before, free_after) {
                (Some(b), Some(a)) => Some(a as i64 - b as i64),
                _ => None,
            },
            failed_items: failed,
            free_before,
            free_after,
            note: Some(RECEIPT_NOTE.to_string()),
        };
        // A receipt that cannot be written is still shown; the log has each purge.
        if let Ok(id) = store.add_receipt(&r) {
            r.id = id;
        }
        r
    });
    Ok(PurgeReport { items, receipt })
}

/// An entry that was started (`purging`): how it ended, and its share of the estimate.
struct Done {
    outcome: PurgeOutcome,
    expected: u64,
}

fn one(
    env: &Env,
    w: &DiskWrite,
    store: &Store,
    folder: &UserFolder,
    id: i64,
    items_left: usize,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<Done, PurgeSkip> {
    let e = store.get(id).map_err(failed)?.ok_or(PurgeSkip::NotFound)?;
    if !matches!(e.status, Status::Held | Status::Partial | Status::Orphan) {
        return Err(PurgeSkip::NotPurgeable { status: e.status });
    }

    // The item folder, inside the user's folder with no link on the way (step 1).
    if !guard::is_day(&e.item.day) {
        return Err(failed("날짜 폴더 이름이 아님"));
    }
    let day = match fsops::hold_dir_in(folder.dir(), OsStr::new(&e.item.day)) {
        Ok(h) => h,
        Err(FsError::NotFound) => return Err(gone(store, &e)),
        Err(err) => return Err(failed(err)),
    };
    let name = e.folder_name();
    let expected = match fsops::hold_dir_in(&day, &name) {
        Ok(c) => estimate(&e, &c),
        Err(FsError::NotFound) => return Err(gone(store, &e)),
        Err(err) => return Err(failed(err)),
    };

    // Recorded first, then deleted (step 3).
    store
        .transition(id, &[e.status], Status::Purging, e.remaining_bytes, None)
        .map_err(failed)?;
    let path = folder.path().join(&e.item.day).join(&name);
    let mut progress = |deleted: u64| {
        on_progress(Progress {
            entry_id: id,
            deleted,
            items_left,
        });
        let flow = hook(env, &path);
        #[cfg(test)]
        if flow == Flow::FailStore {
            store.fail_transitions.set(1);
        }
        let _ = flow;
    };
    let report = match fsops::delete_tree(w, &day, &name, &mut progress) {
        Ok(r) => r,
        // Gone since it was held: nothing of it is left.
        Err(FsError::NotFound) => fsops::DeleteReport::default(),
        Err(err) => {
            // Nothing was deleted: back to where it was.
            settle(store, w, folder, id, e.status, e.remaining_bytes, None);
            return Err(failed(err));
        }
    };

    let outcome = if report.complete() {
        if settle(store, w, folder, id, Status::Deleted, None, None) {
            let _ = store::remove_container(w, &day, id);
        }
        PurgeOutcome::Deleted {
            deleted: report.deleted,
        }
    } else {
        let first_error = report
            .errors
            .first()
            .map(|(rel, err)| format!("{}: {err}", rel.display()));
        settle(
            store,
            w,
            folder,
            id,
            Status::Partial,
            report.left(),
            first_error.as_deref(),
        );
        PurgeOutcome::Partial {
            deleted: report.deleted,
            failed: report.failed,
            remaining_bytes: report.left(),
            first_error,
        }
    };
    let (result, error) = match &outcome {
        PurgeOutcome::Partial {
            failed,
            first_error,
            ..
        } => (
            Outcome::Partial,
            Some(format!(
                "남은 항목 {failed}개, {}. {}",
                match report.left() {
                    Some(b) => format!("{b}바이트"),
                    None => format!(
                        "크기 모름(확인된 {}바이트, 읽지 못한 폴더 {}개)",
                        report.remaining_bytes, report.unmeasured
                    ),
                },
                first_error.as_deref().unwrap_or("")
            )),
        ),
        _ => (Outcome::Ok, None),
    };
    let _ = store.log(&LogEntry {
        action: Action::Purge,
        path: e.item.original_path.clone(),
        size_bytes: Some(expected),
        outcome: result,
        error,
        detail: Some(format!("#{id} 지운 항목 {}개", report.deleted)),
    });
    Ok(Done { outcome, expected })
}

/// What purging `e` should give back: the confirmed bytes recorded at the move (else its
/// size) while it is whole; once partial or for an orphan, what is in its folder now.
fn estimate(e: &Entry, container: &Handle) -> u64 {
    match e.status {
        Status::Held => e.item.size_exclusive.unwrap_or(e.item.size_logical),
        _ => fsops::tree_bytes(container).map_or(e.remaining_bytes.unwrap_or(0), |(b, _)| b),
    }
}

/// `purging` → `to`; if the record cannot be written, reconcile settles it from the disk
/// (eng review A6). Whether the record says `to`.
fn settle(
    store: &Store,
    w: &DiskWrite,
    folder: &UserFolder,
    id: i64,
    to: Status,
    remaining: Option<u64>,
    note: Option<&str>,
) -> bool {
    if store
        .transition(id, &[Status::Purging], to, remaining, note)
        .is_ok()
    {
        return true;
    }
    let _ = store::reconcile(store, w, folder);
    false
}

/// The item folder is not in the quarantine folder: recorded `missing`, as reconcile would.
fn gone(store: &Store, e: &Entry) -> PurgeSkip {
    let _ = store.transition(
        e.id,
        &[e.status],
        Status::Missing,
        None,
        Some("격리함 밖에서 지워졌거나 옮겨졌습니다"),
    );
    PurgeSkip::Gone
}

fn failed(e: impl ToString) -> PurgeSkip {
    PurgeSkip::Failed {
        error: e.to_string(),
    }
}

fn hook(env: &Env, path: &Path) -> Flow {
    env.hook
        .as_ref()
        .map_or(Flow::Go, |h| h(Point::Deleting, path))
}

#[cfg(test)]
#[path = "purge_tests.rs"]
mod tests;
