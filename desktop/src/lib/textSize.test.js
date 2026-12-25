// @vitest-environment jsdom
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { describe, it, expect } from "vitest";
import { TEXT_SIZES, loadTextSize, saveTextSize, applyTextSize } from "./textSize.js";

describe("text size", () => {
  it("defaults, persists, and applies as a document zoom", () => {
    expect(loadTextSize()).toBe("default");
    saveTextSize("large");
    expect(loadTextSize()).toBe("large");
    applyTextSize("large");
    expect(document.documentElement.style.zoom).toBe("1.12");
    applyTextSize("default");
    expect(document.documentElement.style.zoom).toBe("");
  });

  // `zoom` multiplies viewport units, so a 100vh shell at 1.25 is a quarter
  // taller than the window and the message box ends up below it.
  it("no stylesheet sizes anything in viewport units", () => {
    const dir = join(process.cwd(), "src");
    for (const f of readdirSync(dir).filter((n) => n.endsWith(".css"))) {
      const css = readFileSync(join(dir, f), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
      expect(css.match(/[\d.]+(vh|vw|dvh|dvw)\b/g), f).toBeNull();
    }
  });

  it("ignores an unknown size", () => {
    saveTextSize("huge");
    expect(TEXT_SIZES.map((t) => t.id)).not.toContain("huge");
  });
});
