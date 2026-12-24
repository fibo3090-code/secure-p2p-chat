import { afterEach, describe, expect, it } from "vitest";
import { formatSize, localizeSizes } from "./size.js";
import { setLanguage } from "../i18n/index.js";

afterEach(() => setLanguage("en"));

describe("formatSize", () => {
  it("scales and keeps one decimal above bytes", () => {
    expect([0, 999, 1024, 284134, 1073741824].map(formatSize))
      .toEqual(["0 B", "999 B", "1.0 KB", "277.5 KB", "1.0 GB"]);
  });

  it("shows nothing for an unknown size", () => {
    expect(formatSize(null)).toBe("");
    expect(formatSize(undefined)).toBe("");
  });

  it("uses the units and the decimal mark of the language", () => {
    setLanguage("fr");
    expect(formatSize(2.4 * 1024 * 1024)).toBe("2,4 Mo");
    expect(formatSize(12)).toBe("12 o");
    expect(localizeSizes("limit 1.00 GB, used 12.00 B")).toBe("limit 1,0 Go, used 12 o");
  });
});
