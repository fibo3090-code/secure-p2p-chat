// Finds every translatable string in the frontend source: the first argument
// of `t`/`tj`/`N_` (and the local aliases `tr`, `tx`), and both forms of
// `tn(n, one, other)`. Used by `i18n.test.js` to check that every one has a
// translation, so a new string cannot ship in English inside a French UI.
//
// Literals only, deliberately: a `t(variable)` call is fine when the variable
// holds a string marked with `N_` elsewhere, and a template literal inside
// `t(...)` is reported separately because it can never match a dictionary key.

const STR = String.raw`"((?:[^"\\]|\\.)*)"`;
const SINGLE = new RegExp(String.raw`(?<![\w.$])(?:t|tr|tj|tx|N_)\(\s*` + STR, "g");
const PLURAL = new RegExp(String.raw`(?<![\w.$])(?:tn|trn)\([^,()]+(?:\([^()]*\))?[^,()]*,\s*` + STR + String.raw`,\s*` + STR, "g");
const TEMPLATE = /(?<![\w.$])(?:t|tr|tj|tx|tn|trn|N_)\(\s*`/g;

const unescape = (raw) => JSON.parse(`"${raw}"`);

/// `{ keys: Set<string>, templates: number }` for one source file's text.
export function extractKeys(source) {
  const keys = new Set();
  for (const m of source.matchAll(SINGLE)) keys.add(unescape(m[1]));
  for (const m of source.matchAll(PLURAL)) {
    keys.add(unescape(m[1]));
    keys.add(unescape(m[2]));
  }
  const templates = [...source.matchAll(TEMPLATE)].length;
  return { keys, templates };
}
