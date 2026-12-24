// File sizes, in the interface's language: "2.4 MB", "2,4 Mo".
import { t, N_, locale } from "../i18n/index.js";

const UNITS = [N_("B"), N_("KB"), N_("MB"), N_("GB")];

function show(value, unit) {
  const digits = unit === "B" ? 0 : 1;
  const number = value.toLocaleString(locale(), {
    // "1.0 GB", but "128 MB": the zero says nothing on a larger number.
    minimumFractionDigits: value < 10 ? digits : 0, maximumFractionDigits: digits, useGrouping: false,
  });
  return `${number} ${t(unit)}`;
}

export function formatSize(bytes) {
  if (bytes == null) return "";
  let v = Number(bytes), i = 0;
  while (v >= 1024 && i < UNITS.length - 1) { v /= 1024; i++; }
  return show(v, UNITS[i]);
}

/// Sizes the Rust side wrote into a sentence ("1.00 MB"), in the same form.
export function localizeSizes(text) {
  return String(text).replace(/\b(\d+(?:\.\d+)?) (B|KB|MB|GB)\b/g,
    (_, n, unit) => show(Number(n), unit));
}
