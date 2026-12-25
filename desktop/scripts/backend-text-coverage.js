// Finds the sentences the Rust side can put in front of a user that the
// interface would show in English: every toast and every error returned by the
// chat manager, the communities client and server, and the desktop commands,
// run through the same patterns the app uses (`src/lib/backendText.js`).
//
// No dependency beyond Node, so the Rust half of CI can run it as it is: a
// sentence reworded in a Rust-only pull request is exactly the case the
// frontend suite would not run for.
//
//   node desktop/scripts/backend-text-coverage.js
import { readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { localizeBackend, translateKnown } from "../src/lib/backendText.js";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const SOURCES = [
  "client/src/app",
  "core/src/transfer",
  "desktop/src-tauri/src/commands",
  "desktop/src-tauri/src/lib.rs",
  "server/src/dispatch.rs",
  "server/src/state",
];
// Only what it warns the user about: its errors reach them as the cause inside
// "Connection error: …", which `humanizeOsError` handles.
const TOASTS_ONLY = ["core/src/network/session.rs"];

// Never shown: logged and swallowed, terminal-client only, or reachable only
// by a front-end that sends something ours cannot.
const INTERNAL = [
  /^Failed to (generate|encode) QR code/,
  /^(Invalid chunk count|Chunk count mismatch|Chunk index out of bounds) for large text message$/,
  /^Too many concurrent large messages in flight for this chat$/,
  /^Large (incoming messages are using too much memory; this one was dropped|text message .+)$/,
  /^refusing to save: all data was deleted$/,
  /^History encryption key not available$/,
  /^Encryption failed: /,
  /^Not a file message$/,
  /^unknown (role|channel kind): /,
  /^no destination given$/,
  /^server asked for verification$/,
  /^(not a spool of this download folder|not a regular file|the spool is incomplete)$/, // logged; the toast says the file is gone
  /^name a channel or a member$/, // the app always names one
  /^no window is configured$/, // start-up only: there is no window to show it in
];

const STRING = String.raw`"((?:[^"\\]|\\[\s\S])*)"`;
const TOAST = new RegExp(String.raw`(?:add_toast\(\s*ToastLevel::\w+,|SessionEvent::Warning\()\s*(?:format!\(\s*)?` + STRING + String.raw`|"(SECURITY WARNING[^"]*)"`, "g");
const ERROR = new RegExp(
  String.raw`(?:Err\(|bail!\(|anyhow!\(|ok_or\(|ok_or_else\(\|\| ?|map_err\(\|\w+\| ?)\s*(?:anyhow::anyhow!\(|anyhow!\(|format!\()?\s*` + STRING, "g");

function rustFiles(path) {
  if (statSync(path).isFile()) return [path];
  return readdirSync(path, { withFileTypes: true }).flatMap((e) => {
    if (e.isDirectory()) return e.name === "tests" ? [] : rustFiles(join(path, e.name));
    return e.name.endsWith(".rs") && !/tests?\.rs$/.test(e.name) ? [join(path, e.name)] : [];
  });
}

// What the user would receive: line continuations joined, escapes resolved,
// and each `{…}` replaced by something a pattern can capture.
function sample(literal) {
  return literal
    .replace(/\\\r?\n\s*/g, "")
    .replace(/\\"/g, '"')
    .replace(/\{\{/g, "{").replace(/\}\}/g, "}")
    .replace(/\{[^{}]*\}/g, "42");
}

/** `[{ at, text }]` for every sentence with no pattern. */
export function untranslated() {
  const missing = [];
  const files = [...SOURCES, ...TOASTS_ONLY].flatMap((s) => rustFiles(join(ROOT, s)).map((file) => ({ file, toastsOnly: TOASTS_ONLY.includes(s) })));
  for (const { file, toastsOnly } of files) {
    let src = readFileSync(file, "utf8");
    const tests = src.search(/#\[cfg\(test\)\]\s*mod \w+ \{/);
    if (tests >= 0) src = src.slice(0, tests);
    for (const [re, isKnown] of [
      [TOAST, (s) => localizeBackend(s) === null || translateKnown(s) !== undefined],
      [ERROR, (s) => translateKnown(s) !== undefined],
    ]) {
      if (toastsOnly && re === ERROR) continue;
      for (const m of src.matchAll(re)) {
        const text = sample(m[1] ?? m[2]);
        // One word is a tag or an id, not a sentence.
        if (!/\s/.test(text) || isKnown(text) || INTERNAL.some((r) => r.test(text))) continue;
        missing.push({ at: `${relative(ROOT, file)}:${src.slice(0, m.index).split("\n").length}`, text });
      }
    }
  }
  return missing;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const missing = untranslated();
  for (const { at, text } of missing) console.log(`${at}  ${text}`);
  if (missing.length) {
    console.error(`\n${missing.length} backend sentence(s) would be shown in English. Add a pattern to desktop/src/lib/backendText.js and its French in desktop/src/i18n/fr.js (or list it as INTERNAL here if no user can see it).`);
    process.exit(1);
  }
  console.log("Every backend sentence a user can see has a translation.");
}
