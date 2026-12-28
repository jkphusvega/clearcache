// The selection bar (design review 1D): fixed under the table, above the scan footer. It is the
// only place that talks about "확보" (DESIGN.md). Its height stays the same with nothing
// selected, so the table does not jump. The right side is kept free for M4's quarantine button.
import type { SelectionIndex } from "../lib/selection";
import { autoNoticeText, selectionBarText } from "../lib/selection";

interface Props {
  selection: SelectionIndex;
  readOnly: boolean;
  onClearAuto: () => void;
}

export function SelectionBar({ selection, readOnly, onClearAuto }: Props) {
  const t = selectionBarText(selection.total, readOnly);
  const notice = !readOnly && selection.autoNotice && selection.autoCount > 0;
  return (
    <section aria-label="선택 합계" className="flex min-h-14 items-center justify-between gap-4 border-t border-line bg-surface px-6 py-2">
      <div className="min-w-0" role="status">
        <p className={`text-sm tabular-nums ${t.empty ? "text-fg-muted" : "font-medium text-fg"}`}>{t.main}</p>
        {notice && (
          <p className="mt-0.5 text-xs text-fg-secondary">
            {autoNoticeText(selection.autoCount)} ·{" "}
            <button
              type="button"
              onClick={onClearAuto}
              className="rounded underline hover:text-fg focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus"
            >
              미리 고른 것 해제
            </button>
          </p>
        )}
      </div>
      {/* M4: the quarantine button goes here. */}
      <div aria-hidden="true" />
    </section>
  );
}
