//! Events sent to the screen during and after a scan. Every event carries the scan generation
//! it belongs to (eng review D4): the screen drops one whose generation is not the result it
//! holds, so a late event from an earlier scan never lands on a newer result.

use serde::Serialize;

use super::accounting::AccountingUpdate;
use super::scan::progress::ScanProgress;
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
}

/// Where events go: the Tauri channel of the scan that started them. Kept by the session so
/// later commands (selection, M3b T11) can report queue positions on the same channel.
pub trait EventSink: Send + Sync {
    /// A failed send (the window is gone) must not stop the work that produced the event.
    fn send(&self, event: ScanEvent);
}
