// M6 cleanup card (plan D4): how to clean a row with Windows' own tools. Buttons are only
// [복사], [설정 열기] and [닫기] (eng review E1): nothing here runs a command.
import { useRef, useState } from "react";
import type { FlatNode, SettingsPage, Task } from "../types";
import { COPIED, COPY, COPY_FAILED, OPEN_SETTINGS, SETTINGS_FAILED, TASK_END, taskCard } from "../lib/tasks";
import { Dialog, PRIMARY, SECONDARY } from "./Dialog";

interface Props {
  node: Pick<FlatNode, "name" | "path"> & { task: Task };
  /** Rejects when Windows would not open the page. */
  onOpenSettings: (page: SettingsPage) => Promise<unknown>;
  onClose: () => void;
  /** Tests pass their own; the app uses the system clipboard. */
  copy?: (text: string) => Promise<void>;
}

const systemCopy = (text: string) => navigator.clipboard.writeText(text);

export function TaskDialog({ node, onOpenSettings, onClose, copy = systemCopy }: Props) {
  const close = useRef<HTMLButtonElement>(null);
  const card = taskCard(node.task, node.path);
  const [copied, setCopied] = useState<ReadonlyMap<number, boolean>>(new Map());
  const [settingsFailed, setSettingsFailed] = useState(false);

  const copyStep = (i: number, text: string) => {
    // Through a promise, so a copy that throws at once (no clipboard at all) also says so.
    Promise.resolve()
      .then(() => copy(text))
      .then(
        () => setCopied((m) => new Map(m).set(i, true)),
        () => setCopied((m) => new Map(m).set(i, false)),
      );
  };
  const openSettings = (page: SettingsPage) => {
    setSettingsFailed(false);
    onOpenSettings(page).catch(() => setSettingsFailed(true));
  };

  return (
    <Dialog title={card.title} initialFocus={close} onCancel={onClose}>
      <p className="mt-1 break-all text-xs text-fg-muted">{node.path}</p>
      <ol className="mt-3 min-h-0 flex-1 list-decimal space-y-2 overflow-auto pl-5 text-fg-body">
        {card.steps.map((s, i) => (
          <li key={i}>
            <p>{s.text}</p>
            {s.command && (
              <div className="mt-1 flex items-start gap-2">
                <code className="min-w-0 flex-1 select-all break-all rounded border border-line bg-surface-sunken px-2 py-1 font-mono text-xs">
                  {s.command}
                </code>
                <button
                  type="button"
                  aria-label={`${COPY}: ${s.command}`}
                  onClick={() => copyStep(i, s.command!)}
                  className={`${SECONDARY} shrink-0 !px-2 !py-0.5 !text-xs`}
                >
                  {copied.get(i) ? COPIED : COPY}
                </button>
              </div>
            )}
            {copied.get(i) === false && (
              <p role="alert" className="mt-1 text-xs text-error-fg">
                {COPY_FAILED}
              </p>
            )}
          </li>
        ))}
      </ol>
      {card.caution && <p className="mt-3 text-xs font-medium text-warn-fg">주의: {card.caution}</p>}
      <p className="mt-3 text-xs text-fg-secondary">{TASK_END}</p>
      {settingsFailed && (
        <p role="alert" className="mt-2 text-xs text-error-fg">
          {SETTINGS_FAILED}
        </p>
      )}
      <div className="mt-4 flex justify-end gap-2">
        {card.settings && (
          <button type="button" onClick={() => openSettings(card.settings!)} className={SECONDARY}>
            {OPEN_SETTINGS} ↗
          </button>
        )}
        <button ref={close} type="button" onClick={onClose} className={PRIMARY}>
          닫기
        </button>
      </div>
    </Dialog>
  );
}
