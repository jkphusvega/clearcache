// @vitest-environment jsdom
// The M5 dialogs and bar: focus and Esc on [취소], what the preview shows, the settings presses.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { AiBar, AiPreviewDialog, AiResults, AiSettings } from "./AiPanels";
import { WarningModal } from "./WarningModal";
import { FREE_TIER_LINE, AI_WARNING_LINE, NO_KEY_TOOLTIP } from "../lib/ai";
import { makeNode, makeVerdict } from "../lib/testNodes";
import type { AiPreview } from "../types";

afterEach(cleanup);

const PREVIEW: AiPreview = {
  seq: 7,
  model: "gemini-3.8-flash",
  batches: 1,
  items: [
    {
      id: "f1",
      path: "C:\\Users\\<USER>\\Games\\cache",
      size_bytes: 2 * 2 ** 30,
      files: 1200,
      top_exts: [{ ext: "pak", percent: 90 }],
      last_modified: "2026-12-01",
      subfolders: ["shaders", "<USER>"],
    },
  ],
};

describe("AiPreviewDialog (D8)", () => {
  it("shows exactly the items sent, starts on [취소], Esc cancels, [보내기] sends", async () => {
    const user = userEvent.setup();
    const onCancel = vi.fn();
    const onSend = vi.fn();
    render(<AiPreviewDialog preview={PREVIEW} onCancel={onCancel} onSend={onSend} />);
    expect(screen.getByRole("dialog").textContent).toContain("C:\\Users\\<USER>\\Games\\cache");
    expect(screen.getByText("pak 90%")).toBeTruthy();
    expect(screen.getByText("shaders, <USER>")).toBeTruthy();
    expect(screen.getByText(FREE_TIER_LINE)).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "취소" }));
    await user.keyboard("{Escape}");
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(onSend).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "보내기" }));
    expect(onSend).toHaveBeenCalledTimes(1);
  });
});

describe("AiSettings (U2)", () => {
  it("saves from the clipboard and says whether it was emptied; a refusal shows its line", async () => {
    const user = userEvent.setup();
    const onSave = vi.fn().mockResolvedValueOnce(true).mockRejectedValueOnce("API 키가 맞지 않습니다.");
    render(
      <AiSettings
        status={{ has_key: false, model: "gemini-3.8-flash", key_unreadable: false }}
        onSave={onSave}
        onDelete={vi.fn()}
        onClose={vi.fn()}
      />,
    );
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "닫기" }));
    expect((screen.getByRole("button", { name: "키 지우기" }) as HTMLButtonElement).disabled).toBe(true);
    await user.click(screen.getByRole("button", { name: "클립보드의 키 저장" }));
    expect(await screen.findByText("키를 저장하고 클립보드를 비웠습니다.")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "클립보드의 키 저장" }));
    expect(await screen.findByText("API 키가 맞지 않습니다.")).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
  });
});

describe("AiBar", () => {
  it("a disabled button says why and does nothing; a run shows progress and [취소]", async () => {
    const user = userEvent.setup();
    const onStart = vi.fn();
    const onCancel = vi.fn();
    const { rerender } = render(
      <AiBar button={{ label: "AI로 판정 (2개)", disabled: NO_KEY_TOOLTIP }} progress={null} line={null} onStart={onStart} onCancel={onCancel} />,
    );
    await user.click(screen.getByRole("button", { name: "AI로 판정 (2개)" }));
    expect(onStart).not.toHaveBeenCalled();
    expect(screen.getByText(NO_KEY_TOOLTIP)).toBeTruthy();
    rerender(<AiBar button={{ label: "AI로 판정 (2개)" }} progress="AI 판정 중 (1/3)" line={null} onStart={onStart} onCancel={onCancel} />);
    expect(screen.getByRole("status").textContent).toBe("AI 판정 중 (1/3)");
    await user.click(screen.getByRole("button", { name: "취소" }));
    expect(onCancel).toHaveBeenCalledTimes(1);
  });
});

describe("AiResults", () => {
  it("shows what the AI said per row, starts on [닫기], [표에서 보기] names the row", async () => {
    const user = userEvent.setup();
    const onShow = vi.fn();
    const onClose = vi.fn();
    const rows = [
      makeNode({
        id: 4,
        name: "ShaderCache",
        path: "C:\\Users\\me\\Games\\ShaderCache",
        tree_bytes: 3 * 2 ** 30,
        verdict: makeVerdict({ source: "ai", grade: "safe", reason: "셰이더 캐시: 다시 만듭니다" }),
        ai: { name: "셰이더 캐시", restore_hint: "게임이 다시 만듭니다", confidence: 0.91 },
      }),
    ];
    render(<AiResults rows={rows} bytes={3 * 2 ** 30} onShow={onShow} onClose={onClose} />);
    expect(screen.getByRole("heading").textContent).toBe("AI 판정 결과 1개 (3.0 GB)");
    expect(screen.getByText(AI_WARNING_LINE)).toBeTruthy();
    expect(screen.getByText("셰이더 캐시: 다시 만듭니다")).toBeTruthy();
    expect(screen.getByText("게임이 다시 만듭니다")).toBeTruthy();
    expect(screen.getByText("91%")).toBeTruthy();
    expect(screen.getByText("AI")).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "닫기" }));
    await user.click(screen.getByRole("button", { name: "표에서 보기" }));
    expect(onShow).toHaveBeenCalledWith(4);
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("the bar offers [결과 보기] only when rows were judged", async () => {
    const user = userEvent.setup();
    const onOpen = vi.fn();
    const { rerender } = render(<AiBar button={{ label: "AI로 판정" }} progress={null} line={null} onStart={vi.fn()} onCancel={vi.fn()} />);
    expect(screen.queryByRole("button", { name: /결과 보기/ })).toBeNull();
    rerender(
      <AiBar button={{ label: "AI로 판정" }} progress={null} line={null} results={{ count: 22, onOpen }} onStart={vi.fn()} onCancel={vi.fn()} />,
    );
    await user.click(screen.getByRole("button", { name: "결과 보기 (22개)" }));
    expect(onOpen).toHaveBeenCalledTimes(1);
  });
});

describe("WarningModal on an AI row (E2)", () => {
  it("says the AI judged it, with its source and restore hint", () => {
    const node = makeNode({
      id: 1,
      verdict: makeVerdict({ source: "ai", grade: "safe", reason: "게임 캐시: 다시 받는 파일" }),
      ai: { name: "게임 캐시", restore_hint: "런처가 다시 받습니다", confidence: 0.95, cached_days: 2 },
    });
    render(<WarningModal node={node} nodes={[node]} kind="normal" rulesFailed={false} onCancel={vi.fn()} onConfirm={vi.fn()} />);
    expect(screen.getByRole("heading").textContent).toBe("AI가 판정한 폴더입니다");
    expect(screen.getByText(AI_WARNING_LINE)).toBeTruthy();
    expect(screen.getByText("AI(기록, 2일 전)")).toBeTruthy();
    expect(screen.getByText("런처가 다시 받습니다")).toBeTruthy();
    // Audit M5 P-4: an AI row asks every time, so no "다시 묻지 않기".
    expect(screen.queryByText("이번 스캔 동안 다시 묻지 않기")).toBeNull();
  });

  it("names the folder the AI called user data inside (audit M5 P-2)", async () => {
    const user = userEvent.setup();
    const parent = makeNode({ id: 1, verdict: makeVerdict({ source: "ai", grade: "safe", reason: "빌드: 다시 만듦" }) });
    const photos = makeNode({
      id: 2,
      parent_id: 1,
      path: "C:\\work\\RAW",
      verdict: makeVerdict({ source: "ai", grade: "user_data" }),
    });
    const onConfirm = vi.fn();
    render(<WarningModal node={parent} nodes={[parent, photos]} kind="strong" rulesFailed={false} onCancel={vi.fn()} onConfirm={onConfirm} />);
    expect(screen.getByText("안에 AI가 사용자 데이터로 본 폴더가 있습니다: C:\\work\\RAW")).toBeTruthy();
    const select = screen.getByRole("button", { name: "선택" }) as HTMLButtonElement;
    expect(select.disabled).toBe(true);
    await user.click(screen.getByRole("checkbox"));
    await user.click(select);
    expect(onConfirm).toHaveBeenCalledWith(false);
  });
});
