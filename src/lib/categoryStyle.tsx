// How each of the five columns looks wherever it appears: the strip's bar segment and the dot
// next to its name, and the left stripe and tint of the rows a filter picks. One place, so the
// bar, the cell and the table always agree.
import type { CSSProperties } from "react";
import type { Category } from "../types";

interface CategoryStyle {
  /** Solid fill (bar segment, dot). */
  fill: string;
  /** Left stripe of a row picked by the filter. */
  stripe: string;
  /** Background of a row picked by the filter, and of the pressed strip cell. */
  tint: string;
  /** "건드리면 안 됨" is hatched so it does not read as one more grey. */
  pattern?: CSSProperties;
}

const HATCH: CSSProperties = {
  backgroundImage:
    "repeating-linear-gradient(135deg, var(--color-strip-protected) 0 3px, var(--color-strip-neutral-tint) 3px 5px)",
};

export const CATEGORY_STYLE: Record<Category, CategoryStyle> = {
  clean_now: { fill: "bg-strip-clean", stripe: "border-l-strip-clean", tint: "bg-strip-clean-tint" },
  needs_review: { fill: "bg-strip-review", stripe: "border-l-strip-review", tint: "bg-strip-review-tint" },
  official_tool: { fill: "bg-strip-official", stripe: "border-l-strip-official", tint: "bg-strip-neutral-tint" },
  uninstall_app: { fill: "bg-strip-uninstall", stripe: "border-l-strip-uninstall", tint: "bg-strip-neutral-tint" },
  do_not_touch: {
    fill: "bg-strip-protected",
    stripe: "border-l-strip-protected",
    tint: "bg-strip-neutral-tint",
    pattern: HATCH,
  },
};

/** The small colour dot next to a column's name. */
export function Swatch({ category }: { category: Category }) {
  const s = CATEGORY_STYLE[category];
  return <span aria-hidden className={`inline-block h-2.5 w-2.5 shrink-0 rounded-sm ${s.fill}`} style={s.pattern} />;
}
