// Words for the AI classifier (M5). Which rows go, what is sent and what comes back are Rust's
// (`core/ai`); the screen only shows them and sends ids, a generation and a preview number.

import type { AiDone, AiNote, AiStatus, FlatNode } from "../types";
import { formatBytes } from "./format";

export const FREE_TIER_LINE =
  "무료 등급 키면 Google이 보낸 내용을 제품 개선에 쓸 수 있습니다. 유료 등급(결제 사용)은 쓰지 않습니다.";
export const SENT_LINE =
  "폴더마다 경로(사용자 이름은 <USER>로 바꿈), 크기, 파일 수, 확장자 비율, 마지막 수정일, 큰 하위 폴더 이름만 보냅니다. 파일 이름과 내용은 보내지 않습니다.";
export const CLIPBOARD_HISTORY_LINE =
  "클립보드 기록(Win+V)을 켜 두었다면 키가 기록에 남을 수 있습니다. 저장한 뒤 기록에서 지우세요. '다른 장치와 동기화'를 켰다면 복사하는 순간 다른 기기로도 갑니다.";
export const KEY_HOW_LINE =
  "Google AI Studio에서 Gemini API 키를 만들어 복사한 뒤 [클립보드의 키 저장]을 누르세요. 키는 Windows 자격 증명 관리자에 저장되고 화면에는 나오지 않습니다.";
export const AI_WARNING_LINE = "AI가 판정했습니다. 틀릴 수 있으니 직접 확인하세요.";
export const NO_KEY_TOOLTIP = "설정에서 API 키를 저장하세요";

/** The source next to the badge for an AI verdict: "AI", or "AI(기록, N일 전)" from the cache. */
export function aiSourceLabel(note: AiNote | undefined): string {
  const days = note?.cached_days;
  if (days == null) return "AI";
  return days === 0 ? "AI(기록, 오늘)" : `AI(기록, ${days}일 전)`;
}

export function keyStatusText(s: AiStatus | null): string {
  if (!s) return "확인 중…";
  if (s.key_unreadable) return "저장된 키를 읽지 못했습니다. 다시 저장하세요.";
  return s.has_key ? "저장됨" : "없음";
}

export function savedText(clipboardCleared: boolean): string {
  return clipboardCleared
    ? "키를 저장하고 클립보드를 비웠습니다."
    : "키를 저장했습니다. 클립보드가 그새 바뀌어 비우지 않았습니다.";
}

export interface AiButton {
  label: string;
  /** Why it cannot be pressed; `undefined` when it can. */
  disabled?: string;
}

/** [AI로 판정 (N개)]: off without a key, with nothing to send, or while something runs. */
export function aiButton(status: AiStatus | null, candidates: number, busy: string | null): AiButton {
  const label = candidates > 0 ? `AI로 판정 (${candidates}개)` : "AI로 판정";
  if (!status?.has_key) return { label, disabled: NO_KEY_TOOLTIP };
  if (candidates === 0) return { label, disabled: "AI에 보낼 1GB 이상의 '모름' 폴더가 없습니다" };
  if (busy) return { label, disabled: busy };
  return { label };
}

export function aiProgressText(done: number, total: number): string {
  return `AI 판정 중 (${done}/${total})`;
}

/** The line after a run: what came back and, if it stopped, why. */
export function aiDoneText(d: AiDone): string {
  const parts = [`AI 판정: ${d.judged}개 판정`];
  if (d.missing > 0) parts.push(`답 없음 ${d.missing}개(모름 그대로)`);
  if (d.unreadable > 0) parts.push(`읽지 못한 응답 ${d.unreadable}번`);
  const line = parts.join(" · ");
  return d.error ? `${line}. ${d.error}` : line;
}

/** Rows the AI judged (this run or the cache), biggest first: what [결과 보기] lists. */
export function aiRows(nodes: FlatNode[]): FlatNode[] {
  return nodes.filter((n) => n.verdict?.source === "ai").sort((a, b) => b.tree_bytes - a.tree_bytes);
}

/** Total bytes of folders by path: one inside another listed folder is already counted in it
 *  (a toolchain and the toolchains folder holding it are both sent and both judged). */
export function outerBytes(folders: { path: string; bytes: number }[]): number {
  // Not case folded: the paths come from one listing, and a case-sensitive folder may hold
  // both `Foo` and `foo` (audit M5 참고 9).
  const dirs = folders.map((f) => f.path.replace(/\\+$/, "") + "\\");
  return folders
    .filter((_, i) => !dirs.some((d, j) => j !== i && dirs[i].startsWith(d) && dirs[i] !== d))
    .reduce((s, f) => s + f.bytes, 0);
}

/** A folder inside `node` that the AI called user data (audit M5 P-2): choosing `node` takes
 *  it along, whatever `node`'s own verdict says. The first one in the table's order. */
export function aiUserDataInside(nodes: readonly FlatNode[], node: FlatNode): FlatNode | null {
  const parent = new Map(nodes.map((n) => [n.id, n.parent_id]));
  for (const n of nodes) {
    if (n.id === node.id || n.verdict?.source !== "ai" || n.verdict.grade !== "user_data") continue;
    for (let p = n.parent_id; p != null; p = parent.get(p) ?? null) if (p === node.id) return n;
  }
  return null;
}

/** 0.87 → "87%". */
export function confidenceText(c: number): string {
  return `${Math.round(Math.min(1, Math.max(0, c)) * 100)}%`;
}

export function shareText(exts: { ext: string; percent: number }[]): string {
  return exts.map((e) => `${e.ext || "(없음)"} ${e.percent}%`).join(", ") || "—";
}

export function previewTitle(count: number, bytes: number): string {
  return `AI에 보낼 폴더 ${count}개 (${formatBytes(bytes)})`;
}
