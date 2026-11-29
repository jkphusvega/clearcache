// A path that fits its cell: shortened in the middle, full path in the tooltip (6B).
import { useEffect, useRef, useState } from "react";
import { middleEllipsis } from "../lib/pathEllipsis";
import { Tooltip } from "./Tooltip";

/** Average width of a `text-xs` character in Segoe UI, in px. */
const CHAR_PX = 6.4;

export function PathText({ path }: { path: string }) {
  const ref = useRef<HTMLSpanElement>(null);
  const [chars, setChars] = useState(60);

  useEffect(() => {
    // The cell sets the room; the text's own box would shrink to whatever was shown last.
    const el = ref.current?.closest("td") ?? ref.current?.parentElement;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(([e]) => setChars(Math.max(8, Math.floor(e.contentRect.width / CHAR_PX))));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const shown = middleEllipsis(path, chars);
  return (
    <Tooltip content={path} block>
      {/* Wraps only when even "…\name" does not fit: the name itself is never cut (6B). */}
      <span ref={ref} className="block text-xs text-fg-muted [overflow-wrap:anywhere]">
        {shown}
      </span>
    </Tooltip>
  );
}
