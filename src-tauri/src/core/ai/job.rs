//! The AI run inside a scan session (plan D8, D12, E4, E5, E13). One preview at a time: a
//! new one replaces the old, and [보내기] sends only the preview its number names, exactly as
//! shown. Answers land only on rows still waiting for one; a new scan cancels the run.
//!
//! Lock order: `ScanSession::ai`, then the session's `current` (`register_ai_job`). The result
//! lock is never taken while `ai` is held.

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

use super::cache::{self, Cache};
use super::client::{self, Batch, Run, Stop, Transport};
use super::request::{self, AiItem, BATCH, MODEL};
use super::response::Answer;
use super::{apply, candidates};
use crate::core::events::EventBody;
use crate::core::session::{CancelToken, ScanSession, JOB_RUNNING};

pub const STALE: &str = "스캔 결과가 바뀌었습니다. 다시 스캔하세요.";
pub const PREVIEW_CHANGED: &str = "미리보기가 바뀌었습니다. [AI로 판정]을 다시 누르세요.";
pub const RUNNING: &str = "AI 판정이 이미 진행 중입니다.";
pub const NOTHING: &str = "AI에 보낼 폴더가 없습니다.";

/// The session's AI state.
#[derive(Default)]
pub struct AiState {
    next_seq: u64,
    preview: Option<Prepared>,
    /// The running AI job: its scan and cancel flag. A run of an older scan was cancelled by
    /// the new scan and can no longer land, so it does not hold up the new scan's run (audit
    /// M5 P-5).
    running: Option<(u64, CancelToken)>,
}

impl AiState {
    fn running_for(&self, generation: u64) -> bool {
        self.running.as_ref().is_some_and(|(g, _)| *g == generation)
    }
}

struct Prepared {
    generation: u64,
    seq: u64,
    rows: Vec<Row>,
    items: Vec<AiItem>,
}

/// A row sent, with what the cache keeps for it.
#[derive(Debug, Clone)]
struct Row {
    id: u32,
    key: String,
    seen: cache::Seen,
}

/// What the preview window shows: exactly the items [보내기] sends (D8).
#[derive(Debug, Clone, Serialize)]
pub struct AiPreview {
    pub seq: u64,
    pub model: &'static str,
    pub items: Vec<AiItem>,
    pub batches: usize,
}

/// [AI로 판정]: builds what would be sent for `generation`'s candidates and keeps it under a
/// new number. Refused while a run goes on (its rows are still candidates).
pub fn preview(
    session: &ScanSession,
    generation: u64,
    user: Option<&str>,
) -> Result<AiPreview, String> {
    if session.ai.lock().unwrap().running_for(generation) {
        return Err(RUNNING.into());
    }
    let (rows, items): (Vec<Row>, Vec<AiItem>) = session
        .with_result(generation, |r| {
            candidates(r)
                .into_iter()
                .enumerate()
                .map(|(k, id)| {
                    let n = &r.nodes[id as usize];
                    let row = Row {
                        id,
                        key: cache::key(&n.path),
                        seen: cache::Seen::of(n),
                    };
                    (row, request::item(format!("f{}", k + 1), n, user))
                })
                .unzip()
        })
        .ok_or_else(|| STALE.to_string())?;
    if items.is_empty() {
        return Err(NOTHING.into());
    }
    let mut ai = session.ai.lock().unwrap();
    if ai.running_for(generation) {
        return Err(RUNNING.into());
    }
    ai.next_seq += 1;
    let seq = ai.next_seq;
    ai.preview = Some(Prepared {
        generation,
        seq,
        rows,
        items: items.clone(),
    });
    Ok(AiPreview {
        seq,
        model: MODEL,
        batches: items.len().div_ceil(BATCH),
        items,
    })
}

/// A preview taken for sending; the session counts the run as going on until it drops.
pub struct Claim {
    session: Arc<ScanSession>,
    generation: u64,
    rows: Vec<Row>,
    items: Vec<AiItem>,
    token: CancelToken,
}

impl Claim {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn token(&self) -> CancelToken {
        self.token.clone()
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut ai = self.session.ai.lock().unwrap();
        // A newer scan's run may have started meanwhile: leave it be.
        if ai
            .running
            .as_ref()
            .is_some_and(|(_, t)| t.same(&self.token))
        {
            ai.running = None;
        }
    }
}

/// [보내기]: takes the preview numbered `seq` of `generation`, once. Refused during a
/// quarantine job (E5), during another run, and for any other preview (E13).
pub fn claim(session: &Arc<ScanSession>, generation: u64, seq: u64) -> Result<Claim, String> {
    if session.job_running() {
        return Err(JOB_RUNNING.into());
    }
    let mut ai = session.ai.lock().unwrap();
    if ai.running_for(generation) {
        return Err(RUNNING.into());
    }
    if !ai
        .preview
        .as_ref()
        .is_some_and(|p| p.generation == generation && p.seq == seq)
    {
        return Err(PREVIEW_CHANGED.into());
    }
    let token = session
        .register_ai_job(generation)
        .ok_or_else(|| STALE.to_string())?;
    let p = ai.preview.take().expect("checked");
    ai.running = Some((generation, token.clone()));
    Ok(Claim {
        session: session.clone(),
        generation,
        rows: p.rows,
        items: p.items,
        token,
    })
}

/// [취소]: the run stops once the call in flight returns; answers already in stay.
pub fn cancel(session: &ScanSession) {
    if let Some((_, t)) = &session.ai.lock().unwrap().running {
        t.cancel();
    }
}

/// How a run went (D13: counts only, no paths).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AiDone {
    /// Rows that took an AI verdict.
    pub judged: u32,
    /// Folders the reply left out (they stay "모름").
    pub missing: u32,
    /// Batches whose reply could not be read.
    pub unreadable: u32,
    /// Why the run stopped early, one fixed line; `None` when every batch went.
    pub error: Option<String>,
    #[serde(skip)]
    pub stop: Option<&'static str>,
}

/// Sends the claimed items and puts each batch's answers on the rows as they come, with an
/// event per batch, then `AiDone`. Answers are cached even if their row changed meanwhile:
/// the folder's verdict is still the AI's.
pub fn run(
    claim: Claim,
    transport: &dyn Transport,
    key: &str,
    cache: Option<&Cache>,
    wait: &dyn Fn(Duration) -> bool,
    now: i64,
) -> AiDone {
    let session = claim.session.clone();
    let generation = claim.generation;
    let token = claim.token.clone();
    let cancelled = || token.is_cancelled();
    let mut out = AiDone::default();
    let result = client::run(
        &Run {
            transport,
            key,
            cancelled: &cancelled,
            wait,
        },
        &claim.items,
        &mut |i, count, batch| {
            match batch {
                Batch::Unreadable => out.unreadable += 1,
                Batch::Answers(list) => {
                    let mut answers: Vec<(u32, Answer, Option<i64>)> = Vec::new();
                    for (rid, a) in list {
                        let Some(k) = claim.items.iter().position(|it| it.id == rid) else {
                            continue;
                        };
                        let row = &claim.rows[k];
                        if !a.answered {
                            out.missing += 1;
                            continue;
                        }
                        if let Some(c) = cache {
                            c.put(&row.key, MODEL, &a, &row.seen, now);
                        }
                        answers.push((row.id, a, None));
                    }
                    let applied = {
                        let mut r = session.result.lock().unwrap();
                        r.as_mut()
                            .filter(|r| r.summary.generation == generation)
                            .map(|r| {
                                let updates = apply(r, &answers);
                                let left = candidates(r).len() as u32;
                                (updates, r.summary.categories.clone(), left)
                            })
                    };
                    if let Some((updates, categories, ai_candidates)) = applied {
                        out.judged += updates.len() as u32;
                        if !updates.is_empty() {
                            session.emit(
                                generation,
                                EventBody::Verdicts {
                                    updates,
                                    categories,
                                    ai_candidates,
                                },
                            );
                        }
                    }
                }
            }
            session.emit(
                generation,
                EventBody::AiProgress {
                    done: i + 1,
                    total: count,
                },
            );
        },
    );
    if let Err(stop) = result {
        out.stop = Some(stop_code(&stop));
        out.error = Some(stop.message());
    }
    // The run is over before the screen hears so: the next press is not refused.
    drop(claim);
    session.emit(generation, EventBody::AiDone(out.clone()));
    out
}

fn stop_code(s: &Stop) -> &'static str {
    match s {
        Stop::Key => "key",
        Stop::Quota => "quota",
        Stop::Network => "network",
        Stop::Server => "server",
        Stop::Rejected(_) => "rejected",
        Stop::Cancelled => "cancelled",
    }
}

/// The scan log line of a run (D13): counts and the stop kind only.
pub fn log_line(d: &AiDone, ts: u64) -> String {
    format!(
        "{ts} ai judged={} missing={} unreadable={} stop={}\n",
        d.judged,
        d.missing,
        d.unreadable,
        d.stop.unwrap_or("-")
    )
}

/// The scan log line for verdicts the cache put back at scan end (D13, audit M5 P-9): a
/// count only.
pub fn cached_line(n: usize, ts: u64) -> String {
    format!("{ts} ai cached={n}\n")
}

#[cfg(test)]
#[path = "job_tests.rs"]
mod tests;
