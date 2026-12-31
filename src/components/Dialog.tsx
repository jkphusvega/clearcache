// The one modal shell (DESIGN.md "모달"): focus starts on the safe button the caller names
// ([취소]), Tab stays inside, Esc is [취소], and focus goes back to what opened it however the
// dialog closes. `role="dialog"`, `aria-modal="true"`, titled by its heading.
import { useEffect, useId, useRef, type ReactNode, type RefObject } from "react";

interface Props {
  title: ReactNode;
  /** The orange line above the title of a strong dialog. */
  banner?: ReactNode;
  /** Gets focus when the dialog opens: always the button that changes nothing. */
  initialFocus: RefObject<HTMLElement | null>;
  onCancel: () => void;
  children: ReactNode;
  /** A table inside (the AI preview): a wider box. */
  wide?: boolean;
}

export const BUTTON =
  "rounded-md px-3.5 py-1.5 text-sm font-medium focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus";
export const PRIMARY = `${BUTTON} bg-primary text-fg-on-primary hover:bg-primary-hover disabled:bg-primary-disabled`;
export const SECONDARY = `${BUTTON} border border-line-control bg-surface text-fg-body hover:bg-control-hover disabled:text-fg-faint`;

export function Dialog({ title, banner, initialFocus, onCancel, children, wide }: Props) {
  const titleId = useId();
  const box = useRef<HTMLDivElement>(null);
  // The latest handler, so the effect below runs once per opening.
  const cancel = useRef(onCancel);
  cancel.current = onCancel;

  useEffect(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    initialFocus.current?.focus();
    // Focus that leaves the dialog (a click on the backdrop, then Tab) comes back to it (6A).
    const keep = (e: FocusEvent) => {
      if (box.current && e.target instanceof Node && !box.current.contains(e.target)) initialFocus.current?.focus();
    };
    document.addEventListener("focusin", keep);
    return () => {
      document.removeEventListener("focusin", keep);
      opener?.focus();
    };
  }, [initialFocus]);

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      cancel.current();
      return;
    }
    if (e.key !== "Tab" || !box.current) return;
    const items = [...box.current.querySelectorAll<HTMLElement>("button:not([disabled]), input:not([disabled])")];
    if (items.length === 0) return;
    const first = items[0];
    const last = items[items.length - 1];
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  };

  return (
    <div className="fixed inset-0 z-40 flex items-center justify-center bg-fg/30 p-6">
      <div
        ref={box}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onKeyDown={onKeyDown}
        className={`flex max-h-full w-full ${wide ? "max-w-4xl" : "max-w-lg"} flex-col rounded-lg border border-line bg-surface p-5 text-sm text-fg shadow-lg`}
      >
        {banner && (
          <p className="mb-2 rounded border border-warn-border bg-warn-bg px-2.5 py-1.5 text-xs font-medium text-warn-fg">{banner}</p>
        )}
        <h2 id={titleId} className="text-base font-semibold">
          {title}
        </h2>
        {children}
      </div>
    </div>
  );
}
