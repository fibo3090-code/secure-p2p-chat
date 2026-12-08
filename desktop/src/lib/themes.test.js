import { describe, it, expect, beforeEach, vi } from "vitest";
import { THEMES, loadTheme, saveTheme, themeScheme } from "./themes.js";
import { write } from "./localStore.js";

const store = new Map();
vi.stubGlobal("localStorage", {
  getItem: (k) => (store.has(k) ? store.get(k) : null),
  setItem: (k, v) => store.set(k, String(v)),
  removeItem: (k) => store.delete(k),
});

beforeEach(() => store.clear());

describe("theme registry", () => {
  it("exposes the canonical themes", () => {
    expect(THEMES.map((t) => t.id).sort()).toEqual(
      ["dark", "light", "midnight", "fjord", "abyss", "mocha", "paper", "lilac", "mint"].sort(),
    );
  });

  it("marks the pale themes as light, so native controls follow", () => {
    expect(THEMES.filter((t) => t.light).map((t) => t.id).sort()).toEqual(["light", "lilac", "mint", "paper"]);
    expect(themeScheme("paper")).toBe("light");
    expect(themeScheme("abyss")).toBe("dark");
    expect(themeScheme("not-a-theme")).toBe("dark");
  });

  it("defaults to dark when nothing is saved", () => {
    expect(loadTheme()).toBe("dark");
  });

  it("round-trips a saved theme", () => {
    saveTheme("abyss");
    expect(loadTheme()).toBe("abyss");
  });

  it("falls back to dark for an unknown saved value", () => {
    saveTheme("not-a-theme");
    expect(loadTheme()).toBe("dark");
  });

  it("keeps a theme chosen before the entry was checksummed", () => {
    // Existing installs stored the bare id. Losing everyone's theme on upgrade
    // would be a silly way to pay for an integrity check.
    store.set("p2pem.theme", "abyss");
    expect(loadTheme()).toBe("abyss");
    // And it is rewritten in the new form, so the migration happens once.
    expect(store.get("p2pem.theme")).toMatch(/"v":1/);
  });

  it("falls back to dark when the stored entry has been damaged", () => {
    saveTheme("abyss");
    store.set("p2pem.theme", store.get("p2pem.theme").replace("abyss", "mocha"));
    // The body no longer matches its checksum, so it is rejected outright
    // rather than half-applied.
    expect(loadTheme()).toBe("dark");
  });

  it.each(["forest", "rose"])("moves a withdrawn %s theme to Midnight, and rewrites it", (old) => {
    // The bare id an older install stored…
    store.set("p2pem.theme", old);
    expect(loadTheme()).toBe("midnight");
    expect(store.get("p2pem.theme")).toContain('"midnight"');
    // …and the checksummed entry a recent one wrote.
    write("p2pem.theme", old);
    expect(loadTheme()).toBe("midnight");
    expect(store.get("p2pem.theme")).toContain('"midnight"');
  });

  it("no longer offers a withdrawn theme", () => {
    saveTheme("forest");
    expect(loadTheme()).toBe("dark");
  });
});
