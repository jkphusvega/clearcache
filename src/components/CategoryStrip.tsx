// Summary strip = filter (design review 1A, 7D, D6, D13, D24). Each cell is what its kind of
// bytes occupies (never "확보"); the five cells add up to the whole. A cell is a button: Tab
// to it, the tooltip opens, Enter or Space filters the table.
import type { BlockedGroup, Category, CategoryTotal, FlatNode } from "../types";
import { formatBytes, formatExactBytes } from "../lib/format";
import { CATEGORY_INFO, CATEGORY_ORDER, READ_ONLY_CLEAN_NAME, STRIP_FOOTNOTE } from "../lib/grade";
import { topOfCategory } from "../lib/sortTree";
import { Chip } from "./GradeBadge";
import { Tooltip } from "./Tooltip";

const BAR: Record<Category, string> = {
  clean_now: "bg-strip-clean",
  needs_review: "bg-strip-review",
  official_tool: "bg-strip-official",
  uninstall_app: "bg-strip-uninstall",
  do_not_touch: "bg-strip-protected",
};

const BLOCKED_NAME: Record<BlockedGroup, string> = {
  protected: "보호 대상을 품음",
  sync_detection_failed: "동기화 감지 실패",
  read_only: "보기 전용 드라이브",
  other: "기타(작은 항목 모음 등)",
};

interface Props {
  categories: CategoryTotal[];
  nodes: FlatNode[];
  total: number;
  readOnly: boolean;
  filter: Category | null;
  onFilter: (c: Category | null) => void;
}

function Footnote() {
  return <div className="mt-1 text-fg-muted">{STRIP_FOOTNOTE}</div>;
}

export function CategoryStrip({ categories, nodes, total, readOnly, filter, onFilter }: Props) {
  const byCat = new Map(categories.map((c) => [c.category, c]));
  const cells = CATEGORY_ORDER.map((c) => byCat.get(c) ?? { category: c, bytes: 0, blocked: [] });

  const cellClass = (pressed: boolean, empty: boolean) =>
    `flex min-w-0 items-baseline gap-1.5 rounded px-2 py-1 text-left text-xs focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus ${
      empty ? "cursor-default text-fg-faint" : "text-fg-body hover:bg-control-hover"
    } ${pressed ? "underline decoration-2 underline-offset-4" : ""}`;

  return (
    <div className="border-b border-line bg-surface px-6 pb-2 pt-1.5">
      <div className="flex flex-wrap items-center gap-x-1 gap-y-1" role="group" aria-label="종류별 크기 (표 필터)">
        <Tooltip content={<>{formatExactBytes(total)}{"\n"}전체 스캔 결과를 봅니다.<Footnote /></>}>
          <button type="button" aria-pressed={filter == null} className={cellClass(filter == null, false)} onClick={() => onFilter(null)}>
            <span>전체</span>
            <span className="font-semibold tabular-nums text-fg">{formatBytes(total)}</span>
          </button>
        </Tooltip>
        {cells.map((t) => {
          const info = CATEGORY_INFO[t.category];
          const name = t.category === "clean_now" && readOnly ? READ_ONLY_CLEAN_NAME : info.name;
          const short = t.category === "clean_now" && readOnly ? READ_ONLY_CLEAN_NAME : info.short;
          const empty = t.bytes === 0;
          const pressed = filter === t.category;
          const blocked = t.blocked.reduce((s, b) => s + b.bytes, 0);
          const tops = topOfCategory(nodes, t.category);
          const tip = (
            <>
              <div className="font-medium">{name}</div>
              <div className="tabular-nums">{formatExactBytes(t.bytes)}</div>
              <div className="mt-1">{info.description}</div>
              {tops.length > 0 && (
                <div className="mt-1">예) {tops.map((n) => `${n.name} ${formatBytes(n.tree_bytes)}`).join(", ")}</div>
              )}
              {blocked > 0 && (
                <div className="mt-1">
                  그중 {formatBytes(blocked)}는 지금 고를 수 없음
                  {t.blocked.map((b) => `\n· ${BLOCKED_NAME[b.group]} ${formatBytes(b.bytes)}`).join("")}
                </div>
              )}
              <Footnote />
            </>
          );
          return (
            <Tooltip key={t.category} content={tip}>
              <button
                type="button"
                aria-pressed={pressed}
                aria-disabled={empty || undefined}
                className={cellClass(pressed, empty)}
                onClick={() => {
                  if (!empty) onFilter(pressed ? null : t.category);
                }}
              >
                <span className="truncate">
                  <span className="max-[1079px]:hidden">{name}</span>
                  <span className="min-[1080px]:hidden">{short}</span>
                </span>
                <span className={`font-semibold tabular-nums ${empty ? "" : "text-fg"}`}>{formatBytes(t.bytes)}</span>
                {t.category === "clean_now" && blocked > 0 && <Chip>{formatBytes(blocked)} 선택 불가</Chip>}
              </button>
            </Tooltip>
          );
        })}
      </div>
      <div className="mt-1.5 flex h-1.5 overflow-hidden rounded-full bg-track" aria-hidden>
        {total > 0 &&
          cells.map((t) =>
            t.bytes > 0 ? (
              <div
                key={t.category}
                className={`${BAR[t.category]} ${filter != null && filter !== t.category ? "opacity-30" : ""}`}
                style={{ width: `${(t.bytes / total) * 100}%` }}
              />
            ) : null,
          )}
      </div>
    </div>
  );
}
