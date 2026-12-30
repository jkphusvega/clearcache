//! Purge (T6) on fixtures under `C:\ClearCache_TestZone\scan-tests\`: items quarantined by
//! the real job (`quarantine_tests` harness), changed inside where a test needs it, then
//! purged.

use super::*;
use crate::core::quarantine::restore::{self, FolderPicker, How};
use crate::core::quarantine::tests::{npm, scan, w, Fx, NPM};
use crate::core::testzone::{junction, offline, write_file, write_verbatim};
use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

const R: u32 = 1;
const W: u32 = 2;
const D: u32 = 4;

/// `npm-cache` quarantined: the fixture, its entry, and where the item is now.
fn held_npm() -> (Fx, Entry, PathBuf) {
    let fx = scan(npm);
    let r = fx.quarantine(&[NPM]);
    assert_eq!(r.moved(), 1, "{:?}", r.items);
    let e = fx.store().entries().unwrap().remove(0);
    let inside = fx.inside(&e);
    (fx, e, inside)
}

fn run(fx: &Fx, ids: &[i64]) -> PurgeReport {
    purge(&fx.session, &fx.env, ids, &mut |_| {}).expect("not refused")
}

fn status(fx: &Fx, id: i64) -> Status {
    fx.store().get(id).unwrap().unwrap().status
}

/// The item folder `<day>\<id>` of `e`.
fn container(fx: &Fx, e: &Entry) -> PathBuf {
    fx.folder().path().join(&e.item.day).join(e.id.to_string())
}

fn manifest(fx: &Fx, e: &Entry) -> PathBuf {
    fx.folder()
        .path()
        .join(&e.item.day)
        .join(format!("{}.json", e.id))
}

fn hold(path: &Path, share: u32) -> fs::File {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(share)
        .open(path)
        .unwrap()
}

/// A folder outside the quarantine folder, with one file, that links inside point to.
fn outside(fx: &Fx) -> PathBuf {
    let o = fx.dir.path().join("outside");
    write_file(&o.join("keep.bin"), 77);
    o
}

fn assert_outside_intact(o: &Path) {
    assert_eq!(
        fs::metadata(o.join("keep.bin")).map(|m| m.len()).ok(),
        Some(77)
    );
}

#[test]
fn t6_purges_a_held_item_and_writes_a_receipt() {
    let (fx, e, _) = held_npm();
    let mut seen = Vec::new();
    let r = purge(&fx.session, &fx.env, &[e.id, e.id], &mut |p| seen.push(p)).unwrap();
    // _cacache, a.bin, b.bin, npm-cache and the item folder; a repeated id counts once.
    assert_eq!(r.items, vec![(e.id, PurgeOutcome::Deleted { deleted: 5 })]);
    assert_eq!(seen.len(), 5);
    assert!(seen.iter().all(|p| p.entry_id == e.id && p.items_left == 0));
    assert_eq!(seen.last().unwrap().deleted, 5);

    assert_eq!(status(&fx, e.id), Status::Deleted);
    assert!(!container(&fx, &e).exists());
    assert!(!manifest(&fx, &e).exists());
    assert_eq!(fx.store().get(e.id).unwrap().unwrap().remaining_bytes, None);

    let receipt = r.receipt.expect("a receipt");
    assert_eq!(receipt.entry_ids, vec![e.id]);
    assert_eq!(
        receipt.expected_bytes,
        Some(e.item.size_exclusive.unwrap_or(e.item.size_logical))
    );
    assert_eq!(receipt.failed_items, 0);
    assert!(receipt.free_before.is_some() && receipt.free_after.is_some());
    assert!(receipt.measured_bytes.is_some());
    assert_eq!(receipt.note.as_deref(), Some(RECEIPT_NOTE));
    assert_eq!(fx.store().receipts().unwrap(), vec![receipt.clone()]);
    assert!(receipt.id > 0);

    let log = fx.logs();
    let last = log.last().unwrap();
    assert_eq!(
        (last.action.as_str(), last.result.as_str()),
        ("purge", "ok")
    );
    assert_eq!(last.path, e.item.original_path);
}

/// S1: links inside the item are deleted as links; what they point to stays.
#[test]
fn s1_purge_deletes_links_not_what_they_point_to() {
    let (fx, e, inside) = held_npm();
    let o = outside(&fx);
    junction(&inside.join("j"), &o);
    let dir_link = std::os::windows::fs::symlink_dir(&o, inside.join("d")).is_ok();
    let file_link =
        std::os::windows::fs::symlink_file(o.join("keep.bin"), inside.join("f.bin")).is_ok();
    if !dir_link || !file_link {
        eprintln!("symbolic links could not be made here (no privilege): tested the junction");
    }
    let r = run(&fx, &[e.id]);
    assert!(
        matches!(r.items[0].1, PurgeOutcome::Deleted { .. }),
        "{r:?}"
    );
    assert_outside_intact(&o);
    assert!(!container(&fx, &e).exists());
}

/// S1 (E3): an inner folder swapped for a junction while the purge runs is not followed: each
/// entry is opened from its parent's handle and a link is deleted as a link.
#[test]
fn s1_a_folder_swapped_for_a_junction_while_purging_is_not_followed() {
    let (mut fx, e, inside) = held_npm();
    let o = outside(&fx);
    // "aa" lists first, so it is taken last: the swap happens before it is opened.
    write_file(&inside.join(r"aa\inner.bin"), 5);
    let moved = fx.dir.path().join("moved-aa");
    let swapped = Arc::new(AtomicBool::new(false));
    let (i2, o2, m2, s2) = (inside.clone(), o.clone(), moved.clone(), swapped.clone());
    fx.env.hook = Some(Box::new(move |at, _| {
        if at == Point::Deleting && !s2.swap(true, Ordering::SeqCst) {
            fs::rename(i2.join("aa"), &m2).unwrap();
            junction(&i2.join("aa"), &o2);
        }
        Flow::Go
    }));
    let r = run(&fx, &[e.id]);
    assert!(swapped.load(Ordering::SeqCst));
    assert!(
        matches!(r.items[0].1, PurgeOutcome::Deleted { .. }),
        "{r:?}"
    );
    assert_outside_intact(&o);
    assert!(moved.join("inner.bin").exists(), "moved away: not purged");
    assert!(!container(&fx, &e).exists());
}

/// S5: a file that cannot be deleted leaves `partial` with the size left; a retry goes on.
#[test]
fn s5_a_locked_file_leaves_partial_and_a_retry_finishes() {
    let (fx, e, inside) = held_npm();
    let lock = hold(&inside.join("b.bin"), R | W);
    let r = run(&fx, &[e.id]);
    match &r.items[0].1 {
        PurgeOutcome::Partial {
            failed,
            remaining_bytes,
            first_error,
            ..
        } => {
            assert_eq!((*failed, *remaining_bytes), (1, Some(200)));
            assert!(first_error.as_deref().unwrap().contains("b.bin"));
        }
        other => panic!("{other:?}"),
    }
    let after = fx.store().get(e.id).unwrap().unwrap();
    assert_eq!(
        (after.status, after.remaining_bytes),
        (Status::Partial, Some(200))
    );
    assert_eq!(r.receipt.as_ref().unwrap().failed_items, 1);
    assert!(inside.join("b.bin").exists());
    assert!(!inside.join("_cacache").exists(), "the rest went");
    let log = fx.logs();
    assert_eq!(log.last().unwrap().result, "partial");

    drop(lock);
    let r = run(&fx, &[e.id]);
    assert!(
        matches!(r.items[0].1, PurgeOutcome::Deleted { .. }),
        "{r:?}"
    );
    let receipt = r.receipt.unwrap();
    assert_eq!(
        (receipt.expected_bytes, receipt.failed_items),
        (Some(200), 0)
    );
    assert_eq!(status(&fx, e.id), Status::Deleted);
    assert!(!container(&fx, &e).exists());
    assert_eq!(fx.store().receipts().unwrap().len(), 2);
}

/// S8: a purge never opens a file's contents. A cloud-attribute file held open by another
/// program that shares only deletion is still deleted: an open asking to read or write its
/// data would have been refused.
#[test]
fn s8_purge_opens_no_file_contents() {
    let (fx, e, inside) = held_npm();
    let file = inside.join("cloud.bin");
    write_file(&file, 10);
    let _attr = offline(&file);
    let holder = hold(&file, D);
    let r = run(&fx, &[e.id]);
    assert!(
        matches!(r.items[0].1, PurgeOutcome::Deleted { .. }),
        "{r:?}"
    );
    drop(holder);
    assert!(!container(&fx, &e).exists());
}

#[test]
fn t6_read_only_hidden_system_deep_and_empty() {
    let (fx, e, inside) = held_npm();
    let ro = inside.join("ro.bin");
    write_file(&ro, 3);
    let mut p = fs::metadata(&ro).unwrap().permissions();
    p.set_readonly(true);
    fs::set_permissions(&ro, p).unwrap();
    let hs = inside.join("hs.bin");
    write_file(&hs, 4);
    let st = std::process::Command::new("attrib")
        .args(["+H", "+S"])
        .arg(&hs)
        .status()
        .unwrap();
    assert!(st.success());
    fs::create_dir(inside.join("empty")).unwrap();
    let mut deep = inside.join("deep");
    for i in 0..480 {
        deep.push(format!("d{i:03}"));
    }
    write_verbatim(&deep.join("leaf.bin"), 1);

    let r = run(&fx, &[e.id]);
    assert!(
        matches!(r.items[0].1, PurgeOutcome::Deleted { .. }),
        "{r:?}"
    );
    assert!(!container(&fx, &e).exists());
}

struct NoPick;
impl FolderPicker for NoPick {
    fn pick(&self) -> Result<Option<PathBuf>, String> {
        panic!("not asked")
    }
}

#[test]
fn t6_only_held_partial_or_orphan_entries_are_purged() {
    let (fx, e, _) = held_npm();
    restore::restore(&fx.session, &fx.env, e.id, How::Original, &NoPick).unwrap();
    let r = run(&fx, &[e.id, 999]);
    assert_eq!(
        r.items,
        vec![
            (
                e.id,
                PurgeOutcome::Skipped {
                    why: PurgeSkip::NotPurgeable {
                        status: Status::Restored
                    }
                }
            ),
            (
                999,
                PurgeOutcome::Skipped {
                    why: PurgeSkip::NotFound
                }
            ),
        ]
    );
    assert_eq!(r.receipt, None, "nothing was started");
    assert!(fx.store().receipts().unwrap().is_empty());
    assert!(
        fx.path(NPM).join("b.bin").exists(),
        "the restored item is untouched"
    );
    let refused = fx
        .logs()
        .iter()
        .filter(|l| {
            l.action == "refused"
                && l.detail
                    .as_deref()
                    .is_some_and(|d| d.starts_with("완전 삭제"))
        })
        .count();
    assert_eq!(refused, 2);
}

/// A record-less item folder ("기록 없는 항목") can only be purged; it goes whole.
#[test]
fn t6_an_orphan_is_purged() {
    let (fx, e, _) = held_npm();
    fs::remove_dir_all(fx.env.db.parent().unwrap()).unwrap();
    fs::remove_file(manifest(&fx, &e)).unwrap();
    fs::create_dir(container(&fx, &e).join("stray")).unwrap();
    store::reconcile(&fx.store(), &w(), &fx.folder()).unwrap();
    assert_eq!(status(&fx, e.id), Status::Orphan);

    let r = run(&fx, &[e.id]);
    assert!(
        matches!(r.items[0].1, PurgeOutcome::Deleted { .. }),
        "{r:?}"
    );
    assert_eq!(
        r.receipt.unwrap().expected_bytes,
        Some(500),
        "measured, nothing recorded"
    );
    assert_eq!(status(&fx, e.id), Status::Deleted);
    assert!(!container(&fx, &e).exists());
}

#[test]
fn t6_an_item_gone_from_the_quarantine_folder_is_recorded_missing() {
    let (fx, e, _) = held_npm();
    fs::remove_dir_all(container(&fx, &e)).unwrap();
    let r = run(&fx, &[e.id]);
    assert_eq!(
        r.items,
        vec![(
            e.id,
            PurgeOutcome::Skipped {
                why: PurgeSkip::Gone
            }
        )]
    );
    assert_eq!(status(&fx, e.id), Status::Missing);
}

/// A6: the record failing after the delete is settled by reconcile from the disk.
#[test]
fn a6_the_record_failing_after_the_purge_is_reconciled() {
    let (mut fx, e, _) = held_npm();
    fx.env.hook = Some(Box::new(|at, _| {
        if at == Point::Deleting {
            Flow::FailStore
        } else {
            Flow::Go
        }
    }));
    let r = run(&fx, &[e.id]);
    assert!(
        matches!(r.items[0].1, PurgeOutcome::Deleted { .. }),
        "{r:?}"
    );
    assert_eq!(status(&fx, e.id), Status::Deleted);
    assert!(!container(&fx, &e).exists());
    assert!(!manifest(&fx, &e).exists());
}

#[test]
fn a_running_job_refuses_a_purge_and_it_is_logged() {
    let (fx, e, inside) = held_npm();
    let job = fx.session.begin_job().unwrap();
    assert!(matches!(
        purge(&fx.session, &fx.env, &[e.id], &mut |_| {}),
        Err(Refused::Busy(_))
    ));
    drop(job);
    assert!(inside.join("b.bin").exists());
    assert_eq!(status(&fx, e.id), Status::Held);
    assert_eq!(fx.logs().last().unwrap().action, "refused");
}
