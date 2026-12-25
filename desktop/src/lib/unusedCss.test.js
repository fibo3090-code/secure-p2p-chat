// Every class the stylesheets style must still be named somewhere in the app.
// A redesign left more than two hundred behind, and nothing said so: a dead
// rule looks exactly like a live one until someone searches for its class.
import { describe, expect, it } from "vitest";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const src = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const files = readdirSync(src, { recursive: true }).map(String);
const read = (f) => readFileSync(join(src, f), "utf8");

// Built at run time from a value: "btn-" + variant, "s" + score…
const DYNAMIC = /^((btn|state|role|st|pos|is|toast)-[\w-]+|s[0-4])$/;

const css = files.filter((f) => f.endsWith(".css")).map(read).join("\n").replace(/\/\*[\s\S]*?\*\//g, "");
const code = files
  .filter((f) => /\.jsx?$/.test(f) && !/\.test\.jsx?$/.test(f))
  .map(read)
  .join("\n")
  .replace(/^\s*(\/\/|\*|\{?\/\*).*$/gm, "");

describe("stylesheets", () => {
  it("style no class the app never uses", () => {
    const selectors = [...css.matchAll(/([^{}]+)\{/g)].map((m) => m[1]).filter((s) => !s.trim().startsWith("@"));
    const styled = new Set(selectors.flatMap((s) => [...s.matchAll(/\.([A-Za-z_][\w-]*)/g)].map((m) => m[1])));
    const named = new Set(code.match(/[A-Za-z_][\w-]*/g));
    expect(styled.size).toBeGreaterThan(300);
    expect([...styled].filter((c) => !named.has(c) && !DYNAMIC.test(c))).toEqual([]);
  });
});
