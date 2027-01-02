// The results table (design review 1B, 1C, 6A, 6B). Columns: check · name · path · size ·
// top extensions · modified · verdict. Groups of folders matched by the same rule come first,
// then the folder tree. Checkboxes show Rust's selection (T11/T12): a press goes back to Rust by
// id; a box that cannot be picked is aria-disabled and says why (6A).
// M4b: leftover app data ("설치 흔적 없음") also gets a section of its own, paged like a group but
// with no group box: each row is checked on its own, through its warning.
import { createContext, useContext, useMemo, useState, type ReactNode } from "react";
import type { Category, FlatNode, RuleGroup } from "../types";
import { formatBytes, formatDate, formatExactBytes } from "../lib/format";
import { sizeLabel, type SizeSel } from "../lib/sizeLabel";
import { blockedText, reasonLine } from "../lib/grade";
import { appLinkChip, appLinkLine, NO_TRACE_SECTION, noTraceRows, ONE_BY_ONE, SEARCH_LABEL, SEARCH_TIP, searchable, vendorLine } from "../lib/apps";
import { boxState, EMPTY_SELECTION, groupBox, type BoxState, type SelectionIndex } from "../lib/selection";
import { compareSiblings, filteredRows, groupViews, visibleRows, type SortKey } from "../lib/sortTree";
import { Chevron, CloudIcon, LinkIcon, LockIcon } from "./icons";
import { Chip, VerdictCell } from "./GradeBadge";
import { PathText } from "./PathText";
import { Tooltip } from "./Tooltip";
import { useMedia } from "../lib/useMedia";
import { CATEGORY_STYLE } from "../lib/categoryStyle";
import { TASK_BUTTON } from "../lib/tasks";

interface Props {
  nodes: FlatNode[];
  groups: RuleGroup[];
  expanded: ReadonlySet<number>;
  onToggle: (id: number) => void;
  openGroups: ReadonlySet<number>;
  onToggleGroup: (id: number) => void;
  sort: SortKey;
  /** A press on the 이름 or 판정 column title. */
  onSort: (key: SortKey) => void;
  filter: Category | null;
  rulesFailed: boolean;
  selection?: SelectionIndex;
  /** A press on a row's box (not called for a disabled one). */
  onPress?: (node: FlatNode) => void;
  onPressGroup?: (groupId: number) => void;
  /** "구글에서 검색" on a "판단 못함" or "설치 흔적 없음" row. */
  onSearch?: (node: FlatNode) => void;
  /** [정리 방법] on a row with a cleanup card (M6); works whether or not the row can be picked. */
  onTask?: (node: FlatNode) => void;
}

const SIZE_TONE: Record<string, string> = {
  reclaimable: "text-reclaim",
  max_unverified: "text-fg-strong",
  occupies: "text-fg-secondary",
  calculating: "text-fg-strong",
  cancelled: "text-fg-strong",
  failed: "text-fg-strong",
  unmeasured: "text-fg-faint",
};

/** Which optional columns the window has room for (6B): top extensions from 1280 px, the date
 * from 1080 px. Cells are left out rather than hidden, so spanning rows count only real ones. */
interface Columns {
  exts: boolean;
  date: boolean;
}
const ColumnsContext = createContext<Columns>({ exts: true, date: true });

/** Members shown per step when a group opens (verification 4-1, D14: opening 3,000 at once
 * took 1.6 s on the dev build; the review bar is 0.5 s). */
export const MEMBER_PAGE = 200;
const FOCUS = "focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus";

function SizeCell({ node, sel }: { node: FlatNode; sel?: SizeSel }) {
  if (node.kind === "rest") {
    return (
      <Tooltip content={formatExactBytes(node.tree_bytes)} block>
        <div>
          <div className="font-medium tabular-nums text-fg-secondary">{formatBytes(node.tree_bytes)}</div>
          <div className="text-xs text-fg-muted">{node.item_count ?? 0}개 항목</div>
        </div>
      </Tooltip>
    );
  }
  const l = sizeLabel(node, sel);
  const body = (
    <div>
      <div className={`font-medium tabular-nums ${SIZE_TONE[l.kind]}`}>{l.text}</div>
      {l.detail && (
        <div className={`text-xs ${l.kind === "calculating" ? "animate-pulse text-busy" : "text-fg-muted"}`}>{l.detail}</div>
      )}
      {l.partial && <div className="text-xs text-partial">{l.partial}</div>}
    </div>
  );
  return l.tooltip ? (
    <Tooltip content={l.tooltip} block>
      {body}
    </Tooltip>
  ) : (
    body
  );
}

function TopExts({ node }: { node: FlatNode }) {
  if (node.top_exts.length === 0) return <span className="text-fg-faint">—</span>;
  return (
    <div className="flex flex-wrap gap-1">
      {node.top_exts.map((e) => (
        <span key={e.ext} className="rounded bg-tag-bg px-1 py-px text-[11px] text-tag-fg">
          {e.ext}
        </span>
      ))}
    </div>
  );
}

/** A row box, or a group box that can also be partly checked (D7). */
type Box = BoxState | { kind: "mixed"; tip?: string };

/**
 * The checkbox (6A): a plain element with the checkbox role, not an <input>, so the screen
 * never ticks it itself; it only shows what Rust sent. A blocked box takes focus, stays as it
 * is on click or Space, and says why. A busy one (queued, calculating) shows the spinner (2A).
 */
function SelectBox({ label, box, onPress, tip }: { label: string; box: Box; onPress?: () => void; tip?: string }) {
  const disabled = box.kind === "blocked";
  const busy = box.kind === "busy";
  const checked = box.kind === "checked" || busy ? "true" : box.kind === "mixed" ? "mixed" : "false";
  const press = () => {
    if (!disabled) onPress?.();
  };
  const content = box.kind === "blocked" ? box.reason : busy ? box.text : (tip ?? (box.kind === "mixed" ? box.tip : undefined));
  const look = busy
    ? "animate-spin rounded-full border-2 border-busy border-t-transparent"
    : `rounded-sm border ${
        disabled
          ? "cursor-not-allowed border-line-control bg-surface-sunken"
          : checked === "false"
            ? "cursor-pointer border-line-control bg-surface hover:border-fg-secondary"
            : "cursor-pointer border-primary bg-primary text-fg-on-primary"
      }`;
  const el = (
    <span
      role="checkbox"
      aria-checked={checked}
      aria-disabled={disabled ? "true" : undefined}
      aria-busy={busy ? "true" : undefined}
      aria-label={`${label} 선택`}
      tabIndex={0}
      onClick={press}
      onKeyDown={(e) => {
        if (e.key === " " || e.key === "Enter") {
          e.preventDefault();
          press();
        }
      }}
      className={`mt-0.5 inline-flex h-3.5 w-3.5 shrink-0 items-center justify-center text-[10px] leading-none ${look} ${FOCUS}`}
    >
      {checked === "true" && !busy ? "✓" : checked === "mixed" ? "–" : null}
    </span>
  );
  return content ? <Tooltip content={content}>{el}</Tooltip> : el;
}

function restReason(n: FlatNode): string {
  return n.blocked ? blockedText(n.blocked) : "표에 없는 작은 항목 모음입니다. 탐색기에서 확인하세요";
}

/** Hidden columns (6B) still reach the user through the name's tooltip. */
function nameTip(n: FlatNode): string {
  const lines = [n.name];
  if (n.top_exts.length > 0) lines.push(`확장자 상위: ${n.top_exts.map((e) => `${e.ext} ${formatBytes(e.bytes)}`).join(", ")}`);
  if (n.last_modified != null) lines.push(`수정일: ${formatDate(n.last_modified)}`);
  return lines.join("\n");
}

interface RowProps {
  node: FlatNode;
  /** Shown in the path column; rest and virtual rows show their parent's. */
  path: string;
  depth: number;
  toggle?: { open: boolean; onClick: () => void };
  name: ReactNode;
  verdict: ReactNode;
  context?: boolean;
  /** Filter view: the column this row was picked for (stripe and tint, 사용자 2026-11-29). */
  accent?: Category;
  /** Filter view is on: every row keeps a stripe's width so the columns line up. */
  filtering?: boolean;
  box: Box;
  boxTip?: string;
  auto?: boolean;
  onPress?: () => void;
  sizeSel?: SizeSel;
}

function Row({ node, path, depth, toggle, name, verdict, context, accent, filtering, box, boxTip, auto, onPress, sizeSel }: RowProps) {
  const rest = node.kind === "rest";
  const cols = useContext(ColumnsContext);
  const style = accent ? CATEGORY_STYLE[accent] : null;
  return (
    <tr
      data-node={node.id}
      data-match={accent ? "true" : undefined}
      className={`border-t border-line-subtle align-top ${style ? style.tint : "hover:bg-row-hover"} ${context ? "text-fg-muted opacity-70" : ""}`}
    >
      <td className={`px-3 py-2 ${filtering ? `border-l-4 ${style ? style.stripe : "border-l-transparent"}` : ""}`}>
        {rest ? (
          <Tooltip content={restReason(node)}>
            <span className="inline-block w-3.5 text-center text-fg-muted" aria-label={restReason(node)}>
              ·
            </span>
          </Tooltip>
        ) : (
          <div className="flex flex-col items-start gap-0.5">
            <SelectBox label={node.name} box={box} onPress={onPress} tip={boxTip} />
            {auto && <Chip>자동</Chip>}
          </div>
        )}
      </td>
      <td className="px-3 py-2">
        <div className="flex min-w-0 items-center gap-1.5" style={{ paddingLeft: depth * 14 }}>
          {toggle ? (
            <button
              type="button"
              className={`rounded p-0.5 text-fg-muted hover:bg-icon-hover ${FOCUS}`}
              onClick={toggle.onClick}
              aria-label={toggle.open ? "접기" : "펼치기"}
              aria-expanded={toggle.open}
            >
              <Chevron open={toggle.open} />
            </button>
          ) : (
            <span className="w-4 shrink-0" />
          )}
          {name}
        </div>
      </td>
      <td className="min-w-0 px-3 py-2">{path ? <PathText path={path} /> : <span className="text-fg-faint">—</span>}</td>
      <td className="px-3 py-2">
        <SizeCell node={node} sel={sizeSel} />
      </td>
      {cols.exts && <td className="px-3 py-2">{rest ? <span className="text-fg-faint">—</span> : <TopExts node={node} />}</td>}
      {cols.date && <td className="px-3 py-2 text-xs tabular-nums text-fg-muted">{formatDate(node.last_modified)}</td>}
      <td className="px-3 py-2">{verdict}</td>
    </tr>
  );
}

/** Under an opened group: how many members are not drawn yet, and a button for more. */
function MoreRow({ left, onMore }: { left: number; onMore: () => void }) {
  const cols = useContext(ColumnsContext);
  return (
    <tr className="border-t border-line-subtle">
      <td />
      <td colSpan={4 + Number(cols.exts) + Number(cols.date)} className="px-3 py-1.5">
        <button type="button" onClick={onMore} className={`rounded px-1 text-xs text-fg-secondary underline hover:text-fg ${FOCUS}`}>
          나머지 {left.toLocaleString()}개 중 {Math.min(left, MEMBER_PAGE).toLocaleString()}개 더 보기
        </button>
      </td>
    </tr>
  );
}

function SectionRow({ children }: { children: ReactNode }) {
  const cols = useContext(ColumnsContext);
  return (
    <tr className="border-t border-line bg-canvas">
      <td colSpan={5 + Number(cols.exts) + Number(cols.date)} className="px-3 py-1.5 text-xs font-medium text-fg-secondary">
        {children}
      </td>
    </tr>
  );
}

export function FolderTree({
  nodes,
  groups,
  expanded,
  onToggle,
  openGroups,
  onToggleGroup,
  sort,
  onSort,
  filter,
  rulesFailed,
  selection = EMPTY_SELECTION,
  onPress,
  onPressGroup,
  onSearch,
  onTask,
}: Props) {
  const rows = useMemo(
    () => (filter ? filteredRows(nodes, filter, sort) : visibleRows(nodes, expanded, sort)),
    [nodes, expanded, sort, filter],
  );
  const views = useMemo(() => groupViews(groups, nodes, filter, sort), [groups, nodes, filter, sort]);
  const [shown, setShown] = useState<ReadonlyMap<number, number>>(new Map());
  const leftovers = useMemo(
    () => {
      const rows = noTraceRows(nodes).filter((n) => filter == null || n.category === filter);
      return sort === "name" ? rows.sort((a, b) => compareSiblings(a, b, sort)) : rows;
    },
    [nodes, filter, sort],
  );
  const [leftOpen, setLeftOpen] = useState(false);
  const [leftShown, setLeftShown] = useState(MEMBER_PAGE);

  const verdictOf = (n: FlatNode) =>
    n.verdict ? (
      <VerdictCell
        verdict={n.verdict}
        ai={n.ai}
        reason={n.app_link ? appLinkLine(n.app_link) : reasonLine(n.verdict, rulesFailed)}
        action={
          <>
            {onSearch && n.id >= 0 && searchable(n.app_link) && (
              <button
                type="button"
                title={SEARCH_TIP}
                aria-label={`${n.name} ${SEARCH_LABEL}`}
                onClick={() => onSearch(n)}
                className={`mr-2 mt-0.5 rounded text-xs text-fg-secondary underline hover:text-fg ${FOCUS}`}
              >
                {SEARCH_LABEL} ↗
              </button>
            )}
            {onTask && n.task && (
              <button
                type="button"
                aria-label={`${n.name} ${TASK_BUTTON}`}
                onClick={() => onTask(n)}
                className={`mt-0.5 rounded text-xs text-fg-secondary underline hover:text-fg ${FOCUS}`}
              >
                {TASK_BUTTON}
              </button>
            )}
          </>
        }
      />
    ) : (
      <span className="text-fg-faint">—</span>
    );
  const exts = useMedia("(min-width: 1280px)");
  const date = useMedia("(min-width: 1080px)");
  const cols = useMemo(() => ({ exts, date }), [exts, date]);
  // A row's box, its "자동" mark and what its size cell needs to know (2A, 3B, D22).
  const selOf = (n: FlatNode) => {
    const box = boxState(nodes, n, selection);
    const row = selection.rows.get(n.id);
    return {
      box,
      auto: row?.auto ?? false,
      onPress: onPress ? () => onPress(n) : undefined,
      sizeSel: { state: row?.state, auto: row?.auto ?? false, selectable: box.kind === "empty" } satisfies SizeSel,
    };
  };
  const pathOf = (n: FlatNode) => (n.path ? n.path : n.parent_id != null ? (nodes[n.parent_id]?.path ?? "") : "");

  const nameOf = (n: FlatNode, strong: boolean, inGroup = false) => (
    <>
      <Tooltip content={nameTip(n)}>
        <span className={`truncate ${strong ? "font-medium" : ""} ${n.kind === "rest" ? "text-fg-secondary" : ""}`}>{n.name}</span>
      </Tooltip>
      {n.tag != null && <LockIcon className="text-fg-muted" title="시스템 항목 (보호됨)" />}
      {n.is_link && <LinkIcon className="text-fg-muted" title="링크 (따라가지 않음)" />}
      {n.in_sync_root && <CloudIcon className="text-cloud" title="클라우드 동기화 폴더 안" />}
      {n.group_id != null && n.in_tree && !inGroup && <Chip>묶음에도 있음</Chip>}
      {n.parent_id == null && n.read_only_volume && <Chip>보기 전용</Chip>}
      {n.blocked?.kind === "quarantined" && <Chip>격리함으로 옮김</Chip>}
      {n.app_link && <Chip>{appLinkChip(n.app_link)}</Chip>}
      {n.app_vendor && <Chip>{vendorLine(n.app_vendor)}</Chip>}
    </>
  );
  const leftBytes = leftovers.reduce((s, n) => s + n.tree_bytes, 0);

  return (
    <ColumnsContext.Provider value={cols}>
    <table className="w-full table-fixed text-left text-sm">
      <thead className="sticky top-0 z-10 bg-surface-sunken text-xs font-medium text-fg-secondary">
        <tr>
          <th className="w-9 px-3 py-2">
            <span className="sr-only">선택</span>
          </th>
          <th className="w-[24%] px-3 py-2" aria-sort={sort === "name" ? "ascending" : "none"}>
            <button type="button" onClick={() => onSort("name")} className={`rounded hover:text-fg ${FOCUS}`}>
              이름 {sort === "name" ? "▲" : "▾"}
            </button>
          </th>
          <th className="px-3 py-2">경로</th>
          <th className="w-[17%] px-3 py-2">크기</th>
          {cols.exts && <th className="w-[11%] px-3 py-2">확장자 상위 5</th>}
          {cols.date && <th className="w-24 px-3 py-2">수정일</th>}
          <th className="w-[25%] px-3 py-2" aria-sort={sort === "grade" ? "ascending" : "none"}>
            <button type="button" onClick={() => onSort("grade")} className={`rounded hover:text-fg ${FOCUS}`}>
              판정 {sort === "grade" ? "▲" : "▾"}
            </button>
          </th>
        </tr>
      </thead>
      <tbody>
        {views.length > 0 && <SectionRow>규칙 묶음</SectionRow>}
        {views.map(({ group, members }) => {
          const open = openGroups.has(group.id);
          const first = members[0];
          const gb = groupBox(group, selection.groups.get(group.id), members);
          const groupNode: FlatNode = { ...first, id: -1 - group.id, name: `${group.name} × ${group.count}개`, tree_bytes: group.tree_bytes, logical_bytes: group.tree_bytes, accounting: "none", exclusive_bytes: null, top_exts: [], last_modified: null, group_id: null, blocked: null };
          const groupBoxState: Box = gb.disabled
            ? { kind: "blocked", reason: gb.disabled }
            : gb.check === "all"
              ? { kind: "checked" }
              : gb.check === "some"
                ? { kind: "mixed", tip: gb.tooltip }
                : { kind: "empty" };
          return [
            <Row
              key={`g${group.id}`}
              node={groupNode}
              path=""
              depth={0}
              box={groupBoxState}
              boxTip={gb.tooltip}
              onPress={onPressGroup ? () => onPressGroup(group.id) : undefined}
              toggle={{
                open,
                onClick: () => {
                  // Closing forgets how far it was paged, so the next opening is quick again.
                  if (open)
                    setShown((prev) => {
                      const next = new Map(prev);
                      next.delete(group.id);
                      return next;
                    });
                  onToggleGroup(group.id);
                },
              }}
              name={
                <>
                  <span className="truncate font-medium">{groupNode.name}</span>
                  {gb.line && <span className="truncate text-xs text-fg-muted">· {gb.line}</span>}
                </>
              }
              verdict={verdictOf(first)}
            />,
            ...(open
              ? members
                  .slice(0, shown.get(group.id) ?? MEMBER_PAGE)
                  .map((m) => (
                    <Row
                      key={`g${group.id}-${m.id}`}
                      node={m}
                      path={m.path}
                      depth={1}
                      name={nameOf(m, filter != null, true)}
                      verdict={verdictOf(m)}
                      accent={filter ?? undefined}
                      filtering={filter != null}
                      {...selOf(m)}
                    />
                  ))
              : []),
            ...(open && members.length > (shown.get(group.id) ?? MEMBER_PAGE)
              ? [
                  <MoreRow
                    key={`g${group.id}-more`}
                    left={members.length - (shown.get(group.id) ?? MEMBER_PAGE)}
                    onMore={() =>
                      setShown((prev) => new Map(prev).set(group.id, (prev.get(group.id) ?? MEMBER_PAGE) + MEMBER_PAGE))
                    }
                  />,
                ]
              : []),
          ];
        })}
        {leftovers.length > 0 && [
          <SectionRow key="nt-section">{NO_TRACE_SECTION}</SectionRow>,
          <Row
            key="nt-head"
            node={{ ...leftovers[0], id: -1_000_000, name: `${NO_TRACE_SECTION} × ${leftovers.length}개`, tree_bytes: leftBytes, logical_bytes: leftBytes, accounting: "none", exclusive_bytes: null, top_exts: [], last_modified: null, group_id: null, blocked: null, app_link: undefined }}
            path=""
            depth={0}
            box={{ kind: "blocked", reason: ONE_BY_ONE }}
            toggle={{
              open: leftOpen,
              onClick: () => {
                if (leftOpen) setLeftShown(MEMBER_PAGE);
                setLeftOpen(!leftOpen);
              },
            }}
            name={
              <>
                <span className="truncate font-medium">{`${NO_TRACE_SECTION} × ${leftovers.length}개`}</span>
                <span className="truncate text-xs text-fg-muted">· {ONE_BY_ONE}</span>
              </>
            }
            verdict={
              leftovers[0].verdict ? (
                <VerdictCell verdict={leftovers[0].verdict} reason="설치 목록에서 찾지 못한 앱 데이터입니다. 하나씩 확인해서 고르세요." />
              ) : null
            }
          />,
          ...(leftOpen
            ? leftovers.slice(0, leftShown).map((m) => (
                <Row
                  key={`nt-${m.id}`}
                  node={m}
                  path={m.path}
                  depth={1}
                  name={nameOf(m, filter != null, true)}
                  verdict={verdictOf(m)}
                  accent={filter ?? undefined}
                  filtering={filter != null}
                  {...selOf(m)}
                />
              ))
            : []),
          ...(leftOpen && leftovers.length > leftShown
            ? [<MoreRow key="nt-more" left={leftovers.length - leftShown} onMore={() => setLeftShown((s) => s + MEMBER_PAGE)} />]
            : []),
        ]}
        {(views.length > 0 || leftovers.length > 0) && <SectionRow>폴더</SectionRow>}
        {rows.map(({ node, depth, hasChildren, context }) => (
          <Row
            key={node.id}
            node={node}
            path={pathOf(node)}
            depth={depth}
            context={context}
            accent={filter != null && !context ? filter : undefined}
            filtering={filter != null}
            toggle={hasChildren ? { open: expanded.has(node.id), onClick: () => onToggle(node.id) } : undefined}
            name={nameOf(node, filter != null && !context)}
            verdict={verdictOf(node)}
            {...selOf(node)}
          />
        ))}
      </tbody>
    </table>
    </ColumnsContext.Provider>
  );
}
