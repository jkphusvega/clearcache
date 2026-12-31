//! M5 AI classifier (`docs/plans/m5-ai.md`).
//!
//! Folders the rules do not know get a name, a grade and a one-line reason from Gemini, but
//! only when the user presses the button and agrees to the request shown in the preview (U1,
//! D8). An AI verdict is never checked by default and always asks before it is selected
//! (SPEC 3, D10).
//!
//! ```text
//! scan end ─ candidates ─ cache ─ cached verdicts applied (nothing sent)
//! [AI로 판정] ─ preview (request body, seq) ─ [보내기] ─ batches of 20 ─ checked replies ─ apply
//! ```

pub mod cache;
pub mod client;
pub mod key;
pub mod request;
pub mod response;

use crate::core::rules::{Action, Grade, VerdictSource};
use crate::core::scan::tree::NodeKind;
use crate::core::scan::GIB;
use crate::core::scan::{FlatNode, ScanResult};

/// Only folders of this size or more go to the AI (SPEC 3: "1GB 이상 폴더만").
pub const MIN_BYTES: u64 = GIB;

/// Whether the AI may judge this row (D6): a folder of 1 GiB or more that no safety rule or
/// rule judged, that nothing blocks, and that is not an app data candidate (M4b: the AI may
/// not raise those above "모름", so asking would be pointless).
pub fn candidate(n: &FlatNode) -> bool {
    let unjudged = n.verdict.as_ref().is_some_and(|v| {
        v.source == VerdictSource::None
            && v.grade == Grade::Unknown
            && v.action == Action::Quarantine
            && v.protections.is_empty()
    });
    unjudged
        && n.kind == NodeKind::Folder
        && !n.is_file
        && !n.is_link
        && !n.path.is_empty()
        && n.blocked.is_none()
        && !n.in_sync_root
        && !n.read_only_volume
        && n.tree_bytes >= MIN_BYTES
        && n.app_link.is_none()
        && n.app_vendor.is_none()
}

/// The ids of the rows the AI may judge, in the table's order.
pub fn candidates(r: &ScanResult) -> Vec<u32> {
    r.nodes
        .iter()
        .filter(|n| candidate(n))
        .map(|n| n.id)
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::core::apps::link::AppLink;
    use crate::core::protect::{Protection, Protections, Reason};
    use crate::core::rules::Verdict;
    use crate::core::scan::tree::Blocked;
    use crate::core::scan::AccountingState;

    /// A folder row as tidy leaves an unjudged one: "모름", quarantine, no rule.
    pub(crate) fn row(id: u32, path: &str, bytes: u64) -> FlatNode {
        FlatNode {
            id,
            parent_id: None,
            path: path.to_string(),
            name: path.rsplit('\\').next().unwrap_or(path).to_string(),
            logical_bytes: Some(bytes),
            files: Some(10),
            exclusive_bytes: None,
            shared_bytes: None,
            unverified_files: 0,
            unverified_bytes: 0,
            vanished_roots: 0,
            accounting_failure: None,
            accounting: AccountingState::None,
            partial: false,
            skipped_descendants: 0,
            top_exts: Vec::new(),
            last_modified: Some(1_700_000_000),
            tag: None,
            is_file: false,
            is_link: false,
            in_sync_root: false,
            read_only_volume: false,
            kind: NodeKind::Folder,
            tree_bytes: bytes,
            in_tree: true,
            rule_id: None,
            group_id: None,
            verdict: Some(Verdict {
                grade: Grade::Unknown,
                action: Action::Quarantine,
                reason: "규칙에 없는 폴더입니다. 직접 확인한 뒤 고르세요.".into(),
                source: VerdictSource::None,
                rule_id: None,
                protection: None,
                protections: Protections::default(),
            }),
            category: None,
            blocked: None,
            item_count: None,
            repo_inside: None,
            app_link: None,
            app_vendor: None,
            top_dirs: Vec::new(),
        }
    }

    #[test]
    fn m5_candidate_is_an_unjudged_big_free_folder() {
        assert!(candidate(&row(1, r"C:\Users\u\big", GIB)));
    }

    #[test]
    fn m5_candidate_rejects_each_condition() {
        let base = || row(1, r"C:\Users\u\big", GIB);
        let cases: Vec<(&str, FlatNode)> = vec![
            ("under 1 GiB", row(1, r"C:\Users\u\big", GIB - 1)),
            ("rule verdict", {
                let mut n = base();
                let v = n.verdict.as_mut().unwrap();
                v.source = VerdictSource::Rule;
                v.rule_id = Some("npm-cache".into());
                n
            }),
            ("safety verdict", {
                let mut n = base();
                let v = n.verdict.as_mut().unwrap();
                v.source = VerdictSource::Safety;
                v.grade = Grade::UserData;
                n
            }),
            ("already AI", {
                let mut n = base();
                n.verdict.as_mut().unwrap().source = VerdictSource::Ai;
                n
            }),
            ("not quarantine", {
                let mut n = base();
                n.verdict.as_mut().unwrap().action = Action::ExplainOnly;
                n
            }),
            ("no verdict", {
                let mut n = base();
                n.verdict = None;
                n
            }),
            ("protected below", {
                let mut n = base();
                let mut p = Protections::default();
                p.add(Protection::Contains(Reason::SyncRoot));
                n.verdict.as_mut().unwrap().protections = p;
                n
            }),
            ("blocked", {
                let mut n = base();
                n.blocked = Some(Blocked::SyncDetectionFailed);
                n
            }),
            ("view-only drive", {
                let mut n = base();
                n.read_only_volume = true;
                n
            }),
            ("sync root", {
                let mut n = base();
                n.in_sync_root = true;
                n
            }),
            ("link", {
                let mut n = base();
                n.is_link = true;
                n
            }),
            ("file", {
                let mut n = base();
                n.is_file = true;
                n.kind = NodeKind::File;
                n
            }),
            ("rest row", {
                let mut n = base();
                n.kind = NodeKind::Rest;
                n.path = String::new();
                n
            }),
            ("virtual row", {
                let mut n = base();
                n.kind = NodeKind::Virtual;
                n
            }),
            ("app data note", {
                let mut n = base();
                n.app_link = Some(AppLink::Unknown { why: "test".into() });
                n
            }),
        ];
        for (what, n) in cases {
            assert!(!candidate(&n), "{what} must not go to the AI");
        }
    }
}
