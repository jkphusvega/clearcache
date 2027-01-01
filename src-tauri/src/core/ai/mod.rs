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
pub mod job;
pub mod key;
pub mod request;
pub mod response;

use serde::Serialize;

use self::response::Answer;
use crate::core::rules::{Action, Category, Grade, Verdict, VerdictSource};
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

/// The ids of the rows the AI may judge, in the table's order. A row inside an app data
/// candidate is that app's data too, and a row holding one would carry it off with it (and
/// send its name among the subfolders), so both stay "모름" (M4b; audit M5 P-1).
pub fn candidates(r: &ScanResult) -> Vec<u32> {
    let near = near_app(r);
    r.nodes
        .iter()
        .filter(|n| candidate(n) && !near[n.id as usize])
        .map(|n| n.id)
        .collect()
}

/// For each row: a folder above or below it carries an app data note. Parents come before
/// their rows in the list (tidy's order), so one pass down marks "below" and one pass up marks
/// "holds".
fn near_app(r: &ScanResult) -> Vec<bool> {
    let noted = |n: &FlatNode| n.app_link.is_some() || n.app_vendor.is_some();
    let mut below = vec![false; r.nodes.len()];
    for n in &r.nodes {
        if let Some(p) = n.parent_id.and_then(|p| r.nodes.get(p as usize)) {
            below[n.id as usize] = below[p.id as usize] || noted(p);
        }
    }
    let mut holds = vec![false; r.nodes.len()];
    for n in r.nodes.iter().rev() {
        if let Some(p) = n.parent_id {
            if holds[n.id as usize] || noted(n) {
                holds[p as usize] = true;
            }
        }
    }
    below.iter().zip(&holds).map(|(b, h)| *b || *h).collect()
}

/// What the AI said about a row besides its verdict, for the screen (D10).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AiNote {
    pub name: String,
    pub restore_hint: String,
    pub confidence: f64,
    /// Whole days since the verdict was made, when it came from the cache ("AI(기록, N일 전)").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_days: Option<i64>,
}

/// A row's new verdict, sent to the screen (`EventBody::Verdicts`).
#[derive(Debug, Clone, Serialize)]
pub struct VerdictUpdate {
    pub id: u32,
    pub verdict: Verdict,
    pub category: Option<Category>,
    pub ai: AiNote,
}

/// The reason line: "<이름>: <근거>".
pub fn reason_line(a: &Answer) -> String {
    match (a.name.is_empty(), a.reason.is_empty()) {
        (true, true) => "AI가 근거를 주지 않았습니다.".into(),
        (true, false) => a.reason.clone(),
        (false, true) => a.name.clone(),
        (false, false) => format!("{}: {}", a.name, a.reason),
    }
}

/// Puts answers on their rows (D10): source "ai", the AI's grade, still "격리". Only a row
/// that is still a candidate takes one (E4: not judged otherwise, not moved, not blocked);
/// a stand-in answer (`answered` false) changes nothing. An end row's bytes move to its new
/// column in the strip (E3); a row with rows below is not summed in any column.
pub fn apply(r: &mut ScanResult, answers: &[(u32, Answer, Option<i64>)]) -> Vec<VerdictUpdate> {
    let near = near_app(r);
    let mut has_child = vec![false; r.nodes.len()];
    for n in &r.nodes {
        if let Some(p) = n.parent_id {
            has_child[p as usize] = true;
        }
    }
    let mut updates = Vec::new();
    for (id, a, cached_days) in answers {
        let i = *id as usize;
        let Some(n) = r.nodes.get_mut(i) else {
            continue;
        };
        if !a.answered || !candidate(n) || near[i] {
            continue;
        }
        let verdict = Verdict {
            grade: a.grade,
            action: Action::Quarantine,
            reason: reason_line(a),
            source: VerdictSource::Ai,
            rule_id: None,
            protection: None,
            protections: Default::default(),
        };
        let category = verdict.category();
        if !has_child[i] && n.category != Some(category) {
            let totals = &mut r.summary.categories;
            if let Some(t) = n
                .category
                .and_then(|c| totals.iter_mut().find(|t| t.category == c))
            {
                t.bytes = t.bytes.saturating_sub(n.tree_bytes);
            }
            if let Some(t) = totals.iter_mut().find(|t| t.category == category) {
                t.bytes += n.tree_bytes;
            }
        }
        let note = AiNote {
            name: a.name.clone(),
            restore_hint: a.restore_hint.clone(),
            confidence: a.confidence,
            cached_days: *cached_days,
        };
        n.verdict = Some(verdict.clone());
        n.category = Some(category);
        n.ai = Some(note.clone());
        updates.push(VerdictUpdate {
            id: *id,
            verdict,
            category: Some(category),
            ai: note,
        });
    }
    updates
}

/// At scan end: the candidates the cache still knows get their old verdict, nothing sent
/// (D11). Returns how many.
pub fn apply_cached(r: &mut ScanResult, c: &cache::Cache, now: i64) -> usize {
    let answers: Vec<(u32, Answer, Option<i64>)> = candidates(r)
        .into_iter()
        .filter_map(|id| {
            let n = &r.nodes[id as usize];
            let hit = c.get(
                &cache::key(&n.path),
                request::MODEL,
                &cache::Seen::of(n),
                now,
            )?;
            Some((id, hit.answer, Some(hit.days)))
        })
        .collect();
    apply(r, &answers).len()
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
            ai: None,
            task: None,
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
