// Grade badge and small chip (design review 4A). Every badge and chip carries words, so the
// meaning never rests on colour alone.
import type { ReactNode } from "react";
import type { AiNote, Verdict } from "../types";
import { badgeFor, sourceLabel, type BadgeKind } from "../lib/grade";
import { LockIcon } from "./icons";

const STYLE: Record<BadgeKind, string> = {
  safe: "border-transparent bg-badge-safe-bg text-badge-safe-fg",
  likely_safe: "border-badge-likely-border bg-badge-likely-bg text-badge-likely-fg",
  unknown: "border-transparent bg-badge-unknown-bg text-badge-unknown-fg",
  user_data: "border-transparent bg-badge-userdata-bg text-badge-userdata-fg",
  protected: "border-transparent bg-protected-bg text-protected-fg",
};

export function GradeBadge({ verdict }: { verdict: Verdict }) {
  const b = badgeFor(verdict);
  return (
    <span className={`inline-flex shrink-0 items-center gap-1 rounded border px-1.5 text-xs font-medium ${STYLE[b.kind]}`}>
      {b.kind === "protected" && <LockIcon title="보호됨" />}
      {b.label}
    </span>
  );
}

export function Chip({ children }: { children: ReactNode }) {
  return <span className="inline-flex shrink-0 items-center rounded bg-chip-bg px-1.5 text-[11px] text-chip-fg">{children}</span>;
}

/** The "판정" cell: badge and source on the first line, the reason under them (1C). */
export function VerdictCell({
  verdict,
  reason,
  action,
  ai,
}: {
  verdict: Verdict;
  reason: string;
  action?: ReactNode;
  /** An AI verdict's note (M5): the source says "AI" or "AI(기록, N일 전)". */
  ai?: AiNote;
}) {
  const source = sourceLabel(verdict, ai);
  return (
    <div className="min-w-0">
      <div className="flex items-center gap-1.5">
        <GradeBadge verdict={verdict} />
        {source && <span className="text-[11px] text-fg-muted">{source}</span>}
      </div>
      <div className="mt-0.5 text-xs leading-snug text-fg-muted">{reason}</div>
      {action}
    </div>
  );
}
