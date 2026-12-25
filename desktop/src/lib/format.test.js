import { describe, it, expect, afterEach } from "vitest";
import { fmtBytes, localizeSize } from "./format.js";
import { setLanguage } from "../i18n/index.js";

afterEach(() => setLanguage("en"));

describe("fmtBytes", () => {
  it("scales, with a decimal only where it says something", () => {
    expect(fmtBytes(0)).toBe("0 B");
    expect(fmtBytes(999)).toBe("999 B");
    expect(fmtBytes(1536)).toBe("1.5 KB");
    expect(fmtBytes(284134)).toBe("277 KB");
    expect(fmtBytes(1073741824)).toBe("1 GB");
  });

  it("returns nothing for an absent size rather than 'NaN'", () => {
    expect(fmtBytes(null)).toBe("");
    expect(fmtBytes(undefined)).toBe("");
  });

  it("follows the interface language, also for a size Rust formatted", () => {
    setLanguage("fr");
    expect(fmtBytes(1.5 * 1024 ** 2)).toBe("1,5 Mo");
    expect(localizeSize("12.40 MB")).toBe("12,4 Mo");
    expect(localizeSize("not a size")).toBe("not a size");
  });
});
