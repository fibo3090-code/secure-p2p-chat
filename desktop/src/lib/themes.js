// Theme registry + persistence. data-theme is applied to <html>; the swatch
// is just for the picker UI.
import { read, write } from "./localStore.js";

export const THEMES = [
  { id: "dark", label: "Slate", swatch: "#4a68ec", bg: "#0a0e16" },
  { id: "midnight", label: "Midnight", swatch: "#8b7bff", bg: "#0b0a18" },
  { id: "forest", label: "Forest", swatch: "#34d399", bg: "#0a140f" },
  { id: "rose", label: "Rosé", swatch: "#fb6f92", bg: "#150a0f" },
  { id: "fjord", label: "Fjord", swatch: "#88c0d0", bg: "#22262f" },
  { id: "abyss", label: "Abyss", swatch: "#ff7a59", bg: "#051719" },
  { id: "mocha", label: "Mocha", swatch: "#e39a52", bg: "#14100d" },
  { id: "light", label: "Daylight", swatch: "#3f5fd9", bg: "#e8ecf2", light: true },
  { id: "paper", label: "Paper", swatch: "#b1452a", bg: "#ece5d8", light: true },
  { id: "lilac", label: "Lilac", swatch: "#6a46f5", bg: "#efeaf9", light: true },
  { id: "mint", label: "Mint", swatch: "#0b7a55", bg: "#e4f1eb", light: true },
];

// "light" or "dark": native controls (color-scheme) and the few rules that
// only make sense on a white page key off this, not off one theme's id.
export function themeScheme(id) {
  return THEMES.find((t) => t.id === id)?.light ? "light" : "dark";
}

const KEY = "p2pem.theme";

const isKnownTheme = (id) => THEMES.some((t) => t.id === id);

// A damaged entry falls back to the default (see `localStore`).
export function loadTheme() {
  // `legacy`: the bare id older installs stored, migrated once.
  return read(KEY, isKnownTheme, (raw) => raw) ?? "dark";
}

export function saveTheme(id) {
  if (!isKnownTheme(id)) return;
  write(KEY, id);
}
