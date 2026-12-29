//! Selection and queue (T11) on fixtures under `C:\ClearCache_TestZone\scan-tests\`.

use super::*;
use crate::core::accounting::{FileInfo, Win32Opener};
use crate::core::scan::progress::Progress;
use crate::core::scan::tests::t5::rules_cfg;
use crate::core::scan::tree::NodeKind;
use crate::core::scan::{accounting_phase, walk_phase, ScanConfig};
use crate::core::testzone::{fixture, write_file};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Every folder with a byte in it becomes a row.
const THRESHOLD: u64 = 1;

/// Counts opens; otherwise the real opener.
#[derive(Default)]
struct Counting(AtomicU32);
impl FileOpener for Counting {
    fn open_info(&self, path: &Path) -> Result<FileInfo, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Win32Opener.open_info(path)
    }
}

struct Fx {
    _dir: tempfile::TempDir,
    root: PathBuf,
    session: Arc<ScanSession>,
    gen: u64,
    result: ScanResult,
}

impl Fx {
    fn id(&self, path: &Path) -> u32 {
        self.result
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Folder && Path::new(&n.path) == path)
            .unwrap_or_else(|| panic!("no folder row {path:?}"))
            .id
    }

    fn at(&self, rel: &str) -> u32 {
        self.id(&self.root.join(rel))
    }

    fn group_of(&self, id: u32) -> u32 {
        self.result
            .groups
            .iter()
            .find(|g| g.members.contains(&id))
            .expect("in a group")
            .id
    }

    fn toggle(&self, id: u32) -> Result<SelectionView, Refusal> {
        toggle_select(&self.session, self.gen, id)
    }

    fn state(&self, id: u32) -> Option<RowState> {
        view(&self.session)
            .unwrap()
            .rows
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.state)
    }

    fn with<T>(&self, f: impl FnOnce(&mut Selection) -> T) -> T {
        f(self.session.selection.lock().unwrap().as_mut().unwrap())
    }

    fn resume(&self) {
        let spawn = self.with(|s| {
            s.paused = false;
            claim_worker(s)
        });
        if spawn {
            spawn_worker(self.session.clone(), self.gen);
        }
    }

    /// Waits until the worker has nothing left to do.
    fn idle(&self) -> SelectionView {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let done = self.with(|s| !s.worker && (s.queue.is_empty() || s.paused));
            if done {
                return view(&self.session).unwrap();
            }
            assert!(Instant::now() < until, "worker did not finish");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn ran(&self) -> Vec<Ran> {
        self.with(|s| s.ran.clone())
    }
}

fn options(opener: Arc<dyn FileOpener + Send>, auto_check: bool, paused: bool) -> StartOptions {
    StartOptions {
        opener,
        sync: SyncRootDetection::with_roots(Vec::new()),
        max_depth: 512,
        auto_check,
        paused,
    }
}

/// Scans `dir/root` with the built-in rules (user folder `dir/home`) and starts the selection.
fn scan_with(dir: tempfile::TempDir, tweak: impl FnOnce(&mut ScanConfig), o: StartOptions) -> Fx {
    let root = dir.path().join("root");
    let mut c = rules_cfg(&root, &dir.path().join("home"), THRESHOLD);
    tweak(&mut c);
    let session = Arc::new(ScanSession::default());
    let guard = session.try_begin(None).unwrap();
    let gen = guard.generation;
    let (r, _) = walk_phase(&c, &o.sync, &Progress::default()).unwrap();
    assert!(session.set_result(gen, r.clone()));
    drop(guard);
    start(&session, gen, o);
    Fx {
        _dir: dir,
        root,
        session,
        gen,
        result: r,
    }
}

fn scan(dir: tempfile::TempDir, o: StartOptions) -> Fx {
    scan_with(dir, |_| {}, o)
}

fn files(dir: &Path, n: usize) {
    for i in 0..n {
        write_file(&dir.join(format!("f{i}.bin")), 100 * (i + 1));
    }
}

/// A project in a git repository with `n` files in its `node_modules` ("안전", auto-checked).
fn nm(proj: &Path, n: usize) {
    write_file(&proj.join("package.json"), 2);
    fs::create_dir_all(proj.join(".git")).unwrap();
    files(&proj.join("node_modules"), n);
}

/// A Rust project with `n` files in its `target` (a group of `cargo-target`).
fn tgt(proj: &Path, n: usize) {
    write_file(&proj.join("Cargo.toml"), 2);
    files(&proj.join("target"), n);
}

fn real() -> Arc<dyn FileOpener + Send> {
    Arc::new(Win32Opener)
}

/// Pressing a folder queues it, the worker calculates it, and it is selected with its own
/// result in the total; the size column gets the result too (D22).
#[test]
fn selection_press_calculates_then_selects() {
    let dir = fixture();
    files(&dir.path().join("root").join("plain"), 3);
    let fx = scan(dir, options(real(), false, false));
    let id = fx.at("plain");
    let v = fx.toggle(id).unwrap();
    assert!(matches!(
        v.rows[0].state,
        RowState::Queued { position: 1 } | RowState::Running | RowState::Selected
    ));
    let v = fx.idle();
    assert_eq!(fx.state(id), Some(RowState::Selected));
    assert_eq!(v.total.selected, 1);
    assert_eq!(v.total.status, TotalStatus::Exact);
    assert!(v.total.exclusive_bytes >= 600, "{:?}", v.total);
    let n = fx
        .session
        .with_node(fx.gen, id, |n| (n.accounting, n.exclusive_bytes));
    assert_eq!(
        n,
        Some((AccountingState::Done, Some(v.total.exclusive_bytes)))
    );

    // Pressing again unchecks it; the total is 0.
    let v = fx.toggle(id).unwrap();
    assert!(v.rows.is_empty());
    assert_eq!(v.total.exclusive_bytes, 0);
    // Checked again: the kept result is reused, no new job (D18).
    let before = fx.ran().len();
    fx.toggle(id).unwrap();
    assert_eq!(fx.ran().len(), before);
    assert_eq!(fx.state(id), Some(RowState::Selected));
}

/// D4: another generation is refused; a new scan drops the selection, the queue and "자동".
#[test]
fn selection_new_scan_resets_everything() {
    let dir = fixture();
    let root = dir.path().join("root");
    nm(&root.join("a"), 2);
    files(&root.join("plain"), 2);
    let fx = scan(dir, options(real(), true, true));
    let v = view(&fx.session).unwrap();
    assert!(v.rows.iter().any(|r| r.auto));
    assert!(v.auto_notice);
    fx.toggle(fx.at("plain")).unwrap();
    assert_eq!(
        toggle_select(&fx.session, fx.gen + 1, fx.at("plain")),
        Err(Refusal::StaleGeneration)
    );

    let _next = fx.session.try_begin(None).unwrap();
    assert!(view(&fx.session).is_none());
    assert_eq!(fx.toggle(fx.at("plain")), Err(Refusal::StaleGeneration));
}

/// Blocked rows are refused with their reason; Temp itself only through its virtual row; a
/// rest row never.
#[test]
fn selection_refuses_blocked_rows_with_reason() {
    let dir = fixture();
    let root = dir.path().join("root");
    files(&root.join("keys"), 1);
    write_file(&root.join("keys").join("id.pfx"), 10);
    files(&root.join("big"), 2);
    write_file(&root.join("loose.txt"), 10);
    let fx = scan(dir, options(real(), false, true));
    assert!(matches!(
        fx.toggle(fx.at("keys")),
        Err(Refusal::Blocked {
            blocked: Blocked::Protected { .. }
        })
    ));
    let rest = fx
        .result
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Rest)
        .expect("a rest row");
    assert_eq!(
        fx.toggle(rest.id),
        Err(Refusal::Blocked {
            blocked: Blocked::SmallItems
        })
    );
    assert_eq!(fx.toggle(9_999), Err(Refusal::NoSuchRow));
}

/// Parent and child are never both checked: checking the parent unchecks the child (and its
/// job), the child is then refused; unchecking the parent makes it selectable, not selected.
#[test]
fn selection_parent_check_excludes_children() {
    let dir = fixture();
    let root = dir.path().join("root");
    nm(&root.join("proj"), 2);
    files(&root.join("proj").join("src"), 2);
    let fx = scan(dir, options(real(), false, true));
    let (proj, nm) = (fx.at("proj"), fx.at(r"proj\node_modules"));
    fx.toggle(nm).unwrap();
    assert!(matches!(fx.state(nm), Some(RowState::Queued { .. })));
    fx.toggle(proj).unwrap();
    assert_eq!(fx.state(nm), None);
    assert_eq!(fx.with(|s| s.queue.len()), 1, "the child's job is gone");
    assert_eq!(fx.toggle(nm), Err(Refusal::ParentSelected));
    fx.toggle(proj).unwrap();
    assert_eq!(fx.state(nm), None);
    fx.toggle(nm).unwrap();
    assert!(matches!(fx.state(nm), Some(RowState::Queued { .. })));
}

/// D5, D7: pressed rows first (in press order), then group members, then the rows checked
/// after the scan, each of the last two fewest files first. Positions run 1.. with no gaps,
/// and the worker runs them in that order, one at a time.
#[test]
fn selection_queue_order_manual_group_auto() {
    let dir = fixture();
    let root = dir.path().join("root");
    for (name, n) in [("a1", 5), ("a2", 1), ("a3", 3)] {
        nm(&root.join(name), n);
    }
    for (name, n) in [("g1", 5), ("g2", 1), ("g3", 4), ("g4", 2), ("g5", 3)] {
        tgt(&root.join(name), n);
    }
    files(&root.join("plain"), 2);
    let fx = scan(dir, options(real(), false, true));
    let autos: Vec<u32> = ["a1", "a2", "a3"]
        .iter()
        .map(|a| fx.at(&format!(r"{a}\node_modules")))
        .collect();
    fx.with(|s| {
        for id in &autos {
            s.add(&fx.session, *id, Tier::Auto, true);
        }
    });
    let g1 = fx.at(r"g1\target");
    toggle_group(&fx.session, fx.gen, fx.group_of(g1)).unwrap();
    let v = fx.toggle(fx.at("plain")).unwrap();

    let at = |rel: &str| fx.at(rel);
    let want: Vec<u32> = vec![
        at("plain"),
        at(r"g2\target"),
        at(r"g4\target"),
        at(r"g5\target"),
        at(r"g3\target"),
        at(r"g1\target"),
        at(r"a2\node_modules"),
        at(r"a3\node_modules"),
        at(r"a1\node_modules"),
    ];
    let mut by_pos: Vec<(u32, u32)> = v
        .rows
        .iter()
        .map(|r| match r.state {
            RowState::Queued { position } => (position, r.id),
            s => panic!("{s:?}"),
        })
        .collect();
    by_pos.sort();
    assert_eq!(
        by_pos.iter().map(|p| p.0).collect::<Vec<_>>(),
        (1..=9).collect::<Vec<_>>()
    );
    assert_eq!(by_pos.iter().map(|p| p.1).collect::<Vec<_>>(), want);

    fx.resume();
    let v = fx.idle();
    assert_eq!(
        fx.ran(),
        want.iter().map(|id| Ran::Row(*id)).collect::<Vec<_>>()
    );
    assert_eq!(v.total.selected, 9);
}

/// D7: a group press checks only the members that can be checked; the reasons for the rest are
/// counted. Pressing again checks whatever can still be checked, and with nothing left,
/// unchecks them all. A group with no selectable member is refused with its reasons.
#[test]
fn selection_group_checks_selectable_members_only() {
    let dir = fixture();
    let root = dir.path().join("root");
    for g in ["g1", "g2", "g3", "g4"] {
        tgt(&root.join(g), 2);
    }
    write_file(&root.join("g4").join("target").join("cert.pfx"), 10);
    tgt(&root.join("p").join("g5"), 2);
    let fx = scan(dir, options(real(), false, true));
    let g1 = fx.at(r"g1\target");
    let gid = fx.group_of(g1);
    fx.toggle(fx.at(r"p\g5")).unwrap();

    let v = toggle_group(&fx.session, fx.gen, gid).unwrap();
    let g = v.groups.iter().find(|g| g.id == gid).unwrap();
    assert_eq!((g.check, g.checked, g.selectable), (GroupCheck::Some, 3, 0));
    assert_eq!(g.calculating, 3);
    let reasons: Vec<(bool, u32)> = g
        .blocked
        .iter()
        .map(|b| (b.reason == MemberBlock::ParentSelected, b.count))
        .collect();
    assert_eq!(reasons.len(), 2, "{:?}", g.blocked);
    assert!(reasons.contains(&(true, 1)) && reasons.contains(&(false, 1)));

    // One member unchecked by hand: the group press checks it again.
    fx.toggle(g1).unwrap();
    let v = toggle_group(&fx.session, fx.gen, gid).unwrap();
    assert_eq!(v.groups.iter().find(|g| g.id == gid).unwrap().checked, 3);
    // Nothing left to check: the press unchecks all.
    let v = toggle_group(&fx.session, fx.gen, gid).unwrap();
    let g = v.groups.iter().find(|g| g.id == gid).unwrap();
    assert_eq!((g.check, g.checked), (GroupCheck::None, 0));
    // The parent unchecked: its member is selectable again but not checked.
    fx.toggle(fx.at(r"p\g5")).unwrap();
    let g = view(&fx.session)
        .unwrap()
        .groups
        .into_iter()
        .find(|g| g.id == gid)
        .unwrap();
    assert_eq!((g.checked, g.selectable), (0, 4));
    assert_eq!(
        toggle_group(&fx.session, fx.gen + 1, gid),
        Err(Refusal::StaleGeneration)
    );
}

#[test]
fn selection_group_with_no_selectable_member_is_refused() {
    let dir = fixture();
    let root = dir.path().join("root");
    for g in ["g1", "g2"] {
        tgt(&root.join(g), 1);
        write_file(&root.join(g).join("target").join("k.pfx"), 10);
    }
    let fx = scan(dir, options(real(), false, true));
    let gid = fx.group_of(fx.at(r"g1\target"));
    match toggle_group(&fx.session, fx.gen, gid) {
        Err(Refusal::GroupBlocked { reasons }) => {
            assert_eq!(reasons.iter().map(|r| r.count).sum::<u32>(), 2)
        }
        other => panic!("{other:?}"),
    }
}

/// D5: the cancel button cancels queued jobs (never opened) and the running one; a press
/// afterwards calculates again and selects.
#[test]
fn selection_cancel_then_press_again() {
    let dir = fixture();
    let root = dir.path().join("root");
    files(&root.join("a"), 2);
    files(&root.join("b"), 2);
    let counting = Arc::new(Counting::default());
    let fx = scan(dir, options(counting.clone(), false, true));
    let (a, b) = (fx.at("a"), fx.at("b"));
    fx.toggle(a).unwrap();
    fx.toggle(b).unwrap();
    fx.session.cancel();
    fx.resume();
    let v = fx.idle();
    assert_eq!(fx.state(a), Some(RowState::Cancelled));
    assert_eq!(fx.state(b), Some(RowState::Cancelled));
    assert_eq!(
        counting.0.load(Ordering::SeqCst),
        0,
        "queued jobs are never opened"
    );
    assert_eq!((v.total.selected, v.total.calculating), (0, 0));

    fx.toggle(a).unwrap();
    fx.idle();
    assert_eq!(fx.state(a), Some(RowState::Selected));
    assert!(counting.0.load(Ordering::SeqCst) > 0);
}

/// D16: a folder gone before its job fails and stays out of the total; back again, a press
/// calculates it again and selects it.
#[test]
fn selection_failed_root_then_retry() {
    let dir = fixture();
    let root = dir.path().join("root");
    files(&root.join("gone"), 2);
    let fx = scan(dir, options(real(), false, false));
    let id = fx.at("gone");
    fs::remove_dir_all(fx.root.join("gone")).unwrap();
    fx.toggle(id).unwrap();
    let v = fx.idle();
    assert_eq!(
        fx.state(id),
        Some(RowState::Failed {
            failure: Failure::RootUnreadable
        })
    );
    assert_eq!(v.total.selected, 0);
    let st = fx.session.with_node(fx.gen, id, |n| n.accounting);
    assert_eq!(st, Some(AccountingState::Failed));

    files(&fx.root.join("gone"), 2);
    fx.toggle(id).unwrap();
    fx.idle();
    assert_eq!(fx.state(id), Some(RowState::Selected));
}

/// D18, D21: with the kept-key cap lowered, two rows sharing a file are recounted on disk as
/// a tier-2 job (after the pressed rows, before group members); the result equals counting
/// their roots as one scope.
#[test]
fn selection_total_recount_when_keys_pass_cap() {
    let dir = fixture();
    let root = dir.path().join("root");
    write_file(&root.join("a").join("blob"), 20_000);
    fs::create_dir_all(root.join("b")).unwrap();
    fs::hard_link(root.join("a").join("blob"), root.join("b").join("blob")).unwrap();
    files(&root.join("b"), 1);
    files(&root.join("c"), 2);
    for g in ["g1", "g2"] {
        tgt(&root.join(g), 1);
    }
    let fx = scan(dir, options(real(), false, false));
    let (a, b, c) = (fx.at("a"), fx.at("b"), fx.at("c"));

    // With the default cap the kept lists give the total.
    fx.toggle(a).unwrap();
    fx.toggle(b).unwrap();
    let kept = fx.idle().total;
    assert_eq!(kept.status, TotalStatus::Exact);
    assert!(!fx.ran().contains(&Ran::Recount));

    let disk = accounting::account(
        &Scope {
            node_id: 0,
            roots: [a, b]
                .iter()
                .flat_map(|id| fx.result.roots(*id).unwrap())
                .collect(),
            nodes: Vec::new(),
            unreadable: OnUnreadable::Skip,
        },
        &Win32Opener,
        &SyncRootDetection::default(),
        512,
        &Progress::default(),
    )
    .unwrap()
    .unwrap()
    .total;
    assert_eq!(
        (kept.exclusive_bytes, kept.unverified_bytes),
        (disk.exclusive_bytes, disk.unverified_bytes)
    );
    assert!(kept.exclusive_bytes >= 20_000);

    // Cap 0: the next change queues a recount, ahead of group members.
    fx.with(|s| {
        s.cap = 0;
        s.paused = true;
    });
    fx.toggle(c).unwrap();
    toggle_group(&fx.session, fx.gen, fx.group_of(fx.at(r"g1\target"))).unwrap();
    fx.resume();
    let v = fx.idle();
    let ran = fx.ran();
    let after_c = ran.iter().position(|r| *r == Ran::Row(c)).unwrap();
    assert_eq!(ran[after_c + 1], Ran::Recount, "{ran:?}");
    assert!(matches!(ran[after_c + 2], Ran::Row(_)));
    assert_eq!(v.total.status, TotalStatus::Exact);
    assert_eq!(v.total.selected, 5);
    // Every later selection change was recounted again and only once at a time.
    assert!(fx.with(|s| s.queue.is_empty()));
}

/// D5, D21: an M2 allow-listed folder makes no job of its own: it waits for M2's result and is
/// selected with it. Together with another row the total is recounted on disk and equals the
/// union counted as one scope.
#[test]
fn selection_allow_listed_waits_for_m2_and_forces_recount() {
    let dir = fixture();
    let root = dir.path().join("root");
    let store = root.join("store");
    write_file(&store.join("pkg").join("index.js"), 30_000);
    fs::create_dir_all(root.join("proj")).unwrap();
    fs::hard_link(
        store.join("pkg").join("index.js"),
        root.join("proj").join("index.js"),
    )
    .unwrap();
    files(&root.join("proj"), 1);
    let fx = scan_with(
        dir,
        |c| c.accounting_roots = vec![c.root.join("store")],
        options(real(), false, false),
    );
    let (s_id, p_id) = (fx.at("store"), fx.at("proj"));
    fx.toggle(s_id).unwrap();
    assert_eq!(fx.state(s_id), Some(RowState::WaitingM2));

    // M2 runs and reports through the session, as the app's accounting thread does.
    let c = {
        let mut c = rules_cfg(&fx.root, &fx.root.parent().unwrap().join("home"), THRESHOLD);
        c.accounting_roots = vec![fx.root.join("store")];
        c
    };
    let (_, plan) = walk_phase(&c, &SyncRootDetection::default(), &Progress::default()).unwrap();
    accounting_phase(
        &plan,
        &Win32Opener,
        &SyncRootDetection::default(),
        &Progress::default(),
        &mut |u| {
            fx.session.apply(fx.gen, &u);
        },
    );
    assert_eq!(fx.state(s_id), Some(RowState::Selected));
    assert!(fx.ran().is_empty(), "no job for an allow-listed folder");

    fx.toggle(p_id).unwrap();
    let v = fx.idle();
    assert!(fx.ran().contains(&Ran::Recount));
    let disk = accounting::account(
        &Scope {
            node_id: 0,
            roots: [s_id, p_id]
                .iter()
                .flat_map(|id| fx.result.roots(*id).unwrap())
                .collect(),
            nodes: Vec::new(),
            unreadable: OnUnreadable::Skip,
        },
        &Win32Opener,
        &SyncRootDetection::default(),
        512,
        &Progress::default(),
    )
    .unwrap()
    .unwrap()
    .total;
    assert_eq!(v.total.status, TotalStatus::Exact);
    assert_eq!(
        (v.total.exclusive_bytes, v.total.unverified_bytes),
        (disk.exclusive_bytes, disk.unverified_bytes)
    );
    // The shared file is in the union total only.
    let own: u64 = [s_id, p_id]
        .iter()
        .map(|id| {
            fx.session
                .with_node(fx.gen, *id, |n| n.exclusive_bytes.unwrap())
                .unwrap()
        })
        .sum();
    assert!(
        v.total.exclusive_bytes >= own + 30_000,
        "{:?} vs {own}",
        v.total
    );
}

/// 3B: "안전" rows are checked after the scan and marked "자동"; [미리 고른 것 해제] unchecks
/// only those; one checked again by hand has no mark; any change turns the notice off.
#[test]
fn selection_auto_checked_rows_and_clear() {
    let dir = fixture();
    let root = dir.path().join("root");
    nm(&root.join("a"), 2);
    nm(&root.join("b"), 1);
    files(&root.join("plain"), 2);
    let fx = scan(dir, options(real(), true, false));
    let (na, nb, plain) = (
        fx.at(r"a\node_modules"),
        fx.at(r"b\node_modules"),
        fx.at("plain"),
    );
    let v = view(&fx.session).unwrap();
    assert!(v.auto_notice);
    let autos: Vec<u32> = v.rows.iter().filter(|r| r.auto).map(|r| r.id).collect();
    assert!(autos.contains(&na) && autos.contains(&nb), "{autos:?}");
    assert!(!autos.contains(&plain));

    let v = fx.toggle(plain).unwrap();
    assert!(!v.auto_notice);
    fx.idle();
    let v = clear_auto(&fx.session, fx.gen).unwrap();
    assert_eq!(v.rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![plain]);
    fx.toggle(na).unwrap();
    let v = fx.idle();
    assert!(v.rows.iter().all(|r| !r.auto));
}

/// The cancel token is the job's own: unchecking a running row cancels its job, and its late
/// result never selects it.
#[test]
fn selection_uncheck_while_running_drops_the_result() {
    struct Slow;
    impl FileOpener for Slow {
        fn open_info(&self, path: &Path) -> Result<FileInfo, String> {
            std::thread::sleep(Duration::from_millis(30));
            Win32Opener.open_info(path)
        }
    }
    let dir = fixture();
    files(&dir.path().join("root").join("slow"), 4);
    let fx = scan(dir, options(Arc::new(Slow), false, false));
    let id = fx.at("slow");
    fx.toggle(id).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while fx.state(id) != Some(RowState::Running) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    fx.toggle(id).unwrap();
    let v = fx.idle();
    assert_eq!(fx.state(id), None);
    assert_eq!(v.total.selected, 0);
}

// Audit M3b (2026-12-28, docs/audits/2026-12-28-m3b.md): the repro tests, now asserting the fix.
mod audit_m3b {
    use super::*;
    use crate::core::events::{EventSink, ScanEvent};
    use crate::core::scan::tree::Blocked;
    use crate::core::testzone::deny_list;
    use std::sync::Mutex;

    /// M-1: an M2 row that finishes while the worker is idle queues the union recount (D21);
    /// the worker must start for it, so the total ends exact.
    #[test]
    fn audit_m1_m2_result_with_idle_worker_runs_the_recount() {
        let dir = fixture();
        let root = dir.path().join("root");
        write_file(&root.join("store").join("pkg").join("index.js"), 30_000);
        files(&root.join("proj"), 2);
        let fx = scan_with(
            dir,
            |c| c.accounting_roots = vec![c.root.join("store")],
            options(real(), false, false),
        );
        let (s_id, p_id) = (fx.at("store"), fx.at("proj"));
        fx.toggle(p_id).unwrap();
        fx.idle();
        assert_eq!(fx.state(p_id), Some(RowState::Selected));
        fx.toggle(s_id).unwrap();
        assert_eq!(fx.state(s_id), Some(RowState::WaitingM2));
        let c = {
            let mut c = rules_cfg(&fx.root, &fx.root.parent().unwrap().join("home"), THRESHOLD);
            c.accounting_roots = vec![fx.root.join("store")];
            c
        };
        let (_, plan) =
            walk_phase(&c, &SyncRootDetection::default(), &Progress::default()).unwrap();
        accounting_phase(
            &plan,
            &Win32Opener,
            &SyncRootDetection::default(),
            &Progress::default(),
            &mut |u| {
                fx.session.apply(fx.gen, &u);
            },
        );
        assert_eq!(fx.state(s_id), Some(RowState::Selected));
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let t = view(&fx.session).unwrap().total;
            if t.status == TotalStatus::Exact {
                break;
            }
            assert!(Instant::now() < until, "total stuck: {t:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(fx.ran().contains(&Ran::Recount));
    }

    /// M-2: views are sent outside the lock, so an older one can arrive last. The newest by
    /// `seq` matches Rust's state; the screen keeps that one.
    #[test]
    fn audit_m2_newest_view_by_seq_matches_rust() {
        struct Sink {
            events: Mutex<Vec<SelectionView>>,
            watch: Mutex<Option<u32>>,
        }
        impl EventSink for Sink {
            fn send(&self, e: ScanEvent) {
                if let EventBody::Selection(v) = e.body {
                    let w = *self.watch.lock().unwrap();
                    if let Some(id) = w {
                        if v.rows
                            .iter()
                            .any(|r| r.id == id && r.state == RowState::Selected)
                        {
                            *self.watch.lock().unwrap() = None;
                            std::thread::sleep(Duration::from_millis(600));
                        }
                    }
                    self.events.lock().unwrap().push(v);
                }
            }
        }
        let dir = fixture();
        let root = dir.path().join("root");
        files(&root.join("plain"), 3);
        let c = rules_cfg(&root, &dir.path().join("home"), THRESHOLD);
        let sink = Arc::new(Sink {
            events: Mutex::new(Vec::new()),
            watch: Mutex::new(None),
        });
        let session = Arc::new(ScanSession::default());
        let guard = session.try_begin(Some(sink.clone())).unwrap();
        let gen = guard.generation;
        let o = options(real(), false, false);
        let (r, _) = walk_phase(&c, &o.sync, &Progress::default()).unwrap();
        assert!(session.set_result(gen, r.clone()));
        drop(guard);
        start(&session, gen, o);
        let id = r
            .nodes
            .iter()
            .find(|n| Path::new(&n.path) == root.join("plain"))
            .unwrap()
            .id;
        *sink.watch.lock().unwrap() = Some(id);
        toggle_select(&session, gen, id).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let st = view(&session)
                .unwrap()
                .rows
                .iter()
                .find(|x| x.id == id)
                .map(|x| x.state);
            if st == Some(RowState::Selected) {
                break;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(1));
        }
        toggle_select(&session, gen, id).unwrap();
        std::thread::sleep(Duration::from_millis(1200));
        let ev = sink.events.lock().unwrap();
        let newest = ev.iter().max_by_key(|v| v.seq).unwrap();
        assert!(newest.rows.is_empty(), "newest view {newest:?}");
        // The race really happened: the last to arrive is the older one.
        assert!(ev.last().unwrap().seq < newest.seq);
    }

    /// M-2: a press the screen made on a row it showed checked (its view behind) never checks
    /// it, so no warning dialog is skipped.
    #[test]
    fn audit_m2_press_on_a_row_shown_in_another_state_is_refused() {
        let dir = fixture();
        files(&dir.path().join("root").join("plain"), 3);
        let fx = scan(dir, options(real(), false, true));
        let id = fx.at("plain");
        assert_eq!(fx.state(id), None);
        assert_eq!(
            press_row(&fx.session, fx.gen, id, true),
            Err(Refusal::Changed)
        );
        assert_eq!(fx.state(id), None);
        // Shown as it is: the press goes through, and unchecking needs the same agreement.
        press_row(&fx.session, fx.gen, id, false).unwrap();
        assert!(matches!(fx.state(id), Some(RowState::Queued { .. })));
        assert_eq!(
            press_row(&fx.session, fx.gen, id, false),
            Err(Refusal::Changed)
        );
        press_row(&fx.session, fx.gen, id, true).unwrap();
        assert_eq!(fx.state(id), None);
    }

    /// M-3: rows inside `.git` (the history's contents) cannot be pressed either.
    #[test]
    fn audit_m3_rows_inside_git_are_refused() {
        let dir = fixture();
        let root = dir.path().join("root");
        write_file(&root.join(r"p3\.git\HEAD"), 10);
        write_file(&root.join(r"p3\.git\objects\pack\pack-1.pack"), 5000);
        write_file(&root.join(r"p3\package.json"), 10);
        let fx = scan(dir, options(real(), false, true));
        for rel in [r"p3\.git", r"p3\.git\objects", r"p3\.git\objects\pack"] {
            let id = fx.at(rel);
            assert_eq!(
                fx.toggle(id),
                Err(Refusal::Blocked {
                    blocked: Blocked::RepoHistory
                }),
                "{rel}"
            );
        }
    }

    /// M-4: a check on a very deep folder runs on the scan pool's large stacks (a plain thread
    /// overflowed in debug builds at depth 200).
    #[test]
    fn audit_m4_deep_folder_check_completes() {
        let dir = fixture();
        let root = dir.path().join("root");
        let mut p = std::ffi::OsString::from(r"\\?\");
        p.push(root.join("deep").as_os_str());
        let mut deep = PathBuf::from(p);
        for _ in 0..480 {
            deep.push("d");
        }
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("f.bin"), vec![b'x'; 100]).unwrap();
        let fx = scan(dir, options(real(), false, false));
        let id = fx.at("deep");
        fx.toggle(id).unwrap();
        fx.idle();
        assert_eq!(fx.state(id), Some(RowState::Selected));
    }

    /// M-6: a recount that fails (a selected folder became unreadable) says so, not "cancelled".
    #[test]
    fn audit_m6_recount_failure_is_failed() {
        let dir = fixture();
        let root = dir.path().join("root");
        files(&root.join("a"), 2);
        files(&root.join("b"), 2);
        fs::hard_link(
            root.join("a").join("f0.bin"),
            root.join("b").join("link.bin"),
        )
        .unwrap();
        let fx = scan(dir, options(real(), false, false));
        let (a, b) = (fx.at("a"), fx.at("b"));
        fx.toggle(a).unwrap();
        fx.toggle(b).unwrap();
        fx.idle();
        let _deny = deny_list(&fx.root.join("a"));
        fx.with(|s| s.cap = 0);
        fx.toggle(b).unwrap();
        fx.toggle(b).unwrap();
        let v = fx.idle();
        assert!(fx.ran().contains(&Ran::Recount));
        assert_eq!(v.total.status, TotalStatus::Failed);
    }
}

// M4 T3 (docs/plans/m4-quarantine.md): Q3 rows with a repository inside, D6 job refusals,
// and the generation on the view.
mod m4_t3 {
    use super::*;
    use crate::core::session::JOB_RUNNING;

    /// A clone of someone's repository inside `node_modules` (Q3).
    fn clone(proj: &Path) {
        let pkg = proj.join(r"node_modules\pkg");
        fs::create_dir_all(pkg.join(".git")).unwrap();
        write_file(&pkg.join("index.js"), 10);
    }

    /// Q3: auto-check and group presses leave a row with a repository inside unchecked and
    /// count it as "따로 확인 필요"; a press of its own checks it.
    #[test]
    fn m4_t3_repo_inside_is_left_to_its_own_press() {
        let dir = fixture();
        let root = dir.path().join("root");
        for p in ["a", "b", "c"] {
            nm(&root.join(p), 2);
        }
        clone(&root.join("a"));
        let fx = scan(dir, options(real(), true, true));
        let (na, nb, nc) = (
            fx.at(r"a\node_modules"),
            fx.at(r"b\node_modules"),
            fx.at(r"c\node_modules"),
        );
        let shown = shown(&fx.session).unwrap();
        assert_eq!(shown.generation, fx.gen);
        let v = shown.view;
        let autos: Vec<u32> = v.rows.iter().filter(|r| r.auto).map(|r| r.id).collect();
        assert!(!autos.contains(&na), "{autos:?}");
        assert!(autos.contains(&nb) && autos.contains(&nc), "{autos:?}");
        let gid = fx.group_of(na);
        let group = |v: &SelectionView| {
            let g = v.groups.iter().find(|g| g.id == gid).unwrap();
            (g.checked, g.selectable, g.review)
        };
        assert_eq!(group(&v), (2, 0, 1));

        // Nothing left a group press may check: it unchecks the two, then checks them again.
        let v = toggle_group(&fx.session, fx.gen, gid).unwrap();
        assert_eq!(group(&v), (0, 2, 1));
        let v = toggle_group(&fx.session, fx.gen, gid).unwrap();
        assert_eq!(group(&v), (2, 0, 1));
        assert_eq!(fx.state(na), None);

        let v = fx.toggle(na).unwrap();
        assert!(fx.state(na).is_some());
        assert_eq!(group(&v), (3, 0, 0));
    }

    /// Q3: a group whose every member holds a repository is refused with that count.
    #[test]
    fn m4_t3_group_of_clones_needs_review() {
        let dir = fixture();
        let root = dir.path().join("root");
        for p in ["a", "b"] {
            nm(&root.join(p), 1);
            clone(&root.join(p));
        }
        let fx = scan(dir, options(real(), true, true));
        assert!(view(&fx.session).unwrap().rows.is_empty());
        let gid = fx.group_of(fx.at(r"a\node_modules"));
        assert_eq!(
            toggle_group(&fx.session, fx.gen, gid),
            Err(Refusal::GroupNeedsReview { count: 2 })
        );
    }

    /// D6: while a quarantine job runs, presses, group presses, [미리 고른 것 해제] and a new
    /// scan are refused and change nothing; a walk refuses a job.
    #[test]
    fn m4_t3_job_refuses_scan_and_selection_changes() {
        let dir = fixture();
        let root = dir.path().join("root");
        nm(&root.join("a"), 1);
        nm(&root.join("b"), 1);
        files(&root.join("plain"), 2);
        let fx = scan(dir, options(real(), true, true));
        let plain = fx.at("plain");
        let gid = fx.group_of(fx.at(r"a\node_modules"));
        let before = view(&fx.session).unwrap().rows;

        let job = fx.session.begin_job().unwrap();
        assert!(fx.session.job_running());
        assert!(fx.session.begin_job().is_err(), "one job at a time");
        assert_eq!(fx.toggle(plain), Err(Refusal::JobRunning));
        assert_eq!(
            press_row(&fx.session, fx.gen, plain, false),
            Err(Refusal::JobRunning)
        );
        assert_eq!(
            toggle_group(&fx.session, fx.gen, gid),
            Err(Refusal::JobRunning)
        );
        assert_eq!(clear_auto(&fx.session, fx.gen), Err(Refusal::JobRunning));
        assert_eq!(
            fx.session.try_begin(None).err().as_deref(),
            Some(JOB_RUNNING)
        );
        assert_eq!(view(&fx.session).unwrap().rows, before);
        assert!(!fx.session.is_walking());

        drop(job);
        assert!(!fx.session.job_running());
        fx.toggle(plain).unwrap();
        let walk = fx.session.try_begin(None).unwrap();
        assert!(fx.session.begin_job().is_err(), "a walk runs");
        assert!(!fx.session.job_running());
        drop(walk);
        assert!(fx.session.begin_job().is_ok());
    }
}
