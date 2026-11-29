import { describe, expect, it } from "vitest";
import { middleEllipsis } from "./pathEllipsis";

describe("middleEllipsis", () => {
  const p = "C:\\Users\\me\\work\\clients\\acme\\proj\\node_modules";

  it("leaves a path that fits alone", () => {
    expect(middleEllipsis(p, 200)).toBe(p);
  });

  it("keeps drive, first folder and the trailing components that fit", () => {
    expect(middleEllipsis(p, 30)).toBe("C:\\Users\\…\\proj\\node_modules");
    expect(middleEllipsis(p, 37)).toBe("C:\\Users\\…\\acme\\proj\\node_modules");
  });

  it("never cuts the last component", () => {
    expect(middleEllipsis(p, 23)).toBe("C:\\Users\\…\\node_modules");
    expect(middleEllipsis(p, 22)).toBe("…\\node_modules");
    expect(middleEllipsis(p, 5)).toBe("…\\node_modules");
  });

  it("does not shorten short paths with nothing in the middle", () => {
    expect(middleEllipsis("C:\\Users", 3)).toBe("C:\\Users");
    expect(middleEllipsis("C:\\Users\\me", 9)).toBe("…\\me");
  });

  it("result is never longer than the input", () => {
    for (let n = 1; n < p.length + 2; n++) {
      expect(middleEllipsis(p, n).length).toBeLessThanOrEqual(p.length);
    }
  });
});
