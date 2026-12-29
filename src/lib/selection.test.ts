import { describe, expect, it } from "vitest";
import {
  boxState,
  EMPTY_SELECTION,
  groupBox,
  indexSelection,
  PARENT_SELECTED,
  refusalText,
  selectionBusy,
  takeView,
  selectionBarText,
  warningFor,
} from "./selection";
import { makeNode, makeVerdict } from "./testNodes";
import type { GroupView, RuleGroup, SelectionView, TotalView } from "../types";

const GiB = 1024 ** 3;
const total = (over: Partial<TotalView> = {}): TotalView => ({
  exclusive_bytes: 0,
  unverified_bytes: 0,
  selected: 0,
  calculating: 0,
  status: "exact",
  ...over,
});
const view = (rows: SelectionView["rows"], over: Partial<SelectionView> = {}): SelectionView => ({
  seq: 1,
  rows,
  groups: [],
  total: total(),
  auto_notice: false,
  ...over,
});

describe("boxState", () => {
  const nodes = [
    makeNode({ id: 0, parent_id: null, blocked: null }),
    makeNode({ id: 1, blocked: null }),
    makeNode({ id: 2, parent_id: 1, blocked: null }),
    makeNode({ id: 3, blocked: { kind: "small_items" } }),
  ];

  it("follows Rust's row state: selected, busy with its queue place, cancelled shows empty", () => {
    const sel = indexSelection(
      view([
        { id: 1, state: { kind: "queued", position: 2 }, auto: false },
        { id: 0, state: { kind: "cancelled" }, auto: false },
      ]),
    );
    expect(boxState(nodes, nodes[1], sel)).toEqual({ kind: "busy", text: "대기 중 (2번째)" });
    expect(boxState(nodes, nodes[0], sel)).toEqual({ kind: "empty" });
    const running = indexSelection(view([{ id: 1, state: { kind: "running" }, auto: false }]));
    expect(boxState(nodes, nodes[1], running)).toEqual({ kind: "busy", text: "확보량 계산 중" });
    const done = indexSelection(view([{ id: 1, state: { kind: "selected" }, auto: false }]));
    expect(boxState(nodes, nodes[1], done)).toEqual({ kind: "checked" });
  });

  it("a row under a checked folder and a blocked row are disabled with the reason", () => {
    const sel = indexSelection(view([{ id: 1, state: { kind: "selected" }, auto: false }]));
    expect(boxState(nodes, nodes[2], sel)).toEqual({ kind: "blocked", reason: PARENT_SELECTED });
    expect(boxState(nodes, nodes[3], EMPTY_SELECTION)).toEqual({
      kind: "blocked",
      reason: "표에 없는 작은 항목 모음입니다. 탐색기에서 확인하세요",
    });
  });
});

describe("warningFor (3A)", () => {
  it("a rule folder with a git repository inside gets the strong one whatever its grade (Q3)", () => {
    const safe = makeVerdict({ grade: "safe", source: "rule" });
    expect(warningFor(makeNode({ id: 1, verdict: safe, repo_inside: "pkg" }))).toBe("strong");
    expect(warningFor(makeNode({ id: 1, verdict: null, repo_inside: "pkg" }))).toBe("strong");
  });

  it("unknown and rule user data get the normal dialog, safety-fixed user data the strong one", () => {
    expect(warningFor(makeNode({ id: 1, verdict: makeVerdict({ grade: "unknown" }) }))).toBe("normal");
    expect(warningFor(makeNode({ id: 1, verdict: makeVerdict({ grade: "user_data", source: "rule" }) }))).toBe("normal");
    expect(warningFor(makeNode({ id: 1, verdict: makeVerdict({ grade: "user_data", source: "safety" }) }))).toBe("strong");
    expect(warningFor(makeNode({ id: 1, verdict: makeVerdict({ grade: "safe", source: "rule" }) }))).toBe("none");
    expect(warningFor(makeNode({ id: 1, verdict: makeVerdict({ grade: "likely_safe", source: "rule" }) }))).toBe("none");
  });
});

describe("groupBox (D7)", () => {
  const group: RuleGroup = { id: 0, rule_id: "cargo-target", name: "target", count: 5, tree_bytes: 1, members: [1, 2, 3, 4, 5], category: "clean_now" };
  const gv = (over: Partial<GroupView>): GroupView => ({
    id: 0,
    check: "none",
    checked: 0,
    calculating: 0,
    selectable: 5,
    blocked: [],
    review: 0,
    ...over,
  });

  it("partly checked: N개 중 M개 선택 · K개 선택 불가 · 계산 중 J개, reasons by count", () => {
    const b = groupBox(
      group,
      gv({
        check: "some",
        checked: 3,
        calculating: 2,
        selectable: 0,
        blocked: [
          { reason: { kind: "blocked", blocked: { kind: "sync_detection_failed" } }, count: 1 },
          { reason: { kind: "parent_selected" }, count: 1 },
        ],
      }),
      [],
    );
    expect(b.check).toBe("some");
    expect(b.line).toBe("5개 중 3개 선택 · 2개 선택 불가 · 계산 중 2개");
    expect(b.tooltip).toBe("동기화 폴더 위치를 확인하지 못해 막았습니다 1개, 상위 폴더 선택됨 1개");
    expect(b.disabled).toBeUndefined();
  });

  it("members with a git repository inside: 따로 확인 필요 K개, and only those left disables the press (Q3)", () => {
    const some = groupBox(group, gv({ check: "some", checked: 3, selectable: 0, review: 2 }), []);
    expect(some.line).toBe("5개 중 3개 선택 · 따로 확인 필요 2개");
    expect(some.tooltip).toBe("안에 git 저장소가 있어 하나씩 확인해서 고름 2개");
    expect(some.disabled).toBeUndefined();
    const only = groupBox(group, gv({ selectable: 0, review: 5 }), []);
    expect(only.disabled).toBe("안에 git 저장소가 있어 하나씩 확인해서 고름 5개");
  });

  it("no member can be checked: disabled with the reasons", () => {
    const b = groupBox(
      group,
      gv({ selectable: 0, blocked: [{ reason: { kind: "blocked", blocked: { kind: "not_quarantine", action: "uninstall_app" } }, count: 5 }] }),
      [],
    );
    expect(b.disabled).toBe("앱 제거로 정리하는 항목입니다 5개");
  });
});

describe("selectionBarText (1D, 2A, 2B)", () => {
  it("empty, confirmed + unverified, and pending parts", () => {
    expect(selectionBarText(total(), false)).toEqual({ main: "고른 항목이 없습니다. 비울 폴더를 체크하세요.", empty: true });
    expect(selectionBarText(total({ selected: 4, exclusive_bytes: 23 * GiB }), false).main).toBe("선택 4개 · 비우면 23.0 GB 확보 (확정)");
    expect(selectionBarText(total({ selected: 4, exclusive_bytes: 23 * GiB, unverified_bytes: GiB }), false).main).toBe(
      "선택 4개 · 비우면 23.0 GB 확보 (확정) + 미검증 1.0 GB (최대치)",
    );
    expect(selectionBarText(total({ selected: 1, exclusive_bytes: GiB, calculating: 3 }), false).main).toBe(
      "선택 1개 · 비우면 1.0 GB 확보 (확정) · 계산 중 3개 (합계에 아직 없음)",
    );
    expect(selectionBarText(total({ selected: 2, exclusive_bytes: 5 * GiB, status: "recounting" }), false).main).toBe(
      "선택 2개 · 비우면 5.0 GB 이상 확보 (합계 계산 중)",
    );
    expect(selectionBarText(total({ selected: 2 }), true).main).toBe("보기 전용 드라이브는 선택할 수 없습니다");
  });
});

describe("indexSelection", () => {
  it("counts the rows still marked 자동 (pending ones too)", () => {
    const s = indexSelection(
      view(
        [
          { id: 1, state: { kind: "selected" }, auto: true },
          { id: 2, state: { kind: "queued", position: 1 }, auto: true },
          { id: 3, state: { kind: "selected" }, auto: false },
        ],
        { auto_notice: true },
      ),
    );
    expect(s.autoCount).toBe(2);
    expect(s.autoNotice).toBe(true);
  });

  it("busy while a check is counted or the total recounted, not when everything is in", () => {
    expect(selectionBusy(indexSelection(null))).toBe(false);
    expect(selectionBusy(indexSelection(view([], { total: total({ selected: 2 }) })))).toBe(false);
    expect(selectionBusy(indexSelection(view([], { total: total({ calculating: 1 }) })))).toBe(true);
    expect(selectionBusy(indexSelection(view([], { total: total({ status: "recounting" }) })))).toBe(true);
    expect(selectionBusy(indexSelection(view([], { total: total({ status: "cancelled" }) })))).toBe(false);
  });

  it("without an exact total the bar shows the lower bound and why (audit M-5, M-6)", () => {
    const t = (status: TotalView["status"]) => selectionBarText(total({ selected: 2, exclusive_bytes: 5 * GiB, status }), false).main;
    expect(t("cancelled")).toBe("선택 2개 · 비우면 5.0 GB 이상 확보 · 합계 계산 취소됨 (선택을 바꾸면 다시 계산합니다)");
    expect(t("failed")).toBe(
      "선택 2개 · 비우면 5.0 GB 이상 확보 · 합계 계산 실패: 고른 폴더 중 사라졌거나 읽을 수 없는 것이 있습니다 (선택을 바꾸면 다시 계산합니다)",
    );
  });

  it("an arriving view wins only if it is newer: newer scan or higher seq (audit M-2)", () => {
    const at = (generation: number, seq: number) => ({ generation, view: view([], { seq }) });
    expect(takeView(null, at(1, 3))).toEqual(at(1, 3));
    expect(takeView(at(1, 5), at(1, 4))).toEqual(at(1, 5));
    expect(takeView(at(1, 5), at(1, 5))).toEqual(at(1, 5));
    expect(takeView(at(1, 5), at(1, 6))).toEqual(at(1, 6));
    expect(takeView(at(1, 9), at(2, 1))).toEqual(at(2, 1));
    expect(takeView(at(2, 1), at(1, 9))).toEqual(at(2, 1));
  });

  it("refusals in words", () => {
    expect(refusalText({ kind: "parent_selected" })).toBe(PARENT_SELECTED);
    expect(refusalText({ kind: "stale_generation" })).toContain("스캔 결과가 바뀌었습니다");
    expect(refusalText({ kind: "changed" })).toBe("그사이 선택 상태가 바뀌었습니다. 화면을 확인하고 다시 누르세요.");
    expect(refusalText({ kind: "job_running" })).toBe("격리 작업 중입니다. 끝난 뒤 다시 누르세요.");
    expect(refusalText({ kind: "group_needs_review", count: 2 })).toBe(
      "안에 git 저장소가 있는 2개는 묶음으로 고르지 않습니다. 하나씩 눌러 확인한 뒤 고르세요.",
    );
  });
});
