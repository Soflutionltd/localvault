// The popup imports this module only on a browser icon miss. Never navigate
// to a saved login URL, even to discover its icon.
const cacheName = "localvault-site-icons-v1";

const maxBytes = 256 * 1024;
const maxIcons = 256;

async function cacheKey(site) {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(site));
  const hash = Array.from(new Uint8Array(digest), byte => byte.toString(16).padStart(2, "0")).join("");
  // Synthetic CacheStorage key, never fetched. Do not retain the login URL.
  return "https://localvault.invalid/icons/" + hash;
}

async function storeIcon(key, png) {
  const cache = await caches.open(cacheName);
  await cache.put(key, new Response(png, { headers: { "Content-Type": "image/png" } }));
  const keys = await cache.keys();
  for (const old of keys.slice(0, Math.max(0, keys.length - maxIcons))) await cache.delete(old);
}

async function downloadIcon(url, signal) {
  const response = await fetch(url, {
    credentials: "omit", referrerPolicy: "no-referrer", redirect: "error",
    cache: "no-store", signal,
  });
  const type = response.headers.get("content-type")?.split(";")[0].trim().toLowerCase();
  if (!response.ok || !response.body || !/^image\/(?:png|jpeg|webp|gif|svg\+xml|x-icon|vnd\.microsoft\.icon)$/.test(type)
      || Number(response.headers.get("content-length")) > maxBytes) {
    await response.body?.cancel();
    return null;
  }

  const reader = response.body.getReader();
  const chunks = [];
  let size = 0;
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > maxBytes) {
      await reader.cancel();
      return null;
    }
    chunks.push(value);
  }
  if (!size) return null;

  // Decode as an image, never insert downloaded markup into the document.
  // Cache only a small, static raster, including for SVG and animated sources.
  const source = URL.createObjectURL(new Blob(chunks, { type }));
  try {
    const image = new Image(64, 64);
    image.src = source;
    await image.decode();
    if (signal.aborted || image.naturalWidth > 4096 || image.naturalHeight > 4096) return null;
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 64;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    const ratio = image.naturalWidth / image.naturalHeight || 1;
    const w = Math.min(64, 64 * ratio);
    const h = Math.min(64, 64 / ratio);
    ctx.drawImage(image, (64 - w) / 2, (64 - h) / 2, w, h);
    if (!ctx.getImageData(0, 0, 64, 64).data.some((v, i) => i % 4 === 3 && v)) return null;
    return await new Promise(resolve => canvas.toBlob(resolve, "image/png"));
  } finally {
    URL.revokeObjectURL(source);
  }
}

export async function siteIcon(page, options) {
  const { active, force, signal, downloads } = options;
  const root = page.origin + "/";
  const current = active?.origin === page.origin;
  const pageKey = await cacheKey(page.origin + page.pathname);
  const rootKey = page.pathname === "/" ? pageKey : await cacheKey(root);
  if (!force) {
    const cache = await caches.open(cacheName).catch(() => null);
    if (cache) {
      const match = await cache.match(pageKey) || (pageKey !== rootKey && await cache.match(rootKey));
      if (match) return match.blob();
    }
  }
  if ((!current && !force) || signal.aborted) return null;
  const candidates = new Set();
  if (current && options.iconUrl) {
    try {
      const icon = new URL(options.iconUrl);
      if (
        icon.protocol === "https:" && icon.origin === page.origin && !icon.username && !icon.password &&
        icon.pathname !== "/" && icon.pathname !== active.pathname && icon.pathname !== page.pathname
      ) {
        candidates.add(icon.origin + icon.pathname);
      }
    } catch { /* No usable tab icon. */ }
  }
  const standard = page.origin + "/favicon.ico";
  candidates.add(standard);
  for (const url of candidates) {
    if (signal.aborted) return null;
    // Share each request across list rows and details, including failures.
    if (!downloads.has(url)) {
      const deadline = AbortSignal.any([signal, AbortSignal.timeout(3500)]);
      downloads.set(url, downloadIcon(url, deadline).catch(() => null));
    }
    const png = await downloads.get(url);
    if (!png || signal.aborted) {
      if (force && !signal.aborted) downloads.delete(url);
      continue;
    }
    const key = url === standard ? rootKey : pageKey;
    if (!downloads.has(key)) {
      downloads.set(key, storeIcon(key, png).then(() => true, () => false));
    }
    const saved = await downloads.get(key);
    if (!saved) {
      downloads.delete(key);
      // The manual action redraws the pane from disk. Don't report a
      // successful save if storage is unavailable or full.
      if (force) return null;
    }
    return png;
  }
  return null;
}
