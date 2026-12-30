// A quarantine job on the scan screen (plan "7. 화면"): the progress line with [중지] (the item
// being moved finishes, the next does not start), then the result groups: what moved, and what
// stayed by reason, each with its paths.
import type { QuarantineSummary } from "../types";
import { formatBytes } from "../lib/format";
import { jobResult } from "../lib/quarantine";
import { SECONDARY } from "./Dialog";

export function QuarantineProgress({ done, rows, stopping, onStop }: { done: number; rows: number; stopping: boolean; onStop: () => void }) {
  return (
    <div className="flex items-center justify-between gap-4 border-b border-line bg-surface px-6 py-2 text-sm" role="status" aria-busy="true">
      <p className="tabular-nums text-busy">
        격리함으로 옮기는 중 · {done}개 끝남 (고른 행 {rows}개){stopping && " · 지금 항목까지 옮기고 멈춥니다"}
      </p>
      <button type="button" disabled={stopping} onClick={onStop} className={SECONDARY}>
        중지
      </button>
    </div>
  );
}

export function QuarantineResult({ summary, onClose }: { summary: QuarantineSummary; onClose: () => void }) {
  const r = jobResult(summary.items);
  const expect =
    summary.exclusive_bytes > 0 || summary.unverified_bytes > 0
      ? ` · 비우면 예상 ${formatBytes(summary.exclusive_bytes)}${summary.unverified_bytes > 0 ? ` + 미검증 ${formatBytes(summary.unverified_bytes)} (최대치)` : ""}`
      : "";
  return (
    <section aria-label="격리 결과" className="mb-3 rounded border border-line bg-surface px-3 py-2 text-xs text-fg-body">
      <div className="flex items-start justify-between gap-3">
        <p className="tabular-nums" role="status">
          <span className="font-medium">격리함으로 {r.moved}개 옮김</span>
          {r.moved > 0 && ` (${formatBytes(r.movedBytes)}) · 지금 확보 0${expect}`}
          {r.skipped.length > 0 && ` · 옮기지 않음 ${r.skipped.reduce((s, g) => s + g.paths.length, 0)}개`}
          {summary.cancelled && " · 중지했습니다"}
        </p>
        <button type="button" onClick={onClose} className="shrink-0 rounded px-1 text-fg-muted hover:text-fg focus-visible:outline-2 focus-visible:outline-focus">
          닫기
        </button>
      </div>
      {summary.stopped && (
        <p className="mt-1.5 rounded border border-error-border bg-error-bg px-2 py-1 text-error-fg">
          기록을 쓰지 못해 작업을 멈췄습니다: {summary.stopped}. 격리함 화면에서 상태를 확인하세요.
        </p>
      )}
      {r.skipped.map((g) => (
        <details key={g.reason} className="mt-1.5">
          <summary className="cursor-pointer text-fg-body">
            {g.reason} · {g.paths.length}개
          </summary>
          <ul className="mt-1 space-y-0.5 pl-4 text-fg-muted">
            {g.paths.map((p) => (
              <li key={p} className="break-all">
                {p}
              </li>
            ))}
          </ul>
        </details>
      ))}
    </section>
  );
}
