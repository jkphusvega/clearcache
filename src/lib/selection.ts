// What the screen draws from Rust's selection view (T11 `selection.rs`). The screen decides
// nothing about selection: it shows the state Rust sends and passes presses back by id (D7).
// Here only the words and which box or dialog a row gets.

import type { FlatNode, GroupBlock, GroupView, MemberBlock, Refusal, RowState, RuleGroup, SelectionView, TotalView } from "../types";
import { formatBytes } from "./format";
import { blockedText } from "./grade";
import { noteAbove } from "./apps";
import { aiUserDataInside } from "./ai";

export interface RowSel {
  state: RowState;
  auto: boolean;
}

export interface SelectionIndex {
  rows: ReadonlyMap<number, RowSel>;
  groups: ReadonlyMap<number, GroupView>;
  total: TotalView;
  autoNotice: boolean;
  /** Rows still marked "자동", counted in the notice's N (3B, pending ones included). */
  autoCount: number;
}

const NO_TOTAL: TotalView = { exclusive_bytes: 0, unverified_bytes: 0, selected: 0, calculating: 0, status: "exact" };

export const EMPTY_SELECTION: SelectionIndex = {
  rows: new Map(),
  groups: new Map(),
  total: NO_TOTAL,
  autoNotice: false,
  autoCount: 0,
};

export function indexSelection(v: SelectionView | null): SelectionIndex {
  if (!v) return EMPTY_SELECTION;
  return {
    rows: new Map(v.rows.map((r) => [r.id, { state: r.state, auto: r.auto }])),
    groups: new Map(v.groups.map((g) => [g.id, g])),
    total: v.total,
    autoNotice: v.auto_notice,
    autoCount: v.rows.filter((r) => r.auto).length,
  };
}

/** The selection view on screen, with the scan it belongs to. */
export interface ShownSelection {
  generation: number;
  view: SelectionView;
}

/** Whether an arriving view replaces the shown one: a newer scan, or the same scan's higher
 * `seq`. Views are sent after Rust's lock is released and can arrive out of order (audit M-2). */
export function takeView(prev: ShownSelection | null, next: ShownSelection): ShownSelection {
  if (!prev || next.generation > prev.generation) return next;
  if (next.generation === prev.generation && next.view.seq > prev.view.seq) return next;
  return prev;
}

/** Checks still being counted or a total being recounted: [계산 취소] stays on screen (T11's
 * cancel covers these jobs too, after M2 has finished). */
export function selectionBusy(sel: SelectionIndex): boolean {
  return sel.total.calculating > 0 || sel.total.status === "recounting";
}

/** Checked: selected or on its way there. A cancelled or failed row shows an empty box. */
export function isChecked(state: RowState | undefined): boolean {
  return state != null && state.kind !== "cancelled" && state.kind !== "failed";
}

export type BoxState =
  | { kind: "blocked"; reason: string }
  | { kind: "empty" }
  | { kind: "checked" }
  /** The spinner (2A): queued, running, or waiting for M2's result. */
  | { kind: "busy"; text: string };

export const PARENT_SELECTED = "상위 폴더가 선택되어 있습니다";

/** A checked ancestor: the row is part of that selection and cannot be picked on its own. */
export function hasCheckedAncestor(nodes: FlatNode[], node: FlatNode, sel: SelectionIndex): boolean {
  let p = node.parent_id;
  while (p != null) {
    if (isChecked(sel.rows.get(p)?.state)) return true;
    p = nodes[p]?.parent_id ?? null;
  }
  return false;
}

export function busyText(state: RowState): string {
  return state.kind === "queued" ? `대기 중 (${state.position}번째)` : "확보량 계산 중";
}

export function boxState(nodes: FlatNode[], node: FlatNode, sel: SelectionIndex): BoxState {
  if (node.blocked) return { kind: "blocked", reason: blockedText(node.blocked) };
  const row = sel.rows.get(node.id);
  if (!isChecked(row?.state) && hasCheckedAncestor(nodes, node, sel)) return { kind: "blocked", reason: PARENT_SELECTED };
  switch (row?.state.kind) {
    case "selected":
      return { kind: "checked" };
    case "queued":
    case "running":
    case "waiting_m2":
      return { kind: "busy", text: busyText(row.state) };
    default:
      return { kind: "empty" };
  }
}

/** Which warning a check needs (3A): none, the plain one, or the strong one with a confirm box. */
export type Warning = "none" | "normal" | "strong";

export function warningFor(node: FlatNode, nodes: readonly FlatNode[] = []): Warning {
  // Someone's clone inside a rule folder (Q3): their work, asked every time.
  if (node.repo_inside != null) return "strong";
  // Leftover app data with save-like files (M4b): what a reinstall would have continued from.
  // A vendor row takes its products' saves along, a row inside a unit is part of it (audit P-2).
  const link = node.app_link ?? noteAbove(nodes, node)?.app_link;
  if (link?.state === "no_trace" && link.save_files > 0) return "strong";
  if ((node.app_vendor?.save_files ?? 0) > 0) return "strong";
  // A folder the AI called user data lies inside: choosing this row takes it along (audit M5 P-2).
  if (aiUserDataInside(nodes, node)) return "strong";
  const v = node.verdict;
  if (!v) return "none";
  if (v.grade === "user_data" && v.source === "safety") return "strong";
  // The AI can be wrong whatever it says, "안전" included (M5 E2).
  if (v.source === "ai") return "normal";
  if (v.grade === "user_data" || v.grade === "unknown") return "normal";
  return "none";
}

/** A row with an app data note asks every time, whatever "이번 스캔 동안 다시 묻지 않기" says, and
 * its dialog has no such box (M4b audit P-2): the save hint must not vanish because of another
 * "모름" row. So does a vendor row (it takes its products along) and a row inside a noted unit.
 * So does an AI row: the AI can be wrong, and a box ticked on some "모름" row must not let its
 * "안전" through unasked (audit M5 P-4). */
export function alwaysAsks(node: FlatNode, nodes: readonly FlatNode[] = []): boolean {
  return (
    node.app_link != null ||
    node.app_vendor != null ||
    noteAbove(nodes, node) != null ||
    node.verdict?.source === "ai"
  );
}

export function memberBlockText(b: MemberBlock): string {
  return b.kind === "parent_selected" ? "상위 폴더 선택됨" : blockedText(b.blocked);
}

function reasonsText(blocked: GroupBlock[]): string {
  return blocked.map((b) => `${memberBlockText(b.reason)} ${b.count}개`).join(", ");
}

/** Group members a group press leaves out (Q3): pressed one by one, through the strong warning. */
export const REVIEW_TEXT = "안에 git 저장소가 있어 하나씩 확인해서 고름";

export interface GroupBox {
  check: "none" | "some" | "all";
  /** "N개 중 M개 선택 · K개 선택 불가 · 계산 중 J개", when there is something to say. */
  line?: string;
  /** Reasons by count, for the shared tooltip. */
  tooltip?: string;
  /** Set when no member can be checked: the box is aria-disabled with this reason. */
  disabled?: string;
}

export function groupBox(group: RuleGroup, v: GroupView | undefined, members: FlatNode[]): GroupBox {
  if (!v) {
    // Before the first view: what the scan alone knows.
    const blocked = members.filter((m) => m.blocked != null).length;
    if (blocked === members.length && members[0]?.blocked) return { check: "none", disabled: blockedText(members[0].blocked) };
    return { check: "none" };
  }
  const blocked = v.blocked.reduce((s, b) => s + b.count, 0);
  const notes: string[] = [];
  if (blocked > 0) notes.push(reasonsText(v.blocked));
  if (v.review > 0) notes.push(`${REVIEW_TEXT} ${v.review}개`);
  const tooltip = notes.length > 0 ? notes.join(", ") : undefined;
  if (v.checked === 0 && v.selectable === 0) return { check: "none", disabled: tooltip ?? "고를 수 있는 항목이 없습니다", tooltip };
  const parts: string[] = [];
  if (v.check === "some") parts.push(`${group.count}개 중 ${v.checked}개 선택`);
  if (blocked > 0) parts.push(`${blocked}개 선택 불가`);
  if (v.review > 0) parts.push(`따로 확인 필요 ${v.review}개`);
  if (v.calculating > 0) parts.push(`계산 중 ${v.calculating}개`);
  return { check: v.check, line: parts.length > 0 ? parts.join(" · ") : undefined, tooltip };
}

export interface BarText {
  /** The first line; muted when nothing is selected. */
  main: string;
  empty: boolean;
}

/** The selection bar (1D, 2A, 2B). Bytes are talked about as "확보" only here. */
export function selectionBarText(total: TotalView, readOnly: boolean): BarText {
  if (readOnly) return { main: "보기 전용 드라이브는 선택할 수 없습니다", empty: true };
  if (total.selected === 0 && total.calculating === 0) {
    return { main: "고른 항목이 없습니다. 비울 폴더를 체크하세요.", empty: true };
  }
  const parts = [`선택 ${total.selected}개`];
  // Without an exact total the bytes are the rows' own results added up: a lower bound
  // (D21, audit M-5), said as "이상".
  const lower = () => `비우면 ${formatBytes(total.exclusive_bytes)} 이상 확보`;
  if (total.status === "recounting") parts.push(`${lower()} (합계 계산 중)`);
  else if (total.status === "cancelled") parts.push(`${lower()} · 합계 계산 취소됨 (선택을 바꾸면 다시 계산합니다)`);
  else if (total.status === "failed") {
    parts.push(`${lower()} · 합계 계산 실패: 고른 폴더 중 사라졌거나 읽을 수 없는 것이 있습니다 (선택을 바꾸면 다시 계산합니다)`);
  } else if (total.selected > 0) {
    let s = `비우면 ${formatBytes(total.exclusive_bytes)} 확보 (확정)`;
    if (total.unverified_bytes > 0) s += ` + 미검증 ${formatBytes(total.unverified_bytes)} (최대치)`;
    parts.push(s);
  }
  if (total.calculating > 0) parts.push(`계산 중 ${total.calculating}개 (합계에 아직 없음)`);
  return { main: parts.join(" · "), empty: false };
}

export function autoNoticeText(count: number): string {
  return `규칙이 '안전'으로 판정한 ${count}개를 미리 골랐습니다`;
}

/** A refused press, said plainly (the box already shows most reasons before a press). */
export function refusalText(r: Refusal): string {
  switch (r.kind) {
    case "stale_generation":
    case "no_scan":
      return "스캔 결과가 바뀌었습니다. 새 결과에서 다시 고르세요.";
    case "no_such_row":
    case "no_members":
      return "이 항목을 찾지 못했습니다. 다시 스캔하세요.";
    case "blocked":
      return blockedText(r.blocked);
    case "parent_selected":
      return PARENT_SELECTED;
    case "group_blocked":
      return `고를 수 있는 구성원이 없습니다: ${reasonsText(r.reasons)}`;
    case "changed":
      return "그사이 선택 상태가 바뀌었습니다. 화면을 확인하고 다시 누르세요.";
    case "job_running":
      return "격리 작업 중입니다. 끝난 뒤 다시 누르세요.";
    case "group_needs_review":
      return `안에 git 저장소가 있는 ${r.count}개는 묶음으로 고르지 않습니다. 하나씩 눌러 확인한 뒤 고르세요.`;
  }
}

/** A refusal from `invoke` (Tauri passes the serialized error through). */
export function asRefusal(e: unknown): Refusal | null {
  if (e && typeof e === "object" && "kind" in e && typeof (e as { kind: unknown }).kind === "string") return e as Refusal;
  return null;
}
