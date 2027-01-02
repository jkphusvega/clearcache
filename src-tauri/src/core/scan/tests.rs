//! Walk + accounting on fixtures under `C:\ClearCache_TestZone\scan-tests\` (test threshold 1 KiB).

use super::*;
use crate::core::accounting::{FileInfo, FileKey, Win32Opener};
use crate::core::testzone::{fixture, junction, write_file};
use std::fs;
use std::sync::Mutex;

const KIB: u64 = 1024;

fn cfg(root: &Path) -> ScanConfig {
    ScanConfig {
        target_id: "test".into(),
        kind: TargetKind::UserHome,
        root: root.to_path_buf(),
        root_display: root.to_string_lossy().into_owned(),
        threshold: KIB,
        max_depth: MAX_DEPTH,
        policy: PolicyContext {
            drive_root: None,
            system_root: None,
            quarantine_root: None,
        },
        accounting_roots: vec![],
        // A user folder outside every fixture: without one, accounting fails closed.
        user_home: Some(PathBuf::from(r"C:\Users\clearcache-test-nobody")),
        read_only_volume: false,
        drive_used_bytes: None,
        rules: None,
        protect: None,
        rules_failed: None,
        apps: None,
    }
}

fn walk_only(c: &ScanConfig) -> (ScanResult, AccountingPlan) {
    walk_phase(c, &SyncRootDetection::default(), &Progress::default()).expect("not cancelled")
}

fn node<'a>(r: &'a ScanResult, name: &str) -> &'a FlatNode {
    r.nodes
        .iter()
        .find(|n| n.name == name)
        .unwrap_or_else(|| panic!("no node {name}"))
}

fn children(r: &ScanResult, id: u32) -> Vec<&FlatNode> {
    r.nodes.iter().filter(|n| n.parent_id == Some(id)).collect()
}

#[test]
fn scan_sums_sizes_counts_and_mtime() {
    let fx = fixture();
    let root = fx.path();
    write_file(&root.join("big").join("a.bin"), 3000);
    write_file(&root.join("big").join("sub").join("b.bin"), 2000);
    write_file(&root.join("big").join("sub").join("c.txt"), 100);
    write_file(&root.join("top.log"), 10);

    let (r, _) = walk_only(&cfg(root));
    let rootn = &r.nodes[0];
    assert_eq!(rootn.logical_bytes, Some(5110));
    assert_eq!(rootn.files, Some(4));
    assert_eq!(r.summary.total_logical_bytes, 5110);
    assert_eq!(r.summary.files, 4);
    let big = node(&r, "big");
    assert_eq!(big.logical_bytes, Some(5100));
    assert_eq!(big.files, Some(3));
    let newest = fs::metadata(root.join("top.log"))
        .unwrap()
        .modified()
        .unwrap();
    let newest = newest
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    assert!((rootn.last_modified.unwrap() - newest).abs() <= 2);
}

#[test]
fn scan_threshold_parent_child_and_sibling_order() {
    let fx = fixture();
    let root = fx.path();
    write_file(&root.join("small").join("x"), 500); // below 1 KiB: dropped
    write_file(&root.join("mid").join("x"), 2000);
    write_file(&root.join("large").join("x"), 9000);
    write_file(&root.join("large").join("inner").join("y"), 4000);

    let (r, _) = walk_only(&cfg(root));
    let top: Vec<_> = children(&r, 0)
        .iter()
        .filter(|n| n.kind != tree::NodeKind::Rest)
        .map(|n| n.name.clone())
        .collect();
    assert_eq!(top, ["large", "mid"]);
    let large = node(&r, "large");
    let inner = node(&r, "inner");
    assert_eq!(inner.parent_id, Some(large.id));
    assert_eq!(large.logical_bytes, Some(13000));
    // Small folder still counts toward the root, in the root's rest row (D13, last sibling).
    assert_eq!(r.nodes[0].logical_bytes, Some(15500));
    let rest = children(&r, 0).last().copied().unwrap();
    assert_eq!(rest.kind, tree::NodeKind::Rest);
    assert_eq!((rest.tree_bytes, rest.item_count), (500, Some(1)));
    // `large` has a row below it, so its own file goes to its rest row.
    let large_rest = children(&r, large.id).last().copied().unwrap();
    assert_eq!(
        (large_rest.kind, large_rest.tree_bytes),
        (tree::NodeKind::Rest, 9000)
    );
}

#[test]
fn scan_does_not_follow_junctions() {
    let fx = fixture();
    let root = fx.path().join("scanned");
    let outside = fx.path().join("outside");
    write_file(&outside.join("huge.bin"), 50_000);
    write_file(&root.join("real").join("f"), 2000);
    junction(&root.join("link"), &outside);

    let (r, _) = walk_only(&cfg(&root));
    assert_eq!(r.nodes[0].logical_bytes, Some(2000));
    assert!(r.nodes.iter().all(|n| n.name != "link"));
}

#[test]
fn scan_top_exts_merged_and_limited() {
    let fx = fixture();
    let root = fx.path();
    write_file(&root.join("d").join("a.bin"), 5000);
    write_file(&root.join("d").join("s").join("b.BIN"), 1000);
    for (i, ext) in ["txt", "log", "json", "csv", "md", "xml"]
        .iter()
        .enumerate()
    {
        write_file(&root.join("d").join(format!("f.{ext}")), 100 + i);
    }
    let (r, _) = walk_only(&cfg(root));
    let d = node(&r, "d");
    assert_eq!(d.top_exts.len(), 5);
    assert_eq!(d.top_exts[0].ext, ".bin");
    assert_eq!(d.top_exts[0].bytes, 6000);
    assert_eq!(d.top_exts[1].ext, ".xml");
}

#[test]
fn scan_cancel_during_walk() {
    let fx = fixture();
    write_file(&fx.path().join("a").join("b"), 10);
    let p = Progress::default();
    p.cancel();
    assert!(walk_phase(&cfg(fx.path()), &SyncRootDetection::default(), &p).is_none());
}

#[test]
fn scan_depth_600_skips_beyond_512_without_crash() {
    let fx = fixture();
    let mut deep = fx.path().to_path_buf();
    for _ in 0..600 {
        deep.push("d");
    }
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("leaf"), b"x").unwrap();

    let (r, _) = walk_only(&cfg(fx.path()));
    assert_eq!(r.summary.skipped_count, 1);
    assert_eq!(r.skipped[0].reason, walk::REASON_TOO_DEEP);
    assert!(r.nodes[0].partial);
    assert_eq!(r.nodes[0].skipped_descendants, 1);
    // Cleanup of a 600-deep tree: TempDir's remove_dir_all handles long paths.
}

#[test]
fn scan_depth_600_inside_accounting_scope_without_crash() {
    let fx = fixture();
    let cache = fx.path().join("uvcache");
    write_file(&cache.join("top.whl"), 2000);
    let mut deep = cache.clone();
    for _ in 0..600 {
        deep.push("d");
    }
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("leaf"), b"x").unwrap();
    let mut c = cfg(fx.path());
    c.accounting_roots = vec![cache];
    let r = scan_blocking(
        &c,
        &SyncRootDetection::default(),
        &Win32Opener,
        &Progress::default(),
    )
    .unwrap();
    assert_eq!(node(&r, "uvcache").accounting, AccountingState::Done);
    assert_eq!(r.summary.accounting_status, PhaseStatus::Complete);
}

#[test]
fn scan_partial_propagates_to_every_ancestor() {
    let fx = fixture();
    let root = fx.path();
    write_file(&root.join("a").join("b").join("f"), 3000);
    let locked = root.join("a").join("b").join("locked");
    let locked2 = root.join("a").join("locked2");
    fs::create_dir_all(&locked).unwrap();
    fs::create_dir_all(&locked2).unwrap();
    for d in [&locked, &locked2] {
        let out = std::process::Command::new("icacls")
            .arg(d)
            .args(["/deny", "*S-1-1-0:(RD)"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }

    let (r, _) = walk_only(&cfg(root));
    for d in [&locked, &locked2] {
        let _ = std::process::Command::new("icacls")
            .arg(d)
            .args(["/remove:d", "*S-1-1-0"])
            .output();
    }
    let b = node(&r, "b");
    let a = node(&r, "a");
    assert!(b.partial && b.skipped_descendants == 1, "{b:?}");
    assert!(a.partial && a.skipped_descendants == 2, "{a:?}");
    assert!(r.nodes[0].partial && r.nodes[0].skipped_descendants == 2);
    assert_eq!(r.summary.skipped_count, 2);
}

#[test]
fn scan_system_mapping_on_fake_drive_root() {
    let fx = fixture();
    let root = fx.path();
    let win = root.join("Windows");
    write_file(&win.join("WinSxS").join("x.dll"), 4000);
    write_file(&win.join("System32").join("y.dll"), 9000);
    write_file(
        &win.join("SoftwareDistribution")
            .join("Download")
            .join("u.cab"),
        2000,
    );
    write_file(
        &win.join("SoftwareDistribution")
            .join("DataStore")
            .join("d.edb"),
        2000,
    );
    write_file(&win.join("MEMORY.DMP"), 10);
    write_file(&win.join("explorer.exe"), 3000);
    write_file(&root.join("Program Files").join("App").join("a.exe"), 100);
    write_file(&root.join("ProgramData").join("p"), 5000);
    write_file(&root.join("pagefile.sys"), 50);
    write_file(&root.join("ClearCache_Quarantine").join("q"), 7000);

    let mut c = cfg(root);
    c.kind = TargetKind::Drive;
    c.policy = PolicyContext {
        drive_root: Some(root.to_path_buf()),
        system_root: Some(win.clone()),
        quarantine_root: None,
    };
    let (r, _) = walk_only(&c);

    let w = node(&r, "Windows");
    assert_eq!(w.tag, Some(policy::TAG_SYSTEM));
    // Measured: WinSxS 4000 + Download 2000 + MEMORY.DMP 10. System32, DataStore, loose files are not.
    assert_eq!(w.logical_bytes, Some(6010));
    let other = node(&r, "기타 Windows");
    assert_eq!(other.logical_bytes, None);
    assert_eq!(other.parent_id, Some(w.id));
    assert_eq!(node(&r, "MEMORY.DMP").logical_bytes, Some(10));
    assert!(node(&r, "Download").logical_bytes == Some(2000));
    assert_eq!(node(&r, "기타 (측정 안 함)").logical_bytes, None);
    // Pinned regardless of the 1 KiB threshold.
    let pf = node(&r, "Program Files");
    assert_eq!(
        (pf.tag, pf.logical_bytes),
        (Some(policy::TAG_SYSTEM_APPS), Some(100))
    );
    assert_eq!(node(&r, "ProgramData").logical_bytes, None);
    assert_eq!(node(&r, "pagefile.sys").logical_bytes, Some(50));
    assert!(r.nodes.iter().all(|n| n.name != "ClearCache_Quarantine"));
    assert_eq!(r.nodes[0].logical_bytes, Some(6010 + 100 + 50));
}

#[test]
fn scan_two_phase_walk_result_first_then_updates_by_node_id() {
    let fx = fixture();
    let root = fx.path();
    let cache = root.join("uvcache");
    write_file(&cache.join("pkg").join("a.whl"), 3000);
    write_file(&cache.join("b.whl"), 2000);
    let mut c = cfg(root);
    c.accounting_roots = vec![cache.clone()];

    let sync = SyncRootDetection::default();
    let progress = Progress::default();
    let (mut result, plan) = walk_phase(&c, &sync, &progress).unwrap();
    // Walk result exists before accounting: allow-listed nodes are pending.
    let cache_id = node(&result, "uvcache").id;
    let pkg_id = node(&result, "pkg").id;
    assert_eq!(
        result.nodes[cache_id as usize].accounting,
        AccountingState::Pending
    );
    assert_eq!(result.nodes[0].accounting, AccountingState::None);
    assert_eq!(result.summary.accounting_status, PhaseStatus::Running);
    assert_eq!(plan.scopes.len(), 1);

    let mut updates = Vec::new();
    assert!(accounting_phase(
        &plan,
        &Win32Opener,
        &sync,
        &progress,
        &mut |u| updates.push(u)
    ));
    let ids: Vec<_> = updates.iter().map(|u| u.node_id).collect();
    assert_eq!(ids, [cache_id, pkg_id]);
    for u in &updates {
        result.apply(u);
    }
    result.finish_accounting(true, 5);
    assert_eq!(
        result.nodes[cache_id as usize].accounting,
        AccountingState::Done
    );
    assert!(result.nodes[cache_id as usize].exclusive_bytes.unwrap() >= 5000);
    assert!(result.nodes[pkg_id as usize].exclusive_bytes.unwrap() >= 3000);
    assert_eq!(result.summary.accounting_status, PhaseStatus::Complete);
}

#[test]
fn scan_accounting_cancel_keeps_walk_result() {
    let fx = fixture();
    let root = fx.path();
    let cache = root.join("uvcache");
    write_file(&cache.join("a.whl"), 3000);
    let mut c = cfg(root);
    c.accounting_roots = vec![cache];
    let sync = SyncRootDetection::default();
    let progress = Progress::default();
    let (mut result, plan) = walk_phase(&c, &sync, &progress).unwrap();
    progress.cancel();
    let mut n = 0;
    let done = accounting_phase(&plan, &Win32Opener, &sync, &progress, &mut |_| n += 1);
    assert!(!done);
    result.finish_accounting(done, 1);
    let cache = node(&result, "uvcache");
    assert_eq!(cache.accounting, AccountingState::Cancelled);
    assert_eq!(cache.logical_bytes, Some(3000));
    assert_eq!(result.summary.accounting_status, PhaseStatus::Cancelled);
}

#[test]
fn scan_sync_root_nodes_marked_and_excluded_from_accounting() {
    let fx = fixture();
    let root = fx.path();
    let od = root.join("OneDrive");
    write_file(&od.join("uvcache").join("a.whl"), 3000);
    let mut c = cfg(root);
    c.accounting_roots = vec![od.join("uvcache")];
    let sync = SyncRootDetection::with_roots(vec![od.clone()]);
    let (r, plan) = walk_phase(&c, &sync, &Progress::default()).unwrap();
    assert!(node(&r, "OneDrive").in_sync_root);
    assert!(!r.nodes[0].in_sync_root);
    assert_eq!(node(&r, "uvcache").accounting, AccountingState::Unverified);
    assert!(plan.scopes.is_empty());
}

/// M4 T0: a folder holding a marker (`.stfolder`) is a sync root found by the walk: it and
/// everything below are marked, the summary lists it under "markers", and accounting does not
/// open files there.
#[test]
fn scan_marker_root_marked_and_excluded_from_accounting() {
    let fx = fixture();
    let root = fx.path();
    let st = root.join("Sync");
    fs::create_dir_all(st.join(".stfolder")).unwrap();
    write_file(&st.join("uvcache").join("a.whl"), 3000);
    write_file(&root.join("plain").join("b.whl"), 3000);
    let mut c = cfg(root);
    c.accounting_roots = vec![st.join("uvcache"), root.join("plain")];
    let (r, plan) = walk_only(&c);
    assert!(node(&r, "Sync").in_sync_root);
    assert!(node(&r, "uvcache").in_sync_root);
    assert!(!node(&r, "plain").in_sync_root);
    assert!(!r.nodes[0].in_sync_root);
    assert_eq!(node(&r, "uvcache").accounting, AccountingState::Unverified);
    assert_eq!(node(&r, "plain").accounting, AccountingState::Pending);
    assert_eq!(plan.scopes.len(), 1);
    let det = &r.summary.sync_root_detection;
    let markers = det.sources.iter().find(|s| s.source == "markers").unwrap();
    assert_eq!((markers.found, markers.succeeded), (1, true));
    assert!(det.contains(&st.join("uvcache")));
}

/// M4 T0: a scan that starts inside a marked folder sees no marker in its own listings; the
/// folder above is checked instead.
#[test]
fn scan_root_inside_marker_root_is_marked() {
    let fx = fixture();
    let db = fx.path().join("Dropbox");
    write_file(&db.join(".dropbox"), 10);
    write_file(&db.join("inner").join("x.bin"), 2000);
    let (r, _) = walk_only(&cfg(&db.join("inner")));
    assert!(r.nodes[0].in_sync_root);
    let det = &r.summary.sync_root_detection;
    assert!(det.contains(&db));
}

/// Fails the test if the opener is ever called.
struct NeverOpen(Mutex<u32>);
impl crate::core::accounting::FileOpener for NeverOpen {
    fn open_info(&self, _: &Path) -> Result<FileInfo, String> {
        *self.0.lock().unwrap() += 1;
        Ok(FileInfo {
            key: FileKey {
                volume: 0,
                index: 0,
            },
            links: 1,
            end_of_file: 0,
            disk_bytes: 0,
        })
    }
}

#[test]
fn scan_sync_detection_all_failed_skips_user_home_accounting() {
    use syncroots::SyncRootSource;
    struct Broken;
    impl SyncRootSource for Broken {
        fn name(&self) -> &'static str {
            "broken"
        }
        fn read(&self) -> Result<Vec<PathBuf>, String> {
            Err("denied".into())
        }
    }
    let fx = fixture();
    let root = fx.path();
    let cache = root.join("home").join("uvcache");
    let outside = root.join("sys").join("winsxs");
    write_file(&cache.join("a.whl"), 3000);
    write_file(&outside.join("b.dll"), 3000);
    let mut c = cfg(root);
    c.user_home = Some(root.join("home"));
    c.accounting_roots = vec![cache, outside];

    let sync = SyncRootDetection::detect(&[Box::new(Broken), Box::new(Broken)]);
    assert!(sync.all_failed);
    let progress = Progress::default();
    let (r, plan) = walk_phase(&c, &sync, &progress).unwrap();
    assert_eq!(node(&r, "uvcache").accounting, AccountingState::Unverified);
    assert_eq!(node(&r, "winsxs").accounting, AccountingState::Pending);
    assert!(r.summary.sync_root_detection.partial_failure);

    let spy = NeverOpen(Mutex::new(0));
    accounting_phase(&plan, &spy, &sync, &progress, &mut |_| {});
    assert_eq!(
        *spy.0.lock().unwrap(),
        1,
        "only the file outside the user folder is opened"
    );
}

/// D11: when every sync-root source fails, the scan log line names each source with its
/// reason (line breaks in a reason are flattened so the log stays one line per scan).
#[test]
fn scan_log_line_names_every_failed_sync_source() {
    use syncroots::SyncRootSource;
    struct Broken(&'static str, &'static str);
    impl SyncRootSource for Broken {
        fn name(&self) -> &'static str {
            self.0
        }
        fn read(&self) -> Result<Vec<PathBuf>, String> {
            Err(self.1.into())
        }
    }
    let fx = fixture();
    write_file(&fx.path().join("a.bin"), 10);
    let sync = SyncRootDetection::detect(&[
        Box::new(Broken("registry", "access denied")),
        Box::new(Broken("onedrive", "bad\r\nvalue")),
        Box::new(Broken("env", "not set")),
    ]);
    assert!(sync.all_failed);
    let (r, _) = walk_phase(&cfg(fx.path()), &sync, &Progress::default()).unwrap();
    let line = scan_log_line(&r.summary, 42);
    assert!(line.starts_with("ts=42 target=test "), "{line}");
    assert!(line.contains(" file_id_ms="), "M4 D5 cost: {line}");
    assert!(
        line.ends_with('\n') && line.matches('\n').count() == 1,
        "{line:?}"
    );
    for part in [
        "registry=ERR(access denied)",
        "onedrive=ERR(bad  value)",
        "env=ERR(not set)",
    ] {
        assert!(line.contains(part), "{part} in {line}");
    }
}

#[test]
fn scan_unaccounted_bytes_clamps_at_zero() {
    assert_eq!(unaccounted_bytes(100, 30), 70);
    assert_eq!(unaccounted_bytes(100, 130), 0);
}

#[test]
fn scan_result_json_shape() {
    let fx = fixture();
    write_file(&fx.path().join("d").join("f"), 2000);
    let r = scan_blocking(
        &cfg(fx.path()),
        &SyncRootDetection::default(),
        &Win32Opener,
        &Progress::default(),
    )
    .unwrap();
    let v = serde_json::to_value(&r).unwrap();
    for k in ["summary", "nodes", "groups", "skipped"] {
        assert!(v.get(k).is_some(), "{k}");
    }
    for k in [
        "generation",
        "target_id",
        "root_display",
        "total_logical_bytes",
        "files",
        "elapsed_ms",
        "accounting_ms",
        "accounting_status",
        "skipped_count",
        "cloud_only_files",
        "drive_used_bytes",
        "unaccounted_bytes",
        "sync_root_detection",
        "threshold_bytes",
        "categories",
        "rules_failed",
        "protection_unresolved",
    ] {
        assert!(v["summary"].get(k).is_some(), "summary.{k}");
    }
    for k in [
        "id",
        "parent_id",
        "path",
        "name",
        "logical_bytes",
        "files",
        "exclusive_bytes",
        "shared_bytes",
        "unverified_files",
        "unverified_bytes",
        "vanished_roots",
        "accounting_failure",
        "accounting",
        "partial",
        "skipped_descendants",
        "top_exts",
        "last_modified",
        "tag",
        "is_file",
        "is_link",
        "in_sync_root",
        "read_only_volume",
        "kind",
        "tree_bytes",
        "in_tree",
        "rule_id",
        "group_id",
        "verdict",
        "category",
        "blocked",
        "item_count",
    ] {
        assert!(v["nodes"][0].get(k).is_some(), "node.{k}");
    }
    assert_eq!(v["summary"]["accounting_status"], "not_needed");
}

// --- Security audit (2026-11-12): the M2 scanner had the same plain-path reads ---

/// Audit 1·9: a folder named `evil.` is listed, but a plain-path read of it opens `evil`.
/// Its bytes must be counted by the walk and by accounting, not swapped for the sibling's.
#[test]
fn audit_01_scan_reads_odd_names_through_verbatim_paths() {
    use crate::core::testzone::{odd_dir, write_verbatim};
    let fx = fixture();
    let root = fx.path();
    let cache = root.join("uvcache");
    odd_dir(&cache.join("evil."));
    write_verbatim(&cache.join("evil.").join("hidden.bin"), 3000);
    odd_dir(&cache.join("evil")); // empty decoy that a plain read would open instead
    odd_dir(&cache.join("space "));
    write_verbatim(&cache.join("space ").join("s.bin"), 2000);
    let mut c = cfg(root);
    c.accounting_roots = vec![cache.clone()];

    let sync = SyncRootDetection::default();
    let progress = Progress::default();
    let (mut r, plan) = walk_phase(&c, &sync, &progress).unwrap();
    assert_eq!(r.nodes[0].logical_bytes, Some(5000));
    assert_eq!(r.summary.skipped_count, 0);
    let mut updates = Vec::new();
    assert!(accounting_phase(
        &plan,
        &Win32Opener,
        &sync,
        &progress,
        &mut |u| updates.push(u)
    ));
    for u in &updates {
        r.apply(u);
    }
    let cache_id = node(&r, "uvcache").id as usize;
    assert!(
        r.nodes[cache_id].exclusive_bytes.unwrap() >= 5000,
        "{:?}",
        r.nodes[cache_id]
    );
}

/// Audit 1·9: paths past MAX_PATH are read, not skipped.
#[test]
fn audit_01_scan_reads_past_max_path() {
    use crate::core::testzone::write_verbatim;
    let fx = fixture();
    let root = fx.path();
    let mut deep = root.join("deep");
    while deep.to_string_lossy().len() < 300 {
        deep = deep.join("a-fairly-long-folder-name");
    }
    write_verbatim(&deep.join("f.bin"), 4000);
    let (r, _) = walk_only(&cfg(root));
    assert_eq!(r.nodes[0].logical_bytes, Some(4000));
    assert_eq!(r.summary.skipped_count, 0);
}

/// Audit 3: without a user folder there is no telling what lies inside it; accounting fails
/// closed instead of opening files that may sit in an undetected sync root.
#[test]
fn audit_03_scan_without_user_folder_skips_accounting() {
    let fx = fixture();
    let root = fx.path();
    let cache = root.join("uvcache");
    write_file(&cache.join("a.whl"), 3000);
    let mut c = cfg(root);
    c.user_home = None;
    c.accounting_roots = vec![cache];
    let (r, plan) = walk_only(&c);
    assert_eq!(node(&r, "uvcache").accounting, AccountingState::Unverified);
    assert!(plan.scopes.is_empty());
}

/// Audit 13: the scan finds Windows through the OS, not `%SystemRoot%`.
#[test]
fn audit_13_scan_config_system_root_from_the_os() {
    let t = crate::core::targets::user_home_target(PathBuf::from(r"C:\Users\x"));
    let c = ScanConfig::for_target(&t, KIB);
    assert_eq!(c.policy.system_root, crate::core::paths::windows_dir());
}

// --- 2nd audit (2026-11-12) ---

/// D1: `\\?\` is for reading only; node paths stay plain, as the UI shows them.
#[test]
fn audit2_d1_node_paths_are_plain() {
    let fx = fixture();
    let root = fx.path();
    write_file(&root.join("w").join("sub").join("f.bin"), 4 * KIB as usize);
    write_file(&root.join("w").join("g.bin"), 4 * KIB as usize);
    let (r, _) = walk_only(&cfg(root));
    assert!(r.nodes.len() > 1, "{:?}", r.nodes);
    for n in &r.nodes {
        // Rest rows have no path of their own (T5 fix review).
        if n.kind == tree::NodeKind::Rest {
            assert!(n.path.is_empty(), "{}", n.path);
            continue;
        }
        assert!(!n.path.starts_with(r"\\?\"), "{}", n.path);
        assert!(Path::new(&n.path).starts_with(root), "{}", n.path);
    }
    assert!(r
        .nodes
        .iter()
        .any(|n| n.path == root.join("w").join("sub").to_string_lossy()));
}

/// C2: every sync source failed and the user folder is written with `..`: compared in the
/// normalized form, the user folder still blocks accounting inside it.
#[test]
fn audit2_c2_user_folder_with_dotdot_blocks_accounting() {
    use syncroots::SyncRootSource;
    struct Broken;
    impl SyncRootSource for Broken {
        fn name(&self) -> &'static str {
            "broken"
        }
        fn read(&self) -> Result<Vec<PathBuf>, String> {
            Err("denied".into())
        }
    }
    let fx = fixture();
    let root = fx.path();
    let cache = root.join("home").join("uvcache");
    write_file(&cache.join("a.whl"), 3000);
    let mut c = cfg(root);
    c.user_home = Some(root.join("home").join("..").join("home"));
    c.accounting_roots = vec![cache];
    let sync = SyncRootDetection::detect(&[Box::new(Broken)]);
    assert!(sync.all_failed);
    let (r, plan) = walk_phase(&c, &sync, &Progress::default()).unwrap();
    assert_eq!(node(&r, "uvcache").accounting, AccountingState::Unverified);
    assert!(plan.scopes.is_empty());
}

/// Focused review 4 (M2 regression): a sync root whose real name ends in a dot is marked and
/// kept out of accounting, as it was before the roots were stored in comparison form.
#[test]
fn review_4_sync_root_named_with_trailing_dot_is_marked() {
    use crate::core::testzone::{odd_dir, write_verbatim};
    let fx = fixture();
    let root = fx.path();
    let od = root.join("od").join("root.");
    odd_dir(&od);
    write_verbatim(&od.join("doc.bin"), 4 * KIB as usize);
    let mut c = cfg(root);
    c.accounting_roots = vec![root.join("od")];
    let sync = SyncRootDetection::with_roots(vec![od.clone()]);
    let (r, plan) = walk_phase(&c, &sync, &Progress::default()).unwrap();
    let n = node(&r, "root.");
    assert!(n.in_sync_root, "{n:?}");
    assert_eq!(n.accounting, AccountingState::Unverified);
    assert!(plan
        .scopes
        .iter()
        .all(|s| s.nodes.iter().all(|n| !n.path.ends_with("root."))
            && s.roots.iter().all(|r| !r.path.ends_with("root."))));
}

// ===== M3 T4: rule matching, stops and protection facts in the walk =====

pub(crate) mod t4 {
    use super::*;
    use crate::core::protect::{ProtectContext, Protection, Reason, Stop};
    use crate::core::rules::pattern::RuleMatcher;
    use crate::core::rules::source::{BuiltinRules, RuleSource};
    use crate::core::rules::{Grade, Rule, RuleOrigin};
    use std::sync::Arc;
    use walk::{walk, TreeNode};

    /// A user folder inside the fixture, and the environment that points at it.
    pub(crate) fn env_for(home: &Path) -> impl Fn(&str) -> Option<PathBuf> + Clone {
        let home = home.to_path_buf();
        move |k: &str| {
            let v = match k {
                "USERPROFILE" => home.clone(),
                "LOCALAPPDATA" => home.join(r"AppData\Local"),
                "APPDATA" => home.join(r"AppData\Roaming"),
                "ProgramFiles" => home.parent()?.join("pf"),
                "ProgramFiles(x86)" => home.parent()?.join("pf86"),
                "SystemRoot" => crate::core::paths::windows_dir()?,
                _ => return None,
            };
            Some(v)
        }
    }

    fn user_rule(id: &str, pattern: &str, grade: Grade) -> Rule {
        let mut r = crate::core::rules::testenv::rule(id, pattern, grade);
        r.source = RuleOrigin::User;
        r
    }

    struct Scan {
        root: TreeNode,
        rules: Arc<RuleMatcher>,
    }

    impl Scan {
        fn node(&self, path: &Path) -> &TreeNode {
            fn find<'a>(n: &'a TreeNode, p: &Path) -> Option<&'a TreeNode> {
                if crate::core::paths::same_path(&n.path, p) {
                    return Some(n);
                }
                n.children.iter().find_map(|c| find(c, p))
            }
            find(&self.root, path).unwrap_or_else(|| panic!("no node {path:?}"))
        }

        fn has_node(&self, path: &Path) -> bool {
            fn find(n: &TreeNode, p: &Path) -> bool {
                crate::core::paths::same_path(&n.path, p) || n.children.iter().any(|c| find(c, p))
            }
            find(&self.root, path)
        }

        fn rule_id(&self, path: &Path) -> Option<&str> {
            self.node(path).rule.map(|i| self.rules.rule(i).id.as_str())
        }

        fn has_rule_below(&self, path: &Path) -> bool {
            fn any(n: &TreeNode) -> bool {
                n.rule.is_some() || n.children.iter().any(any)
            }
            self.node(path).children.iter().any(any)
        }
    }

    fn scan(root: &Path, home: &Path, threshold: u64, extra: Vec<Rule>) -> Scan {
        let env = env_for(home);
        let mut rules = BuiltinRules::embedded().rules().unwrap().rules;
        rules.extend(extra);
        let matcher = Arc::new(RuleMatcher::new(&rules, &env));
        let ctx = ProtectContext::new(env, &SyncRootDetection::with_roots(Vec::new()));
        let wcfg = WalkConfig {
            threshold,
            max_depth: MAX_DEPTH,
            policy: PolicyContext {
                drive_root: None,
                system_root: None,
                quarantine_root: None,
            },
            rules: Some(matcher.clone()),
            protect: Some(Arc::new(ctx)),
            apps: None,
        };
        let out = walk(root, "root", &wcfg, &Progress::default()).expect("not cancelled");
        Scan {
            root: out.root,
            rules: matcher,
        }
    }

    fn has(n: &TreeNode, p: Protection) -> bool {
        n.protections.iter().any(|x| x == p)
    }

    /// D3: `package.json` sorts after `node_modules`; matching waits for the whole listing.
    #[test]
    fn t4_rules_match_after_the_whole_listing() {
        let fx = fixture();
        let root = fx.path();
        let proj = root.join("proj");
        write_file(&proj.join(r"node_modules\pkg\index.js"), 100);
        write_file(&proj.join("package.json"), 10);
        let s = scan(root, &root.join("home"), 0, vec![]);
        let nm = proj.join("node_modules");
        assert_eq!(s.rule_id(&nm), Some("node-modules"));
        assert_eq!(s.node(&nm).stop, Some(Stop::Bounded));
        assert!(
            s.node(&nm).children.is_empty(),
            "nothing below a stopping rule folder"
        );
        assert_eq!(s.node(&nm).logical, Some(100), "sizes still measured below");
        assert!(!s.has_node(&nm.join("pkg")));
    }

    /// D9: a user-data rule (Downloads) only labels and the walk goes on; a safe rule below it
    /// stops; nothing below that becomes a node, even a rule-shaped folder.
    #[test]
    fn t4_d9_downloads_continues_and_safe_rules_stop() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let dl = home.join("Downloads");
        write_file(&dl.join(r"proj\package.json"), 10);
        write_file(&dl.join(r"proj\node_modules\x\Cargo.toml"), 10);
        write_file(&dl.join(r"proj\node_modules\x\target\a.bin"), 10);
        write_file(&dl.join(r"stuff\a.bin"), 10);
        write_file(&dl.join(r"repo\.git\HEAD"), 10);
        write_file(&dl.join(r"repo\src\main.rs"), 10);
        let s = scan(root, &home, 0, vec![]);
        assert_eq!(s.rule_id(&dl), Some("downloads"));
        assert_eq!(s.node(&dl).stop, None);
        assert_eq!(s.rule_id(&dl.join("stuff")), None);
        let nm = dl.join(r"proj\node_modules");
        assert_eq!(s.rule_id(&nm), Some("node-modules"));
        assert!(!s.has_node(&nm.join(r"x\target")));
        assert!(s.node(&dl.join("repo")).repo_root);
        assert!(s.node(&dl).contains_repo);
        assert!(s.node(&dl.join(r"repo\src")).in_repo);
        assert!(!s.node(&dl.join("stuff")).in_repo);
    }

    /// D9 for user rules: a user-data rule goes on, a safe one stops (without bounding, D12).
    #[test]
    fn t4_user_rules_follow_the_same_stop_rule() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let projects = home.join("Projects");
        write_file(&projects.join(r"a\package.json"), 10);
        write_file(&projects.join(r"a\node_modules\i.js"), 10);
        write_file(&projects.join(r"b\.cache\deep\c.bin"), 10);
        let extra = vec![
            user_rule("p", r"%USERPROFILE%\Projects", Grade::UserData),
            user_rule("c", r"**\.cache", Grade::Safe),
        ];
        let s = scan(root, &home, 0, extra);
        assert_eq!(s.rule_id(&projects), Some("p"));
        assert_eq!(s.node(&projects).stop, None);
        assert_eq!(
            s.rule_id(&projects.join(r"a\node_modules")),
            Some("node-modules")
        );
        let cache = projects.join(r"b\.cache");
        assert_eq!(s.rule_id(&cache), Some("c"));
        assert_eq!(s.node(&cache).stop, Some(Stop::Walk));
        assert!(!s.has_node(&cache.join("deep")));
    }

    /// `.git` inside a rule folder is no repository and goes nowhere; the project's own is.
    #[test]
    fn t4_git_inside_a_rule_folder_is_not_a_repo() {
        let fx = fixture();
        let root = fx.path();
        let proj = root.join("proj");
        write_file(&proj.join("package.json"), 10);
        write_file(&proj.join(r"node_modules\dep\.git\HEAD"), 10);
        let s = scan(root, &root.join("home"), 0, vec![]);
        assert!(!s.node(&proj).contains_repo);
        assert!(!s.node(&proj).repo_root);
        assert!(!s.node(&proj.join("node_modules")).repo_root);

        write_file(&proj.join(r".git\HEAD"), 10);
        let s = scan(root, &root.join("home"), 0, vec![]);
        assert!(s.node(&proj).repo_root);
        assert!(s.node(&proj.join("node_modules")).in_repo);
        assert!(s.root.contains_repo);
    }

    /// S2 with the D12 boundary, as `check_item` draws it: credential findings stop at a
    /// built-in stopping folder; other reasons and user rule folders do not stop them.
    #[test]
    fn t4_protection_lifts_with_the_d12_boundary() {
        let fx = fixture();
        let root = fx.path();
        let kdbx = Reason::CredentialFile { name: ".kdbx" };
        write_file(&root.join(r"plain\secrets\db.kdbx"), 10);
        write_file(&root.join(r"js\package.json"), 10);
        write_file(&root.join(r"js\node_modules\pkg\test\db.kdbx"), 10);
        write_file(&root.join(r"both\package.json"), 10);
        write_file(&root.join(r"both\node_modules\db.kdbx"), 10);
        write_file(&root.join(r"both\node_modules\pkg\disk.vhdx"), 10);
        write_file(&root.join(r"user\.cache\db.kdbx"), 10);
        let extra = vec![user_rule("c", r"**\.cache", Grade::Safe)];
        let s = scan(root, &root.join("home"), 0, extra);

        assert!(has(
            s.node(&root.join(r"plain\secrets")),
            Protection::Self_(kdbx.clone())
        ));
        assert!(has(
            s.node(&root.join("plain")),
            Protection::Contains(kdbx.clone())
        ));
        // Bounded by the built-in `node_modules`.
        assert!(has(
            s.node(&root.join(r"js\node_modules")),
            Protection::Contains(kdbx.clone())
        ));
        assert!(s.node(&root.join("js")).protections.is_empty());
        // B1 end to end: the credential stops, the disk goes on.
        let both = s.node(&root.join("both"));
        assert!(has(both, Protection::Contains(Reason::VirtualDisk)));
        assert!(!has(both, Protection::Contains(kdbx.clone())));
        // A user rule folder draws no boundary.
        assert!(has(
            s.node(&root.join("user")),
            Protection::Contains(kdbx.clone())
        ));
        // The scan root holds everything that crossed.
        assert!(has(&s.root, Protection::Contains(kdbx)));
    }

    /// Unreadable folders block their whole ancestry, also across a rule folder.
    #[test]
    fn t4_unreadable_folders_block_upward() {
        let fx = fixture();
        let root = fx.path();
        write_file(&root.join(r"js\package.json"), 10);
        write_file(&root.join(r"js\node_modules\pkg\i.js"), 10);
        write_file(&root.join(r"plain\locked\a.txt"), 10);
        let _a = crate::core::testzone::deny_list(&root.join(r"js\node_modules\pkg"));
        let _b = crate::core::testzone::deny_list(&root.join(r"plain\locked"));
        let s = scan(root, &root.join("home"), 0, vec![]);
        let unreadable = Protection::Contains(Reason::Unreadable);
        assert!(has(
            s.node(&root.join(r"js\node_modules")),
            unreadable.clone()
        ));
        assert!(has(s.node(&root.join("js")), unreadable.clone()));
        assert!(has(s.node(&root.join(r"plain\locked")), unreadable.clone()));
        assert!(has(s.node(&root.join("plain")), unreadable.clone()));
        assert!(has(&s.root, unreadable));
    }

    /// Focused review (required): below a folder holding `node.exe` no rule matches at any
    /// depth, so `C:\nodejs\node_modules\npm\node_modules` is no rule node, and findings there
    /// are not bounded.
    #[test]
    fn t4_node_install_root_matches_no_rules() {
        let fx = fixture();
        let root = fx.path();
        let nodejs = root.join(r"tools\nodejs");
        write_file(&nodejs.join("node.exe"), 10);
        write_file(&nodejs.join(r"node_modules\npm\package.json"), 10);
        write_file(&nodejs.join(r"node_modules\npm\node_modules\x\i.js"), 10);
        write_file(&nodejs.join(r"node_modules\npm\node_modules\y\db.kdbx"), 10);
        let s = scan(root, &root.join("home"), 0, vec![]);
        assert_eq!(s.rule_id(&nodejs.join("node_modules")), None);
        assert_eq!(
            s.rule_id(&nodejs.join(r"node_modules\npm\node_modules")),
            None
        );
        assert!(!s.has_rule_below(&nodejs));
        assert!(has(
            s.node(&nodejs),
            Protection::Contains(Reason::CredentialFile { name: ".kdbx" })
        ));
    }

    fn filetime(t: std::time::SystemTime) -> u64 {
        let d = t.duration_since(std::time::UNIX_EPOCH).unwrap();
        (d.as_secs() + 11_644_473_600) * 10_000_000 + u64::from(d.subsec_nanos()) / 100
    }

    fn set_times(path: &Path, created: std::time::SystemTime, modified: std::time::SystemTime) {
        use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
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

    /// D10: the touch time is the latest creation or write of the folder and everything in it.
    #[test]
    fn t4_latest_touch_counts_creation_and_folder_times() {
        use std::time::{Duration, SystemTime};
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_577_836_800); // 2020-01-01
        let fx = fixture();
        let root = fx.path();
        // Everything old.
        let a = root.join("old");
        write_file(&a.join("f.txt"), 10);
        set_times(&a.join("f.txt"), old, old);
        set_times(&a, old, old);
        // Written long ago, but created (copied, extracted) just now.
        let b = root.join("copied");
        write_file(&b.join("f.txt"), 10);
        set_times(&b.join("f.txt"), SystemTime::now(), old);
        set_times(&b, old, old);
        // Old files in a folder that was itself just written.
        let c = root.join("touched");
        write_file(&c.join("f.txt"), 10);
        set_times(&c.join("f.txt"), old, old);
        set_times(&c, old, SystemTime::now());
        let recent = filetime(SystemTime::now() - Duration::from_secs(3600));
        let s = scan(root, &root.join("home"), 0, vec![]);
        assert!(s.node(&a).latest_touch < filetime(old + Duration::from_secs(60)));
        assert!(s.node(&b).latest_touch > recent);
        assert!(s.node(&c).latest_touch > recent);
    }

    #[test]
    fn t4_mail_bytes_are_exact() {
        let fx = fixture();
        let root = fx.path();
        write_file(&root.join(r"mail\a.pst"), 3000);
        write_file(&root.join(r"mail\old\b.OST"), 2000);
        write_file(&root.join(r"mail\c.txt"), 500);
        let s = scan(root, &root.join("home"), 0, vec![]);
        assert_eq!(s.node(&root.join("mail")).mail_bytes, 5000);
        assert_eq!(s.root.mail_bytes, 5000);
    }

    /// D3: rule nodes and their ancestors stay in the tree under the size threshold; other
    /// small folders do not.
    #[test]
    fn t4_rule_nodes_and_ancestors_stay_under_the_threshold() {
        let fx = fixture();
        let root = fx.path();
        write_file(&root.join(r"work\g\p1\package.json"), 10);
        write_file(&root.join(r"work\g\p1\node_modules\i.js"), 10);
        write_file(&root.join(r"work\g\p1\src\main.js"), 10);
        write_file(&root.join(r"work\other\x.txt"), 10);
        let s = scan(root, &root.join("home"), 1 << 30, vec![]);
        for p in [r"work", r"work\g", r"work\g\p1", r"work\g\p1\node_modules"] {
            assert!(s.has_node(&root.join(p)), "{p}");
        }
        assert!(!s.has_node(&root.join(r"work\g\p1\src")));
        assert!(!s.has_node(&root.join(r"work\other")));
    }

    /// With rules on but nothing matching, the tree is the M2 tree.
    #[test]
    fn t4_rules_that_match_nothing_leave_the_m2_tree() {
        let fx = fixture();
        let root = fx.path();
        write_file(&root.join(r"big\a.bin"), 3000);
        write_file(&root.join(r"big\sub\b.bin"), 2000);
        write_file(&root.join(r"small\c.bin"), 10);
        write_file(&root.join("top.log"), 10);
        let (m2, _) = walk_only(&cfg(root));
        let s = scan(root, &root.join("home"), KIB, vec![]);
        fn flat(n: &TreeNode, out: &mut Vec<(String, Option<u64>, usize)>) {
            out.push((
                n.path.to_string_lossy().into_owned(),
                n.logical,
                n.children.len(),
            ));
            for c in &n.children {
                flat(c, out);
            }
        }
        let mut got = Vec::new();
        flat(&s.root, &mut got);
        let want: Vec<_> = m2
            .nodes
            .iter()
            .filter(|n| n.kind != tree::NodeKind::Rest)
            .map(|n| {
                let kids = m2
                    .nodes
                    .iter()
                    .filter(|c| c.parent_id == Some(n.id) && c.kind != tree::NodeKind::Rest)
                    .count();
                (n.path.clone(), n.logical_bytes, kids)
            })
            .collect();
        got.sort();
        let mut want = want;
        want.sort();
        // The M2 flattening names the root by its display string; compare the rest.
        assert_eq!(got[1..], want[1..]);
    }
}

// ===== M3 T5: clean-up after the walk (groups, rest rows, Temp, columns) =====

pub(crate) mod t5 {
    use super::t4::env_for;
    use super::*;
    use crate::core::protect::{ProtectContext, Protection, Reason};
    use crate::core::rules::pattern::RuleMatcher;
    use crate::core::rules::source::{BuiltinRules, RuleSource};
    use crate::core::rules::{Category, Grade};
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};
    use tree::{Blocked, BlockedGroup, NoTarget, NodeKind};

    /// A scan with the built-in rules, the user folder at `home` inside the fixture.
    pub(crate) fn rules_cfg(root: &Path, home: &Path, threshold: u64) -> ScanConfig {
        let env = env_for(home);
        let rules = BuiltinRules::embedded().rules().unwrap().rules;
        let mut c = cfg(root);
        c.threshold = threshold;
        c.user_home = Some(home.to_path_buf());
        c.rules = Some(Arc::new(RuleMatcher::new(&rules, &env)));
        c.protect = Some(Arc::new(ProtectContext::new(
            env,
            &SyncRootDetection::with_roots(Vec::new()),
        )));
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

    fn at<'a>(r: &'a ScanResult, path: &Path) -> &'a FlatNode {
        r.nodes
            .iter()
            .find(|n| n.kind == NodeKind::Folder && Path::new(&n.path) == path)
            .unwrap_or_else(|| panic!("no folder row {path:?}"))
    }

    fn rows_under(r: &ScanResult, id: u32) -> Vec<&FlatNode> {
        r.nodes.iter().filter(|n| n.parent_id == Some(id)).collect()
    }

    fn rest_of(r: &ScanResult, id: u32) -> &FlatNode {
        rows_under(r, id)
            .into_iter()
            .find(|n| n.kind == NodeKind::Rest)
            .expect("a rest row")
    }

    /// 7D, D6, D13: every row with rows below holds exactly their sum, the end rows of each
    /// column add up to that column, the columns add up to the root, and no column holds a
    /// grade it should not.
    pub(crate) fn assert_bytes_add_up(r: &ScanResult) {
        let mut below = vec![0u64; r.nodes.len()];
        let mut has_child = vec![false; r.nodes.len()];
        for n in &r.nodes {
            if let Some(p) = n.parent_id {
                below[p as usize] += n.tree_bytes;
                has_child[p as usize] = true;
            }
        }
        for (i, n) in r.nodes.iter().enumerate() {
            if has_child[i] {
                assert_eq!(below[i], n.tree_bytes, "rows below {} ({})", n.path, n.name);
            }
        }
        let mut sums = std::collections::HashMap::new();
        for (i, n) in r.nodes.iter().enumerate().filter(|(i, _)| !has_child[*i]) {
            let cat = n
                .category
                .unwrap_or_else(|| panic!("end row {i} without a column"));
            *sums.entry(cat).or_insert(0u64) += n.tree_bytes;
            let grade = n.verdict.as_ref().map(|v| v.grade);
            if cat == Category::CleanNow && n.kind != NodeKind::Rest {
                assert!(
                    matches!(grade, Some(Grade::Safe | Grade::LikelySafe)),
                    "{}: {grade:?} in 바로 정리",
                    n.path
                );
            }
            if cat == Category::NeedsReview && n.kind != NodeKind::Rest {
                assert!(
                    matches!(grade, Some(Grade::Unknown | Grade::UserData)),
                    "{}: {grade:?} in 확인 필요",
                    n.path
                );
            }
        }
        let mut total = 0;
        for t in &r.summary.categories {
            assert_eq!(
                t.bytes,
                sums.get(&t.category).copied().unwrap_or(0),
                "{:?}",
                t.category
            );
            let blocked: u64 = t.blocked.iter().map(|b| b.bytes).sum();
            assert!(blocked <= t.bytes, "{:?}", t.category);
            total += t.bytes;
        }
        assert_eq!(total, r.nodes[0].tree_bytes);
    }

    /// 7C + 1B (D3): a rule with one folder stays in the tree with its ancestors; a rule with
    /// several groups them, the group-only members leave the tree, and the small folders kept
    /// only for them go, their members re-attached to the nearest folder that stays.
    /// M6 end to end: the folder a virtual disk sits in offers the disk card, the folders above
    /// it (the user folder) do not (E4), and plain rows offer none.
    #[test]
    fn m6_virtual_disk_card_only_on_the_disk_folder() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let distro = home.join(r"AppData\Local\wsl\distro");
        write_file(&distro.join("ext4.vhdx"), 100);
        write_file(&home.join(r"docs\a.txt"), 100);
        let r = run(&rules_cfg(root, &home, 0));
        assert_eq!(
            at(&r, &distro).task,
            Some(crate::core::rules::Task::VirtualDisk)
        );
        for p in [&home, &home.join(r"AppData\Local\wsl"), &home.join("docs")] {
            assert_eq!(at(&r, p).task, None, "{p:?}");
        }
    }

    /// M6 install check: ClearCache's own folder (program, records, logs) is "건드리면 안 됨" and
    /// cannot be picked, and the folder holding it cannot be picked whole.
    #[test]
    fn m6_own_app_folder_is_protected_in_a_scan() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let app = home.join(r"AppData\Local\ClearCache");
        write_file(&app.join("clearcache.db"), 100);
        write_file(&app.join(r"logs\scan.log"), 100);
        let r = run(&rules_cfg(root, &home, 0));
        for p in [&app, &app.join("logs")] {
            let row = at(&r, p);
            assert_eq!(row.category, Some(Category::DoNotTouch), "{p:?}");
            assert!(
                row.verdict
                    .as_ref()
                    .unwrap()
                    .protections
                    .iter()
                    .any(|x| x == Protection::Self_(Reason::AppFolder)),
                "{p:?}"
            );
        }
        let local = at(&r, &home.join(r"AppData\Local"));
        assert!(local
            .verdict
            .as_ref()
            .unwrap()
            .protections
            .iter()
            .any(|x| x == Protection::Contains(Reason::AppFolder)));
        assert!(r.targets(at(&r, &app).id).is_err());
        assert!(r.targets(local.id).is_err());
    }

    #[test]
    fn t5_single_rule_folder_in_tree_and_groups_beside_it() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let npm = home.join(r"AppData\Local\npm-cache");
        write_file(&npm.join("index"), 300);
        for p in ["a", "b", "c"] {
            let proj = root.join("work").join(p).join("proj");
            write_file(&proj.join("package.json"), 10);
            write_file(&proj.join(r"node_modules\i.js"), 100);
        }
        let r = run(&rules_cfg(root, &home, GIB));

        let npm_row = at(&r, &npm);
        assert!(npm_row.in_tree);
        assert_eq!(npm_row.rule_id.as_deref(), Some("npm-cache"));
        assert_eq!(npm_row.group_id, None);
        for p in [&home, &home.join("AppData"), &home.join(r"AppData\Local")] {
            assert!(at(&r, p).in_tree, "{p:?}");
        }

        assert_eq!(r.groups.len(), 1);
        let g = &r.groups[0];
        assert_eq!((g.rule_id.as_str(), g.count), ("node-modules", 3));
        let members: Vec<&FlatNode> = g.members.iter().map(|id| &r.nodes[*id as usize]).collect();
        assert_eq!(
            g.tree_bytes,
            members.iter().map(|m| m.tree_bytes).sum::<u64>()
        );
        for m in &members {
            assert!(!m.in_tree, "{}", m.path);
            assert_eq!(m.group_id, Some(0));
            // `work`, `work\a`, `work\a\proj` were kept only for them and are gone.
            assert_eq!(m.parent_id, Some(0), "{}", m.path);
        }
        assert!(!r
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Folder && n.path.ends_with("proj")));
        assert_bytes_add_up(&r);
    }

    /// A group member that is big enough shows in both places, counted once.
    #[test]
    fn t5_big_group_member_is_in_tree_and_counted_once() {
        let fx = fixture();
        let root = fx.path();
        for (p, size) in [("a", 3000), ("b", 100)] {
            let proj = root.join(p);
            write_file(&proj.join("package.json"), 10);
            write_file(&proj.join(r"node_modules\i.js"), size);
        }
        let r = run(&rules_cfg(root, &root.join("home"), 2 * KIB));
        let big = at(&r, &root.join(r"a\node_modules"));
        assert!(big.in_tree);
        assert_eq!(big.group_id, Some(0));
        assert!(!at(&r, &root.join(r"b\node_modules")).in_tree);
        assert_bytes_add_up(&r);
    }

    /// U10, D13: a rest row takes its parent's column: the user folder and `AppData\Local`
    /// (blocked as containers) count as 확인 필요, `Packages` (itself protected) as 건드리면 안 됨.
    #[test]
    fn t5_rest_rows_take_their_parents_column() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let local = home.join(r"AppData\Local");
        write_file(&home.join("loose.bin"), 3000);
        write_file(&home.join(r"small\x"), 100);
        write_file(
            &local.join(r"Google\Chrome\User Data\Default\Login Data"),
            4000,
        );
        write_file(&local.join(r"other\x"), 500);
        write_file(&local.join(r"Packages\App\LocalState\big"), 5000);
        write_file(&local.join(r"Packages\loose"), 600);
        let r = run(&rules_cfg(root, &home, 2 * KIB));

        let home_row = at(&r, &home);
        let local_row = at(&r, &local);
        let packages = at(&r, &local.join("Packages"));
        assert_eq!(
            rest_of(&r, home_row.id).category,
            Some(Category::NeedsReview)
        );
        assert_eq!(
            rest_of(&r, local_row.id).category,
            Some(Category::NeedsReview)
        );
        assert_eq!(
            rest_of(&r, packages.id).category,
            Some(Category::DoNotTouch)
        );
        for id in [home_row.id, local_row.id, packages.id] {
            assert_eq!(rest_of(&r, id).blocked, Some(Blocked::SmallItems));
        }
        // The rest row counts the folders and files not shown on their own.
        assert_eq!(
            rest_of(&r, home_row.id).item_count,
            Some(2),
            "loose.bin and small"
        );
        assert!(matches!(
            local_row.blocked,
            Some(Blocked::Protected {
                protection: Protection::Contains(Reason::CredentialPath)
            })
        ));
        assert_bytes_add_up(&r);
    }

    fn set_times(path: &Path, created: SystemTime, modified: SystemTime) {
        use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
        let f = fs::OpenOptions::new()
            .access_mode(0x100) // FILE_WRITE_ATTRIBUTES
            .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS
            .open(path)
            .unwrap();
        f.set_times(
            fs::FileTimes::new()
                .set_created(created)
                .set_modified(modified),
        )
        .unwrap();
    }

    /// D10, D23: Temp's old items form one selectable row; recent ones, ones with a recent
    /// creation time, ones holding a future time, ones whose folder was just written, and ones
    /// holding something protected go to the rest row (건드리면 안 됨). Temp itself is not a unit.
    #[test]
    fn t5_temp_virtual_row() {
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_577_836_800); // 2020-01-01
        let now = SystemTime::now();
        let future = now + Duration::from_secs(400 * 24 * 3600);
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let temp = home.join(r"AppData\Local\Temp");
        let mk = |rel: &str, size: usize, c: SystemTime, m: SystemTime| {
            let p = temp.join(rel);
            write_file(&p, size);
            set_times(&p, c, m);
        };
        mk("old.txt", 1000, old, old);
        mk("recent.txt", 200, now, now);
        mk("copied.txt", 300, now, old);
        mk("future.txt", 400, old, future);
        mk(r"mixed\a.txt", 500, old, old);
        mk(r"mixed\b.txt", 10, now, now);
        mk(r"plainold\a.txt", 2000, old, old);
        mk(r"touched\a.txt", 50, old, old);
        mk(r"guarded\cert.pfx", 60, old, old);
        for (dir, c, m) in [
            ("mixed", old, old),
            ("plainold", old, old),
            ("touched", old, now),
            ("guarded", old, old),
        ] {
            set_times(&temp.join(dir), c, m);
        }
        let r = run(&rules_cfg(root, &home, GIB));

        let temp_row = at(&r, &temp);
        // Temp holds a protected item, which is the first reason; the virtual row below is
        // still selectable (D23).
        assert!(matches!(temp_row.blocked, Some(Blocked::Protected { .. })));
        let under = rows_under(&r, temp_row.id);
        assert_eq!(under.len(), 2);
        let (virt, rest) = (under[0], under[1]);
        assert_eq!(virt.kind, NodeKind::Virtual);
        assert_eq!(virt.item_count, Some(2), "old.txt and plainold");
        assert_eq!(virt.tree_bytes, 3000);
        assert_eq!(virt.category, Some(Category::CleanNow));
        assert_eq!(
            virt.blocked, None,
            "the virtual row is what can be selected"
        );
        assert_eq!(rest.kind, NodeKind::Rest);
        assert_eq!(rest.item_count, Some(6));
        assert_eq!(rest.category, Some(Category::DoNotTouch));
        assert_eq!(virt.tree_bytes + rest.tree_bytes, temp_row.tree_bytes);
        let members = r
            .temp_members
            .iter()
            .find(|t| t.node_id == virt.id)
            .expect("members kept in the session");
        let mut names: Vec<_> = members
            .paths
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["old.txt", "plainold"]);
        // The member paths stay off the screen.
        let json = serde_json::to_string(&r).unwrap();
        assert!(!json.contains("temp_members"));
        assert_bytes_add_up(&r);
    }

    /// Temp itself is never a unit: with nothing protected inside, it says so.
    #[test]
    fn t5_temp_itself_is_contents_only() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let temp = home.join(r"AppData\Local\Temp");
        write_file(&temp.join("a.txt"), 100);
        let r = run(&rules_cfg(root, &home, GIB));
        assert_eq!(at(&r, &temp).blocked, Some(Blocked::ContentsOnly));
        assert_bytes_add_up(&r);
    }

    /// M4 T0: a sync tool's marker makes its folder a sync root, so a safe rule folder inside
    /// is blocked as one, while the same layout without the marker is selectable.
    #[test]
    fn t0_marker_blocks_rule_folder_inside() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        for proj in ["synced", "plain"] {
            write_file(&root.join(proj).join("package.json"), 10);
            write_file(&root.join(proj).join("node_modules").join("i.js"), 300);
        }
        fs::create_dir_all(root.join("synced").join(".stfolder")).unwrap();
        let r = run(&rules_cfg(root, &home, GIB));
        let synced = at(&r, &root.join("synced").join("node_modules"));
        assert!(synced.in_sync_root);
        assert_eq!(
            synced.blocked,
            Some(Blocked::Protected {
                protection: Protection::Self_(Reason::SyncRoot)
            })
        );
        let plain = at(&r, &root.join("plain").join("node_modules"));
        assert!(!plain.in_sync_root);
        assert_eq!(plain.blocked, None);
    }

    /// D24: a `node_modules` blocked by a credential file inside stays in 바로 정리 and its bytes
    /// count as blocked there; on a view-only volume the whole column is blocked.
    #[test]
    fn t5_blocked_bytes_per_column() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        write_file(&root.join(r"js\.git\HEAD"), 10);
        write_file(&root.join(r"js\package.json"), 10);
        write_file(&root.join(r"js\node_modules\x\cert.pfx"), 1024);
        write_file(&root.join(r"ok\package.json"), 10);
        write_file(&root.join(r"ok\node_modules\i.js"), 300);
        let c = rules_cfg(root, &home, GIB);
        let r = run(&c);
        let nm = r
            .nodes
            .iter()
            .find(|n| n.path.ends_with(r"js\node_modules") && n.kind == NodeKind::Folder)
            .unwrap();
        assert_eq!(nm.category, Some(Category::CleanNow));
        assert!(matches!(nm.blocked, Some(Blocked::Protected { .. })));
        let clean = r
            .summary
            .categories
            .iter()
            .find(|t| t.category == Category::CleanNow)
            .unwrap();
        let protected: u64 = clean
            .blocked
            .iter()
            .filter(|b| b.group == BlockedGroup::Protected)
            .map(|b| b.bytes)
            .sum();
        assert_eq!(protected, nm.tree_bytes);
        assert!(clean.bytes > protected);
        assert_bytes_add_up(&r);

        let mut view_only = c.clone();
        view_only.read_only_volume = true;
        let r = run(&view_only);
        let clean = r
            .summary
            .categories
            .iter()
            .find(|t| t.category == Category::CleanNow)
            .unwrap();
        let blocked: u64 = clean.blocked.iter().map(|b| b.bytes).sum();
        assert_eq!(blocked, clean.bytes);
    }

    /// D6: accounting updates change the size column, never `tree_bytes`; the columns still
    /// add up afterwards.
    #[test]
    fn t5_accounting_leaves_tree_bytes_alone() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let cache = home.join(r"AppData\Local\uv\cache");
        write_file(&cache.join("a.whl"), 3000);
        fs::hard_link(cache.join("a.whl"), root.join("outside-link")).unwrap();
        let mut c = rules_cfg(root, &home, GIB);
        c.accounting_roots = vec![cache.clone()];
        let sync = SyncRootDetection::with_roots(Vec::new());
        let progress = Progress::default();
        let (mut r, plan) = walk_phase(&c, &sync, &progress).unwrap();
        let before: Vec<u64> = r.nodes.iter().map(|n| n.tree_bytes).collect();
        accounting_phase(&plan, &Win32Opener, &sync, &progress, &mut |u| r.apply(&u));
        assert!(r.nodes.iter().any(|n| n.exclusive_bytes.is_some()));
        assert_eq!(
            r.nodes.iter().map(|n| n.tree_bytes).collect::<Vec<_>>(),
            before
        );
        assert_bytes_add_up(&r);
    }

    /// U2, D14: 3,000 projects make one group of 3,000, its total the members' sum; nested
    /// `node_modules` are no members.
    #[test]
    fn t5_group_of_three_thousand() {
        let fx = fixture();
        let root = fx.path();
        for i in 0..3000 {
            let proj = root.join(format!(r"g{:02}\p{:03}", i / 100, i % 100));
            write_file(&proj.join("package.json"), 1);
            write_file(&proj.join(r"node_modules\a\node_modules\i.js"), 3);
        }
        let r = run(&rules_cfg(root, &root.join("home"), GIB));
        assert_eq!(r.groups.len(), 1);
        let g = &r.groups[0];
        assert_eq!(g.count, 3000);
        assert_eq!(g.tree_bytes, 9000);
        assert_eq!(
            g.tree_bytes,
            g.members
                .iter()
                .map(|id| r.nodes[*id as usize].tree_bytes)
                .sum::<u64>()
        );
        assert!(g
            .members
            .iter()
            .all(|id| !r.nodes[*id as usize].path.ends_with(r"a\node_modules")));
        assert_bytes_add_up(&r);
    }

    // ----- T5 audit (docs/audits/2026-11-29-t5.md), repro tests from its PoC -----

    fn old_time() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_577_836_800) // 2020-01-01
    }

    /// Ages every listed path (files and folders, under `base`) to 2020-01-01.
    fn age(base: &Path, rels: &[&str]) {
        for rel in rels {
            set_times(&base.join(rel), old_time(), old_time());
        }
    }

    fn virtual_row(r: &ScanResult) -> &FlatNode {
        r.nodes
            .iter()
            .find(|n| n.kind == NodeKind::Virtual)
            .expect("a virtual row")
    }

    fn member_names(r: &ScanResult) -> Vec<String> {
        let mut v: Vec<String> = r
            .temp_members
            .iter()
            .flat_map(|t| t.paths.iter())
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    /// Audit 1: an operation on the virtual row acts on its old members, never on Temp, whose
    /// path the row only shows. Temp itself and the rest rows give nothing to act on.
    #[test]
    fn t5_audit_1_targets_of_virtual_row_are_its_members() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let temp = home.join(r"AppData\Local\Temp");
        write_file(&temp.join("old.txt"), 100);
        age(&temp, &["old.txt"]);
        write_file(&temp.join("in-use-recent.log"), 100);
        let npm = home.join(r"AppData\Local\npm-cache");
        write_file(&npm.join("index"), 300);
        let c = rules_cfg(root, &home, GIB);
        let r = run(&c);

        let virt = virtual_row(&r);
        assert_eq!(virt.blocked, None);
        // The row has no path to mistake for its target: an empty path is refused outright.
        assert!(virt.path.is_empty());
        let snap = crate::core::protect::ItemSnapshot {
            is_dir: true,
            protection: Default::default(),
            below_stop_folder: false,
        };
        assert_eq!(
            crate::core::protect::check_item(
                c.protect.as_deref().unwrap(),
                Path::new(&virt.path),
                &snap,
                c.rules.as_deref().unwrap()
            ),
            Err(crate::core::protect::Refusal::Protected {
                protection: Protection::Self_(Reason::Unresolved)
            })
        );
        assert_eq!(r.targets(virt.id), Ok(vec![temp.join("old.txt")]));
        let temp_row = at(&r, &temp);
        assert_eq!(
            r.targets(temp_row.id),
            Err(NoTarget::Blocked(Blocked::ContentsOnly))
        );
        let rest = rest_of(&r, temp_row.id);
        assert_eq!(
            r.targets(rest.id),
            Err(NoTarget::Blocked(Blocked::SmallItems))
        );
        assert_eq!(r.targets(at(&r, &npm).id), Ok(vec![npm.clone()]));
        assert_eq!(r.targets(u32::MAX), Err(NoTarget::NoSuchRow));
        // No row of any kind hands out a path a rest or virtual row only displays.
        for n in &r.nodes {
            if let Ok(paths) = r.targets(n.id) {
                if n.kind == NodeKind::Virtual {
                    assert!(!paths.iter().any(|p| p == Path::new(&n.path)));
                }
                assert!(n.kind != NodeKind::Rest);
            }
        }
    }

    /// Audit 2: a clone left in Temp (a `.git` folder, or a worktree's `.git` file) is not one
    /// of Temp's old items, however old it is.
    #[test]
    fn t5_audit_2_repo_in_temp_stays_out_of_virtual_row() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let temp = home.join(r"AppData\Local\Temp");
        write_file(&temp.join(r"clone\.git\HEAD"), 10);
        write_file(&temp.join(r"clone\src\main.rs"), 10);
        write_file(&temp.join(r"wt\.git"), 10);
        write_file(&temp.join(r"wt\deep\x\y.rs"), 10);
        write_file(&temp.join(r"nested\a\b\.git\HEAD"), 10);
        write_file(&temp.join("old.txt"), 100);
        age(
            &temp,
            &[
                r"clone\.git\HEAD",
                r"clone\src\main.rs",
                r"clone\.git",
                r"clone\src",
                "clone",
                r"wt\.git",
                r"wt\deep\x\y.rs",
                r"wt\deep\x",
                r"wt\deep",
                "wt",
                r"nested\a\b\.git\HEAD",
                r"nested\a\b\.git",
                r"nested\a\b",
                r"nested\a",
                "nested",
                "old.txt",
            ],
        );
        let r = run(&rules_cfg(root, &home, GIB));
        assert_eq!(member_names(&r), ["old.txt"]);
        let virt = virtual_row(&r);
        assert_eq!(virt.category, Some(Category::CleanNow));
        let rest = rest_of(&r, at(&r, &temp).id);
        assert_eq!(rest.item_count, Some(3), "clone, wt, nested");
        assert_bytes_add_up(&r);
    }

    /// Audit 3: a 1 GB mail store in Temp stays out of the virtual row, and the row keeps the
    /// rule's verdict and reason instead of taking Temp's pin from it.
    #[test]
    fn t5_audit_3_mail_store_in_temp_stays_out_of_virtual_row() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let temp = home.join(r"AppData\Local\Temp");
        crate::core::testzone::sparse_file(&temp.join(r"mailbak\archive.pst"), GIB);
        crate::core::testzone::sparse_file(&temp.join("loose.ost"), GIB);
        write_file(&temp.join("small.pst"), 100);
        write_file(&temp.join("old.txt"), 100);
        age(
            &temp,
            &[
                r"mailbak\archive.pst",
                "mailbak",
                "loose.ost",
                "small.pst",
                "old.txt",
            ],
        );
        let r = run(&rules_cfg(root, &home, GIB));

        assert_eq!(member_names(&r), ["old.txt", "small.pst"]);
        let virt = virtual_row(&r);
        let v = virt.verdict.as_ref().unwrap();
        assert_eq!(v.grade, Grade::Safe);
        assert_eq!(v.reason, tree::TEMP_OLD_REASON);
        assert_eq!(virt.category, Some(Category::CleanNow));
        assert_eq!(virt.tree_bytes, 200);
        // Temp itself still says why it is pinned.
        let tv = at(&r, &temp).verdict.as_ref().unwrap();
        assert_eq!(tv.grade, Grade::UserData);
        assert_ne!(tv.reason, tree::TEMP_OLD_REASON);
        assert_bytes_add_up(&r);
    }

    /// Audit 5: a folder with a cloud attribute is blocked itself, as `check_item` refuses it,
    /// and in Temp it is not an old item.
    #[test]
    fn t5_audit_5_cloud_attribute_folder_is_blocked_itself() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let cloud = root.join(r"work\clouddir");
        write_file(&cloud.join("x.bin"), 100);
        let temp = home.join(r"AppData\Local\Temp");
        let tcloud = temp.join("clouddir");
        write_file(&tcloud.join("x.bin"), 100);
        write_file(&temp.join("old.txt"), 100);
        age(&temp, &[r"clouddir\x.bin", "clouddir", "old.txt"]);
        let _a = crate::core::testzone::offline(&cloud);
        let _b = crate::core::testzone::offline(&tcloud);
        let r = run(&rules_cfg(root, &home, 1));

        for p in [&cloud, &root.join("work")] {
            assert!(
                matches!(
                    at(&r, p).blocked,
                    Some(Blocked::Protected {
                        protection: Protection::Self_(Reason::CloudFile)
                    })
                ),
                "{p:?}: {:?}",
                at(&r, p).blocked
            );
        }
        assert_eq!(member_names(&r), ["old.txt"]);
    }

    /// Fix review N2: a detected sync root that itself carries a cloud attribute is protected
    /// as a sync root; its parent only contains one (not "itself a cloud folder"), and both
    /// still agree with `check_item`.
    #[test]
    fn t5_audit_5_cloud_attribute_on_a_detected_sync_root() {
        use crate::core::protect::{check_item, ItemSnapshot};
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let od = home.join("OneDrive");
        write_file(&od.join(r"docs\a.txt"), 10);
        write_file(&home.join(r"work\b.txt"), 10);
        let _c = crate::core::testzone::offline(&od);
        let det = SyncRootDetection::with_roots(vec![od.clone()]);
        let mut c = rules_cfg(root, &home, 1);
        c.protect = Some(Arc::new(ProtectContext::new(env_for(&home), &det)));
        let r = walk_phase(&c, &det, &Progress::default()).unwrap().0;

        let h = at(&r, &home).verdict.as_ref().unwrap();
        assert!(!h.protections.self_.contains(&Reason::CloudFile), "{h:?}");
        assert!(h.protections.contains.contains(&Reason::SyncRoot), "{h:?}");
        assert!(at(&r, &od)
            .verdict
            .as_ref()
            .unwrap()
            .protections
            .self_
            .contains(&Reason::SyncRoot));
        let ctx = c.protect.as_deref().unwrap();
        let stops = c.rules.as_deref().unwrap();
        for n in r.nodes.iter().filter(|n| n.kind == NodeKind::Folder) {
            let blocked = matches!(
                n.blocked,
                Some(
                    Blocked::Protected { .. }
                        | Blocked::ProtectionUnresolved { .. }
                        | Blocked::SyncDetectionFailed
                )
            );
            let snap = ItemSnapshot {
                is_dir: true,
                protection: Default::default(),
                below_stop_folder: false,
            };
            let refused = check_item(ctx, Path::new(&n.path), &snap, stops).is_err();
            assert_eq!(blocked, refused, "{}: {:?}", n.path, n.blocked);
        }
    }

    /// Audit 5 (and the T1 promise): over a mixed fixture, a folder row is blocked for a
    /// protection reason exactly when `check_item`, re-reading the disk, refuses it.
    #[test]
    fn t5_audit_5_blocked_matches_check_item() {
        use crate::core::protect::{check_item, ItemSnapshot};
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        write_file(&root.join(r"plain\a.bin"), 10);
        write_file(&root.join(r"keys\deep\id_rsa"), 10);
        write_file(&root.join(r"vault\db.kdbx"), 10);
        write_file(&root.join(r"proj\package.json"), 10);
        write_file(&root.join(r"proj\node_modules\pkg\cert.pfx"), 10);
        write_file(&root.join(r"proj\node_modules\pkg\i.js"), 10);
        write_file(&root.join(r"dot\.ssh\config"), 10);
        write_file(&root.join(r"cloudy\inner\x.bin"), 10);
        write_file(&home.join(r"AppData\Local\Temp\t.txt"), 10);
        let _c = crate::core::testzone::offline(&root.join(r"cloudy\inner"));
        let c = rules_cfg(root, &home, 1);
        let r = run(&c);
        let ctx = c.protect.as_deref().unwrap();
        let stops = c.rules.as_deref().unwrap();

        let mut checked = 0;
        for n in r.nodes.iter().filter(|n| n.kind == NodeKind::Folder) {
            let blocked = matches!(
                n.blocked,
                Some(
                    Blocked::Protected { .. }
                        | Blocked::ProtectionUnresolved { .. }
                        | Blocked::SyncDetectionFailed
                )
            );
            let snap = ItemSnapshot {
                is_dir: true,
                protection: Default::default(),
                below_stop_folder: false,
            };
            let refused = check_item(ctx, Path::new(&n.path), &snap, stops).is_err();
            assert_eq!(blocked, refused, "{}: blocked {:?}", n.path, n.blocked);
            checked += 1;
        }
        assert!(checked >= 12, "{checked}");
    }

    /// Audit 6: a small folder holding something protected keeps its row when a group forms,
    /// so 건드리면 안 됨 does not depend on how many projects exist.
    #[test]
    fn t5_audit_6_protected_ancestor_keeps_its_column() {
        let mut columns = Vec::new();
        for second in [false, true] {
            let fx = fixture();
            let root = fx.path();
            let home = root.join("home");
            let a = root.join(r"a\proj");
            write_file(&a.join("package.json"), 10);
            write_file(&a.join("db.kdbx"), 5000);
            write_file(&a.join(r"node_modules\i.js"), 100);
            if second {
                let b = root.join(r"b\proj");
                write_file(&b.join("package.json"), 10);
                write_file(&b.join(r"node_modules\i.js"), 100);
            }
            let r = run(&rules_cfg(root, &home, GIB));
            assert!(at(&r, &a).in_tree);
            let dnt = r
                .summary
                .categories
                .iter()
                .find(|t| t.category == Category::DoNotTouch)
                .unwrap();
            columns.push((dnt.bytes, dnt.blocked.iter().map(|b| b.bytes).sum::<u64>()));
            assert_bytes_add_up(&r);
        }
        assert_eq!(columns[0], columns[1]);
        assert_eq!(columns[0].0, 5010);
    }

    /// T5 fix review: an ancestor stays only when its column differs from the folder its bytes
    /// would move to. Projects inside a sync root fold as before (only the sync root itself,
    /// a different column from the scan root, stays), and an unreadable folder next to the
    /// projects keeps nothing above it.
    #[test]
    fn t5_audit_6_same_column_ancestors_still_fold() {
        let in_tree = |r: &ScanResult, root: &Path| -> Vec<String> {
            r.nodes
                .iter()
                .filter(|n| n.kind == NodeKind::Folder && n.in_tree)
                .map(|n| {
                    Path::new(&n.path)
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect()
        };
        for sync in [false, true] {
            let fx = fixture();
            let root = fx.path();
            let home = root.join("home");
            let od = root.join("od");
            for p in ["a", "b", "c"] {
                let proj = od.join(p).join("proj");
                write_file(&proj.join("package.json"), 10);
                write_file(&proj.join(r"node_modules\i.js"), 100);
            }
            let det = SyncRootDetection::with_roots(if sync { vec![od.clone()] } else { vec![] });
            let mut c = rules_cfg(root, &home, GIB);
            c.protect = Some(Arc::new(ProtectContext::new(env_for(&home), &det)));
            let r = walk_phase(&c, &det, &Progress::default()).unwrap().0;
            let want: &[&str] = if sync { &["", "od"] } else { &[""] };
            assert_eq!(in_tree(&r, root), want, "sync root: {sync}");
            assert_eq!(r.groups.len(), 1);
            assert_bytes_add_up(&r);
        }
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        for p in ["a", "b"] {
            let proj = root.join("work").join(p).join("proj");
            write_file(&proj.join("package.json"), 10);
            write_file(&proj.join(r"node_modules\i.js"), 100);
        }
        let locked = root.join(r"work\a\locked");
        write_file(&locked.join("x"), 1);
        let _deny = crate::core::testzone::deny_list(&locked);
        let r = run(&rules_cfg(root, &home, GIB));
        assert_eq!(in_tree(&r, root), [""]);
        assert_bytes_add_up(&r);
    }

    /// Audit 7: without a verdict nothing is selectable, and no row gives a target.
    #[test]
    fn t5_audit_7_no_verdict_means_not_selectable() {
        let fx = fixture();
        let root = fx.path();
        write_file(&root.join(r"big\a.bin"), 3000);
        write_file(&root.join("loose.bin"), 10);
        let mut c = cfg(root);
        c.threshold = 1000;
        let r = run(&c);
        assert!(r.nodes.len() >= 3);
        for n in &r.nodes {
            assert!(n.blocked.is_some(), "{} ({})", n.path, n.name);
            assert!(r.targets(n.id).is_err());
        }
    }
}

/// Relative path, parent's relative path, `tree_bytes`, `partial`, `tag`.
type Row<'a> = (String, Option<String>, u64, bool, Option<&'a str>);

/// D17: with no rules the tree is M2's: paths, parents, sizes, sibling order, `partial` and
/// `tag` of every row but the new rest rows.
#[test]
fn m2_regression_rule_free_tree_unchanged() {
    let fx = fixture();
    let root = fx.path();
    write_file(&root.join(r"big\a.bin"), 6000);
    write_file(&root.join(r"big\sub\b.bin"), 3000);
    write_file(&root.join(r"big\tiny\c.bin"), 10);
    write_file(&root.join(r"mid\x.bin"), 2000);
    write_file(&root.join(r"small\y.bin"), 500);
    let mut deep = root.join("deep");
    for _ in 0..10 {
        deep = deep.join("d");
    }
    write_file(&deep.join("z.bin"), 1500);
    fs::create_dir_all(root.join("target")).unwrap();
    write_file(&root.join(r"target\t.bin"), 4000);
    junction(&root.join("link"), &root.join("target"));
    let (r, _) = walk_only(&cfg(root));

    let rel = |p: &str| {
        Path::new(p)
            .strip_prefix(root)
            .map(|x| x.to_string_lossy().into_owned())
            .unwrap_or_else(|_| p.to_string())
    };
    let got: Vec<Row> = r
        .nodes
        .iter()
        .filter(|n| n.kind != tree::NodeKind::Rest)
        .map(|n| {
            let parent = n.parent_id.map(|p| rel(&r.nodes[p as usize].path));
            (rel(&n.path), parent, n.tree_bytes, n.partial, n.tag)
        })
        .collect();
    let mut want = vec![
        (rel(&root.to_string_lossy()), None, 17010, false, None),
        (
            "big".into(),
            Some(rel(&root.to_string_lossy())),
            9010,
            false,
            None,
        ),
        ("big\\sub".into(), Some("big".into()), 3000, false, None),
        (
            "target".into(),
            Some(rel(&root.to_string_lossy())),
            4000,
            false,
            None,
        ),
        (
            "mid".into(),
            Some(rel(&root.to_string_lossy())),
            2000,
            false,
            None,
        ),
        (
            "deep".into(),
            Some(rel(&root.to_string_lossy())),
            1500,
            false,
            None,
        ),
    ];
    let mut d = "deep".to_string();
    for _ in 0..10 {
        let child = format!(r"{d}\d");
        want.push((child.clone(), Some(d.clone()), 1500, false, None));
        d = child;
    }
    // Pre-order, largest first among siblings; `tiny`, `small` and the junction are not rows.
    assert_eq!(got, want);
    assert!(r.groups.is_empty());
    assert!(r.summary.categories.is_empty());
    assert!(r.nodes.iter().all(|n| n.verdict.is_none() && n.in_tree));
}

#[path = "tests_m2_golden.rs"]
mod m2_golden;

/// Layout of the NTFS volume the golden file was written on (C: of the owner's PC): bytes per
/// cluster and per MFT record. On-disk sizes depend on both: large files take whole clusters,
/// small ones live inside their MFT record.
const GOLDEN_LAYOUT: VolumeLayout = VolumeLayout {
    cluster: 4096,
    file_record: 1024,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VolumeLayout {
    cluster: u32,
    file_record: u32,
}

/// Layout of the volume holding the test fixtures (`FSCTL_GET_NTFS_VOLUME_DATA` on its root
/// folder); `None` when it cannot be read or the volume is not NTFS.
fn fixture_layout() -> Option<VolumeLayout> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Ioctl::{FSCTL_GET_NTFS_VOLUME_DATA, NTFS_VOLUME_DATA_BUFFER};
    use windows::Win32::System::IO::DeviceIoControl;
    let base = Path::new(crate::core::testzone::BASE);
    let root = base.ancestors().last()?.to_string_lossy().into_owned();
    unsafe {
        let h = CreateFileW(
            &HSTRING::from(root),
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
        .ok()?;
        let mut data = NTFS_VOLUME_DATA_BUFFER::default();
        let mut got = 0u32;
        let ok = DeviceIoControl(
            h,
            FSCTL_GET_NTFS_VOLUME_DATA,
            None,
            0,
            Some((&mut data as *mut NTFS_VOLUME_DATA_BUFFER).cast()),
            std::mem::size_of::<NTFS_VOLUME_DATA_BUFFER>() as u32,
            Some(&mut got),
            None,
        );
        let _ = CloseHandle(h);
        ok.ok()?;
        Some(VolumeLayout {
            cluster: data.BytesPerCluster,
            file_record: data.BytesPerFileRecordSegment,
        })
    }
}

#[test]
fn m2_golden_fixture_layout_is_readable() {
    // The fixtures live on C: of a test PC: NTFS, so the layout must be readable there. If
    // it is not, the golden test would quietly skip its on-disk byte comparison.
    let layout = fixture_layout().expect("FSCTL_GET_NTFS_VOLUME_DATA on the fixture volume");
    assert!(
        layout.cluster >= 512 && layout.file_record >= 1024,
        "{layout:?}"
    );
}

/// D17, T5 audit: the rule-free scan (walk and accounting) gives, row for row and field for
/// field, what the M2 commit wrote for the same fixture (`testdata/m2_golden.json`, made by
/// `scripts/bench/make_m2_golden.ps1`). Only M3's rest rows are left out.
#[test]
fn m2_golden_rule_free_output_matches_m2_commit() {
    let mut want: serde_json::Value =
        serde_json::from_str(include_str!("testdata/m2_golden.json")).unwrap();
    let mut got = m2_golden::scan_fixture();
    // On-disk sizes follow the volume's cluster and MFT record sizes: on another volume
    // layout they differ without any regression (fix review G2, audit C-5), so only those two
    // fields are left out there.
    let layout = fixture_layout();
    if layout != Some(GOLDEN_LAYOUT) {
        eprintln!("layout {layout:?} != {GOLDEN_LAYOUT:?}: exclusive/shared bytes not compared");
        for v in [&mut want, &mut got] {
            for n in v["nodes"].as_array_mut().unwrap() {
                n["exclusive_bytes"] = serde_json::Value::Null;
                n["shared_bytes"] = serde_json::Value::Null;
            }
        }
    }
    assert_eq!(
        got["summary"],
        want["summary"],
        "summary vs {}",
        m2_golden::M2_COMMIT
    );
    assert_eq!(
        got["skipped"],
        want["skipped"],
        "skipped vs {}",
        m2_golden::M2_COMMIT
    );
    let (g, w) = (
        got["nodes"].as_array().unwrap(),
        want["nodes"].as_array().unwrap(),
    );
    for (i, (a, b)) in g.iter().zip(w).enumerate() {
        assert_eq!(a, b, "row {i} vs {}", m2_golden::M2_COMMIT);
    }
    assert_eq!(g.len(), w.len(), "row count vs {}", m2_golden::M2_COMMIT);
    assert!(w.len() >= 15, "the fixture has rows to compare");
}

// ===== Audit C (2026-11-30) =====

mod audit_c {
    use super::t4::env_for;
    use super::*;
    use crate::core::protect::ProtectContext;
    use crate::core::rules::pattern::RuleMatcher;
    use crate::core::rules::source::{BuiltinRules, RuleSource};
    use std::sync::Arc;
    use tree::{Blocked, NoTarget, NodeKind};

    /// C-2: "app uninstall only" and "Temp: old items only" live in the rules. When the rules
    /// fail to load, no row may become selectable (fail closed): not the app folder, not Temp
    /// as a whole, not an ordinary user folder.
    #[test]
    fn audit_c2_rules_failed_blocks_every_row() {
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let local = home.join(r"AppData\Local");
        write_file(&local.join(r"Programs\App\app.exe"), 10);
        write_file(&local.join(r"Temp\recent.log"), 10);
        write_file(&home.join(r"Downloads\setup.exe"), 10);
        let env = env_for(&home);
        let det = SyncRootDetection::with_roots(Vec::new());
        let scan = |rules: Vec<crate::core::rules::Rule>, failed: bool| {
            let mut c = cfg(root);
            c.threshold = 1;
            c.user_home = Some(home.clone());
            c.rules = Some(Arc::new(RuleMatcher::new(&rules, &env)));
            c.protect = Some(Arc::new(ProtectContext::new(env.clone(), &det)));
            c.rules_failed = failed.then(|| "규칙 파일을 읽지 못함: test".to_string());
            walk_phase(&c, &det, &Progress::default()).unwrap().0
        };
        let row = |r: &ScanResult, p: PathBuf| {
            r.nodes
                .iter()
                .find(|n| n.kind == NodeKind::Folder && Path::new(&n.path) == p)
                .unwrap_or_else(|| panic!("no folder row {p:?}"))
                .id
        };

        let ok = scan(BuiltinRules::embedded().rules().unwrap().rules, false);
        assert!(ok.targets(row(&ok, home.join("Downloads"))).is_ok());
        assert!(ok.targets(row(&ok, local.join(r"Programs\App"))).is_err());
        assert!(ok.targets(row(&ok, local.join("Temp"))).is_err());

        let failed = scan(Vec::new(), true);
        for p in [
            local.join(r"Programs\App"),
            local.join("Temp"),
            home.join("Downloads"),
        ] {
            let id = row(&failed, p.clone());
            assert_eq!(
                failed.nodes[id as usize].blocked,
                Some(Blocked::RulesUnavailable),
                "{p:?}"
            );
            assert_eq!(
                failed.targets(id),
                Err(NoTarget::Blocked(Blocked::RulesUnavailable))
            );
        }
        for n in &failed.nodes {
            assert!(
                n.blocked.is_some(),
                "row {} {:?} is selectable",
                n.id,
                n.path
            );
            assert!(failed.targets(n.id).is_err());
        }
    }

    /// C-3: a protected location that cannot be resolved is assumed to be in the user folder
    /// only when its value says so. `%LOCALAPPDATA%` with no value (it may be redirected
    /// anywhere) blocks every row, outside the user folder too; a value written inside the
    /// user folder that cannot be put in comparison form still blocks only rows there.
    #[test]
    fn audit_c3_unresolved_location_bounds_by_its_value() {
        use crate::core::protect::CanonPath;
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let moved = root.join("Local"); // %LOCALAPPDATA% redirected outside the profile
        write_file(&moved.join(r"Packages\App\LocalCache\c.bin"), 10);
        write_file(&home.join(r"stuff\x.bin"), 10);
        write_file(&root.join(r"work\w.bin"), 10);
        let det = SyncRootDetection::with_roots(Vec::new());
        let base = env_for(&home);
        let rules: Vec<_> = BuiltinRules::embedded().rules().unwrap().rules;
        let scan = |ctx: ProtectContext| {
            let mut c = cfg(root);
            c.threshold = 1;
            c.user_home = Some(home.clone());
            c.rules = Some(Arc::new(RuleMatcher::new(&rules, &base)));
            c.protect = Some(Arc::new(ctx));
            walk_phase(&c, &det, &Progress::default()).unwrap().0
        };
        let blocked = |r: &ScanResult, p: PathBuf| {
            r.nodes
                .iter()
                .find(|n| n.kind == NodeKind::Folder && Path::new(&n.path) == p)
                .unwrap_or_else(|| panic!("no folder row {p:?}"))
                .blocked
                .clone()
        };
        let unresolved =
            |b: Option<Blocked>| matches!(b, Some(Blocked::ProtectionUnresolved { .. }));

        // No value: everything is refused, the moved location and unrelated folders alike.
        let (b, h) = (base.clone(), home.clone());
        let ctx = ProtectContext::new(
            move |k: &str| if k == "LOCALAPPDATA" { None } else { b(k) },
            &det,
        );
        assert!(ctx.unresolved().iter().all(|u| u.everywhere));
        let outside = CanonPath::new(&moved.join(r"Packages\App\LocalCache")).unwrap();
        assert!(
            ctx.unresolved_for(&outside).is_some(),
            "check_item refuses it too"
        );
        let r = scan(ctx);
        for p in [
            moved.join(r"Packages\App\LocalCache"),
            root.join("work"),
            h.join("stuff"),
        ] {
            assert!(unresolved(blocked(&r, p.clone())), "{p:?}");
        }

        // A value inside the user folder that cannot be compared: only the user folder.
        let (b, h2) = (base.clone(), home.clone());
        let ctx = ProtectContext::new(
            move |k: &str| {
                if k == "LOCALAPPDATA" {
                    Some(h2.join(r"AppData\Local\."))
                } else {
                    b(k)
                }
            },
            &det,
        );
        assert!(!ctx.unresolved().is_empty() && ctx.unresolved().iter().all(|u| !u.everywhere));
        let r = scan(ctx);
        assert!(unresolved(blocked(&r, home.join("stuff"))));
        assert_eq!(blocked(&r, root.join("work")), None);
    }

    /// C-4 (user 2026-12-01): a repository's `.git` folder is explain only, with its own
    /// reason; the repository folder and the rest of its contents stay selectable. `check_item`
    /// does not know rules or actions, so like the other action blocks this one is the scan's
    /// and `targets`' (M4 reaches paths only through `targets`).
    #[test]
    fn audit_c4_git_folder_itself_is_not_selectable() {
        use crate::core::rules::{Action, REPO_HISTORY_REASON};
        let fx = fixture();
        let root = fx.path();
        let home = root.join("home");
        let repo = home.join("p3");
        write_file(&repo.join(r".git\HEAD"), 10);
        write_file(&repo.join(r".git\objects\pack.bin"), 5000);
        write_file(&repo.join(r".git\objects\pack\pack-1.pack"), 5000);
        write_file(&repo.join("package.json"), 10);
        write_file(&repo.join(r"src\a.ts"), 10);
        let env = env_for(&home);
        let det = SyncRootDetection::with_roots(Vec::new());
        let mut c = cfg(root);
        c.threshold = 1;
        c.user_home = Some(home.clone());
        c.rules = Some(Arc::new(RuleMatcher::new(
            &BuiltinRules::embedded().rules().unwrap().rules,
            &env,
        )));
        c.protect = Some(Arc::new(ProtectContext::new(env.clone(), &det)));
        let r = walk_phase(&c, &det, &Progress::default()).unwrap().0;
        let row = |p: PathBuf| {
            r.nodes
                .iter()
                .find(|n| n.kind == NodeKind::Folder && Path::new(&n.path) == p)
                .unwrap_or_else(|| panic!("no folder row {p:?}"))
        };

        let git = row(repo.join(".git"));
        let v = git.verdict.as_ref().unwrap();
        assert_eq!(
            (v.action, v.reason.as_str()),
            (Action::ExplainOnly, REPO_HISTORY_REASON)
        );
        assert_eq!(git.blocked, Some(Blocked::RepoHistory));
        assert_eq!(
            r.targets(git.id),
            Err(NoTarget::Blocked(Blocked::RepoHistory))
        );
        // Everything inside `.git` too: the history is in `objects` (audit M-3).
        for p in [repo.join(r".git\objects"), repo.join(r".git\objects\pack")] {
            let n = r
                .nodes
                .iter()
                .find(|n| Path::new(&n.path) == p)
                .unwrap_or_else(|| panic!("no row {p:?}"));
            assert_eq!(n.blocked, Some(Blocked::RepoHistory), "{p:?}");
            assert_eq!(
                r.targets(n.id),
                Err(NoTarget::Blocked(Blocked::RepoHistory))
            );
        }
        // The repository as a whole, and its working files, can still be picked.
        assert_eq!(r.targets(row(repo.clone()).id), Ok(vec![repo.clone()]));
        assert!(r.targets(row(repo.join("src")).id).is_ok());
    }

    /// C-5: with rules on and rule folders in the tree, the root totals, file count and
    /// skipped entries are what the rule-free (M2) scan gives; rules change rows and verdicts,
    /// never what is counted.
    #[test]
    fn audit_c5_rules_do_not_change_root_totals() {
        let fx = fixture();
        let root = fx.path().to_path_buf();
        let cleanup = m2_golden::build(&root);
        write_file(&root.join(r"proj\package.json"), 10);
        write_file(&root.join(r"proj\node_modules\pkg\index.js"), 3000);
        write_file(&root.join(r"proj\node_modules\pkg\lib\more.js"), 2000);
        write_file(&root.join(r"proj\.git\HEAD"), 10);
        write_file(&root.join(r"proj\src\a.ts"), 1500);
        write_file(&root.join(r"cache\.cache\x.bin"), 1200);

        let scan = |c: &ScanConfig| {
            scan_blocking(
                c,
                &SyncRootDetection::default(),
                &Win32Opener,
                &Progress::default(),
            )
            .expect("not cancelled")
        };
        let plain = scan(&m2_golden::config(&root));
        let mut c = m2_golden::config(&root);
        let env = env_for(c.user_home.as_deref().unwrap());
        c.rules = Some(Arc::new(RuleMatcher::new(
            &BuiltinRules::embedded().rules().unwrap().rules,
            &env,
        )));
        c.protect = Some(Arc::new(ProtectContext::new(
            env.clone(),
            &SyncRootDetection::default(),
        )));
        let ruled = scan(&c);
        drop(cleanup);

        assert!(
            ruled.nodes.iter().any(|n| n.rule_id.is_some()),
            "a rule folder is in the tree"
        );
        let key = |r: &ScanResult| {
            (
                r.summary.total_logical_bytes,
                r.summary.files,
                r.summary.skipped_count,
                r.summary.cloud_only_files,
                r.nodes[0].logical_bytes,
                r.nodes[0].tree_bytes,
                r.nodes[0].exclusive_bytes,
            )
        };
        assert_eq!(key(&ruled), key(&plain));
        assert_eq!(ruled.skipped.len(), plain.skipped.len());
    }
}

// M4 T3: what the scan records for quarantine (docs/plans/m4-quarantine.md).
mod m4_t3 {
    use super::t5::rules_cfg;
    use super::*;
    use crate::core::quarantine::fsops;
    use std::time::{Duration, SystemTime};
    use tree::{Blocked, BlockedGroup, NoTarget, NodeKind};

    fn run(c: &ScanConfig) -> ScanResult {
        walk_phase(
            c,
            &SyncRootDetection::with_roots(Vec::new()),
            &Progress::default(),
        )
        .expect("not cancelled")
        .0
    }

    fn at<'a>(r: &'a ScanResult, path: &Path) -> &'a FlatNode {
        r.nodes
            .iter()
            .find(|n| n.kind == NodeKind::Folder && Path::new(&n.path) == path)
            .unwrap_or_else(|| panic!("no folder row {path:?}"))
    }

    /// A project in a git repository with a `node_modules` ("안전").
    fn project(p: &Path) {
        write_file(&p.join("package.json"), 2);
        fs::create_dir_all(p.join(".git")).unwrap();
        write_file(&p.join(r"node_modules\dep\index.js"), 300);
    }

    fn age(path: &Path) {
        use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_577_836_800); // 2020-01-01
        let f = fs::OpenOptions::new()
            .access_mode(0x100) // FILE_WRITE_ATTRIBUTES
            .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS
            .open(path)
            .unwrap();
        f.set_times(fs::FileTimes::new().set_created(old).set_modified(old))
            .unwrap();
    }

    /// Q3: a `.git` below a stopping rule folder, where the walk does not look for
    /// repositories, is named on the row (the shallowest one, relative to the row); the
    /// verdict stays as it was. A folder whose own repository the verdict saw gets nothing.
    #[test]
    fn m4_t3_repo_inside_names_the_clone() {
        let fx = fixture();
        let root = fx.path().join("root");
        for p in ["a", "b", "c"] {
            project(&root.join(p));
        }
        fs::create_dir_all(root.join(r"a\node_modules\pkg\.git")).unwrap();
        write_file(&root.join(r"c\node_modules\x\y\.git"), 10); // a worktree's `.git` file
        fs::create_dir_all(root.join(r"c\node_modules\z\.git")).unwrap();
        // No repository of its own: the plain folder above names the clone too.
        write_file(&root.join(r"d\package.json"), 2);
        write_file(&root.join(r"d\node_modules\dep\index.js"), 300);
        fs::create_dir_all(root.join(r"d\node_modules\dep\.git")).unwrap();
        let r = run(&rules_cfg(&root, &fx.path().join("home"), 1));

        let a = at(&r, &root.join(r"a\node_modules"));
        assert_eq!(a.repo_inside.as_deref(), Some("pkg"));
        assert_eq!(a.blocked, None, "still selectable, through the warning");
        assert_eq!(at(&r, &root.join(r"b\node_modules")).repo_inside, None);
        assert_eq!(
            at(&r, &root.join(r"c\node_modules")).repo_inside.as_deref(),
            Some("z")
        );
        assert_eq!(at(&r, &root.join("a")).repo_inside, None, "a repository");
        assert_eq!(
            at(&r, &root.join("d")).repo_inside.as_deref(),
            Some(r"node_modules\dep")
        );
        assert_eq!(r.nodes[0].repo_inside, None, "it holds repositories");
    }

    /// D5: every selectable folder or file row has the id of the object at its path; blocked
    /// rows are not opened. `snapshot` gives the same facts selection used.
    #[test]
    fn m4_t3_file_ids_of_selectable_rows() {
        let fx = fixture();
        let root = fx.path().join("root");
        project(&root.join("a"));
        write_file(&root.join(r"keys\id.pfx"), 50);
        write_file(&root.join("big.bin"), 64);
        let r = run(&rules_cfg(&root, &fx.path().join("home"), 1));

        let mut blocked = 0;
        for n in &r.nodes {
            let open = n.blocked.is_none() && matches!(n.kind, NodeKind::Folder | NodeKind::File);
            match r.file_ids.get(&n.id) {
                Some(id) => {
                    assert!(open, "{}", n.path);
                    assert_eq!(*id, fsops::look_at(Path::new(&n.path)).unwrap().id);
                }
                None => {
                    assert!(!open, "{} has no id", n.path);
                    blocked += 1;
                }
            }
        }
        assert!(blocked > 0);
        assert!(r.summary.file_id_ms < 60_000);

        let nm = at(&r, &root.join(r"a\node_modules")).clone();
        let t = r.snapshot(nm.id).unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].path, root.join(r"a\node_modules"));
        assert!(t[0].snap.is_dir && !t[0].snap.below_stop_folder);
        assert!(t[0].snap.protection.is_empty());
        assert_eq!(t[0].file_id, r.file_ids.get(&nm.id).copied());
        assert_eq!(t[0].scan_bytes, nm.tree_bytes);
        let keys = at(&r, &root.join("keys"));
        assert!(matches!(
            r.snapshot(keys.id),
            Err(NoTarget::Blocked(Blocked::Protected { .. }))
        ));

        let mut r = r;
        r.mark_quarantined(nm.id);
        assert_eq!(
            r.targets(nm.id),
            Err(NoTarget::Blocked(Blocked::Quarantined))
        );
    }

    /// D5: each Temp member has its id and kind; the virtual row's snapshot gives every member
    /// as below a stopping rule folder.
    #[test]
    fn m4_t3_temp_members_have_ids() {
        let fx = fixture();
        let home = fx.path().join("home");
        let temp = home.join(r"AppData\Local\Temp");
        write_file(&temp.join("old.txt"), 100);
        write_file(&temp.join(r"olddir\x.txt"), 100);
        for p in ["old.txt", r"olddir\x.txt", "olddir"] {
            age(&temp.join(p));
        }
        write_file(&temp.join("recent.log"), 100);
        let r = run(&rules_cfg(fx.path(), &home, GIB));

        let virt = r
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Virtual)
            .expect("a virtual row");
        assert_eq!(virt.blocked, None);
        let mut t = r.snapshot(virt.id).unwrap();
        t.sort_by(|a, b| a.path.cmp(&b.path));
        let got: Vec<(PathBuf, bool, bool)> = t
            .iter()
            .map(|x| (x.path.clone(), x.snap.is_dir, x.snap.below_stop_folder))
            .collect();
        assert_eq!(
            got,
            vec![
                (temp.join("old.txt"), false, true),
                (temp.join("olddir"), true, true),
            ]
        );
        for x in &t {
            assert_eq!(x.file_id, Some(fsops::look_at(&x.path).unwrap().id));
            assert!(x.scan_bytes > 0);
        }
    }

    /// D5: a path that is now a link, the other kind, or gone gives no id.
    #[test]
    fn m4_t3_identify_refuses_links_kinds_and_missing() {
        let fx = fixture();
        let dir = fx.path().join("d");
        write_file(&dir.join("f.txt"), 10);
        junction(&fx.path().join("link"), &dir);
        assert!(identify(&dir, true).is_some());
        assert!(identify(&dir, false).is_none());
        assert!(identify(&dir.join("f.txt"), false).is_some());
        assert!(identify(&dir.join("f.txt"), true).is_none());
        assert!(identify(&fx.path().join("link"), true).is_none());
        assert!(identify(&fx.path().join("gone"), true).is_none());
    }

    /// D5 cost on the kept bench fixture (read only; T9 measures it again). Run with
    /// `cargo test --lib m4_t3_bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn m4_t3_bench_file_id_cost() {
        let root = Path::new(r"C:\ClearCache_TestZone\bench-node-modules-3000");
        if !root.is_dir() {
            return;
        }
        for _ in 0..3 {
            let r = run(&rules_cfg(root, root, GIB));
            let members: usize = r.temp_members.iter().map(|t| t.paths.len()).sum();
            println!(
                "rows={} ids={} temp_members={} walk_ms={} file_id_ms={}",
                r.nodes.len(),
                r.file_ids.len(),
                members,
                r.summary.elapsed_ms,
                r.summary.file_id_ms
            );
        }
    }

    /// A row blocked after the totals moves its bytes into its column's blocked part once (D24);
    /// a second reason for the same row changes nothing.
    #[test]
    fn m4_t3_block_rows_moves_bytes_once() {
        let fx = fixture();
        let root = fx.path().join("root");
        project(&root.join("a"));
        let mut r = run(&rules_cfg(&root, &fx.path().join("home"), 1));
        let nm = at(&r, &root.join(r"a\node_modules")).clone();
        let other = |r: &ScanResult| -> u64 {
            r.summary
                .categories
                .iter()
                .find(|c| Some(c.category) == nm.category)
                .unwrap()
                .blocked
                .iter()
                .filter(|b| b.group == BlockedGroup::Other)
                .map(|b| b.bytes)
                .sum()
        };
        let before = other(&r);
        tree::block_rows(
            &mut r.nodes,
            &mut r.summary.categories,
            vec![
                (nm.id, Blocked::Unidentified),
                (nm.id, Blocked::Quarantined),
            ],
        );
        assert_eq!(r.nodes[nm.id as usize].blocked, Some(Blocked::Unidentified));
        assert_eq!(other(&r), before + nm.tree_bytes);
    }
}

/// M5 D7: a folder of 1 GiB or more keeps the names of its ten largest folders, small ones
/// included; a smaller folder keeps none.
#[test]
fn m5_top_dirs_for_big_folders_only() {
    let fx = fixture();
    let root = fx.path();
    crate::core::testzone::sparse_file(&root.join(r"big\huge\x.bin"), GIB);
    for i in 1..=11usize {
        write_file(
            &root.join("big").join(format!("d{i:02}")).join("f.bin"),
            2000 + i * 10,
        );
    }
    write_file(&root.join(r"small\a\f.bin"), 3000);
    let (r, _) = walk_only(&cfg(root));
    let big = node(&r, "big");
    let want: Vec<String> = std::iter::once("huge".to_string())
        .chain((3..=11).rev().map(|i| format!("d{i:02}")))
        .collect();
    assert_eq!(big.top_dirs, want);
    assert!(node(&r, "small").top_dirs.is_empty());
}
