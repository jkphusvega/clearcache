// Pick a target, scan, show the verdicts: the summary strip, rule groups and the ≥1 GB tree.
// Accounting fills the size column afterwards (D13). Selection (M3b) is Rust's: the screen
// draws the view Rust sends with every change and sends presses back by row id. Quarantine,
// restore and purge (M4) send row ids of a shown view or record ids. The UI sends only ids to
// Rust; it never holds a path it could send back.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke, makeChannel } from "./lib/backend";
import type {
  AiPreview,
  AiStatus,
  Category,
  EntryView,
  FlatNode,
  How,
  JobEvent,
  Overview,
  PurgeReport,
  QuarantineSummary,
  Restored,
  ScanEvent,
  ScanProgress,
  ScanResult,
  ScanSummary,
  ScanTarget,
  Task,
} from "./types";
import { applyEvent, type ResultEvent } from "./lib/scanState";
import { TargetPicker } from "./components/TargetPicker";
import { ProgressBar } from "./components/ProgressBar";
import { FolderTree } from "./components/FolderTree";
import { Summary } from "./components/Summary";
import { CategoryStrip, FilterBanner } from "./components/CategoryStrip";
import { endRowIds } from "./lib/sortTree";
import { RULES_FAILED_LINE, SYNC_FAILED_LINE } from "./lib/grade";
import type { SortKey } from "./lib/sortTree";
import { alwaysAsks, asRefusal, indexSelection, isChecked, refusalText, selectionBusy, takeView, warningFor, type ShownSelection } from "./lib/selection";
import { SelectionBar } from "./components/SelectionBar";
import { WarningModal } from "./components/WarningModal";
import { AppsLine } from "./components/AppsLine";
import { asRestoreError, purgeOutcomeText, quarantineButton, quarantineTabText, receiptLine, restoreErrorText, sevenDayText } from "./lib/quarantine";
import { QuarantineView } from "./components/QuarantineView";
import { ConfirmPurge, ConfirmQuarantine, RestoreConflict, RestoreElsewhere } from "./components/QuarantineModals";
import { QuarantineProgress, QuarantineResult } from "./components/JobPanel";
import { AiBar, AiPreviewDialog, AiResults, AiSettings } from "./components/AiPanels";
import { TaskDialog } from "./components/TaskDialog";
import { aiButton, aiDoneText, aiProgressText, aiRows, outerBytes } from "./lib/ai";

type Phase = "idle" | "walking" | "accounting" | "done" | "cancelled" | "error";

/** The M4 job on screen; one at a time (Rust's job flag). */
type Job =
  | { kind: "quarantine"; done: number; rows: number; stopping: boolean }
  | { kind: "restore" }
  /** `itemsLeft`: items after the one being deleted. */
  | { kind: "purge"; entries: number; deleted: number; itemsLeft: number };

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
  // M4: the quarantine screen and what it reads; the job running; its dialogs and results.
  const [view, setView] = useState<"scan" | "quarantine">("scan");
  const [overview, setOverview] = useState<Overview | null>(null);
  const [job, setJob] = useState<Job | null>(null);
  const [confirmMove, setConfirmMove] = useState(false);
  const [moved, setMoved] = useState<QuarantineSummary | null>(null);
  const [purgeAsk, setPurgeAsk] = useState<EntryView[] | null>(null);
  const [conflict, setConflict] = useState<{ entry: EntryView; name: string } | null>(null);
  const [elsewhere, setElsewhere] = useState<{ entry: EntryView; why: string } | null>(null);
  /** The last restore or purge, said on the quarantine screen. */
  const [outcome, setOutcome] = useState<{ text: string; lines: string[]; error: boolean } | null>(null);
  // The 7-day notice is shown until the quarantine screen has been opened once.
  const [seenOld, setSeenOld] = useState(false);
  // M5: the key's state, the settings dialog, the preview shown, the run's progress, its outcome.
  const [aiStatus, setAiStatus] = useState<AiStatus | null>(null);
  const [settings, setSettings] = useState(false);
  const [aiPreview, setAiPreview] = useState<AiPreview | null>(null);
  const [aiRun, setAiRun] = useState<{ done: number; total: number } | null>(null);
  const [aiLine, setAiLine] = useState<{ text: string; error: boolean } | null>(null);
  const [aiResults, setAiResults] = useState(false);
  // M6: the row whose cleanup card is open.
  const [taskRow, setTaskRow] = useState<(FlatNode & { task: Task }) | null>(null);
  // Result events that arrive before get_scan_result returns.
  const pending = useRef<ResultEvent[] | null>(null);
  // Scan generations (D4): the newest seen (for progress) and the one on screen (for results).
  const latestGen = useRef(0);
  const shownGen = useRef(0);

  const refreshQuarantine = useCallback(() => {
    invoke<Overview>("list_quarantine")
      .then((o) => setOverview(o ?? null))
      .catch((e) => setError(String(e)));
  }, []);

  const refreshAi = useCallback(() => {
    invoke<AiStatus>("ai_status")
      .then((s) => setAiStatus(s ?? null))
      .catch(() => setAiStatus(null));
  }, []);

  useEffect(() => {
    refreshAi();
  }, [refreshAi]);

  useEffect(() => {
    invoke<ScanTarget[]>("list_scan_targets")
      .then(setTargets)
      .catch((e) => setError(String(e)));
    refreshQuarantine();
  }, [refreshQuarantine]);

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
    // The AI run (M5): only the scan on screen's.
    if (e.kind === "ai_progress" || e.kind === "ai_done") {
      if (e.generation !== shownGen.current) return;
      if (e.kind === "ai_progress") setAiRun({ done: e.done, total: e.total });
      else {
        setAiRun(null);
        setAiLine({ text: aiDoneText(e), error: e.error != null });
      }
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
    setMoved(null);
    setAiPreview(null);
    setAiResults(false);
    setAiRun(null);
    setAiLine(null);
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
      const nodes = result?.nodes ?? [];
      const w = warningFor(node, nodes);
      if (w === "strong" || (w === "normal" && (!skipNormal || alwaysAsks(node, nodes)))) {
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

  // ----- M4 -----

  /** Moves the rows checked in the view on screen: generation, its `seq` and those ids. */
  const runQuarantine = async () => {
    setConfirmMove(false);
    if (!selection || selection.generation !== generation) return;
    const { seq, rows } = selection.view;
    const ids = rows.filter((r) => r.state.kind === "selected").map((r) => r.id);
    setRefusal(null);
    setMoved(null);
    setJob({ kind: "quarantine", done: 0, rows: ids.length, stopping: false });
    const channel = makeChannel<JobEvent>();
    channel.onmessage = (e) => {
      if (e.kind === "item") setJob((j) => (j?.kind === "quarantine" ? { ...j, done: e.done } : j));
    };
    try {
      const s = await invoke<QuarantineSummary>("quarantine_selected", { generation, seq, ids, onEvent: channel });
      setMoved(s);
      // Moved rows are "격리함으로 옮김" in Rust's result now.
      const fresh = await invoke<ScanResult | null>("get_scan_result");
      if (fresh && fresh.summary.generation === shownGen.current) setResult(fresh);
    } catch (e) {
      setRefusal(`격리하지 않았습니다: ${String(e)}`);
    } finally {
      setJob(null);
      refreshQuarantine();
    }
  };

  const stopQuarantine = () => {
    setJob((j) => (j?.kind === "quarantine" ? { ...j, stopping: true } : j));
    invoke("cancel_quarantine");
  };

  const restore = async (entry: EntryView, how: How) => {
    setConflict(null);
    setElsewhere(null);
    setOutcome(null);
    setJob({ kind: "restore" });
    try {
      const r = await invoke<Restored>("restore_item", { entryId: entry.id, how });
      setOutcome({ text: `복원했습니다${r.renamed ? " (이름을 바꿔 나란히 둠)" : ""}: ${r.path}`, lines: [], error: false });
      // Back in its place, its row can be checked again without a new scan (Rust's result).
      const fresh = await invoke<ScanResult | null>("get_scan_result");
      if (fresh && fresh.summary.generation === shownGen.current) setResult(fresh);
    } catch (e) {
      const re = asRestoreError(e);
      if (re?.kind === "conflict") setConflict({ entry, name: re.name });
      else if (re?.kind === "destination" && re.offer_pick) setElsewhere({ entry, why: re.why });
      else if (re?.kind !== "cancelled") setOutcome({ text: re ? restoreErrorText(re) : String(e), lines: [], error: true });
    } finally {
      setJob(null);
      refreshQuarantine();
    }
  };

  const purge = async (entries: EntryView[]) => {
    setPurgeAsk(null);
    setOutcome(null);
    setJob({ kind: "purge", entries: entries.length, deleted: 0, itemsLeft: entries.length - 1 });
    const channel = makeChannel<JobEvent>();
    channel.onmessage = (e) => {
      if (e.kind === "purge") setJob((j) => (j?.kind === "purge" ? { ...j, deleted: e.deleted, itemsLeft: e.items_left } : j));
    };
    try {
      const r = await invoke<PurgeReport>("purge_items", { entryIds: entries.map((e) => e.id), onEvent: channel });
      const byId = new Map(entries.map((e) => [e.id, e]));
      const done = r.items.filter(([, o]) => o.kind === "deleted").length;
      const lines = r.items
        .filter(([, o]) => o.kind !== "deleted")
        .map(([id, o]) => `${byId.get(id)?.original_path || `#${id}`}: ${purgeOutcomeText(o)}`);
      let text = `완전 삭제: ${done}개 지움`;
      if (r.receipt) {
        const l = receiptLine(r.receipt);
        text += ` · ${l.expected} · ${l.measured}${l.failed ? ` · ${l.failed}` : ""}`;
      }
      setOutcome({ text, lines, error: false });
    } catch (e) {
      setOutcome({ text: `완전 삭제하지 않았습니다: ${String(e)}`, lines: [], error: true });
    } finally {
      setJob(null);
      refreshQuarantine();
    }
  };

  // ----- M5 -----

  const openAiPreview = async () => {
    setAiLine(null);
    try {
      const p = await invoke<AiPreview>("ai_preview", { generation });
      if (p) setAiPreview(p);
    } catch (e) {
      setAiLine({ text: String(e), error: true });
    }
  };

  const sendAi = async () => {
    const p = aiPreview;
    setAiPreview(null);
    if (!p) return;
    setAiRun({ done: 0, total: p.batches });
    try {
      await invoke("run_ai", { generation, seq: p.seq });
    } catch (e) {
      setAiRun(null);
      setAiLine({ text: String(e), error: true });
    }
  };

  // [표에서 보기]: leave the filter, open every parent, then bring the row into view and mark it.
  const showInTable = (id: number) => {
    setAiResults(false);
    setFilter(null);
    if (result) {
      const byId = new Map(result.nodes.map((n) => [n.id, n]));
      setExpanded((prev) => {
        const next = new Set(prev);
        for (let p = byId.get(id)?.parent_id ?? null; p != null; p = byId.get(p)?.parent_id ?? null) next.add(p);
        return next;
      });
    }
    requestAnimationFrame(() => {
      const row = document.querySelector<HTMLElement>(`tr[data-node="${id}"]`);
      if (!row) return;
      row.scrollIntoView({ block: "center" });
      row.classList.add("outline", "outline-2", "-outline-offset-2", "outline-focus");
      setTimeout(() => row.classList.remove("outline", "outline-2", "-outline-offset-2", "outline-focus"), 2500);
    });
  };

  const openQuarantine = () => {
    setView("quarantine");
    setSeenOld(true);
    refreshQuarantine();
  };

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
  const readOnly = result?.nodes[0]?.read_only_volume ?? false;
  const blockedLine = overview?.blocked ?? null;
  // Unread records (administrator, or the file cannot be opened) give no size, not "0 B".
  const takingBytes = overview == null ? 0 : overview.blocked ? null : overview.taking_bytes;
  const moveButton = quarantineButton(sel.total, readOnly, blockedLine, job != null);
  const movedCount = sel.total.selected;
  const showOld = !seenOld && overview != null && overview.old_count > 0;
  const aiCandidates = result?.summary.ai_candidates ?? 0;
  const aiBusy = walking ? "스캔 중입니다" : job != null ? "격리 작업 중입니다" : null;
  const aiBtn = aiButton(aiStatus, aiCandidates, aiBusy);
  const judged = useMemo(() => (result ? aiRows(result.nodes) : []), [result]);
  const showAiBar = result != null && (aiCandidates > 0 || aiRun != null || aiLine != null || judged.length > 0);

  return (
    <div className="flex h-screen flex-col bg-canvas text-fg">
      <header className="flex items-center justify-between gap-6 border-b border-line bg-surface px-6 py-3">
        <div className="flex shrink-0 items-center gap-5">
          <div>
            <h1 className="text-lg font-semibold tracking-tight">ClearCache</h1>
            <p className="text-xs text-fg-muted">큰 폴더를 찾아 지워도 되는지 판정하고, 고른 것만 격리합니다.</p>
          </div>
          <nav aria-label="화면" className="flex rounded-md border border-line-control text-sm">
            {(["scan", "quarantine"] as const).map((v) => (
              <button
                key={v}
                type="button"
                aria-pressed={view === v}
                onClick={() => (v === "quarantine" ? openQuarantine() : setView("scan"))}
                className={`px-3 py-1 tabular-nums first:rounded-l-md last:rounded-r-md focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus ${
                  view === v ? "bg-surface-sunken font-medium text-fg" : "text-fg-secondary hover:bg-control-hover"
                }`}
              >
                {v === "scan" ? "스캔" : quarantineTabText(takingBytes)}
              </button>
            ))}
          </nav>
          <button
            type="button"
            onClick={() => {
              refreshAi();
              setSettings(true);
            }}
            className="rounded-md border border-line-control px-3 py-1 text-sm text-fg-secondary hover:bg-control-hover focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus"
          >
            설정
          </button>
        </div>
        {view === "scan" && <div className="flex min-w-0 items-center gap-3">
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
              disabled={targets.length === 0 || job != null}
              className="shrink-0 rounded-md bg-primary px-3.5 py-1.5 text-sm font-medium text-fg-on-primary hover:bg-primary-hover disabled:bg-primary-disabled"
            >
              스캔
            </button>
          )}
        </div>}
      </header>

      {view === "scan" && busy && <ProgressBar progress={progress} expectedBytes={phase === "walking" ? expectedBytes : null} />}
      {job?.kind === "quarantine" && (
        <QuarantineProgress done={job.done} rows={job.rows} stopping={job.stopping} onStop={stopQuarantine} />
      )}
      {job?.kind === "purge" && (
        <div className="border-b border-line bg-surface px-6 py-2 text-sm tabular-nums text-busy" role="status" aria-busy="true">
          완전 삭제 중 · 지운 파일·폴더 {job.deleted}개 · 남은 항목 {job.itemsLeft + 1}개 / {job.entries}개
        </div>
      )}

      {view === "quarantine" && (
        <main className="flex min-h-0 flex-1 flex-col p-6">
          {error && (
            <div className="mb-4 rounded-md border border-error-border bg-error-bg px-3 py-2 text-sm text-error-fg">{error}</div>
          )}
          {blockedLine && <Notice>{blockedLine}</Notice>}
          {outcome && (
            <div
              className={`mb-3 rounded border px-2.5 py-1.5 text-xs ${outcome.error ? "border-warn-border bg-warn-bg text-warn-fg" : "border-line bg-surface text-fg-body"}`}
              role="status"
            >
              <p className="tabular-nums">{outcome.text}</p>
              {outcome.lines.map((l) => (
                <p key={l} className="mt-0.5 break-all">
                  {l}
                </p>
              ))}
            </div>
          )}
          {overview ? (
            <QuarantineView
              overview={overview}
              locked={job != null || blockedLine != null}
              onRestore={(e) => restore(e, "original")}
              onPurge={setPurgeAsk}
            />
          ) : (
            <div className="px-3 py-16 text-center text-sm text-fg-muted">격리함을 읽는 중입니다…</div>
          )}
        </main>
      )}

      {view === "scan" && result && result.summary.categories.length > 0 && (
        <CategoryStrip
          categories={result.summary.categories}
          nodes={result.nodes}
          total={result.nodes[0]?.tree_bytes ?? 0}
          readOnly={result.nodes[0]?.read_only_volume ?? false}
          filter={filter}
          onFilter={setFilter}
        />
      )}

      {view === "scan" && <main className="flex min-h-0 flex-1 flex-col p-6">
        {error && (
          <div className="mb-4 rounded-md border border-error-border bg-error-bg px-3 py-2 text-sm text-error-fg">{error}</div>
        )}
        {blockedLine && <Notice>{blockedLine}</Notice>}
        {showOld && overview && (
          <Notice>
            {sevenDayText(overview.old_count, overview.old_bytes)}{" "}
            <button type="button" onClick={openQuarantine} className="rounded underline focus-visible:outline-2 focus-visible:outline-focus">
              격리함 보기
            </button>
          </Notice>
        )}
        {moved && <QuarantineResult summary={moved} onClose={() => setMoved(null)} />}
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
        {result?.summary.apps && <AppsLine apps={result.summary.apps} />}
        {refusal && <Notice>{refusal}</Notice>}
        {showAiBar && (
          <AiBar
            button={aiBtn}
            progress={aiRun ? aiProgressText(aiRun.done, aiRun.total) : null}
            line={aiLine}
            results={judged.length > 0 ? { count: judged.length, onOpen: () => setAiResults(true) } : undefined}
            onStart={openAiPreview}
            onCancel={() => invoke("cancel_ai")}
          />
        )}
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
              onSearch={(n) => send("search_folder_name", { id: n.id })}
              onTask={(n) => n.task && setTaskRow({ ...n, task: n.task })}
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
      </main>}

      {view === "scan" && result && (
        <SelectionBar
          selection={sel}
          readOnly={readOnly}
          onClearAuto={() => send("clear_auto_selection", {})}
          onClearAll={() => send("clear_selection", {})}
          quarantine={moveButton}
          takingBytes={takingBytes}
          onQuarantine={() => setConfirmMove(true)}
          onOpenQuarantine={openQuarantine}
        />
      )}
      {view === "scan" && result && <Summary summary={result.summary} />}
      {confirmMove && <ConfirmQuarantine count={movedCount} onCancel={() => setConfirmMove(false)} onConfirm={runQuarantine} />}
      {purgeAsk && <ConfirmPurge entries={purgeAsk} onCancel={() => setPurgeAsk(null)} onConfirm={() => purge(purgeAsk)} />}
      {conflict && (
        <RestoreConflict
          entry={conflict.entry}
          name={conflict.name}
          onCancel={() => setConflict(null)}
          onSideBySide={() => restore(conflict.entry, "side_by_side")}
          onPurgeCopy={() => {
            setPurgeAsk([conflict.entry]);
            setConflict(null);
          }}
        />
      )}
      {elsewhere && (
        <RestoreElsewhere
          entry={elsewhere.entry}
          why={elsewhere.why}
          onCancel={() => setElsewhere(null)}
          onPick={() => restore(elsewhere.entry, "pick_location")}
        />
      )}
      {settings && (
        <AiSettings
          status={aiStatus}
          onSave={async () => {
            try {
              return await invoke<boolean>("save_api_key_from_clipboard");
            } finally {
              refreshAi();
            }
          }}
          onDelete={async () => {
            try {
              await invoke("delete_api_key");
            } finally {
              refreshAi();
            }
          }}
          onClose={() => setSettings(false)}
        />
      )}
      {aiResults && judged.length > 0 && <AiResults rows={judged} bytes={outerBytes(judged.map((n) => ({ path: n.path, bytes: n.tree_bytes })))} onShow={showInTable} onClose={() => setAiResults(false)} />}
      {taskRow && (
        <TaskDialog node={taskRow} onOpenSettings={(page) => invoke("open_settings", { page })} onClose={() => setTaskRow(null)} />
      )}
      {aiPreview && <AiPreviewDialog preview={aiPreview} onCancel={() => setAiPreview(null)} onSend={sendAi} />}
      {modal && result && (
        <WarningModal
          node={modal.node}
          nodes={result.nodes}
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
