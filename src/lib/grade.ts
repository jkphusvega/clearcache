// Words and badge styles for verdicts, columns and selection blocks. Mapping only: the grade,
// the column and whether a row can be picked all come from Rust (eng review D15).

import type { Action, AiNote, Blocked, Category, Grade, Protection, Reason, Verdict } from "../types";
import { aiSourceLabel } from "./ai";

export type BadgeKind = "safe" | "likely_safe" | "unknown" | "user_data" | "protected";

export interface Badge {
  kind: BadgeKind;
  label: string;
}

const GRADE_LABEL: Record<Grade, string> = {
  safe: "안전",
  likely_safe: "아마 안전",
  unknown: "모름",
  user_data: "사용자 데이터",
};

/** "보호됨" is a state, not a grade (4A): the item itself is protected. */
export function badgeFor(v: Verdict): Badge {
  if (v.protection?.scope === "self") return { kind: "protected", label: "보호됨" };
  return { kind: v.grade, label: GRADE_LABEL[v.grade] };
}

export function sourceLabel(v: Verdict, ai?: AiNote): string | null {
  if (v.source === "safety") return "안전규칙";
  if (v.source === "rule") return "규칙";
  if (v.source === "ai") return aiSourceLabel(ai);
  return null;
}

export const RULES_FAILED_REASON = "규칙을 불러오지 못함";
export const RULES_FAILED_LINE =
  "내장 규칙을 읽지 못해 모든 폴더를 '모름'으로 표시하고 아무것도 고를 수 없게 막았습니다. 다시 설치하면 고쳐집니다.";
export const SYNC_FAILED_LINE =
  "동기화 폴더 위치를 확인하지 못해 사용자 폴더 정리를 막았습니다. 감지 기록: %LOCALAPPDATA%\\ClearCache\\logs\\scan.log";

/** The reason line under the badge. With the built-in rules missing, unjudged rows say so (2B). */
export function reasonLine(v: Verdict, rulesFailed: boolean): string {
  if (rulesFailed && v.source === "none") return RULES_FAILED_REASON;
  return v.reason;
}

/** Order for the "판정" column sort: 안전 → 아마 안전 → 모름 → 사용자 데이터, 보호됨 last (1C). */
export function badgeRank(v: Verdict | null): number {
  if (!v) return 5;
  return { safe: 0, likely_safe: 1, unknown: 2, user_data: 3, protected: 4 }[badgeFor(v).kind];
}

export interface CategoryInfo {
  name: string;
  /** Under 1080 px (6B). */
  short: string;
  description: string;
}

export const CATEGORY_ORDER: Category[] = [
  "clean_now",
  "needs_review",
  "official_tool",
  "uninstall_app",
  "do_not_touch",
];

export const CATEGORY_INFO: Record<Category, CategoryInfo> = {
  clean_now: {
    name: "바로 정리",
    short: "정리",
    description: "규칙이 안전하다고 본 캐시와 임시 파일입니다. 골라서 격리할 수 있습니다.",
  },
  needs_review: {
    name: "확인 필요",
    short: "확인",
    description: "규칙이 판단하지 못했거나 사용자 데이터인 폴더입니다. 직접 확인한 뒤 고를 수 있습니다.",
  },
  official_tool: {
    name: "공식 도구",
    short: "공식",
    description: "공식 도구로 정리: 파일을 직접 건드리지 않고 Windows 도구로 비웁니다.",
  },
  uninstall_app: {
    name: "앱 제거",
    short: "앱",
    description: "앱 제거로 정리: 설치된 앱의 폴더입니다. 설정의 앱 목록에서 제거하세요.",
  },
  do_not_touch: {
    name: "건드리면 안 됨",
    short: "보호",
    description: "시스템, 자격 증명, 동기화 폴더처럼 옮기면 문제가 생기는 곳입니다.",
  },
};

export const READ_ONLY_CLEAN_NAME = "정리 대상(보기 전용)";
export const STRIP_FOOTNOTE = "스캔 시점 크기 기준, 하드링크 폴더는 크기 칸과 다를 수 있음";

function reasonName(r: Reason): string {
  switch (r.kind) {
    case "system":
      return "시스템 항목";
    case "quarantine":
      return "ClearCache 격리함";
    case "app_folder":
      return "ClearCache 프로그램 폴더";
    case "credential_path":
      return "자격 증명·앱 데이터";
    case "credential_dir":
      return `자격 증명 폴더(${r.name})`;
    case "credential_file":
      return `자격 증명 파일(${r.name})`;
    case "sync_root":
      return "동기화 폴더";
    case "cloud_file":
      return "클라우드 전용 항목";
    case "reparse":
      return "링크";
    case "virtual_disk":
      return "가상 디스크";
    case "drive_root":
      return "드라이브 루트";
    case "user_folder_root":
      return "사용자 폴더 루트";
    case "unresolved":
      return "확인할 수 없는 경로";
    case "unreadable":
      return "읽지 못한 하위 폴더";
  }
}

export function protectionText(p: Protection): string {
  const r = p.reason;
  if (r.kind === "unreadable") return "하위 폴더를 읽지 못해 안전 확인 불가";
  if (p.scope === "contains") {
    if (r.kind === "virtual_disk") return "가상 디스크 포함";
    return `안에 ${reasonName(r)}이(가) 있음`;
  }
  switch (r.kind) {
    case "system":
      return "시스템 (보호됨)";
    case "credential_path":
    case "credential_dir":
    case "credential_file":
      return "자격 증명·앱 데이터 (보호됨)";
    case "sync_root":
      return "동기화 폴더 안";
    case "cloud_file":
      return "클라우드 전용 항목 (보호됨)";
    case "reparse":
      return "링크";
    case "virtual_disk":
      return "가상 디스크 포함";
    case "drive_root":
    case "user_folder_root":
      return `${reasonName(r)}는 통째로 옮기지 않습니다`;
    case "unresolved":
      return "경로를 확인할 수 없어 보호합니다";
    case "quarantine":
      return "ClearCache 격리함 (보호됨)";
    case "app_folder":
      return "ClearCache 프로그램 폴더 (보호됨)";
  }
}

const ACTION_TEXT: Record<Action, string> = {
  quarantine: "격리할 수 있는 항목입니다",
  official_tool: "공식 도구로 정리하는 항목입니다",
  uninstall_app: "앱 제거로 정리하는 항목입니다",
  explain_only: "설명만 하는 항목입니다",
};

/** Why the checkbox is disabled (6A tooltip). */
export function blockedText(b: Blocked): string {
  switch (b.kind) {
    case "protected":
      return protectionText(b.protection);
    case "protection_unresolved":
      return `보호 위치를 확인하지 못해 막았습니다 (${b.what})`;
    case "sync_detection_failed":
      return "동기화 폴더 위치를 확인하지 못해 막았습니다";
    case "read_only_volume":
      return "보기 전용 드라이브는 선택할 수 없습니다";
    case "not_quarantine":
      return ACTION_TEXT[b.action];
    case "contents_only":
      return "폴더 자체는 옮기지 않습니다. 아래 '7일 넘게 쓰이지 않은 항목'을 고르세요";
    case "small_items":
      return "표에 없는 작은 항목 모음입니다. 탐색기에서 확인하세요";
    case "not_judged":
      return "판정하지 못해 고를 수 없습니다";
    case "repo_history":
      return "저장소 기록(.git)은 따로 고를 수 없습니다. 저장소를 없애려면 저장소 폴더 전체를 고르세요";
    case "rules_unavailable":
      return "정리 규칙을 읽지 못해 고를 수 없습니다";
    case "unidentified":
      return "스캔 직후 이 항목을 열어 확인하지 못해 고를 수 없습니다. 다시 스캔하세요";
    case "quarantined":
      return "격리함으로 옮겼습니다";
    case "installed_app":
      return `설치된 앱 ${b.name}의 설치 폴더입니다. 설정 > 앱 > 설치된 앱에서 제거하세요`;
    case "contains_installed_app":
      return "안에 설치된 앱의 설치 폴더가 있습니다";
  }
}

