import { colorGrid } from "../lib/colorgrid.js";
import { useT } from "../i18n/I18n.jsx";

// Visual fingerprint — an n×n grid of deterministic colors both peers can
// eyeball-compare out of band.
export function SafetyGrid({ fingerprint, n = 8, cell = 26 }) {
  const { t } = useT();
  const cells = colorGrid(fingerprint, n);
  if (cells.length === 0) return null;
  return (
    // Sixty-four colours say nothing to a screen reader; the fingerprint's
    // characters, always shown beside it, carry the same comparison.
    <div className="verify-grid-wrap" role="img"
      aria-label={t("Color grid of this fingerprint. To compare without seeing it, read the characters of the fingerprint instead.")}
      style={{ gridTemplateColumns: `repeat(${n}, 1fr)` }}>
      {cells.map((c, i) => (
        <span key={i} className="verify-cell" style={{ background: c, width: cell, height: cell }} />
      ))}
    </div>
  );
}
