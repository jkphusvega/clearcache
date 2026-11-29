// The one tooltip (design review 6A): opens on hover and on keyboard focus, closes on Esc,
// and is tied to its target with aria-describedby so a screen reader reads it. The content
// stays in the page while closed (hidden), so the description is there before it opens.
import {
  cloneElement,
  isValidElement,
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type ReactElement,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";

interface Props {
  content: ReactNode;
  /** The element described: it gets aria-describedby. Focusable when keyboard users need it. */
  children: ReactElement<{ "aria-describedby"?: string }>;
  /** Wrapper element; `block` for cells that fill their column. */
  block?: boolean;
}

const WIDTH = 320;

// Whether the last input was a pointer. Focus that follows a click does not open a tooltip;
// focus that follows a key (Tab) does.
let pointerLast = false;
if (typeof window !== "undefined") {
  window.addEventListener("pointerdown", () => (pointerLast = true), true);
  window.addEventListener("mousedown", () => (pointerLast = true), true);
  window.addEventListener("keydown", () => (pointerLast = false), true);
}

function keyboardFocus(): boolean {
  return !pointerLast;
}

export function Tooltip({ content, children, block = false }: Props) {
  const id = useId();
  const wrap = useRef<HTMLSpanElement>(null);
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null);

  const show = useCallback(() => {
    const r = wrap.current?.getBoundingClientRect();
    if (!r) return;
    const left = Math.max(8, Math.min(r.left, window.innerWidth - WIDTH - 8));
    setPos({ top: r.bottom + 6, left });
  }, []);
  const hide = useCallback(() => setPos(null), []);

  useEffect(() => {
    if (!pos) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") hide();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("scroll", hide, true);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("scroll", hide, true);
    };
  }, [pos, hide]);

  const target = isValidElement(children)
    ? cloneElement(children, {
        "aria-describedby": [children.props["aria-describedby"], id].filter(Boolean).join(" "),
      })
    : children;

  return (
    <span
      ref={wrap}
      className={block ? "block min-w-0" : "inline-flex min-w-0"}
      onMouseEnter={show}
      onMouseLeave={hide}
      onFocus={() => {
        // Keyboard focus only: a click also focuses the button, and the tooltip would then stay
        // open over the table after the pointer has left.
        if (keyboardFocus()) show();
      }}
      onBlur={hide}
      onMouseDown={hide}
    >
      {target}
      {createPortal(
        <div
          id={id}
          role="tooltip"
          hidden={pos == null}
          style={pos ? { top: pos.top, left: pos.left, maxWidth: WIDTH } : undefined}
          className="pointer-events-none fixed z-50 rounded-md border border-line bg-surface px-2.5 py-1.5 text-xs leading-relaxed text-fg shadow-md whitespace-pre-line"
        >
          {content}
        </div>,
        document.body,
      )}
    </span>
  );
}
