//! M3b selection (T11): which rows are checked, the accounting queue behind them, and the
//! selection total. The screen only draws what this sends (eng review D7: Rust decides).
//!
//! A row's life (plan "노드 하나의 선택·계산 상태"):
//! ```text
//!  press ─► blocked / parent checked ─► refused with the reason
//!        └► M2 allow list done ─► Selected
//!           M2 allow list pending ─► WaitingM2 ─► Selected (or Failed / Cancelled)
//!           otherwise ─► Queued (N번째) ─► Running ─► Selected | Failed (D16) | Cancelled
//!  press again: Selected/Queued/Running/WaitingM2 ─► empty;  Failed/Cancelled ─► queued again
//! ```
//! - One worker runs one job at a time (D5); a job's own scan runs in parallel inside.
//! - Queue tiers (D7, D21): rows pressed one by one (in press order) → the total's disk recount
//!   → group members (fewest files first) → rows checked right after the scan (fewest first).
//! - Only `Selected` rows count toward the total (D13). The total comes from the kept results
//!   (D18) unless a row without a kept list (M2 allow list) is among two or more, or the kept
//!   keys pass the cap: then the union is recounted on disk as a tier-2 job (D21).
//! - Everything carries the scan generation; a new scan drops the whole selection (D4).
//!
//! Paths come only from `ScanResult::roots` (`targets`), never from the screen (T5 audit 1).

use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::accounting::{
    self, union_total, AccountingUpdate, Failure, FileOpener, OnUnreadable, Root, Scope,
    ScopeResult, UnionTotal, SHARED_KEYS_CAP,
};
use super::events::EventBody;
use super::rules::{Grade, VerdictSource};
use super::scan::syncroots::SyncRootDetection;
use super::scan::tree::{Blocked, NoTarget};
use super::scan::{AccountingState, PhaseStatus, ScanResult};
use super::session::{CancelToken, ScanSession};

/// Queue tiers, earliest first (D7, D21).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    Manual = 0,
    Recount = 1,
    Group = 2,
    Auto = 3,
}

/// A row's state as the screen sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum RowState {
    /// An M2 allow-listed folder: selected as soon as M2's result is in.
    WaitingM2,
    /// "대기 중 (N번째)", N from 1 with no gaps over the queued rows.
    Queued {
        position: u32,
    },
    /// "확보량 계산 중".
    Running,
    Selected,
    /// "취소됨": pressing again recalculates.
    Cancelled,
    /// "확보량 계산 실패": pressing again recalculates (D16).
    Failed {
        failure: Failure,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum St {
    WaitingM2,
    Queued(u64),
    Running(u64),
    Selected,
    Cancelled,
    Failed(Failure),
}

impl St {
    /// Checked: counts as the row's parent being checked, and as "in" for a group.
    fn active(self) -> bool {
        !matches!(self, St::Cancelled | St::Failed(_))
    }
}

struct Row {
    st: St,
    /// Checked right after the scan (3B "자동"); cleared for good once the user unchecks it.
    auto: bool,
}

/// Why a press is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Refusal {
    /// The request is for another scan (D4).
    StaleGeneration,
    NoScan,
    NoSuchRow,
    /// A Temp virtual row without members (a bug).
    NoMembers,
    Blocked {
        blocked: Blocked,
    },
    /// A folder above it is checked (parent and child are never both selected).
    ParentSelected,
    /// No member of the group can be selected; why, by reason.
    GroupBlocked {
        reasons: Vec<GroupBlock>,
    },
    /// The screen pressed a row it showed in another state (checked or not) than it is now:
    /// its view was behind. Refused so a check never skips the warning dialog the screen would
    /// have shown (audit M-2); the current view is sent again.
    Changed,
    /// A quarantine, restore or purge job runs (M4 eng review D6).
    JobRunning,
    /// Nothing in the group can be checked by a group press, but `count` members hold a git
    /// repository (Q3): each is checked on its own, through the strong warning.
    GroupNeedsReview {
        count: u32,
    },
}

/// Why a group member cannot be selected now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum MemberBlock {
    Blocked { blocked: Blocked },
    ParentSelected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GroupBlock {
    pub reason: MemberBlock,
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupCheck {
    None,
    Some,
    All,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GroupView {
    pub id: u32,
    pub check: GroupCheck,
    /// Members checked (selected or on their way).
    pub checked: u32,
    /// Members waiting or being calculated ("계산 중 N개").
    pub calculating: u32,
    /// Members not checked that a press would check.
    pub selectable: u32,
    /// Members that cannot be selected now, by reason ("K개 선택 불가").
    pub blocked: Vec<GroupBlock>,
    /// Members a group press leaves out because a git repository is inside (Q3, "따로 확인
    /// 필요 K개"); each can be checked on its own.
    pub review: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TotalStatus {
    Exact,
    /// "합계 계산 중": the union is being recounted on disk (D21). The bytes are the selected
    /// rows' own exclusive bytes, a lower bound.
    Recounting,
    /// The recount was cancelled; the bytes are the lower bound.
    Cancelled,
    /// The recount failed: a selected folder vanished or cannot be read now (D16, audit M-6).
    /// The bytes are the lower bound.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TotalView {
    /// "비우면 N 확보 (확정)".
    pub exclusive_bytes: u64,
    /// "+ 미검증 M (최대치)" (Q3).
    pub unverified_bytes: u64,
    pub selected: u32,
    /// "계산 중 N개 (합계에 아직 없음)" (D13).
    pub calculating: u32,
    pub status: TotalStatus,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RowView {
    pub id: u32,
    pub state: RowState,
    pub auto: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SelectionView {
    /// Bumped by every view, under the selection lock: views are sent after the lock is
    /// released and can arrive out of order, so the screen keeps the highest (audit M-2).
    pub seq: u64,
    /// Every row with a state, by id.
    pub rows: Vec<RowView>,
    pub groups: Vec<GroupView>,
    pub total: TotalView,
    /// The "미리 골라 두었습니다" line (3B): off once the user changes any check.
    pub auto_notice: bool,
}

/// What the selection knows about each row, fixed at the start (the scan is a snapshot).
struct Info {
    parent: Option<u32>,
    blocked: Option<Blocked>,
    files: u64,
    roots: Result<Vec<Root>, NoTarget>,
    /// Checked right after the scan: a built-in rule's "안전" verdict (3B).
    default_checked: bool,
    /// A git repository is inside (Q3): never checked automatically or by a group press.
    repo_inside: bool,
}

enum JobTarget {
    Row(u32),
    Recount { version: u64, scope: Scope },
}

struct Job {
    seq: u64,
    tier: Tier,
    files: u64,
    target: JobTarget,
    token: CancelToken,
}

impl Job {
    fn key(&self) -> (Tier, u64, u64) {
        match self.tier {
            Tier::Manual | Tier::Recount => (self.tier, 0, self.seq),
            Tier::Group | Tier::Auto => (self.tier, self.files, self.seq),
        }
    }
}

enum Recount {
    None,
    /// Queued or running for that selection version.
    Pending(u64),
    Done {
        version: u64,
        total: AccountingUpdate,
    },
    Cancelled(u64),
    Failed(u64),
}

pub struct Selection {
    generation: u64,
    info: Vec<Info>,
    groups: Vec<(u32, Vec<u32>)>,
    rows: BTreeMap<u32, Row>,
    /// Results of finished jobs and M2, by row; a row checked again reuses its result.
    results: HashMap<u32, Kept>,
    queue: Vec<Job>,
    /// The running job: its sequence number, token, and whether it is the total's recount.
    running: Option<(u64, CancelToken, bool)>,
    next_seq: u64,
    worker: bool,
    /// Bumped whenever the set of selected rows changes.
    version: u64,
    recount: Recount,
    auto_notice: bool,
    /// The last view's number (`SelectionView::seq`).
    view_seq: u64,
    /// The kept-list union of the selected rows, for `version` (computed once per change, not
    /// per view).
    union_cache: Option<(u64, UnionTotal)>,
    opener: Arc<dyn FileOpener + Send>,
    sync: SyncRootDetection,
    max_depth: usize,
    /// Kept-key cap before the total is recounted on disk (D18); tests lower it.
    cap: usize,
    /// Rows this scan moved to quarantine, by row: the records still held, and what the rows
    /// they blocked were before. When the last one is restored to its original place the rows
    /// come back as they were (사용자 2026-12-30: no new scan needed).
    held: HashMap<u32, Held>,
    /// Tests: hold the worker so several jobs can queue up first.
    paused: bool,
    #[cfg(test)]
    ran: Vec<Ran>,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ran {
    Row(u32),
    Recount,
}

#[derive(Clone)]
struct Kept {
    result: ScopeResult,
    /// `false` for an M2 result: no kept shared-file list (D21).
    has_list: bool,
}

pub struct StartOptions {
    pub opener: Arc<dyn FileOpener + Send>,
    pub sync: SyncRootDetection,
    pub max_depth: usize,
    /// Check the "안전" rows right after the scan (3B). Off in some tests.
    pub auto_check: bool,
    pub paused: bool,
}

impl Selection {
    fn new(generation: u64, r: &ScanResult, o: StartOptions) -> Self {
        let info = r
            .nodes
            .iter()
            .map(|n| Info {
                parent: n.parent_id,
                blocked: n.blocked.clone(),
                files: n.files.unwrap_or(0),
                roots: r.roots(n.id),
                default_checked: n
                    .verdict
                    .as_ref()
                    .is_some_and(|v| v.source == VerdictSource::Rule && v.grade == Grade::Safe),
                repo_inside: n.repo_inside.is_some(),
            })
            .collect();
        Selection {
            generation,
            info,
            groups: r.groups.iter().map(|g| (g.id, g.members.clone())).collect(),
            rows: BTreeMap::new(),
            results: HashMap::new(),
            queue: Vec::new(),
            running: None,
            next_seq: 0,
            worker: false,
            version: 0,
            recount: Recount::None,
            auto_notice: false,
            view_seq: 0,
            union_cache: None,
            opener: o.opener,
            sync: o.sync,
            max_depth: o.max_depth,
            cap: SHARED_KEYS_CAP,
            held: HashMap::new(),
            paused: o.paused,
            #[cfg(test)]
            ran: Vec::new(),
        }
    }

    fn active(&self, id: u32) -> bool {
        self.rows.get(&id).is_some_and(|r| r.st.active())
    }

    fn has_active_ancestor(&self, id: u32) -> bool {
        let mut p = self.info[id as usize].parent;
        while let Some(x) = p {
            if self.active(x) {
                return true;
            }
            p = self.info[x as usize].parent;
        }
        false
    }

    fn is_below(&self, id: u32, ancestor: u32) -> bool {
        let mut p = self.info[id as usize].parent;
        while let Some(x) = p {
            if x == ancestor {
                return true;
            }
            p = self.info[x as usize].parent;
        }
        false
    }

    fn check_selectable(&self, id: u32) -> Result<(), Refusal> {
        let info = self.info.get(id as usize).ok_or(Refusal::NoSuchRow)?;
        if let Some(b) = &info.blocked {
            return Err(Refusal::Blocked { blocked: b.clone() });
        }
        match &info.roots {
            Ok(_) => {}
            Err(NoTarget::Blocked(b)) => return Err(Refusal::Blocked { blocked: b.clone() }),
            Err(NoTarget::NoSuchRow) => return Err(Refusal::NoSuchRow),
            Err(NoTarget::NoMembers) => return Err(Refusal::NoMembers),
        }
        if self.has_active_ancestor(id) {
            return Err(Refusal::ParentSelected);
        }
        Ok(())
    }

    fn member_block(&self, id: u32) -> Option<MemberBlock> {
        match self.check_selectable(id) {
            Ok(()) => None,
            Err(Refusal::ParentSelected) => Some(MemberBlock::ParentSelected),
            Err(Refusal::Blocked { blocked }) => Some(MemberBlock::Blocked { blocked }),
            Err(_) => Some(MemberBlock::Blocked {
                blocked: Blocked::NotJudged,
            }),
        }
    }

    /// Unchecks a row and drops its job.
    fn remove(&mut self, id: u32) {
        let Some(row) = self.rows.remove(&id) else {
            return;
        };
        match row.st {
            St::Queued(seq) => {
                if let Some(i) = self.queue.iter().position(|j| j.seq == seq) {
                    self.queue.remove(i).token.cancel();
                }
            }
            St::Running(seq) => {
                if let Some((s, t, _)) = &self.running {
                    if *s == seq {
                        t.cancel();
                    }
                }
            }
            St::Selected => self.version += 1,
            _ => {}
        }
    }

    /// Checks a selectable row: unchecks everything below it (parent check, D5), then
    /// selects it from a known result or queues a job.
    fn add(&mut self, session: &ScanSession, id: u32, tier: Tier, auto: bool) {
        let below: Vec<u32> = self
            .rows
            .keys()
            .copied()
            .filter(|x| self.is_below(*x, id))
            .collect();
        for x in below {
            self.remove(x);
        }
        self.rows.remove(&id);
        if self.results.contains_key(&id) {
            self.rows.insert(
                id,
                Row {
                    st: St::Selected,
                    auto,
                },
            );
            self.version += 1;
            return;
        }
        // An M2 allow-listed folder waits for M2 instead of a job of its own (D5).
        let m2 = session.with_node(self.generation, id, |n| {
            (n.accounting, n.exclusive_bytes.is_some())
        });
        match m2 {
            Some((AccountingState::Pending, _)) => {
                self.rows.insert(
                    id,
                    Row {
                        st: St::WaitingM2,
                        auto,
                    },
                );
                return;
            }
            Some((AccountingState::Done, true)) => {
                if let Some(u) = session.with_node(self.generation, id, m2_update) {
                    self.results.insert(id, m2_kept(u));
                    self.rows.insert(
                        id,
                        Row {
                            st: St::Selected,
                            auto,
                        },
                    );
                    self.version += 1;
                    return;
                }
            }
            _ => {}
        }
        let Some(token) = session.register_job(self.generation) else {
            return;
        };
        let seq = self.next_seq;
        self.next_seq += 1;
        self.queue.push(Job {
            seq,
            tier,
            files: self.info[id as usize].files,
            target: JobTarget::Row(id),
            token,
        });
        self.queue.sort_by_key(Job::key);
        self.rows.insert(
            id,
            Row {
                st: St::Queued(seq),
                auto,
            },
        );
    }

    /// Decides how the total is made and queues a disk recount when the kept lists cannot
    /// give it (D18, D21). A queued recount for an older selection is replaced.
    fn refresh_total(&mut self, session: &ScanSession) {
        let selected: Vec<u32> = self.selected_ids();
        let needs_disk = selected.len() >= 2 && {
            let lists = selected.iter().all(|id| self.results[id].has_list);
            let keys: usize = selected
                .iter()
                .map(|id| self.results[id].result.shared_files.len())
                .sum();
            !lists || keys > self.cap
        };
        let current = match self.recount {
            Recount::Pending(v) | Recount::Cancelled(v) | Recount::Failed(v) => v == self.version,
            Recount::Done { version, .. } => version == self.version,
            Recount::None => false,
        };
        if !needs_disk || current {
            if !needs_disk {
                self.drop_recount();
            }
            return;
        }
        self.drop_recount();
        let roots: Vec<Root> = selected
            .iter()
            .filter_map(|id| self.info[*id as usize].roots.as_ref().ok())
            .flatten()
            .cloned()
            .collect();
        let Some(token) = session.register_job(self.generation) else {
            return;
        };
        let seq = self.next_seq;
        self.next_seq += 1;
        self.queue.push(Job {
            seq,
            tier: Tier::Recount,
            files: 0,
            target: JobTarget::Recount {
                version: self.version,
                scope: Scope {
                    node_id: u32::MAX,
                    roots,
                    nodes: Vec::new(),
                    unreadable: OnUnreadable::Skip,
                },
            },
            token,
        });
        self.queue.sort_by_key(Job::key);
        self.recount = Recount::Pending(self.version);
    }

    /// Drops a queued recount; a running one is cancelled (its selection is gone).
    fn drop_recount(&mut self) {
        if let Some(i) = self
            .queue
            .iter()
            .position(|j| matches!(j.target, JobTarget::Recount { .. }))
        {
            self.queue.remove(i).token.cancel();
        }
        if matches!(self.recount, Recount::Pending(v) if v != self.version) {
            if let Some((_, t, true)) = &self.running {
                t.cancel();
            }
        }
        self.recount = Recount::None;
    }

    fn selected_ids(&self) -> Vec<u32> {
        self.rows
            .iter()
            .filter(|(_, r)| r.st == St::Selected)
            .map(|(id, _)| *id)
            .collect()
    }

    fn total(&mut self) -> TotalView {
        let selected = self.selected_ids();
        let calculating = self
            .rows
            .values()
            .filter(|r| matches!(r.st, St::Queued(_) | St::Running(_) | St::WaitingM2))
            .count() as u32;
        let lower = {
            let mut t = (0u64, 0u64);
            for id in &selected {
                let r = &self.results[id].result;
                t.0 += r.total.exclusive_bytes;
                t.1 += r.total.unverified_bytes;
            }
            t
        };
        let v = self.version;
        let (status, (excl, unver)) = match &self.recount {
            Recount::Done { version, total } if *version == v => (
                TotalStatus::Exact,
                (total.exclusive_bytes, total.unverified_bytes),
            ),
            Recount::Pending(x) if *x == v => (TotalStatus::Recounting, lower),
            Recount::Cancelled(x) if *x == v => (TotalStatus::Cancelled, lower),
            Recount::Failed(x) if *x == v => (TotalStatus::Failed, lower),
            _ => {
                // The union is rebuilt only when the selection changed (audit note 7): near
                // the cap it holds millions of keys, and a view is made for every event.
                let t = match self.union_cache {
                    Some((x, t)) if x == v => t,
                    _ => {
                        let kept: Vec<&ScopeResult> =
                            selected.iter().map(|id| &self.results[id].result).collect();
                        let t = union_total(&kept);
                        self.union_cache = Some((v, t));
                        t
                    }
                };
                (TotalStatus::Exact, (t.exclusive_bytes, t.unverified_bytes))
            }
        };
        TotalView {
            exclusive_bytes: excl,
            unverified_bytes: unver,
            selected: selected.len() as u32,
            calculating,
            status,
        }
    }

    fn view(&mut self) -> SelectionView {
        self.view_seq += 1;
        let mut position = HashMap::new();
        let mut n = 0u32;
        for j in &self.queue {
            if let JobTarget::Row(id) = j.target {
                n += 1;
                position.insert(id, n);
            }
        }
        let rows = self
            .rows
            .iter()
            .map(|(id, r)| RowView {
                id: *id,
                state: match r.st {
                    St::WaitingM2 => RowState::WaitingM2,
                    St::Queued(_) => RowState::Queued {
                        position: position.get(id).copied().unwrap_or(0),
                    },
                    St::Running(_) => RowState::Running,
                    St::Selected => RowState::Selected,
                    St::Cancelled => RowState::Cancelled,
                    St::Failed(failure) => RowState::Failed { failure },
                },
                auto: r.auto,
            })
            .collect();
        let groups = self
            .groups
            .iter()
            .map(|(gid, members)| self.group_view(*gid, members))
            .collect();
        let total = self.total();
        SelectionView {
            seq: self.view_seq,
            rows,
            groups,
            total,
            auto_notice: self.auto_notice,
        }
    }

    fn group_view(&self, id: u32, members: &[u32]) -> GroupView {
        let (mut checked, mut calculating, mut selectable, mut review) = (0, 0, 0, 0);
        let mut blocked: Vec<GroupBlock> = Vec::new();
        for m in members {
            if self.active(*m) {
                checked += 1;
                if !matches!(self.rows[m].st, St::Selected) {
                    calculating += 1;
                }
                continue;
            }
            match self.member_block(*m) {
                None if self.info[*m as usize].repo_inside => review += 1,
                None => selectable += 1,
                Some(reason) => match blocked.iter_mut().find(|b| b.reason == reason) {
                    Some(b) => b.count += 1,
                    None => blocked.push(GroupBlock { reason, count: 1 }),
                },
            }
        }
        // As the row shows it: "N개 중 M개 선택" is partial while any member is unchecked.
        let check = if checked == 0 {
            GroupCheck::None
        } else if checked as usize == members.len() {
            GroupCheck::All
        } else {
            GroupCheck::Some
        };
        GroupView {
            id,
            check,
            checked,
            calculating,
            selectable,
            blocked,
            review,
        }
    }
}

fn m2_update(n: &super::scan::FlatNode) -> AccountingUpdate {
    AccountingUpdate {
        node_id: n.id,
        exclusive_bytes: n.exclusive_bytes.unwrap_or(0),
        shared_bytes: n.shared_bytes.unwrap_or(0),
        unverified_files: n.unverified_files,
        unverified_bytes: n.unverified_bytes,
        logical_bytes: n.logical_bytes.unwrap_or(0),
        vanished_roots: n.vanished_roots,
        failure: None,
    }
}

fn m2_kept(u: AccountingUpdate) -> Kept {
    Kept {
        result: ScopeResult {
            total: u,
            nested: Vec::new(),
            shared_files: HashMap::new(),
        },
        has_list: false,
    }
}

/// Starts the selection of a scan whose result is stored: checks the "안전" rows (3B) and
/// starts the worker.
pub fn start(session: &Arc<ScanSession>, generation: u64, o: StartOptions) {
    let auto_check = o.auto_check;
    let Some(mut sel) = session.with_result(generation, |r| Selection::new(generation, r, o))
    else {
        return;
    };
    if auto_check {
        for id in 0..sel.info.len() as u32 {
            let info = &sel.info[id as usize];
            if info.default_checked && !info.repo_inside && sel.check_selectable(id).is_ok() {
                sel.add(session, id, Tier::Auto, true);
            }
        }
        sel.auto_notice = !sel.rows.is_empty();
    }
    sel.refresh_total(session);
    let view = sel.view();
    let spawn = claim_worker(&mut sel);
    {
        let mut slot = session.selection.lock().unwrap();
        // A newer scan may have started meanwhile.
        if session.generation() != generation {
            return;
        }
        *slot = Some(sel);
    }
    session.emit(generation, EventBody::Selection(view));
    if spawn {
        spawn_worker(session.clone(), generation);
    }
}

fn claim_worker(sel: &mut Selection) -> bool {
    if sel.worker || sel.paused || sel.queue.is_empty() {
        return false;
    }
    sel.worker = true;
    true
}

/// Runs `f` on the current selection of `generation`, then refreshes the total, sends the
/// view and starts the worker if work is queued.
fn change<T>(
    session: &Arc<ScanSession>,
    generation: u64,
    f: impl FnOnce(&mut Selection, &ScanSession) -> Result<T, Refusal>,
) -> Result<SelectionView, Refusal> {
    let (view, spawn) = {
        let mut slot = session.selection.lock().unwrap();
        let sel = match slot.as_mut() {
            Some(s) if s.generation == generation => s,
            Some(_) => return Err(Refusal::StaleGeneration),
            None if session.generation() != generation => return Err(Refusal::StaleGeneration),
            None => return Err(Refusal::NoScan),
        };
        // Under the selection lock, where `ScanSession::begin_job` sets the flag (D6).
        if session.job_running() {
            return Err(Refusal::JobRunning);
        }
        f(sel, session)?;
        sel.refresh_total(session);
        (sel.view(), claim_worker(sel))
    };
    session.emit(generation, EventBody::Selection(view.clone()));
    if spawn {
        spawn_worker(session.clone(), generation);
    }
    Ok(view)
}

/// A checkbox press on one row (D4: refused for another generation).
pub fn toggle_select(
    session: &Arc<ScanSession>,
    generation: u64,
    id: u32,
) -> Result<SelectionView, Refusal> {
    press(session, generation, id, None)
}

/// A press from the screen, with whether the screen showed the row checked. The screen asks
/// for the warning dialog only when it shows the row unchecked, so a press it made on a row it
/// still showed checked must not check it (audit M-2): refused with `Changed`, and the current
/// view is sent again so the screen catches up.
pub fn press_row(
    session: &Arc<ScanSession>,
    generation: u64,
    id: u32,
    shown_checked: bool,
) -> Result<SelectionView, Refusal> {
    let out = press(session, generation, id, Some(shown_checked));
    if out == Err(Refusal::Changed) {
        resend(session, generation);
    }
    out
}

fn press(
    session: &Arc<ScanSession>,
    generation: u64,
    id: u32,
    shown_checked: Option<bool>,
) -> Result<SelectionView, Refusal> {
    change(session, generation, |sel, s| {
        let checked = sel.rows.get(&id).is_some_and(|r| r.st.active());
        if shown_checked.is_some_and(|shown| shown != checked) {
            return Err(Refusal::Changed);
        }
        sel.auto_notice = false;
        match sel.rows.get(&id).map(|r| r.st) {
            Some(st) if st.active() => {
                sel.remove(id);
                Ok(())
            }
            _ => {
                sel.check_selectable(id)?;
                sel.add(s, id, Tier::Manual, false);
                Ok(())
            }
        }
    })
}

/// A press on a group row (D7): checks every member that can still be checked; when none is
/// left, unchecks them all. Refused with the reasons when no member can be checked at all.
/// No warning dialog: groups hold no user data.
pub fn toggle_group(
    session: &Arc<ScanSession>,
    generation: u64,
    group_id: u32,
) -> Result<SelectionView, Refusal> {
    change(session, generation, |sel, s| {
        let members = sel
            .groups
            .iter()
            .find(|(g, _)| *g == group_id)
            .map(|(_, m)| m.clone())
            .ok_or(Refusal::NoSuchRow)?;
        let v = sel.group_view(group_id, &members);
        if v.checked == 0 && v.selectable == 0 {
            if v.review > 0 {
                return Err(Refusal::GroupNeedsReview { count: v.review });
            }
            return Err(Refusal::GroupBlocked { reasons: v.blocked });
        }
        sel.auto_notice = false;
        if v.selectable > 0 {
            for m in members {
                let review = sel.info[m as usize].repo_inside;
                if !sel.active(m) && !review && sel.check_selectable(m).is_ok() {
                    sel.add(s, m, Tier::Group, false);
                }
            }
        } else {
            for m in members {
                if sel.active(m) {
                    sel.remove(m);
                }
            }
        }
        Ok(())
    })
}

/// [선택 모두 해제]: unchecks every row, the user's own and the "자동" ones (사용자 2026-12-30).
pub fn clear_all(session: &Arc<ScanSession>, generation: u64) -> Result<SelectionView, Refusal> {
    change(session, generation, |sel, _| {
        let all: Vec<u32> = sel.rows.keys().copied().collect();
        for id in all {
            sel.remove(id);
        }
        sel.auto_notice = false;
        Ok(())
    })
}

/// [미리 고른 것 해제] (3B): unchecks the rows still marked "자동"; the user's own stay.
pub fn clear_auto(session: &Arc<ScanSession>, generation: u64) -> Result<SelectionView, Refusal> {
    change(session, generation, |sel, _| {
        let auto: Vec<u32> = sel
            .rows
            .iter()
            .filter(|(_, r)| r.auto)
            .map(|(id, _)| *id)
            .collect();
        for id in auto {
            sel.remove(id);
        }
        sel.auto_notice = false;
        Ok(())
    })
}

pub fn view(session: &ScanSession) -> Option<SelectionView> {
    session.selection.lock().unwrap().as_mut().map(|s| s.view())
}

/// `get_selection`'s reply: the view with the scan it belongs to (M3b audit note 2, D4), as
/// the screen keeps it (`ShownSelection`). Events carry the generation beside the view already.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ShownSelection {
    pub generation: u64,
    pub view: SelectionView,
}

pub fn shown(session: &ScanSession) -> Option<ShownSelection> {
    session
        .selection
        .lock()
        .unwrap()
        .as_mut()
        .map(|s| ShownSelection {
            generation: s.generation,
            view: s.view(),
        })
}

/// Why a quarantine job does not take the selection (M4 design 3, gate 2-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimError {
    /// Another scan's request, or no selection for it (D4).
    StaleGeneration,
    /// The screen's selection is not Rust's: other rows, or an older view (`seq`).
    Changed,
    /// A row's or the total's bytes are still being counted, or M2 still runs (D13).
    Calculating,
    Empty,
}

impl std::fmt::Display for ClaimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ClaimError::StaleGeneration => "다른 스캔의 선택입니다. 다시 스캔한 결과에서 고르세요",
            ClaimError::Changed => "화면의 선택이 바뀌었습니다. 선택을 확인하고 다시 누르세요",
            ClaimError::Calculating => "확보량을 계산하는 중입니다. 계산이 끝난 뒤 다시 누르세요",
            ClaimError::Empty => "고른 항목이 없습니다",
        })
    }
}

/// The rows a quarantine job moves (gate 3): exactly the selected rows, as the screen showed
/// them in view `seq`, with each row's exclusive bytes from its kept result. Call it while
/// holding the job flag (`ScanSession::begin_job`), so the selection cannot change after.
/// Refused while anything is still counted: the job moves only rows whose bytes are known.
pub fn claim_for_quarantine(
    session: &ScanSession,
    generation: u64,
    seq: u64,
    ids: &[u32],
) -> Result<Vec<(u32, Option<u64>)>, ClaimError> {
    let slot = session.selection.lock().unwrap();
    let sel = slot
        .as_ref()
        .filter(|s| s.generation == generation)
        .ok_or(ClaimError::StaleGeneration)?;
    let m2_running = session
        .with_result(generation, |r| {
            r.summary.accounting_status == PhaseStatus::Running
        })
        .ok_or(ClaimError::StaleGeneration)?;
    let mut wanted: Vec<u32> = ids.to_vec();
    wanted.sort_unstable();
    wanted.dedup();
    let selected = sel.selected_ids();
    if seq != sel.view_seq || wanted.len() != ids.len() || wanted != selected {
        return Err(ClaimError::Changed);
    }
    let counting = sel
        .rows
        .values()
        .any(|r| matches!(r.st, St::Queued(_) | St::Running(_) | St::WaitingM2));
    if counting
        || m2_running
        || sel.running.is_some()
        || !sel.queue.is_empty()
        || matches!(sel.recount, Recount::Pending(_))
    {
        return Err(ClaimError::Calculating);
    }
    if selected.is_empty() {
        return Err(ClaimError::Empty);
    }
    Ok(selected
        .into_iter()
        .map(|id| {
            let bytes = sel.results.get(&id).map(|k| k.result.total.exclusive_bytes);
            (id, bytes)
        })
        .collect())
}

/// A row moved to quarantine in this scan: its records still held, and what it and the rows
/// below it were blocked by before (in the result, in the selection).
struct Held {
    entries: HashSet<i64>,
    before: Vec<(u32, Option<Blocked>, Option<Blocked>)>,
}

/// After a quarantine job: the moved rows (with the record each move made), and every row
/// below them, become "격리함으로 옮김" in the result and the selection; they leave the
/// selection and cannot be checked again unless restored to their place (`restored`). Called
/// before the job flag drops. The view is sent, and a recount of the rows still selected
/// starts if the total needs one.
pub fn quarantined(session: &Arc<ScanSession>, generation: u64, moved: &[(u32, i64)]) {
    if moved.is_empty() {
        return;
    }
    let (view, spawn) = {
        let mut slot = session.selection.lock().unwrap();
        let Some(sel) = slot.as_mut().filter(|s| s.generation == generation) else {
            return;
        };
        let mut guard = session.result.lock().unwrap();
        let mut result = guard
            .as_mut()
            .filter(|r| r.summary.generation == generation);
        for &(row, entry) in moved {
            if let Some(h) = sel.held.get_mut(&row) {
                // Another member of the same Temp row.
                h.entries.insert(entry);
                continue;
            }
            let gone: Vec<u32> = (0..sel.info.len() as u32)
                .filter(|id| *id == row || sel.is_below(*id, row))
                .filter(|id| sel.info[*id as usize].blocked != Some(Blocked::Quarantined))
                .collect();
            let mut before = Vec::with_capacity(gone.len());
            for id in gone {
                let in_result = result.as_mut().and_then(|r| {
                    let was = r.nodes.get(id as usize).and_then(|n| n.blocked.clone());
                    r.mark_quarantined(id);
                    was
                });
                sel.remove(id);
                let in_sel = sel.info[id as usize].blocked.replace(Blocked::Quarantined);
                before.push((id, in_result, in_sel));
            }
            sel.held.insert(
                row,
                Held {
                    entries: HashSet::from([entry]),
                    before,
                },
            );
        }
        drop(guard);
        sel.refresh_total(session);
        (sel.view(), claim_worker(sel))
    };
    session.emit(generation, EventBody::Selection(view));
    if spawn {
        spawn_worker(session.clone(), generation);
    }
}

/// After record `entry` was restored to its original place: once every record its row moved
/// is back, the row and those below it are as they were before the move, in the result and the
/// selection, and can be checked again in this scan. Quarantine checks each item again anyway
/// (the same file ID: a rename keeps it). Whether a row came back; the view is sent then.
pub fn restored(session: &Arc<ScanSession>, entry: i64) -> bool {
    let (generation, view) = {
        let mut slot = session.selection.lock().unwrap();
        let Some(sel) = slot.as_mut() else {
            return false;
        };
        let Some(row) = sel
            .held
            .iter()
            .find(|(_, h)| h.entries.contains(&entry))
            .map(|(r, _)| *r)
        else {
            return false;
        };
        let h = sel.held.get_mut(&row).expect("found");
        h.entries.remove(&entry);
        if !h.entries.is_empty() {
            return false;
        }
        let h = sel.held.remove(&row).expect("found");
        {
            let mut result = session.result.lock().unwrap();
            if let Some(r) = result
                .as_mut()
                .filter(|r| r.summary.generation == sel.generation)
            {
                for (id, was, _) in &h.before {
                    r.set_blocked(*id, was.clone());
                }
            }
        }
        for (id, _, was) in h.before {
            sel.info[id as usize].blocked = was;
        }
        (sel.generation, sel.view())
    };
    session.emit(generation, EventBody::Selection(view));
    true
}

/// Sends the current view again (after a `Changed` refusal).
fn resend(session: &ScanSession, generation: u64) {
    let view = {
        let mut slot = session.selection.lock().unwrap();
        let Some(sel) = slot.as_mut().filter(|s| s.generation == generation) else {
            return;
        };
        sel.view()
    };
    session.emit(generation, EventBody::Selection(view));
}

/// M2's result for a row waiting on it (called by `ScanSession::apply`).
pub(crate) fn on_m2_update(session: &Arc<ScanSession>, generation: u64, u: &AccountingUpdate) {
    let (view, spawn) = {
        let mut slot = session.selection.lock().unwrap();
        let Some(sel) = slot.as_mut().filter(|s| s.generation == generation) else {
            return;
        };
        let Some(row) = sel.rows.get_mut(&u.node_id) else {
            return;
        };
        if row.st != St::WaitingM2 {
            return;
        }
        match u.failure {
            Some(f) => row.st = St::Failed(f),
            None => {
                row.st = St::Selected;
                sel.results.insert(u.node_id, m2_kept(u.clone()));
                sel.version += 1;
            }
        }
        sel.refresh_total(session);
        // The total may now need a disk recount (D21) while the worker is idle: start it, or
        // the total stays "합계 계산 중" for good (audit M-1).
        (sel.view(), claim_worker(sel))
    };
    session.emit(generation, EventBody::Selection(view));
    if spawn {
        spawn_worker(session.clone(), generation);
    }
}

/// M2 stopped before a waiting row's result came in: it becomes "취소됨".
pub(crate) fn on_m2_cancelled(session: &Arc<ScanSession>, generation: u64) {
    let view = {
        let mut slot = session.selection.lock().unwrap();
        let Some(sel) = slot.as_mut().filter(|s| s.generation == generation) else {
            return;
        };
        let mut any = false;
        for r in sel.rows.values_mut() {
            if r.st == St::WaitingM2 {
                r.st = St::Cancelled;
                any = true;
            }
        }
        if !any {
            return;
        }
        sel.view()
    };
    session.emit(generation, EventBody::Selection(view));
}

/// The single worker (D5): takes the next job, runs it outside the lock, records the result.
fn spawn_worker(session: Arc<ScanSession>, generation: u64) {
    std::thread::spawn(move || worker(&session, generation));
}

fn worker(session: &Arc<ScanSession>, generation: u64) {
    loop {
        // Take the next job, or stop.
        let (job, scope, opener, sync, max_depth, view) = {
            let mut slot = session.selection.lock().unwrap();
            let Some(sel) = slot.as_mut().filter(|s| s.generation == generation) else {
                return;
            };
            if sel.queue.is_empty() || sel.paused {
                sel.worker = false;
                return;
            }
            let job = sel.queue.remove(0);
            if job.token.is_cancelled() {
                // Cancelled while queued (cancel button): never opened (D5).
                if let JobTarget::Row(id) = job.target {
                    if let Some(r) = sel.rows.get_mut(&id) {
                        if r.st == St::Queued(job.seq) {
                            r.st = St::Cancelled;
                        }
                    }
                } else {
                    sel.recount = Recount::Cancelled(sel.version);
                }
                let view = sel.view();
                drop(slot);
                session.emit(generation, EventBody::Selection(view));
                continue;
            }
            let scope = match &job.target {
                JobTarget::Row(id) => {
                    if let Some(r) = sel.rows.get_mut(id) {
                        r.st = St::Running(job.seq);
                    }
                    let roots = sel.info[*id as usize].roots.clone().unwrap_or_default();
                    Scope {
                        node_id: *id,
                        roots,
                        nodes: Vec::new(),
                        unreadable: OnUnreadable::Fail,
                    }
                }
                JobTarget::Recount { scope, .. } => scope.clone(),
            };
            #[cfg(test)]
            sel.ran.push(match job.target {
                JobTarget::Row(id) => Ran::Row(id),
                JobTarget::Recount { .. } => Ran::Recount,
            });
            let is_recount = matches!(job.target, JobTarget::Recount { .. });
            sel.running = Some((job.seq, job.token.clone(), is_recount));
            (
                job,
                scope,
                sel.opener.clone(),
                sel.sync.clone(),
                sel.max_depth,
                sel.view(),
            )
        };
        session.emit(generation, EventBody::Selection(view));

        // On the scan pool's large stacks, like the walk and M2: the listing recurses as deep
        // as the folder goes, which overflows a plain thread's stack in debug builds (audit M-4).
        let out = super::scan::pool().install(|| {
            accounting::account(
                &scope,
                opener.as_ref(),
                &sync,
                max_depth,
                job.token.progress(),
            )
        });

        let mut apply: Option<AccountingUpdate> = None;
        let view = {
            let mut slot = session.selection.lock().unwrap();
            let Some(sel) = slot.as_mut().filter(|s| s.generation == generation) else {
                return;
            };
            sel.running = None;
            match job.target {
                JobTarget::Row(id) => {
                    let mine = sel
                        .rows
                        .get(&id)
                        .is_some_and(|r| r.st == St::Running(job.seq));
                    if mine {
                        let row = sel.rows.get_mut(&id).unwrap();
                        match out {
                            None => row.st = St::Cancelled,
                            Some(Err(f)) => {
                                row.st = St::Failed(f);
                                apply = Some(AccountingUpdate {
                                    node_id: id,
                                    exclusive_bytes: 0,
                                    shared_bytes: 0,
                                    unverified_files: 0,
                                    unverified_bytes: 0,
                                    logical_bytes: 0,
                                    vanished_roots: 0,
                                    failure: Some(f),
                                });
                            }
                            Some(Ok(r)) => {
                                row.st = St::Selected;
                                apply = Some(r.total.clone());
                                sel.results.insert(
                                    id,
                                    Kept {
                                        result: r,
                                        has_list: true,
                                    },
                                );
                                sel.version += 1;
                            }
                        }
                    }
                }
                JobTarget::Recount { version, .. } => {
                    if version == sel.version {
                        sel.recount = match out {
                            Some(Ok(r)) => Recount::Done {
                                version,
                                total: r.total,
                            },
                            Some(Err(_)) => Recount::Failed(version),
                            None => Recount::Cancelled(version),
                        };
                    }
                }
            }
            sel.refresh_total(session);
            sel.view()
        };
        // The size column shows the row's own result (D22: calculated because it was checked).
        if let Some(u) = apply {
            if session.apply(generation, &u) {
                session.emit(generation, EventBody::Accounting(u));
            }
        }
        session.emit(generation, EventBody::Selection(view));
    }
}

#[cfg(test)]
mod tests;
