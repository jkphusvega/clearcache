// The M4 dialogs (plan "7. 화면"), all on the one shell (`Dialog`): focus starts on the button
// that changes nothing, Esc is that button.
// - Quarantine: a plain confirmation. Each row's warning was already given when it was picked.
// - Purge: the strong form. The list of what goes, its total, and "되돌릴 수 없습니다. 이
//   항목을 확인했습니다" must be ticked before [완전 삭제] turns on. No typing a folder name: a
//   long list could not use it.
// - Restore conflict: keep what is there and purge the copy / restore side by side / cancel.
//   Nothing is ever replaced.
// - Another place: the original place cannot take it, with the reason, and [다른 위치 고르기].
import { useRef, useState } from "react";
import type { EntryView } from "../types";
import { formatBytes } from "../lib/format";
import { confirmQuarantineText, entryBytes, entryPath, QUARANTINE_NOTE } from "../lib/quarantine";
import { Dialog, PRIMARY, SECONDARY } from "./Dialog";

export function ConfirmQuarantine({ count, onCancel, onConfirm }: { count: number; onCancel: () => void; onConfirm: () => void }) {
  const cancel = useRef<HTMLButtonElement>(null);
  return (
    <Dialog title="격리함으로 옮기기" initialFocus={cancel} onCancel={onCancel}>
      <p className="mt-3 text-sm text-fg-body">{confirmQuarantineText(count)}</p>
      <p className="mt-2 text-xs text-fg-secondary">{QUARANTINE_NOTE}</p>
      <div className="mt-4 flex justify-end gap-2">
        <button ref={cancel} type="button" onClick={onCancel} className={SECONDARY}>
          취소
        </button>
        <button type="button" onClick={onConfirm} className={PRIMARY}>
          옮기기
        </button>
      </div>
    </Dialog>
  );
}

export function ConfirmPurge({ entries, onCancel, onConfirm }: { entries: EntryView[]; onCancel: () => void; onConfirm: () => void }) {
  const cancel = useRef<HTMLButtonElement>(null);
  const [checked, setChecked] = useState(false);
  const total = entries.reduce((s, e) => s + entryBytes(e), 0);
  return (
    <Dialog title={`격리함에서 ${entries.length}개 항목을 완전히 지웁니다`} banner="되돌릴 수 없습니다" initialFocus={cancel} onCancel={onCancel}>
      <ul aria-label="지울 항목" className="mt-3 max-h-60 overflow-auto rounded border border-line text-xs">
        {entries.map((e) => (
          <li key={e.id} className="flex justify-between gap-3 border-b border-line-subtle px-2.5 py-1.5 last:border-b-0">
            <span className="break-all text-fg-body">{entryPath(e)}</span>
            <span className="shrink-0 tabular-nums text-fg-body">{formatBytes(entryBytes(e))}</span>
          </li>
        ))}
      </ul>
      <p className="mt-2 text-right text-xs tabular-nums text-fg-secondary">합계 {formatBytes(total)}</p>
      <label className="mt-3 flex items-center gap-2 text-xs text-fg-body">
        <input type="checkbox" checked={checked} onChange={(e) => setChecked(e.target.checked)} />
        되돌릴 수 없습니다. 이 항목을 확인했습니다
      </label>
      <div className="mt-4 flex justify-end gap-2">
        <button ref={cancel} type="button" onClick={onCancel} className={SECONDARY}>
          취소
        </button>
        <button type="button" disabled={!checked} onClick={onConfirm} className={PRIMARY}>
          완전 삭제
        </button>
      </div>
    </Dialog>
  );
}

interface ConflictProps {
  entry: EntryView;
  name: string;
  onCancel: () => void;
  onSideBySide: () => void;
  onPurgeCopy: () => void;
}

export function RestoreConflict({ entry, name, onCancel, onSideBySide, onPurgeCopy }: ConflictProps) {
  const cancel = useRef<HTMLButtonElement>(null);
  return (
    <Dialog title="같은 이름이 이미 있습니다" initialFocus={cancel} onCancel={onCancel}>
      <p className="mt-3 break-all text-sm text-fg-body">
        원래 위치에 &lsquo;{name}&rsquo;이(가) 이미 있습니다. 덮어쓰지 않습니다.
      </p>
      <p className="mt-1 break-all text-xs text-fg-muted">{entry.original_path}</p>
      <p className="mt-2 text-xs text-fg-secondary">나란히 복원하면 &lsquo;이름 (restored)&rsquo;로 둡니다.</p>
      <div className="mt-4 flex flex-wrap justify-end gap-2">
        <button ref={cancel} type="button" onClick={onCancel} className={SECONDARY}>
          취소
        </button>
        <button type="button" onClick={onPurgeCopy} className={SECONDARY}>
          기존 것 유지하고 격리본 완전 삭제
        </button>
        <button type="button" onClick={onSideBySide} className={PRIMARY}>
          나란히 복원
        </button>
      </div>
    </Dialog>
  );
}

export function RestoreElsewhere({ entry, why, onCancel, onPick }: { entry: EntryView; why: string; onCancel: () => void; onPick: () => void }) {
  const cancel = useRef<HTMLButtonElement>(null);
  return (
    <Dialog title="원래 위치에 복원할 수 없습니다" initialFocus={cancel} onCancel={onCancel}>
      <p className="mt-3 text-sm text-fg-body">{why}</p>
      <p className="mt-1 break-all text-xs text-fg-muted">{entry.original_path}</p>
      <div className="mt-4 flex justify-end gap-2">
        <button ref={cancel} type="button" onClick={onCancel} className={SECONDARY}>
          취소
        </button>
        <button type="button" onClick={onPick} className={PRIMARY}>
          다른 위치 고르기
        </button>
      </div>
    </Dialog>
  );
}
