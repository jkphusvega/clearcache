// @vitest-environment jsdom
// M6 cleanup cards: every kind has one, the dialog only copies and opens Settings, copy and
// Settings failures say so, focus starts on [닫기] and Esc closes, the table offers [정리 방법].
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { TaskDialog } from "./TaskDialog";
import { FolderTree } from "./FolderTree";
import { COPIED, COPY_FAILED, OPEN_SETTINGS, SETTINGS_FAILED, TASK_BUTTON, TASK_END, psQuote, taskCard } from "../lib/tasks";
import { makeNode, makeVerdict } from "../lib/testNodes";
import type { Task } from "../types";

afterEach(cleanup);

const ALL: Task[] = [
  "windows_old",
  "component_store",
  "update_downloads",
  "windows_temp",
  "crash_dumps",
  "hibernation",
  "uninstall_app",
  "virtual_disk",
];

describe("taskCard", () => {
  it("has a titled card with steps for every kind", () => {
    for (const t of ALL) {
      const c = taskCard(t, "C:\\x");
      expect(c.title, t).not.toBe("");
      expect(c.steps.length, t).toBeGreaterThan(0);
    }
  });

  it("opens Settings only where Windows has the cleanup", () => {
    const pages = Object.fromEntries(ALL.map((t) => [t, taskCard(t, "C:\\x").settings ?? null]));
    expect(pages).toEqual({
      windows_old: "storage",
      component_store: null,
      update_downloads: "storage",
      windows_temp: "storage",
      crash_dumps: "storage",
      hibernation: null,
      uninstall_app: "apps_features",
      virtual_disk: null,
    });
  });

  it("quotes the folder for PowerShell, curly quotes too (E6)", () => {
    expect(psQuote("C:\\a b")).toBe("'C:\\a b'");
    expect(psQuote("C:\\it's")).toBe("'C:\\it''s'");
    expect(psQuote("C:\\it\u2019s")).toBe("'C:\\it\u2019\u2019s'");
    const cmd = taskCard("virtual_disk", "D:\\WSL\\Bob's distro").steps.map((s) => s.command ?? "").join("\n");
    expect(cmd).toContain("-LiteralPath 'D:\\WSL\\Bob''s distro'");
    expect(cmd).toContain("wsl --shutdown");
  });
});

const node = (task: Task, path = "C:\\Windows\\WinSxS") => ({ name: "WinSxS", path, task });

describe("TaskDialog", () => {
  it("starts on [닫기], Esc closes, and has no button that runs anything (E1)", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(<TaskDialog node={node("component_store")} onOpenSettings={vi.fn()} onClose={onClose} copy={vi.fn()} />);
    expect(document.activeElement?.textContent).toBe("닫기");
    const names = screen.getAllByRole("button").map((b) => b.textContent);
    expect(names.every((n) => n === "복사" || n === "닫기" || n === `${OPEN_SETTINGS} ↗`)).toBe(true);
    expect(screen.getByText(TASK_END)).toBeTruthy();
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("copies the command, says 복사함, and says how to copy by hand when it fails", async () => {
    const user = userEvent.setup();
    const copy = vi.fn().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("denied"));
    render(<TaskDialog node={node("hibernation", "C:\\hiberfil.sys")} onOpenSettings={vi.fn()} onClose={vi.fn()} copy={copy} />);
    await user.click(screen.getByRole("button", { name: "복사: powercfg /h off" }));
    expect(copy).toHaveBeenCalledWith("powercfg /h off");
    expect(screen.getByRole("button", { name: "복사: powercfg /h off" }).textContent).toBe(COPIED);
    await user.click(screen.getByRole("button", { name: "복사: powercfg /h on" }));
    expect(screen.getByRole("alert").textContent).toBe(COPY_FAILED);
  });

  it("says how to copy by hand also when the clipboard is missing altogether", async () => {
    const user = userEvent.setup();
    const copy = () => {
      throw new TypeError("navigator.clipboard is undefined");
    };
    render(<TaskDialog node={node("hibernation", "C:\\hiberfil.sys")} onOpenSettings={vi.fn()} onClose={vi.fn()} copy={copy} />);
    await user.click(screen.getByRole("button", { name: "복사: powercfg /h off" }));
    expect((await screen.findByRole("alert")).textContent).toBe(COPY_FAILED);
  });

  it("[설정 열기] sends only the page name, and a failure shows a line", async () => {
    const user = userEvent.setup();
    const open = vi.fn().mockRejectedValue("설정을 열지 못했습니다");
    render(<TaskDialog node={node("uninstall_app", "C:\\Program Files\\Tool")} onOpenSettings={open} onClose={vi.fn()} copy={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: `${OPEN_SETTINGS} ↗` }));
    expect(open).toHaveBeenCalledWith("apps_features");
    expect((await screen.findByRole("alert")).textContent).toBe(SETTINGS_FAILED);
  });

  it("has no [설정 열기] on a card with nothing to open", () => {
    render(<TaskDialog node={node("virtual_disk", "D:\\WSL")} onOpenSettings={vi.fn()} onClose={vi.fn()} copy={vi.fn()} />);
    expect(screen.queryByRole("button", { name: `${OPEN_SETTINGS} ↗` })).toBeNull();
  });
});

describe("[정리 방법] in the table", () => {
  it("is offered on rows with a card, also when the row cannot be picked", async () => {
    const user = userEvent.setup();
    const onTask = vi.fn();
    const v = makeVerdict({ action: "official_tool" });
    const nodes = [
      makeNode({ id: 0, parent_id: null, tree_bytes: 10 ** 9 }),
      makeNode({ id: 1, name: "WinSxS", verdict: v, task: "component_store", blocked: { kind: "not_judged" } }),
      makeNode({ id: 2, name: "plain", verdict: makeVerdict() }),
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
        onTask={onTask}
      />,
    );
    expect(screen.queryByRole("button", { name: `plain ${TASK_BUTTON}` })).toBeNull();
    await user.click(screen.getByRole("button", { name: `WinSxS ${TASK_BUTTON}` }));
    expect(onTask).toHaveBeenCalledTimes(1);
    expect(onTask.mock.calls[0][0].id).toBe(1);
  });
});
