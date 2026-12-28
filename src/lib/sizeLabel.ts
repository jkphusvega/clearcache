// What the size column says. The honest-number rules live here, not in components:
// only an `exclusive_bytes` result may be called "실제 확보"; everything else is a maximum,
// an occupancy, or a pending/cancelled state (D13, D16, SPEC "4. 메인 화면").

import type { FlatNode, RowState } from "../types";
import { formatBytes, formatExactBytes } from "./format";

export type SizeKind =
  | "reclaimable" // exclusive_bytes known
  | "max_unverified" // logical only
  | "occupies" // system item
  | "calculating" // accounting pending
  | "cancelled" // accounting cancelled
  | "failed" // accounting could not read the folder (D16)
  | "unmeasured"; // not measured at all

export interface SizeLabel {
  kind: SizeKind;
  text: string;
  /** Extra line under the main text. */
  detail?: string;
  /** "일부만 측정 (N개 폴더 읽기 불가)" when some sub-folders could not be read. */
  partial?: string;
  tooltip?: string;
}

type SizeInput = Pick<
  FlatNode,
  | "logical_bytes"
  | "exclusive_bytes"
  | "shared_bytes"
  | "unverified_files"
  | "unverified_bytes"
  | "vanished_roots"
  | "accounting_failure"
  | "accounting"
  | "partial"
  | "skipped_descendants"
  | "tag"
>;

export const UNMEASURED_TOOLTIP = "측정하지 않음. '스캔되지 않은 용량'에 포함";
export const CHECK_TO_COUNT = "체크하면 실제 확보량을 계산합니다";

/** The row's selection, when the screen has one (T12). */
export interface SizeSel {
  state?: RowState;
  /** Checked right after the scan (3B): its queue place goes to the tooltip only (D5). */
  auto: boolean;
  /** Could be checked now: an unmeasured size then says a check measures it (D22). */
  selectable: boolean;
}

export function sizeLabel(n: SizeInput, sel?: SizeSel): SizeLabel {
  const partial = n.partial ? `일부만 측정 (${n.skipped_descendants}개 폴더 읽기 불가)` : undefined;

  if (n.logical_bytes == null) {
    return { kind: "unmeasured", text: "—", tooltip: UNMEASURED_TOOLTIP };
  }
  const logical = formatBytes(n.logical_bytes);
  // Q3: unconfirmed bytes stay out of "실제 확보" and are shown as a maximum; D23 counts gone
  // Temp members the same way.
  const unverified =
    [
      n.unverified_bytes > 0 ? `미검증 ${formatBytes(n.unverified_bytes)} (최대치)` : undefined,
      n.unverified_files > 0 ? `일부 미검증 ${n.unverified_files}개` : undefined,
      n.vanished_roots > 0 ? `사라짐 ${n.vanished_roots}개(미검증)` : undefined,
    ]
      .filter(Boolean)
      .join(" · ") || undefined;
  // Hover shows exact bytes: the label is rounded (1024-based "GB"), the tooltip is not.
  const exact = (lines: [string, number | null][]) =>
    lines
      .filter((l): l is [string, number] => l[1] != null)
      .map(([k, v]) => `${k}: ${formatExactBytes(v)}`)
      .join("\n");
  const tooltip = exact([["크기", n.logical_bytes]]);

  if (n.accounting === "pending") {
    return { kind: "calculating", text: logical, detail: "확보량 계산 중", partial, tooltip };
  }
  // A checked row on its way (2A, D5): a row the user pressed shows its queue place; an
  // auto-checked one says "계산 중" and keeps the place for the tooltip.
  const st = sel?.state;
  if (st && (st.kind === "queued" || st.kind === "running" || st.kind === "waiting_m2")) {
    const place = st.kind === "queued" ? `대기 중 (${st.position}번째)` : undefined;
    const detail = place && !sel.auto ? place : "확보량 계산 중";
    return {
      kind: "calculating",
      text: logical,
      detail,
      partial,
      tooltip: place && sel.auto ? `${tooltip}\n${place}` : tooltip,
    };
  }
  if (st?.kind === "cancelled") {
    return { kind: "cancelled", text: logical, detail: "확보량 계산 취소됨 · 다시 체크하면 계산합니다", partial, tooltip };
  }
  if (n.accounting === "cancelled") {
    return { kind: "cancelled", text: logical, detail: "확보량 계산 취소됨", partial, tooltip };
  }
  if (n.accounting === "failed") {
    const detail =
      n.accounting_failure === "subfolder_unreadable"
        ? "확보량 계산 실패: 하위 폴더를 읽지 못해 안전 확인 불가"
        : "확보량 계산 실패: 폴더가 사라졌거나 읽을 수 없음";
    return { kind: "failed", text: logical, detail, partial, tooltip };
  }

  const isSystem = n.tag != null;
  if (n.accounting === "done" && n.exclusive_bytes != null) {
    const shared = formatBytes(n.shared_bytes ?? 0);
    const exclusiveName = isSystem ? "Windows와 공유되지 않음" : "실제 확보";
    const doneTooltip = exact([
      ["크기", n.logical_bytes],
      [exclusiveName, n.exclusive_bytes],
      [isSystem ? "Windows와 공유됨" : "공유", n.shared_bytes ?? 0],
      ["미검증(최대치)", n.unverified_bytes > 0 ? n.unverified_bytes : null],
    ]);
    if (isSystem) {
      // WinSxS: neutral wording — "not shared with Windows" is not the same as "removable".
      return {
        kind: "occupies",
        text: `차지하는 크기 ${logical}`,
        detail: [`Windows와 공유되지 않는 파일 ${formatBytes(n.exclusive_bytes)} (전부 확보 가능한 것은 아님)`, unverified]
          .filter(Boolean)
          .join(" · "),
        partial,
        tooltip: doneTooltip,
      };
    }
    return {
      kind: "reclaimable",
      text: `실제 확보 ${formatBytes(n.exclusive_bytes)}`,
      detail: [`공유 ${shared}`, unverified].filter(Boolean).join(" · "),
      partial,
      tooltip: doneTooltip,
    };
  }
  if (isSystem) {
    return { kind: "occupies", text: `차지하는 크기 ${logical}`, partial, tooltip };
  }
  return {
    kind: "max_unverified",
    text: logical,
    detail: n.accounting === "unverified" ? "최대치(미검증) · 동기화 폴더 확인 불가" : "최대치(미검증)",
    partial,
    tooltip: sel?.selectable ? `${tooltip}\n${CHECK_TO_COUNT}` : tooltip,
  };
}
