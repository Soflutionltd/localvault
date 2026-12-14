/**
 * A vault's picture: one of the app's Fluent 3D icons, a small photo the person imported, or the
 * default vault glyph. The 3D icons are Microsoft's Fluent Emoji (MIT licence, see
 * icons/fluent/LICENSE).
 */
import { ICONS, el, icon } from "../atoms/dom.js";

/** @type {ReadonlyArray<readonly [string, string]>} slug, then the label read aloud */
export const FLUENT_VAULT_ICONS = [
  ["locked", "Cadenas"],
  ["key", "Clé"],
  ["shield", "Bouclier"],
  ["house", "Maison"],
  ["office-building", "Entreprise"],
  ["hotel", "Hôtel"],
  ["classical-building", "Administration"],
  ["bank", "Banque"],
  ["briefcase", "Mallette"],
  ["credit-card", "Carte bancaire"],
  ["money-bag", "Argent"],
  ["receipt", "Reçu"],
  ["balance-scale", "Balance"],
  ["chart-increasing", "Graphique"],
  ["clipboard", "Porte-bloc"],
  ["calendar", "Calendrier"],
  ["laptop", "Ordinateur portable"],
  ["desktop-computer", "Ordinateur"],
  ["mobile-phone", "Téléphone portable"],
  ["telephone-receiver", "Téléphone"],
  ["television", "Télévision"],
  ["globe-with-meridians", "Internet"],
  ["envelope", "Enveloppe"],
  ["package", "Colis"],
  ["wrapped-gift", "Cadeau"],
  ["shopping-cart", "Courses"],
  ["shopping-bags", "Achats"],
  ["fork-and-knife-with-plate", "Restaurant"],
  ["hot-beverage", "Café"],
  ["wine-glass", "Vin"],
  ["cocktail-glass", "Bar"],
  ["pizza", "Pizza"],
  ["bellhop-bell", "Réception"],
  ["bed", "Chambre"],
  ["lotus", "Spa"],
  ["herb", "Plante"],
  ["seedling", "Jeune pousse"],
  ["airplane", "Avion"],
  ["automobile", "Voiture"],
  ["bicycle", "Vélo"],
  ["camping", "Camping"],
  ["beach-with-umbrella", "Plage"],
  ["dog-face", "Chien"],
  ["cat-face", "Chat"],
  ["teddy-bear", "Ours en peluche"],
  ["red-heart", "Cœur"],
  ["star", "Étoile"],
  ["fire", "Feu"],
  ["rocket", "Fusée"],
  ["gear", "Engrenage"],
  ["hammer-and-wrench", "Outils"],
  ["toolbox", "Boîte à outils"],
  ["graduation-cap", "École"],
  ["books", "Livres"],
  ["camera", "Appareil photo"],
  ["musical-note", "Musique"],
  ["video-game", "Jeux vidéo"],
  ["soccer-ball", "Sport"],
  ["hospital", "Hôpital"],
  ["pill", "Santé"],
  ["tooth", "Dentiste"],
  ["sun", "Soleil"],
  ["crescent-moon", "Lune"],
  ["rainbow", "Arc-en-ciel"],
  ["high-voltage", "Électricité"],
  ["gem-stone", "Diamant"],
  ["crown", "Couronne"],
  ["party-popper", "Fête"],
  ["puzzle-piece", "Puzzle"],
  ["robot", "Robot"],
  ["locked-with-key", "Cadenas et clé"],
  ["old-key", "Clé ancienne"],
];

const KNOWN_SLUGS = new Set(FLUENT_VAULT_ICONS.map(([slug]) => slug));
const PHOTO_PREFIXES = ["data:image/jpeg;base64,", "data:image/png;base64,", "data:image/webp;base64,"];
/** Same limit as the core: a picture of about 20 KB once encoded. */
const PHOTO_MAX_CHARS = 40_000;
const PHOTO_SIZE = 128;

/** @param {string} slug */
export function fluentIconUrl(slug) {
  return `icons/fluent/${slug}.webp`;
}

/**
 * @param {{ kind?: string, icon?: string, name?: string }} vault
 * @param {number} size
 * @returns {HTMLSpanElement}
 */
export function vaultIconNode(vault, size) {
  const value = String(vault.icon || "");
  const slug = value.startsWith("fluent:") ? value.slice("fluent:".length) : "";
  const isPhoto = PHOTO_PREFIXES.some((prefix) => value.startsWith(prefix));
  if (KNOWN_SLUGS.has(slug) || isPhoto) {
    const wrap = el("span", "", `vault-avatar${isPhoto ? " vault-avatar-photo" : ""}`);
    wrap.style.width = `${size}px`;
    wrap.style.height = `${size}px`;
    const img = document.createElement("img");
    img.src = isPhoto ? value : fluentIconUrl(slug);
    img.alt = "";
    img.draggable = false;
    img.width = size;
    img.height = size;
    wrap.append(img);
    return wrap;
  }
  const isPersonal = vault.kind === "personal";
  const glyph = el("span", "", `nav-item-icon ${isPersonal ? "tone-slate" : "tone-indigo"}`);
  glyph.append(icon(isPersonal ? ICONS.shield : ICONS.vault, Math.max(12, size - 3)));
  return glyph;
}

/**
 * Crops a photo to its centred square and shrinks it to a small JPEG, shown as a circle.
 * @param {File} file
 * @returns {Promise<string>}
 */
export async function photoToVaultIcon(file) {
  if (!file.type.startsWith("image/")) {
    throw new Error("Choisissez une image (JPEG, PNG ou WebP).");
  }
  let bitmap;
  try {
    bitmap = await createImageBitmap(file);
  } catch {
    throw new Error("Cette image ne peut pas être lue. Essayez une photo JPEG ou PNG.");
  }
  const side = Math.min(bitmap.width, bitmap.height);
  const canvas = document.createElement("canvas");
  canvas.width = PHOTO_SIZE;
  canvas.height = PHOTO_SIZE;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("Impossible de préparer l'image.");
  ctx.fillStyle = "#ffffff";
  ctx.fillRect(0, 0, PHOTO_SIZE, PHOTO_SIZE);
  ctx.imageSmoothingQuality = "high";
  ctx.drawImage(
    bitmap,
    (bitmap.width - side) / 2,
    (bitmap.height - side) / 2,
    side,
    side,
    0,
    0,
    PHOTO_SIZE,
    PHOTO_SIZE,
  );
  bitmap.close();
  for (const quality of [0.86, 0.75, 0.6, 0.45]) {
    const url = canvas.toDataURL("image/jpeg", quality);
    if (url.length <= PHOTO_MAX_CHARS) return url;
  }
  throw new Error("Cette image reste trop lourde. Essayez une autre photo.");
}
