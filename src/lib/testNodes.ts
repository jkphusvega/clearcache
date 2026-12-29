// Test helpers: nodes and results shaped like the Rust output, with only what a test cares
// about filled in. Not used by the app.

import type { FlatNode, ScanResult, ScanSummary, Verdict } from "../types";

export function makeNode(over: Partial<FlatNode> & Pick<FlatNode, "id">): FlatNode {
  const bytes = over.tree_bytes ?? over.logical_bytes ?? 0;
  return {
    parent_id: over.id === 0 ? null : 0,
    path: `C:\\root\\n${over.id}`,
    name: `n${over.id}`,
    logical_bytes: bytes,
    files: 1,
    exclusive_bytes: null,
    shared_bytes: null,
    unverified_files: 0,
    unverified_bytes: 0,
    vanished_roots: 0,
    accounting_failure: null,
    accounting: "none",
    partial: false,
    skipped_descendants: 0,
    top_exts: [],
    last_modified: null,
    tag: null,
    is_file: false,
    is_link: false,
    in_sync_root: false,
    read_only_volume: false,
    kind: "folder",
    tree_bytes: bytes,
    in_tree: true,
    rule_id: null,
    group_id: null,
    verdict: null,
    category: null,
    blocked: { kind: "not_judged" },
    item_count: null,
    repo_inside: null,
    ...over,
  };
}

export function makeVerdict(over: Partial<Verdict> = {}): Verdict {
  return {
    grade: "unknown",
    action: "quarantine",
    reason: "규칙이 판단하지 못한 폴더입니다.",
    source: "none",
    rule_id: null,
    protection: null,
    protections: { self: [], contains: [] },
    ...over,
  };
}

export function makeSummary(over: Partial<ScanSummary> = {}): ScanSummary {
  return {
    generation: 1,
    target_id: "user_home",
    target_kind: "user_home",
    root_display: "C:\\Users\\me",
    total_logical_bytes: 0,
    files: 0,
    elapsed_ms: 0,
    accounting_ms: null,
    file_id_ms: 0,
    accounting_status: "not_needed",
    skipped_count: 0,
    cloud_only_files: 0,
    drive_used_bytes: null,
    unaccounted_bytes: null,
    sync_root_detection: { sources: [], roots: [], partial_failure: false, all_failed: false },
    categories: [],
    rules_failed: null,
    protection_unresolved: [],
    threshold_bytes: 1 << 30,
    ...over,
  };
}

export function makeResult(nodes: FlatNode[], over: Partial<ScanResult> = {}): ScanResult {
  return { summary: makeSummary(), nodes, groups: [], skipped: [], ...over };
}
