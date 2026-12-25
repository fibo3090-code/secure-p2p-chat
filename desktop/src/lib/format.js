// File sizes as the interface shows them. There were three copies of this, all
// writing "1.5 MB" whatever the language: French reads « 1,5 Mo ».
import { t, locale, N_ } from "../i18n/index.js";

const UNITS = [N_("{n} B"), N_("{n} KB"), N_("{n} MB"), N_("{n} GB")];

export function fmtBytes(bytes) {
  if (bytes == null || bytes === "") return "";
  let v = Number(bytes);
  if (!Number.isFinite(v)) return "";
  let i = 0;
  while (v >= 1024 && i < UNITS.length - 1) { v /= 1024; i++; }
  // One decimal where it says something ("1.5 MB"), none where it does not
  // ("340 KB", "12 B").
  const n = v.toLocaleString(locale(), { maximumFractionDigits: v < 100 ? 1 : 0 });
  return t(UNITS[i], { n });
}

const FACTOR = { b: 1, kb: 1024, kib: 1024, mb: 1024 ** 2, mib: 1024 ** 2, gb: 1024 ** 3, gib: 1024 ** 3 };

/// A size the Rust side already formatted ("12.4 MB"), in the interface's
/// language. Anything that does not look like one is returned as it came.
export function localizeSize(text) {
  const m = String(text ?? "").trim().match(/^([\d.]+)\s*(bytes|[KMG]?i?B)$/i);
  if (!m) return text;
  const unit = m[2].toLowerCase();
  return fmtBytes(Number(m[1]) * (unit === "bytes" ? 1 : FACTOR[unit]));
}
