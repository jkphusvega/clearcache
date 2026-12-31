// M5 AI classifier on screen: the settings dialog (key status, save from the clipboard,
// delete), the preview of what [보내기] sends, and the line above the table with the button,
// the progress and the outcome. Every press sends ids, a generation or a preview number only;
// the key is read and written by Rust and never reaches the screen.
import { useRef, useState } from "react";
import type { AiPreview, AiStatus } from "../types";
import { formatBytes } from "../lib/format";
import {
  CLIPBOARD_HISTORY_LINE,
  FREE_TIER_LINE,
  KEY_HOW_LINE,
  SENT_LINE,
  keyStatusText,
  previewTitle,
  savedText,
  shareText,
  type AiButton,
} from "../lib/ai";
import { Dialog, PRIMARY, SECONDARY } from "./Dialog";

export function AiSettings({
  status,
  onSave,
  onDelete,
  onClose,
}: {
  status: AiStatus | null;
  /** Resolves to whether the clipboard was emptied; rejects with a fixed line. */
  onSave: () => Promise<boolean>;
  onDelete: () => Promise<void>;
  onClose: () => void;
}) {
  const close = useRef<HTMLButtonElement>(null);
  const [busy, setBusy] = useState(false);
  const [line, setLine] = useState<{ text: string; error: boolean } | null>(null);
  const run = async (f: () => Promise<string>) => {
    setBusy(true);
    setLine(null);
    try {
      setLine({ text: await f(), error: false });
    } catch (e) {
      setLine({ text: String(e), error: true });
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog title="설정 · AI 판정" initialFocus={close} onCancel={onClose}>
      <dl className="mt-3 grid grid-cols-[6rem_1fr] gap-x-3 gap-y-1 text-xs">
        <dt className="text-fg-muted">모델</dt>
        <dd className="text-fg-body">{status?.model ?? "—"}</dd>
        <dt className="text-fg-muted">API 키</dt>
        <dd className="text-fg-body">{keyStatusText(status)}</dd>
      </dl>
      <p className="mt-3 text-xs text-fg-secondary">{KEY_HOW_LINE}</p>
      <p className="mt-2 text-xs text-fg-secondary">{CLIPBOARD_HISTORY_LINE}</p>
      <p className="mt-2 text-xs text-fg-secondary">{FREE_TIER_LINE}</p>
      {line && (
        <p className={`mt-3 text-xs ${line.error ? "text-warn-fg" : "text-fg-body"}`} role="status">
          {line.text}
        </p>
      )}
      <div className="mt-4 flex justify-end gap-2">
        <button
          type="button"
          disabled={busy || !status?.has_key}
          onClick={() => run(async () => (await onDelete(), "키를 지웠습니다."))}
          className={SECONDARY}
        >
          키 지우기
        </button>
        <button type="button" disabled={busy} onClick={() => run(async () => savedText(await onSave()))} className={PRIMARY}>
          {busy ? "확인 중…" : "클립보드의 키 저장"}
        </button>
        <button ref={close} type="button" onClick={onClose} className={SECONDARY}>
          닫기
        </button>
      </div>
    </Dialog>
  );
}

/** Exactly the items [보내기] sends (D8): Rust keeps this preview under `preview.seq`. */
export function AiPreviewDialog({
  preview,
  onCancel,
  onSend,
}: {
  preview: AiPreview;
  onCancel: () => void;
  onSend: () => void;
}) {
  const cancel = useRef<HTMLButtonElement>(null);
  const bytes = preview.items.reduce((s, i) => s + i.size_bytes, 0);
  return (
    <Dialog title={previewTitle(preview.items.length, bytes)} initialFocus={cancel} onCancel={onCancel} wide>
      <p className="mt-2 text-xs text-fg-secondary">
        {preview.model}에 {preview.batches}번에 나눠 보냅니다. {SENT_LINE}
      </p>
      <p className="mt-1 text-xs font-medium text-warn-fg">{FREE_TIER_LINE}</p>
      <div className="mt-3 min-h-0 flex-1 overflow-auto rounded border border-line">
        <table className="w-full text-left text-xs">
          <thead className="sticky top-0 bg-surface-sunken text-fg-muted">
            <tr>
              <th className="px-2 py-1 font-medium">경로</th>
              <th className="px-2 py-1 text-right font-medium">크기</th>
              <th className="px-2 py-1 text-right font-medium">파일 수</th>
              <th className="px-2 py-1 font-medium">확장자</th>
              <th className="px-2 py-1 font-medium">수정일</th>
              <th className="px-2 py-1 font-medium">하위 폴더</th>
            </tr>
          </thead>
          <tbody>
            {preview.items.map((i) => (
              <tr key={i.id} className="border-t border-line align-top">
                <td className="break-all px-2 py-1 text-fg-body">{i.path}</td>
                <td className="whitespace-nowrap px-2 py-1 text-right tabular-nums">{formatBytes(i.size_bytes)}</td>
                <td className="px-2 py-1 text-right tabular-nums">{i.files.toLocaleString("ko-KR")}</td>
                <td className="px-2 py-1">{shareText(i.top_exts)}</td>
                <td className="whitespace-nowrap px-2 py-1 tabular-nums">{i.last_modified || "—"}</td>
                <td className="break-all px-2 py-1">{i.subfolders.join(", ") || "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <div className="mt-4 flex justify-end gap-2">
        <button ref={cancel} type="button" onClick={onCancel} className={SECONDARY}>
          취소
        </button>
        <button type="button" onClick={onSend} className={PRIMARY}>
          보내기
        </button>
      </div>
    </Dialog>
  );
}

/** Above the table: [AI로 판정 (N개)], or the run's progress with [취소], then its outcome. */
export function AiBar({
  button,
  progress,
  line,
  onStart,
  onCancel,
}: {
  button: AiButton;
  /** "AI 판정 중 (N/M)" while a run goes on. */
  progress: string | null;
  line: { text: string; error: boolean } | null;
  onStart: () => void;
  onCancel: () => void;
}) {
  return (
    <div className="mb-3 flex flex-wrap items-center gap-3 text-xs">
      {progress ? (
        <>
          <span className="tabular-nums text-busy" role="status" aria-busy="true">
            {progress}
          </span>
          <button type="button" onClick={onCancel} className={`${SECONDARY} !px-2.5 !py-1 !text-xs`}>
            취소
          </button>
        </>
      ) : (
        <button
          type="button"
          onClick={button.disabled ? undefined : onStart}
          aria-disabled={button.disabled != null}
          title={button.disabled}
          className={`${SECONDARY} !px-2.5 !py-1 !text-xs ${button.disabled ? "cursor-not-allowed text-fg-faint" : ""}`}
        >
          {button.label}
        </button>
      )}
      {!progress && button.disabled && <span className="text-fg-muted">{button.disabled}</span>}
      {line && (
        <span className={line.error ? "text-warn-fg" : "text-fg-secondary"} role="status">
          {line.text}
        </span>
      )}
    </div>
  );
}
