// Applies accounting events to a scan result. Events can arrive before `get_scan_result`
// returns, so the UI buffers them and replays them here; applying one twice is harmless.
// An event of another scan generation is dropped (eng review D4): a late update from an
// earlier scan must never land on a newer result.

import type { AccountingState, ScanEvent, ScanResult } from "../types";

export type ResultEvent = Exclude<
  ScanEvent,
  { kind: "progress" } | { kind: "selection" } | { kind: "ai_progress" } | { kind: "ai_done" }
>;

export function applyEvent(result: ScanResult, e: ResultEvent): ScanResult {
  if (e.generation !== result.summary.generation) return result;
  if (e.kind === "verdicts") {
    // AI verdicts (M5): the rows' new verdict and column, and the strip after them.
    const nodes = result.nodes.slice();
    for (const u of e.updates) {
      const n = nodes[u.id];
      if (n) nodes[u.id] = { ...n, verdict: u.verdict, category: u.category, ai: u.ai };
    }
    return { ...result, nodes, summary: { ...result.summary, categories: e.categories, ai_candidates: e.ai_candidates } };
  }
  if (e.kind === "accounting") {
    const nodes = result.nodes.slice();
    const n = nodes[e.node_id];
    if (!n) return result;
    nodes[e.node_id] = e.failure
      ? { ...n, accounting: "failed", accounting_failure: e.failure }
      : {
          ...n,
          exclusive_bytes: e.exclusive_bytes,
          shared_bytes: e.shared_bytes,
          unverified_files: e.unverified_files,
          unverified_bytes: e.unverified_bytes,
          vanished_roots: e.vanished_roots,
          accounting_failure: null,
          logical_bytes: e.logical_bytes,
          accounting: "done",
        };
    return { ...result, nodes };
  }
  const leftover: AccountingState = e.completed ? "done" : "cancelled";
  return {
    ...result,
    summary: {
      ...result.summary,
      accounting_ms: e.accounting_ms,
      accounting_status: e.completed ? "complete" : "cancelled",
    },
    nodes: result.nodes.map((n) => (n.accounting === "pending" ? { ...n, accounting: leftover } : n)),
  };
}
