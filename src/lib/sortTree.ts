// Turns the flat node list into display rows. The tree holds `in_tree` rows only (group-only
// members appear in their group, 1B). Siblings: the Temp virtual row first, then measured
// rows largest first by scan-time size (`tree_bytes`, so rows do not move when accounting
// finishes, D6), unmeasured rows after them, rest rows last; ties by name.

import type { Category, FlatNode, RuleGroup } from "../types";
import { badgeRank } from "./grade";

export type SortKey = "size" | "grade" | "name";

/** Korean order (가나다, then ABC), case ignored, numbers by value ("v2" before "v10"). */
const NAMES = new Intl.Collator("ko", { numeric: true, sensitivity: "base" });

/** A press on a column title: sort by it, or back to size when it already is. */
export function nextSort(current: SortKey, pressed: SortKey): SortKey {
  return current === pressed ? "size" : pressed;
}

export interface Row {
  node: FlatNode;
  depth: number;
  hasChildren: boolean;
  /** Filter view: an ancestor shown only for context, not counted (1A). */
  context?: boolean;
}

type SortInput = Pick<FlatNode, "logical_bytes" | "name" | "tree_bytes" | "kind" | "verdict">;

const KIND_ORDER: Record<FlatNode["kind"], number> = { virtual: 0, folder: 1, file: 1, rest: 2 };

export function compareSiblings(a: SortInput, b: SortInput, sort: SortKey = "size"): number {
  if (KIND_ORDER[a.kind] !== KIND_ORDER[b.kind]) return KIND_ORDER[a.kind] - KIND_ORDER[b.kind];
  if (sort === "grade") {
    const g = badgeRank(a.verdict) - badgeRank(b.verdict);
    if (g !== 0) return g;
  }
  if (sort === "name") {
    const n = NAMES.compare(a.name, b.name);
    if (n !== 0) return n;
  }
  const am = a.logical_bytes != null;
  const bm = b.logical_bytes != null;
  if (am !== bm) return am ? -1 : 1;
  if (a.tree_bytes !== b.tree_bytes) return b.tree_bytes - a.tree_bytes;
  return a.name.localeCompare(b.name, "ko");
}

export function childrenIndex(nodes: FlatNode[], sort: SortKey = "size"): Map<number | null, FlatNode[]> {
  const byParent = new Map<number | null, FlatNode[]>();
  for (const n of nodes) {
    if (!n.in_tree) continue;
    const list = byParent.get(n.parent_id);
    if (list) list.push(n);
    else byParent.set(n.parent_id, [n]);
  }
  for (const list of byParent.values()) list.sort((a, b) => compareSiblings(a, b, sort));
  return byParent;
}

/** Rows to render. Children of a node appear only if its id is in `expanded`. */
export function visibleRows(nodes: FlatNode[], expanded: ReadonlySet<number>, sort: SortKey = "size"): Row[] {
  const byParent = childrenIndex(nodes, sort);
  const rows: Row[] = [];
  const visit = (n: FlatNode, depth: number) => {
    const kids = byParent.get(n.id) ?? [];
    rows.push({ node: n, depth, hasChildren: kids.length > 0 });
    if (expanded.has(n.id)) for (const k of kids) visit(k, depth + 1);
  };
  for (const root of byParent.get(null) ?? []) visit(root, 0);
  return rows;
}

/** Ids of rows with no row below them, group-only members included (D13 "끝 행"). */
export function endRowIds(nodes: FlatNode[]): Set<number> {
  const parents = new Set<number>();
  for (const n of nodes) if (n.parent_id != null) parents.add(n.parent_id);
  return new Set(nodes.filter((n) => !parents.has(n.id)).map((n) => n.id));
}

/**
 * Filter view (1A): the tree's end rows in `category`, each under its ancestors, which are
 * shown dimmed for context. Everything is open; nothing is hidden behind a toggle.
 */
export function filteredRows(nodes: FlatNode[], category: Category, sort: SortKey = "size"): Row[] {
  const ends = endRowIds(nodes);
  const keep = new Set<number>();
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const matched = new Set<number>();
  for (const n of nodes) {
    if (!n.in_tree || !ends.has(n.id) || n.category !== category) continue;
    matched.add(n.id);
    let cur: FlatNode | undefined = n;
    while (cur && !keep.has(cur.id)) {
      keep.add(cur.id);
      cur = cur.parent_id != null ? byId.get(cur.parent_id) : undefined;
    }
  }
  const byParent = childrenIndex(nodes, sort);
  const rows: Row[] = [];
  const visit = (n: FlatNode, depth: number) => {
    if (!keep.has(n.id)) return;
    rows.push({ node: n, depth, hasChildren: false, context: !matched.has(n.id) });
    for (const k of byParent.get(n.id) ?? []) visit(k, depth + 1);
  };
  for (const root of byParent.get(null) ?? []) visit(root, 0);
  return rows;
}

export interface GroupView {
  group: RuleGroup;
  members: FlatNode[];
}

/** Groups in size order with their members; under a filter, only members in that column. */
export function groupViews(groups: RuleGroup[], nodes: FlatNode[], category: Category | null, sort: SortKey = "size"): GroupView[] {
  const views = groups
    .map((group) => ({
      group,
      members: group.members
        .map((id) => nodes[id])
        .filter((m): m is FlatNode => m != null && (category == null || m.category === category))
        .sort((a, b) => compareSiblings(a, b, sort)),
    }))
    .filter((v) => v.members.length > 0);
  views.sort((a, b) => {
    if (sort === "grade") {
      const g = badgeRank(a.members[0].verdict) - badgeRank(b.members[0].verdict);
      if (g !== 0) return g;
    }
    if (sort === "name") {
      const n = NAMES.compare(a.group.name, b.group.name);
      if (n !== 0) return n;
    }
    return b.group.tree_bytes - a.group.tree_bytes || a.group.name.localeCompare(b.group.name, "ko");
  });
  return views;
}

/** The two largest end rows of a column (the strip tooltip's examples, 1A). Rest rows excluded. */
export function topOfCategory(nodes: FlatNode[], category: Category, count = 2): FlatNode[] {
  const ends = endRowIds(nodes);
  return nodes
    .filter((n) => ends.has(n.id) && n.kind !== "rest" && n.category === category && n.tree_bytes > 0)
    .sort((a, b) => b.tree_bytes - a.tree_bytes)
    .slice(0, count);
}
