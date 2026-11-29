// @vitest-environment jsdom
// Keyboard and screen-reader behaviour of the M3a screen (design review 6A).
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Tooltip } from "./Tooltip";
import { CategoryStrip, FilterBanner } from "./CategoryStrip";
import { FolderTree } from "./FolderTree";
import { makeNode, makeVerdict } from "../lib/testNodes";
import type { CategoryTotal, FlatNode, RuleGroup } from "../types";

afterEach(cleanup);

const GIB = 2 ** 30;

describe("Tooltip", () => {
  it("opens on keyboard focus, is tied by aria-describedby, closes on Esc", async () => {
    const user = userEvent.setup();
    render(
      <Tooltip content="20,265,753,644 바이트">
        <button type="button">크기</button>
      </Tooltip>,
    );
    const tip = screen.getByRole("tooltip", { hidden: true });
    expect(tip.hidden).toBe(true);
    const button = screen.getByRole("button", { name: "크기" });
    expect(button.getAttribute("aria-describedby")).toBe(tip.id);
    await user.tab();
    expect(button).toHaveProperty("ownerDocument.activeElement", button);
    expect(tip.hidden).toBe(false);
    await user.keyboard("{Escape}");
    expect(tip.hidden).toBe(true);
  });

  it("opens on hover and closes when the pointer leaves", async () => {
    const user = userEvent.setup();
    render(
      <Tooltip content="설명">
        <span>대상</span>
      </Tooltip>,
    );
    const tip = screen.getByRole("tooltip", { hidden: true });
    await user.hover(screen.getByText("대상"));
    expect(tip.hidden).toBe(false);
    await user.unhover(screen.getByText("대상"));
    expect(tip.hidden).toBe(true);
  });
});

describe("CategoryStrip", () => {
  const categories: CategoryTotal[] = [
    { category: "clean_now", bytes: 3 * GIB, blocked: [{ group: "protected", bytes: GIB }] },
    { category: "needs_review", bytes: GIB, blocked: [] },
    { category: "official_tool", bytes: 0, blocked: [] },
    { category: "uninstall_app", bytes: 0, blocked: [] },
    { category: "do_not_touch", bytes: 2 * GIB, blocked: [] },
  ];
  const nodes: FlatNode[] = [
    makeNode({ id: 0, parent_id: null, tree_bytes: 6 * GIB, category: "needs_review" }),
    makeNode({ id: 1, name: "npm-cache", tree_bytes: 3 * GIB, category: "clean_now" }),
  ];

  it("cells are buttons: Enter filters, the pressed cell says so, an empty cell does nothing", async () => {
    const user = userEvent.setup();
    const onFilter = vi.fn();
    render(
      <CategoryStrip categories={categories} nodes={nodes} total={6 * GIB} readOnly={false} filter={null} onFilter={onFilter} />,
    );
    const all = screen.getByRole("button", { name: /전체/ });
    expect(all.getAttribute("aria-pressed")).toBe("true");
    const clean = screen.getByRole("button", { name: /바로 정리/ });
    expect(clean.getAttribute("aria-pressed")).toBe("false");
    await user.tab(); // 전체
    await user.tab(); // 바로 정리
    expect(document.activeElement).toBe(clean);
    expect(document.getElementById(clean.getAttribute("aria-describedby")!)!.hidden).toBe(false);
    await user.keyboard("{Enter}");
    expect(onFilter).toHaveBeenLastCalledWith("clean_now");
    const official = screen.getByRole("button", { name: /공식 도구/ });
    expect(official.getAttribute("aria-disabled")).toBe("true");
    await user.click(official);
    expect(onFilter).toHaveBeenCalledTimes(1);
  });

  it("the 바로 정리 tooltip names its blocked part and the size-basis note", async () => {
    const user = userEvent.setup();
    render(<CategoryStrip categories={categories} nodes={nodes} total={6 * GIB} readOnly={false} filter={null} onFilter={() => {}} />);
    const clean = screen.getByRole("button", { name: /바로 정리/ });
    await user.hover(clean);
    const id = clean.getAttribute("aria-describedby")!;
    const tip = document.getElementById(id)!;
    expect(tip.hidden).toBe(false);
    expect(tip.textContent).toContain("그중 1.0 GB는 지금 고를 수 없음");
    expect(tip.textContent).toContain("예) npm-cache 3.0 GB");
    expect(tip.textContent).toContain("스캔 시점 크기 기준");
    expect(within(clean).getByText("1.0 GB 선택 불가")).toBeTruthy();
  });

  it("a view-only volume renames 바로 정리", () => {
    render(<CategoryStrip categories={categories} nodes={nodes} total={6 * GIB} readOnly filter={null} onFilter={() => {}} />);
    expect(screen.getAllByText("정리 대상(보기 전용)").length).toBeGreaterThan(0);
  });
});

describe("FolderTree", () => {
  const cache = makeVerdict({ grade: "safe", source: "rule", reason: "npm이 내려받은 패키지 사본입니다." });
  const nodes: FlatNode[] = [
    makeNode({ id: 0, parent_id: null, name: "me", path: "C:\\Users\\me", tree_bytes: 300, verdict: makeVerdict() }),
    makeNode({
      id: 1,
      name: "Windows",
      path: "C:\\Users\\me\\Windows",
      tree_bytes: 200,
      verdict: makeVerdict({ source: "safety", protection: { scope: "self", reason: { kind: "system" } } }),
      blocked: { kind: "protected", protection: { scope: "self", reason: { kind: "system" } } },
    }),
    makeNode({ id: 2, name: "node_modules", path: "C:\\Users\\me\\a\\node_modules", tree_bytes: 60, verdict: cache, blocked: null, group_id: 0, in_tree: false }),
    makeNode({ id: 3, name: "node_modules", path: "C:\\Users\\me\\b\\node_modules", tree_bytes: 30, verdict: cache, blocked: null, group_id: 0, in_tree: false }),
    makeNode({ id: 4, name: "1 GB 미만 폴더와 파일 (5개)", path: "", kind: "rest", tree_bytes: 10, item_count: 5, blocked: { kind: "small_items" } }),
  ];
  const groups: RuleGroup[] = [
    { id: 0, rule_id: "node-modules", name: "node_modules", count: 2, tree_bytes: 90, members: [2, 3], category: "clean_now" },
  ];
  const tree = (open = new Set<number>()) => (
    <FolderTree
      nodes={nodes}
      groups={groups}
      expanded={new Set([0])}
      onToggle={() => {}}
      openGroups={open}
      onToggleGroup={() => {}}
      sort="size"
      onSort={() => {}}
      filter={null}
      rulesFailed={false}
    />
  );

  it("a blocked checkbox takes focus, stays unchecked and says why", async () => {
    const user = userEvent.setup();
    render(tree());
    const box = screen.getByRole("checkbox", { name: "Windows 선택" });
    expect(box.getAttribute("aria-disabled")).toBe("true");
    box.focus();
    await user.keyboard(" ");
    await user.click(box);
    expect(box.getAttribute("aria-checked")).toBe("false");
    const tip = document.getElementById(box.getAttribute("aria-describedby")!)!;
    expect(tip.textContent).toBe("시스템 (보호됨)");
  });

  it("shows the group section above the tree, members only in the group, rest rows without a box", () => {
    render(tree(new Set([0])));
    const table = screen.getByRole("table");
    const rowTexts = within(table)
      .getAllByRole("row")
      .map((r) => r.textContent ?? "");
    expect(rowTexts.some((t) => t === "규칙 묶음")).toBe(true);
    expect(rowTexts.some((t) => t === "폴더")).toBe(true);
    expect(rowTexts.findIndex((t) => t === "규칙 묶음")).toBeLessThan(rowTexts.findIndex((t) => t === "폴더"));
    expect(rowTexts.some((t) => t.startsWith("node_modules × 2개"))).toBe(true);
    // Members show their full paths in the group and are not rows of the tree.
    expect(screen.getAllByRole("checkbox", { name: "node_modules 선택" })).toHaveLength(2);
    expect(rowTexts.some((t) => t.includes("1 GB 미만 폴더와 파일 (5개)"))).toBe(true);
    expect(screen.queryByRole("checkbox", { name: /1 GB 미만/ })).toBeNull();
    expect(screen.getAllByText("보호됨").length).toBeGreaterThan(0);
    expect(screen.getAllByText("안전").length).toBeGreaterThan(0);
  });

  it("the 판정 header is a sort button", async () => {
    const user = userEvent.setup();
    const onSort = vi.fn();
    render(
      <FolderTree
        nodes={nodes}
        groups={[]}
        expanded={new Set([0])}
        onToggle={() => {}}
        openGroups={new Set()}
        onToggleGroup={() => {}}
        sort="size"
        onSort={onSort}
        filter={null}
        rulesFailed={false}
      />,
    );
    await user.click(screen.getByRole("button", { name: /판정/ }));
    expect(onSort).toHaveBeenCalledOnce();
  });
});

describe("FolderTree group paging (4-1, D14)", () => {
  it("draws the first 200 members, then 200 more per click", async () => {
    const user = userEvent.setup();
    const cache = makeVerdict({ grade: "safe", source: "rule" });
    const members = Array.from({ length: 450 }, (_, i) =>
      makeNode({ id: i + 1, name: `nm${i}`, tree_bytes: 1000 - i, verdict: cache, blocked: null, group_id: 0, in_tree: false }),
    );
    const nodes = [makeNode({ id: 0, parent_id: null, tree_bytes: 500000 }), ...members];
    const groups: RuleGroup[] = [
      { id: 0, rule_id: "node-modules", name: "node_modules", count: 450, tree_bytes: 1, members: members.map((m) => m.id), category: "clean_now" },
    ];
    render(
      <FolderTree
        nodes={nodes}
        groups={groups}
        expanded={new Set([0])}
        onToggle={() => {}}
        openGroups={new Set([0])}
        onToggleGroup={() => {}}
        sort="size"
        onSort={() => {}}
        filter={null}
        rulesFailed={false}
      />,
    );
    const boxes = () => screen.getAllByRole("checkbox").filter((b) => /^nm\d+ 선택$/.test(b.getAttribute("aria-label") ?? ""));
    expect(boxes()).toHaveLength(200);
    await user.click(screen.getByRole("button", { name: "나머지 250개 중 200개 더 보기" }));
    expect(boxes()).toHaveLength(400);
    await user.click(screen.getByRole("button", { name: "나머지 50개 중 50개 더 보기" }));
    expect(boxes()).toHaveLength(450);
    expect(screen.queryByRole("button", { name: /더 보기/ })).toBeNull();
  });
});

describe("filter emphasis (사용자 2026-11-29)", () => {
  it("a click does not leave the tooltip open over the table", async () => {
    const user = userEvent.setup();
    render(
      <Tooltip content="설명">
        <button type="button">칸</button>
      </Tooltip>,
    );
    const button = screen.getByRole("button", { name: "칸" });
    const tip = document.getElementById(button.getAttribute("aria-describedby")!)!;
    await user.click(button); // the pointer is still over it
    expect(document.activeElement).toBe(button);
    expect(tip.hidden).toBe(true);
  });

  it("rows picked by the filter are marked; their ancestors are context only", () => {
    const nodes = [
      makeNode({ id: 0, parent_id: null, name: "root", tree_bytes: 300, category: "needs_review" }),
      makeNode({ id: 1, name: "WinSxS", tree_bytes: 200, category: "official_tool" }),
      makeNode({ id: 2, name: "docs", tree_bytes: 100, category: "needs_review" }),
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
        filter="official_tool"
        rulesFailed={false}
      />,
    );
    const marked = document.querySelectorAll('tr[data-match="true"]');
    expect(marked).toHaveLength(1);
    expect(marked[0].textContent).toContain("WinSxS");
    expect(screen.queryAllByText("docs")).toHaveLength(0);
  });

  it("the banner names the column and leads back to everything", async () => {
    const user = userEvent.setup();
    const onClear = vi.fn();
    render(<FilterBanner category="official_tool" bytes={31 * GIB} rows={5} readOnly={false} onClear={onClear} />);
    expect(screen.getByRole("status").textContent).toContain("'공식 도구'만 보는 중 · 31.0 GB · 5개 항목");
    await user.click(screen.getByRole("button", { name: "전체 보기" }));
    expect(onClear).toHaveBeenCalledOnce();
  });
});
