//! M2 golden: the rule-free scan output compared with what the M2 commit (32e1962) wrote.
//!
//! The fixture builder and the normalisation below are run unchanged on the M2 commit to write
//! `testdata/m2_golden.json` (scripts/bench/make_m2_golden.ps1). They use only std and the
//! helpers M2 already had (`fixture`, `write_file`, `junction`), so both sides build the same
//! tree. Rest rows (M3) are left out; every other row must match field for field.

use super::*;
use serde_json::{json, Value};
use std::time::{Duration, SystemTime};

pub(super) const M2_COMMIT: &str = "32e1962";

fn set_mtime(path: &Path, t: SystemTime) {
    use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
    let f = fs::OpenOptions::new()
        .access_mode(0x100) // FILE_WRITE_ATTRIBUTES
        .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS
        .open(path)
        .unwrap();
    f.set_times(fs::FileTimes::new().set_created(t).set_modified(t))
        .unwrap();
}

fn run_tool(cmd: &str, args: &[&str], path: &Path) {
    let out = std::process::Command::new(cmd)
        .args(args)
        .arg(path)
        .output()
        .unwrap();
    assert!(out.status.success(), "{cmd} {args:?}: {out:?}");
}

/// Undoes the ACL deny and the offline attribute so the fixture can be removed.
pub(super) struct Cleanup(Vec<PathBuf>, Vec<PathBuf>);

impl Drop for Cleanup {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::process::Command::new("icacls")
                .arg(p)
                .args(["/remove:d", "*S-1-1-0"])
                .output();
        }
        for p in &self.1 {
            let _ = std::process::Command::new("attrib")
                .arg("-O")
                .arg(p)
                .output();
        }
    }
}

/// Sizes around the 1 KiB test threshold, a deep chain, a junction, hard links inside and
/// across folders, an unreadable folder, a cloud placeholder and several extensions.
pub(super) fn build(root: &Path) -> Cleanup {
    let files: &[(&str, usize)] = &[
        (r"big\a.bin", 6000),
        (r"big\sub\b.bin", 3000),
        (r"big\tiny\c.bin", 10),
        (r"mid\x.bin", 2000),
        (r"mid\y.txt", 1500),
        (r"mid\z.log", 1200),
        (r"mid\notes.md", 300),
        (r"small\y.bin", 500),
        (r"target\t.bin", 4000),
        (r"hl\orig.bin", 5000),
        (r"locked\secret.bin", 3000),
        (r"cloud\placeholder.bin", 2000),
        (r"cloud\real.dat", 1500),
        ("top.log", 10),
    ];
    let mut deep = PathBuf::from("deep");
    for _ in 0..10 {
        deep = deep.join("d");
    }
    let deep_file = deep.join("z.bin");
    for (rel, size) in files {
        write_file(&root.join(rel), *size);
    }
    write_file(&root.join(&deep_file), 1500);
    let when = SystemTime::UNIX_EPOCH + Duration::from_secs(1_622_505_600); // 2021-06-01
    for (rel, _) in files {
        set_mtime(&root.join(rel), when);
    }
    set_mtime(&root.join(&deep_file), when);
    // After the times are set: a link's directory entry keeps the times it was made with.
    fs::hard_link(root.join(r"hl\orig.bin"), root.join(r"hl\copy.bin")).unwrap();
    fs::create_dir_all(root.join("hl2")).unwrap();
    fs::hard_link(root.join(r"hl\orig.bin"), root.join(r"hl2\other.bin")).unwrap();
    junction(&root.join("link"), &root.join("target"));
    let placeholder = root.join(r"cloud\placeholder.bin");
    run_tool("attrib", &["+O"], &placeholder);
    let locked = root.join("locked");
    let out = std::process::Command::new("icacls")
        .arg(&locked)
        .args(["/deny", "*S-1-1-0:(RD)"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    Cleanup(vec![locked], vec![placeholder])
}

pub(super) fn config(root: &Path) -> ScanConfig {
    let mut c = cfg(root);
    c.threshold = 1024;
    c.accounting_roots = vec![root.to_path_buf()];
    c.user_home = Some(PathBuf::from(r"C:\Users\clearcache-test-nobody"));
    c
}

/// Error text is localised; keep only the OS error code.
fn reason(s: &str) -> String {
    match s.find("(os error") {
        Some(i) => s[i..].to_string(),
        None => s.to_string(),
    }
}

pub(super) fn normalise(r: &ScanResult, root: &Path) -> Value {
    let v = serde_json::to_value(r).unwrap();
    let root_s = root.to_string_lossy().into_owned();
    let rel = |p: &str| -> String {
        p.strip_prefix(root_s.as_str())
            .unwrap_or(p)
            .trim_start_matches('\\')
            .to_string()
    };
    let nodes = v["nodes"].as_array().unwrap();
    let fields = [
        "name",
        "logical_bytes",
        "files",
        "exclusive_bytes",
        "shared_bytes",
        "unverified_files",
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
    ];
    let rows: Vec<Value> = nodes
        .iter()
        .filter(|n| n.get("kind").and_then(Value::as_str) != Some("rest"))
        .map(|n| {
            let mut o = serde_json::Map::new();
            o.insert("path".into(), json!(rel(n["path"].as_str().unwrap())));
            let parent = n["parent_id"]
                .as_u64()
                .map(|p| rel(nodes[p as usize]["path"].as_str().unwrap()));
            o.insert("parent".into(), json!(parent));
            for f in fields {
                let mut x = n.get(f).cloned().unwrap_or(Value::Null);
                if f == "name" && n["parent_id"].is_null() {
                    x = json!("<root>");
                }
                o.insert(f.into(), x);
            }
            Value::Object(o)
        })
        .collect();
    let s = &v["summary"];
    let skipped: Vec<Value> = v["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| {
            json!({
                "path": rel(k["path"].as_str().unwrap()),
                "reason": reason(k["reason"].as_str().unwrap()),
            })
        })
        .collect();
    json!({
        "summary": {
            "total_logical_bytes": s["total_logical_bytes"],
            "files": s["files"],
            "skipped_count": s["skipped_count"],
            "cloud_only_files": s["cloud_only_files"],
            "accounting_status": s["accounting_status"],
            "threshold_bytes": s["threshold_bytes"],
        },
        "nodes": rows,
        "skipped": skipped,
    })
}

/// Builds the fixture, scans it (walk and accounting) and returns the normalised output.
pub(super) fn scan_fixture() -> Value {
    let fx = fixture();
    let root = fx.path().to_path_buf();
    let cleanup = build(&root);
    let r = scan_blocking(
        &config(&root),
        &SyncRootDetection::default(),
        &Win32Opener,
        &Progress::default(),
    )
    .expect("not cancelled");
    let out = normalise(&r, &root);
    drop(cleanup);
    out
}

/// Writes the normalised output to `M2_GOLDEN_OUT`. Run on the M2 commit by
/// `scripts/bench/make_m2_golden.ps1`; ignored in normal test runs.
#[test]
#[ignore]
fn write_golden() {
    let out = std::env::var("M2_GOLDEN_OUT").expect("set M2_GOLDEN_OUT");
    let v = scan_fixture();
    fs::write(out, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
}
