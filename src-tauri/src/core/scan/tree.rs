//! Clean-up after the walk (D3): from the walk's flat list to what the screen shows.
//!
//! 1. Verdicts: grade, action, reason and column for every folder (`rules::judge`), with what
//!    the folder inherits from above (a non-stopping rule, a pinned personal folder or repo).
//! 2. Groups: folders matched by the same rule, whatever their size (1B). A rule with a single
//!    folder stays in the tree (7C). Group-only members are `in_tree: false`; ancestors kept
//!    only for them are removed and what was below is re-attached to the nearest kept one.
//! 3. Rest rows: a folder with rows below gets one more row for the bytes those rows do not
//!    show ("1 GB 미만 폴더와 파일", D13), so every byte sits in exactly one end row.
//! 4. Temp: a `contents_older_than` rule folder gets a virtual row for its old items and a
//!    rest row for the recent or protected ones (D10, D23).
//! 5. Selection blocks and the five columns' totals over end rows (7D, D15, D24).
//!
//! M4b: between 1 and 2, app data candidates get their note (`link::annotate`). An installed
//! app's install folder moves to "앱 제거" and is blocked, and so is every row above it
//! (eng review A4), before the totals are made.

use serde::Serialize;
use std::path::{Path, PathBuf};

use super::walk::Member;
use super::{FlatNode, GIB};
use crate::core::apps::data::AppsData;
use crate::core::apps::link::{self, AppLink, VendorSummary};
use crate::core::apps::{names, AppInventory, AppSource};
use crate::core::paths;
use crate::core::protect::{CanonPath, ProtectContext, Protection, Protections, Reason, Stop};
use crate::core::quarantine::fsops::FileId;
use crate::core::rules::pattern::RuleMatcher;
use crate::core::rules::{
    judge, personal_folder, Action, Category, Depth, Facts, Fixed, TargetMode, Verdict,
    VerdictSource,
};

pub const REST_NAME: &str = "1 GB 미만 폴더와 파일";
pub const TEMP_OLD_NAME: &str = "7일 넘게 쓰이지 않은 항목";
pub const TEMP_REST_NAME: &str = "7일 이내이거나 고를 수 없는 항목";
pub const TEMP_OLD_REASON: &str = "7일 넘게 만들거나 고친 적이 없는 임시 파일";

/// 100 ns per second, for FILETIME arithmetic.
const FILETIME_PER_SEC: u64 = 10_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Folder,
    File,
    /// Bytes below a folder that no row of their own shows (D13).
    Rest,
    /// Temp's old items as one selectable row (D10).
    Virtual,
}

/// Why a row cannot be selected. Shown as the reason next to the disabled checkbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Blocked {
    Protected {
        protection: Protection,
    },
    ProtectionUnresolved {
        what: String,
    },
    /// Every sync-root source failed and the row is in the user folder (D11).
    SyncDetectionFailed,
    /// Not the system drive: nothing can be moved from here (view only).
    ReadOnlyVolume,
    /// Cleaned another way: official tool, app uninstall, or explain only.
    NotQuarantine {
        action: Action,
    },
    /// Temp itself: only its old items, as their own row, can be selected.
    ContentsOnly,
    /// A rest row: small items not shown one by one.
    SmallItems,
    /// No verdict (no rules or no protection context): nothing is selectable by default
    /// (T5 audit 7).
    NotJudged,
    /// A repository's `.git` folder (audit C-4): its whole history, explain only. The
    /// repository folder itself stays selectable. Like the other action blocks this is the
    /// scan's and `targets`' alone: `check_item` judges paths, not rules, so M4 reaches a
    /// path only through `targets`.
    RepoHistory,
    /// The built-in rules failed to load: "app uninstall only" and "Temp: old items only"
    /// live in the rules, so without them nothing is selectable (audit C-2, fail closed).
    RulesUnavailable,
    /// The item could not be opened after the scan to record which object it is (M4 eng
    /// review D5, "확인 불가"): the move right before quarantine has nothing to compare with.
    Unidentified,
    /// Moved to quarantine in this scan (M4 T4).
    Quarantined,
    /// An installed app's install folder (M4b): removed with the app, from Windows' app list.
    InstalledApp {
        name: String,
    },
    /// An installed app's install folder lies below (M4b audit P-1): blocked like a folder
    /// holding something protected, its column unchanged.
    ContainsInstalledApp,
}

/// What the "선택 불가" chip groups by (D24).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockedGroup {
    Protected,
    SyncDetectionFailed,
    ReadOnly,
    Other,
}

impl Blocked {
    pub fn group(&self) -> BlockedGroup {
        match self {
            Blocked::Protected { .. } | Blocked::ProtectionUnresolved { .. } => {
                BlockedGroup::Protected
            }
            Blocked::SyncDetectionFailed => BlockedGroup::SyncDetectionFailed,
            Blocked::ReadOnlyVolume => BlockedGroup::ReadOnly,
            _ => BlockedGroup::Other,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleGroup {
    pub id: u32,
    pub rule_id: String,
    pub name: String,
    pub count: u32,
    /// Sum of the members' `tree_bytes`.
    pub tree_bytes: u64,
    /// Node ids, largest first.
    pub members: Vec<u32>,
    pub category: Option<Category>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BlockedBytes {
    pub group: BlockedGroup,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CategoryTotal {
    pub category: Category,
    /// `tree_bytes` of the end rows in this column.
    pub bytes: u64,
    /// The part of `bytes` that cannot be selected, by reason (D24).
    pub blocked: Vec<BlockedBytes>,
}

/// The items behind a Temp virtual row, kept in the session for M3b's accounting; never sent
/// to the screen.
#[derive(Debug, Clone)]
pub struct TempMembers {
    pub node_id: u32,
    pub paths: Vec<PathBuf>,
    /// Each member's bytes at scan time, aligned with `paths` (D23: a member gone by the time
    /// accounting runs leaves these bytes as unverified).
    pub bytes: Vec<u64>,
    /// Aligned with `paths`: a folder, not a file.
    pub is_dir: Vec<bool>,
    /// Aligned with `paths`: which object each member was right after the scan (M4 eng review
    /// D5). `None` until recorded, or when the member could not be opened: quarantine then
    /// skips that member rather than the whole row (a Temp file in use is common).
    pub file_ids: Vec<Option<FileId>>,
}

/// What the walk knew about each flattened node, aligned with the node list by id.
#[derive(Debug, Clone, Default)]
pub struct NodeFacts {
    pub rule: Option<usize>,
    pub stop: Option<Stop>,
    pub protections: Protections,
    pub repo_root: bool,
    pub contains_repo: bool,
    pub in_repo: bool,
    pub mail_bytes: u64,
    pub members: Vec<Member>,
    pub direct_entries: u32,
    pub pinned: bool,
    /// The shallowest folder holding a `.git`, this one or below, stopping rule folders included.
    pub git_at: Option<PathBuf>,
    /// One or two levels below an app data base folder (M4b).
    pub app: Option<AppFacts>,
}

/// What the walk counted for a candidate place (M4b, eng review A5).
#[derive(Debug, Clone, Default)]
pub struct AppFacts {
    /// 1 or 2 levels below the base.
    pub level: u8,
    /// The base is `AppData\LocalLow`.
    pub low: bool,
    pub exe_files: u32,
    pub save_files: u32,
    pub save_example: Option<PathBuf>,
    pub direct_dirs: u32,
    /// FILETIME of the latest write or creation of the folder or anything below.
    pub latest: u64,
    /// Something below could not be read.
    pub unreadable: bool,
}

/// The inventory and the settings the notes need.
pub struct AppsInput<'a> {
    pub inventory: &'a AppInventory,
    pub data: &'a AppsData,
    pub idle_days: u32,
    /// A candidate smaller than this gets no note.
    pub min_bytes: u64,
}

pub struct TidyInput<'a> {
    pub rules: Option<&'a RuleMatcher>,
    pub ctx: Option<&'a ProtectContext>,
    pub threshold: u64,
    pub read_only_volume: bool,
    /// FILETIME when the scan started; Temp ages are measured against it (D10).
    pub scan_start: u64,
    /// The built-in rules failed to load: every judged row is blocked (audit C-2).
    pub rules_failed: bool,
    /// App data notes (M4b). `None`: the scan reaches no base folder, or the data failed.
    pub apps: Option<AppsInput<'a>>,
}

pub struct Tidied {
    pub nodes: Vec<FlatNode>,
    pub groups: Vec<RuleGroup>,
    pub categories: Vec<CategoryTotal>,
    pub temp_members: Vec<TempMembers>,
}

/// Every column, in the order the strip shows them.
pub const CATEGORIES: [Category; 5] = [
    Category::CleanNow,
    Category::NeedsReview,
    Category::OfficialTool,
    Category::UninstallApp,
    Category::DoNotTouch,
];

pub fn tidy(mut nodes: Vec<FlatNode>, facts: Vec<NodeFacts>, input: &TidyInput) -> Tidied {
    let n = nodes.len();
    let parent: Vec<Option<usize>> = nodes
        .iter()
        .map(|x| x.parent_id.map(|p| p as usize))
        .collect();

    // 1. Verdicts, top-down (the flat list is in pre-order: parents first).
    let mut protections: Vec<Protections> = facts.iter().map(|f| f.protections.clone()).collect();
    // A Temp folder's virtual row is judged by the rule alone: what pins Temp from its contents
    // (a mail store, a repository) stays out of the row with the member holding it (T5 audit 3).
    let mut virtual_verdicts: Vec<Option<Verdict>> = vec![None; n];
    if let (Some(rules), Some(ctx)) = (input.rules, input.ctx) {
        let mut inherited: Vec<Option<usize>> = vec![None; n];
        for i in 0..n {
            let path = PathBuf::from(&nodes[i].path);
            let canon = CanonPath::new(&path);
            // Files and unmeasured system nodes get no protections from the walk.
            protections[i].extend(&ctx.path_protections(&path));
            if let Some(p) = parent[i] {
                let from_parent = facts[p].rule.filter(|r| rules.rule(*r).stop().is_none());
                inherited[i] = from_parent.or(inherited[p]);
            }
            let personal = canon.as_ref().and_then(|c| personal_folder(ctx, c));
            let f = &facts[i];
            let fixed = if personal == Some(Depth::Itself) {
                Some(Fixed::PersonalFolder)
            } else if f.repo_root {
                Some(Fixed::Repo)
            } else if f.contains_repo {
                Some(Fixed::ContainsRepo)
            } else if f.mail_bytes >= GIB {
                Some(Fixed::LargeFiles)
            } else {
                None
            };
            let inside_fixed = if personal == Some(Depth::Inside) {
                Some(Fixed::PersonalFolder)
            } else if f.in_repo {
                Some(Fixed::Repo)
            } else {
                None
            };
            let here = Facts {
                path: canon.as_ref(),
                protection: protections[i].clone(),
                rule: f.rule.map(|r| rules.rule(r)),
                inherited: inherited[i].map(|r| rules.rule(r)),
                fixed,
                inside_fixed,
                in_repo: f.in_repo,
            };
            let verdict = judge(ctx, &here);
            nodes[i].task = crate::core::rules::task_of(ctx, canon.as_ref(), &verdict);
            nodes[i].category = Some(verdict.category());
            nodes[i].rule_id = f.rule.map(|r| rules.rule(r).id.clone());
            nodes[i].verdict = Some(verdict);
            let contents_only = f
                .rule
                .is_some_and(|r| rules.rule(r).target_mode == TargetMode::ContentsOlderThan);
            if contents_only {
                // The row's own protections are the folder's path, not what it holds.
                let mut v = judge(
                    ctx,
                    &Facts {
                        protection: ctx.path_protections(&path),
                        fixed: fixed
                            .filter(|x| !matches!(x, Fixed::LargeFiles | Fixed::ContainsRepo)),
                        ..here
                    },
                );
                if v.source == VerdictSource::Rule {
                    v.reason = TEMP_OLD_REASON.to_string();
                }
                virtual_verdicts[i] = Some(v);
            }
            nodes[i].blocked =
                blocked_for(&nodes[i], &nodes[i].path, Some(ctx), input, contents_only);
        }
    }

    // A `.git` the verdict did not see: below a stopping rule folder, where the walk does not
    // look for repositories (Q3, a clone inside `node_modules`). Shown as a strong warning and
    // kept out of auto-check and group presses.
    for i in 0..n {
        let f = &facts[i];
        if f.repo_root || f.contains_repo || nodes[i].kind != NodeKind::Folder {
            continue;
        }
        if let Some(at) = &f.git_at {
            nodes[i].repo_inside = Some(repo_label(Path::new(&nodes[i].path), at, &nodes[i].name));
        }
    }

    // 1b. App data notes, before retention and the totals (M4b, eng review A4). Without rules
    // nothing is judged, and with the rules failed nothing may be called "설치 흔적 없음".
    let app_keep = match (&input.apps, input.rules, input.ctx, input.rules_failed) {
        (Some(apps), Some(_), Some(_), false) => {
            annotate_apps(&mut nodes, &facts, &parent, apps, input.scan_start)
        }
        _ => vec![false; n],
    };

    // 2. Groups and what stays in the tree.
    let threshold = input.threshold;
    let mut by_rule: Vec<(usize, Vec<usize>)> = Vec::new();
    for (i, f) in facts.iter().enumerate() {
        if let Some(r) = f.rule {
            match by_rule.iter_mut().find(|(rr, _)| *rr == r) {
                Some((_, v)) => v.push(i),
                None => by_rule.push((r, vec![i])),
            }
        }
    }
    let grouped = |i: usize| {
        facts[i]
            .rule
            .is_some_and(|r| by_rule.iter().any(|(rr, v)| *rr == r && v.len() >= 2))
    };
    // `keep_up[i]`: node i keeps its ancestors in the tree. Bottom-up over the pre-order list.
    let mut keep_up = vec![false; n];
    let mut in_tree = vec![true; n];
    for i in (0..n).rev() {
        let child_keeps = keep_up[i];
        let big = nodes[i].logical_bytes.unwrap_or(0) >= threshold;
        let is_rule = facts[i].rule.is_some();
        in_tree[i] = if is_rule && grouped(i) {
            facts[i].pinned || big || child_keeps
        } else {
            true
        };
        let wanted = i == 0 || is_rule || facts[i].pinned || big || child_keeps || app_keep[i];
        keep_up[i] = wanted && in_tree[i];
        if let Some(p) = parent[i] {
            keep_up[p] |= keep_up[i];
        }
    }
    // A plain folder below the threshold stays only for something shown in the tree below it;
    // one kept just for group-only members goes, and its rows move up (D3). It also stays when
    // its bytes would land in another column than its own: removed, they join the rest row of
    // the nearest folder kept above, which takes that folder's column (T5 audit 6). Folders in
    // the same column as that one still go, so a sync root full of projects folds as before
    // (T5 fix review). Pre-order: every ancestor is decided before its descendants.
    let mut retained = vec![false; n];
    for i in 0..n {
        let base = i == 0
            || facts[i].rule.is_some()
            || facts[i].pinned
            || keep_up[i]
            || app_keep[i]
            || nodes[i].logical_bytes.unwrap_or(0) >= threshold;
        retained[i] = base || {
            let mut p = parent[i];
            while let Some(q) = p {
                if retained[q] {
                    break;
                }
                p = parent[q];
            }
            p.is_some_and(|q| nodes[q].category != nodes[i].category)
        };
    }
    let mut new_parent: Vec<Option<usize>> = vec![None; n];
    for i in 1..n {
        let mut p = parent[i];
        while let Some(q) = p {
            if retained[q] {
                break;
            }
            p = parent[q];
        }
        new_parent[i] = p;
    }

    // 3–4. Children lists, then rest and virtual rows.
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    for i in 1..n {
        if retained[i] {
            if let Some(p) = new_parent[i] {
                children[p].push(i);
            }
        }
    }
    for i in 0..n {
        nodes[i].in_tree = in_tree[i];
        nodes[i].tree_bytes = nodes[i].logical_bytes.unwrap_or(0);
        if nodes[i].verdict.is_none() {
            nodes[i].blocked = Some(Blocked::NotJudged);
        }
    }
    struct Extra {
        node: FlatNode,
        parent: usize,
        first: bool,
        members: Vec<(PathBuf, u64, bool)>,
    }
    let mut extras: Vec<Extra> = Vec::new();
    for i in (0..n).filter(|i| retained[*i]) {
        if nodes[i].kind != NodeKind::Folder || nodes[i].logical_bytes.is_none() {
            continue;
        }
        let temp = facts[i]
            .rule
            .zip(input.rules)
            .map(|(r, m)| m.rule(r))
            .filter(|r| r.target_mode == TargetMode::ContentsOlderThan);
        if let Some(rule) = temp {
            let days = u64::from(rule.older_than_days.unwrap_or(0));
            let cutoff = input
                .scan_start
                .saturating_sub(days * 24 * 3600 * FILETIME_PER_SEC);
            let (old, rest): (Vec<&Member>, Vec<&Member>) = facts[i]
                .members
                .iter()
                .partition(|m| !m.kept && m.touch < cutoff);
            let old_bytes: u64 = old.iter().map(|m| m.bytes).sum();
            if !old.is_empty() {
                let mut row = extra_row(
                    &nodes[i],
                    NodeKind::Virtual,
                    TEMP_OLD_NAME,
                    old_bytes,
                    old.len(),
                );
                if let Some(v) = virtual_verdicts[i].take() {
                    row.category = Some(v.category());
                    row.verdict = Some(v);
                    // The row has no path of its own; Temp's location decides sync and
                    // unresolved blocks.
                    row.blocked = blocked_for(&row, &nodes[i].path, input.ctx, input, false);
                }
                extras.push(Extra {
                    node: row,
                    parent: i,
                    first: true,
                    members: old
                        .iter()
                        .map(|m| (m.path.clone(), m.bytes, m.is_dir))
                        .collect(),
                });
            }
            let remainder = nodes[i].tree_bytes.saturating_sub(old_bytes);
            if remainder > 0 || !rest.is_empty() {
                let mut row = extra_row(
                    &nodes[i],
                    NodeKind::Rest,
                    TEMP_REST_NAME,
                    remainder,
                    rest.len(),
                );
                row.category = nodes[i].category.map(|_| Category::DoNotTouch);
                row.blocked = Some(Blocked::SmallItems);
                extras.push(Extra {
                    node: row,
                    parent: i,
                    first: false,
                    members: Vec::new(),
                });
            }
            continue;
        }
        if children[i].is_empty() {
            continue;
        }
        let shown: u64 = children[i].iter().map(|c| nodes[*c].tree_bytes).sum();
        let remainder = nodes[i].tree_bytes.saturating_sub(shown);
        if remainder == 0 {
            continue;
        }
        let here = Path::new(&nodes[i].path);
        let direct_shown = children[i]
            .iter()
            .filter(|c| Path::new(&nodes[**c].path).parent() == Some(here))
            .count() as u32;
        let count = facts[i].direct_entries.saturating_sub(direct_shown) as usize;
        let mut row = extra_row(&nodes[i], NodeKind::Rest, REST_NAME, remainder, count);
        row.category = nodes[i].category;
        row.blocked = Some(Blocked::SmallItems);
        extras.push(Extra {
            node: row,
            parent: i,
            first: false,
            members: Vec::new(),
        });
    }

    // Reindex: depth-first from the root, virtual rows first and rest rows last among siblings.
    enum Slot {
        Node(usize),
        Extra(usize),
    }
    let mut kids: Vec<Vec<Slot>> = (0..n)
        .map(|i| children[i].iter().map(|c| Slot::Node(*c)).collect())
        .collect();
    for (e, x) in extras.iter().enumerate() {
        if x.first {
            kids[x.parent].insert(0, Slot::Extra(e));
        } else {
            kids[x.parent].push(Slot::Extra(e));
        }
    }
    let mut old_to_new = vec![u32::MAX; n];
    let mut extra_new = vec![u32::MAX; extras.len()];
    let mut order: Vec<(Slot, Option<u32>)> = Vec::new();
    let mut stack: Vec<(Slot, Option<u32>)> = vec![(Slot::Node(0), None)];
    let mut kids_taken: Vec<Option<Vec<Slot>>> = kids.into_iter().map(Some).collect();
    while let Some((slot, parent_new)) = stack.pop() {
        let id = order.len() as u32;
        if let Slot::Node(i) = slot {
            old_to_new[i] = id;
            if let Some(k) = kids_taken[i].take() {
                for s in k.into_iter().rev() {
                    stack.push((s, Some(id)));
                }
            }
        }
        if let Slot::Extra(e) = slot {
            extra_new[e] = id;
        }
        order.push((slot, parent_new));
    }
    let mut extra_nodes: Vec<Option<FlatNode>> =
        extras.iter().map(|x| Some(x.node.clone())).collect();
    let mut node_slots: Vec<Option<FlatNode>> = nodes.into_iter().map(Some).collect();
    let mut out: Vec<FlatNode> = Vec::with_capacity(order.len());
    for (slot, parent_new) in order {
        let mut node = match slot {
            Slot::Node(i) => node_slots[i].take().expect("each node once"),
            Slot::Extra(e) => extra_nodes[e].take().expect("each row once"),
        };
        node.id = out.len() as u32;
        node.parent_id = parent_new;
        out.push(node);
    }

    // 5. Blocks and column totals over end rows.
    let mut has_child = vec![false; out.len()];
    for x in &out {
        if let Some(p) = x.parent_id {
            has_child[p as usize] = true;
        }
    }
    let mut categories: Vec<CategoryTotal> = CATEGORIES
        .iter()
        .map(|c| CategoryTotal {
            category: *c,
            bytes: 0,
            blocked: Vec::new(),
        })
        .collect();
    for (i, x) in out.iter().enumerate() {
        let (Some(cat), false) = (x.category, has_child[i]) else {
            continue;
        };
        let total = categories
            .iter_mut()
            .find(|t| t.category == cat)
            .expect("all five");
        total.bytes += x.tree_bytes;
        if let Some(b) = &x.blocked {
            let group = b.group();
            match total.blocked.iter_mut().find(|g| g.group == group) {
                Some(g) => g.bytes += x.tree_bytes,
                None => total.blocked.push(BlockedBytes {
                    group,
                    bytes: x.tree_bytes,
                }),
            }
        }
    }
    if input.rules.is_none() {
        categories.clear();
    }

    // Groups, with the new ids.
    let mut groups = Vec::new();
    if let Some(rules) = input.rules {
        for (r, members) in by_rule.iter().filter(|(_, v)| v.len() >= 2) {
            let mut ids: Vec<u32> = members.iter().map(|i| old_to_new[*i]).collect();
            ids.sort_by_key(|id| std::cmp::Reverse(out[*id as usize].tree_bytes));
            let gid = groups.len() as u32;
            for id in &ids {
                out[*id as usize].group_id = Some(gid);
            }
            let rule = rules.rule(*r);
            groups.push(RuleGroup {
                id: gid,
                rule_id: rule.id.clone(),
                name: rule.name.clone(),
                count: ids.len() as u32,
                tree_bytes: ids.iter().map(|id| out[*id as usize].tree_bytes).sum(),
                category: out[ids[0] as usize].category,
                members: ids,
            });
        }
    }
    let temp_members = extras
        .into_iter()
        .enumerate()
        .filter(|(_, x)| x.node.kind == NodeKind::Virtual)
        .map(|(e, x)| TempMembers {
            node_id: extra_new[e],
            paths: x.members.iter().map(|(p, _, _)| p.clone()).collect(),
            bytes: x.members.iter().map(|(_, b, _)| *b).collect(),
            is_dir: x.members.iter().map(|(_, _, d)| *d).collect(),
            file_ids: vec![None; x.members.len()],
        })
        .collect();
    Tidied {
        nodes: out,
        groups,
        categories,
        temp_members,
    }
}

/// A rest or virtual row under `parent`: its own size and item count, and no path. Such a row
/// stands for several items, so a path would only be its parent's, and anything that mistook
/// it for the target would act on the whole parent (T5 fix review, 사용자 2026-11-29). An empty
/// path cannot be resolved, so it is refused wherever it ends up. The screen shows the
/// parent's path.
fn extra_row(parent: &FlatNode, kind: NodeKind, label: &str, bytes: u64, count: usize) -> FlatNode {
    FlatNode {
        id: 0,
        parent_id: None,
        path: String::new(),
        name: format!("{label} ({count}개)"),
        logical_bytes: Some(bytes),
        files: None,
        exclusive_bytes: None,
        shared_bytes: None,
        unverified_files: 0,
        unverified_bytes: 0,
        vanished_roots: 0,
        accounting_failure: None,
        accounting: super::AccountingState::None,
        partial: false,
        skipped_descendants: 0,
        top_exts: Vec::new(),
        last_modified: None,
        tag: parent.tag,
        is_file: false,
        is_link: false,
        in_sync_root: parent.in_sync_root,
        read_only_volume: parent.read_only_volume,
        kind,
        tree_bytes: bytes,
        in_tree: true,
        rule_id: parent.rule_id.clone(),
        group_id: None,
        verdict: None,
        category: None,
        blocked: Some(Blocked::NotJudged),
        item_count: Some(count as u32),
        repo_inside: None,
        app_link: None,
        app_vendor: None,
        top_dirs: Vec::new(),
        ai: None,
        task: None,
    }
}

/// The folder's own name: the root row's `name` is the scan's display text.
fn own_name(x: &FlatNode) -> String {
    Path::new(&x.path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| x.name.clone())
}

/// A row at or inside an installed app's install folder: blocked, and in its column so it folds
/// into the install folder's row (M4b audit P-4). A rule or safety reason keeps its own verdict.
fn mark_inside(x: &mut FlatNode, name: &str) {
    if x.blocked.is_some() {
        return;
    }
    let Some(v) = x
        .verdict
        .as_mut()
        .filter(|v| v.source == VerdictSource::None)
    else {
        return;
    };
    v.action = Action::UninstallApp;
    x.category = Some(v.category());
    // The column's card comes with it (M6 audit A1).
    x.task = Some(crate::core::rules::Task::UninstallApp);
    x.blocked = Some(Blocked::InstalledApp { name: name.into() });
}

fn is_below(parent: &[Option<usize>], mut i: usize, anc: usize) -> bool {
    while let Some(p) = parent[i] {
        if p == anc {
            return true;
        }
        i = p;
    }
    false
}

/// Picks the display units among the candidate places and notes each one (plan "후보 자리",
/// audit P-4): a vendor folder's children are the units and the vendor gets a summary; any
/// other folder directly inside a base is a unit itself. Returns the rows that stay in the tree
/// for their note.
fn annotate_apps(
    nodes: &mut [FlatNode],
    facts: &[NodeFacts],
    parent: &[Option<usize>],
    apps: &AppsInput,
    now: u64,
) -> Vec<bool> {
    let n = nodes.len();
    let mut keep = vec![false; n];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, p) in parent.iter().enumerate() {
        if let Some(p) = p {
            children[*p].push(i);
        }
    }
    let big = |x: &FlatNode| x.logical_bytes.unwrap_or(0) >= apps.min_bytes;
    let level = |i: usize| facts[i].app.as_ref().map(|a| a.level);
    let mut units: Vec<(usize, Option<usize>)> = Vec::new();
    let mut vendors: Vec<usize> = Vec::new();
    for i in 0..n {
        let Some(a) = &facts[i].app else {
            continue;
        };
        if a.level != 1 || nodes[i].kind != NodeKind::Folder {
            continue;
        }
        let name = own_name(&nodes[i]);
        let listed = apps
            .data
            .vendor_containers
            .iter()
            .any(|v| paths::eq_ci(v, &name));
        let publisher = || {
            apps.inventory.entries.iter().any(|e| {
                e.publisher
                    .as_deref()
                    .is_some_and(|p| names::same_app(p, &name))
            })
        };
        if a.low || (a.direct_dirs >= 2 && (listed || publisher())) {
            vendors.push(i);
            units.extend(
                children[i]
                    .iter()
                    .filter(|c| level(**c) == Some(2) && big(&nodes[**c]))
                    .map(|c| (*c, Some(i))),
            );
        } else if big(&nodes[i]) {
            units.push((i, None));
        }
    }
    let rules = link::Rules {
        data: apps.data,
        idle_days: apps.idle_days,
        now,
    };
    let mut install_dirs: Vec<(usize, String)> = Vec::new();
    for (i, vendor) in units {
        let x = &nodes[i];
        // Only folders nothing else judged: a rule or a safety reason keeps its own verdict.
        let Some(v) = x
            .verdict
            .as_ref()
            .filter(|v| v.source == VerdictSource::None)
        else {
            continue;
        };
        let Some(canon) = CanonPath::new(Path::new(&x.path)) else {
            continue;
        };
        let a = facts[i].app.as_ref().expect("units are candidate places");
        let excluded = x.is_link
            || x.in_sync_root
            || !v.protections.is_empty()
            || matches!(
                x.blocked,
                Some(
                    Blocked::Protected { .. }
                        | Blocked::ProtectionUnresolved { .. }
                        | Blocked::SyncDetectionFailed
                )
            );
        let save_example = a
            .save_example
            .as_ref()
            .map(|p| p.strip_prefix(&x.path).unwrap_or(p).display().to_string());
        let name = own_name(x);
        let vendor_name = vendor.map(|v| own_name(&nodes[v]));
        let candidate = link::Candidate {
            path: &canon,
            name: &name,
            vendor: vendor_name.as_deref(),
            latest: a.latest,
            unreadable: a.unreadable,
            exe_files: a.exe_files,
            save_files: a.save_files,
            save_example: save_example.as_deref(),
            excluded,
        };
        let Some(note) = link::annotate(&candidate, apps.inventory, &rules) else {
            continue;
        };
        keep[i] = true;
        if let AppLink::InstallDir { name, .. } = &note {
            mark_inside(&mut nodes[i], name);
            install_dirs.push((i, name.clone()));
        }
        nodes[i].app_link = Some(note);
    }
    // A unit noted as an install folder (the install location may be deeper) blocks every row
    // inside it.
    for (i, name) in install_dirs {
        // Pre-order: the rows inside come right after it.
        for (j, x) in nodes.iter_mut().enumerate().skip(i + 1) {
            if !is_below(parent, j, i) {
                break;
            }
            mark_inside(x, &name);
        }
    }
    // Every install location the inventory knows, not only those a unit found: a small launcher
    // folder, a rule-judged one, or the vendor folder itself still blocks the rows at or inside
    // it and, like a protection, every row above it (audit P-1, M4b audit P-1).
    let dirs: Vec<(&CanonPath, &str)> = apps
        .inventory
        .entries
        .iter()
        .filter(|e| e.source != AppSource::Processes)
        .flat_map(|e| e.install_dirs.iter().map(move |d| (d, e.name.as_str())))
        .collect();
    if !dirs.is_empty() {
        for x in nodes.iter_mut() {
            if x.path.is_empty() {
                continue;
            }
            let Some(p) = CanonPath::new(Path::new(&x.path)) else {
                continue;
            };
            if let Some((d, name)) = dirs.iter().find(|(d, _)| p.starts_with(d)) {
                mark_inside(x, name);
                // The install folder itself, whatever judged it.
                if x.blocked.is_none() && p == **d {
                    x.blocked = Some(Blocked::InstalledApp {
                        name: (*name).into(),
                    });
                }
            } else if x.blocked.is_none() && dirs.iter().any(|(d, _)| d.starts_with(&p)) {
                x.blocked = Some(Blocked::ContainsInstalledApp);
            }
        }
    }
    for v in vendors {
        let notes: Vec<&AppLink> = children[v]
            .iter()
            .filter_map(|c| nodes[*c].app_link.as_ref())
            .collect();
        if notes.is_empty() {
            continue;
        }
        let mut sum = VendorSummary {
            units: notes.len() as u32,
            no_trace: 0,
            installed: 0,
            save_files: 0,
        };
        for l in notes {
            match l {
                AppLink::NoTrace { save_files, .. } => {
                    sum.no_trace += 1;
                    sum.save_files += save_files;
                }
                AppLink::Installed { .. } => sum.installed += 1,
                _ => {}
            }
        }
        nodes[v].app_vendor = Some(sum);
        keep[v] = true;
    }
    keep
}

/// Where the `.git` is, as the warning names it: its folder relative to the row, or the row's
/// own name when the row holds it.
fn repo_label(row: &Path, at: &Path, name: &str) -> String {
    match at.strip_prefix(row) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel.display().to_string(),
        _ => name.to_string(),
    }
}

/// Blocks rows after the totals were made, moving each end row's bytes into its column's
/// blocked part (D24). A row already blocked keeps its first reason.
pub fn block_rows(
    nodes: &mut [FlatNode],
    categories: &mut [CategoryTotal],
    blocks: Vec<(u32, Blocked)>,
) {
    if blocks.is_empty() {
        return;
    }
    let mut has_child = vec![false; nodes.len()];
    for x in nodes.iter() {
        if let Some(p) = x.parent_id {
            has_child[p as usize] = true;
        }
    }
    for (id, reason) in blocks {
        let Some(x) = nodes.get_mut(id as usize) else {
            continue;
        };
        if x.blocked.is_some() {
            continue;
        }
        if let (false, Some(cat)) = (has_child[id as usize], x.category) {
            if let Some(total) = categories.iter_mut().find(|t| t.category == cat) {
                let group = reason.group();
                match total.blocked.iter_mut().find(|g| g.group == group) {
                    Some(g) => g.bytes += x.tree_bytes,
                    None => total.blocked.push(BlockedBytes {
                        group,
                        bytes: x.tree_bytes,
                    }),
                }
            }
        }
        x.blocked = Some(reason);
    }
}

/// Why a row cannot be selected, in the order the reasons are checked (D11, D13, Q2, 7B).
/// `contents_only`: the folder's rule takes only old items inside it (Temp). `path`: where the
/// row's items are (a virtual row's is its Temp folder's).
fn blocked_for(
    x: &FlatNode,
    path: &str,
    ctx: Option<&ProtectContext>,
    input: &TidyInput,
    contents_only: bool,
) -> Option<Blocked> {
    let Some(v) = x.verdict.as_ref() else {
        return Some(Blocked::NotJudged);
    };
    if let Some(protection) = v.protections.primary() {
        return Some(Blocked::Protected { protection });
    }
    if input.rules_failed {
        return Some(Blocked::RulesUnavailable);
    }
    if input.read_only_volume {
        return Some(Blocked::ReadOnlyVolume);
    }
    // `.git` and every row inside it (audit C-4, M-3): the judge made them explain-only.
    if v.action == Action::ExplainOnly
        && Path::new(path).components().any(|c| {
            c.as_os_str()
                .to_str()
                .is_some_and(|n| crate::core::paths::eq_ci(n, ".git"))
        })
    {
        return Some(Blocked::RepoHistory);
    }
    if v.action != Action::Quarantine {
        return Some(Blocked::NotQuarantine { action: v.action });
    }
    if contents_only {
        return Some(Blocked::ContentsOnly);
    }
    let Some(ctx) = ctx else {
        return Some(Blocked::NotJudged);
    };
    let Some(canon) = CanonPath::new(Path::new(path)) else {
        return Some(Blocked::Protected {
            protection: Protection::Self_(Reason::Unresolved),
        });
    };
    if ctx.sync_unverified(&canon) {
        return Some(Blocked::SyncDetectionFailed);
    }
    ctx.unresolved_for(&canon)
        .map(|u| Blocked::ProtectionUnresolved {
            what: u.what.clone(),
        })
}

/// Why `targets` gives nothing. A blocked row is something the screen shows with a reason; the
/// other two are caller or session errors, kept apart so M3b and M4 can log them as such
/// (T5 fix review N3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoTarget {
    /// The row exists and cannot be selected, for this reason.
    Blocked(Blocked),
    /// No row with that id in this scan (stale id or a bug).
    NoSuchRow,
    /// A virtual row whose members are missing from the session (a bug).
    NoMembers,
}

/// What an operation on row `id` acts on (T5 audit 1). A folder or file row is its own path; a
/// Temp virtual row is its old members, never Temp itself; a rest row is nothing. A blocked row
/// is refused with its reason, so no caller reaches a path the screen would not let it pick.
pub fn targets(
    nodes: &[FlatNode],
    temp: &[TempMembers],
    id: u32,
) -> Result<Vec<PathBuf>, NoTarget> {
    let x = nodes.get(id as usize).ok_or(NoTarget::NoSuchRow)?;
    if let Some(b) = &x.blocked {
        return Err(NoTarget::Blocked(b.clone()));
    }
    match x.kind {
        NodeKind::Folder | NodeKind::File => Ok(vec![PathBuf::from(&x.path)]),
        NodeKind::Virtual => temp
            .iter()
            .find(|t| t.node_id == id)
            .filter(|t| !t.paths.is_empty())
            .map(|t| t.paths.clone())
            .ok_or(NoTarget::NoMembers),
        NodeKind::Rest => Err(NoTarget::Blocked(Blocked::SmallItems)),
    }
}
