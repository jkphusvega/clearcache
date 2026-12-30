// The words of the M4 screens (plan "7. 화면"): the quarantine button, job results, the
// quarantine list, purge and restore outcomes, receipts. Rust decides everything; this only
// says it. Paths here are shown, never sent back: commands take row and record ids.

import type {
  EntryStatus,
  EntryView,
  ItemRefusal,
  ItemResult,
  PurgeOutcome,
  PurgeSkip,
  Receipt,
  RestoreError,
  Skip,
  TotalView,
} from "../types";
import { formatBytes } from "./format";
import { blockedText, protectionText } from "./grade";

export const QUARANTINE_NOTE = "격리만으로는 공간이 늘지 않습니다. 격리함에서 비워야 확보됩니다.";
export const RESTORABLE_LINE = "격리는 격리함에서 복원할 수 있습니다.";
export const RECEIPT_CAUTION = "측정 중 다른 활동(업데이트, 페이지 파일, 동기화)이 있으면 차이가 달라질 수 있습니다";

export interface ButtonState {
  label: string;
  /** Why the button is off; `undefined` when it can be pressed. */
  disabled?: string;
}

/** [선택 항목 격리 (N GB)] on the selection bar, off with its reason (7. 화면). */
export function quarantineButton(total: TotalView, readOnly: boolean, blocked: string | null, jobRunning: boolean): ButtonState {
  const label = `선택 항목 격리 (${formatBytes(total.exclusive_bytes + total.unverified_bytes)})`;
  let disabled: string | undefined;
  if (blocked) disabled = blocked;
  else if (jobRunning) disabled = "격리 작업 중입니다";
  else if (readOnly) disabled = "보기 전용 드라이브는 격리할 수 없습니다";
  else if (total.selected === 0 && total.calculating === 0) disabled = "고른 항목이 없습니다";
  else if (total.calculating > 0) disabled = "확보량 계산이 끝나야 격리할 수 있습니다";
  else if (total.status === "recounting") disabled = "합계를 계산하는 중입니다";
  return { label, disabled };
}

/** `null`: the records were not read (run as administrator, or they cannot be opened), so
 *  how much the quarantine takes is not known and no number is shown. */
export function takingText(bytes: number | null): string {
  return bytes == null ? "격리함: 크기 모름" : `격리함: ${formatBytes(bytes)} (아직 공간 차지 중)`;
}

/** The top bar's [격리함] tab: its size only when the records were read. */
export function quarantineTabText(bytes: number | null): string {
  return bytes == null ? "격리함" : `격리함 (${formatBytes(bytes)})`;
}

export function confirmQuarantineText(count: number): string {
  return `${count}개 항목을 격리함으로 옮깁니다. 격리함에서 복원할 수 있습니다.`;
}

export function sevenDayText(count: number, bytes: number): string {
  return `격리한 지 7일이 지난 항목 ${count}개(${formatBytes(bytes)})는 비워도 됩니다`;
}

function refusalText(r: ItemRefusal): string {
  switch (r.kind) {
    case "protected":
      return protectionText(r.protection);
    case "sync_detection_failed":
      return "동기화 폴더 위치를 확인하지 못해 막았습니다";
    case "protection_unresolved":
      return `보호 위치를 확인하지 못해 막았습니다 (${r.what})`;
    case "missing":
      return "사라졌거나 읽을 수 없습니다";
    case "changed":
      return "스캔 뒤 폴더·파일 종류가 바뀌었습니다";
  }
}

/** Why one item stayed where it was. */
export function skipText(s: Skip): string {
  switch (s.kind) {
    case "blocked":
      return blockedText(s.blocked);
    case "refused":
      return refusalText(s.refusal);
    case "outside":
      return s.why;
    case "changed":
      return `스캔 뒤 바뀜: ${s.what}`;
    case "other_volume":
      return "격리함과 다른 드라이브에 있습니다";
    case "app_running":
      return `${s.app}을(를) 먼저 종료하세요`;
    case "apps_unknown":
      return `실행 중인 프로그램을 확인하지 못했습니다 (${s.why})`;
    case "app_check":
      return `설치된 앱을 다시 확인해 옮기지 않았습니다: ${s.why}`;
    case "recent":
      return "그사이 만들거나 고친 임시 파일입니다";
    case "in_use":
      return `사용 중입니다 (${s.code})`;
    case "failed":
      return `옮기지 못했습니다: ${s.error}`;
    case "no_id":
      return "스캔 때 확인하지 못한 항목입니다. 다시 스캔하세요";
    case "bad_name":
      return "기록할 수 없는 이름입니다";
    case "cancelled":
      return "중지해서 옮기지 않았습니다";
    case "stopped":
      return "작업이 멈춰 옮기지 않았습니다";
  }
}

export interface SkipGroup {
  reason: string;
  paths: string[];
}

export interface JobResult {
  moved: number;
  movedBytes: number;
  skipped: SkipGroup[];
}

/** The result groups after a quarantine job: what moved, and what stayed by reason. */
export function jobResult(items: ItemResult[]): JobResult {
  const out: JobResult = { moved: 0, movedBytes: 0, skipped: [] };
  const groups = new Map<string, string[]>();
  for (const it of items) {
    if (it.outcome.kind === "moved") {
      out.moved++;
      out.movedBytes += it.outcome.bytes;
      continue;
    }
    const reason = skipText(it.outcome.skip);
    const list = groups.get(reason) ?? [];
    list.push(it.path);
    groups.set(reason, list);
  }
  out.skipped = [...groups].map(([reason, paths]) => ({ reason, paths }));
  return out;
}

export function statusText(e: EntryView): string {
  const text: Record<EntryStatus, string> = {
    held: "보관 중",
    partial: e.remaining_bytes != null ? `일부 삭제됨 · 남은 ${formatBytes(e.remaining_bytes)}` : "일부 삭제됨 · 남은 크기 모름",
    missing: "찾을 수 없음",
    orphan: "기록 없는 항목",
    moving: "옮기는 중",
    restoring: "복원 중",
    purging: "지우는 중",
    restored: "복원됨",
    deleted: "삭제됨",
  };
  return text[e.status];
}

/** The entry still has its original place and is whole. */
export function canRestore(e: EntryView): boolean {
  return e.status === "held";
}

export function canPurge(e: EntryView): boolean {
  return e.status === "held" || e.status === "partial" || e.status === "orphan";
}

/** What the entry takes now: what is left of a partial one, else its size. */
export function entryBytes(e: EntryView): number {
  return e.status === "partial" ? (e.remaining_bytes ?? e.size_logical) : e.size_logical;
}

/** An orphan has no original place: its folder name is all there is. */
export function entryPath(e: EntryView): string {
  return e.original_path || `(원래 위치 모름) ${e.item_name || `#${e.id}`}`;
}

function purgeSkipText(s: PurgeSkip): string {
  switch (s.kind) {
    case "not_found":
      return "격리 기록이 없습니다";
    case "not_purgeable":
      return `완전 삭제할 수 없는 상태입니다(${s.status})`;
    case "gone":
      return "격리함에 없습니다. 찾을 수 없음으로 기록했습니다";
    case "failed":
      return `지우지 못했습니다: ${s.error}`;
  }
}

export function purgeOutcomeText(o: PurgeOutcome): string {
  switch (o.kind) {
    case "deleted":
      return "완전히 지웠습니다";
    case "partial":
      return `일부 남음: ${o.failed}개를 지우지 못했습니다 (${o.remaining_bytes != null ? `남은 ${formatBytes(o.remaining_bytes)}` : "남은 크기 모름"}). 다시 완전 삭제하면 이어서 지웁니다`;
    case "skipped":
      return purgeSkipText(o.why);
  }
}

/** A restore that did not happen, said plainly; `conflict` opens its own dialog instead. */
export function restoreErrorText(e: RestoreError): string {
  switch (e.kind) {
    case "refused":
      return e.why;
    case "not_found":
      return "격리 기록이 없습니다";
    case "not_held":
      return "보관 중인 항목만 복원할 수 있습니다";
    case "item_changed":
      return `격리함의 항목이 바뀌어 복원하지 않았습니다: ${e.what}`;
    case "destination":
      return `그 위치에 복원할 수 없습니다: ${e.why}`;
    case "conflict":
      return `같은 이름이 이미 있습니다: ${e.name}`;
    case "cancelled":
      return "폴더 고르기를 취소했습니다";
    case "in_use":
      return `사용 중이라 복원하지 못했습니다 (${e.code})`;
    case "failed":
      return `복원하지 못했습니다: ${e.error}`;
  }
}

/** A restore error as it comes from `invoke`. */
export function asRestoreError(e: unknown): RestoreError | null {
  if (e && typeof e === "object" && "kind" in e && typeof (e as { kind: unknown }).kind === "string") return e as RestoreError;
  return null;
}

function signedBytes(n: number): string {
  return n < 0 ? `-${formatBytes(-n)}` : formatBytes(n);
}

export interface ReceiptLine {
  expected: string;
  measured: string;
  failed: string | null;
}

/** A receipt as measured: the estimate is for show, the measure is the free-space difference
 * and is never corrected (plan 6, "영수증 숫자의 정직함"). */
export function receiptLine(r: Receipt): ReceiptLine {
  return {
    expected: r.expected_bytes != null ? `예상 ${formatBytes(r.expected_bytes)}` : "예상 —",
    measured: r.measured_bytes != null ? `실측 ${signedBytes(r.measured_bytes)}` : "실측 —(여유 공간을 읽지 못함)",
    failed: r.failed_items > 0 ? `지우지 못한 것 ${r.failed_items}개` : null,
  };
}
