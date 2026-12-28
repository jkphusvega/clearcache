//! Dev-only timing of what a check costs (M3 verification 4 and 4-2, T13). Not part of the
//! installer.
//!
//! cargo run --release --example select_bench -- --root <dir> [--rule node_modules]
//!     [--with <folder>]... [--threshold-mib N] [--repeat N]
//!
//! Scans `<dir>` as the user folder, then does what checking does, the same way the selection
//! worker does it (`core::selection`): every selectable member of the `--rule` group, plus each
//! `--with` folder (a tree row, e.g. a pnpm store), is counted as its own scope (one thread,
//! fewest files first, `OnUnreadable::Fail`). Then the total is made both ways: from the kept
//! lists (`union_total`, D18) and by recounting all their roots on disk (D21), which must agree.
//! Prints times, kept keys and the process's working set after each stage.

use std::process::ExitCode;
use std::time::Instant;

use clearcache_lib::core::accounting::{
    self, union_total, OnUnreadable, Scope, ScopeResult, SharedFile, Win32Opener,
};
use clearcache_lib::core::scan::progress::Progress;
use clearcache_lib::core::scan::{self, syncroots, ScanConfig, DEFAULT_THRESHOLD};
use clearcache_lib::core::targets;

fn mib(b: u64) -> f64 {
    b as f64 / (1u64 << 20) as f64
}

/// (working set, peak working set) in bytes.
fn memory() -> (u64, u64) {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: `c` is a valid out buffer of the size given in `cb`.
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) }.is_ok();
    if ok {
        (c.WorkingSetSize as u64, c.PeakWorkingSetSize as u64)
    } else {
        (0, 0)
    }
}

fn stage(name: &str) {
    let (ws, peak) = memory();
    println!("mem[{name}] working_set={:.1} MiB peak={:.1} MiB", mib(ws), mib(peak));
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let values = |name: &str| -> Vec<String> {
        args.windows(2)
            .filter(|w| w[0] == name)
            .map(|w| w[1].clone())
            .collect()
    };
    let Some(root) = value("--root") else {
        eprintln!("usage: select_bench --root <dir> [--rule <id>] [--with <folder>]... [--threshold-mib N] [--repeat N]");
        return ExitCode::from(2);
    };
    let rule = value("--rule").unwrap_or_else(|| "node_modules".into());
    let with: Vec<String> = values("--with");
    let repeat: usize = value("--repeat").and_then(|v| v.parse().ok()).unwrap_or(1);
    let threshold = value("--threshold-mib")
        .and_then(|v| v.parse::<u64>().ok())
        .map(|m| m << 20)
        .unwrap_or(DEFAULT_THRESHOLD);

    let target = targets::user_home_target(std::path::PathBuf::from(&root));
    let cfg = ScanConfig::for_target(&target, threshold);
    let sync = syncroots::detect_system();
    stage("start");
    let t = Instant::now();
    let Some(result) = scan::scan_blocking(&cfg, &sync, &Win32Opener, &Progress::new()) else {
        eprintln!("scan cancelled");
        return ExitCode::FAILURE;
    };
    println!(
        "scan files={} nodes={} groups={} ms={}",
        result.summary.files,
        result.nodes.len(),
        result.groups.len(),
        t.elapsed().as_millis()
    );
    stage("scan");

    // The rows a group press plus the `--with` presses would check.
    let mut rows: Vec<u32> = result
        .groups
        .iter()
        .filter(|g| g.rule_id == rule)
        .flat_map(|g| g.members.iter().copied())
        .filter(|&id| result.nodes[id as usize].blocked.is_none())
        .collect();
    for w in &with {
        let Some(n) = result
            .nodes
            .iter()
            .find(|n| n.path.eq_ignore_ascii_case(w.trim_end_matches('\\')))
        else {
            eprintln!("--with {w}: not a row of this scan (lower --threshold-mib?)");
            return ExitCode::FAILURE;
        };
        if let Some(b) = &n.blocked {
            eprintln!("--with {w}: not selectable ({b:?})");
            return ExitCode::FAILURE;
        }
        rows.push(n.id);
    }
    if rows.is_empty() {
        eprintln!("no selectable rows for rule {rule}");
        return ExitCode::FAILURE;
    }
    // Fewest files first, as the group and auto tiers run (T11).
    rows.sort_by_key(|&id| result.nodes[id as usize].files.unwrap_or(0));
    let roots: Vec<_> = rows
        .iter()
        .map(|&id| result.roots(id).expect("roots"))
        .collect();
    println!("rows={} (rule {rule}: {}, with: {})", rows.len(), rows.len() - with.len(), with.len());

    for run in 1..=repeat {
        println!("--- run {run}");
        let mut kept: Vec<ScopeResult> = Vec::new();
        let mut times: Vec<u128> = Vec::new();
        let all = Instant::now();
        for (i, &id) in rows.iter().enumerate() {
            let scope = Scope {
                node_id: id,
                roots: roots[i].clone(),
                nodes: Vec::new(),
                unreadable: OnUnreadable::Fail,
            };
            let t = Instant::now();
            let out = accounting::account(&scope, &Win32Opener, &sync, cfg.max_depth, &Progress::new())
                .expect("not cancelled");
            times.push(t.elapsed().as_millis());
            match out {
                Ok(r) => kept.push(r),
                Err(f) => {
                    eprintln!("row {} failed: {f:?}", result.nodes[id as usize].path);
                    return ExitCode::FAILURE;
                }
            }
        }
        let rows_ms = all.elapsed().as_millis();
        let mut sorted = times.clone();
        sorted.sort_unstable();
        let files: u64 = rows
            .iter()
            .map(|&id| result.nodes[id as usize].files.unwrap_or(0))
            .sum();
        println!(
            "rows total_ms={rows_ms} files={files} per_row_ms min={} median={} max={}",
            sorted[0],
            sorted[sorted.len() / 2],
            sorted[sorted.len() - 1]
        );
        let biggest = rows
            .iter()
            .zip(&times)
            .max_by_key(|(_, t)| **t)
            .map(|(&id, t)| (result.nodes[id as usize].files.unwrap_or(0), *t))
            .unwrap();
        println!("rows slowest files={} ms={}", biggest.0, biggest.1);
        let keys: usize = kept.iter().map(|r| r.shared_files.len()).sum();
        let key_bytes = std::mem::size_of::<(accounting::FileKey, SharedFile)>();
        println!(
            "kept keys={keys} (cap {}) entry={key_bytes} B est={:.1} MiB",
            accounting::SHARED_KEYS_CAP,
            mib((keys * key_bytes) as u64)
        );
        stage("rows");

        let t = Instant::now();
        let refs: Vec<&ScopeResult> = kept.iter().collect();
        let u = union_total(&refs);
        println!(
            "union_total ms={} exclusive={} unverified={}",
            t.elapsed().as_millis(),
            u.exclusive_bytes,
            u.unverified_bytes
        );
        stage("union");

        let scope = Scope {
            node_id: rows[0],
            roots: roots.iter().flatten().cloned().collect(),
            nodes: Vec::new(),
            unreadable: OnUnreadable::Fail,
        };
        let t = Instant::now();
        let disk = accounting::account(&scope, &Win32Opener, &sync, cfg.max_depth, &Progress::new())
            .expect("not cancelled");
        let ms = t.elapsed().as_millis();
        match disk {
            Ok(r) => println!(
                "recount ms={ms} exclusive={} unverified={} same_as_union={}",
                r.total.exclusive_bytes,
                r.total.unverified_bytes,
                r.total.exclusive_bytes == u.exclusive_bytes
                    && r.total.unverified_bytes == u.unverified_bytes
            ),
            Err(f) => println!("recount ms={ms} failed: {f:?}"),
        }
        stage("recount");
    }
    ExitCode::SUCCESS
}
