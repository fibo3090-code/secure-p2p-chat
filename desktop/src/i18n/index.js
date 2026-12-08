// Interface language.
//
// The English text *is* the key: components write `t("Send")`, and a
// dictionary per language (`fr.js`) maps that English string to its
// translation. A missing entry falls back to the English text, so an
// untranslated string degrades to English instead of showing a key — and
// `i18n.test.js` scans the source so a string that is not in a dictionary
// fails CI rather than shipping half-translated.
//
// Placeholders are `{name}`, filled from the `vars` argument. Plurals go
// through `tn(n, one, other)`, which picks the form by the language's own rule
// (French counts 0 as singular) and then translates that form. Where English
// uses one word for both forms ("{n} saved") and the translation does not, the
// dictionary entry for the singular key is `{ one, other }` instead.
//
// The choice is stored through `localStore` like the theme. Nothing here is
// security-relevant.
import { read, write } from "../lib/localStore.js";
import fr from "./fr.js";

export const LANGUAGES = [
  { id: "en", label: "English" },
  { id: "fr", label: "Français" },
];

const DICTIONARIES = { en: null, fr };
const KEY = "p2pem.lang";
const isKnown = (id) => LANGUAGES.some((l) => l.id === id);

/// The language to start in: the saved choice, else the system's.
export function detectLanguage() {
  const saved = read(KEY, isKnown);
  if (saved) return saved;
  let sys = "";
  try {
    sys = (globalThis.navigator?.languages?.[0] || globalThis.navigator?.language || "").toLowerCase();
  } catch {
    /* no navigator */
  }
  return sys.startsWith("fr") ? "fr" : "en";
}

let current = detectLanguage();
const listeners = new Set();

export function getLanguage() {
  return current;
}

/// The BCP 47 tag for `Intl` formatting in the current language.
export function locale() {
  return current === "fr" ? "fr-FR" : "en-US";
}

export function setLanguage(id) {
  if (!isKnown(id) || id === current) return;
  current = id;
  write(KEY, id);
  applyDocumentLanguage();
  for (const fn of listeners) fn(id);
}

export function subscribe(fn) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function applyDocumentLanguage() {
  try {
    if (globalThis.document) globalThis.document.documentElement.lang = current;
  } catch {
    /* no document */
  }
}

function fill(text, vars) {
  if (!vars) return text;
  return text.replace(/\{(\w+)\}/g, (m, name) => (name in vars ? String(vars[name]) : m));
}

/// Translate `text` (the English string) into `lang`.
export function translate(lang, text, vars) {
  const dict = DICTIONARIES[lang];
  const entry = dict && Object.prototype.hasOwnProperty.call(dict, text) ? dict[text] : null;
  const out = typeof entry === "string" ? entry : entry?.other ?? text;
  return fill(out, vars);
}

export function t(text, vars) {
  return translate(current, text, vars);
}

/// Whether `n` takes the singular form in `lang`.
export function isSingular(lang, n) {
  const a = Math.abs(n);
  return lang === "fr" ? a < 2 : a === 1;
}

/// Plural: `tn(3, "{n} file", "{n} files")`. `{n}` is always available.
export function translatePlural(lang, n, one, other, vars) {
  const singular = isSingular(lang, n);
  const dict = DICTIONARIES[lang];
  const entry = dict && Object.prototype.hasOwnProperty.call(dict, one) ? dict[one] : null;
  if (entry && typeof entry === "object") {
    return fill(singular ? entry.one : entry.other, { n, ...vars });
  }
  return translate(lang, singular ? one : other, { n, ...vars });
}

export function tn(n, one, other, vars) {
  return translatePlural(current, n, one, other, vars);
}

/// Marks a string for translation without translating it — for labels kept
/// in module-level tables, translated where they are shown with `t(label)`.
/// The source scan in `i18n.test.js` finds these like `t("…")` calls.
export const N_ = (text) => text;

/// For tests: the dictionaries, keyed by language.
export const _dictionaries = DICTIONARIES;
