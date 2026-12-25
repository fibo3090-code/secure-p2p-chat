import { describe, it, expect } from "vitest";
import { shrinkPreview, trimPreviews } from "./thumbnail.js";

describe("trimPreviews", () => {
  it("keeps everything under the budget, by identity", () => {
    const map = { a: "xx", b: null };
    expect(trimPreviews(map, ["a", "b"], 2)).toBe(map);
  });

  it("drops the oldest messages first, whatever order they were fetched in", () => {
    // Fetched newest first: insertion order is the reverse of message order.
    const map = { new: "xxxx", mid: "xxxx", old: "xxxx" };
    expect(Object.keys(trimPreviews(map, ["old", "mid", "new"], 8)).sort()).toEqual(["mid", "new"]);
    expect(Object.keys(trimPreviews(map, ["old", "mid", "new"], 4))).toEqual(["new"]);
  });

  it("drops a preview whose message is gone before any that is still shown", () => {
    expect(Object.keys(trimPreviews({ kept: "xxxx", gone: "xxxx" }, ["kept"], 4))).toEqual(["kept"]);
  });
});

describe("shrinkPreview", () => {
  it("leaves small images, animations and anything it cannot decode alone", async () => {
    const big = "A".repeat(300_000);
    for (const url of ["data:image/png;base64,AAAA", `data:image/gif;base64,${big}`, `data:image/webp;base64,${big}`]) {
      expect(await shrinkPreview(url)).toBe(url);
    }
    // No canvas in this environment: the original is still shown.
    const jpeg = `data:image/jpeg;base64,${big}`;
    expect(await shrinkPreview(jpeg)).toBe(jpeg);
    expect(await shrinkPreview(null)).toBe(null);
  });
});
