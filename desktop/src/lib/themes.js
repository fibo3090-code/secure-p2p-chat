// Theme registry + persistence. data-theme is applied to <html>; the swatch
// is just for the picker UI.
import { read, write } from "./localStore.js";
import { N_ } from "../i18n/index.js";

export const THEMES = [
  { id: "dark", label: N_("Slate"), swatch: "#4a68ec", bg: "#0a0e16" },
  { id: "midnight", label: N_("Midnight"), swatch: "#8b7bff", bg: "#0b0a18" },
  { id: "fjord", label: N_("Fjord"), swatch: "#88c0d0", bg: "#22262f" },
  { id: "abyss", label: N_("Abyss"), swatch: "#ff7a59", bg: "#051719" },
  { id: "mocha", label: N_("Mocha"), swatch: "#e39a52", bg: "#14100d" },
  { id: "light", label: N_("Daylight"), swatch: "#3f5fd9", bg: "#e8ecf2", light: true },
  { id: "paper", label: N_("Paper"), swatch: "#b1452a", bg: "#ece5d8", light: true },
  { id: "lilac", label: N_("Lilac"), swatch: "#6a46f5", bg: "#efeaf9", light: true },
  { id: "mint", label: N_("Mint"), swatch: "#0b7a55", bg: "#e4f1eb", light: true },
];

// "light" or "dark": native controls (color-scheme) and the few rules that
// only make sense on a white page key off this, not off one theme's id.
export function themeScheme(id) {
  return THEMES.find((t) => t.id === id)?.light ? "light" : "dark";
}

const KEY = "p2pem.theme";

const isKnownTheme = (id) => THEMES.some((t) => t.id === id);

// Themes that were offered once and have been withdrawn, and the theme that
// replaces each. Someone who picked one keeps a dark, coloured theme rather
// than being dropped back to the default.
const RETIRED = { forest: "midnight", rose: "midnight" };
const isRetired = (id) => typeof id === "string" && Object.hasOwn(RETIRED, id);

// A damaged entry falls back to the default (see `localStore`).
export function loadTheme() {
  // `legacy`: the bare id older installs stored, migrated once.
  const id = read(KEY, (v) => isKnownTheme(v) || isRetired(v), (raw) => raw);
  if (isRetired(id)) {
    write(KEY, RETIRED[id]);
    return RETIRED[id];
  }
  return id ?? "dark";
}

export function saveTheme(id) {
  if (!isKnownTheme(id)) return;
  write(KEY, id);
}
