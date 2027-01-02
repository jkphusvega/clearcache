import { describe, expect, it } from "vitest";
import type { Category, FlatNode } from "../types";
import { compareSiblings, endRowIds, filteredRows, groupViews, nextSort, topOfCategory, visibleRows } from "./sortTree";
import { makeNode, makeVerdict } from "./testNodes";

function node(id: number, parent_id: number | null, name: string, logical_bytes: number | null): FlatNode {
  return makeNode({ id, parent_id, path: name, name, logical_bytes, tree_bytes: logical_bytes ?? 0 });
}

describe("sortTree", () => {
  it("orders siblings by size, largest first", () => {
    const nodes = [node(0, null, "root", 100), node(1, 0, "small", 10), node(2, 0, "big", 80)];
    const rows = visibleRows(nodes, new Set([0]));
    expect(rows.map((r) => r.node.name)).toEqual(["root", "big", "small"]);
    expect(rows.map((r) => r.depth)).toEqual([0, 1, 1]);
  });

  it("puts unmeasured system rows after measured ones", () => {
    const nodes = [
      node(0, null, "C:\\", 100),
      node(1, 0, "ProgramData", null),
      node(2, 0, "Users", 5),
      node(3, 0, "$Recycle.Bin", null),
    ];
    const names = visibleRows(nodes, new Set([0])).map((r) => r.node.name);
    expect(names).toEqual(["C:\\", "Users", "$Recycle.Bin", "ProgramData"]);
  });

  it("orders siblings by name: 가나다, then ABC without case, numbers by value; rest rows stay last", () => {
    const nodes = [
      node(0, null, "root", 100),
      node(1, 0, "v10", 90),
      node(2, 0, "Zoom", 80),
      node(3, 0, "한글", 10),
      node(4, 0, "apps", 1),
      node(5, 0, "v2", 5),
      node(6, 0, "문서", 70),
      { ...node(7, 0, "1 GB 미만", 99), kind: "rest" as const },
      node(8, 1, "b", 9),
      node(9, 1, "a", 1),
    ];
    const names = visibleRows(nodes, new Set([0, 1]), "name").map((r) => r.node.name);
    expect(names).toEqual(["root", "문서", "한글", "apps", "v2", "v10", "a", "b", "Zoom", "1 GB 미만"]);
  });

  it("a second press on the same column title goes back to size", () => {
    expect(nextSort("size", "name")).toBe("name");
    expect(nextSort("name", "name")).toBe("size");
    expect(nextSort("grade", "name")).toBe("name");
    expect(nextSort("name", "grade")).toBe("grade");
  });

  it("breaks size ties by name", () => {
    expect(compareSiblings(node(1, 0, "b", 5), node(2, 0, "a", 5))).toBeGreaterThan(0);
    expect(compareSiblings(node(1, 0, "a", 5), node(2, 0, "b", 5))).toBeLessThan(0);
  });

  it("shows children only for expanded nodes and flags hasChildren", () => {
    const nodes = [node(0, null, "root", 100), node(1, 0, "a", 60), node(2, 1, "a1", 50), node(3, 0, "b", 40)];
    const collapsed = visibleRows(nodes, new Set([0]));
    expect(collapsed.map((r) => r.node.name)).toEqual(["root", "a", "b"]);
    expect(collapsed.find((r) => r.node.name === "a")!.hasChildren).toBe(true);
    expect(collapsed.find((r) => r.node.name === "b")!.hasChildren).toBe(false);
    const open = visibleRows(nodes, new Set([0, 1]));
    expect(open.map((r) => [r.node.name, r.depth])).toEqual([
      ["root", 0],
      ["a", 1],
      ["a1", 2],
      ["b", 1],
    ]);
  });

  it("leaves group-only members out of the tree (1B)", () => {
    const nodes = [
      node(0, null, "root", 100),
      { ...node(1, 0, "node_modules", 60), in_tree: false, group_id: 0 },
      node(2, 0, "docs", 40),
    ];
    const rows = visibleRows(nodes, new Set([0]));
    expect(rows.map((r) => r.node.name)).toEqual(["root", "docs"]);
  });

  it("sorts by scan-time size, not by the size accounting fills in (D6)", () => {
    const a = { ...node(1, 0, "a", 10), tree_bytes: 90 };
    const b = { ...node(2, 0, "b", 80), tree_bytes: 20 };
    const rows = visibleRows([node(0, null, "root", 110), b, a], new Set([0]));
    expect(rows.map((r) => r.node.name)).toEqual(["root", "a", "b"]);
  });

  it("puts the Temp virtual row first and rest rows last among siblings", () => {
    const nodes = [
      node(0, null, "Temp", 100),
      { ...node(1, 0, "1 GB 미만 폴더와 파일 (3개)", 70), kind: "rest" as const },
      node(2, 0, "big", 20),
      { ...node(3, 0, "7일 넘게 쓰이지 않은 항목 (2개)", 10), kind: "virtual" as const },
    ];
    expect(visibleRows(nodes, new Set([0])).map((r) => r.node.id)).toEqual([0, 3, 2, 1]);
  });

  it("sorts by grade when asked: 안전 first, 보호됨 last (1C)", () => {
    const v = (grade: "safe" | "unknown" | "user_data", self = false) =>
      makeVerdict({
        grade,
        protection: self ? { scope: "self", reason: { kind: "system" } } : null,
      });
    const nodes = [
      node(0, null, "root", 100),
      { ...node(1, 0, "win", 50), verdict: v("unknown", true) },
      { ...node(2, 0, "docs", 30), verdict: v("user_data") },
      { ...node(3, 0, "cache", 10), verdict: v("safe") },
      { ...node(4, 0, "misc", 5), verdict: v("unknown") },
    ];
    const names = visibleRows(nodes, new Set([0]), "grade").map((r) => r.node.name);
    expect(names).toEqual(["root", "cache", "misc", "docs", "win"]);
  });

  it("filter view: bold end rows of the column add up to its total, ancestors are context (1A, D13)", () => {
    const cat = (c: Category) => ({ category: c });
    const nodes = [
      { ...node(0, null, "root", 1000), ...cat("needs_review") },
      { ...node(1, 0, "AppData", 700), ...cat("needs_review") },
      { ...node(2, 1, "npm-cache", 400), ...cat("clean_now") },
      { ...node(3, 1, "rest", 300), kind: "rest" as const, ...cat("needs_review") },
      { ...node(4, 0, "work", 300), ...cat("needs_review") },
      { ...node(5, 4, "node_modules", 200), ...cat("clean_now"), group_id: 0 },
      { ...node(6, 4, "nm-small", 100), ...cat("clean_now"), in_tree: false, group_id: 0 },
    ];
    const rows = filteredRows(nodes, "clean_now");
    expect(rows.map((r) => [r.node.name, r.context])).toEqual([
      ["root", true],
      ["AppData", true],
      ["npm-cache", false],
      ["work", true],
      ["node_modules", false],
    ]);
    // The group-only member is counted in the group section, so tree + group-only = column.
    const ends = endRowIds(nodes);
    const groupOnly = nodes.filter((n) => !n.in_tree && ends.has(n.id) && n.category === "clean_now");
    const bold = rows.filter((r) => !r.context).reduce((s, r) => s + r.node.tree_bytes, 0);
    expect(bold + groupOnly.reduce((s, n) => s + n.tree_bytes, 0)).toBe(700);
    const groups = groupViews(
      [{ id: 0, rule_id: "node-modules", name: "node_modules", count: 2, tree_bytes: 300, members: [5, 6], category: "clean_now" }],
      nodes,
      "needs_review",
    );
    expect(groups).toEqual([]);
  });

  it("names the two largest end rows of a column, never a rest row", () => {
    const nodes = [
      node(0, null, "root", 100),
      { ...node(1, 0, "a", 10), category: "official_tool" as const },
      { ...node(2, 0, "b", 30), category: "official_tool" as const },
      { ...node(3, 0, "c", 20), category: "official_tool" as const },
      { ...node(4, 0, "rest", 40), kind: "rest" as const, category: "official_tool" as const },
    ];
    expect(topOfCategory(nodes, "official_tool").map((n) => n.name)).toEqual(["b", "c"]);
  });
});
