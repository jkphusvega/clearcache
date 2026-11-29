import { describe, expect, it } from "vitest";

// DESIGN.md "색 토큰": components use the semantic tokens in src/index.css, never Tailwind's palette
// classes or hard-coded colors, so dark mode (M6) only has to change token values.
const sources = import.meta.glob(["../**/*.tsx", "!../**/*.test.tsx"], {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

const PALETTE =
  /(?<![\w-])(?:[a-z-]+:)*(?:text|bg|border|ring|outline|fill|stroke|divide|accent|caret|decoration|placeholder|shadow|from|via|to)-(?:slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose|white|black)(?![\w])/g;
const ARBITRARY = /-\[(?:#|rgb|hsl|oklch|color)/g;

describe("design tokens", () => {
  it("finds the component sources", () => {
    expect(Object.keys(sources).some((p) => p.endsWith("App.tsx"))).toBe(true);
    expect(Object.keys(sources).some((p) => p.endsWith("FolderTree.tsx"))).toBe(true);
  });

  it("components use no palette or hard-coded color classes", () => {
    const found: string[] = [];
    for (const [path, text] of Object.entries(sources)) {
      for (const m of text.matchAll(PALETTE)) found.push(`${path}: ${m[0]}`);
      for (const m of text.matchAll(ARBITRARY)) found.push(`${path}: ${m[0]}`);
    }
    expect(found).toEqual([]);
  });

  it("the ban catches a palette class", () => {
    expect("hover:bg-slate-100 text-fg".match(PALETTE)).toEqual(["hover:bg-slate"]);
    expect("text-white".match(PALETTE)).toEqual(["text-white"]);
    expect("text-[#fff] bg-[rgb(0,0,0)]".match(ARBITRARY)).toEqual(["-[#", "-[rgb"]);
    expect("text-fg-muted bg-surface border-line".match(PALETTE)).toBeNull();
  });
});
