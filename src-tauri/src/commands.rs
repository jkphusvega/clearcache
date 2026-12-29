//! Tauri commands. They only call `core`; the UI sends target ids, never paths.

use std::sync::Arc;
use std::time::Instant;
use tauri::ipc::Channel;
use tauri::State;

use crate::core::accounting::Win32Opener;
use crate::core::events::{EventBody, EventSink, ScanEvent};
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
        let Some((result, plan)) = walked else {
            return Err("cancelled".to_string());
        };
        // With the roots the walk found by their markers (M4 T0).
        let sync = result.summary.sync_root_detection.clone();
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

/// [미리 고른 것 해제] (3B).
#[tauri::command]
pub fn clear_auto_selection(
    generation: u64,
    session: State<'_, Arc<ScanSession>>,
) -> Result<SelectionView, Refusal> {
    selection::clear_auto(session.inner(), generation)
}

#[tauri::command]
pub fn get_selection(session: State<'_, Arc<ScanSession>>) -> Option<ShownSelection> {
    selection::shown(session.inner())
}

#[tauri::command]
pub fn get_scan_result(session: State<'_, Arc<ScanSession>>) -> Option<ScanResult> {
    session.result()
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
}
