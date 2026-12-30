//! Restore (T5) on fixtures under `C:\ClearCache_TestZone\scan-tests\`: items quarantined by
//! the real job (`quarantine_tests` harness), then restored.

use super::*;
use crate::core::protect::ProtectContext;
use crate::core::quarantine::tests::{npm, scan, scan_home, test_env, w, Fx, NPM};
use crate::core::scan::syncroots::SyncRootDetection;
use crate::core::scan::tests::t4::env_for;
use crate::core::testzone::{fixture, junction, write_file};
use std::fs;
use std::sync::Mutex;

/// Hands out a fixed answer, and counts that it was asked.
struct Picks(Mutex<Vec<Result<Option<PathBuf>, String>>>);

impl Picks {
    fn of(answer: Result<Option<PathBuf>, String>) -> Self {
        Picks(Mutex::new(vec![answer]))
    }
}

impl FolderPicker for Picks {
    fn pick(&self) -> Result<Option<PathBuf>, String> {
        self.0.lock().unwrap().pop().expect("asked once")
    }
}

struct NoPick;
impl FolderPicker for NoPick {
    fn pick(&self) -> Result<Option<PathBuf>, String> {
        panic!("the dialog is only for PickLocation")
    }
}

/// `npm-cache` quarantined; its entry id.
fn held_npm() -> (Fx, i64) {
    let fx = scan(npm);
    let r = fx.quarantine(&[NPM]);
    assert_eq!(r.moved(), 1, "{:?}", r.items);
    let id = fx.store().entries().unwrap()[0].id;
    (fx, id)
}

fn restore_as(fx: &Fx, id: i64, how: How) -> Result<Restored, RestoreError> {
    restore(&fx.session, &fx.env, id, how, &NoPick)
}

fn status(fx: &Fx, id: i64) -> Status {
    fx.store().get(id).unwrap().unwrap().status
}

fn day_left(fx: &Fx) -> usize {
    let day = fx.folder().path().join(store::local_day());
    fs::read_dir(day).map(|d| d.count()).unwrap_or(0)
}

#[test]
fn s12_restores_to_the_original_place_and_cleans_up() {
    let (fx, id) = held_npm();
    let r = restore_as(&fx, id, How::Original).unwrap();
    assert_eq!(r.path, fx.path(NPM));
    assert!(!r.renamed);
    assert_eq!(fs::metadata(fx.path(NPM).join("b.bin")).unwrap().len(), 200);
    assert_eq!(status(&fx, id), Status::Restored);
    assert_eq!(day_left(&fx), 0, "item folder and manifest removed");
    let logs = fx.logs();
    assert!(logs
        .iter()
        .any(|l| l.action == "restore" && l.result == "ok"));
    // Done once: a second restore is refused by the state.
    assert_eq!(
        restore_as(&fx, id, How::Original),
        Err(RestoreError::NotHeld {
            status: Status::Restored
        })
    );
    assert_eq!(
        restore_as(&fx, 999, How::Original),
        Err(RestoreError::NotFound)
    );
}

#[test]
fn conflict_is_reported_and_side_by_side_takes_the_next_free_name() {
    let (fx, id) = held_npm();
    // The app made its cache again meanwhile.
    write_file(&fx.path(NPM).join("new.bin"), 3);
    assert_eq!(
        restore_as(&fx, id, How::Original),
        Err(RestoreError::Conflict {
            name: "npm-cache".into()
        })
    );
    assert_eq!(status(&fx, id), Status::Held, "nothing changed");
    assert!(fx.path(NPM).join("new.bin").exists());
    fs::create_dir(fx.path(r"AppData\Local\npm-cache (restored)")).unwrap();
    let r = restore_as(&fx, id, How::SideBySide).unwrap();
    assert!(r.renamed);
    assert_eq!(r.path, fx.path(r"AppData\Local\npm-cache (restored 2)"));
    assert!(r.path.join("b.bin").exists());
    assert!(
        fx.path(NPM).join("new.bin").exists(),
        "the existing one stays"
    );
    let e = fx.store().get(id).unwrap().unwrap();
    assert_eq!(e.status, Status::Restored);
    assert_eq!(e.restore_path.as_deref(), r.path.to_str());
}

#[test]
fn restored_names_keep_a_file_extension_last() {
    assert_eq!(restored_name("cache", true, 1), "cache (restored)");
    assert_eq!(restored_name("cache.d", true, 2), "cache.d (restored 2)");
    assert_eq!(restored_name("a.txt", false, 1), "a (restored).txt");
    assert_eq!(restored_name(".npmrc", false, 3), ".npmrc (restored 3)");
}

#[test]
fn a_missing_parent_is_refused_with_the_other_place_offered() {
    let (fx, id) = held_npm();
    fs::rename(fx.path(r"AppData\Local"), fx.dir.path().join("gone")).unwrap();
    let e = restore_as(&fx, id, How::Original).unwrap_err();
    assert!(
        matches!(&e, RestoreError::Destination { why, offer_pick: true } if why.contains("상위 폴더가 없습니다")),
        "{e:?}"
    );
    assert!(
        !fx.path(r"AppData\Local").exists(),
        "the app makes no parent folder"
    );
    assert_eq!(status(&fx, id), Status::Held);
    assert!(fx
        .logs()
        .iter()
        .any(|l| l.action == "refused" && l.detail.as_deref() == Some(&format!("복원 #{id}"))));
}

#[test]
fn s12_a_sync_root_there_now_is_refused() {
    let (mut fx, id) = held_npm();
    fx.env = test_env(
        fx.dir.path(),
        &fx.home,
        fx.env.rules.clone(),
        vec![fx.path(r"AppData\Local")],
    );
    let e = restore_as(&fx, id, How::Original).unwrap_err();
    assert!(
        matches!(
            e,
            RestoreError::Destination {
                offer_pick: true,
                ..
            }
        ),
        "{e:?}"
    );
    assert_eq!(status(&fx, id), Status::Held);
}

#[test]
fn s12_a_sync_marker_above_is_refused() {
    let (fx, id) = held_npm();
    // Syncthing marks its roots with a folder of its own (M4 T0).
    fs::create_dir(fx.path(r"AppData\.stfolder")).unwrap();
    let e = restore_as(&fx, id, How::Original).unwrap_err();
    assert!(
        matches!(&e, RestoreError::Destination { why, .. } if why.contains("동기화")),
        "{e:?}"
    );
}

#[test]
fn s7_sync_detection_failing_refuses_the_user_folder() {
    let (mut fx, id) = held_npm();
    let home = fx.home.clone();
    fx.env.protect = Box::new(move || {
        struct Failing;
        impl crate::core::scan::syncroots::SyncRootSource for Failing {
            fn name(&self) -> &'static str {
                "failing"
            }
            fn read(&self) -> Result<Vec<PathBuf>, String> {
                Err("x".into())
            }
        }
        ProtectContext::new(
            env_for(&home),
            &SyncRootDetection::detect(&[Box::new(Failing)]),
        )
    });
    assert!(matches!(
        restore_as(&fx, id, How::Original),
        Err(RestoreError::Destination { .. })
    ));
}

#[test]
fn a_parent_that_became_a_junction_is_refused() {
    let (fx, id) = held_npm();
    let real = fx.dir.path().join("elsewhere");
    fs::create_dir(&real).unwrap();
    fs::remove_dir(fx.path(r"AppData\Local")).unwrap_or_else(|_| {
        fs::rename(fx.path(r"AppData\Local"), fx.dir.path().join("old-local")).unwrap()
    });
    junction(&fx.path(r"AppData\Local"), &real);
    let e = restore_as(&fx, id, How::Original).unwrap_err();
    assert!(
        matches!(&e, RestoreError::Destination { why, .. } if why.contains("링크")),
        "{e:?}"
    );
    assert_eq!(
        fs::read_dir(&real).unwrap().count(),
        0,
        "nothing went through the link"
    );
}

#[test]
fn s10_another_volume_is_refused() {
    let (mut fx, id) = held_npm();
    fx.env.same_volume = |_, _| false;
    assert!(matches!(
        restore_as(&fx, id, How::Original),
        Err(RestoreError::Destination { why, .. }) if why.contains("다른 드라이브")
    ));
    assert_eq!(status(&fx, id), Status::Held);
}

#[test]
fn the_item_changed_in_the_quarantine_folder_is_refused() {
    let (fx, id) = held_npm();
    let e = fx.store().get(id).unwrap().unwrap();
    let inside = fx.inside(&e);
    fs::rename(&inside, inside.with_file_name("other")).unwrap();
    fs::create_dir(&inside).unwrap();
    assert_eq!(
        restore_as(&fx, id, How::Original),
        Err(RestoreError::ItemChanged {
            what: "다른 항목(파일 ID)".into()
        })
    );
    assert!(!fx.path(NPM).exists());
}

// ----- another place (Q2) -----

#[test]
fn pick_location_restores_into_the_picked_folder() {
    let (fx, id) = held_npm();
    let to = fx.dir.path().join("picked");
    fs::create_dir(&to).unwrap();
    let r = restore(
        &fx.session,
        &fx.env,
        id,
        How::PickLocation,
        &Picks::of(Ok(Some(to.clone()))),
    )
    .unwrap();
    assert_eq!(r.path, to.join("npm-cache"));
    assert!(r.path.join("b.bin").exists());
    assert_eq!(status(&fx, id), Status::Restored);
}

#[test]
fn pick_location_with_the_name_taken_goes_side_by_side() {
    let (fx, id) = held_npm();
    let to = fx.dir.path().join("picked");
    fs::create_dir_all(to.join("npm-cache")).unwrap();
    let r = restore(
        &fx.session,
        &fx.env,
        id,
        How::PickLocation,
        &Picks::of(Ok(Some(to.clone()))),
    )
    .unwrap();
    assert_eq!(r.path, to.join("npm-cache (restored)"));
    assert!(r.renamed);
}

#[test]
fn pick_location_cancelled_or_failed_changes_nothing() {
    let (fx, id) = held_npm();
    let picks = Picks::of(Ok(None));
    assert_eq!(
        restore(&fx.session, &fx.env, id, How::PickLocation, &picks),
        Err(RestoreError::Cancelled)
    );
    let picks = Picks::of(Err("창 오류".into()));
    assert!(matches!(
        restore(&fx.session, &fx.env, id, How::PickLocation, &picks),
        Err(RestoreError::Failed { .. })
    ));
    assert_eq!(status(&fx, id), Status::Held);
    // A closed dialog is not a refusal; the failure is.
    let refused: Vec<_> = fx
        .logs()
        .into_iter()
        .filter(|l| l.action == "refused")
        .collect();
    assert_eq!(refused.len(), 1);
}

#[test]
fn pick_location_gets_the_same_checks() {
    let (fx, id) = held_npm();
    let pick = |p: PathBuf| {
        let e = restore(
            &fx.session,
            &fx.env,
            id,
            How::PickLocation,
            &Picks::of(Ok(Some(p))),
        )
        .unwrap_err();
        match e {
            RestoreError::Destination { why, offer_pick } => {
                assert!(!offer_pick);
                why
            }
            e => panic!("{e:?}"),
        }
    };
    // Inside the quarantine folder, outside the TestZone (debug), a folder that is not there.
    assert!(pick(fx.folder().path().to_path_buf()).contains("격리함 안"));
    assert!(pick(PathBuf::from(r"C:\Windows")).contains("TestZone"));
    assert!(pick(fx.dir.path().join("none")).contains("상위 폴더가 없습니다"));
    assert_eq!(status(&fx, id), Status::Held);
}

// ----- stops -----

#[test]
fn a_stop_before_the_rename_reconciles_back_to_held() {
    let (mut fx, id) = held_npm();
    fx.env.hook = Some(Box::new(|at, _| {
        if at == Point::BeforeRename {
            Flow::Crash
        } else {
            Flow::Go
        }
    }));
    assert!(restore_as(&fx, id, How::Original).is_err());
    assert_eq!(status(&fx, id), Status::Restoring);
    let store = fx.store();
    store::reconcile(&store, &w(), &fx.folder()).unwrap();
    assert_eq!(status(&fx, id), Status::Held);
    assert!(!fx.path(NPM).exists());
}

#[test]
fn a_stop_after_the_rename_reconciles_to_restored() {
    let (mut fx, id) = held_npm();
    fx.env.hook = Some(Box::new(|at, _| {
        if at == Point::AfterRename {
            Flow::Crash
        } else {
            Flow::Go
        }
    }));
    assert!(restore_as(&fx, id, How::Original).is_err());
    let store = fx.store();
    store::reconcile(&store, &w(), &fx.folder()).unwrap();
    assert_eq!(status(&fx, id), Status::Restored);
    assert!(fx.path(NPM).join("b.bin").exists());
}

#[test]
fn a6_the_record_failing_after_the_move_is_reconciled() {
    let (mut fx, id) = held_npm();
    fx.env.hook = Some(Box::new(|at, _| {
        if at == Point::AfterRename {
            Flow::FailStore
        } else {
            Flow::Go
        }
    }));
    let r = restore_as(&fx, id, How::Original).unwrap();
    assert_eq!(r.path, fx.path(NPM));
    assert_eq!(status(&fx, id), Status::Restored);
}

#[test]
fn a_running_job_refuses_a_restore() {
    let (fx, id) = held_npm();
    let _job = fx.session.begin_job().unwrap();
    assert!(matches!(
        restore_as(&fx, id, How::Original),
        Err(RestoreError::Refused { .. })
    ));
}

/// S12: a scan through an 8.3 name records the long name, so the original place is compared
/// in its real form even after it is gone.
#[test]
fn s12_an_item_scanned_through_a_short_name_is_recorded_long() {
    let dir = fixture();
    let long = dir.path().join("Long User Folder");
    fs::create_dir(&long).unwrap();
    let Some(short) = crate::core::protect::short_name_for_test(&long) else {
        eprintln!("8.3 names are off on this volume: skipped");
        return;
    };
    assert_ne!(short, long);
    let fx = scan_home(dir, short.clone(), long.clone(), npm, false);
    let r = fx.quarantine(&[NPM]);
    assert_eq!(r.moved(), 1, "{:?}", r.items);
    let e = &fx.store().entries().unwrap()[0];
    assert_eq!(Path::new(&e.item.original_path), long.join(NPM));
    let restored = restore(&fx.session, &fx.env, e.id, How::Original, &NoPick).unwrap();
    assert_eq!(restored.path, long.join(NPM));
    assert!(long.join(NPM).join("b.bin").exists());
}

// ----- 사용자 2026-12-30: a restored row is back without a new scan -----

fn blocked_of(fx: &Fx, rel: &str) -> Option<crate::core::scan::tree::Blocked> {
    fx.session.result().unwrap().nodes[fx.id(rel) as usize]
        .blocked
        .clone()
}

/// Restored to its place under its own name: the row (and the rows below it) are as before
/// the move, it can be checked and quarantined again in the same scan.
#[test]
fn restored_to_its_place_the_row_can_be_quarantined_again() {
    use crate::core::scan::tree::Blocked;
    let fx = scan(|h| write_file(&h.join(r"stuff\sub\a.bin"), 100));
    let below = r"stuff\sub";
    let was = blocked_of(&fx, below);
    let r = fx.quarantine(&["stuff"]);
    assert_eq!(r.moved(), 1, "{:?}", r.items);
    let id = fx.store().entries().unwrap()[0].id;
    assert_eq!(blocked_of(&fx, "stuff"), Some(Blocked::Quarantined));
    assert_eq!(blocked_of(&fx, below), Some(Blocked::Quarantined));
    restore_as(&fx, id, How::Original).unwrap();
    assert_eq!(blocked_of(&fx, "stuff"), None);
    assert_eq!(blocked_of(&fx, below), was, "the row below is as before");
    let r = fx.quarantine(&["stuff"]);
    assert_eq!(r.moved(), 1, "{:?}", r.items);
    assert_eq!(fx.store().entries().unwrap().len(), 2);
}

/// Restored beside a folder of the same name: not where the scan saw it, so the row stays
/// "격리함으로 옮김" until a new scan.
#[test]
fn restored_side_by_side_the_row_stays_moved() {
    let (fx, id) = held_npm();
    fs::create_dir_all(fx.path(NPM)).unwrap();
    let r = restore_as(&fx, id, How::SideBySide).unwrap();
    assert!(r.renamed);
    assert_eq!(
        blocked_of(&fx, NPM),
        Some(crate::core::scan::tree::Blocked::Quarantined)
    );
}

/// [선택 모두 해제] unchecks the user's own rows and the "자동" ones.
#[test]
fn clear_all_unchecks_every_row() {
    let fx = scan(npm);
    fx.select(&[fx.id(NPM)]);
    assert_eq!(
        crate::core::selection::view(&fx.session)
            .unwrap()
            .total
            .selected,
        1
    );
    let v = crate::core::selection::clear_all(&fx.session, fx.gen).unwrap();
    assert_eq!(v.total.selected, 0);
    assert!(
        crate::core::selection::clear_all(&fx.session, fx.gen + 1).is_err(),
        "another scan's press"
    );
}
