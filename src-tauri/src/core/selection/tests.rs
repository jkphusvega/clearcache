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
