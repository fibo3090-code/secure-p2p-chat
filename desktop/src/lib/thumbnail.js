// Image previews arrive from the bridge as whole files (up to 4 MiB, a third
// more as a `data:` URL) and are drawn 340 px wide. Keeping the originals made
// an image-heavy conversation hold tens of megabytes of base64 and decode every
// photo at full size on each paint. The webview already decodes the image to
// show it, so shrinking it here adds no new parser to the peer's bytes.

// Twice the card's width, for high-density screens.
const THUMB_WIDTH = 680;
// Below this the original is already small enough to keep.
const KEEP_BELOW = 200_000;

function load(url) {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error("undecodable image"));
    img.src = url;
  });
}

/// A smaller `data:` URL for the same picture, or `url` itself when it is
/// small, may be animated (GIF, WebP), or cannot be reduced here.
export async function shrinkPreview(url) {
  const type = /^data:image\/(jpeg|png)[;,]/.exec(url || "")?.[1];
  if (!type || url.length < KEEP_BELOW) return url;
  try {
    const img = await load(url);
    if (!img.naturalWidth || !img.naturalHeight) return url;
    const scale = Math.min(1, THUMB_WIDTH / img.naturalWidth);
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(img.naturalWidth * scale));
    canvas.height = Math.max(1, Math.round(img.naturalHeight * scale));
    canvas.getContext("2d").drawImage(img, 0, 0, canvas.width, canvas.height);
    // PNG stays PNG so transparency survives.
    const small = canvas.toDataURL(`image/${type}`, 0.82);
    return small.startsWith("data:image/") && small.length < url.length ? small : url;
  } catch {
    return url;
  }
}

/// Drop previews until they fit in `budget` characters, oldest message first
/// (`order` lists message ids from oldest to newest), so the pictures nearest
/// the end of the conversation are the ones that stay.
export function trimPreviews(map, order, budget) {
  let total = 0;
  for (const v of Object.values(map)) total += v ? v.length : 0;
  if (total <= budget) return map;
  const kept = { ...map };
  const known = new Set(order);
  for (const id of [...Object.keys(map).filter((k) => !known.has(k)), ...order]) {
    if (total <= budget) break;
    if (!kept[id]) continue;
    total -= kept[id].length;
    delete kept[id];
  }
  return kept;
}
