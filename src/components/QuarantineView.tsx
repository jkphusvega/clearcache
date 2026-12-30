// The quarantine screen (plan "7. 화면"): what is held, with its state, per-row [복원] and
// [완전 삭제], several picked for one [완전 삭제], and the receipts. Rust keeps the records; the
// screen sends record ids only. Nothing here moves or deletes before a dialog says what.
import { useMemo, useState } from "react";
import type { EntryView, Overview } from "../types";
import { formatBytes, formatDate, formatExactBytes } from "../lib/format";
import { canPurge, canRestore, entryBytes, entryPath, RECEIPT_CAUTION, receiptLine, statusText } from "../lib/quarantine";
import { PathText } from "./PathText";
import { Tooltip } from "./Tooltip";
import { SECONDARY } from "./Dialog";

interface Props {
  overview: Overview;
  /** A job runs (or the app may not change the disk): every action is off. */
  locked: boolean;
  onRestore: (e: EntryView) => void;
  onPurge: (entries: EntryView[]) => void;
}

const SMALL = "rounded-md border border-line-control bg-surface px-2.5 py-1 text-xs font-medium text-fg-body hover:bg-control-hover disabled:text-fg-faint disabled:hover:bg-surface focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus";

export function QuarantineView({ overview, locked, onRestore, onPurge }: Props) {
  const [picked, setPicked] = useState<ReadonlySet<number>>(new Set());
  const purgeable = useMemo(() => overview.entries.filter(canPurge), [overview.entries]);
  // Picks of entries that are gone or no longer purgeable drop out by themselves.
  const chosen = purgeable.filter((e) => picked.has(e.id));
  const all = purgeable.length > 0 && chosen.length === purgeable.length;

  const flip = (id: number) =>
    setPicked((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
      <div className="flex items-center justify-between gap-3">
        <p className="text-sm text-fg-body" role="status">
          {overview.blocked
            ? "격리함 기록을 읽지 않아 항목을 보여 줄 수 없습니다."
            : overview.entries.length === 0
            ? "격리함이 비어 있습니다."
            : `${overview.entries.length}개 항목 · ${formatBytes(overview.taking_bytes)} 차지 중`}
        </p>
        <button type="button" disabled={locked || chosen.length === 0} onClick={() => onPurge(chosen)} className={SECONDARY}>
          {chosen.length > 0 ? `고른 ${chosen.length}개 완전 삭제` : "고른 항목 완전 삭제"}
        </button>
      </div>

      <div className="min-h-0 flex-1 overflow-auto rounded-lg border border-line bg-surface">
        <table className="w-full table-fixed text-sm">
          <thead className="sticky top-0 bg-surface-sunken text-left text-xs text-fg-secondary">
            <tr>
              <th className="w-10 px-3 py-2">
                <input
                  type="checkbox"
                  aria-label="완전 삭제할 수 있는 항목 모두 고르기"
                  checked={all}
                  disabled={locked || purgeable.length === 0}
                  onChange={() => setPicked(all ? new Set() : new Set(purgeable.map((e) => e.id)))}
                />
              </th>
              <th className="px-3 py-2 font-medium">원래 경로</th>
              <th className="w-28 px-3 py-2 text-right font-medium">크기</th>
              <th className="w-28 px-3 py-2 font-medium">옮긴 날</th>
              <th className="w-48 px-3 py-2 font-medium">상태</th>
              <th className="w-44 px-3 py-2">
                <span className="sr-only">동작</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {overview.entries.map((e) => (
              <tr key={e.id} className="border-t border-line-subtle hover:bg-row-hover">
                <td className="px-3 py-2">
                  {canPurge(e) && (
                    <input
                      type="checkbox"
                      aria-label={`${entryPath(e)} 고르기`}
                      checked={picked.has(e.id)}
                      disabled={locked}
                      onChange={() => flip(e.id)}
                    />
                  )}
                </td>
                <td className="px-3 py-2">
                  <PathText path={entryPath(e)} />
                </td>
                <td className="px-3 py-2 text-right tabular-nums">
                  <Tooltip content={formatExactBytes(entryBytes(e))}>
                    <span tabIndex={0}>{formatBytes(entryBytes(e))}</span>
                  </Tooltip>
                </td>
                <td className="px-3 py-2 text-xs tabular-nums text-fg-muted">{e.moved_at > 0 ? formatDate(e.moved_at) : "—"}</td>
                <td className="px-3 py-2 text-xs text-fg-body">
                  {statusText(e)}
                  {e.note && <div className="mt-0.5 text-fg-muted">{e.note}</div>}
                </td>
                <td className="px-3 py-2">
                  <div className="flex justify-end gap-1.5">
                    {canRestore(e) && (
                      <button type="button" disabled={locked} onClick={() => onRestore(e)} className={SMALL}>
                        복원
                      </button>
                    )}
                    {canPurge(e) && (
                      <button type="button" disabled={locked} onClick={() => onPurge([e])} className={SMALL}>
                        완전 삭제
                      </button>
                    )}
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      {overview.receipts.length > 0 && (
        <section aria-label="영수증" className="max-h-48 shrink-0 overflow-auto rounded-lg border border-line bg-surface px-4 py-3">
          <h2 className="text-xs font-semibold text-fg-secondary">영수증</h2>
          <ul className="mt-1.5 space-y-1 text-xs">
            {overview.receipts.map((r) => {
              const l = receiptLine(r);
              return (
                <li key={r.id} className="tabular-nums text-fg-body">
                  {formatDate(r.at)} · 항목 {r.entry_ids.length}개 · {l.expected} · <span className="font-medium text-reclaim">{l.measured}</span>
                  {l.failed && ` · ${l.failed}`}
                </li>
              );
            })}
          </ul>
          <p className="mt-1.5 text-xs text-fg-muted">실측은 시작 전후 여유 공간의 차이입니다. {RECEIPT_CAUTION}.</p>
        </section>
      )}
    </div>
  );
}
