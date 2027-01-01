//! Tauri commands. They only call `core`; the UI sends target ids, never paths (the
//! signature table test below holds every command to that).

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::ipc::Channel;
use tauri::State;

use crate::core::accounting::Win32Opener;
use crate::core::ai::cache::Cache;
use crate::core::ai::client::UreqTransport;
use crate::core::ai::job::{self, AiPreview};
use crate::core::ai::key::{self, CredStore, KeyStore, SystemClipboard};
use crate::core::ai::request::{self, MODEL};
use crate::core::ai::{self as ai};
use crate::core::apps::search;
use crate::core::events::{EventBody, EventSink, ScanEvent};
use crate::core::paths;
use crate::core::quarantine::purge::{self, PurgeReport};
use crate::core::quarantine::restore::{self, DialogPicker, How, RestoreError, Restored};
use crate::core::quarantine::{self, Env, ItemResult, Overview, Request};
use crate::core::scan::progress::{ProgressSink, Reporter, ScanProgress};
use crate::core::scan::{
    self, syncroots, PhaseStatus, ScanConfig, ScanResult, ScanSummary, DEFAULT_THRESHOLD,
};
use crate::core::selection::{self, Refusal, SelectionView, ShownSelection, StartOptions};
use crate::core::session::ScanSession;
use crate::core::targets::{self, ScanTarget};

/// The scan's Tauri channel, as the session's event sink.
struct ChannelSink(Channel<ScanEvent>);

impl EventSink for ChannelSink {
    fn send(&self, event: ScanEvent) {
        // The window may be gone; a failed send must not stop the work.
        let _ = self.0.send(event);
    }
}

/// Progress of one scan generation, sent through the session (dropped once a newer scan
/// has started).
struct GenerationProgress {
    session: Arc<ScanSession>,
    generation: u64,
}

impl ProgressSink for GenerationProgress {
    fn emit(&self, p: ScanProgress) {
        self.session.emit(self.generation, EventBody::Progress(p));
    }
}

#[tauri::command]
pub fn list_scan_targets() -> Vec<ScanTarget> {
    targets::list_scan_targets()
}

/// Runs the walk, returns its summary, and continues accounting in the background (D13).
/// The full tree is fetched with `get_scan_result`. Refused only while a walk runs; work left
/// from the previous scan is cancelled (D17).
#[tauri::command]
pub async fn start_scan(
    target_id: String,
    on_event: Channel<ScanEvent>,
    session: State<'_, Arc<ScanSession>>,
) -> Result<ScanSummary, String> {
    // Re-query the target list; unknown ids are refused before anything is cancelled.
    let target = targets::resolve_current(&target_id)?;
    let session = session.inner().clone();
    let guard = session.try_begin(Some(Arc::new(ChannelSink(on_event))))?;
    run_scan(session, guard, target).await
}

async fn run_scan(
    session: Arc<ScanSession>,
    guard: crate::core::session::WalkGuard,
    target: ScanTarget,
) -> Result<ScanSummary, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let generation = guard.generation;
        let progress = guard.progress.clone();
        let sink: Arc<dyn ProgressSink> = Arc::new(GenerationProgress {
            session: session.clone(),
            generation,
        });
        let cfg = ScanConfig::for_target(&target, DEFAULT_THRESHOLD);
        let sync = syncroots::detect_system();

        let walked = {
            let _reporter = Reporter::start(progress.clone(), sink.clone());
            scan::walk_phase(&cfg, &sync, &progress)
        };
        let Some((mut result, plan)) = walked else {
            return Err("cancelled".to_string());
        };
        // With the roots the walk found by their markers (M4 T0).
        let sync = result.summary.sync_root_detection.clone();
        // Verdicts the AI made before for these folders, nothing sent (M5 D11). Only when the
        // cache file exists: a user who never ran the AI gets no file.
        if let Some(p) = ai::cache::default_path().filter(|p| p.exists()) {
            let now = quarantine::store::now_unix();
            if !ai::candidates(&result).is_empty() {
                if let Some(c) = Cache::open(&p, now) {
                    let n = ai::apply_cached(&mut result, &c, now);
                    if n > 0 {
                        scan::append_log_line(&job::cached_line(n, now.max(0) as u64));
                    }
                }
            }
        }
        let mut summary = result.summary.clone();
        summary.generation = generation;
        let needs_accounting = summary.accounting_status == PhaseStatus::Running;
        if !session.set_result(generation, result) {
            return Err("cancelled".to_string());
        }
        // The walk is over: the next scan may start, and it cancels what follows (D17).
        drop(guard);
        // Check the "안전" rows and start their accounting queue (3B, D5).
        selection::start(
            &session,
            generation,
            StartOptions {
                opener: Arc::new(Win32Opener),
                sync: sync.clone(),
                max_depth: cfg.max_depth,
                auto_check: true,
                paused: false,
            },
        );
        if !needs_accounting {
            if let Some(r) = session.result_of(generation) {
                scan::append_scan_log(&r.summary);
            }
            return Ok(summary);
        }

        std::thread::spawn(move || {
            let started = Instant::now();
            let completed = {
                let _reporter = Reporter::start(progress.clone(), sink);
                scan::accounting_phase(&plan, &Win32Opener, &sync, &progress, &mut |u| {
                    if session.apply(generation, &u) {
                        session.emit(generation, EventBody::Accounting(u));
                    }
                })
            };
            let ms = started.elapsed().as_millis() as u64;
            if session.finish_accounting(generation, completed, ms) {
                if let Some(r) = session.result_of(generation) {
                    scan::append_scan_log(&r.summary);
                }
                session.emit(
                    generation,
                    EventBody::AccountingDone {
                        completed,
                        accounting_ms: ms,
                    },
                );
            }
        });
        Ok(summary)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn cancel_scan(session: State<'_, Arc<ScanSession>>) {
    session.cancel();
}

/// A checkbox press on a row; refused for another scan's generation (D4), and when the screen
/// showed the row in another state than it is now (`checked`, audit M-2).
#[tauri::command]
pub fn toggle_select(
    id: u32,
    generation: u64,
    checked: bool,
    session: State<'_, Arc<ScanSession>>,
) -> Result<SelectionView, Refusal> {
    selection::press_row(session.inner(), generation, id, checked)
}

#[tauri::command]
pub fn toggle_group(
    group_id: u32,
    generation: u64,
    session: State<'_, Arc<ScanSession>>,
) -> Result<SelectionView, Refusal> {
    selection::toggle_group(session.inner(), generation, group_id)
}

/// [선택 모두 해제].
#[tauri::command]
pub fn clear_selection(
    generation: u64,
    session: State<'_, Arc<ScanSession>>,
) -> Result<SelectionView, Refusal> {
    selection::clear_all(session.inner(), generation)
}

/// [미리 고른 것 해제] (3B).
#[tauri::command]
pub fn clear_auto_selection(
    generation: u64,
    session: State<'_, Arc<ScanSession>>,
) -> Result<SelectionView, Refusal> {
    selection::clear_auto(session.inner(), generation)
}

/// "구글에서 검색" on a "판단 못함" or "설치 흔적 없음" row: Rust takes the name from the scan
/// result and builds the address itself, so the screen cannot send text or a path out.
#[tauri::command]
pub fn search_folder_name(
    id: u32,
    generation: u64,
    session: State<'_, Arc<ScanSession>>,
) -> Result<(), String> {
    let name = session
        .with_node(generation, id, |n| {
            search::offered(n.app_link.as_ref()).then(|| n.name.clone())
        })
        .flatten()
        .ok_or("검색할 수 없는 행입니다")?;
    search::open(&search::url(&name))
}

/// The Windows Settings pages a cleanup card can open (M6). The screen names a page, never an
/// address: each page maps to one fixed `ms-settings:` URI here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsPage {
    /// 저장소 센스 (Storage Sense).
    Storage,
    /// 정리 권장 사항 (Cleanup recommendations).
    StorageRecommendations,
    /// 설치된 앱.
    AppsFeatures,
}

impl SettingsPage {
    pub fn uri(self) -> &'static str {
        match self {
            SettingsPage::Storage => "ms-settings:storagesense",
            SettingsPage::StorageRecommendations => "ms-settings:storagerecommendations",
            SettingsPage::AppsFeatures => "ms-settings:appsfeatures",
        }
    }
}

/// [설정 열기] on a cleanup card. ClearCache only opens the page; the owner does the cleanup.
#[tauri::command]
pub fn open_settings(page: SettingsPage) -> Result<(), String> {
    search::open(page.uri()).map_err(|_| "설정을 열지 못했습니다".to_string())
}

/// The settings panel's AI line (M5): whether a key is stored and which model judges. The key
/// itself never leaves Rust.
#[derive(Debug, Clone, Serialize)]
pub struct AiStatus {
    pub has_key: bool,
    pub model: &'static str,
    /// Credential Manager could not be read.
    pub key_unreadable: bool,
}

#[tauri::command]
pub fn ai_status() -> AiStatus {
    let r = CredStore.read();
    AiStatus {
        has_key: matches!(r, Ok(Some(_))),
        model: MODEL,
        key_unreadable: r.is_err(),
    }
}

/// [클립보드의 키 저장] (M5 U2): Rust reads the clipboard itself, checks the key with Google,
/// stores it in Credential Manager and empties the clipboard if it still holds the key. Returns
/// whether the clipboard was emptied.
#[tauri::command]
pub async fn save_api_key_from_clipboard() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(|| {
        key::save_from_clipboard(&SystemClipboard, &CredStore, &UreqTransport::default())
            .map(|s| s.clipboard_cleared)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn delete_api_key() -> Result<(), String> {
    CredStore.delete()
}

/// [AI로 판정] (M5 D8): what would be sent for this scan, under a new number. Nothing leaves
/// the device here.
#[tauri::command]
pub fn ai_preview(
    generation: u64,
    session: State<'_, Arc<ScanSession>>,
) -> Result<AiPreview, String> {
    let user = request::user_name(paths::lookup("USERPROFILE").as_deref());
    job::preview(session.inner(), generation, user.as_deref())
}

/// [보내기] on preview `seq`: sends exactly that preview, batch by batch, in the background;
/// the answers come as `Verdicts` events and the end as `AiDone`.
#[tauri::command]
pub fn run_ai(
    generation: u64,
    seq: u64,
    session: State<'_, Arc<ScanSession>>,
) -> Result<(), String> {
    let key = match CredStore.read() {
        Ok(Some(k)) => k,
        Ok(None) => return Err("설정에서 API 키를 저장하세요.".into()),
        Err(_) => return Err("저장된 API 키를 읽지 못했습니다. 설정에서 다시 저장하세요.".into()),
    };
    let claim = job::claim(session.inner(), generation, seq)?;
    std::thread::spawn(move || {
        let token = claim.token();
        let wait = move |d: Duration| {
            let until = Instant::now() + d;
            while Instant::now() < until {
                if token.is_cancelled() {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            !token.is_cancelled()
        };
        let now = quarantine::store::now_unix();
        let cache = ai::cache::default_path().and_then(|p| Cache::open(&p, now));
        let done = job::run(
            claim,
            &UreqTransport::default(),
            &key,
            cache.as_ref(),
            &wait,
            now,
        );
        scan::append_log_line(&job::log_line(&done, now.max(0) as u64));
    });
    Ok(())
}

/// [취소] of the AI run.
#[tauri::command]
pub fn cancel_ai(session: State<'_, Arc<ScanSession>>) {
    job::cancel(session.inner());
}

#[tauri::command]
pub fn get_selection(session: State<'_, Arc<ScanSession>>) -> Option<ShownSelection> {
    selection::shown(session.inner())
}

#[tauri::command]
pub fn get_scan_result(session: State<'_, Arc<ScanSession>>) -> Option<ScanResult> {
    session.result().map(|mut r| {
        r.summary.ai_candidates = ai::candidates(&r).len() as u32;
        r
    })
}

// ----- M4: quarantine, restore, purge -----

/// The quarantine job's cancel flag ([중지]: the next item does not start) and the job numbers
/// its events carry. One job runs at a time (`ScanSession::begin_job`).
#[derive(Default)]
pub struct Jobs {
    cancel: AtomicBool,
    next: AtomicU64,
}

/// Sent on the channel of the command that started the job.
#[derive(Debug, Clone, Serialize)]
pub struct JobEvent {
    pub job: u64,
    #[serde(flatten)]
    pub body: JobBody,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobBody {
    /// One more item of a quarantine job is done (moved or skipped).
    Item { done: usize, result: ItemResult },
    /// A purge going on; at most every `PURGE_EVERY`, and when the next item starts.
    Purge(purge::Progress),
}

const PURGE_EVERY: Duration = Duration::from_millis(100);

/// The end of a quarantine job: the result groups (moved, skipped with reasons).
#[derive(Debug, Clone, Serialize)]
pub struct QuarantineSummary {
    pub job: u64,
    pub generation: u64,
    pub items: Vec<ItemResult>,
    pub moved_rows: Vec<u32>,
    pub exclusive_bytes: u64,
    pub unverified_bytes: u64,
    pub stopped: Option<String>,
    pub cancelled: bool,
}

fn env() -> Result<Env, String> {
    Env::system()
}

/// Moves the rows the screen showed selected in view `seq` of scan `generation` (design 3);
/// a refusal of the whole job comes back as its reason.
#[tauri::command]
pub async fn quarantine_selected(
    generation: u64,
    seq: u64,
    ids: Vec<u32>,
    on_event: Channel<JobEvent>,
    session: State<'_, Arc<ScanSession>>,
    jobs: State<'_, Arc<Jobs>>,
) -> Result<QuarantineSummary, String> {
    let session = session.inner().clone();
    let jobs = jobs.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let env = env()?;
        let job = jobs.next.fetch_add(1, Ordering::SeqCst) + 1;
        jobs.cancel.store(false, Ordering::SeqCst);
        let req = Request {
            generation,
            seq,
            ids,
        };
        let mut done = 0;
        let report = quarantine::quarantine(&session, &env, &req, &jobs.cancel, &mut |r| {
            done += 1;
            let _ = on_event.send(JobEvent {
                job,
                body: JobBody::Item {
                    done,
                    result: r.clone(),
                },
            });
        })
        .map_err(|e| e.to_string())?;
        Ok(QuarantineSummary {
            job,
            generation,
            items: report.items,
            moved_rows: report.moved_rows,
            exclusive_bytes: report.exclusive_bytes,
            unverified_bytes: report.unverified_bytes,
            stopped: report.stopped,
            cancelled: report.cancelled,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// [중지] of the quarantine job: the item being moved finishes, the next does not start.
#[tauri::command]
pub fn cancel_quarantine(jobs: State<'_, Arc<Jobs>>) {
    jobs.cancel.store(true, Ordering::SeqCst);
}

/// The quarantine screen: entries, receipts, the space they take, the 7-day notice, and why
/// nothing can be done when that is so (run as administrator).
#[tauri::command]
pub async fn list_quarantine(session: State<'_, Arc<ScanSession>>) -> Result<Overview, String> {
    let session = session.inner().clone();
    tauri::async_runtime::spawn_blocking(move || env().map(|e| quarantine::overview(&session, &e)))
        .await
        .map_err(|e| e.to_string())?
}

/// Restores entry `entry_id` (design 4). `pick_location` opens the Windows folder dialog in
/// front of the app window (Q2); "기존 것 유지하고 격리본 완전 삭제" is `purge_items`.
#[tauri::command]
pub async fn restore_item(
    entry_id: i64,
    how: How,
    window: tauri::Window,
    session: State<'_, Arc<ScanSession>>,
) -> Result<Restored, RestoreError> {
    let session = session.inner().clone();
    let owner = window.hwnd().ok().map(|h| h.0 as isize);
    tauri::async_runtime::spawn_blocking(move || {
        let env = env().map_err(|why| RestoreError::Refused { why })?;
        restore::restore(&session, &env, entry_id, how, &DialogPicker { owner })
    })
    .await
    .map_err(|e| RestoreError::Failed {
        error: e.to_string(),
    })?
}

/// Deletes entries for good (design 5), after the screen's confirmation modal.
#[tauri::command]
pub async fn purge_items(
    entry_ids: Vec<i64>,
    on_event: Channel<JobEvent>,
    session: State<'_, Arc<ScanSession>>,
    jobs: State<'_, Arc<Jobs>>,
) -> Result<PurgeReport, String> {
    let session = session.inner().clone();
    let jobs = jobs.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let env = env()?;
        let job = jobs.next.fetch_add(1, Ordering::SeqCst) + 1;
        let mut throttle = Throttle::default();
        purge::purge(&session, &env, &entry_ids, &mut |p| {
            if throttle.due(p.entry_id, Instant::now()) {
                let _ = on_event.send(JobEvent {
                    job,
                    body: JobBody::Purge(p),
                });
            }
        })
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Purge progress comes per deleted file; the screen gets it at most every `PURGE_EVERY`, and
/// at once when the next item starts.
#[derive(Default)]
struct Throttle {
    last: Option<(i64, Instant)>,
}

impl Throttle {
    fn due(&mut self, entry_id: i64, now: Instant) -> bool {
        let due = match self.last {
            Some((id, at)) => id != entry_id || now.duration_since(at) >= PURGE_EVERY,
            None => true,
        };
        if due {
            self.last = Some((entry_id, now));
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::accounting::AccountingUpdate;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recorder(Mutex<Vec<ScanEvent>>);

    impl EventSink for Recorder {
        fn send(&self, event: ScanEvent) {
            self.0.lock().unwrap().push(event);
        }
    }

    fn update(node_id: u32) -> AccountingUpdate {
        AccountingUpdate {
            node_id,
            exclusive_bytes: 2,
            shared_bytes: 3,
            unverified_files: 0,
            unverified_bytes: 0,
            logical_bytes: 5,
            vanished_roots: 0,
            failure: None,
        }
    }

    /// D17: a second scan is refused while the walk runs; after the walk it starts and
    /// cancels what the first scan still has running (M2 accounting, selection jobs).
    #[test]
    fn commands_second_scan_is_refused_while_walking_and_cancels_after() {
        let session = Arc::new(ScanSession::default());
        let first = session.try_begin(None).expect("first scan starts");
        assert!(session.is_walking());
        assert!(session.try_begin(None).is_err());
        let accounting = first.progress.clone();
        let job = session
            .register_job(first.generation)
            .expect("job of the current scan");
        drop(first); // walk over, accounting and the job continue
        assert!(!session.is_walking());
        assert!(!accounting.is_cancelled() && !job.is_cancelled());
        let second = session
            .try_begin(None)
            .expect("allowed once the walk is over");
        assert!(
            accounting.is_cancelled(),
            "M2 accounting of the old scan is cancelled"
        );
        assert!(
            job.is_cancelled(),
            "selection jobs of the old scan are cancelled"
        );
        assert_eq!(second.generation, 2);
    }

    #[test]
    fn commands_cancel_reaches_running_scan_and_jobs() {
        let session = Arc::new(ScanSession::default());
        let guard = session.try_begin(None).unwrap();
        let job = session.register_job(guard.generation).unwrap();
        session.cancel();
        assert!(guard.progress.is_cancelled());
        assert!(job.is_cancelled());
    }

    /// D4: whatever an older scan produces after a newer one started is dropped: its result,
    /// its accounting updates, its events, and new jobs for it.
    #[test]
    fn commands_stale_generation_is_dropped() {
        let session = Arc::new(ScanSession::default());
        let rec = Arc::new(Recorder::default());
        let g1 = session.try_begin(Some(rec.clone())).unwrap();
        let gen1 = g1.generation;
        drop(g1);
        let g2 = session.try_begin(Some(rec.clone())).unwrap();
        let gen2 = g2.generation;
        assert_eq!((gen1, gen2), (1, 2));

        let fx = crate::core::testzone::fixture();
        crate::core::testzone::write_file(&fx.path().join("a.bin"), 10);
        let t = targets::user_home_target(fx.path().to_path_buf());
        let mut cfg = ScanConfig::for_target(&t, DEFAULT_THRESHOLD);
        cfg.rules = None;
        cfg.protect = None;
        let progress = scan::progress::Progress::new();
        let (r, _) = scan::walk_phase(
            &cfg,
            &syncroots::SyncRootDetection::with_roots(Vec::new()),
            &progress,
        )
        .unwrap();
        assert!(
            !session.set_result(gen1, r.clone()),
            "a late result of scan 1"
        );
        assert!(session.set_result(gen2, r));
        assert_eq!(session.result().unwrap().summary.generation, gen2);
        assert!(!session.apply(gen1, &update(0)));
        assert!(session.apply(gen2, &update(0)));
        assert!(!session.finish_accounting(gen1, true, 1));
        assert!(session.register_job(gen1).is_none());
        assert!(session.result_of(gen1).is_none());

        session.emit(gen1, EventBody::Accounting(update(0)));
        session.emit(gen2, EventBody::Accounting(update(0)));
        let sent = rec.0.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].generation, gen2);
        drop(g2);
    }

    #[test]
    fn commands_event_json_is_tagged_with_generation() {
        let e = ScanEvent {
            generation: 7,
            body: EventBody::AccountingDone {
                completed: true,
                accounting_ms: 3,
            },
        };
        let v = serde_json::to_value(e).unwrap();
        assert_eq!(v["kind"], "accounting_done");
        assert_eq!(v["generation"], 7);
        let v = serde_json::to_value(ScanEvent {
            generation: 2,
            body: EventBody::Accounting(update(1)),
        })
        .unwrap();
        assert_eq!(
            (
                v["kind"].as_str(),
                v["node_id"].as_u64(),
                v["generation"].as_u64()
            ),
            (Some("accounting"), Some(1), Some(2))
        );
    }

    // ----- M4 (T7) -----

    /// Every command and the arguments the screen sends; `State`, `Channel` and `Window` are
    /// filled in by Tauri. No argument is a path (SPEC: no command takes a path from the
    /// screen): quarantine takes rows of a scan view, restore and purge take record ids.
    /// `start_scan`'s `target_id` is looked up in the current target list.
    const SIGNATURES: &[(&str, &[&str])] = &[
        ("list_scan_targets", &[]),
        ("start_scan", &["target_id: String"]),
        ("cancel_scan", &[]),
        (
            "toggle_select",
            &["id: u32", "generation: u64", "checked: bool"],
        ),
        ("toggle_group", &["group_id: u32", "generation: u64"]),
        ("clear_selection", &["generation: u64"]),
        ("clear_auto_selection", &["generation: u64"]),
        ("search_folder_name", &["id: u32", "generation: u64"]),
        ("open_settings", &["page: SettingsPage"]),
        ("ai_status", &[]),
        ("save_api_key_from_clipboard", &[]),
        ("delete_api_key", &[]),
        ("ai_preview", &["generation: u64"]),
        ("run_ai", &["generation: u64", "seq: u64"]),
        ("cancel_ai", &[]),
        ("get_selection", &[]),
        ("get_scan_result", &[]),
        (
            "quarantine_selected",
            &["generation: u64", "seq: u64", "ids: Vec<u32>"],
        ),
        ("cancel_quarantine", &[]),
        ("list_quarantine", &[]),
        ("restore_item", &["entry_id: i64", "how: How"]),
        ("purge_items", &["entry_ids: Vec<i64>"]),
    ];

    /// Splits at the top-level commas of an argument list (not inside `<>` or `()`).
    fn top_level(args: &str) -> Vec<String> {
        let (mut out, mut cur, mut depth) = (Vec::new(), String::new(), 0i32);
        for c in args.chars() {
            match c {
                '<' | '(' => depth += 1,
                '>' | ')' => depth -= 1,
                ',' if depth == 0 => {
                    out.push(std::mem::take(&mut cur));
                    continue;
                }
                _ => {}
            }
            cur.push(c);
        }
        out.push(cur);
        out.into_iter()
            .map(|a| a.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|a| !a.is_empty())
            .collect()
    }

    /// The `#[tauri::command]` functions of this file, with the arguments the screen sends.
    fn commands_in(src: &str) -> Vec<(String, Vec<String>)> {
        let code = src.split("#[cfg(test)]").next().unwrap();
        code.split("#[tauri::command]")
            .skip(1)
            .map(|part| {
                let sig = part.split_once("fn ").unwrap().1;
                let (name, rest) = sig.split_once('(').unwrap();
                let mut depth = 1;
                let end = rest
                    .char_indices()
                    .find(|(_, c)| {
                        match c {
                            '(' | '<' => depth += 1,
                            ')' | '>' => depth -= 1,
                            _ => {}
                        }
                        depth == 0
                    })
                    .unwrap()
                    .0;
                let args = top_level(&rest[..end])
                    .into_iter()
                    .filter(|a| {
                        let ty = a.split_once(": ").map_or("", |x| x.1);
                        !(ty.starts_with("State<")
                            || ty.starts_with("Channel<")
                            || ty == "tauri::Window")
                    })
                    .collect();
                (name.trim().to_string(), args)
            })
            .collect()
    }

    #[test]
    fn m6_settings_pages_map_to_fixed_addresses() {
        let page = |s: &str| serde_json::from_str::<SettingsPage>(s).unwrap();
        assert_eq!(page("\"storage\"").uri(), "ms-settings:storagesense");
        assert_eq!(
            page("\"storage_recommendations\"").uri(),
            "ms-settings:storagerecommendations"
        );
        assert_eq!(page("\"apps_features\"").uri(), "ms-settings:appsfeatures");
        // Anything else the screen might send is refused before a page opens.
        for bad in [
            "\"ms-settings:storagesense\"",
            "\"windowsupdate\"",
            "\"\"",
            "3",
        ] {
            assert!(serde_json::from_str::<SettingsPage>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn t7_command_signature_table() {
        let found = commands_in(include_str!("commands.rs"));
        let want: Vec<(String, Vec<String>)> = SIGNATURES
            .iter()
            .map(|(n, a)| (n.to_string(), a.iter().map(|s| s.to_string()).collect()))
            .collect();
        assert_eq!(found, want);
        for (name, args) in &found {
            for a in args {
                let ty = a.split_once(": ").unwrap().1;
                assert!(!ty.contains("Path") && !ty.contains("str"), "{name}: {a}");
                assert!(
                    !ty.contains("String") || (name == "start_scan" && a == "target_id: String"),
                    "{name}: {a}"
                );
            }
        }
        // Every command is registered, and nothing else.
        let lib = include_str!("lib.rs");
        let list = lib
            .split_once("generate_handler![")
            .unwrap()
            .1
            .split_once(']')
            .unwrap()
            .0;
        let mut registered: Vec<String> = top_level(list)
            .into_iter()
            .map(|c| c.trim_start_matches("commands::").to_string())
            .collect();
        let mut names: Vec<String> = found.into_iter().map(|(n, _)| n).collect();
        registered.sort();
        names.sort();
        assert_eq!(registered, names);
    }

    /// M4 design 6: the app asks for no administrator rights.
    #[test]
    fn t7_app_manifest_runs_as_invoker() {
        let m = include_str!("../windows-app-manifest.xml");
        assert!(m.contains(r#"level="asInvoker""#));
        assert!(!m.contains("requireAdministrator") && !m.contains("highestAvailable"));
        assert!(
            m.contains("Microsoft.Windows.Common-Controls"),
            "kept from Tauri's default"
        );
    }

    #[test]
    fn t7_purge_progress_is_thinned_out() {
        let t0 = Instant::now();
        let mut t = Throttle::default();
        assert!(t.due(1, t0), "the first");
        assert!(!t.due(1, t0 + Duration::from_millis(50)));
        assert!(t.due(1, t0 + PURGE_EVERY), "after the interval");
        assert!(t.due(2, t0 + PURGE_EVERY), "the next item at once");
    }

    #[test]
    fn t7_job_event_json() {
        let v = serde_json::to_value(JobEvent {
            job: 3,
            body: JobBody::Purge(purge::Progress {
                entry_id: 9,
                deleted: 40,
                items_left: 1,
            }),
        })
        .unwrap();
        assert_eq!(
            (v["kind"].as_str(), v["job"].as_u64(), v["deleted"].as_u64()),
            (Some("purge"), Some(3), Some(40))
        );
        let how: How = serde_json::from_str(r#""pick_location""#).unwrap();
        assert_eq!(how, How::PickLocation);
    }
}
