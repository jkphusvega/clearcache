// The line above the table about the installed-app check (M4b, plan "요약 줄"): which lists were
// read. A core list not read turns it into a warning: nothing is "설치 흔적 없음" then.
import type { AppsSummary } from "../types";
import { appsLine, appsTooltip, coreGapLine } from "../lib/apps";
import { Tooltip } from "./Tooltip";

export function AppsLine({ apps }: { apps: AppsSummary }) {
  const gap = coreGapLine(apps);
  return (
    <Tooltip content={appsTooltip(apps)} block>
      <div
        tabIndex={0}
        role="status"
        className={`mb-3 rounded px-2.5 py-1.5 text-xs focus-visible:outline-2 focus-visible:outline-focus ${
          gap ? "border border-warn-border bg-warn-bg text-warn-fg" : "text-fg-muted"
        }`}
      >
        {gap ?? appsLine(apps)}
      </div>
    </Tooltip>
  );
}
