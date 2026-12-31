//! The quarantine job (T4) on fixtures under `C:\ClearCache_TestZone\scan-tests\`: a real scan
//! of a fake user folder with the built-in rules, a real selection, then the job. Names follow
//! the plan's test table (`sN_`, `dN_`, `aN_`).

use super::*;
use crate::core::accounting::Win32Opener;
use crate::core::scan::progress::Progress;
use crate::core::scan::syncroots::{SyncRootDetection, SyncRootSource};
use crate::core::scan::tests::t4::env_for;
use crate::core::scan::walk_phase;
use crate::core::selection::{toggle_select, RowState, StartOptions};
use crate::core::testzone::{fixture, junction, odd_dir, offline, write_file};
use std::os::windows::fs::OpenOptionsExt;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};
use tempfile::TempDir;

pub(super) const NPM: &str = r"AppData\Local\npm-cache";
pub(super) const TEMP: &str = r"AppData\Local\Temp";
pub(super) const OLLAMA: &str = r".ollama\models";

pub(super) fn w() -> DiskWrite {
    guard::begin().expect("tests run unelevated")
}

/// Fields drop in order: the fixture goes last.
pub(super) struct Fx {
    pub(super) session: Arc<ScanSession>,
    pub(super) gen: u64,
    pub(super) result: ScanResult,
    pub(super) home: PathBuf,
    pub(super) env: Env,
    pub(super) dir: TempDir,
}

/// A fake user folder `home` (also the scan root) with `build` run on it, scanned with the
/// built-in rules (threshold 1 byte: every folder is a row) and its selection started.
pub(super) fn scan(build: impl FnOnce(&Path)) -> Fx {
    scan_with(build, false)
}

pub(super) fn scan_with(build: impl FnOnce(&Path), paused: bool) -> Fx {
    let dir = fixture();
    let home = dir.path().join("home");
    scan_home(dir, home.clone(), home, build, paused)
}

/// `scan_with` on the user folder `home` inside `dir` (made if missing), scanned from
/// `root`: the same folder in any form Windows accepts (an 8.3 name, S12).
pub(super) fn scan_home(
    dir: TempDir,
    root: PathBuf,
    home: PathBuf,
    build: impl FnOnce(&Path),
    paused: bool,
) -> Fx {
    fs::create_dir_all(&home).unwrap();
    build(&home);
    let c = crate::core::scan::tests::t5::rules_cfg(&root, &home, 1);
    let sync = SyncRootDetection::with_roots(Vec::new());
    let session = Arc::new(ScanSession::default());
    let guard = session.try_begin(None).unwrap();
    let gen = guard.generation;
    let (r, _) = walk_phase(&c, &sync, &Progress::default()).unwrap();
    assert!(session.set_result(gen, r.clone()));
    drop(guard);
    selection::start(
        &session,
        gen,
        StartOptions {
            opener: Arc::new(Win32Opener),
            sync,
            max_depth: 512,
            auto_check: false,
            paused,
        },
    );
    let env = test_env(dir.path(), &home, c.rules.clone(), Vec::new());
    Fx {
        session,
        gen,
        result: r,
        home: root,
        env,
        dir,
    }
}

pub(super) fn test_env(
    dir: &Path,
    home: &Path,
    rules: Option<Arc<RuleMatcher>>,
    sync: Vec<PathBuf>,
) -> Env {
    let home = home.to_path_buf();
    Env {
        root: dir.join("q"),
        db: dir.join(r"db\t.db"),
        rules,
        protect: Box::new(move || {
            ProtectContext::new(env_for(&home), &SyncRootDetection::with_roots(sync.clone()))
        }),
        processes: Box::new(|| Ok(Vec::new())),
        same_volume: |a, b| a == b,
        apps: Box::new(|| None),
        hook: None,
    }
}

impl Fx {
    pub(super) fn path(&self, rel: &str) -> PathBuf {
        self.home.join(rel)
    }

    pub(super) fn id(&self, rel: &str) -> u32 {
        let p = self.path(rel);
        self.result
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Folder && Path::new(&n.path) == p)
            .unwrap_or_else(|| panic!("no folder row {p:?}"))
            .id
    }

    /// The Temp folder's virtual row ("오래된 임시 파일").
    pub(super) fn temp_row(&self) -> u32 {
        let temp = self.id(TEMP);
        self.result
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Virtual && n.parent_id == Some(temp))
            .expect("a Temp row")
            .id
    }

    /// Checks the rows and waits until each is selected (its bytes counted).
    pub(super) fn select(&self, ids: &[u32]) {
        for id in ids {
            toggle_select(&self.session, self.gen, *id).expect("selectable");
        }
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let v = selection::view(&self.session).unwrap();
            let done = ids.iter().all(|id| {
                v.rows
                    .iter()
                    .any(|r| r.id == *id && r.state == RowState::Selected)
            });
            if done && v.total.calculating == 0 {
                return;
            }
            assert!(Instant::now() < until, "rows not selected: {v:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The request the screen would send for its current view.
    pub(super) fn request(&self) -> Request {
        let v = selection::view(&self.session).unwrap();
        Request {
            generation: self.gen,
            seq: v.seq,
            ids: v
                .rows
                .iter()
                .filter(|r| r.state == RowState::Selected)
                .map(|r| r.id)
                .collect(),
        }
    }

    pub(super) fn run(&self) -> Result<Report, Refused> {
        self.run_req(&self.request())
    }

    pub(super) fn run_req(&self, req: &Request) -> Result<Report, Refused> {
        quarantine(
            &self.session,
            &self.env,
            req,
            &AtomicBool::new(false),
            &mut |_| {},
        )
    }

    /// Selects the rows and runs the job.
    pub(super) fn quarantine(&self, rels: &[&str]) -> Report {
        let ids: Vec<u32> = rels.iter().map(|r| self.id(r)).collect();
        self.select(&ids);
        self.run().expect("not refused")
    }

    pub(super) fn store(&self) -> Store {
        Store::open(&self.env.db).unwrap().store
    }

    pub(super) fn folder(&self) -> UserFolder {
        guard::open_user_folder(&w(), &self.env.root).unwrap()
    }

    /// Where entry `id` sits in the quarantine folder.
    pub(super) fn inside(&self, e: &store::Entry) -> PathBuf {
        self.folder()
            .path()
            .join(&e.item.day)
            .join(e.id.to_string())
            .join(&e.item.item_name)
    }

    pub(super) fn logs(&self) -> Vec<store::LoggedAction> {
        self.store().logs().unwrap()
    }
}

pub(super) fn only_skip(r: &Report) -> Skip {
    assert_eq!(r.moved(), 0, "{:?}", r.items);
    let s = r.skipped();
    assert_eq!(s.len(), 1, "{:?}", r.items);
    s[0].1.clone()
}

pub(super) fn npm(home: &Path) {
    write_file(&home.join(NPM).join(r"_cacache\a.bin"), 300);
    write_file(&home.join(NPM).join("b.bin"), 200);
}

// ----- moving -----

#[test]
fn t4_moves_a_selected_rule_folder_and_records_it() {
    let fx = scan(npm);
    let id = fx.id(NPM);
    let report = fx.quarantine(&[NPM]);
    assert_eq!(report.moved(), 1, "{:?}", report.items);
    assert!(report.stopped.is_none());
    assert_eq!(report.moved_rows, vec![id]);
    assert!(!fx.path(NPM).exists());

    let entries = fx.store().entries().unwrap();
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert_eq!(e.status, Status::Held);
    assert_eq!(e.item.item_name, "npm-cache");
    assert_eq!(Path::new(&e.item.original_path), fx.path(NPM));
    // Measured now; the exclusive bytes are the selection's kept result.
    assert_eq!(e.item.size_logical, 500);
    assert_eq!(e.item.size_exclusive, Some(report.exclusive_bytes));
    assert!(report.exclusive_bytes >= 500);
    let moved = fx.inside(e);
    assert_eq!(fs::metadata(moved.join("b.bin")).unwrap().len(), 200);
    assert_eq!(
        fsops::look_at(&moved).unwrap().id.to_hex(),
        e.item.file_id,
        "the same object, moved"
    );
    let logs = fx.logs();
    assert!(logs
        .iter()
        .any(|l| l.action == "quarantine" && l.result == "ok"));

    // The row is "격리함으로 옮김" and cannot be checked again.
    let blocked = fx
        .session
        .with_node(fx.gen, id, |n| n.blocked.clone())
        .flatten();
    assert_eq!(blocked, Some(Blocked::Quarantined));
    let again = toggle_select(&fx.session, fx.gen, id);
    assert_eq!(
        again,
        Err(selection::Refusal::Blocked {
            blocked: Blocked::Quarantined
        })
    );
    assert!(selection::view(&fx.session).unwrap().rows.is_empty());
}

fn set_times(path: &Path, created: SystemTime, modified: SystemTime) {
    use std::os::windows::fs::FileTimesExt;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let f = fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .unwrap();
    f.set_times(
        fs::FileTimes::new()
            .set_created(created)
            .set_modified(modified),
    )
    .unwrap();
}

fn days_ago(n: u64) -> SystemTime {
    SystemTime::now() - Duration::from_secs(n * 24 * 3600)
}

/// Temp with four old members (one named `manifest.json`, A5) and one new item.
fn temp(home: &Path) {
    let t = home.join(TEMP);
    for f in [
        "old1.txt",
        "old2.txt",
        "manifest.json",
        r"olddir\f.txt",
        "new.txt",
    ] {
        write_file(&t.join(f), 10);
    }
    let old = days_ago(30);
    for f in [
        "old1.txt",
        "old2.txt",
        "manifest.json",
        r"olddir\f.txt",
        "olddir",
    ] {
        set_times(&t.join(f), old, old);
    }
}

#[test]
fn d10_temp_members_move_one_by_one_and_one_touched_since_stays() {
    let fx = scan(temp);
    let row = fx.temp_row();
    fx.select(&[row]);
    // Written to after the scan (T5 audit PoC F5): "최근에 바뀜".
    let mut f = fs::OpenOptions::new()
        .append(true)
        .open(fx.path(TEMP).join("old2.txt"))
        .unwrap();
    std::io::Write::write_all(&mut f, b"four").unwrap();
    drop(f);
    let r = fx.run().unwrap();
    assert_eq!(r.moved(), 3, "{:?}", r.items);
    assert_eq!(
        r.skipped(),
        vec![(fx.path(TEMP).join("old2.txt").as_path(), &Skip::Recent)]
    );
    assert_eq!(r.moved_rows, vec![row]);
    assert_eq!(
        r.exclusive_bytes, 0,
        "members have no exclusive bytes of their own"
    );
    assert_eq!(r.unverified_bytes, 30);
    for gone in ["old1.txt", "manifest.json", "olddir"] {
        assert!(!fx.path(TEMP).join(gone).exists(), "{gone}");
    }
    for stays in ["old2.txt", "new.txt"] {
        assert!(fx.path(TEMP).join(stays).exists(), "{stays}");
    }
    // A5: a member named like a manifest moves as any other; manifests sit beside the item
    // folders.
    let entries = fx.store().entries().unwrap();
    let m = entries
        .iter()
        .find(|e| e.item.item_name == "manifest.json")
        .unwrap();
    assert_eq!(fs::metadata(fx.inside(m)).unwrap().len(), 10);
    assert!(entries
        .iter()
        .all(|e| e.status == Status::Held && e.item.size_exclusive.is_none()));
    assert!(fx
        .logs()
        .iter()
        .any(|l| l.result == "refused" && l.error.as_deref() == Some("최근에 바뀜")));
}

// ----- the gate -----

#[test]
fn d4_another_generation_is_refused_and_logged() {
    let fx = scan(npm);
    fx.select(&[fx.id(NPM)]);
    let mut req = fx.request();
    req.generation += 1;
    assert_eq!(
        fx.run_req(&req).unwrap_err(),
        Refused::Selection(ClaimError::StaleGeneration)
    );
    assert!(fx.path(NPM).exists());
    assert!(fx.store().entries().unwrap().is_empty());
    let logs = fx.logs();
    assert_eq!(logs.len(), 1);
    assert_eq!(
        (logs[0].action.as_str(), logs[0].result.as_str()),
        ("refused", "refused")
    );
    assert!(logs[0].error.as_deref().unwrap().contains("요청 세대"));
    // The job flag is down again: the selection can change.
    assert!(!fx.session.job_running());
}

#[test]
fn t4_rows_or_a_view_the_screen_did_not_show_are_refused() {
    let fx = scan(|h| {
        npm(h);
        write_file(&h.join(r"AppData\Local\pip\Cache\x.bin"), 10);
    });
    fx.select(&[fx.id(NPM)]);
    let req = fx.request();
    let other = Request {
        ids: vec![fx.id(r"AppData\Local\pip\Cache")],
        ..req.clone()
    };
    let more = Request {
        ids: vec![req.ids[0], fx.id(r"AppData\Local\pip\Cache")],
        ..req.clone()
    };
    let twice = Request {
        ids: vec![req.ids[0], req.ids[0]],
        ..req.clone()
    };
    let behind = Request {
        seq: req.seq - 1,
        ..req.clone()
    };
    for bad in [other, more, twice, behind] {
        assert_eq!(
            fx.run_req(&bad).unwrap_err(),
            Refused::Selection(ClaimError::Changed),
            "{bad:?}"
        );
    }
    assert!(fx.store().entries().unwrap().is_empty());
    // The view the screen shows now still works.
    assert_eq!(fx.run().unwrap().moved(), 1);
}

#[test]
fn d13_a_row_still_counted_refuses_the_job() {
    let fx = scan_with(npm, true); // the worker waits: the row stays queued
    toggle_select(&fx.session, fx.gen, fx.id(NPM)).unwrap();
    let v = selection::view(&fx.session).unwrap();
    let req = Request {
        generation: fx.gen,
        seq: v.seq,
        ids: Vec::new(),
    };
    assert_eq!(
        fx.run_req(&req).unwrap_err(),
        Refused::Selection(ClaimError::Calculating)
    );
    assert!(fx.path(NPM).exists());
}

#[test]
fn t4_a_second_job_is_refused_while_one_runs() {
    let fx = scan(npm);
    fx.select(&[fx.id(NPM)]);
    let _job = fx.session.begin_job().unwrap();
    assert!(matches!(fx.run(), Err(Refused::Busy(_))));
}

// ----- S3: changed since the scan -----

/// Scans `npm`, selects it, runs `change` and then the job. `change`'s value lives as long
/// as the fixture (a guard to undo an attribute).
fn npm_after<T>(change: impl FnOnce(&Fx) -> T) -> (Fx, Report, T) {
    let fx = scan(npm);
    fx.select(&[fx.id(NPM)]);
    let keep = change(&fx);
    let r = fx.run().expect("not refused");
    (fx, r, keep)
}

fn nothing_moved(fx: &Fx) {
    assert!(fx.store().entries().unwrap().is_empty(), "no record left");
    let day = fx.folder().path().join(store::local_day());
    let left = fs::read_dir(&day).map(|d| d.count()).unwrap_or(0);
    assert_eq!(left, 0, "no item folder or manifest left");
}

#[test]
fn s3_folder_replaced_by_a_junction_is_refused() {
    let (fx, r, _) = npm_after(|fx| {
        let outside = fx.dir.path().join("outside");
        write_file(&outside.join("keep.txt"), 5);
        fs::rename(fx.path(NPM), fx.dir.path().join("npm-real")).unwrap();
        junction(&fx.path(NPM), &outside);
    });
    assert_eq!(only_skip(&r), refused(Reason::Reparse));
    assert!(fx.dir.path().join(r"outside\keep.txt").exists());
    nothing_moved(&fx);
}

#[test]
fn s3_cloud_attribute_is_refused() {
    let (fx, r, _guard) = npm_after(|fx| offline(&fx.path(NPM)));
    assert_eq!(only_skip(&r), refused(Reason::CloudFile));
    nothing_moved(&fx);
}

#[test]
fn s3_credential_file_added_is_refused() {
    let (fx, r, _) = npm_after(|fx| write_file(&fx.path(NPM).join("vault.kdbx"), 5));
    assert!(
        matches!(
            &only_skip(&r),
            Skip::Refused {
                refusal: protect::Refusal::Protected {
                    protection: Protection::Contains(_)
                }
            }
        ),
        "{:?}",
        r.items
    );
    nothing_moved(&fx);
}

#[test]
fn s11_virtual_disk_added_is_refused() {
    let (fx, r, _) = npm_after(|fx| write_file(&fx.path(NPM).join(r"_cacache\disk.vhdx"), 5));
    assert!(
        matches!(
            &only_skip(&r),
            Skip::Refused {
                refusal: protect::Refusal::Protected {
                    protection: Protection::Contains(Reason::VirtualDisk)
                }
            }
        ),
        "{:?}",
        r.items
    );
    nothing_moved(&fx);
}

#[test]
fn s3_recreated_folder_is_another_object() {
    let (fx, r, _) = npm_after(|fx| {
        fs::remove_dir_all(fx.path(NPM)).unwrap();
        npm(&fx.home);
    });
    assert_eq!(only_skip(&r), changed("다른 항목(파일 ID)"));
    nothing_moved(&fx);
}

fn project(home: &Path) {
    write_file(&home.join(r"proj\package.json"), 2);
    write_file(&home.join(r"proj\node_modules\dep\index.js"), 50);
}

#[test]
fn s3_changed_verdict_is_refused() {
    let fx = scan(project);
    fx.select(&[fx.id(r"proj\node_modules")]);
    // Without its package file `node_modules` is no longer the rule's folder.
    fs::remove_file(fx.path(r"proj\package.json")).unwrap();
    let r = fx.run().unwrap();
    assert_eq!(only_skip(&r), changed("판정"));
    // A repository made around it after the scan changes the verdict too.
    let fx = scan(project);
    fx.select(&[fx.id(r"proj\node_modules")]);
    fs::create_dir(fx.path(r"proj\.git")).unwrap();
    let r = fx.run().unwrap();
    assert_eq!(only_skip(&r), changed("판정"));
    assert!(fx.path(r"proj\node_modules\dep\index.js").exists());
}

#[test]
fn q3_git_made_inside_a_rule_folder_after_the_scan_is_refused() {
    let fx = scan(project);
    fx.select(&[fx.id(r"proj\node_modules")]);
    fs::create_dir(fx.path(r"proj\node_modules\dep\.git")).unwrap();
    let r = fx.run().unwrap();
    assert_eq!(only_skip(&r), changed("안에 git 저장소가 생김"));
    nothing_moved(&fx);
}

// ----- S6, S7, S10 -----

#[test]
fn s6_a_file_open_inside_leaves_everything_in_place() {
    let (fx, r, _open) = npm_after(|fx| {
        // Opened without delete sharing, as most programs open their files.
        fs::OpenOptions::new()
            .read(true)
            .share_mode(1) // FILE_SHARE_READ
            .open(fx.path(NPM).join("b.bin"))
            .unwrap()
    });
    assert!(matches!(only_skip(&r), Skip::InUse { .. }), "{:?}", r.items);
    assert!(fx.path(NPM).join("b.bin").exists());
    nothing_moved(&fx);
    assert!(fx
        .logs()
        .iter()
        .any(|l| l.result == "refused" && l.error.as_deref().unwrap().starts_with("사용 중")));
}

fn ollama(home: &Path) {
    write_file(&home.join(OLLAMA).join(r"blobs\sha256-1"), 40);
}

#[test]
fn s6_a_running_app_of_the_rule_refuses_and_an_unknown_list_too() {
    let mut fx = scan(ollama);
    fx.select(&[fx.id(OLLAMA)]);
    fx.env.processes = Box::new(|| Ok(vec!["explorer.exe".into(), "Ollama.exe".into()]));
    let r = fx.run().unwrap();
    assert_eq!(
        only_skip(&r),
        Skip::AppRunning {
            app: "ollama.exe".into()
        }
    );
    fx.env.processes = Box::new(|| Err("스냅숏 실패".into()));
    let r = fx.run().unwrap();
    assert!(matches!(only_skip(&r), Skip::AppsUnknown { .. }));
    // A rule without apps never asks for the list.
    fx.env.processes = Box::new(|| panic!("not asked"));
    let npm_fx = scan(npm);
    let mut env = test_env(
        npm_fx.dir.path(),
        &npm_fx.home,
        npm_fx.env.rules.clone(),
        Vec::new(),
    );
    env.processes = Box::new(|| panic!("not asked"));
    npm_fx.select(&[npm_fx.id(NPM)]);
    let r = quarantine(
        &npm_fx.session,
        &env,
        &npm_fx.request(),
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(r.moved(), 1);
    // The real list can be read.
    assert!(running_programs()
        .unwrap()
        .iter()
        .any(|p| paths::eq_ci(p, "cargo.exe") || p.to_lowercase().ends_with(".exe")));
    assert!(fx.path(OLLAMA).exists());
}

#[test]
fn s7_a_sync_root_found_now_refuses() {
    let mut fx = scan(npm);
    fx.select(&[fx.id(NPM)]);
    // Detected again right before the move: a root added after the scan counts.
    fx.env = test_env(
        fx.dir.path(),
        &fx.home,
        fx.env.rules.clone(),
        vec![fx.path(r"AppData\Local")],
    );
    let r = fx.run().unwrap();
    assert!(
        matches!(
            &only_skip(&r),
            Skip::Refused {
                refusal: protect::Refusal::Protected { .. }
            }
        ),
        "{:?}",
        r.items
    );
    nothing_moved(&fx);
}

struct Failing;
impl SyncRootSource for Failing {
    fn name(&self) -> &'static str {
        "failing"
    }
    fn read(&self) -> Result<Vec<PathBuf>, String> {
        Err("읽기 실패".into())
    }
}

#[test]
fn s7_every_sync_source_failing_refuses_items_in_the_user_folder() {
    let mut fx = scan(npm);
    fx.select(&[fx.id(NPM)]);
    let home = fx.home.clone();
    fx.env.protect = Box::new(move || {
        ProtectContext::new(
            env_for(&home),
            &SyncRootDetection::detect(&[Box::new(Failing)]),
        )
    });
    let r = fx.run().unwrap();
    assert_eq!(
        only_skip(&r),
        Skip::Refused {
            refusal: protect::Refusal::SyncDetectionFailed
        }
    );
}

#[test]
fn s10_another_volume_is_refused_and_nothing_copied() {
    let mut fx = scan(npm);
    fx.select(&[fx.id(NPM)]);
    fx.env.same_volume = |_, _| false;
    let r = fx.run().unwrap();
    assert_eq!(only_skip(&r), Skip::OtherVolume);
    nothing_moved(&fx);
}

// ----- swaps and stops -----

#[test]
fn t4_a_parent_swapped_for_a_junction_before_the_hold_is_refused() {
    let mut fx = scan(npm);
    fx.select(&[fx.id(NPM)]);
    let local = fx.path(r"AppData\Local");
    let real = fx.dir.path().join("local-real");
    let done = AtomicBool::new(false);
    fx.env.hook = Some(Box::new(move |at, _| {
        if at == Point::BeforeHold && !done.swap(true, Ordering::SeqCst) {
            fs::rename(&local, &real).unwrap();
            junction(&local, &real);
        }
        Flow::Go
    }));
    let r = fx.run().unwrap();
    assert_eq!(only_skip(&r), refused(Reason::Reparse));
    assert!(fx.dir.path().join(r"local-real\npm-cache\b.bin").exists());
    nothing_moved(&fx);
}

#[test]
fn t4_the_held_parent_cannot_be_swapped() {
    let mut fx = scan(npm);
    fx.select(&[fx.id(NPM)]);
    let local = fx.path(r"AppData\Local");
    let away = fx.dir.path().join("away");
    let tried = Arc::new(Mutex::new(None));
    let seen = tried.clone();
    fx.env.hook = Some(Box::new(move |at, _| {
        if at == Point::AfterHold {
            *seen.lock().unwrap() = Some(fs::rename(&local, &away).is_ok());
        }
        Flow::Go
    }));
    let r = fx.run().unwrap();
    assert_eq!(
        *tried.lock().unwrap(),
        Some(false),
        "the rename was refused"
    );
    assert_eq!(r.moved(), 1);
}

#[test]
fn t4_a_stop_before_the_rename_reconciles_to_nothing() {
    let mut fx = scan(npm);
    fx.select(&[fx.id(NPM)]);
    fx.env.hook = Some(Box::new(|at, _| {
        if at == Point::BeforeRename {
            Flow::Crash
        } else {
            Flow::Go
        }
    }));
    fx.run().unwrap();
    let store = fx.store();
    assert_eq!(store.entries().unwrap()[0].status, Status::Moving);
    store::reconcile(&store, &w(), &fx.folder()).unwrap();
    assert!(store.entries().unwrap().is_empty());
    assert!(fx.path(NPM).join("b.bin").exists());
}

#[test]
fn t4_a_stop_after_the_rename_reconciles_to_held() {
    let mut fx = scan(npm);
    fx.select(&[fx.id(NPM)]);
    fx.env.hook = Some(Box::new(|at, _| {
        if at == Point::AfterRename {
            Flow::Crash
        } else {
            Flow::Go
        }
    }));
    fx.run().unwrap();
    let store = fx.store();
    store::reconcile(&store, &w(), &fx.folder()).unwrap();
    let e = &store.entries().unwrap()[0];
    assert_eq!(e.status, Status::Held);
    assert!(fx.inside(e).join("b.bin").exists());
}

#[test]
fn a6_db_update_failure_stops_and_reconciles() {
    let mut fx = scan(|h| {
        npm(h);
        write_file(&h.join(r"AppData\Local\pip\Cache\x.bin"), 10);
    });
    fx.select(&[fx.id(NPM), fx.id(r"AppData\Local\pip\Cache")]);
    let first = AtomicBool::new(true);
    fx.env.hook = Some(Box::new(move |at, _| {
        if at == Point::AfterRename && first.swap(false, Ordering::SeqCst) {
            Flow::FailStore
        } else {
            Flow::Go
        }
    }));
    let r = fx.run().unwrap();
    assert!(r.stopped.as_deref().unwrap().contains("시험용 쓰기 실패"));
    assert_eq!(r.moved(), 1, "{:?}", r.items);
    assert_eq!(r.skipped().len(), 1);
    assert_eq!(r.skipped()[0].1, &Skip::Stopped);
    let fixed = r.reconciled.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(fixed.changes.len(), 1, "{fixed:?}");
    let store = fx.store();
    let entries = store.entries().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].status, Status::Held);
    assert!(fx.inside(&entries[0]).exists());
    assert_eq!(r.moved_rows.len(), 1);
}

#[test]
fn t4_cancel_moves_nothing_more() {
    let fx = scan(npm);
    fx.select(&[fx.id(NPM)]);
    let r = quarantine(
        &fx.session,
        &fx.env,
        &fx.request(),
        &AtomicBool::new(true),
        &mut |_| {},
    )
    .unwrap();
    assert!(r.cancelled);
    assert_eq!(only_skip(&r), Skip::Cancelled);
    assert!(fx.path(NPM).exists());
    // Nothing moved: the row can be checked again.
    assert!(selection::view(&fx.session)
        .unwrap()
        .rows
        .iter()
        .any(|x| x.state == RowState::Selected));
}

#[test]
fn t4_twin_with_a_trailing_dot_stays() {
    let fx = scan(|h| {
        npm(h);
        let twin = h.join(r"AppData\Local\npm-cache.");
        odd_dir(&twin);
        crate::core::testzone::write_verbatim(&twin.join("twin.bin"), 7);
    });
    let r = fx.quarantine(&[NPM]);
    assert_eq!(r.moved(), 1, "{:?}", r.items);
    let twin = crate::core::paths::verbatim(&fx.path(r"AppData\Local\npm-cache.\twin.bin"));
    assert_eq!(fs::metadata(twin).unwrap().len(), 7);
    let e = &fx.store().entries().unwrap()[0];
    assert!(fx.inside(e).join("b.bin").exists());
}

#[test]
fn t4_progress_reports_each_item() {
    let fx = scan(temp);
    fx.select(&[fx.temp_row()]);
    let mut seen = Vec::new();
    let r = quarantine(
        &fx.session,
        &fx.env,
        &fx.request(),
        &AtomicBool::new(false),
        &mut |i| seen.push(i.clone()),
    )
    .unwrap();
    assert_eq!(seen, r.items);
    assert_eq!(seen.len(), 4);
}

// ----- the quarantine screen and start-up (T7) -----

#[test]
fn t7_overview_lists_what_is_held_and_what_it_takes() {
    let fx = scan(npm);
    fx.quarantine(&[NPM]);
    let o = overview(&fx.session, &fx.env);
    assert_eq!(o.blocked, None);
    assert_eq!(o.entries.len(), 1);
    let e = &o.entries[0];
    assert_eq!((e.status, e.size_logical), (Status::Held, 500));
    assert_eq!(e.original_path, fx.path(NPM).to_str().unwrap());
    assert_eq!((o.taking_bytes, o.old_count), (500, 0));

    let id = e.id;
    restore::restore(&fx.session, &fx.env, id, restore::How::Original, &NoPick).unwrap();
    let o = overview(&fx.session, &fx.env);
    assert!(
        o.entries.is_empty(),
        "a restored entry is history, not the list"
    );
    assert_eq!(o.taking_bytes, 0);
}

struct NoPick;
impl restore::FolderPicker for NoPick {
    fn pick(&self) -> Result<Option<PathBuf>, String> {
        panic!("not asked")
    }
}

fn entry(id: i64, status: Status, moved_at: i64, size: u64, left: Option<u64>) -> store::Entry {
    store::Entry {
        id,
        item: NewEntry {
            original_path: format!(r"C:\x\{id}"),
            item_name: id.to_string(),
            day: "2026-12-01".into(),
            is_dir: true,
            size_logical: size,
            size_exclusive: None,
            file_id: String::new(),
            moved_at,
        },
        status,
        remaining_bytes: left,
        restore_path: None,
        note: None,
    }
}

#[test]
fn t7_seven_day_notice_counts_held_items_only() {
    let now = 1_000_000_000;
    let day = 24 * 60 * 60;
    let o = summarize(
        vec![
            entry(1, Status::Held, now - 8 * day, 100, None),
            entry(2, Status::Held, now - OLD_AFTER_SECS, 10, None),
            entry(3, Status::Held, now - 6 * day, 1, None),
            entry(4, Status::Partial, now - 30 * day, 1000, Some(40)),
            entry(5, Status::Deleted, now - 30 * day, 5000, None),
            entry(6, Status::Missing, now - 30 * day, 7, None),
        ],
        Vec::new(),
        now,
    );
    assert_eq!((o.old_count, o.old_bytes), (2, 110));
    assert_eq!(o.taking_bytes, 100 + 10 + 1 + 40);
    let ids: Vec<i64> = o.entries.iter().map(|e| e.id).collect();
    assert_eq!(ids, vec![3, 2, 1, 6, 4], "newest first; deleted left out");
}

#[test]
fn t7_startup_settles_a_move_stopped_by_a_crash() {
    let mut fx = scan(npm);
    fx.select(&[fx.id(NPM)]);
    fx.env.hook = Some(Box::new(|at, _| {
        if at == Point::AfterRename {
            Flow::Crash
        } else {
            Flow::Go
        }
    }));
    fx.run().unwrap();
    assert_eq!(fx.store().entries().unwrap()[0].status, Status::Moving);
    let report = startup(&fx.session, &fx.env).unwrap().expect("ran");
    assert_eq!(report.changes.len(), 1, "{report:?}");
    assert_eq!(fx.store().entries().unwrap()[0].status, Status::Held);
}

#[test]
fn t7_startup_makes_nothing_for_a_user_who_never_quarantined() {
    let dir = fixture();
    let env = test_env(dir.path(), &dir.path().join("home"), None, Vec::new());
    let session = Arc::new(ScanSession::default());
    assert_eq!(startup(&session, &env), Ok(None));
    assert!(!env.db.exists());
    assert!(!env.root.exists());
}

#[test]
fn t7_startup_waits_for_no_job() {
    let fx = scan(npm);
    fx.quarantine(&[NPM]);
    let _job = fx.session.begin_job().unwrap();
    assert!(startup(&fx.session, &fx.env).is_err());
}

// ----- M4 audit (2026-12-30) -----
mod m4_audit {
    use super::*;
    use crate::core::quarantine::purge::{purge, PurgeOutcome};
    use crate::core::testzone::deny_list;

    const PIP: &str = r"AppData\Local\pip\Cache";

    fn npm_and_pip(h: &Path) {
        npm(h);
        write_file(&h.join(PIP).join("x.bin"), 10);
    }

    /// Q-1: once held, the item cannot be renamed away by another program, so the checks that
    /// read it by path see what moves. Here another program tries to move it into a sync root
    /// found only by its marker (S7) and leave a fresh folder under the old name.
    #[test]
    fn q1_held_item_cannot_be_renamed_away_before_it_moves() {
        let mut fx = scan(npm);
        fx.select(&[fx.id(NPM)]);
        let item = fx.path(NPM);
        let synced = fx.path(r"AppData\Local\Dropbox");
        write_file(&synced.join(".dropbox"), 1);
        let to = synced.join("npm-cache");
        let seen = Arc::new(Mutex::new(None));
        let s = seen.clone();
        fx.env.hook = Some(Box::new(move |at, _| {
            if at == Point::AfterHold {
                let r = fs::rename(&item, &to).map_err(|e| e.raw_os_error());
                if r.is_ok() {
                    write_file(&item.join("fresh.txt"), 1);
                }
                *s.lock().unwrap() = Some(r);
            }
            Flow::Go
        }));
        let r = fx.run().unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            Some(Err(Some(32))),
            "the other program's rename is refused (sharing violation)"
        );
        assert_eq!(r.moved(), 1);
        let e = fx.store().entries().unwrap().remove(0);
        assert!(
            e.item.original_path.ends_with(r"Local\npm-cache"),
            "{}",
            e.item.original_path
        );
        assert!(!fx.path(r"AppData\Local\Dropbox\npm-cache").exists());
        assert!(fx.inside(&e).join("b.bin").exists());
    }

    /// Lost records, as an older day's item: the day folder and manifest say 2020-01-01.
    fn lose_records_of_an_older_item(fx: &Fx) -> PathBuf {
        assert_eq!(fx.quarantine(&[NPM]).moved(), 1);
        let old = fx.store().entries().unwrap().remove(0);
        assert_eq!(old.id, 1);
        let user = fx.folder().path().to_path_buf();
        let earlier = "2020-01-01";
        fs::rename(user.join(&old.item.day), user.join(earlier)).unwrap();
        let mpath = user.join(earlier).join("1.json");
        let mut m: store::Manifest = serde_json::from_slice(&fs::read(&mpath).unwrap()).unwrap();
        m.day = earlier.into();
        fs::write(&mpath, serde_json::to_vec(&m).unwrap()).unwrap();
        fs::remove_file(&fx.env.db).unwrap();
        user.join(earlier).join("1").join("npm-cache").join("b.bin")
    }

    fn listed(fx: &Fx) -> Vec<(i64, String)> {
        let mut v: Vec<(i64, String)> = overview(&fx.session, &fx.env)
            .entries
            .into_iter()
            .map(|e| (e.id, e.item_name))
            .collect();
        v.sort();
        v
    }

    /// Q-2: records lost while the app runs. The quarantine screen gets the item back from its
    /// manifest; the next item takes a new number; a restart keeps both.
    #[test]
    fn q2_records_lost_mid_session_come_back_on_the_quarantine_screen() {
        let fx = scan(npm_and_pip);
        let kept = lose_records_of_an_older_item(&fx);
        assert_eq!(listed(&fx), vec![(1, "npm-cache".into())]);
        let size = fx.store().entries().unwrap()[0].item.size_logical;
        assert!(size > 0);
        assert_eq!(overview(&fx.session, &fx.env).taking_bytes, size);
        assert_eq!(fx.quarantine(&[PIP]).moved(), 1);
        assert_eq!(
            listed(&fx),
            vec![(1, "npm-cache".into()), (2, "Cache".into())]
        );
        startup(&fx.session, &fx.env).unwrap();
        assert_eq!(
            listed(&fx),
            vec![(1, "npm-cache".into()), (2, "Cache".into())]
        );
        assert!(kept.exists());
    }

    /// Q-2: the same loss with no screen in between: the quarantine job itself first gives the
    /// older item its row back and numbers past it.
    #[test]
    fn q2_quarantine_after_lost_records_numbers_past_held_items() {
        let fx = scan(npm_and_pip);
        lose_records_of_an_older_item(&fx);
        assert_eq!(fx.quarantine(&[PIP]).moved(), 1);
        let rows: Vec<(i64, String)> = fx
            .store()
            .entries()
            .unwrap()
            .into_iter()
            .map(|e| (e.id, e.item.day))
            .collect();
        assert!(rows.contains(&(1, "2020-01-01".into())), "{rows:?}");
        assert!(rows.iter().any(|(id, _)| *id == 2), "{rows:?}");
        startup(&fx.session, &fx.env).unwrap();
        assert_eq!(fx.store().entries().unwrap().len(), 2);
    }

    /// Q-2: a number already taken by another day's record is not adopted silently: the log
    /// says so and nothing on disk changes.
    #[test]
    fn q2_item_folder_whose_number_another_day_took_is_noted() {
        let fx = scan(npm);
        assert_eq!(fx.quarantine(&[NPM]).moved(), 1);
        let user = fx.folder().path().to_path_buf();
        let stray = user.join("2020-01-01").join("1").join("x");
        write_file(&stray.join("a.bin"), 5);
        let rep = startup(&fx.session, &fx.env).unwrap().unwrap();
        assert!(
            rep.changes
                .iter()
                .any(|(id, what)| *id == 1 && what.contains("확인 필요")),
            "{rep:?}"
        );
        assert_eq!(fx.store().entries().unwrap().len(), 1);
        assert!(stray.join("a.bin").exists());
    }

    /// Q-3: a folder that stays unread makes what is left unknown, not 0 B, and access denied
    /// is not called only "in use".
    #[test]
    fn q3_unlistable_folder_leaves_partial_with_unknown_size() {
        let fx = scan(|h| {
            write_file(&h.join(NPM).join(r"_cacache\big.bin"), 50_000);
            write_file(&h.join(NPM).join("b.bin"), 200);
        });
        assert_eq!(fx.quarantine(&[NPM]).moved(), 1);
        let e = fx.store().entries().unwrap().remove(0);
        let inside = fx.inside(&e);
        let deny = deny_list(&inside.join("_cacache"));
        let rep = purge(&fx.session, &fx.env, &[e.id], &mut |_| {}).unwrap();
        let got = fx.store().get(e.id).unwrap().unwrap();
        let o = overview(&fx.session, &fx.env);
        drop(deny);
        match &rep.items[0].1 {
            PurgeOutcome::Partial {
                remaining_bytes,
                first_error,
                ..
            } => {
                assert_eq!(*remaining_bytes, None);
                assert!(
                    first_error.as_deref().unwrap().contains("권한이 없음"),
                    "{first_error:?}"
                );
            }
            other => panic!("{other:?}"),
        }
        assert_eq!((got.status, got.remaining_bytes), (Status::Partial, None));
        assert_eq!(o.taking_bytes, got.item.size_logical, "counted at its size");
        assert!(inside.join(r"_cacache\big.bin").exists());
    }

    /// Note 4: an entry that fails before anything is deleted counts on the receipt.
    #[test]
    fn receipt_counts_an_entry_that_failed_to_start() {
        let fx = scan(npm_and_pip);
        assert_eq!(fx.quarantine(&[NPM, PIP]).moved(), 2);
        let entries = fx.store().entries().unwrap();
        let (a, b) = (&entries[0], &entries[1]);
        let container = fx.inside(b).parent().unwrap().to_path_buf();
        let deny = deny_list(&container);
        let rep = purge(&fx.session, &fx.env, &[a.id, b.id], &mut |_| {}).unwrap();
        drop(deny);
        assert!(
            matches!(rep.items[0].1, PurgeOutcome::Deleted { .. }),
            "{rep:?}"
        );
        assert!(
            matches!(rep.items[1].1, PurgeOutcome::Skipped { .. }),
            "{rep:?}"
        );
        let receipt = rep.receipt.expect("one entry started");
        assert_eq!((receipt.entry_ids, receipt.failed_items), (vec![a.id], 1));
    }
}

/// M4b L7: leftover app data is checked against the installed apps read again right before
/// the job, once per request.
mod m4b_l7 {
    use super::*;
    use crate::core::apps::env::fake::FakeAppEnv;
    use crate::core::apps::env::{Hive, RegValue, RegView};
    use crate::core::apps::inventory;
    use crate::core::scan::tests_apps::env_in;
    use crate::core::scan::{builtin_apps, AppsConfig};
    use std::sync::atomic::AtomicUsize;

    const OLD_GAME: &str = r"AppData\Local\OldGame";
    const TOOL: &str = r"AppData\Local\ToolWithExe";
    const STUDIO: &str = r"AppData\LocalLow\Studio";
    const GAME_A: &str = r"AppData\LocalLow\Studio\GameA";

    /// The user folder with three candidates, scanned with an empty inventory: OldGame and
    /// GameA get "설치 흔적 없음", ToolWithExe "판단 못함" (a program inside).
    fn scan_apps() -> Fx {
        let dir = fixture();
        let home = dir.path().join("home");
        write_file(&home.join(OLD_GAME).join("save.dat"), 100);
        write_file(&home.join(TOOL).join("tool.exe"), 100);
        write_file(&home.join(GAME_A).join("data.bin"), 100);
        write_file(&home.join(STUDIO).join("GameB").join("data.bin"), 100);
        write_file(&home.join(NPM).join("a.bin"), 100);
        let mut c = crate::core::scan::tests::t5::rules_cfg(&home, &home, 1);
        let mut apps = AppsConfig::new(&home, builtin_apps().unwrap(), Arc::new(env_in(&home)))
            .expect("the scan holds the base folders");
        // Every folder a candidate, nothing too recent: the fixture is new and small.
        apps.min_bytes = 1;
        apps.idle_days = 0;
        c.apps = Some(apps);
        let sync = SyncRootDetection::with_roots(Vec::new());
        let session = Arc::new(ScanSession::default());
        let guard = session.try_begin(None).unwrap();
        let gen = guard.generation;
        let (r, _) = walk_phase(&c, &sync, &Progress::default()).unwrap();
        assert!(session.set_result(gen, r.clone()));
        drop(guard);
        selection::start(
            &session,
            gen,
            StartOptions {
                opener: Arc::new(Win32Opener),
                sync,
                max_depth: 512,
                auto_check: false,
                paused: false,
            },
        );
        let env = test_env(dir.path(), &home, c.rules.clone(), Vec::new());
        let fx = Fx {
            session,
            gen,
            result: r,
            home,
            env,
            dir,
        };
        let note = |rel: &str| fx.result.nodes[fx.id(rel) as usize].app_link.clone();
        assert!(matches!(note(OLD_GAME), Some(AppLink::NoTrace { .. })));
        assert!(matches!(note(GAME_A), Some(AppLink::NoTrace { .. })));
        assert!(matches!(note(TOOL), Some(AppLink::Unknown { .. })));
        assert_eq!(note(STUDIO), None);
        fx
    }

    /// The inventory read again: \`env\` as it is now, every source as the fake gives it.
    fn now_from(env: FakeAppEnv) -> Box<dyn Fn() -> Option<AppsNow> + Send + Sync> {
        Box::new(move || {
            let data = builtin_apps()?;
            let far = std::time::Instant::now() + Duration::from_secs(60);
            Some(AppsNow {
                inventory: inventory::collect(&env, &data, far),
                data,
            })
        })
    }

    fn installed(env: &mut FakeAppEnv, name: &str, location: &str) {
        let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{name}");
        let lm = Hive::LocalMachine;
        env.value(
            lm,
            RegView::Bits64,
            &key,
            "DisplayName",
            RegValue::Sz(name.into()),
        );
        if !location.is_empty() {
            let loc = RegValue::Sz(location.into());
            env.value(lm, RegView::Bits64, &key, "InstallLocation", loc);
        }
    }

    fn app_check(r: &Report) -> String {
        match only_skip(r) {
            Skip::AppCheck { why } => why,
            other => panic!("expected an app check refusal, got {other:?}"),
        }
    }

    #[test]
    fn l7_installed_since_the_scan_is_refused_and_logged() {
        let mut fx = scan_apps();
        let mut now = env_in(&fx.home);
        installed(&mut now, "OldGame", r"D:\Games\OldGame");
        fx.env.apps = now_from(now);
        let r = fx.quarantine(&[OLD_GAME]);
        assert_eq!(app_check(&r), "스캔 뒤 설치됨: OldGame");
        assert!(fx.path(OLD_GAME).join("save.dat").exists());
        assert!(fx.logs().iter().any(|l| l.result == "refused"
            && l.error.as_deref() == Some("앱 확인: 스캔 뒤 설치됨: OldGame")));
    }

    #[test]
    fn l7_an_install_folder_since_the_scan_is_refused() {
        let mut fx = scan_apps();
        let mut now = env_in(&fx.home);
        let here = fx.path(OLD_GAME);
        installed(&mut now, "Something Else", here.to_str().unwrap());
        fx.env.apps = now_from(now);
        let r = fx.quarantine(&[OLD_GAME]);
        assert!(app_check(&r).starts_with("스캔 뒤 설치된 앱의 설치 폴더로 확인됨"));
        assert!(here.exists());
    }

    /// The lists not read again: only what was "설치 흔적 없음" is refused.
    #[test]
    fn l7_lists_not_read_again_refuse_only_no_trace() {
        let mut fx = scan_apps();
        let mut now = env_in(&fx.home);
        now.fail_key(
            Hive::LocalMachine,
            RegView::Bits64,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            "접근 거부",
        );
        now.fail_key(
            Hive::LocalMachine,
            RegView::Bits32,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            "접근 거부",
        );
        fx.env.apps = now_from(now);
        let r = fx.quarantine(&[OLD_GAME, TOOL]);
        let skips = r.skipped();
        assert_eq!(skips.len(), 1, "{:?}", r.items);
        assert_eq!(skips[0].0, fx.path(OLD_GAME));
        assert!(
            matches!(skips[0].1, Skip::AppCheck { why } if why == "설치 목록을 다시 확인하지 못함")
        );
        assert_eq!(r.moved(), 1);
        assert!(!fx.path(TOOL).exists());

        // The app data could not be loaded at all: the same.
        let mut fx = scan_apps();
        fx.env.apps = Box::new(|| None);
        let r = fx.quarantine(&[OLD_GAME]);
        assert_eq!(app_check(&r), "설치 목록을 다시 확인하지 못함");
    }

    /// A row holding noted rows (a vendor folder) is checked for each of them.
    #[test]
    fn l7_a_folder_holding_noted_rows_is_checked_for_them() {
        let mut fx = scan_apps();
        let mut now = env_in(&fx.home);
        installed(&mut now, "GameA", r"D:\Games\GameA");
        fx.env.apps = now_from(now);
        let r = fx.quarantine(&[STUDIO]);
        assert_eq!(app_check(&r), "안의 GameA: 스캔 뒤 설치됨: GameA");
        assert!(fx.path(GAME_A).exists());
    }

    /// Nothing installed since: the row moves. Rows without notes never read the apps again.
    #[test]
    fn l7_nothing_installed_moves_and_plain_rows_read_nothing() {
        let mut fx = scan_apps();
        let calls = Arc::new(AtomicUsize::new(0));
        let inner = now_from(env_in(&fx.home));
        let counted = calls.clone();
        fx.env.apps = Box::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            inner()
        });
        let r = fx.quarantine(&[NPM]);
        assert_eq!(r.moved(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let r = fx.quarantine(&[OLD_GAME, GAME_A]);
        assert_eq!(r.moved(), 2, "{:?}", r.items);
        assert_eq!(calls.load(Ordering::SeqCst), 1, "once per request");
    }
}

/// The M4b audit's findings, turned around (docs/audits/2026-12-30-m4b.md).
mod m4b_audit {
    use super::*;
    use crate::core::apps::env::fake::FakeAppEnv;
    use crate::core::apps::env::{Hive, RegValue, RegView};
    use crate::core::apps::inventory;
    use crate::core::apps::link::VendorSummary;
    use crate::core::rules::Category;
    use crate::core::scan::tests_apps::env_in;
    use crate::core::scan::{builtin_apps, AppsConfig, GIB};
    use crate::core::testzone::sparse_file;

    const MIB: u64 = 1 << 20;
    const NEXON: &str = r"AppData\Local\Nexon";
    const LAUNCHER: &str = r"AppData\Local\Nexon\Launcher";
    const OLD_GAME: &str = r"AppData\Local\Nexon\OldGame";
    const STUDIO: &str = r"AppData\LocalLow\Studio";

    fn installed(env: &mut FakeAppEnv, key: &str, name: &str, location: &Path) {
        let k = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{key}");
        let lm = Hive::LocalMachine;
        env.value(
            lm,
            RegView::Bits64,
            &k,
            "DisplayName",
            RegValue::Sz(name.into()),
        );
        let loc = RegValue::Sz(location.to_string_lossy().into_owned());
        env.value(lm, RegView::Bits64, &k, "InstallLocation", loc);
    }

    fn now_from(env: FakeAppEnv) -> Box<dyn Fn() -> Option<AppsNow> + Send + Sync> {
        Box::new(move || {
            let data = builtin_apps()?;
            let far = std::time::Instant::now() + Duration::from_secs(60);
            Some(AppsNow {
                inventory: inventory::collect(&env, &data, far),
                data,
            })
        })
    }

    /// Scans `home` with `threshold`, the default `min_bytes`, idle 0 days, and `make_env` as
    /// the inventory both at the scan and right before quarantine.
    fn scan_with(
        build: impl FnOnce(&Path),
        make_env: impl Fn(&Path) -> FakeAppEnv,
        threshold: u64,
    ) -> Fx {
        let dir = fixture();
        let home = dir.path().join("home");
        fs::create_dir_all(&home).unwrap();
        build(&home);
        let mut c = crate::core::scan::tests::t5::rules_cfg(&home, &home, threshold);
        let mut apps =
            AppsConfig::new(&home, builtin_apps().unwrap(), Arc::new(make_env(&home))).unwrap();
        apps.idle_days = 0;
        c.apps = Some(apps);
        let sync = SyncRootDetection::with_roots(Vec::new());
        let session = Arc::new(ScanSession::default());
        let guard = session.try_begin(None).unwrap();
        let gen = guard.generation;
        let (r, _) = walk_phase(&c, &sync, &Progress::default()).unwrap();
        assert!(session.set_result(gen, r.clone()));
        drop(guard);
        selection::start(
            &session,
            gen,
            StartOptions {
                opener: Arc::new(Win32Opener),
                sync,
                max_depth: 512,
                auto_check: false,
                paused: false,
            },
        );
        let mut env = test_env(dir.path(), &home, c.rules.clone(), Vec::new());
        env.apps = now_from(make_env(&home));
        Fx {
            session,
            gen,
            result: r,
            home,
            env,
            dir,
        }
    }

    fn row<'a>(fx: &'a Fx, rel: &str) -> &'a scan::FlatNode {
        &fx.result.nodes[fx.id(rel) as usize]
    }

    fn nexon_world(home: &Path) {
        sparse_file(&home.join(OLD_GAME).join("data.bin"), 150 * MIB);
        write_file(&home.join(LAUNCHER).join("launcher.exe"), 100);
    }

    /// The row cannot be chosen, so nothing can move it.
    fn refused_as(fx: &Fx, rel: &str, blocked: Blocked) {
        let t = fx.result.targets(fx.id(rel));
        assert!(
            matches!(&t, Err(NoTarget::Blocked(b)) if *b == blocked),
            "{t:?}"
        );
    }

    /// P-1: a small install folder is no unit, yet it blocks the vendor row above it.
    #[test]
    fn m4b_audit_p1_small_install_folder_blocks_its_vendor() {
        let fx = scan_with(
            nexon_world,
            |home| {
                let mut env = env_in(home);
                installed(&mut env, "NL", "Nexon Launcher", &home.join(LAUNCHER));
                env
            },
            GIB,
        );
        let n = row(&fx, NEXON);
        assert_eq!(n.blocked, Some(Blocked::ContainsInstalledApp));
        assert!(n.app_vendor.is_some(), "the vendor still sums its products");
        refused_as(&fx, NEXON, Blocked::ContainsInstalledApp);
        assert!(fx.path(LAUNCHER).join("launcher.exe").exists());
        assert!(fx.path(OLD_GAME).join("data.bin").exists());
    }

    /// P-1: the vendor folder itself an install location, no product reaching `min_bytes`.
    #[test]
    fn m4b_audit_p1_vendor_folder_itself_installed_is_blocked() {
        let fx = scan_with(
            |home| {
                sparse_file(&home.join(NEXON).join(r"A\data.bin"), 50 * MIB);
                sparse_file(&home.join(NEXON).join(r"B\data.bin"), 50 * MIB);
            },
            |home| {
                let mut env = env_in(home);
                installed(&mut env, "NX", "Nexon Client", &home.join(NEXON));
                env
            },
            1,
        );
        let blocked = Blocked::InstalledApp {
            name: "Nexon Client".into(),
        };
        assert_eq!(row(&fx, NEXON).blocked, Some(blocked.clone()));
        assert_eq!(
            row(&fx, r"AppData\Local").blocked,
            Some(Blocked::ContainsInstalledApp)
        );
        refused_as(&fx, NEXON, blocked);
    }

    /// P-1: an install folder a rule judged keeps its verdict but is blocked, and so is every
    /// row above it.
    #[test]
    fn m4b_audit_p1_rule_judged_install_folder_is_blocked() {
        let fx = scan_with(
            |home| write_file(&home.join(NPM).join("a.bin"), 100),
            |home| {
                let mut env = env_in(home);
                installed(&mut env, "NPMX", "Odd Installer", &home.join(NPM));
                env
            },
            1,
        );
        let n = row(&fx, NPM);
        assert_eq!(n.verdict.as_ref().unwrap().source, VerdictSource::Rule);
        assert_eq!(
            n.blocked,
            Some(Blocked::InstalledApp {
                name: "Odd Installer".into()
            })
        );
        assert_eq!(
            row(&fx, r"AppData\Local").blocked,
            Some(Blocked::ContainsInstalledApp)
        );
    }

    /// P-1 at quarantine: a vendor row is checked for an install location new since the scan,
    /// even where no noted row is.
    #[test]
    fn m4b_audit_p1_vendor_row_checked_for_a_new_install_folder() {
        let mut fx = scan_with(
            |home| {
                sparse_file(&home.join(STUDIO).join(r"GameA\data.bin"), 150 * MIB);
                write_file(&home.join(STUDIO).join(r"Tiny\data.bin"), 10);
            },
            env_in,
            1,
        );
        assert!(row(&fx, STUDIO).app_vendor.is_some());
        let mut now = env_in(&fx.home);
        installed(
            &mut now,
            "T",
            "Tiny Tool",
            &fx.path(&format!(r"{STUDIO}\Tiny")),
        );
        fx.env.apps = now_from(now);
        let r = fx.quarantine(&[STUDIO]);
        assert!(matches!(only_skip(&r), Skip::AppCheck { why }
            if why == "스캔 뒤 설치된 앱의 설치 폴더로 확인됨: Tiny Tool"));
        assert!(fx.path(STUDIO).exists());
    }

    /// P-2: a vendor row counts the saves and the installed products it would take with it.
    #[test]
    fn m4b_audit_p2_vendor_summary_counts_saves_and_installed() {
        let fx = scan_with(
            |home| {
                sparse_file(&home.join(STUDIO).join(r"GameA\data.bin"), 150 * MIB);
                write_file(&home.join(STUDIO).join(r"GameA\Saves\slot1.sav"), 10);
                sparse_file(&home.join(STUDIO).join(r"GameB\data.bin"), 150 * MIB);
                sparse_file(&home.join(STUDIO).join(r"GameC\data.bin"), 150 * MIB);
            },
            |home| {
                let mut env = env_in(home);
                installed(&mut env, "GB", "GameB", Path::new(r"D:\Games\GameB"));
                env
            },
            GIB,
        );
        assert_eq!(
            row(&fx, STUDIO).app_vendor,
            Some(VendorSummary {
                units: 3,
                no_trace: 2,
                installed: 1,
                save_files: 1,
            })
        );
    }

    /// P-2: a "모름" row inside a noted unit is checked against that unit's note.
    #[test]
    fn m4b_audit_p2_row_inside_a_noted_unit_is_rechecked() {
        const GAME: &str = r"AppData\Local\OldGame";
        const SAVED: &str = r"AppData\Local\OldGame\Saved";
        let mut fx = scan_with(
            |home| {
                sparse_file(&home.join(GAME).join("data.bin"), 150 * MIB);
                write_file(&home.join(SAVED).join("slot.sav"), 10);
            },
            env_in,
            1,
        );
        assert!(matches!(
            row(&fx, GAME).app_link,
            Some(AppLink::NoTrace { .. })
        ));
        let mut now = env_in(&fx.home);
        installed(&mut now, "OG", "OldGame", Path::new(r"D:\Games\OldGame"));
        fx.env.apps = now_from(now);
        let r = fx.quarantine(&[SAVED]);
        assert!(matches!(only_skip(&r), Skip::AppCheck { why }
            if why == "OldGame: 스캔 뒤 설치됨: OldGame"));
        assert!(fx.path(SAVED).join("slot.sav").exists());
    }

    /// P-4: the rows inside an install folder are in its column, so they fold into its row.
    #[test]
    fn m4b_audit_p4_rows_inside_an_install_folder_join_its_column() {
        const SQ: &str = r"AppData\Local\Squirrelish";
        let fx = scan_with(
            |home| {
                write_file(&home.join(SQ).join("Update.exe"), 100);
                sparse_file(&home.join(SQ).join(r"app-1.0\data.bin"), 150 * MIB);
            },
            |home| {
                let mut env = env_in(home);
                installed(&mut env, "SQ", "Squirrelish", &home.join(SQ));
                env
            },
            GIB,
        );
        crate::core::scan::tests::t5::assert_bytes_add_up(&fx.result);
        let sq = row(&fx, SQ);
        assert_eq!(sq.category, Some(Category::UninstallApp));
        assert!(sq.tree_bytes >= 150 * MIB);
        let column = |c: Category| {
            fx.result
                .summary
                .categories
                .iter()
                .find(|t| t.category == c)
                .map_or(0, |t| t.bytes)
        };
        assert!(column(Category::UninstallApp) >= 150 * MIB);
        assert!(column(Category::NeedsReview) < 150 * MIB);
    }

    /// P-7: a moved row with notes says in the log what it was and that the check passed.
    #[test]
    fn m4b_audit_p7_moved_row_logs_its_state() {
        const GAME: &str = r"AppData\Local\OldGame";
        let fx = scan_with(
            |home| sparse_file(&home.join(GAME).join("data.bin"), 150 * MIB),
            env_in,
            1,
        );
        let r = fx.quarantine(&[GAME]);
        assert_eq!(r.moved(), 1, "{:?}", r.items);
        let logs = fx.logs();
        let moved = logs.iter().find(|l| l.result == "ok").expect("logged");
        let detail = moved.detail.as_deref().unwrap();
        assert!(
            detail.ends_with(", 앱 데이터 재검사 통과(설치 흔적 없음)"),
            "{detail}"
        );
        assert!(!detail.contains("OldGame"));
    }
}

// ----- M5: rows the AI judged (eng review E1) -----

/// 1.2 GiB of sparse files in `rel`, a folder no rule knows.
fn big_folder(home: &Path, rel: &str) {
    for i in 0..4 {
        crate::core::testzone::sparse_file(&home.join(rel).join(format!("p{i}.bin")), 300 << 20);
    }
}

/// Puts an AI "안전" on folder row `rel`, as a run would.
fn ai_safe(fx: &Fx, rel: &str) {
    let id = fx.id(rel);
    let a = crate::core::ai::response::Answer {
        grade: Grade::Safe,
        name: "캐시".into(),
        reason: "다시 만듦".into(),
        restore_hint: String::new(),
        confidence: 0.95,
        answered: true,
    };
    let mut r = fx.session.result.lock().unwrap();
    let done = crate::core::ai::apply(r.as_mut().unwrap(), &[(id, a, None)]);
    assert_eq!(done.len(), 1, "{rel} is an AI candidate");
}

#[test]
fn m5_an_ai_row_passes_s3() {
    let fx = scan(|h| big_folder(h, r"stuff\big"));
    ai_safe(&fx, r"stuff\big");
    let r = fx.quarantine(&[r"stuff\big"]);
    assert_eq!(r.moved(), 1, "{:?}", r.items);
    assert!(!fx.path(r"stuff\big").exists());
}

#[test]
fn m5_an_ai_row_is_refused_when_a_rule_matches_meanwhile() {
    let fx = scan(|h| big_folder(h, r"proj\node_modules"));
    ai_safe(&fx, r"proj\node_modules");
    fx.select(&[fx.id(r"proj\node_modules")]);
    // With a package file beside it `node_modules` is the rule's folder now.
    write_file(&fx.path(r"proj\package.json"), 2);
    let r = fx.run().unwrap();
    assert_eq!(only_skip(&r), changed("판정"));
    assert!(fx.path(r"proj\node_modules\p0.bin").exists());
}
