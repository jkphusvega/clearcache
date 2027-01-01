import { describe, expect, it } from "vitest";
import {
  aiButton,
  aiDoneText,
  aiRows,
  aiSourceLabel,
  confidenceText,
  keyStatusText,
  NO_KEY_TOOLTIP,
  outerBytes,
  savedText,
  shareText,
} from "./ai";
import { sourceLabel } from "./grade";
import { warningFor } from "./selection";
import { applyEvent } from "./scanState";
import { makeNode, makeResult, makeSummary, makeVerdict } from "./testNodes";
import type { AiStatus, CategoryTotal } from "../types";

const KEY: AiStatus = { has_key: true, model: "gemini-3.8-flash", key_unreadable: false };

describe("[결과 보기] rows", () => {
  it("lists only AI verdicts, biggest first; confidence as a percent", () => {
    const ai = (id: number, bytes: number) => makeNode({ id, tree_bytes: bytes, verdict: makeVerdict({ source: "ai" }) });
    const nodes = [
      makeNode({ id: 0, tree_bytes: 100 }),
      ai(1, 5),
      makeNode({ id: 2, tree_bytes: 50, verdict: makeVerdict({ source: "rule" }) }),
      ai(3, 20),
      makeNode({ id: 4, tree_bytes: 30, verdict: null }),
    ];
    expect(aiRows(nodes).map((n) => n.id)).toEqual([3, 1]);
    expect(aiRows([nodes[0], nodes[2]])).toEqual([]);
    // A folder inside another listed folder is freed with it: counted once, whatever the case
    // or a trailing separator; a sibling whose name only starts the same still counts.
    const f = (path: string, bytes: number) => ({ path, bytes });
    expect(
      outerBytes([
        f("C:\\Users\\<USER>\\.rustup\\toolchains", 13),
        f("C:\\Users\\<USER>\\.rustup\\Toolchains\\stable", 12),
        f("C:\\Users\\<USER>\\.rustup\\toolchains-old\\", 4),
        f("C:\\Users\\<USER>\\whisper", 30),
        f("C:\\Users\\<USER>\\whisper\\models\\a\\b", 29),
      ]),
    ).toBe(13 + 4 + 30);
    expect(outerBytes([])).toBe(0);
    expect(confidenceText(0.874)).toBe("87%");
    expect(confidenceText(1.4)).toBe("100%");
    expect(confidenceText(-1)).toBe("0%");
  });
});

describe("AI source and warning (M5 D10, E2)", () => {
  it("labels AI verdicts, from the cache with their age", () => {
    const v = makeVerdict({ source: "ai", grade: "safe" });
    expect(sourceLabel(v)).toBe("AI");
    expect(sourceLabel(v, { name: "", restore_hint: "", confidence: 0.9, cached_days: 3 })).toBe("AI(기록, 3일 전)");
    expect(aiSourceLabel({ name: "", restore_hint: "", confidence: 0.9, cached_days: 0 })).toBe("AI(기록, 오늘)");
    expect(sourceLabel(makeVerdict())).toBeNull();
  });

  it("an AI row always asks first, its 안전 included", () => {
    for (const grade of ["safe", "likely_safe", "unknown", "user_data"] as const) {
      const n = makeNode({ id: 1, verdict: makeVerdict({ source: "ai", grade }) });
      expect(warningFor(n)).toBe("normal");
    }
    // A rule's 안전 still checks without a dialog.
    expect(warningFor(makeNode({ id: 1, verdict: makeVerdict({ source: "rule", grade: "safe" }) }))).toBe("none");
  });
});

describe("aiButton", () => {
  it("is off without a key, with nothing to send, or while something runs", () => {
    expect(aiButton(null, 3, null)).toEqual({ label: "AI로 판정 (3개)", disabled: NO_KEY_TOOLTIP });
    expect(aiButton({ ...KEY, has_key: false }, 3, null).disabled).toBe(NO_KEY_TOOLTIP);
    expect(aiButton(KEY, 0, null).disabled).toBeDefined();
    expect(aiButton(KEY, 3, "격리 작업 중입니다").disabled).toBe("격리 작업 중입니다");
    expect(aiButton(KEY, 3, null)).toEqual({ label: "AI로 판정 (3개)" });
  });
});

describe("AI lines", () => {
  it("says what came back and why it stopped", () => {
    expect(aiDoneText({ judged: 4, missing: 0, unreadable: 0, error: null })).toBe("AI 판정: 4개 판정");
    expect(aiDoneText({ judged: 2, missing: 1, unreadable: 1, error: "요청 한도에 걸렸습니다. 잠시 뒤 다시 누르세요." })).toBe(
      "AI 판정: 2개 판정 · 답 없음 1개(모름 그대로) · 읽지 못한 응답 1번. 요청 한도에 걸렸습니다. 잠시 뒤 다시 누르세요.",
    );
    expect(keyStatusText(null)).toBe("확인 중…");
    expect(keyStatusText(KEY)).toBe("저장됨");
    expect(keyStatusText({ ...KEY, has_key: false, key_unreadable: true })).toContain("읽지 못했습니다");
    expect(savedText(true)).toContain("비웠습니다");
    expect(savedText(false)).toContain("비우지 않았습니다");
    expect(shareText([{ ext: "bin", percent: 80 }, { ext: "", percent: 20 }])).toBe("bin 80%, (없음) 20%");
    expect(shareText([])).toBe("—");
  });
});

describe("verdicts event (E10)", () => {
  const cats = (clean: number, review: number): CategoryTotal[] => [
    { category: "clean_now", bytes: clean, blocked: [] },
    { category: "needs_review", bytes: review, blocked: [] },
  ];

  it("puts the new verdicts, columns and strip on the result of its scan only", () => {
    const r = makeResult(
      [makeNode({ id: 0 }), makeNode({ id: 1, tree_bytes: 5, verdict: makeVerdict(), category: "needs_review", blocked: null })],
      { summary: makeSummary({ generation: 2, categories: cats(0, 5), ai_candidates: 1 }) },
    );
    const verdict = makeVerdict({ source: "ai", grade: "safe", reason: "캐시: 다시 만듦" });
    const ai = { name: "캐시", restore_hint: "", confidence: 0.95 };
    const e = {
      kind: "verdicts" as const,
      generation: 2,
      updates: [{ id: 1, verdict, category: "clean_now" as const, ai }],
      categories: cats(5, 0),
      ai_candidates: 0,
    };
    const next = applyEvent(r, e);
    expect(next.nodes[1].verdict).toEqual(verdict);
    expect(next.nodes[1].category).toBe("clean_now");
    expect(next.nodes[1].ai).toEqual(ai);
    expect(next.summary.categories).toEqual(cats(5, 0));
    expect(next.summary.ai_candidates).toBe(0);
    expect(applyEvent(r, { ...e, generation: 1 })).toBe(r);
  });
});
