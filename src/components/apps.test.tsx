// @vitest-environment jsdom
// M4b L6: leftover app data on screen. The section has no group box, every noted row asks every
// time with no "다시 묻지 않기", and save-like files make the warning strong.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import type { AppLink, FlatNode } from "../types";
import { makeNode, makeVerdict } from "../lib/testNodes";
import { FolderTree } from "./FolderTree";
import { WarningModal } from "./WarningModal";
import { AppsLine } from "./AppsLine";
import { NO_TRACE_SECTION, ONE_BY_ONE, SAVE_HINT, SEARCH_LABEL } from "../lib/apps";

afterEach(cleanup);

const noTrace = (save_files = 0): AppLink => ({
  state: "no_trace",
  unchanged_days: 200,
  sources: ["uninstall", "steam"],
  unsupported_launchers: [],
  save_files,
  save_example: save_files > 0 ? "Saves\\slot1.sav" : null,
});

function tree(nodes: FlatNode[], onPress = vi.fn(), onPressGroup = vi.fn()) {
  return (
    <FolderTree
      nodes={nodes}
      groups={[]}
      expanded={new Set()}
      onToggle={() => {}}
      openGroups={new Set()}
      onToggleGroup={() => {}}
      sort="size"
      onSort={() => {}}
      filter={null}
      rulesFailed={false}
      onPress={onPress}
      onPressGroup={onPressGroup}
    />
  );
}

describe("구글에서 검색", () => {
  it("is offered on 판단 못함 and 설치 흔적 없음 rows only, and sends the row", async () => {
    const user = userEvent.setup();
    const onSearch = vi.fn();
    const v = makeVerdict();
    const nodes = [
      makeNode({ id: 0, parent_id: null, tree_bytes: 10 ** 9 }),
      makeNode({ id: 1, name: "ms-playwright", verdict: v, app_link: { state: "unknown", why: "최근 90일 안에 바뀜" } }),
      makeNode({ id: 2, name: "oldgame", verdict: v, app_link: noTrace() }),
      makeNode({ id: 3, name: "Aside", verdict: v, app_link: { state: "installed", name: "Aside", via: "uninstall", running: false } }),
      makeNode({ id: 4, name: "plain", verdict: v }),
    ];
    render(
      <FolderTree
        nodes={nodes}
        groups={[]}
        expanded={new Set([0])}
        onToggle={() => {}}
        openGroups={new Set()}
        onToggleGroup={() => {}}
        sort="size"
        onSort={() => {}}
        filter={null}
        rulesFailed={false}
        onSearch={onSearch}
      />,
    );
    expect(screen.queryByRole("button", { name: `Aside ${SEARCH_LABEL}` })).toBeNull();
    expect(screen.queryByRole("button", { name: `plain ${SEARCH_LABEL}` })).toBeNull();
    expect(screen.getAllByRole("button", { name: `oldgame ${SEARCH_LABEL}` }).length).toBeGreaterThan(0);
    await user.click(screen.getByRole("button", { name: `ms-playwright ${SEARCH_LABEL}` }));
    expect(onSearch).toHaveBeenCalledTimes(1);
    expect(onSearch.mock.calls[0][0].id).toBe(1);
  });
});

describe("설치 흔적 없는 앱 데이터 section", () => {
  const leftovers = Array.from({ length: 250 }, (_, i) =>
    makeNode({ id: i + 1, name: `game${i}`, tree_bytes: 1000 - i, verdict: makeVerdict(), blocked: null, app_link: noTrace() }),
  );
  const nodes = [makeNode({ id: 0, parent_id: null, tree_bytes: 10 ** 9 }), ...leftovers];

  it("has no group check: its box is disabled and says to pick one by one", async () => {
    const user = userEvent.setup();
    const onPress = vi.fn();
    const onPressGroup = vi.fn();
    render(tree(nodes, onPress, onPressGroup));
    expect(screen.getByText(NO_TRACE_SECTION)).toBeTruthy();
    const head = screen.getByRole("checkbox", { name: `${NO_TRACE_SECTION} × 250개 선택` });
    expect(head.getAttribute("aria-disabled")).toBe("true");
    expect(document.getElementById(head.getAttribute("aria-describedby") ?? "")?.textContent).toBe(ONE_BY_ONE);
    await user.click(head);
    head.focus();
    await user.keyboard(" ");
    expect(onPress).not.toHaveBeenCalled();
    expect(onPressGroup).not.toHaveBeenCalled();
  });

  it("opens in pages of 200, and each row is pressed on its own", async () => {
    const user = userEvent.setup();
    const onPress = vi.fn();
    render(tree(nodes, onPress));
    // The section comes before the folder tree.
    await user.click(screen.getAllByRole("button", { name: "펼치기" })[0]);
    const boxes = () => screen.getAllByRole("checkbox").filter((b) => /^game\d+ 선택$/.test(b.getAttribute("aria-label") ?? ""));
    expect(boxes()).toHaveLength(200);
    await user.click(screen.getByRole("button", { name: "나머지 50개 중 50개 더 보기" }));
    expect(boxes()).toHaveLength(250);
    await user.click(boxes()[0]);
    expect(onPress).toHaveBeenCalledTimes(1);
    expect(onPress.mock.calls[0][0].id).toBe(1);
    expect(screen.getAllByText(/^설치 흔적 없음: 확인한 설치 목록\(레지스트리·Steam\)에 없고 200일/).length).toBeGreaterThan(0);
  });

  it("a vendor folder shows its count, an install folder why it is blocked", () => {
    const vendor = makeNode({ id: 1, name: "Studio", tree_bytes: 500, verdict: makeVerdict(), blocked: null, app_vendor: { units: 3, no_trace: 1, installed: 0, save_files: 0 } });
    const install = makeNode({
      id: 2,
      parent_id: 1,
      name: "Game",
      tree_bytes: 400,
      verdict: makeVerdict({ action: "uninstall_app" }),
      category: "uninstall_app",
      blocked: { kind: "installed_app", name: "Game" },
      app_link: { state: "install_dir", name: "Game", via: "steam" },
    });
    render(
      <FolderTree
        nodes={[makeNode({ id: 0, parent_id: null, tree_bytes: 900 }), vendor, install]}
        groups={[]}
        expanded={new Set([0, 1])}
        onToggle={() => {}}
        openGroups={new Set()}
        onToggleGroup={() => {}}
        sort="size"
        onSort={() => {}}
        filter={null}
        rulesFailed={false}
      />,
    );
    expect(screen.getByText("3개 중 1개 설치 흔적 없음")).toBeTruthy();
    const box = screen.getByRole("checkbox", { name: "Game 선택" });
    expect(box.getAttribute("aria-disabled")).toBe("true");
    expect(screen.getByText("설치 폴더")).toBeTruthy();
  });
});

describe("WarningModal for app data", () => {
  function Harness({
    node,
    nodes = [node],
    kind,
    onConfirm,
  }: {
    node: FlatNode;
    nodes?: FlatNode[];
    kind: "normal" | "strong";
    onConfirm: (d: boolean) => void;
  }) {
    const [open, setOpen] = useState(true);
    return open ? (
      <WarningModal
        node={node}
        nodes={nodes}
        kind={kind}
        rulesFailed={false}
        onCancel={() => setOpen(false)}
        onConfirm={(d) => {
          onConfirm(d);
          setOpen(false);
        }}
      />
    ) : null;
  }

  it("no saves: the note and the save hint, and no 다시 묻지 않기", async () => {
    const user = userEvent.setup();
    const onConfirm = vi.fn();
    const node = makeNode({ id: 1, path: "C:\\Users\\me\\AppData\\Local\\OldGame", verdict: makeVerdict(), blocked: null, app_link: noTrace() });
    render(<Harness node={node} kind="normal" onConfirm={onConfirm} />);
    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain("설치 흔적을 찾지 못한 앱 데이터입니다");
    expect(dialog.textContent).toContain("설치 흔적 없음: 확인한 설치 목록");
    expect(dialog.textContent).toContain(SAVE_HINT);
    expect(dialog.textContent).toContain("PlayerPrefs");
    expect(screen.queryByText("이번 스캔 동안 다시 묻지 않기")).toBeNull();
    await user.click(screen.getByRole("button", { name: "선택" }));
    expect(onConfirm).toHaveBeenCalledWith(false);
  });

  it("saves: strong, naming them, 선택 only after the confirm box", async () => {
    const user = userEvent.setup();
    const onConfirm = vi.fn();
    const node = makeNode({ id: 1, verdict: makeVerdict(), blocked: null, app_link: noTrace(2) });
    render(<Harness node={node} kind="strong" onConfirm={onConfirm} />);
    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain("세이브로 보이는 파일 2개(예: Saves\\slot1.sav)");
    const select = screen.getByRole("button", { name: "선택" });
    expect((select as HTMLButtonElement).disabled).toBe(true);
    await user.click(screen.getByRole("checkbox", { name: /직접 확인했습니다/ }));
    await user.click(select);
    expect(onConfirm).toHaveBeenCalledWith(false);
  });

  it("a vendor row says what it takes along; its products' saves make it strong (M4b audit P-2)", async () => {
    const user = userEvent.setup();
    const onConfirm = vi.fn();
    const vendor = makeNode({
      id: 1,
      verdict: makeVerdict(),
      blocked: null,
      app_vendor: { units: 3, no_trace: 2, installed: 1, save_files: 4 },
    });
    render(<Harness node={vendor} kind="strong" onConfirm={onConfirm} />);
    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain("세이브로 보이는 파일이 있는 앱 데이터입니다");
    expect(dialog.textContent).toContain("안의 설치 흔적 없는 앱에 세이브로 보이는 파일 4개");
    expect(dialog.textContent).toContain("안의 앱 데이터 3개(설치 흔적 없음 2개, 설치됨 1개)가 모두 함께 옮겨집니다");
    expect(dialog.textContent).toContain("PlayerPrefs");
    const select = screen.getByRole("button", { name: "선택" });
    expect((select as HTMLButtonElement).disabled).toBe(true);
    await user.click(screen.getByRole("checkbox", { name: /직접 확인했습니다/ }));
    await user.click(select);
    expect(onConfirm).toHaveBeenCalledWith(false);
    cleanup();

    const plain = { ...vendor, app_vendor: { units: 2, no_trace: 0, installed: 2, save_files: 0 } };
    render(<Harness node={plain} kind="normal" onConfirm={vi.fn()} />);
    expect(screen.getByRole("dialog").textContent).toContain("여러 앱의 데이터가 든 회사 폴더입니다");
    expect(screen.getByRole("dialog").textContent).toContain(SAVE_HINT);
    expect(screen.queryByText("이번 스캔 동안 다시 묻지 않기")).toBeNull();
  });

  it("a row inside a noted unit shows that unit's note", () => {
    const unit = makeNode({ id: 1, path: "C:\\Users\\me\\AppData\\Local\\OldGame", verdict: makeVerdict(), blocked: null, app_link: noTrace(1) });
    const saved = makeNode({ id: 2, parent_id: 1, path: "C:\\Users\\me\\AppData\\Local\\OldGame\\Saved", verdict: makeVerdict(), blocked: null });
    const nodes = [makeNode({ id: 0, parent_id: null }), unit, saved];
    render(<Harness node={saved} nodes={nodes} kind="strong" onConfirm={vi.fn()} />);
    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain("OldGame의 데이터입니다. 설치 흔적 없음: 확인한 설치 목록");
    expect(dialog.textContent).toContain("세이브로 보이는 파일 1개(예: Saves\\slot1.sav)");
  });

  it("an unknown note also asks without 다시 묻지 않기", () => {
    const node = makeNode({ id: 1, verdict: makeVerdict(), blocked: null, app_link: { state: "unknown", why: "실행 파일이 들어 있음" } });
    render(<Harness node={node} kind="normal" onConfirm={vi.fn()} />);
    expect(screen.getByRole("dialog").textContent).toContain("판단 못함: 실행 파일이 들어 있음");
    expect(screen.queryByText("이번 스캔 동안 다시 묻지 않기")).toBeNull();
  });
});

describe("AppsLine", () => {
  it("is a plain line when every core list was read, a warning otherwise", () => {
    const apps = {
      sources: [{ source: "uninstall" as const, state: { kind: "ok" as const }, entries: 3 }],
      unsupported_launchers: [],
      dropped_paths: 0,
      core_gap: null,
      no_trace_count: 0,
      no_trace_bytes: 0,
    };
    const { rerender } = render(<AppsLine apps={apps} />);
    expect(screen.getByRole("status").textContent).toContain("설치 목록: 레지스트리 ✓");
    rerender(<AppsLine apps={{ ...apps, core_gap: "Steam: 시간 초과" }} />);
    expect(screen.getByRole("status").textContent).toContain("판단을 멈췄습니다(Steam: 시간 초과)");
  });
});
