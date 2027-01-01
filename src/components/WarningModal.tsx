// The warning before checking "모름" or user data (design review 3A, 6A). Checking moves
// nothing; the dialog says so. Two kinds:
// - normal: "모름", or user data by a rule (e.g. Downloads). [취소] [선택] and "이번 스캔 동안
//   다시 묻지 않기".
// - strong: user data fixed by a safety rule (Documents, a repository root…). [선택] only after
//   "이 폴더 안의 파일을 직접 확인했습니다"; asked every time. A rule folder with someone's git
//   repository inside (Q3) gets this one too, naming where the repository is.
// Focus starts on [취소], Tab stays inside, Esc is [취소], and focus goes back to the box that
// opened it however the dialog closes (`Dialog`). Both kinds add that quarantine can be undone
// from the quarantine (M4 3A).
// M4b: a row with an app data note shows the note and the save hint, and never offers "다시 묻지
// 않기" (audit P-2). Save-like files make it the strong kind, naming them. A vendor row shows what
// it would take along, a row inside a noted unit shows that unit's note (M4b audit P-2).
// M5: an AI row says the AI judged it, with its source and restore hint, and never offers "다시
// 묻지 않기" (audit P-4). A row holding a folder the AI called user data is the strong kind,
// naming that folder (audit P-2).
import { useRef, useState } from "react";
import type { FlatNode } from "../types";
import { formatBytes, formatDate } from "../lib/format";
import { reasonLine } from "../lib/grade";
import { appLinkLine, noteAbove, PLAYER_PREFS_HINT, SAVE_HINT, saveText, vendorDetail, vendorSaveText } from "../lib/apps";
import { alwaysAsks } from "../lib/selection";
import { RESTORABLE_LINE } from "../lib/quarantine";
import { AI_WARNING_LINE, aiSourceLabel, aiUserDataInside } from "../lib/ai";
import { Dialog, PRIMARY, SECONDARY } from "./Dialog";

interface Props {
  node: FlatNode;
  /** The scan's rows, to find the noted folder a row lies in. */
  nodes: readonly FlatNode[];
  kind: "normal" | "strong";
  rulesFailed: boolean;
  onCancel: () => void;
  /** `dontAsk`: the normal dialog's "이번 스캔 동안 다시 묻지 않기". */
  onConfirm: (dontAsk: boolean) => void;
}

export function WarningModal({ node, nodes, kind, rulesFailed, onCancel, onConfirm }: Props) {
  const cancel = useRef<HTMLButtonElement>(null);
  const [confirmed, setConfirmed] = useState(false);
  const [dontAsk, setDontAsk] = useState(false);

  const v = node.verdict;
  const repo = node.repo_inside;
  const above = noteAbove(nodes, node);
  const link = node.app_link ?? above?.app_link;
  const vendor = node.app_vendor;
  const saves = saveText(link) ?? vendorSaveText(vendor);
  const inner = aiUserDataInside(nodes, node);
  const title =
    repo != null
      ? "안에 git 저장소가 있는 폴더입니다"
      : saves != null
        ? "세이브로 보이는 파일이 있는 앱 데이터입니다"
        : link?.state === "no_trace"
          ? "설치 흔적을 찾지 못한 앱 데이터입니다"
          : vendor
            ? "여러 앱의 데이터가 든 회사 폴더입니다"
            : v?.source === "ai"
              ? "AI가 판정한 폴더입니다"
              : inner != null
                ? "안에 사용자 데이터가 있는 폴더입니다"
                : kind === "strong" || v?.grade === "user_data"
              ? "사용자 데이터로 판정된 폴더입니다"
              : "ClearCache가 판단하지 못한 폴더입니다";
  const aboveName = above?.path.split("\\").pop();
  const reason = node.app_link
    ? appLinkLine(node.app_link)
    : above?.app_link
      ? `${aboveName}의 데이터입니다. ${appLinkLine(above.app_link)}`
      : vendor
        ? vendorDetail(vendor)
        : v
          ? reasonLine(v, rulesFailed)
          : "—";
  const noTrace = link?.state === "no_trace" || (vendor?.no_trace ?? 0) > 0;
  const banner =
    kind !== "strong"
      ? undefined
      : repo != null
        ? `안에 git 저장소가 있습니다: ${repo}`
        : saves != null
          ? `${saves}. 지우면 다시 설치해도 이어서 할 수 없습니다`
          : inner != null
            ? `안에 AI가 사용자 데이터로 본 폴더가 있습니다: ${inner.path}`
            : "사용자 데이터로 고정된 폴더입니다";
  const exts = node.top_exts.map((e) => `${e.ext} ${formatBytes(e.bytes)}`).join(", ");
  const canSelect = kind === "normal" || confirmed;

  return (
    <Dialog
      title={title}
      banner={banner}
      initialFocus={cancel}
      onCancel={onCancel}
    >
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
        <dd className="text-fg-body">{reason}</dd>
        {v?.source === "ai" && (
          <>
            <dt className="text-fg-muted">판정</dt>
            <dd className="text-fg-body">{aiSourceLabel(node.ai)}</dd>
            {node.ai?.restore_hint && (
              <>
                <dt className="text-fg-muted">복구 방법</dt>
                <dd className="text-fg-body">{node.ai.restore_hint}</dd>
              </>
            )}
          </>
        )}
      </dl>
      {v?.source === "ai" && <p className="mt-3 text-xs font-medium text-warn-fg">{AI_WARNING_LINE}</p>}
      {(link || vendor) && saves == null && <p className="mt-3 text-xs text-fg-secondary">{SAVE_HINT}</p>}
      {noTrace && <p className="mt-2 text-xs text-fg-secondary">{PLAYER_PREFS_HINT}</p>}
      <p className="mt-3 text-xs text-fg-secondary">
        고르기만 해서는 아무것도 옮겨지지 않습니다. {RESTORABLE_LINE}
      </p>
      {kind === "strong" ? (
        <label className="mt-3 flex items-center gap-2 text-xs text-fg-body">
          <input type="checkbox" checked={confirmed} onChange={(e) => setConfirmed(e.target.checked)} />이 폴더 안의 파일을 직접
          확인했습니다
        </label>
      ) : alwaysAsks(node, nodes) ? null : (
        <label className="mt-3 flex items-center gap-2 text-xs text-fg-body">
          <input type="checkbox" checked={dontAsk} onChange={(e) => setDontAsk(e.target.checked)} />
          이번 스캔 동안 다시 묻지 않기
        </label>
      )}
      <div className="mt-4 flex justify-end gap-2">
        <button ref={cancel} type="button" onClick={onCancel} className={SECONDARY}>
          취소
        </button>
        <button type="button" disabled={!canSelect} onClick={() => onConfirm(kind === "normal" && dontAsk)} className={PRIMARY}>
          선택
        </button>
      </div>
    </Dialog>
  );
}
