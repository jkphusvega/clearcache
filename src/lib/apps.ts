// Words for leftover app data (M4b, plan "화면"). The notes themselves come from Rust
// (`core/apps/link.rs`); here only how they are said. The badge stays "모름": the note is the
// reason line under it, never a grade.

import type { AppLink, AppSource, AppsSummary, FlatNode, SourceState, VendorSummary } from "../types";
import { formatBytes } from "./format";

/** Same words as Rust `AppSource::label`. */
export const SOURCE_LABEL: Record<AppSource, string> = {
  uninstall: "레지스트리",
  programs: "사용자 앱 폴더",
  steam: "Steam",
  epic: "Epic",
  gog: "GOG",
  ubisoft: "Ubisoft Connect",
  store: "스토어 앱",
  shortcuts: "시작 메뉴",
  package_managers: "패키지 관리자",
  processes: "실행 중인 프로그램",
};

/** "설치 흔적 없음" needs every one of these read (Rust `AppSource::is_core`). */
export const CORE_SOURCES: AppSource[] = ["uninstall", "programs", "steam", "epic", "gog", "ubisoft"];

export const NO_TRACE_SECTION = "설치 흔적 없는 앱 데이터";
/** Why the section has no group check (plan: one press must not pick dozens of others' data). */
export const ONE_BY_ONE = "하나씩 확인해서 고르세요";
export const SAVE_HINT = "게임 세이브나 설정이 들어 있을 수 있습니다. 클라우드 저장을 쓰는지 확인하세요.";
/** The link on a row the app could not place (Rust `search_folder_name`). */
export const SEARCH_LABEL = "구글에서 검색";
export const SEARCH_TIP = "이 폴더 이름만 구글 검색으로 보냅니다. 경로와 설치된 앱 목록은 보내지 않습니다.";

/** Rows that offer the search: "판단 못함" and "설치 흔적 없음" (Rust `search::offered`). */
export function searchable(link: AppLink | undefined): boolean {
  return link?.state === "unknown" || link?.state === "no_trace";
}

export const PLAYER_PREFS_HINT =
  "Unity 게임의 설정(PlayerPrefs)은 레지스트리에 있어 이 폴더를 비워도 남습니다. ClearCache는 레지스트리를 건드리지 않습니다.";
export const UNINSTALL_HINT = "설정 > 앱 > 설치된 앱에서 제거하세요.";

function sourcesText(sources: AppSource[]): string {
  return sources.map((s) => SOURCE_LABEL[s]).join("·");
}

/** The reason line under the badge for a row with a note. */
export function appLinkLine(link: AppLink): string {
  switch (link.state) {
    case "installed":
      return link.running
        ? `설치됨: 실행 중인 ${link.name}이(가) 이 폴더에서 실행됩니다.`
        : `설치됨: ${link.name}(${SOURCE_LABEL[link.via]})의 데이터로 보입니다.`;
    case "install_dir":
      return `설치된 앱 ${link.name}의 설치 폴더입니다. ${UNINSTALL_HINT}`;
    case "no_trace": {
      const days = link.unchanged_days != null ? ` ${link.unchanged_days}일 동안 바뀌지 않았습니다.` : "";
      const saves =
        link.save_files > 0 ? ` 세이브로 보이는 파일 ${link.save_files}개가 있습니다.` : " 게임 세이브가 있을 수 있습니다.";
      const launchers =
        link.unsupported_launchers.length > 0 ? ` 확인하지 못한 런처: ${link.unsupported_launchers.join(", ")}.` : "";
      return `설치 흔적 없음: 확인한 설치 목록(${sourcesText(link.sources)})에 없고${days}${saves}${launchers}`;
    }
    case "unknown":
      return `판단 못함: ${link.why}`;
  }
}

/** A short chip next to the name. */
export function appLinkChip(link: AppLink): string {
  switch (link.state) {
    case "installed":
      return link.running ? "실행 중" : "설치됨";
    case "install_dir":
      return "설치 폴더";
    case "no_trace":
      return "설치 흔적 없음";
    case "unknown":
      return "판단 못함";
  }
}

/** A vendor folder: its products are noted one by one, it only counts them. */
export function vendorLine(v: VendorSummary): string {
  return `${v.units}개 중 ${v.no_trace}개 설치 흔적 없음`;
}

/** A vendor row's 근거 in the warning: choosing it takes every product (M4b audit P-2). */
export function vendorDetail(v: VendorSummary): string {
  const installed = v.installed > 0 ? `, 설치됨 ${v.installed}개` : "";
  return `여러 앱의 데이터가 든 회사 폴더입니다. 안의 앱 데이터 ${v.units}개(설치 흔적 없음 ${v.no_trace}개${installed})가 모두 함께 옮겨집니다. ${ONE_BY_ONE}.`;
}

/** The strong warning's words for a vendor row whose "설치 흔적 없음" products hold saves. */
export function vendorSaveText(v: VendorSummary | undefined): string | null {
  return v && v.save_files > 0 ? `안의 설치 흔적 없는 앱에 세이브로 보이는 파일 ${v.save_files}개` : null;
}

/** The nearest folder row above `node` with a note, for a "모름" row left inside a noted unit
 * (M4b audit P-2): that note speaks for it. Rust checks the same note again before quarantine. */
export function noteAbove(nodes: readonly FlatNode[], node: FlatNode): FlatNode | null {
  if (node.app_link || node.verdict?.source !== "none") return null;
  // Rows are indexed by id; a list that is not, or a loop, ends the walk.
  let p = node.parent_id;
  for (let steps = 0; p != null && steps < nodes.length; steps++) {
    const up = nodes[p];
    if (up?.id !== p) return null;
    if (up.app_link) return up;
    p = up.parent_id;
  }
  return null;
}

function stateMark(s: SourceState): string {
  switch (s.kind) {
    case "ok":
      return "✓";
    case "absent":
      return "없음";
    case "failed":
      return "실패";
    case "partial":
      return "일부";
  }
}

/** The line above the table: what the installed-app check read. */
export function appsLine(a: AppsSummary): string {
  const core = CORE_SOURCES.map((src) => {
    const s = a.sources.find((x) => x.source === src);
    return `${SOURCE_LABEL[src]} ${s ? stateMark(s.state) : "실패"}`;
  });
  let line = `설치 목록: ${core.join(" · ")}`;
  if (a.unsupported_launchers.length > 0) line += ` · 확인 못 한 런처: ${a.unsupported_launchers.join(", ")}`;
  if (a.no_trace_count > 0) line += ` · 설치 흔적 없는 앱 데이터 ${a.no_trace_count}개 (${formatBytes(a.no_trace_bytes)})`;
  // Only a full check can say there are none; a gap shows the warning instead.
  else if (!a.core_gap) line += " · 설치 흔적 없는 앱 데이터 없음";
  return line;
}

/** Shown as a warning when a core source was not read. */
export function coreGapLine(a: AppsSummary): string | null {
  return a.core_gap ? `설치 목록 일부를 읽지 못해 '설치 흔적 없음' 판단을 멈췄습니다(${a.core_gap})` : null;
}

/** Every source with its state, count and reason, for the line's tooltip. */
export function appsTooltip(a: AppsSummary): string {
  const lines = a.sources.map((s) => {
    const why = s.state.kind === "failed" || s.state.kind === "partial" ? ` (${s.state.why})` : "";
    return `${SOURCE_LABEL[s.source]}: ${stateMark(s.state)} ${s.entries}개${why}`;
  });
  if (a.dropped_paths > 0) lines.push(`쓸 수 없는 설치 위치 ${a.dropped_paths}개는 버렸습니다`);
  lines.push("설치된 앱 목록은 이 PC 밖으로 나가지 않습니다");
  return lines.join("\n");
}

/** The rows of the "설치 흔적 없는 앱 데이터" section, largest first. */
export function noTraceRows(nodes: FlatNode[]): FlatNode[] {
  return nodes
    .filter((n) => n.in_tree && n.app_link?.state === "no_trace")
    .sort((a, b) => b.tree_bytes - a.tree_bytes);
}

/** Save-like files the strong warning names, or null. */
export function saveText(link: AppLink | undefined): string | null {
  if (link?.state !== "no_trace" || link.save_files === 0) return null;
  const example = link.save_example ? `(예: ${link.save_example})` : "";
  return `세이브로 보이는 파일 ${link.save_files}개${example}`;
}
