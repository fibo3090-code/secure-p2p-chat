// Unsent text, one draft per conversation. Switching conversations used to
// clear the composer, so a paragraph typed before checking another thread was
// gone; keeping one shared draft instead would let it follow the user into the
// wrong conversation. Keyed by conversation id, and outside React because the
// chat pane unmounts whenever another section is opened.
//
// Memory only, on purpose: the history is encrypted on disk and the webview's
// storage is not, so a draft must never be written there.
const drafts = new Map();
const listeners = new Set();

export function getDraft(id) {
  return drafts.get(id) ?? "";
}

export function setDraft(id, text) {
  if (text) drafts.set(id, text); else drafts.delete(id);
  for (const fn of listeners) fn();
}

/// Put back a text whose send failed. Whatever was typed since is kept after
/// it: neither may replace the other.
export function restoreDraft(id, text) {
  const since = getDraft(id);
  setDraft(id, since ? `${text}\n${since}` : text);
}

export function subscribeDrafts(fn) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}
