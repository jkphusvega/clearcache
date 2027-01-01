//! App-wide scan state (eng review D4, D17).
//!
//! - One walk at a time: a second `start_scan` is refused only while a walk runs. After the
//!   walk, background work (M2 accounting, selection jobs) does not hold the slot; a new scan
//!   cancels all of it and starts.
//! - Each scan gets a new generation. Results, accounting updates, events and selection jobs
//!   carry it, and anything from an older generation is dropped here and on the screen.
//! - Background jobs register a cancel token under their generation; a new scan or the cancel
//!   button cancels every token of the current generation.
//! - One quarantine, restore or purge job at a time (M4 eng review D6). While it runs a new
//!   scan and every selection change are refused ("격리 작업 중입니다"): the job works from this
//!   scan's `targets`, and the table and selection must stay as they were when it started.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::accounting::AccountingUpdate;
use super::events::{EventBody, EventSink, ScanEvent};
use super::scan::progress::Progress;
use super::scan::ScanResult;
use super::selection::Selection;

/// A job's cancel flag. Cheap to clone; every clone sees the same flag. It is a `Progress`
/// so accounting can run under it directly.
#[derive(Clone)]
pub struct CancelToken(Arc<Progress>);

impl Default for CancelToken {
    fn default() -> Self {
        CancelToken(Progress::new())
    }
}

impl CancelToken {
    pub fn cancel(&self) {
        self.0.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.is_cancelled()
    }

    pub fn progress(&self) -> &Progress {
        &self.0
    }

    /// Whether both are the same flag.
    pub fn same(&self, other: &CancelToken) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The current scan's background state.
struct Current {
    generation: u64,
    /// The walk's and M2 accounting's progress and cancel flag.
    progress: Arc<Progress>,
    jobs: Vec<CancelToken>,
    /// AI runs (M5): a new scan stops them, [계산 취소] does not (audit M5 P-6).
    ai_jobs: Vec<CancelToken>,
    sink: Option<Arc<dyn EventSink>>,
}

impl Current {
    fn cancel_all(&self) {
        self.progress.cancel();
        for j in &self.jobs {
            j.cancel();
        }
    }
}

#[derive(Default)]
pub struct ScanSession {
    walking: AtomicBool,
    /// A quarantine, restore or purge job runs (D6).
    job: AtomicBool,
    generation: AtomicU64,
    current: Mutex<Option<Current>>,
    pub(crate) result: Mutex<Option<ScanResult>>,
    /// The current scan's selection and job queue (M3b, `selection.rs`). Lock order: this,
    /// then `current` or `result`; never the other way round.
    pub(crate) selection: Mutex<Option<Selection>>,
    /// The AI preview and run (M5, `ai::job`). Lock order: this, then `current`.
    pub(crate) ai: Mutex<crate::core::ai::job::AiState>,
}

/// Held while the walk runs; the next scan may start once it drops. Background work after the
/// walk keeps only `generation` and `progress`.
pub struct WalkGuard {
    session: Arc<ScanSession>,
    pub generation: u64,
    pub progress: Arc<Progress>,
}

impl Drop for WalkGuard {
    fn drop(&mut self) {
        self.session.walking.store(false, Ordering::SeqCst);
    }
}

/// Held while a quarantine, restore or purge job runs (D6).
pub struct JobGuard {
    session: Arc<ScanSession>,
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        self.session.job.store(false, Ordering::SeqCst);
    }
}

pub const JOB_RUNNING: &str = "격리 작업 중입니다";

impl ScanSession {
    /// Starts a new scan: refused while a walk or a quarantine job runs (D17, D6); otherwise
    /// cancels everything the previous scan still has running, clears its result and opens a
    /// new generation.
    pub fn try_begin(
        self: &Arc<Self>,
        sink: Option<Arc<dyn EventSink>>,
    ) -> Result<WalkGuard, String> {
        if self.walking.swap(true, Ordering::SeqCst) {
            return Err("이미 스캔 중입니다".into());
        }
        // Set first, then looked at the other's flag (both `SeqCst`): a scan and a job that
        // start together cannot both go ahead.
        if self.job.load(Ordering::SeqCst) {
            self.walking.store(false, Ordering::SeqCst);
            return Err(JOB_RUNNING.into());
        }
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let progress = Progress::new();
        {
            let mut cur = self.current.lock().unwrap();
            if let Some(old) = cur.take() {
                old.cancel_all();
                for j in &old.ai_jobs {
                    j.cancel();
                }
            }
            *cur = Some(Current {
                generation,
                progress: progress.clone(),
                jobs: Vec::new(),
                ai_jobs: Vec::new(),
                sink,
            });
        }
        *self.result.lock().unwrap() = None;
        // D4: a new scan starts with nothing selected, queued or marked "자동".
        *self.selection.lock().unwrap() = None;
        Ok(WalkGuard {
            session: self.clone(),
            generation,
            progress,
        })
    }

    pub fn is_walking(&self) -> bool {
        self.walking.load(Ordering::SeqCst)
    }

    /// Starts a quarantine, restore or purge job: refused while a walk or another job runs.
    /// The flag is set under the selection lock, so a selection change either finished before
    /// or sees it and is refused (`selection::Refusal::JobRunning`).
    pub fn begin_job(self: &Arc<Self>) -> Result<JobGuard, String> {
        let _sel = self.selection.lock().unwrap();
        if self.job.swap(true, Ordering::SeqCst) {
            return Err(JOB_RUNNING.into());
        }
        if self.walking.load(Ordering::SeqCst) {
            self.job.store(false, Ordering::SeqCst);
            return Err("스캔 중입니다".into());
        }
        Ok(JobGuard {
            session: self.clone(),
        })
    }

    pub fn job_running(&self) -> bool {
        self.job.load(Ordering::SeqCst)
    }

    /// The generation of the latest scan (0 before the first).
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn is_current(&self, generation: u64) -> bool {
        self.current
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|c| c.generation == generation)
    }

    /// The cancel button: stops the walk or, after it, every background job of this scan.
    pub fn cancel(&self) {
        if let Some(c) = self.current.lock().unwrap().as_ref() {
            c.cancel_all();
        }
    }

    /// A cancel token for a background job of `generation`; `None` if that scan is no longer
    /// current, so a job is never started for a stale result.
    pub fn register_job(&self, generation: u64) -> Option<CancelToken> {
        let mut cur = self.current.lock().unwrap();
        let c = cur.as_mut().filter(|c| c.generation == generation)?;
        c.jobs.retain(|j| !j.is_cancelled());
        let token = CancelToken::default();
        c.jobs.push(token.clone());
        Some(token)
    }

    /// A cancel token for an AI run of `generation` (M5): cancelled by the next scan, not by
    /// the cancel button (`cancel`), which stops the walk and accounting only.
    pub fn register_ai_job(&self, generation: u64) -> Option<CancelToken> {
        let mut cur = self.current.lock().unwrap();
        let c = cur.as_mut().filter(|c| c.generation == generation)?;
        c.ai_jobs.retain(|j| !j.is_cancelled());
        let token = CancelToken::default();
        c.ai_jobs.push(token.clone());
        Some(token)
    }

    /// Sends an event on the current scan's channel; an event of an older generation is
    /// dropped.
    pub fn emit(&self, generation: u64, body: EventBody) {
        let sink = {
            let cur = self.current.lock().unwrap();
            match cur.as_ref() {
                Some(c) if c.generation == generation => c.sink.clone(),
                _ => None,
            }
        };
        if let Some(s) = sink {
            s.send(ScanEvent { generation, body });
        }
    }

    /// Stores the walk's result under its generation; `false` (and nothing stored) if a newer
    /// scan has started meanwhile.
    pub fn set_result(&self, generation: u64, mut r: ScanResult) -> bool {
        if !self.is_current(generation) {
            return false;
        }
        r.summary.generation = generation;
        *self.result.lock().unwrap() = Some(r);
        true
    }

    pub fn result(&self) -> Option<ScanResult> {
        self.result.lock().unwrap().clone()
    }

    /// The result only if it is still that scan's.
    pub fn result_of(&self, generation: u64) -> Option<ScanResult> {
        self.result
            .lock()
            .unwrap()
            .as_ref()
            .filter(|r| r.summary.generation == generation)
            .cloned()
    }

    /// Applies an accounting update of `generation`; one from an older scan is dropped.
    pub fn apply(self: &Arc<Self>, generation: u64, u: &AccountingUpdate) -> bool {
        let applied = match self.result.lock().unwrap().as_mut() {
            Some(r) if r.summary.generation == generation => {
                r.apply(u);
                true
            }
            _ => false,
        };
        // A row waiting for M2's result is selected (or fails) now; the result lock is
        // released first (lock order).
        if applied {
            super::selection::on_m2_update(self, generation, u);
        }
        applied
    }

    pub fn finish_accounting(self: &Arc<Self>, generation: u64, completed: bool, ms: u64) -> bool {
        let applied = match self.result.lock().unwrap().as_mut() {
            Some(r) if r.summary.generation == generation => {
                r.finish_accounting(completed, ms);
                true
            }
            _ => false,
        };
        if applied && !completed {
            super::selection::on_m2_cancelled(self, generation);
        }
        applied
    }

    /// Reads one node of the current result under the lock, without cloning the result.
    pub fn with_node<T>(
        &self,
        generation: u64,
        id: u32,
        f: impl FnOnce(&super::scan::FlatNode) -> T,
    ) -> Option<T> {
        let r = self.result.lock().unwrap();
        r.as_ref()
            .filter(|r| r.summary.generation == generation)
            .and_then(|r| r.nodes.get(id as usize))
            .map(f)
    }

    /// Runs `f` on the current result if it is `generation`'s.
    pub fn with_result<T>(&self, generation: u64, f: impl FnOnce(&ScanResult) -> T) -> Option<T> {
        let r = self.result.lock().unwrap();
        r.as_ref()
            .filter(|r| r.summary.generation == generation)
            .map(f)
    }
}
