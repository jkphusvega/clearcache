//! Scan entry point: phase 1 walk → `ScanResult` (shown at once), phase 2 accounting →
//! `AccountingUpdate`s per node (D13).

pub mod attrs;
pub mod policy;
pub mod progress;
pub mod syncroots;
pub mod tree;
pub mod walk;

use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::core::accounting::{self, AccountingUpdate, FileOpener, OnUnreadable, Scope, ScopeNode};
use crate::core::apps::data::AppsData;
use crate::core::apps::env::{AppEnv, AppFolder, Win32AppEnv};
use crate::core::apps::link::{AppLink, VendorSummary};
use crate::core::apps::{inventory, AppInventory, SourceState, SourceStatus};
use crate::core::paths;
use crate::core::protect::{CanonPath, ItemSnapshot, ProtectContext, Unresolved};
use crate::core::quarantine::fsops::{self, FileId};
use crate::core::rules::pattern::RuleMatcher;
use crate::core::rules::source::{self as rule_source, BuiltinRules};
use crate::core::rules::{Category, Verdict};
use crate::core::targets::{ScanTarget, TargetKind};
use policy::PolicyContext;
use progress::{Phase, Progress};
use std::sync::Arc;
use syncroots::SyncRootDetection;
use walk::{AppBase, Skipped, TreeNode, WalkApps, WalkConfig};

pub const GIB: u64 = 1 << 30;
pub const DEFAULT_THRESHOLD: u64 = GIB;
pub const MAX_DEPTH: usize = 512;
/// Walk threads recurse up to `MAX_DEPTH` levels; debug builds need the room.
const STACK_BYTES: usize = 32 << 20;
const TOP_EXTS_SHOWN: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountingState {
    /// Not on the allow list: only `logical_bytes` (shown as "최대치(미검증)").
    None,
    /// Allow-listed, result not in yet ("계산 중").
    Pending,
    Done,
    Cancelled,
    /// The folder (or one below it) could not be read when accounting ran (D16):
    /// `FlatNode::accounting_failure` says which.
    Failed,
    /// Skipped for safety: inside a sync root, or sync-root detection failed entirely.
    Unverified,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtBytes {
    pub ext: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FlatNode {
    pub id: u32,
    pub parent_id: Option<u32>,
    /// The item's own path. Empty for rest and virtual rows, which stand for several items (the
    /// screen shows their parent's path). Selection, accounting and quarantine get their targets
    /// from `ScanResult::targets`, never from here (T5 audit 1).
    pub path: String,
    pub name: String,
    pub logical_bytes: Option<u64>,
    pub files: Option<u64>,
    pub exclusive_bytes: Option<u64>,
    pub shared_bytes: Option<u64>,
    pub unverified_files: u32,
    /// Bytes not confirmed (Q3, D16, D23); shown apart from `exclusive_bytes` as a maximum.
    pub unverified_bytes: u64,
    /// Temp members gone since the scan (D23).
    pub vanished_roots: u32,
    pub accounting_failure: Option<accounting::Failure>,
    pub accounting: AccountingState,
    pub partial: bool,
    pub skipped_descendants: u32,
    pub top_exts: Vec<ExtBytes>,
    /// Unix seconds of the newest file below.
    pub last_modified: Option<i64>,
    pub tag: Option<&'static str>,
    pub is_file: bool,
    pub is_link: bool,
    pub in_sync_root: bool,
    pub read_only_volume: bool,
    pub kind: tree::NodeKind,
    /// Size at scan time; never updated by accounting. The strip, the shares and the tree's
    /// order use it (D6).
    pub tree_bytes: u64,
    /// `false` for a group member shown only in its group (1B).
    pub in_tree: bool,
    pub rule_id: Option<String>,
    pub group_id: Option<u32>,
    pub verdict: Option<Verdict>,
    /// Which of the five columns this row counts in (D15). Only end rows are summed.
    pub category: Option<Category>,
    /// Why the row cannot be selected; `None` only for a judged row that can be. A row without
    /// a verdict is `NotJudged` (T5 audit 7).
    pub blocked: Option<tree::Blocked>,
    /// Rest and virtual rows: how many items they stand for.
    pub item_count: Option<u32>,
    /// A `.git` below this folder that the verdict did not see (below a stopping rule folder,
    /// Q3): where it is, relative to the row. Kept out of auto-check and group presses, and
    /// checked only through the strong warning.
    pub repo_inside: Option<String>,
    /// An app data candidate's note (M4b): installed, install folder, no trace, or unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_link: Option<AppLink>,
    /// A vendor folder's count of its products' notes (M4b).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_vendor: Option<VendorSummary>,
    /// Largest folders directly inside (1 GiB folders only). Rust keeps them for the AI
    /// request; the screen sees them only in the preview (M5 D7, D8).
    #[serde(skip)]
    pub top_dirs: Vec<String>,
    /// What the AI said besides the verdict (M5 D10). `None` for every row it did not judge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ai: Option<crate::core::ai::AiNote>,
    /// The "직접 할 일" card this row offers (M6 D1). `None` for most rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<crate::core::rules::Task>,
}

/// The installed-app check behind the notes, for the line above the table (M4b). Stays on the
/// device: the log keeps only the states and counts.
#[derive(Debug, Clone, Serialize)]
pub struct AppsSummary {
    pub sources: Vec<SourceStatus>,
    /// Launchers found whose games were not checked.
    pub unsupported_launchers: Vec<String>,
    /// Install locations that could not be used (a core source's bad values).
    pub dropped_paths: u32,
    /// A core source not read: nothing is "설치 흔적 없음" in this scan.
    pub core_gap: Option<String>,
    pub no_trace_count: u32,
    pub no_trace_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseStatus {
    Running,
    Complete,
    Cancelled,
    /// Accounting had nothing to do.
    NotNeeded,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanSummary {
    /// The session's scan generation (eng review D4); 0 outside the app (CLI, tests).
    pub generation: u64,
    pub target_id: String,
    pub target_kind: TargetKind,
    pub root_display: String,
    pub total_logical_bytes: u64,
    pub files: u64,
    pub elapsed_ms: u64,
    pub accounting_ms: Option<u64>,
    /// Time spent recording which object each selectable row is (M4 eng review D5).
    pub file_id_ms: u64,
    pub accounting_status: PhaseStatus,
    pub skipped_count: u64,
    pub cloud_only_files: u64,
    pub drive_used_bytes: Option<u64>,
    pub unaccounted_bytes: Option<u64>,
    pub sync_root_detection: SyncRootDetection,
    /// The five columns (7D), with the part that cannot be selected (D24). Empty without rules.
    pub categories: Vec<tree::CategoryTotal>,
    /// The built-in rules failed to load: every folder shows "모름" (2B).
    pub rules_failed: Option<String>,
    /// Protected locations that could not be resolved (paths they cover are blocked).
    pub protection_unresolved: Vec<Unresolved>,
    pub threshold_bytes: u64,
    /// `None`: the scan reaches no app data base folder (eng review A2) or the data failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apps: Option<AppsSummary>,
    /// How many rows [AI로 판정] would send now (M5 D6). Set when the result is handed to the
    /// screen; 0 (not sent) elsewhere.
    #[serde(skip_serializing_if = "is_zero")]
    pub ai_candidates: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanResult {
    pub summary: ScanSummary,
    pub nodes: Vec<FlatNode>,
    /// Folders matched by the same rule (1B).
    pub groups: Vec<tree::RuleGroup>,
    /// Paths behind each Temp virtual row, for M3b accounting; kept off the screen.
    #[serde(skip)]
    pub temp_members: Vec<tree::TempMembers>,
    /// First `walk::SKIPPED_KEEP` entries; the full count is `summary.skipped_count`.
    pub skipped: Vec<Skipped>,
    /// Which object each selectable folder or file row was right after the scan (M4 eng review
    /// D5), by row id. Quarantine compares it with what it opens.
    #[serde(skip)]
    pub file_ids: HashMap<u32, FileId>,
}

/// One item an operation on a row acts on, with what the scan knew about it.
#[derive(Debug, Clone)]
pub struct Target {
    pub path: PathBuf,
    pub snap: ItemSnapshot,
    /// `None`: not recorded (a Temp member that could not be opened); quarantine skips it.
    pub file_id: Option<FileId>,
    pub scan_bytes: u64,
}

/// Everything a scan needs, derived from the target and the environment.
#[derive(Debug, Clone)]
pub struct ScanConfig {
    pub target_id: String,
    pub kind: TargetKind,
    pub root: PathBuf,
    pub root_display: String,
    pub threshold: u64,
    pub max_depth: usize,
    pub policy: PolicyContext,
    pub accounting_roots: Vec<PathBuf>,
    pub user_home: Option<PathBuf>,
    pub read_only_volume: bool,
    pub drive_used_bytes: Option<u64>,
    /// Rules matched during the walk (M3). `None` keeps the M2 walk unchanged.
    pub rules: Option<Arc<RuleMatcher>>,
    /// Protection context for the walk. `None` with rules on: built from the system and this
    /// scan's sync detection (`ProtectContext::from_system`).
    pub protect: Option<Arc<ProtectContext>>,
    /// The built-in rules failed to load (shown as a warning line).
    pub rules_failed: Option<String>,
    /// App data notes (M4b). `None`: none in this scan.
    pub apps: Option<AppsConfig>,
}

/// A candidate place this big stays a row (U-L1).
pub const APP_MIN_BYTES: u64 = 100 << 20;
/// Changed within this many days: not "설치 흔적 없음" (U-L1).
pub const APP_IDLE_DAYS: u32 = 90;
/// How long after the scan starts the inventory may take (eng review A1).
pub const APP_WAIT: Duration = Duration::from_secs(5);

/// Where app data candidates are and how the installed apps are read (M4b).
#[derive(Clone)]
pub struct AppsConfig {
    pub data: Arc<AppsData>,
    pub env: Arc<dyn AppEnv>,
    /// Base folders, and whether each is `AppData\LocalLow`.
    pub bases: Vec<(PathBuf, bool)>,
    pub min_bytes: u64,
    pub idle_days: u32,
    pub wait: Duration,
}

impl std::fmt::Debug for AppsConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppsConfig")
            .field("bases", &self.bases)
            .field("min_bytes", &self.min_bytes)
            .field("idle_days", &self.idle_days)
            .field("wait", &self.wait)
            .finish_non_exhaustive()
    }
}

impl AppsConfig {
    /// `None` when the scan root neither holds nor lies in a base folder (eng review A2). A
    /// base folder the shell does not give is left out: no notes below it.
    pub fn new(root: &Path, data: Arc<AppsData>, env: Arc<dyn AppEnv>) -> Option<Self> {
        let bases: Vec<(PathBuf, bool)> = [
            (AppFolder::LocalAppData, false),
            (AppFolder::LocalAppDataLow, true),
            (AppFolder::RoamingAppData, false),
        ]
        .into_iter()
        .filter_map(|(f, low)| env.folder(f).map(|p| (p, low)))
        .collect();
        let reached = bases
            .iter()
            .any(|(b, _)| paths::is_within(root, b) || paths::is_within(b, root));
        reached.then(|| Self {
            data,
            env,
            bases,
            min_bytes: APP_MIN_BYTES,
            idle_days: APP_IDLE_DAYS,
            wait: APP_WAIT,
        })
    }

    fn walk(&self) -> WalkApps {
        WalkApps {
            bases: self
                .bases
                .iter()
                .map(|(p, low)| AppBase {
                    comps: paths::components(p),
                    low: *low,
                })
                .collect(),
            skip: self.data.skip.clone(),
            min_bytes: self.min_bytes,
            save: self.data.save_patterns.clone(),
        }
    }
}

/// The built-in app data, parsed once. `None` when it fails: the feature is off (plan "데이터").
pub fn builtin_apps() -> Option<Arc<AppsData>> {
    static DATA: OnceLock<Option<Arc<AppsData>>> = OnceLock::new();
    DATA.get_or_init(|| crate::core::apps::data::builtin().data)
        .clone()
}

impl ScanConfig {
    pub fn for_target(t: &ScanTarget, threshold: u64) -> Self {
        let system_root = paths::windows_dir();
        let system_drive = system_root
            .as_deref()
            .and_then(paths::drive_letter)
            .unwrap_or('C');
        let drive = t.drive_letter();
        Self {
            target_id: t.id.clone(),
            kind: t.kind,
            root: t.root.clone(),
            root_display: t.root_display.clone(),
            threshold,
            max_depth: MAX_DEPTH,
            policy: PolicyContext {
                drive_root: (t.kind == TargetKind::Drive).then(|| t.root.clone()),
                system_root: system_root.clone(),
                quarantine_root: policy::quarantine_root(system_root.as_deref()),
            },
            accounting_roots: default_accounting_roots(system_root.as_deref(), drive),
            user_home: paths::lookup("USERPROFILE"),
            // Only the system drive can be quarantined (same-volume rename); others are view-only.
            read_only_volume: drive != Some(system_drive),
            drive_used_bytes: match (t.kind, t.total_bytes, t.free_bytes) {
                (TargetKind::Drive, Some(total), Some(free)) => Some(total.saturating_sub(free)),
                _ => None,
            },
            rules: Some(builtin_rules().0),
            protect: None,
            rules_failed: builtin_rules().1,
            apps: builtin_apps().and_then(|d| AppsConfig::new(&t.root, d, Arc::new(Win32AppEnv))),
        }
    }
}

/// The built-in rules, compiled once per process against the OS folders (`paths::lookup`),
/// and the load error if any. A file that fails to load yields no rules; the walk still runs
/// and every folder is "모름".
pub fn builtin_rules() -> (Arc<RuleMatcher>, Option<String>) {
    static RULES: OnceLock<(Arc<RuleMatcher>, Option<String>)> = OnceLock::new();
    RULES
        .get_or_init(|| {
            let loaded = rule_source::load(&BuiltinRules::embedded());
            (
                Arc::new(RuleMatcher::new(&loaded.set.rules, &paths::lookup)),
                loaded.failed,
            )
        })
        .clone()
}

/// Now as FILETIME (100 ns since 1601), the clock the listings use.
fn filetime_now() -> u64 {
    let since_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (since_unix.as_secs() + 11_644_473_600) * 10_000_000
        + u64::from(since_unix.subsec_nanos()) / 100
}

/// M2 allow list for `exclusive_bytes`: WinSxS, uv cache, pnpm store locations.
pub fn default_accounting_roots(
    system_root: Option<&Path>,
    scan_drive: Option<char>,
) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(sr) = system_root {
        roots.push(sr.join("WinSxS"));
    }
    if let Some(lad) = paths::lookup("LOCALAPPDATA") {
        roots.push(lad.join("uv").join("cache"));
        roots.push(lad.join("pnpm").join("store"));
        roots.push(lad.join("pnpm-store"));
    }
    if let Some(home) = paths::lookup("USERPROFILE") {
        roots.push(home.join(".pnpm-store"));
    }
    if let Some(d) = scan_drive {
        roots.push(PathBuf::from(format!(r"{d}:\.pnpm-store")));
    }
    roots
}

/// `max(0, used − scanned)`: hard links inflate the scanned total, so it is an approximation (D15).
pub fn unaccounted_bytes(drive_used: u64, total_logical: u64) -> u64 {
    drive_used.saturating_sub(total_logical)
}

pub(crate) fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .stack_size(STACK_BYTES)
            .thread_name(|i| format!("scan-{i}"))
            .build()
            .expect("scan thread pool")
    })
}

/// What phase 2 needs from phase 1.
#[derive(Debug, Clone)]
pub struct AccountingPlan {
    pub scopes: Vec<Scope>,
    pub max_depth: usize,
}

/// Phase 1. `None` if cancelled.
pub fn walk_phase(
    cfg: &ScanConfig,
    sync: &SyncRootDetection,
    progress: &Progress,
) -> Option<(ScanResult, AccountingPlan)> {
    progress.begin_phase(Phase::Walk);
    let started = Instant::now();
    let inventory_job = cfg
        .apps
        .as_ref()
        .map(|a| inventory::spawn(a.env.clone(), a.data.clone(), started + a.wait));
    let protect = cfg.rules.as_ref().map(|_| {
        cfg.protect
            .clone()
            .unwrap_or_else(|| Arc::new(ProtectContext::from_system(sync)))
    });
    let scan_start = filetime_now();
    let wcfg = WalkConfig {
        threshold: cfg.threshold,
        max_depth: cfg.max_depth,
        policy: cfg.policy.clone(),
        rules: cfg.rules.clone(),
        protect: protect.clone(),
        apps: cfg.apps.as_ref().map(|a| Arc::new(a.walk())),
    };
    let out = pool().install(|| walk::walk(&cfg.root, &cfg.root_display, &wcfg, progress))?;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    // The walk usually outlasts the inventory; if not, wait for it up to its deadline.
    let inventory: Option<AppInventory> = inventory_job.map(inventory::Pending::wait);
    // Roots found by their markers join the detection, so flattening, accounting and selection
    // treat them like registered ones. Callers take the detection from the summary from here on.
    let mut merged = sync.clone();
    merged.add_marker_roots(&out.marker_roots);
    let sync = &merged;

    // `flatten` recurses as deep as the walk did (`MAX_DEPTH`), so it runs on the walk pool's
    // large stacks too, not on the caller's thread (2 MB for a Tauri blocking task).
    let tidied =
        pool().install(|| {
            let mut nodes = Vec::new();
            let mut facts = Vec::new();
            flatten(out.root, None, cfg, sync, &mut nodes, &mut facts);
            tree::tidy(
                nodes,
                facts,
                &tree::TidyInput {
                    rules: cfg.rules.as_deref(),
                    ctx: protect.as_deref(),
                    threshold: cfg.threshold,
                    read_only_volume: cfg.read_only_volume,
                    scan_start,
                    rules_failed: cfg.rules_failed.is_some(),
                    apps: cfg.apps.as_ref().zip(inventory.as_ref()).map(|(a, inv)| {
                        tree::AppsInput {
                            inventory: inv,
                            data: &a.data,
                            idle_days: a.idle_days,
                            min_bytes: a.min_bytes,
                        }
                    }),
                },
            )
        });
    let mut nodes = tidied.nodes;
    let mut categories = tidied.categories;
    let mut temp_members = tidied.temp_members;
    let id_started = Instant::now();
    let file_ids =
        pool().install(|| record_file_ids(&mut nodes, &mut categories, &mut temp_members));
    let file_id_ms = id_started.elapsed().as_millis() as u64;
    let plan = plan_accounting(&mut nodes, cfg, sync);
    let root = &nodes[0];
    let total = root.logical_bytes.unwrap_or(0);
    let summary = ScanSummary {
        ai_candidates: 0,
        generation: 0,
        target_id: cfg.target_id.clone(),
        target_kind: cfg.kind,
        root_display: cfg.root_display.clone(),
        total_logical_bytes: total,
        files: root.files.unwrap_or(0),
        elapsed_ms,
        accounting_ms: None,
        file_id_ms,
        accounting_status: if plan.scopes.is_empty() {
            PhaseStatus::NotNeeded
        } else {
            PhaseStatus::Running
        },
        skipped_count: out.skipped_count,
        cloud_only_files: out.cloud_only_files,
        drive_used_bytes: cfg.drive_used_bytes,
        unaccounted_bytes: cfg.drive_used_bytes.map(|u| unaccounted_bytes(u, total)),
        sync_root_detection: sync.clone(),
        categories,
        rules_failed: cfg.rules_failed.clone(),
        protection_unresolved: protect
            .as_ref()
            .map(|c| c.unresolved().to_vec())
            .unwrap_or_default(),
        threshold_bytes: cfg.threshold,
        apps: inventory.as_ref().map(|inv| apps_summary(inv, &nodes)),
    };
    Some((
        ScanResult {
            summary,
            nodes,
            groups: tidied.groups,
            temp_members,
            skipped: out.skipped,
            file_ids,
        },
        plan,
    ))
}

/// Collects the installed apps on a thread of its own until `wait` after `started`.
fn apps_summary(inv: &AppInventory, nodes: &[FlatNode]) -> AppsSummary {
    let no_trace: Vec<&FlatNode> = nodes
        .iter()
        .filter(|n| n.in_tree && matches!(n.app_link, Some(AppLink::NoTrace { .. })))
        .collect();
    AppsSummary {
        sources: inv.sources.clone(),
        unsupported_launchers: inv.unsupported_launchers.clone(),
        dropped_paths: inv.dropped_paths,
        core_gap: inv.core_gap(),
        no_trace_count: no_trace.len() as u32,
        no_trace_bytes: no_trace.iter().map(|n| n.tree_bytes).sum(),
    }
}

/// Opens every selectable folder or file row, and every member of a selectable Temp virtual
/// row, to record which object it is (M4 eng review D5). A row that cannot be opened, or that is
/// now a link or the other kind, is blocked as "확인 불가"; a Temp member that cannot is left
/// without an id and skipped by quarantine. Blocked rows are not opened (sync roots, cloud).
fn record_file_ids(
    nodes: &mut [FlatNode],
    categories: &mut [tree::CategoryTotal],
    temp: &mut [tree::TempMembers],
) -> HashMap<u32, FileId> {
    use rayon::prelude::*;
    let rows: Vec<(u32, PathBuf, bool)> = nodes
        .iter()
        .filter(|n| n.blocked.is_none())
        .filter(|n| matches!(n.kind, tree::NodeKind::Folder | tree::NodeKind::File))
        .map(|n| {
            (
                n.id,
                PathBuf::from(&n.path),
                n.kind == tree::NodeKind::Folder,
            )
        })
        .collect();
    let looked: Vec<(u32, Option<FileId>)> = rows
        .par_iter()
        .map(|(id, path, is_dir)| (*id, identify(path, *is_dir)))
        .collect();
    let mut ids = HashMap::new();
    let mut blocks = Vec::new();
    for (id, fid) in looked {
        match fid {
            Some(f) => {
                ids.insert(id, f);
            }
            None => blocks.push((id, tree::Blocked::Unidentified)),
        }
    }
    tree::block_rows(nodes, categories, blocks);
    for t in temp.iter_mut() {
        if nodes
            .get(t.node_id as usize)
            .is_none_or(|n| n.blocked.is_some())
        {
            continue;
        }
        t.file_ids = t
            .paths
            .par_iter()
            .zip(t.is_dir.par_iter())
            .map(|(p, d)| identify(p, *d))
            .collect();
    }
    ids
}

/// The object at `path` if it is still a plain folder (`is_dir`) or file, not a link.
fn identify(path: &Path, is_dir: bool) -> Option<FileId> {
    let info = fsops::look_at(path).ok()?;
    (!info.is_reparse() && info.is_dir == is_dir).then_some(info.id)
}

/// Phase 2. Returns whether it completed (false = cancelled).
pub fn accounting_phase(
    plan: &AccountingPlan,
    opener: &dyn FileOpener,
    sync: &SyncRootDetection,
    progress: &Progress,
    on_update: &mut (dyn FnMut(AccountingUpdate) + Send),
) -> bool {
    progress.begin_phase(Phase::Accounting);
    pool().install(|| {
        accounting::run(
            &plan.scopes,
            opener,
            sync,
            plan.max_depth,
            progress,
            on_update,
        )
    })
}

impl ScanResult {
    /// The paths an operation on row `id` acts on, or why it cannot. Selection, accounting and
    /// quarantine take their targets only from here, never from `FlatNode::path` (T5 audit 1).
    pub fn targets(&self, id: u32) -> Result<Vec<PathBuf>, tree::NoTarget> {
        tree::targets(&self.nodes, &self.temp_members, id)
    }

    /// `targets` with each path's size at scan time, for an accounting scope (D16, D23).
    pub fn roots(&self, id: u32) -> Result<Vec<accounting::Root>, tree::NoTarget> {
        let paths = self.targets(id)?;
        let bytes: Vec<u64> = match self.nodes[id as usize].kind {
            tree::NodeKind::Virtual => self
                .temp_members
                .iter()
                .find(|t| t.node_id == id)
                .map(|t| t.bytes.clone())
                .unwrap_or_default(),
            _ => vec![self.nodes[id as usize].tree_bytes],
        };
        Ok(paths
            .into_iter()
            .enumerate()
            .map(|(i, path)| accounting::Root {
                path,
                scan_bytes: bytes.get(i).copied().unwrap_or(0),
            })
            .collect())
    }

    /// `targets` with what the scan knew about each item, for the re-check right before a
    /// move (`check_item`, M4 design 3): the same facts selection used, never rebuilt from the
    /// screen (eng review scope check 2).
    pub fn snapshot(&self, id: u32) -> Result<Vec<Target>, tree::NoTarget> {
        let roots = self.roots(id)?;
        let x = &self.nodes[id as usize];
        if x.kind == tree::NodeKind::Virtual {
            let t = self
                .temp_members
                .iter()
                .find(|t| t.node_id == id)
                .ok_or(tree::NoTarget::NoMembers)?;
            return Ok(roots
                .into_iter()
                .enumerate()
                .map(|(i, r)| Target {
                    path: r.path,
                    snap: ItemSnapshot {
                        is_dir: t.is_dir.get(i).copied().unwrap_or(false),
                        protection: Default::default(),
                        below_stop_folder: true,
                    },
                    file_id: t.file_ids.get(i).copied().flatten(),
                    scan_bytes: r.scan_bytes,
                })
                .collect());
        }
        let protection = x
            .verdict
            .as_ref()
            .map(|v| v.protections.clone())
            .unwrap_or_default();
        Ok(roots
            .into_iter()
            .map(|r| Target {
                path: r.path,
                snap: ItemSnapshot {
                    is_dir: x.kind == tree::NodeKind::Folder,
                    protection: protection.clone(),
                    below_stop_folder: false,
                },
                file_id: self.file_ids.get(&id).copied(),
                scan_bytes: r.scan_bytes,
            })
            .collect())
    }

    /// Row `id` went to quarantine: it cannot be selected again in this scan.
    pub fn mark_quarantined(&mut self, id: u32) {
        self.set_blocked(id, Some(tree::Blocked::Quarantined));
    }

    /// Row `id`'s block, put back as it was when its quarantine was restored.
    pub fn set_blocked(&mut self, id: u32, blocked: Option<tree::Blocked>) {
        if let Some(n) = self.nodes.get_mut(id as usize) {
            n.blocked = blocked;
        }
    }

    pub fn apply(&mut self, u: &AccountingUpdate) {
        if let Some(n) = self.nodes.get_mut(u.node_id as usize) {
            if let Some(f) = u.failure {
                n.accounting = AccountingState::Failed;
                n.accounting_failure = Some(f);
                return;
            }
            n.unverified_bytes = u.unverified_bytes;
            n.vanished_roots = u.vanished_roots;
            n.accounting_failure = None;
            n.exclusive_bytes = Some(u.exclusive_bytes);
            n.shared_bytes = Some(u.shared_bytes);
            n.unverified_files = u.unverified_files;
            n.logical_bytes = Some(u.logical_bytes);
            n.accounting = AccountingState::Done;
        }
    }

    pub fn finish_accounting(&mut self, completed: bool, ms: u64) {
        if self.summary.accounting_status == PhaseStatus::NotNeeded {
            return;
        }
        self.summary.accounting_ms = Some(ms);
        self.summary.accounting_status = if completed {
            PhaseStatus::Complete
        } else {
            PhaseStatus::Cancelled
        };
        if !completed {
            for n in &mut self.nodes {
                if n.accounting == AccountingState::Pending {
                    n.accounting = AccountingState::Cancelled;
                }
            }
        }
    }
}

/// Both phases, synchronously (CLI and tests). Same structs as the Tauri path.
pub fn scan_blocking(
    cfg: &ScanConfig,
    sync: &SyncRootDetection,
    opener: &dyn FileOpener,
    progress: &Progress,
) -> Option<ScanResult> {
    let (mut result, plan) = walk_phase(cfg, sync, progress)?;
    let started = Instant::now();
    let mut updates = Vec::new();
    let sync = result.summary.sync_root_detection.clone();
    let completed = accounting_phase(&plan, opener, &sync, progress, &mut |u| updates.push(u));
    for u in &updates {
        result.apply(u);
    }
    result.finish_accounting(completed, started.elapsed().as_millis() as u64);
    Some(result)
}

fn filetime_to_unix(ft: u64) -> Option<i64> {
    (ft > 0).then(|| (ft as i64 - 116_444_736_000_000_000) / 10_000_000)
}

/// Pre-order flattening; siblings sorted by size, largest first (unmeasured last, then by name).
fn flatten(
    mut n: TreeNode,
    parent: Option<u32>,
    cfg: &ScanConfig,
    sync: &SyncRootDetection,
    out: &mut Vec<FlatNode>,
    facts: &mut Vec<tree::NodeFacts>,
) {
    let id = out.len() as u32;
    facts.push(tree::NodeFacts {
        rule: n.rule,
        stop: n.stop,
        protections: std::mem::take(&mut n.protections),
        repo_root: n.repo_root,
        contains_repo: n.contains_repo,
        in_repo: n.in_repo,
        mail_bytes: n.mail_bytes,
        members: std::mem::take(&mut n.members),
        direct_entries: n.direct_entries,
        pinned: n.pinned,
        git_at: n.git_at.take(),
        app: match n.app_level {
            Some(level @ (1 | 2)) => Some(tree::AppFacts {
                level,
                low: n.app_low,
                exe_files: n.exe_files,
                save_files: n.save_files,
                save_example: n.save_example.take(),
                direct_dirs: n.direct_dirs,
                latest: n.latest_touch.max(n.latest_mtime),
                unreadable: n.skipped_descendants > 0,
            }),
            _ => None,
        },
    });
    let mut exts: Vec<_> = n.exts.drain().collect();
    exts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    exts.truncate(TOP_EXTS_SHOWN);
    out.push(FlatNode {
        id,
        parent_id: parent,
        path: n.path.to_string_lossy().into_owned(),
        name: n.name,
        logical_bytes: n.logical,
        files: n.files,
        exclusive_bytes: None,
        shared_bytes: None,
        unverified_files: 0,
        unverified_bytes: 0,
        vanished_roots: 0,
        accounting_failure: None,
        accounting: AccountingState::None,
        partial: n.skipped_descendants > 0,
        skipped_descendants: n.skipped_descendants,
        top_exts: exts
            .into_iter()
            .map(|(ext, bytes)| ExtBytes { ext, bytes })
            .collect(),
        last_modified: filetime_to_unix(n.latest_mtime),
        tag: n.tag,
        is_file: n.is_file,
        is_link: n.is_link,
        in_sync_root: sync.contains(&n.path),
        read_only_volume: cfg.read_only_volume,
        kind: if n.is_file {
            tree::NodeKind::File
        } else {
            tree::NodeKind::Folder
        },
        tree_bytes: n.logical.unwrap_or(0),
        in_tree: true,
        rule_id: None,
        group_id: None,
        verdict: None,
        category: None,
        blocked: None,
        item_count: None,
        repo_inside: None,
        app_link: None,
        app_vendor: None,
        top_dirs: n.top_dirs,
        ai: None,
        task: None,
    });
    n.children.sort_by(|a, b| {
        b.logical
            .unwrap_or(0)
            .cmp(&a.logical.unwrap_or(0))
            .then_with(|| a.logical.is_none().cmp(&b.logical.is_none()))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    for c in n.children {
        flatten(c, Some(id), cfg, sync, out, facts);
    }
}

/// Marks allow-listed nodes `Pending` (or `Unverified` when unsafe to open) and groups them
/// into scopes rooted at the topmost allow-listed node.
fn plan_accounting(
    nodes: &mut [FlatNode],
    cfg: &ScanConfig,
    sync: &SyncRootDetection,
) -> AccountingPlan {
    let mut scopes: Vec<Scope> = Vec::new();
    let home = cfg.user_home.as_deref().and_then(CanonPath::new);
    for n in nodes.iter_mut() {
        if n.kind != tree::NodeKind::Folder || n.logical_bytes.is_none() {
            continue;
        }
        let path = PathBuf::from(&n.path);
        if !cfg
            .accounting_roots
            .iter()
            .any(|r| paths::is_within(&path, r))
        {
            continue;
        }
        // Fail closed: without a usable user folder (missing, or one that cannot be put in
        // comparison form, such as one holding `..`) there is no telling what is inside it.
        // Compared in the same normalized form as `ProtectContext` (2nd audit C2).
        let blocked = n.in_sync_root
            || match &home {
                None => true,
                Some(h) => {
                    sync.all_failed && CanonPath::new(&path).is_none_or(|c| c.starts_with(h))
                }
            };
        if blocked {
            n.accounting = AccountingState::Unverified;
            continue;
        }
        n.accounting = AccountingState::Pending;
        let (id, scan_bytes) = (n.id, n.logical_bytes.unwrap_or(0));
        // Allow-listed folders keep M2's behavior for a folder that cannot be read (D16, R14).
        match scopes
            .iter_mut()
            .find(|s| paths::is_within(&path, &s.roots[0].path))
        {
            Some(s) => s.nodes.push(ScopeNode {
                id,
                path,
                scan_bytes,
            }),
            None => scopes.push(Scope::folder(id, path, scan_bytes, OnUnreadable::Skip)),
        }
    }
    AccountingPlan {
        scopes,
        max_depth: cfg.max_depth,
    }
}

/// One line per scan in `%LOCALAPPDATA%\ClearCache\logs\scan.log`.
pub fn append_scan_log(s: &ScanSummary) {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    append_log_line(&scan_log_line(s, ts));
}

/// Appends one line to `%LOCALAPPDATA%\ClearCache\logs\scan.log`; a failure is ignored.
pub fn append_log_line(line: &str) {
    use std::io::Write;
    let Some(dir) = paths::lookup("LOCALAPPDATA").map(|p| p.join("ClearCache").join("logs")) else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("scan.log"))
    {
        let _ = f.write_all(line.as_bytes());
    }
}

/// The log line for one scan: totals and, per sync-root source, its count or `ERR(reason)`
/// (eng review D11: a scan where every source failed must name every reason).
pub fn scan_log_line(s: &ScanSummary, ts: u64) -> String {
    let sync: Vec<String> = s
        .sync_root_detection
        .sources
        .iter()
        .map(|r| match &r.error {
            Some(e) => format!("{}=ERR({})", r.source, e.replace(['\r', '\n'], " ")),
            None => format!("{}={}", r.source, r.found),
        })
        .collect();
    // States and counts only: no app names, no reasons (they can hold paths), plan 조심할 점 16.
    let apps = match &s.apps {
        None => "-".to_string(),
        Some(a) => {
            let sources: Vec<String> = a
                .sources
                .iter()
                .map(|x| {
                    let state = match x.state {
                        SourceState::Ok => "ok",
                        SourceState::Absent => "absent",
                        SourceState::Failed(_) => "failed",
                        SourceState::Partial(_) => "partial",
                    };
                    format!("{:?}={state}:{}", x.source, x.entries)
                })
                .collect();
            format!(
                "[{}] launchers={} dropped={} no_trace={}",
                sources.join(" "),
                a.unsupported_launchers.len(),
                a.dropped_paths,
                a.no_trace_count
            )
        }
    };
    format!(
        "ts={ts} target={} root=\"{}\" bytes={} files={} walk_ms={} file_id_ms={} accounting={:?} accounting_ms={} skipped={} cloud_only={} sync=[{}] apps={}\n",
        s.target_id,
        s.root_display,
        s.total_logical_bytes,
        s.files,
        s.elapsed_ms,
        s.file_id_ms,
        s.accounting_status,
        s.accounting_ms.map(|m| m.to_string()).unwrap_or_else(|| "-".into()),
        s.skipped_count,
        s.cloud_only_files,
        sync.join(" "),
        apps,
    )
}

#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
pub(crate) mod tests_apps;
