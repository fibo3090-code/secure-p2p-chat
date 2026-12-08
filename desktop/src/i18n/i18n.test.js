// The translation catalogue is checked against the source, both ways: a
// string the UI shows with no French entry would ship in English inside a
// French interface, and an entry whose key no longer exists is a translation
// that silently stopped applying when someone reworded the English.
import { describe, it, expect, afterEach } from "vitest";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { extractKeys } from "./extract.js";
import fr from "./fr.js";
import {
  t, tn, translate, translatePlural, setLanguage, getLanguage, isSingular, locale, LANGUAGES,
} from "./index.js";
import { THEMES } from "../lib/themes.js";
import { TEXT_SIZES } from "../lib/textSize.js";

const SRC = join(dirname(fileURLToPath(import.meta.url)), "..");

function sourceFiles(dir = SRC, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) {
      if (name !== "i18n" && name !== "test") sourceFiles(p, out);
    } else if (/\.(js|jsx)$/.test(name) && !/\.test\.(js|jsx)$/.test(name)) {
      out.push(p);
    }
  }
  return out;
}

const placeholders = (s) => [...String(s).matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();

describe("translation catalogue", () => {
  const used = new Set();
  const templates = [];
  for (const file of sourceFiles()) {
    const { keys, templates: n } = extractKeys(readFileSync(file, "utf8"));
    keys.forEach((k) => used.add(k));
    if (n) templates.push(file);
  }

  it("finds the strings (the scan is not silently empty)", () => {
    expect(used.size).toBeGreaterThan(400);
  });

  it("never passes a template literal to t(): it could not match a key", () => {
    expect(templates).toEqual([]);
  });

  it("has a French entry for every string the source marks", () => {
    const missing = [...used].filter((k) => !Object.prototype.hasOwnProperty.call(fr, k));
    expect(missing).toEqual([]);
  });

  it("has no entry for a string the source no longer uses", () => {
    const stale = Object.keys(fr).filter((k) => !used.has(k));
    expect(stale).toEqual([]);
  });

  it("keeps every placeholder of a key in its translation", () => {
    const wrong = [];
    for (const [key, value] of Object.entries(fr)) {
      const forms = typeof value === "string" ? [value] : [value.one, value.other];
      for (const form of forms) {
        if (typeof form !== "string" || !form.trim()) wrong.push(`${key}: empty`);
        else if (placeholders(form).join() !== placeholders(key).join()) wrong.push(`${key} → ${form}`);
      }
    }
    expect(wrong).toEqual([]);
  });

  it("covers the labels kept in module tables (themes, text sizes)", () => {
    for (const { label } of [...THEMES, ...TEXT_SIZES]) expect(fr[label], label).toBeTruthy();
  });
});

describe("t / tn", () => {
  const start = getLanguage();
  afterEach(() => setLanguage(start));

  it("falls back to the English text when there is no entry", () => {
    expect(translate("fr", "No such string {x}", { x: 1 })).toBe("No such string 1");
    expect(translate("en", "Send")).toBe("Send");
  });

  it("fills placeholders, and leaves an unknown one visible", () => {
    expect(translate("fr", "Verify {name}", { name: "Alice" })).toBe("Vérifier Alice");
    expect(translate("en", "Verify {name}")).toBe("Verify {name}");
  });

  it("uses each language's plural rule: French counts 0 and 1 as singular", () => {
    expect(isSingular("en", 0)).toBe(false);
    expect(isSingular("fr", 0)).toBe(true);
    expect(translatePlural("en", 0, "{n} unread message", "{n} unread messages")).toBe("0 unread messages");
    expect(translatePlural("fr", 0, "{n} unread message", "{n} unread messages")).toBe("0 message non lu");
    expect(translatePlural("fr", 3, "{n} unread message", "{n} unread messages")).toBe("3 messages non lus");
  });

  it("splits a form English shares between singular and plural", () => {
    expect(translatePlural("en", 2, "{n} saved", "{n} saved")).toBe("2 saved");
    expect(translatePlural("fr", 1, "{n} saved", "{n} saved")).toBe("1 enregistré");
    expect(translatePlural("fr", 2, "{n} saved", "{n} saved")).toBe("2 enregistrés");
  });

  it("switches the module language, the locale and <html lang>", () => {
    setLanguage("fr");
    expect(t("Send")).toBe("Envoyer");
    expect(tn(2, "{n} file you can see.", "{n} files you can see.")).toBe("2 fichiers visibles.");
    expect(locale()).toBe("fr-FR");
    if (typeof document !== "undefined") expect(document.documentElement.lang).toBe("fr");
    setLanguage("en");
    expect(t("Send")).toBe("Send");
  });

  it("ignores an unknown language", () => {
    setLanguage("en");
    setLanguage("xx");
    expect(getLanguage()).toBe("en");
    expect(LANGUAGES.map((l) => l.id)).toEqual(["en", "fr"]);
  });
});
