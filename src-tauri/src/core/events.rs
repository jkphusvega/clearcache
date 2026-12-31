//! Events sent to the screen during and after a scan. Every event carries the scan generation
//! it belongs to (eng review D4): the screen drops one whose generation is not the result it
//! holds, so a late event from an earlier scan never lands on a newer result.

use serde::Serialize;

use super::accounting::AccountingUpdate;
use super::ai::job::AiDone;
use super::ai::VerdictUpdate;
use super::scan::progress::ScanProgress;
use super::scan::tree::CategoryTotal;
use super::selection::SelectionView;

#[derive(Debug, Clone, Serialize)]
pub struct ScanEvent {
    pub generation: u64,
    #[serde(flatten)]
    pub body: EventBody,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EventBody {
    Progress(ScanProgress),
    Accounting(AccountingUpdate),
    AccountingDone {
        completed: bool,
        accounting_ms: u64,
    },
    /// The whole selection after every change: rows, queue positions, groups, total (T11).
    Selection(SelectionView),
    /// Rows the AI judged, and the strip's totals after them (M5 D10, E3, E10).
    Verdicts {
        updates: Vec<VerdictUpdate>,
        categories: Vec<CategoryTotal>,
        /// Rows [AI로 판정] would still send.
        ai_candidates: u32,
    },
    /// One more AI batch is in (D12): "AI 판정 중 (done/total)".
    AiProgress {
        done: usize,
        total: usize,
    },
    /// The AI run ended: how it went, and why it stopped if it did.
    AiDone(AiDone),
}

/// Where events go: the Tauri channel of the scan that started them. Kept by the session so
/// later commands (selection, M3b T11) can report queue positions on the same channel.
pub trait EventSink: Send + Sync {
    /// A failed send (the window is gone) must not stop the work that produced the event.
    fn send(&self, event: ScanEvent);
}
