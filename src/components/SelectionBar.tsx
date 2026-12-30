// The selection bar (design review 1D): fixed under the table, above the scan footer. It is the
// only place that talks about "확보" (DESIGN.md). Its height stays the same with nothing
// selected, so the table does not jump. The right side holds M4's quarantine button, the reminder
// that quarantining frees nothing yet, and how much the quarantine still takes (7A).
import type { SelectionIndex } from "../lib/selection";
import { autoNoticeText, selectionBarText } from "../lib/selection";
import { QUARANTINE_NOTE, takingText, type ButtonState } from "../lib/quarantine";
import { Tooltip } from "./Tooltip";

interface Props {
  selection: SelectionIndex;
  readOnly: boolean;
  onClearAuto: () => void;
  /** [선택 모두 해제]: every checked row, the user's own too. */
  onClearAll: () => void;
  /** M4: the button's label and, when off, why. */
  quarantine: ButtonState;
  /** `null` when the records were not read. */
  takingBytes: number | null;
  onQuarantine: () => void;
  onOpenQuarantine: () => void;
}

const LINK = "rounded underline hover:text-fg focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus";

export function SelectionBar({ selection, readOnly, onClearAuto, onClearAll, quarantine, takingBytes, onQuarantine, onOpenQuarantine }: Props) {
  const t = selectionBarText(selection.total, readOnly);
  const notice = !readOnly && selection.autoNotice && selection.autoCount > 0;
  const any = !readOnly && selection.total.selected + selection.total.calculating > 0;
  const clearAll = (
    <button type="button" onClick={onClearAll} className={LINK}>
      선택 모두 해제
    </button>
  );
  const off = quarantine.disabled;
  const button = (
    // aria-disabled, not disabled: it stays focusable so its reason can be read (DESIGN.md 키보드).
    <button
      type="button"
      aria-disabled={off ? "true" : undefined}
      onClick={() => {
        if (!off) onQuarantine();
      }}
      className={`shrink-0 rounded-md px-3.5 py-1.5 text-sm font-medium focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus ${
        off ? "cursor-default bg-primary-disabled text-fg-on-primary" : "bg-primary text-fg-on-primary hover:bg-primary-hover"
      }`}
    >
      {quarantine.label}
    </button>
  );
  return (
    <section aria-label="선택 합계" className="flex min-h-14 items-center justify-between gap-4 border-t border-line bg-surface px-6 py-2">
      <div className="min-w-0" role="status">
        <p className={`text-sm tabular-nums ${t.empty ? "text-fg-muted" : "font-medium text-fg"}`}>{t.main}</p>
        {notice ? (
          <p className="mt-0.5 text-xs text-fg-secondary">
            {autoNoticeText(selection.autoCount)} ·{" "}
            <button type="button" onClick={onClearAuto} className={LINK}>
              미리 고른 것 해제
            </button>{" "}
            · {clearAll}
          </p>
        ) : (
          any && <p className="mt-0.5 text-xs text-fg-secondary">{clearAll}</p>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-3">
        <div className="max-w-72 text-right text-xs text-fg-secondary">
          <p>{QUARANTINE_NOTE}</p>
          <button type="button" onClick={onOpenQuarantine} className={`${LINK} tabular-nums`}>
            {takingText(takingBytes)}
          </button>
        </div>
        {off ? <Tooltip content={off}>{button}</Tooltip> : button}
      </div>
    </section>
  );
}
