// The warning before checking "모름" or user data (design review 3A, 6A). Checking moves
// nothing; the dialog says so. Two kinds:
// - normal: "모름", or user data by a rule (e.g. Downloads). [취소] [선택] and "이번 스캔 동안
//   다시 묻지 않기".
// - strong: user data fixed by a safety rule (Documents, a repository root…). [선택] only after
//   "이 폴더 안의 파일을 직접 확인했습니다"; asked every time. A rule folder with someone's git
//   repository inside (Q3) gets this one too, naming where the repository is.
// Focus starts on [취소], Tab stays inside, Esc is [취소], and focus goes back to the box that
// opened it however the dialog closes.
import { useEffect, useId, useRef, useState } from "react";
import type { FlatNode } from "../types";
import { formatBytes, formatDate } from "../lib/format";
import { reasonLine } from "../lib/grade";

interface Props {
  node: FlatNode;
  kind: "normal" | "strong";
  rulesFailed: boolean;
  onCancel: () => void;
  /** `dontAsk`: the normal dialog's "이번 스캔 동안 다시 묻지 않기". */
  onConfirm: (dontAsk: boolean) => void;
}

const BUTTON =
  "rounded-md px-3.5 py-1.5 text-sm font-medium focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus";

export function WarningModal({ node, kind, rulesFailed, onCancel, onConfirm }: Props) {
  const titleId = useId();
  const box = useRef<HTMLDivElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const [confirmed, setConfirmed] = useState(false);
  const [dontAsk, setDontAsk] = useState(false);

  useEffect(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    cancel.current?.focus();
    // Focus that leaves the dialog (a click on the backdrop, then Tab) comes back to it: Tab
    // stays inside (6A, audit note 5).
    const keep = (e: FocusEvent) => {
      if (box.current && e.target instanceof Node && !box.current.contains(e.target)) cancel.current?.focus();
    };
    document.addEventListener("focusin", keep);
    return () => {
      document.removeEventListener("focusin", keep);
      opener?.focus();
    };
  }, []);

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      onCancel();
      return;
    }
    if (e.key !== "Tab" || !box.current) return;
    const items = [...box.current.querySelectorAll<HTMLElement>("button:not([disabled]), input:not([disabled])")];
    if (items.length === 0) return;
    const first = items[0];
    const last = items[items.length - 1];
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  };

  const v = node.verdict;
  const repo = node.repo_inside;
  const title =
    repo != null
      ? "안에 git 저장소가 있는 폴더입니다"
      : kind === "strong" || v?.grade === "user_data"
        ? "사용자 데이터로 판정된 폴더입니다"
        : "ClearCache가 판단하지 못한 폴더입니다";
  const exts = node.top_exts.map((e) => `${e.ext} ${formatBytes(e.bytes)}`).join(", ");
  const canSelect = kind === "normal" || confirmed;

  return (
    <div className="fixed inset-0 z-40 flex items-center justify-center bg-fg/30 p-6">
      <div
        ref={box}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onKeyDown={onKeyDown}
        className="w-full max-w-lg rounded-lg border border-line bg-surface p-5 text-sm text-fg shadow-lg"
      >
        {kind === "strong" && (
          <p className="mb-2 rounded border border-warn-border bg-warn-bg px-2.5 py-1.5 text-xs font-medium text-warn-fg">
            {repo != null ? `안에 git 저장소가 있습니다: ${repo}` : "사용자 데이터로 고정된 폴더입니다"}
          </p>
        )}
        <h2 id={titleId} className="text-base font-semibold">
          {title}
        </h2>
        <dl className="mt-3 grid grid-cols-[6rem_1fr] gap-x-3 gap-y-1 text-xs">
          <dt className="text-fg-muted">경로</dt>
          <dd className="break-all text-fg-body">{node.path}</dd>
          <dt className="text-fg-muted">크기</dt>
          <dd className="tabular-nums text-fg-body">{formatBytes(node.tree_bytes)}</dd>
          <dt className="text-fg-muted">확장자 상위</dt>
          <dd className="text-fg-body">{exts || "—"}</dd>
          <dt className="text-fg-muted">마지막 수정일</dt>
          <dd className="tabular-nums text-fg-body">{formatDate(node.last_modified)}</dd>
          <dt className="text-fg-muted">근거</dt>
          <dd className="text-fg-body">{v ? reasonLine(v, rulesFailed) : "—"}</dd>
        </dl>
        <p className="mt-3 text-xs text-fg-secondary">고르기만 해서는 아무것도 옮겨지지 않습니다.</p>
        {kind === "strong" ? (
          <label className="mt-3 flex items-center gap-2 text-xs text-fg-body">
            <input type="checkbox" checked={confirmed} onChange={(e) => setConfirmed(e.target.checked)} />이 폴더 안의 파일을 직접
            확인했습니다
          </label>
        ) : (
          <label className="mt-3 flex items-center gap-2 text-xs text-fg-body">
            <input type="checkbox" checked={dontAsk} onChange={(e) => setDontAsk(e.target.checked)} />
            이번 스캔 동안 다시 묻지 않기
          </label>
        )}
        <div className="mt-4 flex justify-end gap-2">
          <button ref={cancel} type="button" onClick={onCancel} className={`${BUTTON} border border-line-control bg-surface text-fg-body hover:bg-control-hover`}>
            취소
          </button>
          <button
            type="button"
            disabled={!canSelect}
            onClick={() => onConfirm(kind === "normal" && dontAsk)}
            className={`${BUTTON} bg-primary text-fg-on-primary hover:bg-primary-hover disabled:bg-primary-disabled`}
          >
            선택
          </button>
        </div>
      </div>
    </div>
  );
}
