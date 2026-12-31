//! Phase 1: `read_dir` + rayon parallel recursion. Sizes come from the directory listing
//! (`DirEntry::metadata` on Windows reads the find data), so no file is ever opened here.
//!
//! M3 (D3): each listing is read to the end before its folders are matched against the rules,
//! so `when` sees every file next to them. A "안전"/"아마 안전" rule stops the tree there (D9):
//! below it sizes and protection facts are still gathered, but there are no nodes, no rule
//! matching and no `.git`. Protection reasons are collected per folder and lifted to the
//! parent; only a built-in stopping rule folder bounds credential findings (D12).

use rayon::prelude::*;
use serde::Serialize;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::attrs::{self, EntryKind};
use super::policy::{DirDecision, DirPolicy, PolicyContext, TAG_SYSTEM};
use super::progress::Progress;
use super::syncroots;
use super::GIB;
use crate::core::apps::data::SavePatterns;
use crate::core::paths;
use crate::core::protect::{
    file_protection, CanonPath, ProtectContext, Protection, Protections, Reason, Stop,
};
use crate::core::rules::pattern::{is_install_root, RuleMatcher};
use crate::core::rules::{Rule, TargetMode};

pub const MAX_EXTS: usize = 32;
pub const PARALLEL_DEPTH: usize = 24;
pub const REASON_TOO_DEEP: &str = "너무 깊음";

/// Mail stores counted exactly for the "큰 개인 파일" pin; `exts` keeps only the top 32.
pub const MAIL_EXTS: &[&str] = &[".pst", ".ost"];

#[derive(Debug, Clone, Serialize)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct TreeNode {
    pub path: PathBuf,
    pub name: String,
    pub logical: Option<u64>,
    pub files: Option<u64>,
    /// FILETIME (100 ns since 1601) of the newest file below.
    pub latest_mtime: u64,
    pub exts: HashMap<String, u64>,
    pub children: Vec<TreeNode>,
    pub tag: Option<&'static str>,
    pub pinned: bool,
    pub is_file: bool,
    pub is_link: bool,
    pub skipped_descendants: u32,
    /// Index of the most specific rule matching this folder (`RuleMatcher::rule`).
    pub rule: Option<usize>,
    /// Set when this folder's rule stops the walk (D9): nothing below is a node.
    pub stop: Option<Stop>,
    /// Every protection reason, the folder's own and those lifted from below (S2).
    pub protections: Protections,
    /// Holds `.git`. Not looked for at or below a stopping rule folder.
    pub repo_root: bool,
    /// A repository root lies somewhere below.
    pub contains_repo: bool,
    /// A folder above holds `.git`.
    pub in_repo: bool,
    /// FILETIME of the latest creation or write of this folder or anything below (D10).
    pub latest_touch: u64,
    /// Exact bytes of `MAIL_EXTS` files below.
    pub mail_bytes: u64,
    /// A rule node lies at or below, so this node stays in the tree whatever its size (D3).
    pub keeps_rule_node: bool,
    /// Files and folders listed directly in this folder (links excluded).
    pub direct_entries: u32,
    /// For a `contents_older_than` rule folder (Temp): each item directly inside (D10).
    pub members: Vec<Member>,
    /// The shallowest folder holding a `.git`, this one or any below, stopping rule folders
    /// included. Temp members and rule folders use it (Q3: a clone inside `node_modules`):
    /// `repo_root` is not looked for below a stopping rule folder.
    pub git_at: Option<PathBuf>,
    /// Depth below an app data base folder (M4b): 0 the base itself, 1 and 2 the candidate
    /// places, 3 anything deeper. `None` outside every base and below a skipped folder.
    pub app_level: Option<u8>,
    /// The base is `AppData\LocalLow`, where every folder directly inside is a vendor.
    pub app_low: bool,
    /// `.exe`, `.dll`, `.sys`, `.msi` files at or below (counted inside a base only).
    pub exe_files: u32,
    /// Files that look like game saves at or below (counted inside a base only).
    pub save_files: u32,
    /// The first of them.
    pub save_example: Option<PathBuf>,
    /// Folders listed directly in this folder (links excluded).
    pub direct_dirs: u32,
    /// A candidate place of `min_bytes` or more lies below, so this node stays (M4b).
    pub keeps_app_node: bool,
    /// Names of the largest folders directly inside, largest first (at most `TOP_DIRS`). Only
    /// for folders of 1 GiB or more: the AI summary sends them (M5 D7).
    pub top_dirs: Vec<String>,
}

/// How many folder names the AI summary keeps (SPEC 3: "하위 폴더 이름 상위 10개").
pub const TOP_DIRS: usize = 10;

/// Executable files: a folder holding one may be the app itself, not its data.
pub const EXE_EXTS: &[&str] = &[".exe", ".dll", ".sys", ".msi"];

/// Where app data candidates are, and what to count below them (M4b, eng review A5).
#[derive(Debug, Clone)]
pub struct WalkApps {
    pub bases: Vec<AppBase>,
    /// Folder names directly inside a base that are never candidates (`apps.json` `skip`).
    pub skip: Vec<String>,
    /// A candidate place this big stays a node whatever the threshold.
    pub min_bytes: u64,
    pub save: SavePatterns,
}

#[derive(Debug, Clone)]
pub struct AppBase {
    /// Components as `paths::components` gives them, compared case-insensitively.
    pub comps: Vec<String>,
    pub low: bool,
}

impl WalkApps {
    /// The level of a folder at `path` that no base folder holds yet: `Some(0)` for a base.
    fn level_of(&self, path: &Path) -> Option<(u8, bool)> {
        let comps = paths::components(path);
        self.bases.iter().find_map(|b| {
            let inside = comps.len() >= b.comps.len()
                && b.comps.iter().zip(&comps).all(|(x, y)| paths::eq_ci(x, y));
            if !inside {
                return None;
            }
            let below = &comps[b.comps.len()..];
            if below.first().is_some_and(|n| self.skipped(n)) {
                return Some(None);
            }
            Some(Some((below.len().min(3) as u8, b.low)))
        })?
    }

    fn skipped(&self, name: &str) -> bool {
        self.skip.iter().any(|s| paths::eq_ci(s, name))
    }

    fn save_folder(&self, name: &str) -> bool {
        self.save.folders.iter().any(|f| paths::eq_ci(f, name)) || self.save_name(name)
    }

    fn save_name(&self, name: &str) -> bool {
        let lower = name.to_lowercase();
        self.save
            .name_contains
            .iter()
            .any(|s| lower.contains(&s.to_lowercase()))
    }

    fn save_file(&self, name: &str, ext: &str) -> bool {
        self.save_name(name) || self.save.exts.iter().any(|e| e.eq_ignore_ascii_case(ext))
    }
}

/// The shallower of two `.git` holders (fewer components; the first on a tie).
fn shallower(a: Option<PathBuf>, b: &Option<PathBuf>) -> Option<PathBuf> {
    match (a, b) {
        (Some(a), Some(b)) if b.components().count() < a.components().count() => Some(b.clone()),
        (Some(a), _) => Some(a),
        (None, b) => b.clone(),
    }
}

/// One item directly inside a `contents_older_than` rule folder.
#[derive(Debug, Clone)]
pub struct Member {
    pub path: PathBuf,
    pub bytes: u64,
    /// max(creation, write) of the item and everything in it (D10).
    pub touch: u64,
    pub is_dir: bool,
    /// Never part of the virtual row: it holds something protected or unreadable (D23), a
    /// `.git` (someone's clone) or a 1 GB mail store (T5 audit 2, 3).
    pub kept: bool,
}

pub struct WalkConfig {
    pub threshold: u64,
    pub max_depth: usize,
    pub policy: PolicyContext,
    /// `None`: no rule matching (M2 behaviour).
    pub rules: Option<Arc<RuleMatcher>>,
    /// `None`: no path-based protection.
    pub protect: Option<Arc<ProtectContext>>,
    /// `None`: no app data candidates (M4b A2: the scan does not reach a base folder).
    pub apps: Option<Arc<WalkApps>>,
}

pub struct WalkOutput {
    pub root: TreeNode,
    pub skipped: Vec<Skipped>,
    pub skipped_count: u64,
    pub cloud_only_files: u64,
    /// Folders holding a sync tool's marker (`syncroots::MARKERS`), or the marked folder above
    /// the scan root (M4 T0).
    pub marker_roots: Vec<PathBuf>,
}

pub const SKIPPED_KEEP: usize = 1000;

struct Shared<'a> {
    cfg: &'a WalkConfig,
    progress: &'a Progress,
    skipped: Mutex<Vec<Skipped>>,
    skipped_count: AtomicU64,
    cloud_only: AtomicU64,
    marker_roots: Mutex<Vec<PathBuf>>,
    /// Components of the scan root: a folder at `depth` has this many plus `depth`.
    root_comps: usize,
}

impl Shared<'_> {
    fn skip(&self, path: &Path, reason: impl Into<String>) {
        self.skipped_count.fetch_add(1, Ordering::Relaxed);
        let mut s = self.skipped.lock().unwrap();
        if s.len() < SKIPPED_KEEP {
            s.push(Skipped {
                path: path.to_string_lossy().into_owned(),
                reason: reason.into(),
            });
        }
    }
}

/// What a folder inherits from above.
#[derive(Debug, Clone, Copy, Default)]
struct Above {
    /// This folder is a stopping rule folder or lies below one.
    stopped: bool,
    /// No rule is matched for this folder's children (stopped, or below an install root).
    no_rules: bool,
    in_repo: bool,
    /// max(creation, write) of the folder's own entry in its parent's listing.
    self_touch: u64,
    /// This folder's rule takes only old items directly inside (D10): summarize them.
    collect_members: bool,
    /// The folder's own entry carries a cloud attribute outside every detected sync root: it
    /// is itself a cloud item, as `check_item` sees it (T5 audit 5).
    self_cloud: bool,
    /// This folder is a marked sync root or lies below one (`syncroots::MARKERS`, M4 T0).
    marked_sync: bool,
    /// `TreeNode::app_level` of this folder.
    app_level: Option<u8>,
    app_low: bool,
    /// This folder is a save folder or lies below one: every file in it counts as a save.
    in_save: bool,
}

/// Returns `None` if cancelled.
pub fn walk(
    root: &Path,
    root_name: &str,
    cfg: &WalkConfig,
    progress: &Progress,
) -> Option<WalkOutput> {
    let shared = Shared {
        cfg,
        progress,
        skipped: Mutex::new(Vec::new()),
        skipped_count: AtomicU64::new(0),
        cloud_only: AtomicU64::new(0),
        marker_roots: Mutex::new(Vec::new()),
        root_comps: paths::components(root).len(),
    };
    let (app_level, app_low) = cfg
        .apps
        .as_deref()
        .and_then(|a| a.level_of(root))
        .map_or((None, false), |(l, low)| (Some(l), low));
    // A scan that starts inside a marked root never lists the marker, so look above it. A
    // folder above that cannot be checked counts as marked (fail closed).
    let marked_sync = match syncroots::marked_ancestor(root) {
        Ok(None) => false,
        Ok(Some(anc)) => {
            shared.marker_roots.lock().unwrap().push(anc);
            true
        }
        Err((anc, e)) => {
            shared.skip(&anc, format!("동기화 표식 확인 실패: {e}"));
            shared.marker_roots.lock().unwrap().push(root.to_path_buf());
            true
        }
    };
    let decision = DirDecision {
        policy: DirPolicy::Descend,
        tag: None,
        pinned: true,
    };
    let root = walk_dir(
        &shared,
        root.to_path_buf(),
        root_name.to_string(),
        0,
        &decision,
        None,
        Above {
            marked_sync,
            app_level,
            app_low,
            ..Above::default()
        },
    );
    if progress.is_cancelled() {
        return None;
    }
    Some(WalkOutput {
        root,
        skipped: shared.skipped.into_inner().unwrap(),
        skipped_count: shared.skipped_count.into_inner(),
        cloud_only_files: shared.cloud_only.into_inner(),
        marker_roots: shared.marker_roots.into_inner().unwrap(),
    })
}

pub(crate) fn ext_of(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() && ext.len() <= 16 => {
            format!(".{}", ext.to_lowercase())
        }
        _ => "(없음)".to_string(),
    }
}

fn touch(meta: &fs::Metadata) -> u64 {
    meta.creation_time().max(meta.last_write_time())
}

/// The folder's own protection reasons from its path and its own entry.
fn own_protections(sh: &Shared, path: &Path, above: Above) -> Protections {
    let mut p = sh
        .cfg
        .protect
        .as_ref()
        .map(|ctx| ctx.path_protections(path))
        .unwrap_or_default();
    if above.self_cloud {
        p.add(Protection::Self_(Reason::CloudFile));
    }
    if above.marked_sync {
        p.add(Protection::Self_(Reason::SyncRoot));
    }
    p
}

fn unreadable(
    sh: &Shared,
    path: PathBuf,
    name: String,
    decision: &DirDecision,
    tag: Option<&'static str>,
    above: Above,
) -> TreeNode {
    // Its contents are unknown, so something protected could hide there (S2).
    let mut protections = own_protections(sh, &path, above);
    protections.add(Protection::Contains(Reason::Unreadable));
    TreeNode {
        path,
        name,
        logical: Some(0),
        files: Some(0),
        tag,
        pinned: decision.pinned,
        skipped_descendants: 1,
        protections,
        in_repo: above.in_repo,
        latest_touch: above.self_touch,
        ..Default::default()
    }
}

/// A folder to descend into, with the facts its parent's listing gave about it.
struct Sub {
    path: PathBuf,
    name: String,
    decision: DirDecision,
    touch: u64,
    cloud: bool,
}

fn walk_dir(
    sh: &Shared,
    path: PathBuf,
    name: String,
    depth: usize,
    decision: &DirDecision,
    inherited_tag: Option<&'static str>,
    above: Above,
) -> TreeNode {
    let tag = decision.tag.or(inherited_tag);
    if sh.progress.is_cancelled() {
        return TreeNode {
            path,
            name,
            ..Default::default()
        };
    }
    sh.progress.set_current(&path);

    let read: Vec<_> = match fs::read_dir(paths::verbatim(&path)) {
        Ok(r) => r.collect(),
        Err(e) => {
            sh.skip(&path, e.to_string());
            return unreadable(sh, path, name, decision, tag, above);
        }
    };
    // Looked for before anything else in the listing, so every entry and folder below knows
    // it is inside a sync root.
    let marker_here = read
        .iter()
        .any(|e| matches!(e, Ok(e) if syncroots::is_marker(&e.file_name().to_string_lossy())));
    if marker_here && !above.marked_sync {
        sh.marker_roots.lock().unwrap().push(path.clone());
    }
    let above = Above {
        marked_sync: above.marked_sync || marker_here,
        ..above
    };

    let measure_only = match &decision.policy {
        DirPolicy::MeasureChildrenOnly { allow } => Some(allow.as_slice()),
        _ => None,
    };

    let mut node = TreeNode {
        path: path.clone(),
        name,
        tag,
        pinned: decision.pinned,
        protections: own_protections(sh, &path, above),
        in_repo: above.in_repo,
        latest_touch: above.self_touch,
        app_level: above.app_level,
        app_low: above.app_low,
        ..Default::default()
    };
    let apps = sh.cfg.apps.as_deref().filter(|_| above.app_level.is_some());
    let in_sync_root = node.protections.self_.contains(&Reason::SyncRoot);
    let (mut logical, mut files) = (0u64, 0u64);
    let mut subdirs: Vec<Sub> = Vec::new();
    let mut file_names: Vec<String> = Vec::new();
    let mut unmeasured_other = false;
    let mut repo_here = false;
    let mut file_members: Vec<Member> = Vec::new();

    for entry in read {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                sh.skip(&path, e.to_string());
                node.skipped_descendants += 1;
                node.protections
                    .add(Protection::Contains(Reason::Unreadable));
                continue;
            }
        };
        let os_name: OsString = entry.file_name();
        let Ok(meta) = entry.metadata() else {
            sh.skip(&path.join(&os_name), "속성 읽기 실패");
            node.skipped_descendants += 1;
            node.protections
                .add(Protection::Contains(Reason::Unreadable));
            continue;
        };
        let ename = os_name.to_string_lossy().into_owned();
        if !matches!(
            attrs::classify(meta.file_attributes(), meta.file_type().is_symlink()),
            EntryKind::Link
        ) {
            node.direct_entries += 1;
        }
        let is_git = paths::eq_ci(&ename, ".git");
        if is_git {
            node.git_at = Some(path.clone());
        }
        if !above.stopped && is_git {
            // A worktree or submodule has a `.git` file, a normal clone a folder.
            repo_here = true;
        }
        let kind = attrs::classify(meta.file_attributes(), meta.file_type().is_symlink());
        match kind {
            EntryKind::Link => {}
            EntryKind::CloudOnly => {
                sh.cloud_only.fetch_add(1, Ordering::Relaxed);
                if measure_only.is_none() {
                    files += 1;
                }
                // Outside every detected sync root a cloud placeholder means an undetected one.
                if !in_sync_root {
                    node.protections.add(Protection::Self_(Reason::CloudFile));
                }
                if above.collect_members {
                    file_members.push(Member {
                        path: path.join(&os_name),
                        bytes: 0,
                        touch: touch(&meta),
                        is_dir: false,
                        kept: true,
                    });
                }
                file_names.push(ename);
            }
            EntryKind::File => {
                let is_sys_file = sh.cfg.policy.is_system_file(&path, &ename);
                if measure_only.is_some() && !is_sys_file {
                    unmeasured_other = true; // loose files in e.g. C:\Windows fold into "기타"
                    continue;
                }
                let size = meta.len();
                let mtime = meta.last_write_time();
                logical += size;
                files += 1;
                node.latest_mtime = node.latest_mtime.max(mtime);
                node.latest_touch = node.latest_touch.max(touch(&meta));
                let ext = ext_of(&ename);
                let mail = MAIL_EXTS.contains(&ext.as_str());
                if mail {
                    node.mail_bytes += size;
                }
                if let Some(apps) = apps {
                    if EXE_EXTS.contains(&ext.as_str()) {
                        node.exe_files += 1;
                    }
                    if above.in_save || apps.save_file(&ename, &ext) {
                        node.save_files += 1;
                        if node.save_example.is_none() {
                            node.save_example = Some(path.join(&os_name));
                        }
                    }
                }
                *node.exts.entry(ext).or_default() += size;
                let protected = file_protection(&ename);
                if above.collect_members {
                    file_members.push(Member {
                        path: path.join(&os_name),
                        bytes: size,
                        touch: touch(&meta),
                        is_dir: false,
                        kept: protected.is_some() || is_git || (mail && size >= GIB),
                    });
                }
                if let Some(r) = protected {
                    node.protections.add(Protection::Self_(r));
                }
                if is_sys_file {
                    node.children.push(TreeNode {
                        path: path.join(&os_name),
                        name: ename.clone(),
                        logical: Some(size),
                        files: Some(1),
                        latest_mtime: mtime,
                        tag: Some(TAG_SYSTEM),
                        pinned: true,
                        is_file: true,
                        ..Default::default()
                    });
                }
                file_names.push(ename);
            }
            EntryKind::Dir => {
                node.direct_dirs += 1;
                // Joined to the plain path with the name as listed: `\\?\` is only for the read
                // itself (2nd audit D1), and the name is never re-encoded (A1).
                let child_path = path.join(&os_name);
                // Outside every detected sync root a cloud folder is itself a cloud item and
                // marks an undetected sync root around it (T4), so both are protected. A
                // detected sync root with the attribute is not one: it is protected as a sync
                // root, and its parent only contains one (T5 fix review N2).
                let cloud = attrs::is_cloud_only(meta.file_attributes())
                    && !in_sync_root
                    && !own_protections(sh, &child_path, Above::default())
                        .self_
                        .contains(&Reason::SyncRoot);
                if cloud {
                    node.protections.add(Protection::Self_(Reason::CloudFile));
                }
                let d = sh.cfg.policy.decide(&child_path, &ename, measure_only);
                match d.policy {
                    DirPolicy::Skip => {}
                    DirPolicy::Unmeasured { .. } if measure_only.is_some() => {
                        unmeasured_other = true
                    }
                    DirPolicy::Unmeasured { tag: utag } => node.children.push(TreeNode {
                        path: child_path,
                        name: ename,
                        tag: Some(utag),
                        pinned: d.pinned,
                        ..Default::default()
                    }),
                    _ if depth + 1 > sh.cfg.max_depth => {
                        sh.skip(&child_path, REASON_TOO_DEEP);
                        node.skipped_descendants += 1;
                        node.protections
                            .add(Protection::Contains(Reason::Unreadable));
                    }
                    _ => subdirs.push(Sub {
                        path: child_path,
                        name: ename,
                        decision: d,
                        touch: touch(&meta),
                        cloud,
                    }),
                }
            }
        }
    }
    sh.progress.add(files, logical);
    node.repo_root = repo_here;

    // Rules are matched now that the whole listing is known (D3): `when` needs the files.
    let rules = sh.cfg.rules.as_deref();
    let no_rules_below = above.no_rules || is_install_root(&file_names);
    let child_above = |rule: Option<usize>| {
        let rule = rule.and_then(|i| rules.map(|m| m.rule(i)));
        let stop = rule.and_then(Rule::stop);
        let stopped = above.stopped || stop.is_some();
        (
            stop,
            Above {
                stopped,
                no_rules: no_rules_below || stopped,
                in_repo: above.in_repo || repo_here,
                self_touch: 0,
                collect_members: rule
                    .is_some_and(|r| r.target_mode == TargetMode::ContentsOlderThan),
                self_cloud: false,
                marked_sync: above.marked_sync,
                app_level: None,
                app_low: false,
                in_save: false,
            },
        )
    };
    let planned: Vec<(Sub, Option<usize>, Option<Stop>, Above)> = subdirs
        .into_iter()
        .map(|s| {
            let rule = match rules {
                Some(m) if !no_rules_below => {
                    CanonPath::new(&s.path).and_then(|c| m.best_index(&c, &file_names))
                }
                _ => None,
            };
            let (stop, mut a) = child_above(rule);
            a.self_touch = s.touch;
            a.self_cloud = s.cloud;
            (a.app_level, a.app_low) = child_app_level(sh, &s, depth, above);
            a.in_save = a.app_level.is_some()
                && (above.in_save
                    || sh
                        .cfg
                        .apps
                        .as_deref()
                        .is_some_and(|x| x.save_folder(&s.name)));
            (s, rule, stop, a)
        })
        .collect();

    // Deep levels recurse sequentially: rayon's join frames per level would exhaust the stack
    // long before MAX_DEPTH, and the shallow levels already give enough parallelism.
    let recurse = |(s, rule, stop, a): (Sub, Option<usize>, Option<Stop>, Above)| {
        let mut child = walk_dir(sh, s.path, s.name, depth + 1, &s.decision, tag, a);
        child.rule = rule;
        child.stop = stop;
        child
    };
    let children: Vec<TreeNode> = if depth < PARALLEL_DEPTH {
        planned.into_par_iter().map(recurse).collect()
    } else {
        planned.into_iter().map(recurse).collect()
    };

    if above.collect_members {
        node.members = file_members;
        node.members.extend(children.iter().map(|c| Member {
            path: c.path.clone(),
            bytes: c.logical.unwrap_or(0),
            touch: c.latest_touch,
            is_dir: true,
            kept: !c.protections.is_empty() || c.git_at.is_some() || c.mail_bytes >= GIB,
        }));
    }
    for c in &children {
        logical += c.logical.unwrap_or(0);
        files += c.files.unwrap_or(0);
        node.latest_mtime = node.latest_mtime.max(c.latest_mtime);
        node.latest_touch = node.latest_touch.max(c.latest_touch);
        node.mail_bytes += c.mail_bytes;
        node.git_at = shallower(node.git_at.take(), &c.git_at);
        node.skipped_descendants += c.skipped_descendants;
        node.contains_repo |= c.repo_root || c.contains_repo;
        node.keeps_rule_node |= c.rule.is_some() || c.keeps_rule_node;
        node.exe_files += c.exe_files;
        node.save_files += c.save_files;
        if node.save_example.is_none() {
            node.save_example.clone_from(&c.save_example);
        }
        node.keeps_app_node |= app_keep(sh, c) || c.keeps_app_node;
        node.protections
            .extend(&c.protections.lifted(c.stop == Some(Stop::Bounded)));
        for (k, v) in &c.exts {
            *node.exts.entry(k.clone()).or_default() += v;
        }
    }
    if logical >= GIB {
        node.top_dirs = top_dirs(&children);
    }
    let threshold = sh.cfg.threshold;
    if above.stopped || node.stop.is_some() {
        // Inside a stopping rule folder: sizes and facts only, no nodes (D9).
        node.keeps_rule_node = false;
        node.keeps_app_node = false;
    } else {
        node.children.extend(children.into_iter().filter(|c| {
            c.pinned
                || c.logical.unwrap_or(0) >= threshold
                || c.rule.is_some()
                || c.keeps_rule_node
                || app_keep(sh, c)
                || c.keeps_app_node
        }));
    }
    if unmeasured_other {
        let other_name = if sh
            .cfg
            .policy
            .system_root
            .as_deref()
            .is_some_and(|sr| paths::same_path(sr, &path))
        {
            "기타 Windows"
        } else {
            "기타 (측정 안 함)"
        };
        node.children.push(TreeNode {
            path: path.clone(),
            name: other_name.to_string(),
            tag: Some(TAG_SYSTEM),
            pinned: true,
            ..Default::default()
        });
    }
    node.logical = Some(logical);
    node.files = Some(files);
    trim_exts(&mut node.exts, MAX_EXTS);
    node
}

/// The app level of a folder about to be walked, from its parent's (M4b).
fn child_app_level(sh: &Shared, s: &Sub, depth: usize, above: Above) -> (Option<u8>, bool) {
    let Some(apps) = sh.cfg.apps.as_deref() else {
        return (None, false);
    };
    match above.app_level {
        Some(0) if apps.skipped(&s.name) => (None, false),
        Some(l) => (Some((l + 1).min(3)), above.app_low),
        // Only a folder as deep as a base can be one.
        None if apps
            .bases
            .iter()
            .any(|b| b.comps.len() == sh.root_comps + depth + 1) =>
        {
            apps.level_of(&s.path)
                .map_or((None, false), |(l, low)| (Some(l), low))
        }
        None => (None, false),
    }
}

/// A candidate place (one or two levels below a base) of `min_bytes` or more stays a node.
fn app_keep(sh: &Shared, c: &TreeNode) -> bool {
    sh.cfg.apps.as_deref().is_some_and(|a| {
        matches!(c.app_level, Some(1 | 2)) && c.logical.unwrap_or(0) >= a.min_bytes
    })
}

/// The names of the largest folders directly inside, small ones included (M5 D7).
fn top_dirs(children: &[TreeNode]) -> Vec<String> {
    let mut v: Vec<&TreeNode> = children.iter().filter(|c| !c.is_file).collect();
    v.sort_by(|a, b| {
        b.logical
            .unwrap_or(0)
            .cmp(&a.logical.unwrap_or(0))
            .then_with(|| a.name.cmp(&b.name))
    });
    v.into_iter()
        .take(TOP_DIRS)
        .map(|c| c.name.clone())
        .collect()
}

fn trim_exts(exts: &mut HashMap<String, u64>, keep: usize) {
    if exts.len() <= keep {
        return;
    }
    let mut v: Vec<_> = exts.drain().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.truncate(keep);
    exts.extend(v);
}
