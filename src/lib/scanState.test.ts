import { describe, expect, it } from "vitest";
import type { FlatNode, ScanResult } from "../types";
import { applyEvent } from "./scanState";
import { makeNode, makeResult } from "./testNodes";

const GEN = 3;

function result(): ScanResult {
  const n = (id: number, accounting: FlatNode["accounting"]): FlatNode =>
    makeNode({ id, parent_id: id === 0 ? null : 0, path: `p${id}`, name: `n${id}`, logical_bytes: 100, accounting });
  return makeResult([n(0, "none"), n(1, "pending"), n(2, "pending")], {
    summary: { generation: GEN, accounting_status: "running", accounting_ms: null } as ScanResult["summary"],
  });
}

const update = (node_id: number, generation = GEN) =>
  ({ generation, kind: "accounting", node_id, exclusive_bytes: 7, shared_bytes: 3, unverified_files: 1, unverified_bytes: 40, logical_bytes: 120, vanished_roots: 0, failure: null }) as const;

describe("applyEvent", () => {
  it("fills a node by id and marks it done", () => {
    const r = applyEvent(result(), update(1));
    expect(r.nodes[1]).toMatchObject({ exclusive_bytes: 7, shared_bytes: 3, unverified_files: 1, logical_bytes: 120, accounting: "done" });
    expect(r.nodes[2].accounting).toBe("pending");
  });

  it("a failed update marks the node failed with its reason (D16)", () => {
    const r = applyEvent(result(), { ...update(1), failure: "root_unreadable" });
    expect(r.nodes[1]).toMatchObject({ accounting: "failed", accounting_failure: "root_unreadable", exclusive_bytes: null });
  });

  it("cancel turns remaining pending nodes into cancelled, keeps finished ones", () => {
    let r = applyEvent(result(), update(1));
    r = applyEvent(r, { generation: GEN, kind: "accounting_done", completed: false, accounting_ms: 9 });
    expect(r.nodes.map((n) => n.accounting)).toEqual(["none", "done", "cancelled"]);
    expect(r.summary.accounting_status).toBe("cancelled");
    expect(r.summary.accounting_ms).toBe(9);
  });

  it("ignores unknown node ids", () => {
    const before = result();
    expect(applyEvent(before, update(99))).toBe(before);
  });

  it("drops events of another scan generation (D4)", () => {
    const before = result();
    expect(applyEvent(before, update(1, GEN - 1))).toBe(before);
    expect(applyEvent(before, { generation: GEN - 1, kind: "accounting_done", completed: true, accounting_ms: 1 })).toBe(before);
    expect(applyEvent(before, update(1, GEN + 1))).toBe(before);
  });
});
