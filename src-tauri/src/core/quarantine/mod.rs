//! M4: quarantine, restore and purge (SPEC M4, `docs/plans/m4-quarantine.md`).
//!
//! - `guard`: whether the app may change the disk at all (token, debug TestZone), and the
//!   user's quarantine folder (S4); later the one-app mutex.
//! - `fsops`: the handle-based operations that change the disk; each takes a
//!   `guard::DiskWrite`.
//! - `store`: the records (SQLite), manifests and reconcile.
//! - `restore`: an entry back to its place, beside what is there, or to a picked folder.
//! - `purge`: entries deleted for good by handle, and the receipt.
//! - This file also has what the quarantine screen reads (`overview`) and the reconcile run
//!   at start-up (`startup`).
//! - This file: the quarantine job (design 3). A gate for the whole job; then each item is
//!   checked against the disk as it is now, right before it moves, and recorded first:
//!
//! ```text
//! gate:  token ─ job flag ─ generation ─ selection (same rows, same view, nothing counting)
//!        ─ records ─ quarantine folder ─ fresh protection context (sync roots again, S7)
//! item:  plain name ─ TestZone ─ hold the parent chain, open the item (no link, same kind,
//!        same file ID) ─ rules above read again ─ check_item (subtree) ─ verdict again
//!        ─ no new .git (Q3) ─ same volume (S10) ─ its apps not running (S6)
//!        ─ Temp member still old (D10) ─ leftover app data still not installed (M4b L7)
//!        ─ record: moving, item folder, manifest
//!        ─ rename by handle ─ arrived with the same file ID ─ held, logged
//! ```
//!
//! An item that fails a check is skipped with the reason, and the next one goes on. A record
//! that cannot be updated after a move stops the job, and reconcile settles it at once (eng
//! review A6).

pub mod fsops;
pub mod guard;
pub mod purge;
pub mod restore;
pub mod store;

use serde::Serialize;
use std::ffi::OsStr;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::core::apps::data::AppsData;
use crate::core::apps::env::Win32AppEnv;
use crate::core::apps::link::{self, AppLink};
use crate::core::apps::{inventory, AppInventory};
use crate::core::paths;
use crate::core::protect::{
    self, CanonPath, NoStopFolders, ProtectContext, Protection, Reason, StopFolders, SubtreeFacts,
};
use crate::core::rules::pattern::{is_install_root, RuleMatcher};
use crate::core::rules::{
    judge, personal_folder, Action as RuleAction, Depth, Facts, Fixed, Grade, TargetMode, Verdict,
    VerdictSource,
};
use crate::core::scan::attrs::{self, EntryKind};
use crate::core::scan::tree::{Blocked, NoTarget, NodeKind};
use crate::core::scan::{self, policy, syncroots, ScanResult, Target, GIB};
use crate::core::selection::{self, ClaimError};
use crate::core::session::ScanSession;
use fsops::{Access, FsError, Handle};
use guard::{DiskWrite, GuardError, UserFolder};
use store::{
    Action, LogEntry, Manifest, NewEntry, Outcome, ReconcileReport, Status, Store, StoreError,
};

// ----- what the job is given -----

/// Where a test stops or changes a move (swap and crash tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Point {
    /// Before the item's parent chain is opened.
    BeforeHold,
    /// The chain and the item are held; nothing checked yet.
    AfterHold,
    /// Recorded (`moving`, item folder, manifest); not moved yet.
    BeforeRename,
    /// Moved; the record still says `moving`.
    AfterRename,
    /// A purge removed one more entry of an item (the path is its item folder). `Crash` is
    /// not used here: a purge cannot stop halfway through a folder.
    Deleting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Go,
    /// Ends the job right there and cleans nothing up, as a crash or power loss would.
    Crash,
    /// The next record update fails (eng review A6); tests only.
    FailStore,
}

pub type Hook = Box<dyn Fn(Point, &Path) -> Flow + Send + Sync>;

/// What the job reads from the system; tests replace each part.
pub struct Env {
    /// The quarantine root (`policy::quarantine_root`); the user's folder is `<root>\<SID>`.
    pub root: PathBuf,
    pub db: PathBuf,
    pub rules: Option<Arc<RuleMatcher>>,
    /// A protection context built now, with sync roots detected again (S7).
    pub protect: Box<dyn Fn() -> ProtectContext + Send + Sync>,
    /// The names of the running programs (S6).
    pub processes: Box<dyn Fn() -> Result<Vec<String>, String> + Send + Sync>,
    /// Whether two volume serial numbers are the same volume (S10).
    pub same_volume: fn(u64, u64) -> bool,
    /// The installed apps read again (M4b L7). `None`: the app data could not be loaded.
    pub apps: Box<dyn Fn() -> Option<AppsNow> + Send + Sync>,
    pub hook: Option<Hook>,
}

/// The installed apps as they are now, with the data the notes were made with.
pub struct AppsNow {
    pub inventory: AppInventory,
    pub data: Arc<AppsData>,
}

/// The real inventory, waited for until `scan::APP_WAIT` from now: what has not come by then
/// is "시간 초과", which refuses the "설치 흔적 없음" rows only (M4b audit P-6).
fn apps_now() -> Option<AppsNow> {
    let data = scan::builtin_apps()?;
    let deadline = std::time::Instant::now() + scan::APP_WAIT;
    Some(AppsNow {
        inventory: inventory::spawn(Arc::new(Win32AppEnv), data.clone(), deadline).wait(),
        data,
    })
}

impl Env {
    /// The real system: the built-in rules, the system's sync roots and processes.
    pub fn system() -> Result<Env, String> {
        let root = policy::quarantine_root(paths::windows_dir().as_deref())
            .ok_or("격리함 위치를 정하지 못했습니다")?;
        let db = store::default_db_path().ok_or("기록 파일 위치를 정하지 못했습니다")?;
        Ok(Env {
            root,
            db,
            rules: Some(scan::builtin_rules().0),
            protect: Box::new(|| ProtectContext::from_system(&syncroots::detect_system())),
            processes: Box::new(running_programs),
            same_volume: |a, b| a == b,
            apps: Box::new(apps_now),
            hook: None,
        })
    }
}

/// `quarantine_selected(generation, seq, ids)`: the rows the screen showed selected in view
/// `seq` of scan `generation`. Never paths (design 6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub generation: u64,
    pub seq: u64,
    pub ids: Vec<u32>,
}

// ----- what it gives back -----

/// The whole job was refused before anything moved (gate 1-5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    Guard(GuardError),
    /// Another job or a scan runs.
    Busy(String),
    Selection(ClaimError),
    Store(StoreError),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Guard(e) => e.fmt(f),
            Refused::Busy(e) => f.write_str(e),
            Refused::Selection(e) => e.fmt(f),
            Refused::Store(e) => e.fmt(f),
        }
    }
}

/// Why one item was not moved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Skip {
    /// The row cannot be acted on (its block reason).
    Blocked {
        blocked: Blocked,
    },
    /// `check_item`: protected, a link, cloud, missing, …
    Refused {
        refusal: protect::Refusal,
    },
    /// Debug build: outside the TestZone.
    Outside {
        why: String,
    },
    /// "스캔 뒤 바뀜: <what>" (S3).
    Changed {
        what: String,
    },
    /// Not on the quarantine folder's volume (S10).
    OtherVolume,
    /// "<앱>을 먼저 종료하세요" (S6).
    AppRunning {
        app: String,
    },
    /// The process list could not be read: refused (S6, fails closed).
    AppsUnknown {
        why: String,
    },
    /// Leftover app data whose app was installed since the scan, or whose "설치 흔적 없음"
    /// could not be read again (M4b L7).
    AppCheck {
        why: String,
    },
    /// A Temp member written or created within the rule's days, seen now (D10).
    Recent,
    /// "사용 중": a sharing violation, access denied or lock (S6, eng review C2).
    InUse {
        code: String,
    },
    /// Anything else, with its code.
    Failed {
        error: String,
    },
    /// No file ID was recorded at the scan (a Temp member that could not be opened, D5).
    NoId,
    /// A name or path that is not valid Unicode cannot be recorded.
    BadName,
    Cancelled,
    /// The job stopped before this item (A6).
    Stopped,
}

impl std::fmt::Display for Skip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Skip::Blocked { blocked } => write!(f, "고를 수 없는 항목 ({blocked:?})"),
            Skip::Refused { refusal } => write!(f, "보호 확인에서 거부 ({refusal:?})"),
            Skip::Outside { why } => f.write_str(why),
            Skip::Changed { what } => write!(f, "스캔 뒤 바뀜: {what}"),
            Skip::OtherVolume => f.write_str("격리함과 다른 드라이브"),
            Skip::AppRunning { app } => write!(f, "{app}을 먼저 종료하세요"),
            Skip::AppsUnknown { why } => write!(f, "앱 실행 여부를 확인하지 못함 ({why})"),
            Skip::AppCheck { why } => write!(f, "앱 확인: {why}"),
            Skip::Recent => f.write_str("최근에 바뀜"),
            Skip::InUse { code } => write!(f, "사용 중 ({code})"),
            Skip::Failed { error } => write!(f, "옮기지 못함: {error}"),
            Skip::NoId => f.write_str("스캔 때 확인하지 못한 항목"),
            Skip::BadName => f.write_str("기록할 수 없는 이름"),
            Skip::Cancelled => f.write_str("취소됨"),
            Skip::Stopped => f.write_str("작업이 멈춰 옮기지 않음"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum ItemOutcome {
    Moved {
        entry_id: i64,
        bytes: u64,
        exclusive_bytes: Option<u64>,
    },
    Skipped {
        skip: Skip,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ItemResult {
    pub row: u32,
    pub path: PathBuf,
    pub outcome: ItemOutcome,
}

#[derive(Debug, Default)]
pub struct Report {
    pub items: Vec<ItemResult>,
    /// Rows with at least one item moved; they are "격리함으로 옮김" now.
    pub moved_rows: Vec<u32>,
    /// "비우면 예상 X": the recorded exclusive bytes of the moved items.
    pub exclusive_bytes: u64,
    /// Moved items without exclusive bytes (Temp members): their size, a maximum.
    pub unverified_bytes: u64,
    /// Why the job stopped before the end (A6: a record could not be written).
    pub stopped: Option<String>,
    /// The reconcile run after such a stop.
    pub reconciled: Option<Result<ReconcileReport, StoreError>>,
    pub cancelled: bool,
}

impl Report {
    pub fn moved(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.outcome, ItemOutcome::Moved { .. }))
            .count()
    }

    pub fn skipped(&self) -> Vec<(&Path, &Skip)> {
        self.items
            .iter()
            .filter_map(|i| match &i.outcome {
                ItemOutcome::Skipped { skip } => Some((i.path.as_path(), skip)),
                ItemOutcome::Moved { .. } => None,
            })
            .collect()
    }
}

// ----- the job -----

/// Runs a quarantine of the selected rows (design 3). `cancel` is looked at between items; a
/// rename under way finishes. `on_item` gets each item's result as it is known.
pub fn quarantine(
    session: &Arc<ScanSession>,
    env: &Env,
    req: &Request,
    cancel: &AtomicBool,
    on_item: &mut dyn FnMut(&ItemResult),
) -> Result<Report, Refused> {
    // 1. Not elevated. Nothing is written, not even the log: a database an elevated process
    //    creates would not be the user's.
    let w = guard::begin().map_err(Refused::Guard)?;
    // 2. One job, no walk, the current scan (D4: another generation is always refused).
    let _job = session.begin_job().map_err(|e| {
        log_refusal(env, None, &e);
        Refused::Busy(e)
    })?;
    // 3. Exactly the rows the screen showed selected, nothing still counted (D13).
    let claimed = if session.generation() == req.generation {
        selection::claim_for_quarantine(session, req.generation, req.seq, &req.ids)
    } else {
        Err(ClaimError::StaleGeneration)
    };
    let claimed = claimed.map_err(|e| {
        let why = format!(
            "{e} (요청 세대 {}, 현재 세대 {}, 보기 {})",
            req.generation,
            session.generation(),
            req.seq
        );
        log_refusal(env, None, &why);
        Refused::Selection(e)
    })?;
    // 4. The records and the user's quarantine folder (S4).
    let store = Store::open(&env.db).map_err(Refused::Store)?.store;
    let folder = guard::open_user_folder(&w, &env.root).map_err(|e| {
        log_refusal(env, Some(&store), &e.to_string());
        Refused::Guard(e)
    })?;
    let volume = fsops::info(folder.dir())
        .map_err(|e| {
            let e = GuardError::Folder(e.to_string());
            log_refusal(env, Some(&store), &e.to_string());
            Refused::Guard(e)
        })?
        .id
        .volume;
    // Item folders the records do not know get their rows back first, and new ids start past
    // them: the records can be lost while the app runs (audit Q-2).
    store::adopt_unlisted(&store, &folder).map_err(|e| {
        log_refusal(env, Some(&store), &e.to_string());
        Refused::Store(e)
    })?;
    // 5. Sync roots detected again, every protected place resolved again (S7).
    let ctx = (env.protect)();
    let mut plans = session
        .with_result(req.generation, |r| plans(r, &claimed))
        .ok_or(Refused::Selection(ClaimError::StaleGeneration))?;
    // 6. Leftover app data (M4b L7): the installed apps read again, once per request, and only
    //    when a row has a note, holds or lies in rows that do, or is a vendor folder.
    if plans
        .iter()
        .any(|p| !p.apps.is_empty() || p.app_path.is_some())
    {
        let now = (env.apps)();
        for p in &mut plans {
            p.app_refusal = app_refusal(&p.apps, p.app_path.as_deref(), now.as_ref());
        }
    }

    let mut job = Job {
        env,
        w: &w,
        store: &store,
        folder: &folder,
        volume,
        ctx: &ctx,
        day: store::local_day(),
        day_dir: None,
        report: Report::default(),
        reconcile: false,
    };
    for plan in &plans {
        if job.row(plan, cancel, on_item).is_err() {
            return Ok(job.report); // a crash hook (tests): nothing after it runs
        }
    }
    let Job {
        mut report,
        reconcile,
        day_dir,
        ..
    } = job;
    drop(day_dir);
    if reconcile {
        report.reconciled = Some(store::reconcile(&store, &w, &folder));
    }
    let moved: Vec<(u32, i64)> = report
        .items
        .iter()
        .filter_map(|i| match i.outcome {
            ItemOutcome::Moved { entry_id, .. } => Some((i.row, entry_id)),
            _ => None,
        })
        .collect();
    selection::quarantined(session, req.generation, &moved);
    let mut rows: Vec<u32> = moved.iter().map(|(r, _)| *r).collect();
    rows.dedup();
    report.moved_rows = rows;
    Ok(report)
}

/// Logs a refusal of the whole job when the records can be opened (gate failures).
fn log_refusal(env: &Env, store: Option<&Store>, why: &str) {
    let entry = LogEntry {
        action: Action::Refused,
        path: String::new(),
        size_bytes: None,
        outcome: Outcome::Refused,
        error: Some(why.to_string()),
        detail: Some("격리 작업 전체 거부".into()),
    };
    match store {
        Some(s) => {
            let _ = s.log(&entry);
        }
        None => {
            if let Ok(o) = Store::open(&env.db) {
                let _ = o.store.log(&entry);
            }
        }
    }
}

/// One selected row as the scan saw it, taken under the result lock.
struct RowPlan {
    id: u32,
    kind: NodeKind,
    targets: Result<Vec<Target>, NoTarget>,
    /// Grade, action and rule at scan time.
    verdict: Option<(Grade, RuleAction, Option<String>)>,
    /// A Temp virtual row: the Temp folder whose members it stands for.
    temp_folder: Option<PathBuf>,
    repo_inside: bool,
    exclusive: Option<u64>,
    scan_root: PathBuf,
    /// The app data notes on this row, on rows inside it, and on the folder it lies in (M4b).
    apps: Vec<AppNote>,
    /// The row's own folder, checked for an install location new since the scan: set for "모름"
    /// rows with a note or a vendor summary (M4b audit P-1).
    app_path: Option<PathBuf>,
    /// Why the row is refused after the installed apps were read again.
    app_refusal: Option<String>,
}

/// A row's app data note as the user saw it.
struct AppNote {
    path: PathBuf,
    name: String,
    picked: AppLink,
    place: NotePlace,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NotePlace {
    /// The selected row's own note.
    Here,
    /// A row inside the selected one.
    Inside,
    /// The folder the selected row lies in: a row left inside a noted unit (M4b audit P-2).
    Above,
}

/// Whether a scan row is "모름" by no rule: the rows M4b notes.
fn plain(n: &scan::FlatNode) -> bool {
    n.verdict
        .as_ref()
        .is_some_and(|v| v.source == VerdictSource::None)
}

/// The notes on row `n`, on the folder rows inside it and, for a "모름" row, on the folder row
/// it lies in.
fn app_notes(r: &ScanResult, n: &scan::FlatNode) -> Vec<AppNote> {
    if n.kind != NodeKind::Folder || n.path.is_empty() {
        return Vec::new();
    }
    let here = Path::new(&n.path);
    r.nodes
        .iter()
        .filter(|m| m.app_link.is_some() && m.kind == NodeKind::Folder)
        .filter_map(|m| {
            let there = Path::new(&m.path);
            let place = if m.id == n.id {
                NotePlace::Here
            } else if paths::is_within(there, here) {
                NotePlace::Inside
            } else if plain(n) && paths::is_within(here, there) {
                NotePlace::Above
            } else {
                return None;
            };
            let picked = m.app_link.clone()?;
            Some(AppNote {
                name: there
                    .file_name()
                    .map_or_else(|| m.name.clone(), |f| f.to_string_lossy().into_owned()),
                path: there.to_path_buf(),
                picked,
                place,
            })
        })
        .collect()
}

/// For the log of a moved row that had app data notes (plan "격리 직전 재검사"): the states the
/// user saw and that the check passed. States only, never app names.
fn app_detail(plan: &RowPlan) -> Option<String> {
    let mut states: Vec<&str> = Vec::new();
    for note in &plan.apps {
        let s = match note.picked {
            AppLink::Installed { .. } => "설치됨",
            AppLink::InstallDir { .. } => "설치 폴더",
            AppLink::NoTrace { .. } => "설치 흔적 없음",
            AppLink::Unknown { .. } => "판단 못함",
        };
        if !states.contains(&s) {
            states.push(s);
        }
    }
    (!states.is_empty() || plan.app_path.is_some())
        .then(|| format!("앱 데이터 재검사 통과({})", states.join("·")))
}

/// `link::recheck` for every note of a row, and an install location at, inside or around the
/// row's own folder, against the apps read now (`None`: not read).
fn app_refusal(notes: &[AppNote], own: Option<&Path>, now: Option<&AppsNow>) -> Option<String> {
    if let (Some(own), Some(a)) = (own, now) {
        let Some(canon) = CanonPath::new(own) else {
            return Some("경로를 확인하지 못함".into());
        };
        if let Some(e) = link::install_dir_at(&canon, &a.inventory) {
            return Some(format!(
                "스캔 뒤 설치된 앱의 설치 폴더로 확인됨: {}",
                e.name
            ));
        }
    }
    let gap = now.is_none_or(|a| a.inventory.core_gap().is_some());
    notes.iter().find_map(|note| {
        let why = match (now, CanonPath::new(&note.path)) {
            (Some(_), None) => Err("경로를 확인하지 못함".to_string()),
            (now, canon) => {
                let fresh = now
                    .zip(canon)
                    .and_then(|(a, c)| link::installed_now(&c, &note.name, &a.inventory, &a.data));
                link::recheck(&note.picked, fresh.as_ref(), gap)
            }
        }
        .err()?;
        Some(match note.place {
            NotePlace::Here => why,
            NotePlace::Inside => format!("안의 {}: {why}", note.name),
            NotePlace::Above => format!("{}: {why}", note.name),
        })
    })
}

/// The rules' verdict of a scan row, which S3 judges again. An AI verdict sits on a row the
/// rules left "모름", so the plan keeps that (M5 E1): the AI never changes what S3 compares,
/// and a rule that matches meanwhile is still refused.
fn rules_verdict(v: &Verdict) -> (Grade, RuleAction, Option<String>) {
    if v.source == VerdictSource::Ai {
        (Grade::Unknown, RuleAction::Quarantine, None)
    } else {
        (v.grade, v.action, v.rule_id.clone())
    }
}

fn plans(r: &ScanResult, rows: &[(u32, Option<u64>)]) -> Vec<RowPlan> {
    let scan_root = PathBuf::from(r.nodes.first().map_or("", |n| n.path.as_str()));
    rows.iter()
        .filter_map(|(id, exclusive)| {
            let n = r.nodes.get(*id as usize)?;
            Some(RowPlan {
                id: *id,
                kind: n.kind,
                targets: r.snapshot(*id),
                verdict: n.verdict.as_ref().map(rules_verdict),
                temp_folder: n
                    .parent_id
                    .filter(|_| n.kind == NodeKind::Virtual)
                    .and_then(|p| r.nodes.get(p as usize))
                    .map(|p| PathBuf::from(&p.path)),
                repo_inside: n.repo_inside.is_some(),
                exclusive: *exclusive,
                scan_root: scan_root.clone(),
                apps: app_notes(r, n),
                app_path: (n.kind == NodeKind::Folder
                    && plain(n)
                    && (n.app_link.is_some() || n.app_vendor.is_some()))
                .then(|| PathBuf::from(&n.path)),
                app_refusal: None,
            })
        })
        .collect()
}

/// What a Temp row's rule says, checked once per row.
struct TempRule {
    /// FILETIME: a member touched at or after this is too recent (D10).
    cutoff: u64,
    apps: Vec<String>,
}

/// The job ends here without cleanup (a crash hook in tests).
struct Crash;

enum Halt {
    Skip(Skip),
    Crash,
}

impl From<Skip> for Halt {
    fn from(s: Skip) -> Self {
        Halt::Skip(s)
    }
}

struct Moved {
    entry_id: i64,
    bytes: u64,
    exclusive: Option<u64>,
}

struct Job<'a> {
    env: &'a Env,
    w: &'a DiskWrite,
    store: &'a Store,
    folder: &'a UserFolder,
    volume: u64,
    ctx: &'a ProtectContext,
    day: String,
    day_dir: Option<Handle>,
    report: Report,
    /// A record could not be updated after a move: reconcile at the end (A6).
    reconcile: bool,
}

impl Job<'_> {
    fn row(
        &mut self,
        plan: &RowPlan,
        cancel: &AtomicBool,
        on_item: &mut dyn FnMut(&ItemResult),
    ) -> Result<(), Crash> {
        let targets = match &plan.targets {
            Ok(t) => t.clone(),
            Err(e) => {
                let blocked = match e {
                    NoTarget::Blocked(b) => b.clone(),
                    NoTarget::NoSuchRow | NoTarget::NoMembers => Blocked::NotJudged,
                };
                let skip = Skip::Blocked { blocked };
                self.finish(plan.id, PathBuf::new(), 0, Err(skip), on_item);
                return Ok(());
            }
        };
        if let Some(why) = &plan.app_refusal {
            for t in &targets {
                let out = Err(Skip::AppCheck { why: why.clone() });
                self.finish(plan.id, t.path.clone(), t.scan_bytes, out, on_item);
            }
            return Ok(());
        }
        let temp = match plan.kind {
            NodeKind::Virtual => match self.temp_rule(plan) {
                Ok(t) => Some(t),
                Err(skip) => {
                    for t in &targets {
                        let out = Err(skip.clone());
                        self.finish(plan.id, t.path.clone(), t.scan_bytes, out, on_item);
                    }
                    return Ok(());
                }
            },
            _ => None,
        };
        for t in &targets {
            let out = if cancel.load(Ordering::SeqCst) {
                self.report.cancelled = true;
                Err(Skip::Cancelled)
            } else if self.report.stopped.is_some() {
                Err(Skip::Stopped)
            } else {
                match self.item(plan, temp.as_ref(), t) {
                    Ok(m) => Ok(m),
                    Err(Halt::Skip(s)) => Err(s),
                    Err(Halt::Crash) => return Err(Crash),
                }
            };
            self.finish(plan.id, t.path.clone(), t.scan_bytes, out, on_item);
        }
        Ok(())
    }

    /// Records one item's result: the report, the log for a refusal, the callback.
    fn finish(
        &mut self,
        row: u32,
        path: PathBuf,
        scan_bytes: u64,
        out: Result<Moved, Skip>,
        on_item: &mut dyn FnMut(&ItemResult),
    ) {
        let outcome = match out {
            Ok(m) => {
                match m.exclusive {
                    Some(x) => self.report.exclusive_bytes += x,
                    None => self.report.unverified_bytes += m.bytes,
                }
                ItemOutcome::Moved {
                    entry_id: m.entry_id,
                    bytes: m.bytes,
                    exclusive_bytes: m.exclusive,
                }
            }
            Err(skip) => {
                if !matches!(skip, Skip::Cancelled | Skip::Stopped) {
                    let failed = matches!(skip, Skip::Failed { .. });
                    let logged = self.store.log(&LogEntry {
                        action: Action::Refused,
                        path: path.to_string_lossy().into_owned(),
                        size_bytes: Some(scan_bytes),
                        outcome: if failed {
                            Outcome::Failed
                        } else {
                            Outcome::Refused
                        },
                        error: Some(skip.to_string()),
                        detail: Some(format!("격리, 행 {row}")),
                    });
                    if let Err(e) = logged {
                        self.stop(e);
                    }
                }
                ItemOutcome::Skipped { skip }
            }
        };
        let r = ItemResult { row, path, outcome };
        on_item(&r);
        self.report.items.push(r);
    }

    /// The records cannot be written: no further item moves (A6).
    fn stop(&mut self, e: StoreError) {
        if self.report.stopped.is_none() {
            self.report.stopped = Some(e.to_string());
        }
        self.reconcile = true;
    }

    fn hook(&self, at: Point, path: &Path) -> Result<Flow, Halt> {
        match self.env.hook.as_ref().map_or(Flow::Go, |h| h(at, path)) {
            Flow::Crash => Err(Halt::Crash),
            other => Ok(other),
        }
    }

    /// A Temp row: its folder judged again as its virtual row was (by the rule alone), and the
    /// rule's age limit and apps.
    fn temp_rule(&self, plan: &RowPlan) -> Result<TempRule, Skip> {
        let (Some(m), Some(folder)) = (self.env.rules.as_deref(), plan.temp_folder.as_deref())
        else {
            return Err(changed("판정"));
        };
        let a = ancestry(m, &plan.scan_root, folder)?;
        let (_, git) = listing(folder)?;
        let fixed = RowFixed {
            repo_root: git && !a.above_stopped && !a.stop,
            ..Default::default()
        };
        let v = verdict_now(self.ctx, m, folder, NodeKind::Virtual, &a, &fixed);
        let rule = a
            .rule
            .map(|r| m.rule(r))
            .filter(|r| r.target_mode == TargetMode::ContentsOlderThan);
        let Some(rule) = rule.filter(|_| !a.above_stopped && same(&v, &plan.verdict)) else {
            return Err(changed("판정"));
        };
        let days = u64::from(rule.older_than_days.unwrap_or(0));
        Ok(TempRule {
            cutoff: now_filetime().saturating_sub(days * 24 * 3600 * 10_000_000),
            apps: rule.apps.clone(),
        })
    }

    fn item(&mut self, plan: &RowPlan, temp: Option<&TempRule>, t: &Target) -> Result<Moved, Halt> {
        let path = t.path.as_path();
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(Skip::BadName.into());
        };
        let Some(item_name) = name.to_str() else {
            return Err(Skip::BadName.into());
        };
        guard::check_testzone(path).map_err(|why| Skip::Outside { why })?;

        // Held from here to the end of the move: nothing above can be renamed or replaced, and
        // the item is the object the scan saw (design 3, step 9). Taken before the other
        // checks, so they all look at what will move.
        self.hook(Point::BeforeHold, path)?;
        let chain = fsops::hold_chain(parent).map_err(fs_skip)?;
        let item = fsops::open_in(chain.dir(), name, Access::Move).map_err(fs_skip)?;
        let info = fsops::info(&item).map_err(fs_skip)?;
        if info.is_reparse() {
            return Err(refused(Reason::Reparse).into());
        }
        if info.is_dir != t.snap.is_dir {
            return Err(changed("폴더·파일 종류").into());
        }
        let Some(scan_id) = t.file_id else {
            return Err(Skip::NoId.into());
        };
        if scan_id != info.id {
            return Err(changed("다른 항목(파일 ID)").into());
        }
        self.hook(Point::AfterHold, path)?;

        // The rules above the item, read again (rows; a Temp member lies below its rule).
        let rules = self.env.rules.as_deref();
        let anc = match (plan.kind, rules) {
            (NodeKind::Virtual, _) => None,
            (_, Some(m)) => Some(ancestry(m, &plan.scan_root, path)?),
            (_, None) => return Err(changed("판정").into()),
        };
        if anc.as_ref().is_some_and(|a| a.above_stopped) {
            return Err(changed("판정").into());
        }
        let stopped = t.snap.below_stop_folder || anc.as_ref().is_some_and(|a| a.stop);
        let stops: &dyn StopFolders = match rules {
            Some(m) => m,
            None => &NoStopFolders,
        };
        let sub = protect::check_item_facts(self.ctx, path, &t.snap, stops, stopped)
            .map_err(|refusal| Skip::Refused { refusal })?;
        if let (Some(a), Some(m)) = (&anc, rules) {
            let v = verdict_now(self.ctx, m, path, plan.kind, a, &RowFixed::from(&sub));
            if !same(&v, &plan.verdict) {
                return Err(changed("판정").into());
            }
        }
        if !plan.repo_inside && sub.git_inside {
            return Err(changed("안에 git 저장소가 생김").into());
        }
        if !(self.env.same_volume)(info.id.volume, self.volume) {
            return Err(Skip::OtherVolume.into());
        }
        let apps = match (&anc, rules, temp) {
            (Some(a), Some(m), _) => a.rule.map(|r| m.rule(r).apps.clone()),
            (None, _, Some(tr)) => Some(tr.apps.clone()),
            _ => None,
        }
        .unwrap_or_default();
        apps_stopped(&*self.env.processes, &apps)?;
        if let Some(tr) = temp {
            let own = fsops::touch(&item).map_err(fs_skip)?;
            if own.max(sub.latest_touch) >= tr.cutoff {
                return Err(Skip::Recent.into());
            }
        }

        // Recorded first (design 3, step 10).
        let original = fsops::final_path(&item).map_err(fs_skip)?;
        let Some(original_path) = original.to_str() else {
            return Err(Skip::BadName.into());
        };
        let bytes = if info.is_dir { sub.bytes } else { info.size };
        let exclusive = match plan.kind {
            NodeKind::Virtual => None,
            _ => plan.exclusive,
        };
        let e = NewEntry {
            original_path: original_path.to_string(),
            item_name: item_name.to_string(),
            day: self.day.clone(),
            is_dir: info.is_dir,
            size_logical: bytes,
            size_exclusive: exclusive,
            file_id: info.id.to_hex(),
            moved_at: store::now_unix(),
        };
        let entry_id = match self.store.begin_move(&e) {
            Ok(id) => id,
            Err(err) => {
                let skip = Skip::Failed {
                    error: err.to_string(),
                };
                self.stop(err);
                return Err(skip.into());
            }
        };
        if self.day_dir.is_none() {
            match self.folder.day_dir(self.w, &self.day) {
                Ok(d) => self.day_dir = Some(d),
                Err(err) => return Err(self.undo(entry_id, None, err.to_string()).into()),
            }
        }
        let day_dir = self.day_dir.as_ref().expect("just made");
        let id_name = entry_id.to_string();
        let container = match fsops::create_dir_in(self.w, day_dir, OsStr::new(&id_name), None) {
            Ok(c) => c,
            Err(err) => return Err(self.undo(entry_id, None, err.to_string()).into()),
        };
        if let Err(err) = store::write_manifest(self.w, day_dir, &Manifest::new(entry_id, &e)) {
            return Err(self.undo(entry_id, Some(container), err.to_string()).into());
        }
        self.hook(Point::BeforeRename, path)?;

        // The move: the item's own handle into the item folder, never replacing (step 11).
        if let Err(err) = fsops::rename_into(self.w, &item, &container, name) {
            let skip = fs_skip(err);
            let _ = self.undo(entry_id, Some(container), skip.to_string());
            return Err(skip.into());
        }
        let flow = self.hook(Point::AfterRename, path)?;
        if flow == Flow::FailStore {
            #[cfg(test)]
            self.store.fail_transitions.set(1);
        }

        // Arrived (step 12): the item folder holds the same object under the same name.
        let arrived = fsops::open_in(&container, name, Access::Look)
            .and_then(|h| fsops::info(&h))
            .map(|i| i.id);
        if arrived != Ok(info.id) {
            return Err(match fsops::rename_into(self.w, &item, chain.dir(), name) {
                Ok(()) => {
                    let _ = self.undo(entry_id, Some(container), "도착 확인 실패".into());
                    changed("도착 확인").into()
                }
                Err(err) => {
                    // Left `moving`: reconcile finds it wherever it is.
                    self.stop(StoreError::Unavailable(format!(
                        "옮긴 항목을 확인하지 못했고 되돌리지도 못함: {err}"
                    )));
                    Skip::Failed {
                        error: err.to_string(),
                    }
                    .into()
                }
            });
        }
        drop(container);
        drop(item);
        drop(chain);

        // Step 13. A record that cannot be updated stops the job (A6). The item moved, so it
        // is reported as moved, and reconcile makes it `held`.
        if let Err(err) =
            self.store
                .transition(entry_id, &[Status::Moving], Status::Held, None, None)
        {
            self.stop(err);
        } else if let Err(err) = self.store.log(&LogEntry {
            action: Action::Quarantine,
            path: e.original_path.clone(),
            size_bytes: Some(bytes),
            outcome: Outcome::Ok,
            error: None,
            detail: Some(match app_detail(plan) {
                Some(apps) => format!("#{entry_id}, {apps}"),
                None => format!("#{entry_id}"),
            }),
        }) {
            self.stop(err);
        }
        Ok(Moved {
            entry_id,
            bytes,
            exclusive,
        })
    }

    /// A move that did not happen: its empty item folder, manifest and record go. A record
    /// that cannot be removed stops the job (reconcile removes it).
    fn undo(&mut self, entry_id: i64, container: Option<Handle>, why: String) -> Skip {
        drop(container);
        if let Some(day_dir) = &self.day_dir {
            let _ = store::remove_container(self.w, day_dir, entry_id);
        }
        if let Err(e) = self.store.forget_move(entry_id) {
            self.stop(e);
        }
        Skip::Failed { error: why }
    }
}

fn changed(what: &str) -> Skip {
    Skip::Changed {
        what: what.to_string(),
    }
}

fn refused(r: Reason) -> Skip {
    Skip::Refused {
        refusal: protect::Refusal::Protected {
            protection: Protection::Self_(r),
        },
    }
}

fn fs_skip(e: FsError) -> Skip {
    match e {
        FsError::InUse(code) => Skip::InUse { code },
        FsError::NotFound => Skip::Refused {
            refusal: protect::Refusal::Missing,
        },
        FsError::Reparse(_) => refused(Reason::Reparse),
        FsError::NotSameDevice => Skip::OtherVolume,
        FsError::BadName(_) => Skip::BadName,
        FsError::Outside(why) => Skip::Outside { why },
        other => Skip::Failed {
            error: other.to_string(),
        },
    }
}

fn same(v: &Verdict, scan: &Option<(Grade, RuleAction, Option<String>)>) -> bool {
    scan.as_ref()
        .is_some_and(|(g, a, r)| *g == v.grade && *a == v.action && *r == v.rule_id)
}

// ----- the verdict again (design 3, step 4) -----

/// Where the rules stand at an item, from the scan root down, as the walk decided it.
#[derive(Debug, Clone, Copy, Default)]
struct Ancestry {
    /// The item's own rule.
    rule: Option<usize>,
    /// That rule stops the walk.
    stop: bool,
    /// A folder above stops the walk: the scan could not have shown the item as a row.
    above_stopped: bool,
    /// A folder above holds `.git` outside stopping rule folders.
    in_repo: bool,
    /// The nearest rule above that does not stop the walk.
    inherited: Option<usize>,
}

/// Lists each folder from the scan root to the item's parent again and follows the walk: a
/// rule is matched with the files beside it, never below an install root or a stopping rule
/// folder; a `.git` makes a repository outside stopping rule folders.
fn ancestry(m: &RuleMatcher, root: &Path, item: &Path) -> Result<Ancestry, Skip> {
    let rel = item
        .strip_prefix(root)
        .map_err(|_| changed("스캔 범위 밖"))?;
    let comps: Vec<_> = rel.components().collect();
    let mut dir = root.to_path_buf();
    // The folder being listed: its rule, whether it or a folder above stops, whether rules
    // are matched below it, whether it lies in a repository, and what it inherits.
    let (mut rule, mut stopped, mut no_rules, mut in_repo, mut inherited) =
        (None::<usize>, false, false, false, None::<usize>);
    let mut out = Ancestry::default();
    for (i, c) in comps.iter().enumerate() {
        let (files, git) = listing(&dir)?;
        let repo_here = git && !stopped;
        let no_rules_below = no_rules || is_install_root(&files);
        let child = dir.join(c);
        let child_rule = if no_rules_below {
            None
        } else {
            CanonPath::new(&child).and_then(|cp| m.best_index(&cp, &files))
        };
        let child_stop = child_rule.is_some_and(|r| m.rule(r).stop().is_some());
        let child_inherited = rule.filter(|r| m.rule(*r).stop().is_none()).or(inherited);
        let child_in_repo = in_repo || repo_here;
        if i + 1 == comps.len() {
            out = Ancestry {
                rule: child_rule,
                stop: child_stop,
                above_stopped: stopped,
                in_repo: child_in_repo,
                inherited: child_inherited,
            };
        }
        stopped = stopped || child_stop;
        no_rules = no_rules_below || stopped;
        in_repo = child_in_repo;
        rule = child_rule;
        inherited = child_inherited;
        dir = child;
    }
    Ok(out)
}

/// The names of the files in `dir` (what `when` and install roots look at, as the walk
/// collects them), and whether anything there is named `.git`.
fn listing(dir: &Path) -> Result<(Vec<String>, bool), Skip> {
    let unreadable = || changed(&format!("폴더를 읽지 못함: {}", dir.display()));
    let mut files = Vec::new();
    let mut git = false;
    for entry in fs::read_dir(paths::verbatim(dir)).map_err(|_| unreadable())? {
        let entry = entry.map_err(|_| unreadable())?;
        let meta = entry.metadata().map_err(|_| unreadable())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        git |= paths::eq_ci(&name, ".git");
        match attrs::classify(meta.file_attributes(), meta.file_type().is_symlink()) {
            EntryKind::File | EntryKind::CloudOnly => files.push(name),
            EntryKind::Dir | EntryKind::Link => {}
        }
    }
    Ok((files, git))
}

/// What pins a folder, from its subtree.
#[derive(Debug, Clone, Copy, Default)]
struct RowFixed {
    repo_root: bool,
    contains_repo: bool,
    mail_bytes: u64,
}

impl From<&SubtreeFacts> for RowFixed {
    fn from(s: &SubtreeFacts) -> Self {
        RowFixed {
            repo_root: s.repo_root,
            contains_repo: s.contains_repo,
            mail_bytes: s.mail_bytes,
        }
    }
}

/// The verdict the scan's tidy step would give `path` now (`scan::tree::tidy`, step 1). The
/// item passed `check_item`, so the walk would have lifted nothing from below it.
fn verdict_now(
    ctx: &ProtectContext,
    m: &RuleMatcher,
    path: &Path,
    kind: NodeKind,
    a: &Ancestry,
    f: &RowFixed,
) -> Verdict {
    let canon = CanonPath::new(path);
    let personal = canon.as_ref().and_then(|c| personal_folder(ctx, c));
    // A file node carries no rule and no repository facts from the walk.
    let folder = kind != NodeKind::File;
    let fixed = if personal == Some(Depth::Itself) {
        Some(Fixed::PersonalFolder)
    } else if folder && f.repo_root {
        Some(Fixed::Repo)
    } else if folder && f.contains_repo {
        Some(Fixed::ContainsRepo)
    } else if folder && f.mail_bytes >= GIB {
        Some(Fixed::LargeFiles)
    } else {
        None
    };
    let in_repo = folder && a.in_repo;
    let inside_fixed = if personal == Some(Depth::Inside) {
        Some(Fixed::PersonalFolder)
    } else if in_repo {
        Some(Fixed::Repo)
    } else {
        None
    };
    let facts = Facts {
        path: canon.as_ref(),
        protection: ctx.path_protections(path),
        rule: a.rule.filter(|_| folder).map(|r| m.rule(r)),
        inherited: a.inherited.map(|r| m.rule(r)),
        // A Temp row is judged by the rule alone (tidy's virtual verdict).
        fixed: fixed.filter(|x| {
            kind != NodeKind::Virtual || !matches!(x, Fixed::LargeFiles | Fixed::ContainsRepo)
        }),
        inside_fixed,
        in_repo,
    };
    judge(ctx, &facts)
}

// ----- the time and the running programs -----

/// Now as a FILETIME (100 ns since 1601).
fn now_filetime() -> u64 {
    let since_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| (d.as_nanos() / 100) as u64);
    since_unix + 116_444_736_000_000_000
}

/// Refuses while one of `apps` runs (S6); a process list that cannot be read refuses too.
fn apps_stopped(
    processes: &dyn Fn() -> Result<Vec<String>, String>,
    apps: &[String],
) -> Result<(), Skip> {
    if apps.is_empty() {
        return Ok(());
    }
    let running = processes().map_err(|why| Skip::AppsUnknown { why })?;
    match apps
        .iter()
        .find(|a| running.iter().any(|r| paths::eq_ci(r, a)))
    {
        Some(app) => Err(Skip::AppRunning { app: app.clone() }),
        None => Ok(()),
    }
}

/// The exe names of the running processes (a Toolhelp snapshot).
pub fn running_programs() -> Result<Vec<String>, String> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let snap =
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(|e| e.message())?;
    let name = |e: &PROCESSENTRY32W| {
        let len = e
            .szExeFile
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(e.szExeFile.len());
        String::from_utf16_lossy(&e.szExeFile[..len])
    };
    let mut e = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut out = Vec::new();
    let mut step = unsafe { Process32FirstW(snap, &mut e) };
    let result = loop {
        match step {
            Ok(()) => out.push(name(&e)),
            Err(err) if err.code() == ERROR_NO_MORE_FILES.to_hresult() => break Ok(out),
            Err(err) => break Err(err.message()),
        }
        step = unsafe { Process32NextW(snap, &mut e) };
    };
    unsafe {
        let _ = CloseHandle(snap);
    }
    result
}

// ----- the quarantine screen and start-up (T7) -----

/// Held this long, an item may be emptied: the screen says so when the app opens (7-day
/// notice). Nothing is deleted on its own.
pub const OLD_AFTER_SECS: i64 = 7 * 24 * 60 * 60;

/// One line of the quarantine screen. The path is shown, never sent back: commands take the id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntryView {
    pub id: i64,
    pub original_path: String,
    pub item_name: String,
    pub is_dir: bool,
    pub size_logical: u64,
    pub size_exclusive: Option<u64>,
    pub moved_at: i64,
    pub status: Status,
    pub remaining_bytes: Option<u64>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Overview {
    /// Why nothing can be done (run as administrator, the records, the quarantine folder):
    /// the screen shows it above the table.
    pub blocked: Option<String>,
    /// Everything not restored or deleted, newest first.
    pub entries: Vec<EntryView>,
    pub receipts: Vec<store::Receipt>,
    /// "격리함: X (아직 공간 차지 중)": held items whole, partial ones by what is left.
    pub taking_bytes: u64,
    /// Held for 7 days or more.
    pub old_count: usize,
    pub old_bytes: u64,
}

/// What the quarantine screen and the selection bar show. An elevated run reads nothing, as
/// it changes nothing (a database it created would not be the user's). When no job runs and
/// the user's quarantine folder exists, item folders without a row get theirs back first, so
/// records lost while the app runs do not hide what is held (audit Q-2).
pub fn overview(session: &Arc<ScanSession>, env: &Env) -> Overview {
    let blocked = |why: String| Overview {
        blocked: Some(why),
        ..Overview::default()
    };
    let w = match guard::begin() {
        Ok(w) => w,
        Err(e) => return blocked(e.to_string()),
    };
    let store = match Store::open(&env.db) {
        Ok(o) => o.store,
        Err(e) => return blocked(e.to_string()),
    };
    let folder_exists = guard::user_sid().is_ok_and(|sid| env.root.join(sid).exists());
    if folder_exists {
        if let Ok(_job) = session.begin_job() {
            if let Ok(folder) = guard::open_user_folder(&w, &env.root) {
                // A failure leaves the list as the records have it; the log notes it.
                let _ = store::adopt_unlisted(&store, &folder);
            }
        }
    }
    let (entries, receipts) = match (store.entries(), store.receipts()) {
        (Ok(e), Ok(r)) => (e, r),
        (Err(e), _) | (_, Err(e)) => return blocked(e.to_string()),
    };
    summarize(entries, receipts, store::now_unix())
}

fn summarize(entries: Vec<store::Entry>, receipts: Vec<store::Receipt>, now: i64) -> Overview {
    let mut o = Overview {
        receipts,
        ..Overview::default()
    };
    for e in entries {
        match e.status {
            Status::Restored | Status::Deleted => continue,
            Status::Held => {
                o.taking_bytes += e.item.size_logical;
                if now - e.item.moved_at >= OLD_AFTER_SECS {
                    o.old_count += 1;
                    o.old_bytes += e.item.size_logical;
                }
            }
            // Unknown what is left: counted at its size, as the screen's row shows it.
            Status::Partial => o.taking_bytes += e.remaining_bytes.unwrap_or(e.item.size_logical),
            _ => {}
        }
        o.entries.push(EntryView {
            id: e.id,
            original_path: e.item.original_path,
            item_name: e.item.item_name,
            is_dir: e.item.is_dir,
            size_logical: e.item.size_logical,
            size_exclusive: e.item.size_exclusive,
            moved_at: e.item.moved_at,
            status: e.status,
            remaining_bytes: e.remaining_bytes,
            note: e.note,
        });
    }
    o.entries
        .sort_by(|a, b| b.moved_at.cmp(&a.moved_at).then(b.id.cmp(&a.id)));
    o
}

/// At start-up: settles the records against the quarantine folder (design 2), under the job
/// flag. Nothing happens when elevated, or when neither the records nor the user's folder
/// exist yet (nothing is created for a user who never quarantined anything).
pub fn startup(session: &Arc<ScanSession>, env: &Env) -> Result<Option<ReconcileReport>, String> {
    let Ok(w) = guard::begin() else {
        return Ok(None);
    };
    let folder_exists = guard::user_sid().is_ok_and(|sid| env.root.join(sid).exists());
    if !env.db.exists() && !folder_exists {
        return Ok(None);
    }
    let _job = session.begin_job()?;
    let store = Store::open(&env.db).map_err(|e| e.to_string())?.store;
    let folder = guard::open_user_folder(&w, &env.root).map_err(|e| e.to_string())?;
    store::reconcile(&store, &w, &folder)
        .map(Some)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "quarantine_tests.rs"]
mod tests;
