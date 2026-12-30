import { describe, expect, it } from "vitest";
import type { AppLink, AppsSummary } from "../types";
import {
  appLinkChip,
  appLinkLine,
  appsLine,
  appsTooltip,
  coreGapLine,
  noteAbove,
  noTraceRows,
  saveText,
  vendorDetail,
  vendorLine,
  vendorSaveText,
} from "./apps";
import { blockedText } from "./grade";
import { alwaysAsks, warningFor } from "./selection";
import { makeNode, makeVerdict } from "./testNodes";

const noTrace = (over: Partial<Extract<AppLink, { state: "no_trace" }>> = {}): AppLink => ({
  state: "no_trace",
  unchanged_days: 143,
  sources: ["uninstall", "steam", "epic"],
  unsupported_launchers: [],
  save_files: 0,
  save_example: null,
  ...over,
});

const summary = (over: Partial<AppsSummary> = {}): AppsSummary => ({
  sources: [
    { source: "uninstall", state: { kind: "ok" }, entries: 400 },
    { source: "programs", state: { kind: "ok" }, entries: 10 },
    { source: "steam", state: { kind: "ok" }, entries: 29 },
    { source: "epic", state: { kind: "absent" }, entries: 0 },
    { source: "gog", state: { kind: "absent" }, entries: 0 },
    { source: "ubisoft", state: { kind: "absent" }, entries: 0 },
    { source: "shortcuts", state: { kind: "failed", why: "시간 초과" }, entries: 0 },
  ],
  unsupported_launchers: [],
  dropped_paths: 0,
  core_gap: null,
  no_trace_count: 0,
  no_trace_bytes: 0,
  ...over,
});

describe("app data notes (M4b L6)", () => {
  it("the reason line says what was checked, never 'unused'", () => {
    expect(appLinkLine(noTrace())).toBe(
      "설치 흔적 없음: 확인한 설치 목록(레지스트리·Steam·Epic)에 없고 143일 동안 바뀌지 않았습니다. 게임 세이브가 있을 수 있습니다.",
    );
    const saves = appLinkLine(noTrace({ save_files: 3, unsupported_launchers: ["Battle.net"] }));
    expect(saves).toContain("세이브로 보이는 파일 3개가 있습니다.");
    expect(saves).toContain("확인하지 못한 런처: Battle.net.");
    expect(appLinkLine({ state: "unknown", why: "최근 90일 안에 바뀜" })).toBe("판단 못함: 최근 90일 안에 바뀜");
    expect(appLinkLine({ state: "installed", name: "Discord", via: "uninstall", running: false })).toContain("Discord(레지스트리)");
    expect(appLinkLine({ state: "installed", name: "Discord", via: "processes", running: true })).toContain("실행 중인 Discord");
    expect(appLinkLine({ state: "install_dir", name: "Discord", via: "uninstall" })).toContain("설치된 앱에서 제거");
    for (const link of [noTrace(), { state: "unknown", why: "x" } as AppLink]) {
      expect(appLinkLine(link)).not.toMatch(/안 쓰는|사용하지 않는/);
    }
    expect(appLinkChip(noTrace())).toBe("설치 흔적 없음");
    expect(vendorLine({ units: 3, no_trace: 1, installed: 0, save_files: 0 })).toBe("3개 중 1개 설치 흔적 없음");
  });

  it("the line above the table names every core list; a gap becomes the warning", () => {
    const line = appsLine(summary({ unsupported_launchers: ["Battle.net"], no_trace_count: 2, no_trace_bytes: 3 * 2 ** 30 }));
    expect(line).toContain("레지스트리 ✓");
    expect(line).toContain("Epic 없음");
    expect(line).toContain("Ubisoft Connect 없음");
    expect(line).toContain("확인 못 한 런처: Battle.net");
    expect(line).toContain("설치 흔적 없는 앱 데이터 2개");
    // None found says so; with a gap the check stopped, so it cannot say "없음".
    expect(appsLine(summary())).toContain("설치 흔적 없는 앱 데이터 없음");
    expect(appsLine(summary({ core_gap: "Steam: 읽지 못함" }))).not.toContain("앱 데이터 없음");
    // A core list missing from the summary is not "없음".
    expect(appsLine(summary({ sources: [] }))).toContain("레지스트리 실패");
    expect(coreGapLine(summary())).toBeNull();
    expect(coreGapLine(summary({ core_gap: "Steam: 라이브러리 D:\\SteamLibrary 연결 안 됨" }))).toContain("판단을 멈췄습니다");
    const tip = appsTooltip(summary({ dropped_paths: 4 }));
    expect(tip).toContain("시작 메뉴: 실패 0개 (시간 초과)");
    expect(tip).toContain("쓸 수 없는 설치 위치 4개");
    expect(tip).toContain("이 PC 밖으로 나가지 않습니다");
  });

  it("the section lists rows in the tree with no trace, largest first", () => {
    const rows = noTraceRows([
      makeNode({ id: 0, parent_id: null }),
      makeNode({ id: 1, tree_bytes: 10, app_link: noTrace() }),
      makeNode({ id: 2, tree_bytes: 30, app_link: noTrace() }),
      makeNode({ id: 3, tree_bytes: 50, app_link: { state: "unknown", why: "x" } }),
      makeNode({ id: 4, tree_bytes: 90, app_link: noTrace(), in_tree: false }),
    ]);
    expect(rows.map((r) => r.id)).toEqual([2, 1]);
  });

  it("save-like files make the warning strong; every noted row asks every time", () => {
    const verdict = makeVerdict();
    const plain = makeNode({ id: 1, verdict, blocked: null });
    const noted = makeNode({ id: 2, verdict, blocked: null, app_link: noTrace() });
    const saves = makeNode({ id: 3, verdict, blocked: null, app_link: noTrace({ save_files: 2, save_example: "Saves\\a.sav" }) });
    expect(warningFor(plain)).toBe("normal");
    expect(warningFor(noted)).toBe("normal");
    expect(warningFor(saves)).toBe("strong");
    expect(alwaysAsks(plain)).toBe(false);
    expect(alwaysAsks(noted)).toBe(true);
    expect(saveText(saves.app_link)).toBe("세이브로 보이는 파일 2개(예: Saves\\a.sav)");
    expect(saveText(noted.app_link)).toBeNull();
  });

  it("install folders and the rows above them say why they cannot be picked", () => {
    expect(blockedText({ kind: "installed_app", name: "Discord" })).toBe(
      "설치된 앱 Discord의 설치 폴더입니다. 설정 > 앱 > 설치된 앱에서 제거하세요",
    );
    expect(blockedText({ kind: "contains_installed_app" })).toBe("안에 설치된 앱의 설치 폴더가 있습니다");
  });
});

describe("vendor rows and rows inside a noted unit (M4b audit P-2)", () => {
  const vendor = (save_files: number) =>
    makeNode({ id: 1, verdict: makeVerdict(), blocked: null, app_vendor: { units: 2, no_trace: 2, installed: 0, save_files } });

  it("a vendor row asks every time, strongly when its no-trace products hold saves", () => {
    expect(warningFor(vendor(1))).toBe("strong");
    expect(warningFor(vendor(0))).toBe("normal");
    expect(alwaysAsks(vendor(0))).toBe(true);
  });

  it("a plain row inside a noted unit follows the unit's note; a rule row does not", () => {
    const unit = makeNode({ id: 1, verdict: makeVerdict(), blocked: null, app_link: noTrace({ save_files: 2 }) });
    const mid = makeNode({ id: 2, parent_id: 1, verdict: makeVerdict(), blocked: null });
    const deep = makeNode({ id: 3, parent_id: 2, verdict: makeVerdict(), blocked: null });
    const cache = makeNode({ id: 4, parent_id: 1, verdict: makeVerdict({ grade: "safe", source: "rule" }), blocked: null });
    const nodes = [makeNode({ id: 0, parent_id: null }), unit, mid, deep, cache];
    expect(noteAbove(nodes, deep)).toBe(unit);
    expect(warningFor(deep, nodes)).toBe("strong");
    expect(alwaysAsks(deep, nodes)).toBe(true);
    expect(noteAbove(nodes, cache)).toBeNull();
    expect(alwaysAsks(cache, nodes)).toBe(false);
    expect(noteAbove(nodes, unit)).toBeNull();
    // Without the rows the screen has no context: the row alone decides.
    expect(warningFor(deep)).toBe("normal");
  });

  it("the vendor line names the installed products it would take", () => {
    expect(vendorDetail({ units: 3, no_trace: 1, installed: 2, save_files: 0 })).toContain("(설치 흔적 없음 1개, 설치됨 2개)");
    expect(vendorDetail({ units: 1, no_trace: 1, installed: 0, save_files: 0 })).toContain("(설치 흔적 없음 1개)");
    expect(vendorSaveText({ units: 1, no_trace: 1, installed: 0, save_files: 0 })).toBeNull();
  });
});

describe("quarantine refusals for app data (M4b L7)", () => {
  it("says the app list was read again", async () => {
    const { skipText } = await import("./quarantine");
    expect(skipText({ kind: "app_check", why: "스캔 뒤 설치됨: OldGame" })).toBe(
      "설치된 앱을 다시 확인해 옮기지 않았습니다: 스캔 뒤 설치됨: OldGame",
    );
  });
});
