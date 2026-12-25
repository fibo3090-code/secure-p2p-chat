// Minimal global toast store (pub/sub) so any component can surface feedback.
let seq = 0;
let toasts = [];
const subs = new Set();

// Confirmations expire quickly. Errors stay much longer (four seconds is too
// short to read one, or for a screen reader to announce it) but not forever:
// kept until dismissed, a stale "connection failed" from an hour ago sat over
// the composer of a conversation that had long since reconnected.
export const DEFAULT_TTL_MS = 4000;
export const ERROR_TTL_MS = 20000;
// A warning is something to read ("2 messages were not sent"), not a
// confirmation to glance at.
export const WARNING_TTL_MS = 12000;

const TTL = { error: ERROR_TTL_MS, warning: WARNING_TTL_MS };

// Cap held toasts so a flapping connection cannot bury the screen; oldest go first.
export const MAX_TOASTS = 4;

const timers = new Map();

function emit() { subs.forEach((fn) => fn(toasts)); }

/** Show a toast. `ms` overrides the default lifetime; 0 means manual dismiss. */
export function toast(message, level = "info", ms) {
  const text = String(message);
  // The same message again (a peer reconnecting in a loop) refreshes the one on
  // screen rather than stacking copies of it.
  const same = toasts.find((x) => x.message === text && x.level === level);
  if (same) {
    clearTimeout(timers.get(same.id));
    timers.delete(same.id);
    toasts = toasts.filter((x) => x.id !== same.id);
  }
  const t = { id: ++seq, message: text, level };
  const ttl = ms === undefined ? (TTL[level] ?? DEFAULT_TTL_MS) : ms;
  const kept = [...toasts, t];
  kept.slice(0, -MAX_TOASTS).forEach((x) => { clearTimeout(timers.get(x.id)); timers.delete(x.id); });
  toasts = kept.slice(-MAX_TOASTS);
  emit();
  if (ttl) timers.set(t.id, setTimeout(() => dismiss(t.id), ttl));
  return t.id;
}

export function dismiss(id) {
  clearTimeout(timers.get(id));
  timers.delete(id);
  toasts = toasts.filter((t) => t.id !== id);
  emit();
}

export function subscribe(fn) {
  subs.add(fn);
  fn(toasts);
  return () => subs.delete(fn);
}
