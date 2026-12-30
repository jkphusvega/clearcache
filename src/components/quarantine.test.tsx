// @vitest-environment jsdom
// The M4 screens (plan "7. 화면"): the quarantine button, its dialogs, the job result, the
// quarantine list and the purge and restore dialogs.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { SelectionBar } from "./SelectionBar";
import { ConfirmPurge, ConfirmQuarantine, RestoreConflict, RestoreElsewhere } from "./QuarantineModals";
import { QuarantineView } from "./QuarantineView";
import { QuarantineResult } from "./JobPanel";
import { WarningModal } from "./WarningModal";
import { EMPTY_SELECTION, indexSelection } from "../lib/selection";
import { makeNode, makeVerdict } from "../lib/testNodes";
import type { EntryView, Overview, QuarantineSummary } from "../types";

afterEach(cleanup);

const GIB = 2 ** 30;

function entry(e: Partial<EntryView>): EntryView {
  return {
    id: 1,
    original_path: "C:\\Users\\me\\AppData\\Local\\npm-cache",
    item_name: "npm-cache",
    is_dir: true,
    size_logical: 2 * GIB,
    size_exclusive: 2 * GIB,
    moved_at: 1_700_000_000,
    status: "held",
    remaining_bytes: null,
    note: null,
    ...e,
  };
}

describe("selection bar quarantine button (7. 화면)", () => {
  const selected = indexSelection({
    seq: 1,
    rows: [{ id: 1, state: { kind: "selected" }, auto: false }],
    groups: [],
    total: { exclusive_bytes: 2 * GIB, unverified_bytes: 0, selected: 1, calculating: 0, status: "exact" },
    auto_notice: false,
  });

  it("moves when on, and links to the quarantine with what it still takes", async () => {
    const user = userEvent.setup();
    const onQuarantine = vi.fn();
    const onOpen = vi.fn();
    render(
      <SelectionBar
        selection={selected}
        readOnly={false}
        onClearAuto={vi.fn()}
        onClearAll={vi.fn()}
        quarantine={{ label: "선택 항목 격리 (2.0 GB)" }}
        takingBytes={3 * GIB}
        onQuarantine={onQuarantine}
        onOpenQuarantine={onOpen}
      />,
    );
    expect(screen.getByText("격리만으로는 공간이 늘지 않습니다. 격리함에서 비워야 확보됩니다.")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "선택 항목 격리 (2.0 GB)" }));
    expect(onQuarantine).toHaveBeenCalledOnce();
    await user.click(screen.getByRole("button", { name: "격리함: 3.0 GB (아직 공간 차지 중)" }));
    expect(onOpen).toHaveBeenCalledOnce();
  });

  it("is off with its reason, still focusable, and a press does nothing", async () => {
    const user = userEvent.setup();
    const onQuarantine = vi.fn();
    render(
      <SelectionBar
        selection={EMPTY_SELECTION}
        readOnly={false}
        onClearAuto={vi.fn()}
        onClearAll={vi.fn()}
        quarantine={{ label: "선택 항목 격리 (0 B)", disabled: "고른 항목이 없습니다" }}
        takingBytes={0}
        onQuarantine={onQuarantine}
        onOpenQuarantine={vi.fn()}
      />,
    );
    const b = screen.getByRole("button", { name: "선택 항목 격리 (0 B)" });
    expect(b.getAttribute("aria-disabled")).toBe("true");
    expect(document.getElementById(b.getAttribute("aria-describedby")!)!.textContent).toBe("고른 항목이 없습니다");
    await user.click(b);
    expect(onQuarantine).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "선택 모두 해제" })).toBeNull();
  });
});

describe("dialogs", () => {
  it("quarantine: says it can be restored, focus on [취소], Esc cancels", async () => {
    const user = userEvent.setup();
    const onCancel = vi.fn();
    const onConfirm = vi.fn();
    render(<ConfirmQuarantine count={3} onCancel={onCancel} onConfirm={onConfirm} />);
    const d = screen.getByRole("dialog", { name: "격리함으로 옮기기" });
    expect(d.textContent).toContain("3개 항목을 격리함으로 옮깁니다. 격리함에서 복원할 수 있습니다.");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "취소" }));
    await user.keyboard("{Escape}");
    expect(onCancel).toHaveBeenCalledOnce();
    await user.click(screen.getByRole("button", { name: "옮기기" }));
    expect(onConfirm).toHaveBeenCalledOnce();
  });

  it("purge: lists what goes with its total; [완전 삭제] only after the check", async () => {
    const user = userEvent.setup();
    const onConfirm = vi.fn();
    const entries = [entry({}), entry({ id: 2, original_path: "C:\\b", status: "partial", remaining_bytes: GIB })];
    render(<ConfirmPurge entries={entries} onCancel={vi.fn()} onConfirm={onConfirm} />);
    const d = screen.getByRole("dialog", { name: "격리함에서 2개 항목을 완전히 지웁니다" });
    expect(d.textContent).toContain("되돌릴 수 없습니다");
    expect(within(screen.getByRole("list", { name: "지울 항목" })).getAllByRole("listitem")).toHaveLength(2);
    expect(d.textContent).toContain("합계 3.0 GB");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "취소" }));
    const go = screen.getByRole("button", { name: "완전 삭제" }) as HTMLButtonElement;
    expect(go.disabled).toBe(true);
    await user.click(screen.getByRole("checkbox", { name: "되돌릴 수 없습니다. 이 항목을 확인했습니다" }));
    expect(go.disabled).toBe(false);
    await user.click(go);
    expect(onConfirm).toHaveBeenCalledOnce();
  });

  it("restore conflict: three ways, nothing replaced, focus on [취소]", async () => {
    const user = userEvent.setup();
    const side = vi.fn();
    const purgeCopy = vi.fn();
    render(<RestoreConflict entry={entry({})} name="npm-cache" onCancel={vi.fn()} onSideBySide={side} onPurgeCopy={purgeCopy} />);
    expect(screen.getByRole("dialog").textContent).toContain("덮어쓰지 않습니다");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "취소" }));
    await user.click(screen.getByRole("button", { name: "나란히 복원" }));
    await user.click(screen.getByRole("button", { name: "기존 것 유지하고 격리본 완전 삭제" }));
    expect([side.mock.calls.length, purgeCopy.mock.calls.length]).toEqual([1, 1]);
  });

  it("another place: the reason and [다른 위치 고르기]", async () => {
    const user = userEvent.setup();
    const onPick = vi.fn();
    render(<RestoreElsewhere entry={entry({})} why="상위 폴더가 없습니다" onCancel={vi.fn()} onPick={onPick} />);
    expect(screen.getByRole("dialog", { name: "원래 위치에 복원할 수 없습니다" }).textContent).toContain("상위 폴더가 없습니다");
    await user.click(screen.getByRole("button", { name: "다른 위치 고르기" }));
    expect(onPick).toHaveBeenCalledOnce();
  });

  it("the check warnings say quarantine can be undone (3A)", () => {
    const node = makeNode({ id: 5, name: "Downloads", path: "C:\\Users\\me\\Downloads", verdict: makeVerdict({ grade: "user_data", source: "rule", reason: "내려받은 파일" }) });
    render(<WarningModal node={node} nodes={[node]} kind="normal" rulesFailed={false} onCancel={vi.fn()} onConfirm={vi.fn()} />);
    expect(screen.getByRole("dialog").textContent).toContain("격리는 격리함에서 복원할 수 있습니다.");
  });
});

describe("job result", () => {
  it("groups what stayed by reason, with paths", () => {
    const s: QuarantineSummary = {
      job: 1,
      generation: 1,
      items: [
        { row: 1, path: "C:\\a", outcome: { kind: "moved", entry_id: 1, bytes: GIB, exclusive_bytes: GIB } },
        { row: 2, path: "C:\\b", outcome: { kind: "skipped", skip: { kind: "in_use", code: "0x20" } } },
      ],
      moved_rows: [1],
      exclusive_bytes: GIB,
      unverified_bytes: 0,
      stopped: null,
      cancelled: false,
    };
    render(<QuarantineResult summary={s} onClose={vi.fn()} />);
    const r = screen.getByRole("region", { name: "격리 결과" });
    expect(r.textContent).toContain("격리함으로 1개 옮김 (1.0 GB) · 지금 확보 0 · 비우면 예상 1.0 GB · 옮기지 않음 1개");
    expect(r.textContent).toContain("사용 중입니다 (0x20) · 1개");
    expect(r.textContent).toContain("C:\\b");
  });
});

describe("quarantine screen", () => {
  const overview: Overview = {
    blocked: null,
    entries: [
      entry({}),
      entry({ id: 2, original_path: "C:\\p", status: "partial", remaining_bytes: GIB }),
      entry({ id: 3, original_path: "C:\\m", status: "missing" }),
      entry({ id: 4, original_path: "", item_name: "stray", status: "orphan", size_logical: 0 }),
    ],
    receipts: [
      { id: 2, at: 1_700_100_000, entry_ids: [8], expected_bytes: 2 * GIB, measured_bytes: GIB, failed_items: 0, free_before: 1, free_after: 2, note: null },
      { id: 1, at: 1_700_000_000, entry_ids: [9], expected_bytes: GIB, measured_bytes: GIB / 2, failed_items: 0, free_before: 1, free_after: 2, note: null },
    ],
    taking_bytes: 3 * GIB,
    old_count: 0,
    old_bytes: 0,
  };

  it("states each entry and offers only what it allows", () => {
    render(<QuarantineView overview={overview} locked={false} onRestore={vi.fn()} onPurge={vi.fn()} />);
    const rows = screen.getAllByRole("row").slice(1);
    expect(rows.map((r) => within(r).queryAllByRole("button").map((b) => b.textContent))).toEqual([
      ["복원", "완전 삭제"],
      ["완전 삭제"],
      [],
      ["완전 삭제"],
    ]);
    expect(rows[1].textContent).toContain("일부 삭제됨 · 남은 1.0 GB");
    expect(rows[2].textContent).toContain("찾을 수 없음");
    expect(rows[3].textContent).toContain("기록 없는 항목");
    const receipts = screen.getByRole("region", { name: "영수증" });
    expect(receipts.textContent).toContain("예상 1.0 GB · 실측 512.0 MB");
    // Newest first, as Rust gives them and as the entries are listed (M4 audit note 5).
    const lines = within(receipts).getAllByRole("listitem").map((li) => li.textContent);
    expect(lines[0]).toContain("예상 2.0 GB");
    expect(lines[1]).toContain("예상 1.0 GB");
  });

  it("purges several picked ones at once, by record", async () => {
    const user = userEvent.setup();
    const onPurge = vi.fn();
    const onRestore = vi.fn();
    render(<QuarantineView overview={overview} locked={false} onRestore={onRestore} onPurge={onPurge} />);
    await user.click(screen.getByRole("checkbox", { name: "완전 삭제할 수 있는 항목 모두 고르기" }));
    await user.click(screen.getByRole("button", { name: "고른 3개 완전 삭제" }));
    expect(onPurge.mock.calls[0][0].map((e: EntryView) => e.id)).toEqual([1, 2, 4]);
    await user.click(screen.getAllByRole("button", { name: "복원" })[0]);
    expect(onRestore.mock.calls[0][0].id).toBe(1);
  });

  it("is locked while a job runs", () => {
    render(<QuarantineView overview={overview} locked={true} onRestore={vi.fn()} onPurge={vi.fn()} />);
    for (const b of screen.getAllByRole("button")) expect((b as HTMLButtonElement).disabled).toBe(true);
  });

  it("says when it is empty", () => {
    render(<QuarantineView overview={{ ...overview, entries: [], receipts: [], taking_bytes: 0 }} locked={false} onRestore={vi.fn()} onPurge={vi.fn()} />);
    expect(screen.getByText("격리함이 비어 있습니다.")).toBeTruthy();
    expect(screen.queryByRole("region", { name: "영수증" })).toBeNull();
  });

  it("does not say it is empty when the records were not read", () => {
    const blocked = { ...overview, blocked: "관리자 권한으로 실행되어 격리·복원·완전 삭제를 막았습니다", entries: [], receipts: [], taking_bytes: 0 };
    render(<QuarantineView overview={blocked} locked={true} onRestore={vi.fn()} onPurge={vi.fn()} />);
    expect(screen.getByRole("status").textContent).toBe("격리함 기록을 읽지 않아 항목을 보여 줄 수 없습니다.");
    expect(screen.queryByText("격리함이 비어 있습니다.")).toBeNull();
  });
});
