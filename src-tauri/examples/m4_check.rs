//! Dev-only M4 verification (T9). Not part of the installer. Writes only inside
//! `C:\ClearCache_TestZone`.
//!
//! cargo run --example m4_check -- home <dir>
//!     Builds a fake user folder for trying the debug app end to end: start the debug app with
//!     `CLEARCACHE_DEBUG_HOME=<dir>` (`core::paths::DEBUG_HOME_VAR`) and scan "사용자 폴더".
//!     Holds rule folders (npm cache, node_modules beside package.json, old Temp files), a
//!     protected Documents file, and `locked\held.bin` for the "사용 중" check.
//!
//! cargo run --release --example m4_check -- bench [--count 20] [--files 10000] [--ext js]
//!     Times the real job on `--count` node_modules of `--files` files each, in a fixture under
//!     `scan-tests` that is removed afterwards: scan, check (exclusive bytes), quarantine
//!     (`quarantine::quarantine`, the command's code path), purge and its receipt.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use clearcache_lib::core::accounting::Win32Opener;
use clearcache_lib::core::protect::ProtectContext;
use clearcache_lib::core::quarantine::{self, purge, store, Env, ItemOutcome, Request};
use clearcache_lib::core::scan::progress::Progress;
use clearcache_lib::core::scan::{self, syncroots, ScanConfig, DEFAULT_THRESHOLD};
use clearcache_lib::core::selection::{self, RowState, StartOptions};
use clearcache_lib::core::session::ScanSession;
use clearcache_lib::core::targets;

const ZONE: &str = r"C:\ClearCache_TestZone\";

fn inside_zone(p: &Path) -> bool {
    let s = p.to_string_lossy();
    s.len() > ZONE.len() && s[..ZONE.len()].eq_ignore_ascii_case(ZONE) && !s.contains("..")
}

fn write(path: &Path, bytes: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![b'x'; bytes]).unwrap();
}

fn set_old(path: &Path, days: u64) {
    use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let t = SystemTime::now() - Duration::from_secs(days * 24 * 3600);
    let f = fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .unwrap();
    f.set_times(fs::FileTimes::new().set_created(t).set_modified(t))
        .unwrap();
}

/// One project with `package.json` and a `node_modules` of `files` small `.<ext>` files.
fn project(dir: &Path, files: usize, ext: &str) {
    write(&dir.join("package.json"), 20);
    for i in 0..files {
        write(
            &dir.join(format!(
                r"node_modules\pkg{:04}\f{:03}.{ext}",
                i / 50,
                i % 50
            )),
            100,
        );
    }
}

fn home(dir: &Path) -> ExitCode {
    if !inside_zone(dir) {
        eprintln!("{} is not inside {ZONE}", dir.display());
        return ExitCode::from(2);
    }
    if dir.exists() {
        eprintln!("{} exists; remove it first", dir.display());
        return ExitCode::from(2);
    }
    let mib = 1 << 20;
    write(
        &dir.join(r"AppData\Local\npm-cache\_cacache\index.bin"),
        30 * mib,
    );
    write(
        &dir.join(r"AppData\Local\npm-cache\_cacache\content.bin"),
        20 * mib,
    );
    project(&dir.join(r"projects\web"), 2000, "js");
    project(&dir.join(r"projects\api"), 1000, "js");
    let temp = dir.join(r"AppData\Local\Temp");
    for f in ["old1.log", "old2.log", r"olddir\a.tmp"] {
        write(&temp.join(f), mib);
        set_old(&temp.join(f), 30);
    }
    set_old(&temp.join("olddir"), 30);
    write(&temp.join("new.log"), mib);
    write(&dir.join(r"Documents\notes.txt"), 1000);
    write(&dir.join(r"locked\package.json"), 20);
    write(&dir.join(r"locked\node_modules\held\held.bin"), mib);
    println!("built {}", dir.display());
    println!(
        "start the debug app with CLEARCACHE_DEBUG_HOME={}",
        dir.display()
    );
    ExitCode::SUCCESS
}

fn bench(count: usize, files: usize, ext: &str) -> ExitCode {
    let zone = PathBuf::from(r"C:\ClearCache_TestZone\scan-tests");
    let dir = tempfile::Builder::new()
        .prefix("m4-bench-")
        .tempdir_in(&zone)
        .unwrap();
    let home = dir.path().join("home");
    let t = Instant::now();
    for i in 0..count {
        project(&home.join(format!(r"projects\p{i:02}")), files, ext);
    }
    println!(
        "fixture count={count} files={files} ext={ext} ms={}",
        t.elapsed().as_millis()
    );

    let target = targets::user_home_target(home.clone());
    let cfg = ScanConfig::for_target(&target, DEFAULT_THRESHOLD);
    let sync = syncroots::detect_system();
    let t = Instant::now();
    let Some(result) = scan::scan_blocking(&cfg, &sync, &Win32Opener, &Progress::new()) else {
        eprintln!("scan cancelled");
        return ExitCode::FAILURE;
    };
    println!(
        "scan files={} nodes={} ms={}",
        result.summary.files,
        result.nodes.len(),
        t.elapsed().as_millis()
    );
    let rows: Vec<u32> = result
        .groups
        .iter()
        .filter(|g| g.rule_id == "node-modules")
        .flat_map(|g| g.members.iter().copied())
        .filter(|&id| result.nodes[id as usize].blocked.is_none())
        .collect();
    if rows.len() != count {
        eprintln!(
            "expected {count} selectable node_modules rows, got {}",
            rows.len()
        );
        return ExitCode::FAILURE;
    }

    // Checked twice, each in a fresh session: the first pass opens files written moments ago
    // (antivirus may scan each one on first open), the second shows the steady rate.
    let mut checked = None;
    for pass in ["first", "again"] {
        let session = Arc::new(ScanSession::default());
        let guard = session.try_begin(None).unwrap();
        let generation = guard.generation;
        assert!(session.set_result(generation, result.clone()));
        drop(guard);
        selection::start(
            &session,
            generation,
            StartOptions {
                opener: Arc::new(Win32Opener),
                sync: sync.clone(),
                max_depth: cfg.max_depth,
                auto_check: false,
                paused: false,
            },
        );
        let t = Instant::now();
        for &id in &rows {
            selection::toggle_select(&session, generation, id).expect("selectable");
        }
        let view = loop {
            let v = selection::view(&session).unwrap();
            let done = rows.iter().all(|id| {
                v.rows
                    .iter()
                    .any(|r| r.id == *id && r.state == RowState::Selected)
            });
            if done && v.total.calculating == 0 {
                break v;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        println!(
            "check ({pass}) rows={} exclusive_bytes={} ms={}",
            rows.len(),
            view.total.exclusive_bytes,
            t.elapsed().as_millis()
        );
        checked = Some((session, generation, view));
    }
    let (session, generation, view) = checked.unwrap();

    let sync_now = sync.clone();
    let env = Env {
        root: dir.path().join("q"),
        db: dir.path().join(r"db\bench.db"),
        rules: cfg.rules.clone(),
        protect: Box::new(move || ProtectContext::from_system(&sync_now)),
        processes: Box::new(quarantine::running_programs),
        apps: Box::new(|| None),
        same_volume: |a, b| a == b,
        hook: None,
    };
    let req = Request {
        generation,
        seq: view.seq,
        ids: rows.clone(),
    };
    let t = Instant::now();
    let mut last = Instant::now();
    let mut each = Vec::new();
    let report =
        match quarantine::quarantine(&session, &env, &req, &AtomicBool::new(false), &mut |_| {
            each.push(last.elapsed().as_millis());
            last = Instant::now();
        }) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("refused: {e}");
                return ExitCode::FAILURE;
            }
        };
    let moved = report
        .items
        .iter()
        .filter(|i| matches!(i.outcome, ItemOutcome::Moved { .. }))
        .count();
    println!(
        "quarantine moved={moved}/{} ms={} per_item_ms(min/max)={}/{}",
        report.items.len(),
        t.elapsed().as_millis(),
        each.iter().min().unwrap_or(&0),
        each.iter().max().unwrap_or(&0)
    );
    for i in report
        .items
        .iter()
        .filter(|i| !matches!(i.outcome, ItemOutcome::Moved { .. }))
    {
        println!("  skipped {}: {:?}", i.path.display(), i.outcome);
    }

    let ids: Vec<i64> = store::Store::open(&env.db)
        .unwrap()
        .store
        .entries()
        .unwrap()
        .iter()
        .map(|e| e.id)
        .collect();
    let t = Instant::now();
    let p = purge::purge(&session, &env, &ids, &mut |_| {}).expect("not refused");
    let deleted = p
        .items
        .iter()
        .filter(|(_, o)| matches!(o, purge::PurgeOutcome::Deleted { .. }))
        .count();
    println!(
        "purge deleted={deleted}/{} ms={}",
        p.items.len(),
        t.elapsed().as_millis()
    );
    if let Some(r) = &p.receipt {
        println!(
            "receipt expected={:?} measured={:?} failed={}",
            r.expected_bytes, r.measured_bytes, r.failed_items
        );
    }
    drop(dir);
    if zone
        .read_dir()
        .map(|mut d| d.next().is_none())
        .unwrap_or(false)
    {
        println!("scan-tests is empty again");
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str, default: usize| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    match args.first().map(String::as_str) {
        Some("home") if args.len() == 2 => home(Path::new(&args[1])),
        Some("bench") => {
            let ext = args
                .iter()
                .position(|a| a == "--ext")
                .and_then(|i| args.get(i + 1))
                .map_or("js", String::as_str);
            bench(value("--count", 20), value("--files", 10_000), ext)
        }
        _ => {
            eprintln!("usage: m4_check home <dir> | bench [--count N] [--files N] [--ext js]");
            ExitCode::from(2)
        }
    }
}
