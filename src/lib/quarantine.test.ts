import { describe, expect, it } from "vitest";
import type { EntryView, ItemResult, Receipt, TotalView } from "../types";
import {
  canPurge,
  canRestore,
  entryBytes,
  entryPath,
  jobResult,
  purgeOutcomeText,
  quarantineButton,
  quarantineTabText,
  receiptLine,
  restoreErrorText,
  sevenDayText,
  skipText,
  statusText,
  takingText,
} from "./quarantine";

const GIB = 2 ** 30;
const total = (t: Partial<TotalView>): TotalView => ({
  exclusive_bytes: 0,
  unverified_bytes: 0,
  selected: 0,
  calculating: 0,
  status: "exact",
  ...t,
});

function entry(e: Partial<EntryView>): EntryView {
  return {
    id: 1,
    original_path: "C:\\Users\\me\\AppData\\Local\\npm-cache",
    item_name: "npm-cache",
    is_dir: true,
    size_logical: 2 * GIB,
    size_exclusive: 2 * GIB,
    moved_at: 0,
    status: "held",
    remaining_bytes: null,
    note: null,
    ...e,
  };
}

describe("quarantine button (7. 화면)", () => {
  it("shows what moves and is on once everything is counted", () => {
    const b = quarantineButton(total({ selected: 2, exclusive_bytes: 2 * GIB, unverified_bytes: GIB }), false, null, false);
    expect(b).toEqual({ label: "선택 항목 격리 (3.0 GB)", disabled: undefined });
  });

  it("is off with a reason", () => {
    const off = (t: Partial<TotalView>, readOnly = false, blocked: string | null = null, job = false) =>
      quarantineButton(total(t), readOnly, blocked, job).disabled;
    expect(off({})).toBe("고른 항목이 없습니다");
    expect(off({ selected: 1, calculating: 1 })).toBe("확보량 계산이 끝나야 격리할 수 있습니다");
    expect(off({ selected: 1, status: "recounting" })).toBe("합계를 계산하는 중입니다");
    expect(off({ selected: 1 }, true)).toBe("보기 전용 드라이브는 격리할 수 없습니다");
    expect(off({ selected: 1 }, false, null, true)).toBe("격리 작업 중입니다");
    expect(off({ selected: 1 }, false, "관리자 권한으로 실행되어…")).toBe("관리자 권한으로 실행되어…");
  });
});

describe("job results", () => {
  it("counts what moved and groups what stayed by reason", () => {
    const items: ItemResult[] = [
      { row: 1, path: "C:\\a", outcome: { kind: "moved", entry_id: 1, bytes: GIB, exclusive_bytes: GIB } },
      { row: 2, path: "C:\\b", outcome: { kind: "skipped", skip: { kind: "app_running", app: "ollama.exe" } } },
      { row: 3, path: "C:\\c", outcome: { kind: "skipped", skip: { kind: "in_use", code: "0x20" } } },
      { row: 4, path: "C:\\d", outcome: { kind: "skipped", skip: { kind: "app_running", app: "ollama.exe" } } },
    ];
    const r = jobResult(items);
    expect(r.moved).toBe(1);
    expect(r.movedBytes).toBe(GIB);
    expect(r.skipped).toEqual([
      { reason: "ollama.exe을(를) 먼저 종료하세요", paths: ["C:\\b", "C:\\d"] },
      { reason: "사용 중입니다 (0x20)", paths: ["C:\\c"] },
    ]);
  });

  it("says every skip reason", () => {
    expect(skipText({ kind: "refused", refusal: { kind: "missing" } })).toBe("사라졌거나 읽을 수 없습니다");
    expect(skipText({ kind: "blocked", blocked: { kind: "quarantined" } })).toBe("격리함으로 옮겼습니다");
    expect(skipText({ kind: "changed", what: "파일 ID" })).toBe("스캔 뒤 바뀜: 파일 ID");
    expect(skipText({ kind: "cancelled" })).toBe("중지해서 옮기지 않았습니다");
  });
});

describe("quarantine list", () => {
  it("states each entry", () => {
    expect(statusText(entry({}))).toBe("보관 중");
    expect(statusText(entry({ status: "partial", remaining_bytes: 512 * 1024 * 1024 }))).toBe("일부 삭제됨 · 남은 512.0 MB");
    expect(statusText(entry({ status: "partial" }))).toBe("일부 삭제됨 · 남은 크기 모름");
    expect(statusText(entry({ status: "missing" }))).toBe("찾을 수 없음");
    expect(statusText(entry({ status: "orphan" }))).toBe("기록 없는 항목");
  });

  it("offers restore for held entries and purge for held, partial and orphan ones", () => {
    const of = (status: EntryView["status"]) => [canRestore(entry({ status })), canPurge(entry({ status }))];
    expect(of("held")).toEqual([true, true]);
    expect(of("partial")).toEqual([false, true]);
    expect(of("orphan")).toEqual([false, true]);
    expect(of("missing")).toEqual([false, false]);
  });

  it("sizes a partial entry by what is left and names an orphan without a place", () => {
    expect(entryBytes(entry({ status: "partial", remaining_bytes: 10 }))).toBe(10);
    expect(entryBytes(entry({}))).toBe(2 * GIB);
    expect(entryPath(entry({ status: "orphan", original_path: "", item_name: "x" }))).toBe("(원래 위치 모름) x");
  });

  it("tells about old items", () => {
    expect(sevenDayText(3, 5 * GIB)).toBe("격리한 지 7일이 지난 항목 3개(5.0 GB)는 비워도 됩니다");
  });
});

describe("quarantine size", () => {
  it("is not a number when the records were not read", () => {
    expect(takingText(GIB)).toBe("격리함: 1.0 GB (아직 공간 차지 중)");
    expect(takingText(null)).toBe("격리함: 크기 모름");
    expect(quarantineTabText(0)).toBe("격리함 (0 B)");
    expect(quarantineTabText(null)).toBe("격리함");
  });
});

describe("purge, restore and receipts", () => {
  it("says how a purge ended", () => {
    expect(purgeOutcomeText({ kind: "deleted", deleted: 4 })).toBe("완전히 지웠습니다");
    expect(purgeOutcomeText({ kind: "partial", deleted: 3, failed: 1, remaining_bytes: 200, first_error: null })).toBe(
      "일부 남음: 1개를 지우지 못했습니다 (남은 200 B). 다시 완전 삭제하면 이어서 지웁니다",
    );
    expect(purgeOutcomeText({ kind: "partial", deleted: 3, failed: 1, remaining_bytes: null, first_error: null })).toBe(
      "일부 남음: 1개를 지우지 못했습니다 (남은 크기 모름). 다시 완전 삭제하면 이어서 지웁니다",
    );
    expect(purgeOutcomeText({ kind: "skipped", why: { kind: "gone" } })).toBe("격리함에 없습니다. 찾을 수 없음으로 기록했습니다");
  });

  it("says why a restore did not happen", () => {
    expect(restoreErrorText({ kind: "destination", why: "상위 폴더가 없습니다", offer_pick: true })).toBe(
      "그 위치에 복원할 수 없습니다: 상위 폴더가 없습니다",
    );
    expect(restoreErrorText({ kind: "refused", why: "격리 작업 중입니다" })).toBe("격리 작업 중입니다");
  });

  it("shows the measure as measured, even when it is below the estimate or negative", () => {
    const r: Receipt = {
      id: 1,
      at: 0,
      entry_ids: [1],
      expected_bytes: 2 * GIB,
      measured_bytes: -1024,
      failed_items: 2,
      free_before: 10,
      free_after: 9,
      note: null,
    };
    expect(receiptLine(r)).toEqual({ expected: "예상 2.0 GB", measured: "실측 -1.0 KB", failed: "지우지 못한 것 2개" });
    expect(receiptLine({ ...r, measured_bytes: null, failed_items: 0 })).toEqual({
      expected: "예상 2.0 GB",
      measured: "실측 —(여유 공간을 읽지 못함)",
      failed: null,
    });
  });
});
