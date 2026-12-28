// Pick a target, scan, show the verdicts: the summary strip, rule groups and the ≥1 GB tree.
// Accounting fills the size column afterwards (D13). Selection (M3b) is Rust's: the screen
// draws the view Rust sends with every change and sends presses back by row id. The UI sends
// only ids to Rust; it never holds a path it could send back.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke, makeChannel } from "./lib/backend";
import type { Category, FlatNode, ScanEvent, ScanProgress, ScanResult, ScanSummary, ScanTarget } from "./types";
import { applyEvent, type ResultEvent } from "./lib/scanState";
import { TargetPicker } from "./components/TargetPicker";
import { ProgressBar } from "./components/ProgressBar";
import { FolderTree } from "./components/FolderTree";
import { Summary } from "./components/Summary";
import { CategoryStrip, FilterBanner } from "./components/CategoryStrip";
import { endRowIds } from "./lib/sortTree";
import { RULES_FAILED_LINE, SYNC_FAILED_LINE } from "./lib/grade";
import type { SortKey } from "./lib/sortTree";
import { asRefusal, indexSelection, isChecked, refusalText, selectionBusy, takeView, warningFor, type ShownSelection } from "./lib/selection";
import { SelectionBar } from "./components/SelectionBar";
import { WarningModal } from "./components/WarningModal";

type Phase = "idle" | "walking" | "accounting" | "done" | "cancelled" | "error";

function App() {
  const [targets, setTargets] = useState<ScanTarget[]>([]);
  const [selected, setSelected] = useState("user_home");
  const [phase, setPhase] = useState<Phase>("idle");
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  const [result, setResult] = useState<ScanResult | null>(null);
  const [expanded, setExpanded] = useState<ReadonlySet<number>>(new Set([0]));
  const [error, setError] = useState<string | null>(null);
  const [openGroups, setOpenGroups] = useState<ReadonlySet<number>>(new Set());
  const [sort, setSort] = useState<SortKey>("size");
  const [filter, setFilter] = useState<Category | null>(null);
  // The latest selection view Rust sent, with the scan it belongs to (D4).
  const [selection, setSelection] = useState<ShownSelection | null>(null);
  const [modal, setModal] = useState<{ node: FlatNode; kind: "normal" | "strong" } | null>(null);
  // "이번 스캔 동안 다시 묻지 않기" (3A): the normal dialog only, until the next scan.
  const [skipNormal, setSkipNormal] = useState(false);
  const [refusal, setRefusal] = useState<string | null>(null);
  // Result events that arrive before get_scan_result returns.
  const pending = useRef<ResultEvent[] | null>(null);
  // Scan generations (D4): the newest seen (for progress) and the one on screen (for results).
  const latestGen = useRef(0);
  const shownGen = useRef(0);

  useEffect(() => {
    invoke<ScanTarget[]>("list_scan_targets")
      .then(setTargets)
      .catch((e) => setError(String(e)));
  }, []);

  const onEvent = useCallback((e: ScanEvent) => {
    if (e.generation < latestGen.current) return; // a scan that has been replaced
    latestGen.current = e.generation;
    if (e.kind === "progress") {
      setProgress(e);
      return;
    }
    // Only events are taken, never command replies, so a late reply cannot undo a newer view.
    if (e.kind === "selection") {
      const { generation, kind: _kind, ...view } = e;
      // Views are sent after Rust's lock is released, so they can arrive out of order; keep
      // the newest scan's highest `seq` (audit M-2).
      setSelection((prev) => takeView(prev, { generation, view }));
      return;
    }
    if (pending.current) {
      pending.current.push(e);
      return;
    }
    if (e.generation !== shownGen.current) return;
    setResult((r) => (r ? applyEvent(r, e) : r));
    if (e.kind === "accounting_done") {
      setPhase("done");
      setProgress(null);
    }
  }, []);

  const start = async () => {
    setError(null);
    setResult(null);
    setProgress(null);
    setExpanded(new Set([0]));
    setOpenGroups(new Set());
    setFilter(null);
    setSelection(null);
    setModal(null);
    setSkipNormal(false);
    setRefusal(null);
    setPhase("walking");
    pending.current = [];
    const channel = makeChannel<ScanEvent>();
    channel.onmessage = onEvent;
    try {
      const summary = await invoke<ScanSummary>("start_scan", { targetId: selected, onEvent: channel });
      const fetched = await invoke<ScanResult | null>("get_scan_result");
      if (!fetched) throw new Error("스캔 결과를 받지 못했습니다");
      const buffered = pending.current ?? [];
      pending.current = null;
      const merged = buffered.reduce(applyEvent, fetched);
      shownGen.current = merged.summary.generation;
      latestGen.current = Math.max(latestGen.current, merged.summary.generation);
      setResult(merged);
      const accountingOver = merged.summary.accounting_status !== "running";
      setPhase(summary.accounting_status === "running" && !accountingOver ? "accounting" : "done");
      if (accountingOver) setProgress(null);
    } catch (e) {
      pending.current = null;
      const msg = String(e);
      setProgress(null);
      if (msg.includes("cancelled")) {
        setPhase("cancelled");
      } else {
        setPhase("error");
        setError(msg);
      }
    }
  };

  const cancel = () => invoke("cancel_scan");

  const generation = result?.summary.generation ?? 0;
  const sel = useMemo(
    () => indexSelection(selection && selection.generation === generation ? selection.view : null),
    [selection, generation],
  );
  const send = (cmd: string, args: Record<string, unknown>) => {
    setRefusal(null);
    invoke(cmd, { ...args, generation }).catch((e) => {
      const r = asRefusal(e);
      setRefusal(r ? refusalText(r) : String(e));
    });
  };
  // A check of "모름" or user data asks first (3A); unchecking never does.
  // Rust refuses the press if the row is not in the state shown (`checked`), so a view that is
  // behind can never turn a press without the dialog into a check (audit M-2).
  const press = (node: FlatNode) => {
    const checked = isChecked(sel.rows.get(node.id)?.state);
    if (!checked) {
      const w = warningFor(node);
      if (w === "strong" || (w === "normal" && !skipNormal)) {
        setModal({ node, kind: w });
        return;
      }
    }
    send("toggle_select", { id: node.id, checked });
  };
  const pressGroup = (groupId: number) => send("toggle_group", { groupId });

  const flip = (prev: ReadonlySet<number>, id: number) => {
    const next = new Set(prev);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    return next;
  };
  const toggle = (id: number) => setExpanded((prev) => flip(prev, id));
  const toggleGroup = (id: number) => setOpenGroups((prev) => flip(prev, id));

  // Only the walk blocks a new scan; starting one during accounting cancels it (D17).
  const walking = phase === "walking";
  // [계산 취소] also stops checks counted after M2 is done (D5); cancel_scan cancels every job.
  const busy = walking || phase === "accounting" || selectionBusy(sel);
  // End rows of the filtered column: what the banner counts (tree rows and group-only members).
  const filterRows = useMemo(() => {
    if (!result || !filter) return 0;
    const ends = endRowIds(result.nodes);
    return result.nodes.filter((n) => ends.has(n.id) && n.category === filter).length;
  }, [result, filter]);
  const target = targets.find((t) => t.id === selected);
  const expectedBytes =
    target?.total_bytes != null && target.free_bytes != null ? target.total_bytes - target.free_bytes : null;

  return (
    <div className="flex h-screen flex-col bg-canvas text-fg">
      <header className="flex items-center justify-between gap-6 border-b border-line bg-surface px-6 py-3">
        <div className="shrink-0">
          <h1 className="text-lg font-semibold tracking-tight">ClearCache</h1>
          <p className="text-xs text-fg-muted">큰 폴더를 찾아 지워도 되는지 판정하고, 고른 것만 격리합니다.</p>
        </div>
        <div className="flex min-w-0 items-center gap-3">
          <TargetPicker targets={targets} selected={selected} disabled={walking} onSelect={setSelected} />
          {busy && (
            <button
              type="button"
              onClick={cancel}
              className="shrink-0 rounded-md border border-line-control bg-surface px-3.5 py-1.5 text-sm font-medium text-fg-body hover:bg-control-hover"
            >
              {walking ? "취소" : "계산 취소"}
            </button>
          )}
          {!walking && (
            <button
              type="button"
              onClick={start}
              disabled={targets.length === 0}
              className="shrink-0 rounded-md bg-primary px-3.5 py-1.5 text-sm font-medium text-fg-on-primary hover:bg-primary-hover disabled:bg-primary-disabled"
            >
              스캔
            </button>
          )}
        </div>
      </header>

      {busy && <ProgressBar progress={progress} expectedBytes={phase === "walking" ? expectedBytes : null} />}

      {result && result.summary.categories.length > 0 && (
        <CategoryStrip
          categories={result.summary.categories}
          nodes={result.nodes}
          total={result.nodes[0]?.tree_bytes ?? 0}
          readOnly={result.nodes[0]?.read_only_volume ?? false}
          filter={filter}
          onFilter={setFilter}
        />
      )}

      <main className="flex min-h-0 flex-1 flex-col p-6">
        {error && (
          <div className="mb-4 rounded-md border border-error-border bg-error-bg px-3 py-2 text-sm text-error-fg">{error}</div>
        )}
        {result?.summary.rules_failed && <Notice>{RULES_FAILED_LINE}</Notice>}
        {result && filter && (
          <FilterBanner
            category={filter}
            bytes={result.summary.categories.find((c) => c.category === filter)?.bytes ?? 0}
            rows={filterRows}
            readOnly={result.nodes[0]?.read_only_volume ?? false}
            onClear={() => setFilter(null)}
          />
        )}
        {result?.summary.sync_root_detection.all_failed && <Notice>{SYNC_FAILED_LINE}</Notice>}
        {refusal && <Notice>{refusal}</Notice>}
        <div className="min-h-0 flex-1 overflow-auto rounded-lg border border-line bg-surface">
          {result ? (
            <FolderTree
              nodes={result.nodes}
              groups={result.groups}
              expanded={expanded}
              onToggle={toggle}
              openGroups={openGroups}
              onToggleGroup={toggleGroup}
              sort={sort}
              onSort={() => setSort((s) => (s === "size" ? "grade" : "size"))}
              filter={filter}
              rulesFailed={result.summary.rules_failed != null}
              selection={sel}
              onPress={press}
              onPressGroup={pressGroup}
            />
          ) : (
            <div className="px-3 py-16 text-center text-sm text-fg-muted">
              {phase === "walking"
                ? "스캔 중입니다…"
                : phase === "cancelled"
                  ? "스캔을 취소했습니다."
                  : "아직 스캔한 폴더가 없습니다. 대상을 고르고 스캔을 누르세요."}
            </div>
          )}
        </div>
      </main>

      {result && (
        <SelectionBar
          selection={sel}
          readOnly={result.nodes[0]?.read_only_volume ?? false}
          onClearAuto={() => send("clear_auto_selection", {})}
        />
      )}
      {result && <Summary summary={result.summary} />}
      {modal && result && (
        <WarningModal
          node={modal.node}
          kind={modal.kind}
          rulesFailed={result.summary.rules_failed != null}
          onCancel={() => setModal(null)}
          onConfirm={(dontAsk) => {
            if (dontAsk) setSkipNormal(true);
            send("toggle_select", { id: modal.node.id, checked: false });
            setModal(null);
          }}
        />
      )}
    </div>
  );
}

/** A warning line above the table: the same place and look as M2's sync warning (DESIGN.md). */
function Notice({ children }: { children: React.ReactNode }) {
  return (
    <div className="mb-3 rounded border border-warn-border bg-warn-bg px-2.5 py-1.5 text-xs text-warn-fg" role="status">
      {children}
    </div>
  );
}

export default App;
