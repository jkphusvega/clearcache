//! `store` on fixtures under `C:\ClearCache_TestZone\scan-tests\`: the database file (schema,
//! broken, locked, newer), the records, manifests, and reconcile after a stop at each step of a
//! move, restore and purge.

use super::*;
use crate::core::quarantine::fsops::Access;
use crate::core::testzone::{fixture, write_file};
use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use tempfile::TempDir;

const DAY: &str = "2026-12-29";

fn w() -> DiskWrite {
    guard::begin().expect("tests run unelevated")
}

fn db_path(fx: &TempDir) -> PathBuf {
    fx.path().join(r"db\t.db")
}

fn entry(n: u64) -> NewEntry {
    NewEntry {
        original_path: format!(r"C:\x\item{n}"),
        item_name: format!("item{n}"),
        day: DAY.into(),
        is_dir: true,
        size_logical: n,
        size_exclusive: Some(n),
        file_id: format!("{n:016x}:00"),
        moved_at: 1_700_000_000,
    }
}

// ----- the database file -----

#[test]
fn t2_new_db_has_the_schema_and_reopens() {
    let fx = fixture();
    let o = Store::open(&db_path(&fx)).unwrap();
    assert!(o.moved_aside.is_none());
    assert!(o.store.entries().unwrap().is_empty());
    let id = o.store.begin_move(&entry(1)).unwrap();
    drop(o);
    let again = Store::open(&db_path(&fx)).unwrap();
    assert!(again.moved_aside.is_none());
    assert_eq!(again.store.get(id).unwrap().unwrap().item, entry(1));
}

#[test]
fn t2_newer_schema_is_refused_and_left_alone() {
    let fx = fixture();
    drop(Store::open(&db_path(&fx)).unwrap());
    let c = Connection::open(db_path(&fx)).unwrap();
    c.execute("UPDATE schema_version SET version = 2", [])
        .unwrap();
    drop(c);
    assert!(matches!(
        Store::open(&db_path(&fx)),
        Err(StoreError::Newer(2))
    ));
    assert_eq!(fs::read_dir(fx.path().join("db")).unwrap().count(), 1);
}

fn siblings(fx: &TempDir) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(fx.path().join("db"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn t2_broken_db_is_moved_aside_and_made_anew() {
    let fx = fixture();
    fs::create_dir_all(fx.path().join("db")).unwrap();
    let junk = vec![b'x'; 8192];
    fs::write(db_path(&fx), &junk).unwrap();
    let o = Store::open(&db_path(&fx)).unwrap();
    let aside = o.moved_aside.clone().expect("moved aside");
    assert_eq!(fs::read(&aside).unwrap(), junk, "kept, not deleted");
    let names = siblings(&fx);
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names[1].starts_with("t.db.broken-"), "{names:?}");
    // The new one works.
    o.store.begin_move(&entry(1)).unwrap();
}

#[test]
fn t2_database_with_other_tables_is_moved_aside() {
    let fx = fixture();
    fs::create_dir_all(fx.path().join("db")).unwrap();
    let c = Connection::open(db_path(&fx)).unwrap();
    c.execute("CREATE TABLE other(x)", []).unwrap();
    drop(c);
    let o = Store::open(&db_path(&fx)).unwrap();
    assert!(o.moved_aside.is_some());
    assert!(o.store.entries().unwrap().is_empty());
}

#[test]
fn t2_locked_db_is_refused_and_not_moved() {
    let fx = fixture();
    drop(Store::open(&db_path(&fx)).unwrap());
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(db_path(&fx))
        .unwrap();
    assert!(matches!(
        Store::open(&db_path(&fx)),
        Err(StoreError::Unavailable(_))
    ));
    drop(lock);
    assert_eq!(siblings(&fx), ["t.db"]);
    assert!(Store::open(&db_path(&fx)).unwrap().moved_aside.is_none());
}

// ----- records -----

#[test]
fn t2_ids_are_never_reused() {
    let fx = fixture();
    let s = Store::open(&db_path(&fx)).unwrap().store;
    assert_eq!(s.begin_move(&entry(1)).unwrap(), 1);
    assert_eq!(s.begin_move(&entry(2)).unwrap(), 2);
    s.forget_move(2).unwrap();
    assert_eq!(s.begin_move(&entry(3)).unwrap(), 3);
    s.bump_sequence(10).unwrap();
    assert_eq!(s.begin_move(&entry(4)).unwrap(), 11);
    s.bump_sequence(5).unwrap();
    assert_eq!(s.begin_move(&entry(5)).unwrap(), 12);
}

#[test]
fn t2_steps_need_the_right_state() {
    let fx = fixture();
    let s = Store::open(&db_path(&fx)).unwrap().store;
    let id = s.begin_move(&entry(1)).unwrap();
    let state = |status| StoreError::State { id, status };
    assert_eq!(
        s.transition(id, &[Status::Held], Status::Purging, None, None),
        Err(state(Some(Status::Moving)))
    );
    assert_eq!(
        s.begin_restore(id, r"C:\x"),
        Err(state(Some(Status::Moving)))
    );
    s.transition(id, &[Status::Moving], Status::Held, None, None)
        .unwrap();
    assert_eq!(s.forget_move(id), Err(state(Some(Status::Held))));
    s.begin_restore(id, r"C:\x\item1").unwrap();
    let e = s.get(id).unwrap().unwrap();
    assert_eq!(e.status, Status::Restoring);
    assert_eq!(e.restore_path.as_deref(), Some(r"C:\x\item1"));
    s.transition(id, &[Status::Restoring], Status::Held, Some(7), Some("n"))
        .unwrap();
    let e = s.get(id).unwrap().unwrap();
    assert_eq!((e.remaining_bytes, e.note.as_deref()), (Some(7), Some("n")));
    assert_eq!(
        s.transition(99, &[Status::Held], Status::Purging, None, None),
        Err(StoreError::State {
            id: 99,
            status: None
        })
    );
}

#[test]
fn t2_log_and_receipts_round_trip() {
    let fx = fixture();
    let s = Store::open(&db_path(&fx)).unwrap().store;
    s.log(&LogEntry {
        action: Action::Refused,
        path: r"C:\x\a".into(),
        size_bytes: Some(5),
        outcome: Outcome::Refused,
        error: Some("세대가 다름".into()),
        detail: None,
    })
    .unwrap();
    let logs = s.logs().unwrap();
    assert_eq!(logs.len(), 1);
    assert_eq!(
        (
            logs[0].action.as_str(),
            logs[0].result.as_str(),
            logs[0].size_bytes
        ),
        ("refused", "refused", Some(5))
    );
    let r = Receipt {
        at: 1,
        entry_ids: vec![1, 2],
        expected_bytes: Some(100),
        measured_bytes: Some(-3),
        failed_items: 1,
        free_before: Some(10),
        free_after: Some(7),
        note: Some("주의".into()),
        ..Receipt::default()
    };
    let id = s.add_receipt(&r).unwrap();
    assert_eq!(s.receipts().unwrap(), [Receipt { id, ..r }]);
}

// ----- the quarantine folder, manifests and reconcile -----

/// Fields drop in order: the store and the held folders close before the fixture is removed.
struct Setup {
    store: Store,
    folder: UserFolder,
    fx: TempDir,
}

fn setup() -> Setup {
    let fx = fixture();
    let store = Store::open(&db_path(&fx)).unwrap().store;
    let folder = guard::open_user_folder(&w(), &fx.path().join("q")).unwrap();
    Setup { fx, store, folder }
}

impl Setup {
    fn path(&self, rel: &str) -> PathBuf {
        self.fx.path().join(rel)
    }

    /// The database file is lost: closed, deleted and made anew.
    fn lose_db(&mut self) {
        self.store = Store::open(&self.path(r"db\other.db")).unwrap().store;
        fs::remove_file(db_path(&self.fx)).unwrap();
        self.store = Store::open(&db_path(&self.fx)).unwrap().store;
    }

    fn day(&self) -> Handle {
        self.folder.day_dir(&w(), DAY).unwrap()
    }

    /// The item folder of `id`, and the item path inside it.
    fn inside(&self, id: i64, name: &str) -> PathBuf {
        self.folder.path().join(DAY).join(id.to_string()).join(name)
    }

    fn reconcile(&self) -> ReconcileReport {
        reconcile(&self.store, &w(), &self.folder).unwrap()
    }

    fn status(&self, id: i64) -> Status {
        self.store.get(id).unwrap().unwrap().status
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Stop {
    BeforeFolder,
    BeforeRename,
    AfterRename,
    Done,
}

/// The steps T4 takes (M4 design 3, 10-13), stopping after `stop`.
fn quarantine(s: &Setup, rel: &str, stop: Stop) -> i64 {
    let path = s.path(rel);
    let name = path.file_name().unwrap().to_owned();
    let chain = fsops::hold_chain(path.parent().unwrap()).unwrap();
    let h = fsops::open_in(chain.dir(), &name, Access::Move).unwrap();
    let i = fsops::info(&h).unwrap();
    let e = NewEntry {
        original_path: path.display().to_string(),
        item_name: name.to_string_lossy().into_owned(),
        day: DAY.into(),
        is_dir: i.is_dir,
        size_logical: 10,
        size_exclusive: None,
        file_id: i.id.to_hex(),
        moved_at: now_unix(),
    };
    let id = s.store.begin_move(&e).unwrap();
    if stop == Stop::BeforeFolder {
        return id;
    }
    let day = s.day();
    let c = fsops::create_dir_in(&w(), &day, OsStr::new(&id.to_string()), None).unwrap();
    write_manifest(&w(), &day, &Manifest::new(id, &e)).unwrap();
    if stop == Stop::BeforeRename {
        return id;
    }
    fsops::rename_into(&w(), &h, &c, &name).unwrap();
    if stop == Stop::AfterRename {
        return id;
    }
    s.store
        .transition(id, &[Status::Moving], Status::Held, None, None)
        .unwrap();
    id
}

/// Moves a held item back to `to` (its original place), as T5 will, without finishing.
fn restore_rename(s: &Setup, id: i64, to: &Path) {
    s.store
        .begin_restore(id, &to.display().to_string())
        .unwrap();
    let day = s.day();
    let c = fsops::hold_dir_in(&day, OsStr::new(&id.to_string())).unwrap();
    let name = to.file_name().unwrap();
    let h = fsops::open_in(&c, name, Access::Move).unwrap();
    let dest = fsops::hold_chain(to.parent().unwrap()).unwrap();
    fsops::rename_into(&w(), &h, dest.dir(), name).unwrap();
}

#[test]
fn t2_manifest_round_trip_never_rewritten() {
    let s = setup();
    let day = s.day();
    let m = Manifest::new(7, &entry(7));
    write_manifest(&w(), &day, &m).unwrap();
    assert_eq!(write_manifest(&w(), &day, &m), Err(FsError::NameCollision));
    assert_eq!(read_manifest(&day, 7).unwrap(), m);
    // A manifest whose id is not its file name is not believed.
    fs::write(
        s.folder.path().join(DAY).join("8.json"),
        serde_json::to_vec(&m).unwrap(),
    )
    .unwrap();
    assert!(read_manifest(&day, 8).is_err());
}

#[test]
fn t2_reconcile_stop_after_rename_is_held() {
    let s = setup();
    write_file(&s.path(r"src\cache\a.bin"), 100);
    let id = quarantine(&s, r"src\cache", Stop::AfterRename);
    let r = s.reconcile();
    assert_eq!(r.changes.len(), 1, "{r:?}");
    assert_eq!(s.status(id), Status::Held);
    assert!(s.inside(id, "cache").join("a.bin").exists());
    let logs = s.store.logs().unwrap();
    assert_eq!(logs.last().unwrap().action, "reconcile");
}

#[test]
fn t2_reconcile_stop_before_rename_forgets_the_move() {
    for stop in [Stop::BeforeFolder, Stop::BeforeRename] {
        let s = setup();
        write_file(&s.path(r"src\cache\a.bin"), 100);
        let id = quarantine(&s, r"src\cache", stop);
        s.reconcile();
        assert_eq!(s.store.get(id).unwrap(), None);
        assert!(s.path(r"src\cache\a.bin").exists());
        let day = s.folder.path().join(DAY);
        assert!(!day.join(id.to_string()).exists());
        assert!(!day.join(format!("{id}.json")).exists());
    }
}

#[test]
fn t2_reconcile_moving_found_nowhere_is_missing() {
    let s = setup();
    write_file(&s.path(r"src\cache\a.bin"), 100);
    let id = quarantine(&s, r"src\cache", Stop::BeforeRename);
    fs::remove_dir_all(s.path(r"src\cache")).unwrap();
    s.reconcile();
    assert_eq!(s.status(id), Status::Missing);
}

#[test]
fn t2_reconcile_restore_stopped_before_and_after_the_rename() {
    let s = setup();
    write_file(&s.path(r"src\a\x.bin"), 10);
    write_file(&s.path(r"src\b\x.bin"), 10);
    let a = quarantine(&s, r"src\a", Stop::Done);
    let b = quarantine(&s, r"src\b", Stop::Done);
    s.store
        .begin_restore(a, &s.path(r"src\a").display().to_string())
        .unwrap();
    restore_rename(&s, b, &s.path(r"src\b"));
    s.reconcile();
    assert_eq!(s.status(a), Status::Held);
    assert!(s.inside(a, "a").exists());
    assert_eq!(s.status(b), Status::Restored);
    assert!(s.path(r"src\b\x.bin").exists());
    let day = s.folder.path().join(DAY);
    assert!(!day.join(b.to_string()).exists() && !day.join(format!("{b}.json")).exists());
}

#[test]
fn t2_reconcile_purge_stopped_is_partial_or_deleted() {
    let s = setup();
    write_file(&s.path(r"src\a\one.bin"), 100);
    write_file(&s.path(r"src\a\sub\two.bin"), 30);
    write_file(&s.path(r"src\b\x.bin"), 10);
    let a = quarantine(&s, r"src\a", Stop::Done);
    let b = quarantine(&s, r"src\b", Stop::Done);
    for id in [a, b] {
        s.store
            .transition(id, &[Status::Held], Status::Purging, None, None)
            .unwrap();
    }
    fs::remove_file(s.inside(a, "a").join("one.bin")).unwrap();
    fs::remove_dir_all(s.inside(b, "b")).unwrap();
    s.reconcile();
    let ea = s.store.get(a).unwrap().unwrap();
    assert_eq!((ea.status, ea.remaining_bytes), (Status::Partial, Some(30)));
    assert_eq!(s.status(b), Status::Deleted);
    assert!(!s.folder.path().join(DAY).join(b.to_string()).exists());
}

#[test]
fn t2_reconcile_held_item_gone_is_missing() {
    let s = setup();
    write_file(&s.path(r"src\a\x.bin"), 10);
    let id = quarantine(&s, r"src\a", Stop::Done);
    fs::remove_dir_all(s.inside(id, "a")).unwrap();
    s.reconcile();
    assert_eq!(s.status(id), Status::Missing);
}

#[test]
fn t2_reconcile_rebuilds_lost_rows_from_manifests() {
    let mut s = setup();
    write_file(&s.path(r"src\a\x.bin"), 10);
    write_file(&s.path(r"src\b.txt"), 5);
    let a = quarantine(&s, r"src\a", Stop::Done);
    let b = quarantine(&s, r"src\b.txt", Stop::Done);
    let before_a = s.store.get(a).unwrap().unwrap();
    s.lose_db();
    let r = s.reconcile();
    assert_eq!(r.changes.len(), 2, "{r:?}");
    let got_a = s.store.get(a).unwrap().unwrap();
    assert_eq!(got_a.item, before_a.item);
    assert_eq!(got_a.status, Status::Held);
    assert_eq!(got_a.note.as_deref(), Some("기록을 다시 만듦"));
    assert_eq!(s.status(b), Status::Held);
    // New ids start after the folders found.
    assert_eq!(s.store.begin_move(&entry(9)).unwrap(), b + 1);
}

#[test]
fn t2_reconcile_folder_without_manifest_is_an_orphan() {
    let mut s = setup();
    write_file(&s.path(r"src\a\x.bin"), 10);
    let id = quarantine(&s, r"src\a", Stop::Done);
    fs::remove_file(s.folder.path().join(DAY).join(format!("{id}.json"))).unwrap();
    s.lose_db();
    s.reconcile();
    let e = s.store.get(id).unwrap().unwrap();
    assert_eq!(e.status, Status::Orphan);
    assert_eq!(e.item.item_name, "a");
    assert!(e.item.original_path.is_empty(), "cannot be restored");
}

#[test]
fn t2_reconcile_twice_changes_nothing_more() {
    let s = setup();
    write_file(&s.path(r"src\a\x.bin"), 10);
    write_file(&s.path(r"src\b\x.bin"), 10);
    quarantine(&s, r"src\a", Stop::AfterRename);
    quarantine(&s, r"src\b", Stop::Done);
    // Not ours: other names in the user folder and day folder are left alone.
    fs::create_dir(s.folder.path().join("notes")).unwrap();
    fs::create_dir(s.folder.path().join(DAY).join("007")).unwrap();
    assert_eq!(s.reconcile().changes.len(), 1);
    assert_eq!(s.reconcile(), ReconcileReport::default());
    assert_eq!(s.store.entries().unwrap().len(), 2);
}
