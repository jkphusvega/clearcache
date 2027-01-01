//! M4b L5: app data notes in a scan. Fixtures under `C:\ClearCache_TestZone\scan-tests\` (big
//! files are sparse), the inventory from `FakeAppEnv`: nothing reads the real registry.

use super::tests::t5::{assert_bytes_add_up, rules_cfg};
use super::tree::{Blocked, NoTarget, NodeKind};
use super::*;
use crate::core::apps::env::fake::FakeAppEnv;
use crate::core::apps::env::{Hive, RegValue, RegView};
use crate::core::apps::link::AppLink;
use crate::core::apps::AppSource;
use crate::core::rules::{Action, Category};
use crate::core::testzone::{fixture, sparse_file, write_file};
use std::fs;
use std::time::{Duration, SystemTime};

const MIB: u64 = 1 << 20;
const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

/// 2020-01-01: far older than `APP_IDLE_DAYS`.
fn old() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_577_836_800)
}

fn set_times(path: &Path, t: SystemTime) {
    use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let f = fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .unwrap();
    f.set_times(fs::FileTimes::new().set_created(t).set_modified(t))
        .unwrap();
}

/// Makes `path` and everything in it look untouched since `old()`.
fn age(path: &Path) {
    if path.is_dir() {
        for e in fs::read_dir(path).unwrap() {
            age(&e.unwrap().path());
        }
    }
    set_times(path, old());
}

/// A candidate folder of `mib` MiB (sparse), plus `extra` small files by relative name.
fn candidate(dir: &Path, mib: u64, extra: &[&str]) {
    sparse_file(&dir.join("data.bin"), mib * MIB);
    for name in extra {
        write_file(&dir.join(name), 10);
    }
}

fn sz(s: &str) -> RegValue {
    RegValue::Sz(s.into())
}

fn uninstall(env: &mut FakeAppEnv, id: &str, name: &str, publisher: &str, location: &str) {
    let key = format!(r"{UNINSTALL}\{id}");
    let lm = Hive::LocalMachine;
    env.value(lm, RegView::Bits64, &key, "DisplayName", sz(name));
    if !publisher.is_empty() {
        env.value(lm, RegView::Bits64, &key, "Publisher", sz(publisher));
    }
    if !location.is_empty() {
        env.value(lm, RegView::Bits64, &key, "InstallLocation", sz(location));
    }
}

/// The base folders inside `home`, as the shell would give them.
pub(crate) fn env_in(home: &Path) -> FakeAppEnv {
    let mut env = FakeAppEnv::new();
    let appdata = home.join("AppData");
    env.folders
        .insert(AppFolder::LocalAppData, appdata.join("Local"));
    env.folders
        .insert(AppFolder::LocalAppDataLow, appdata.join("LocalLow"));
    env.folders
        .insert(AppFolder::RoamingAppData, appdata.join("Roaming"));
    env.folders.insert(AppFolder::Profile, home.to_path_buf());
    let base = home.parent().unwrap();
    env.folders.insert(AppFolder::ProgramData, base.join("pd"));
    env.vars.insert("ProgramFiles".into(), base.join("pf"));
    env.vars
        .insert("ProgramFiles(x86)".into(), base.join("pf86"));
    if let Some(w) = paths::windows_dir() {
        env.vars.insert("SystemRoot".into(), w);
    }
    env
}

fn apps_cfg(home: &Path, env: FakeAppEnv) -> ScanConfig {
    let mut c = rules_cfg(home, home, GIB);
    c.apps = AppsConfig::new(home, builtin_apps().unwrap(), Arc::new(env));
    c
}

fn run(c: &ScanConfig) -> ScanResult {
    walk_phase(
        c,
        &SyncRootDetection::with_roots(Vec::new()),
        &Progress::default(),
    )
    .expect("not cancelled")
    .0
}

fn row<'a>(r: &'a ScanResult, path: &Path) -> &'a FlatNode {
    r.nodes
        .iter()
        .find(|n| n.kind == NodeKind::Folder && paths::same_path(Path::new(&n.path), path))
        .unwrap_or_else(|| panic!("no folder row {path:?}"))
}

fn has_row(r: &ScanResult, path: &Path) -> bool {
    r.nodes
        .iter()
        .any(|n| n.kind == NodeKind::Folder && paths::same_path(Path::new(&n.path), path))
}

/// The fixture every note comes from. Returns (fixture, home).
fn world() -> (tempfile::TempDir, PathBuf, FakeAppEnv) {
    let fx = fixture();
    let home = fx.path().join("home");
    let local = home.join(r"AppData\Local");
    let low = home.join(r"AppData\LocalLow");
    let roaming = home.join(r"AppData\Roaming");
    candidate(
        &local.join("OldGame"),
        150,
        &[r"Saves\slot1.sav", "notes.txt"],
    );
    candidate(&local.join("Installed Thing"), 150, &[]);
    candidate(&local.join("Discordish"), 150, &["app.exe"]);
    candidate(&local.join("ToolWithExe"), 150, &["tool.exe"]);
    candidate(&local.join("Small"), 10, &[]);
    candidate(&local.join(r"Microsoft\Big"), 150, &[]);
    candidate(&low.join(r"Studio\GameA"), 150, &[]);
    candidate(&low.join(r"Studio\GameB"), 150, &[]);
    candidate(&roaming.join(r"Publisher Co\Alpha"), 150, &[]);
    candidate(&roaming.join(r"Publisher Co\Beta"), 150, &[]);
    age(&home);
    // Changed just now (after the ageing above).
    candidate(&local.join("RecentApp"), 150, &[]);

    let mut env = env_in(&home);
    uninstall(
        &mut env,
        "A",
        "Installed Thing",
        "",
        r"D:\Games\Installed Thing",
    );
    let discord = local.join("Discordish");
    uninstall(
        &mut env,
        "B",
        "Discordish",
        "Discordish Inc",
        discord.to_str().unwrap(),
    );
    uninstall(&mut env, "C", "GameB", "", r"D:\Games\GameB");
    uninstall(
        &mut env,
        "D",
        "Beta Suite",
        "Publisher Co",
        r"D:\Beta Suite",
    );
    (fx, home, env)
}

/// L5: every note shows up where the plan puts it, and the bytes still add up.
#[test]
fn apps_scan_notes_all_four_states() {
    let (_fx, home, env) = world();
    let local = home.join(r"AppData\Local");
    let low = home.join(r"AppData\LocalLow");
    let roaming = home.join(r"AppData\Roaming");
    let r = run(&apps_cfg(&home, env));
    assert_bytes_add_up(&r);

    match &row(&r, &local.join("OldGame")).app_link {
        Some(AppLink::NoTrace {
            unchanged_days,
            sources,
            save_files,
            save_example,
            ..
        }) => {
            assert!(unchanged_days.unwrap() > APP_IDLE_DAYS);
            assert!(sources.contains(&AppSource::Uninstall));
            assert_eq!(*save_files, 1);
            assert_eq!(save_example.as_deref(), Some(r"Saves\slot1.sav"));
        }
        other => panic!("OldGame: {other:?}"),
    }
    assert!(matches!(
        &row(&r, &local.join("Installed Thing")).app_link,
        Some(AppLink::Installed { running: false, .. })
    ));
    assert!(matches!(
        &row(&r, &local.join("RecentApp")).app_link,
        Some(AppLink::Unknown { why }) if why.contains("90일")
    ));
    assert!(matches!(
        &row(&r, &local.join("ToolWithExe")).app_link,
        Some(AppLink::Unknown { why }) if why.contains("실행 파일")
    ));

    // The install folder: "앱 제거", blocked, and so is every row above it.
    let d = row(&r, &local.join("Discordish"));
    assert!(matches!(&d.app_link, Some(AppLink::InstallDir { name, .. }) if name == "Discordish"));
    assert_eq!(d.category, Some(Category::UninstallApp));
    assert_eq!(d.verdict.as_ref().unwrap().action, Action::UninstallApp);
    assert_eq!(d.task, Some(crate::core::rules::Task::UninstallApp));
    assert!(matches!(&d.blocked, Some(Blocked::InstalledApp { name }) if name == "Discordish"));
    for above in [local.clone(), home.join("AppData")] {
        let x = row(&r, &above);
        assert_eq!(x.blocked, Some(Blocked::ContainsInstalledApp), "{above:?}");
        assert_eq!(
            r.targets(x.id),
            Err(NoTarget::Blocked(Blocked::ContainsInstalledApp))
        );
    }
    assert!(matches!(
        r.targets(d.id),
        Err(NoTarget::Blocked(Blocked::InstalledApp { .. }))
    ));

    // LocalLow: every folder is a vendor; its products are noted, the vendor counts them.
    let studio = row(&r, &low.join("Studio"));
    assert!(studio.app_link.is_none());
    let summary = studio.app_vendor.as_ref().expect("vendor summary");
    assert_eq!((summary.units, summary.no_trace), (2, 1));
    assert!(matches!(
        &row(&r, &low.join(r"Studio\GameA")).app_link,
        Some(AppLink::NoTrace { .. })
    ));
    assert!(matches!(
        &row(&r, &low.join(r"Studio\GameB")).app_link,
        Some(AppLink::Installed { .. })
    ));

    // A folder named after an installed app's publisher is a vendor too.
    let publisher = row(&r, &roaming.join("Publisher Co"));
    assert_eq!(publisher.app_vendor.as_ref().map(|s| s.units), Some(2));
    assert!(matches!(
        &row(&r, &roaming.join(r"Publisher Co\Alpha")).app_link,
        Some(AppLink::Unknown { why }) if why.contains("같은 회사")
    ));
    assert!(matches!(
        &row(&r, &roaming.join(r"Publisher Co\Beta")).app_link,
        Some(AppLink::Installed { .. })
    ));

    // No note: too small, skipped vendors, and folders a safety reason judged.
    assert!(!has_row(&r, &local.join("Small")));
    assert!(!has_row(&r, &local.join(r"Microsoft\Big")));

    // Notes never join a rule group (eng review A3), and the summary counts "설치 흔적 없음".
    for n in r.nodes.iter().filter(|n| n.app_link.is_some()) {
        assert_eq!(n.group_id, None, "{}", n.path);
    }
    let apps = r.summary.apps.as_ref().expect("apps summary");
    assert_eq!(apps.core_gap, None);
    assert_eq!(apps.no_trace_count, 2);
    assert_eq!(apps.no_trace_bytes, 300 * MIB + 20);
}

/// A rule folder keeps its rule's verdict, and a folder a safety reason judged (here a
/// repository) stays as it is: no note on top of either.
#[test]
fn apps_scan_leaves_rule_and_protected_folders_alone() {
    let fx = fixture();
    let home = fx.path().join("home");
    let npm = home.join(r"AppData\Local\npm-cache");
    let repo = home.join(r"AppData\Local\HasRepo");
    candidate(&npm, 150, &[]);
    candidate(&repo, 150, &[r".git\HEAD"]);
    age(&home);
    let r = run(&apps_cfg(&home, env_in(&home)));
    assert!(row(&r, &npm).rule_id.is_some());
    // Both are candidate places big enough for a note, and neither has one.
    assert!(r.nodes.iter().all(|n| n.app_link.is_none()));
    assert!(r
        .nodes
        .iter()
        .all(|n| !paths::same_path(Path::new(&n.path), &repo)
            || n.verdict.as_ref().unwrap().source != crate::core::rules::VerdictSource::None));
}

/// A base folder the shell does not give gets no notes; the others still do. None at all: no
/// inventory, no summary.
#[test]
fn apps_scan_without_a_base_folder_notes_nothing_there() {
    let (_fx, home, mut env) = world();
    env.folders.remove(&AppFolder::LocalAppData);
    let r = run(&apps_cfg(&home, env));
    let local = home.join(r"AppData\Local");
    assert!(r
        .nodes
        .iter()
        .filter(|n| paths::is_within(Path::new(&n.path), &local))
        .all(|n| n.app_link.is_none()));
    assert!(row(&r, &home.join(r"AppData\LocalLow\Studio\GameA"))
        .app_link
        .is_some());

    let mut none = env_in(&home);
    none.folders.clear();
    let c = apps_cfg(&home, none);
    assert!(c.apps.is_none());
    assert!(run(&c).summary.apps.is_none());
}

/// A scan that reaches no base folder collects nothing (eng review A2).
#[test]
fn apps_config_only_for_scans_that_reach_a_base() {
    let (_fx, home, _) = world();
    let data = builtin_apps().unwrap();
    let elsewhere = home.parent().unwrap().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    assert!(AppsConfig::new(&elsewhere, data.clone(), Arc::new(env_in(&home))).is_none());
    // Holding a base, or inside one.
    assert!(AppsConfig::new(&home, data.clone(), Arc::new(env_in(&home))).is_some());
    let inside = home.join(r"AppData\Local\OldGame");
    assert!(AppsConfig::new(&inside, data, Arc::new(env_in(&home))).is_some());
}

/// The inventory not ready in time: every source failed, so nothing is "설치 흔적 없음".
#[test]
fn apps_scan_inventory_timeout_says_unknown() {
    let (_fx, home, env) = world();
    let mut c = apps_cfg(&home, env);
    c.apps.as_mut().unwrap().wait = Duration::ZERO;
    let r = run(&c);
    assert!(matches!(
        &row(&r, &home.join(r"AppData\Local\OldGame")).app_link,
        Some(AppLink::Unknown { why }) if why.contains(inventory::TIMED_OUT)
    ));
    let apps = r.summary.apps.as_ref().unwrap();
    assert!(apps.core_gap.is_some());
    assert_eq!(apps.no_trace_count, 0);
    assert_bytes_add_up(&r);
}

/// The scan log keeps states and counts, never an app or folder name (plan 조심할 점 16).
#[test]
fn apps_scan_log_has_no_app_names() {
    let (_fx, home, env) = world();
    let mut r = run(&apps_cfg(&home, env));
    r.summary.root_display = "root".into();
    let line = scan_log_line(&r.summary, 0);
    assert!(line.contains("apps=[Uninstall=ok:4"), "{line}");
    assert!(line.contains("no_trace=2"), "{line}");
    for name in [
        "OldGame",
        "Installed Thing",
        "Discordish",
        "GameB",
        "Beta Suite",
        "Publisher Co",
        "Studio",
    ] {
        assert!(!line.contains(name), "{name} in {line}");
    }
}

/// The rules failed to load: nothing is selectable, and nothing gets a note either.
#[test]
fn apps_scan_rules_failed_notes_nothing() {
    let (_fx, home, env) = world();
    let mut c = apps_cfg(&home, env);
    c.rules_failed = Some("broken".into());
    let r = run(&c);
    assert!(r.nodes.iter().all(|n| n.app_link.is_none()));
}

/// Node count with and without the candidate places (plan 검증 4-1, eng review P2): the walk
/// keeps one or two levels below each base, not more.
#[test]
fn apps_scan_node_count() {
    let (_fx, home, env) = world();
    let with = run(&apps_cfg(&home, env)).nodes.len();
    let without = run(&rules_cfg(&home, &home, GIB)).nodes.len();
    println!("nodes: {without} without apps, {with} with");
    assert!(with > without);
    assert!(with <= without + 40, "{without} → {with}");
}

/// Live, read only: a scan of this PC's AppData with the real inventory. Prints counts only.
#[test]
#[ignore]
fn apps_live_scan_counts() {
    let Some(home) = paths::lookup("USERPROFILE") else {
        return;
    };
    let target = home.join("AppData");
    let mut c = rules_cfg(&target, &home, GIB);
    c.rules = Some(builtin_rules().0);
    c.protect = None;
    c.user_home = Some(home.clone());
    let without = run(&c);
    c.apps = AppsConfig::new(&target, builtin_apps().unwrap(), Arc::new(Win32AppEnv));
    let started = Instant::now();
    let with = run(&c);
    let apps = with.summary.apps.as_ref().unwrap();
    let count = |f: fn(&AppLink) -> bool| {
        with.nodes
            .iter()
            .filter(|n| n.app_link.as_ref().is_some_and(f))
            .count()
    };
    println!(
        "nodes {} → {} ({} ms); installed {} install_dir {} no_trace {} unknown {}; core_gap {}",
        without.nodes.len(),
        with.nodes.len(),
        started.elapsed().as_millis(),
        count(|l| matches!(l, AppLink::Installed { .. })),
        count(|l| matches!(l, AppLink::InstallDir { .. })),
        count(|l| matches!(l, AppLink::NoTrace { .. })),
        count(|l| matches!(l, AppLink::Unknown { .. })),
        apps.core_gap.is_some(),
    );
    // L8: the Steam client's own data folder is Steam's, not a game's (`Steam App <id>` keys).
    let steam = target.join(r"Local\Steam");
    if let Some(n) = with
        .nodes
        .iter()
        .find(|n| std::path::Path::new(&n.path) == steam)
    {
        println!("Local\\Steam: {:?}", n.app_link);
        if let Some(AppLink::Installed { name, .. } | AppLink::InstallDir { name, .. }) =
            &n.app_link
        {
            assert_eq!(crate::core::apps::names::normalize(name), "steam", "{name}");
        }
    }
}
