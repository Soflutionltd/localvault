// @ts-check

import {
  detectBrand,
  extractNormalizedHost,
  inferBrandTitleFromUrl,
  makeBrandOrMonogramBadge,
} from "./brands.js";
import { createSwitchRow } from "./components/atoms/controls.js";
import { ICONS, el, icon } from "./components/atoms/dom.js";
import {
  FLUENT_VAULT_ICONS,
  fluentIconUrl,
  photoToVaultIcon,
  vaultIconNode,
} from "./components/molecules/vault-icon.js";
import { renderBackupSettingsPane } from "./components/organisms/backup-settings.js";
import { openRestoreBackupModal } from "./components/organisms/restore-wizard.js";
import {
  buildWatchtowerDrawer,
  formatRelativeFrench,
} from "./components/organisms/watchtower-drawer.js";

// On macOS the window has no title bar and the traffic lights sit over the page: the layout
// leaves them room. Windows and Linux keep their native title bar.
if (navigator.userAgent.includes("Macintosh")) document.documentElement.classList.add("mac-overlay");

const BRAND_ELIGIBLE_KINDS = new Set([
  "login",
  "password",
  "api_credential",
  "email_account",
  "server",
  "database",
  "software_license",
]);

/** @type {Map<string, string | null>} */
const cachedFaviconsByHost = new Map();
/** @type {Map<string, string | null>} */
const cachedFaviconsByItem = new Map();

/**
 * Hydrate the in-memory favicon map from the local offline cache (zero network requests).
 * Only fetches hosts/item IDs not yet checked during this session.
 * @param {any[]} itemsList
 */
async function hydrateCachedFavicons(itemsList) {
  if (!Array.isArray(itemsList) || !itemsList.length) return;
  /** @type {string[]} */
  const missingHosts = [];
  /** @type {string[]} */
  const missingItems = [];
  const seenHosts = new Set();
  const seenItems = new Set();

  for (const item of itemsList) {
    if (!item) continue;
    if (item.id && !cachedFaviconsByItem.has(item.id) && !seenItems.has(item.id)) {
      seenItems.add(item.id);
      missingItems.push(String(item.id));
    }
    if (Array.isArray(item.urls)) {
      for (const raw of item.urls) {
        const host = extractNormalizedHost(raw);
        if (host && !cachedFaviconsByHost.has(host) && !seenHosts.has(host)) {
          seenHosts.add(host);
          missingHosts.push(host);
        }
      }
    }
  }
  if (!missingHosts.length && !missingItems.length) return;
  try {
    const res = await api({
      cmd: "get_favicons",
      hosts: missingHosts,
      item_ids: missingItems,
    });
    const byHost = (res && res.by_host) || {};
    const byItem = (res && res.by_item) || {};
    for (const h of missingHosts) {
      cachedFaviconsByHost.set(h, typeof byHost[h] === "string" ? byHost[h] : null);
    }
    for (const id of missingItems) {
      cachedFaviconsByItem.set(id, typeof byItem[id] === "string" ? byItem[id] : null);
    }
  } catch {
    // Offline icon cache lookup is purely best-effort
  }
}

/**
 * Query local offline favicon cache for a single URL host (always refreshes in case extension cached it recently).
 * @param {string} rawUrl
 * @returns {Promise<string | null>}
 */
async function fetchCachedFaviconForHost(rawUrl) {
  const host = extractNormalizedHost(rawUrl);
  if (!host) return null;
  try {
    const res = await api({ cmd: "get_favicons", hosts: [host], item_ids: [] });
    const dataUrl = res && res.by_host && typeof res.by_host[host] === "string" ? res.by_host[host] : null;
    cachedFaviconsByHost.set(host, dataUrl);
    return dataUrl;
  } catch {
    return null;
  }
}

/**
 * Resize any picked/pasted image file locally on canvas into a crisp 64x64 PNG data URL.
 * @param {File} file
 * @returns {Promise<string>}
 */
async function rasterizeCustomIconFile(file) {
  const rawDataUrl = await new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result || ""));
    reader.onerror = () => reject(new Error("Impossible de lire ce fichier image."));
    reader.readAsDataURL(file);
  });
  /** @type {HTMLImageElement} */
  const img = await new Promise((resolve, reject) => {
    const image = new Image();
    image.onload = () => resolve(image);
    image.onerror = () => reject(new Error("Format d'image non pris en charge."));
    image.src = rawDataUrl;
  });
  const srcW = img.naturalWidth || img.width;
  const srcH = img.naturalHeight || img.height;
  if (!srcW || !srcH) throw new Error("Image vide ou illisible.");
  const size = 64;
  const canvas = document.createElement("canvas");
  canvas.width = size;
  canvas.height = size;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("Canvas indisponible.");
  ctx.clearRect(0, 0, size, size);
  const scale = Math.min(size / srcW, size / srcH);
  const drawW = Math.max(1, Math.round(srcW * scale));
  const drawH = Math.max(1, Math.round(srcH * scale));
  const dx = Math.floor((size - drawW) / 2);
  const dy = Math.floor((size - drawH) / 2);
  ctx.imageSmoothingEnabled = true;
  ctx.imageSmoothingQuality = "high";
  ctx.drawImage(img, dx, dy, drawW, drawH);
  return canvas.toDataURL("image/png");
}

/**
 * Returns a custom item logo, local brand logo, locally cached favicon, or colored monogram badge
 * when website icons are enabled, falling back to the category badge for other item types.
 * @param {{ id?: string | null, kind?: string, title?: string, urls?: string[], pending_custom_icon?: string | null, remove_custom_icon?: boolean, card_network?: string | null, card_network_label?: string | null }} item
 * @param {"sm"|"md"|"lg"} size
 * @returns {HTMLElement}
 */
function makeItemIcon(item, size) {
  const kind = item.kind || "login";
  const customIconUrl = item.remove_custom_icon
    ? null
    : item.pending_custom_icon || (item.id ? cachedFaviconsByItem.get(String(item.id)) || null : null);
  let cachedFaviconUrl = null;
  if (Array.isArray(item.urls)) {
    for (const raw of item.urls) {
      const host = extractNormalizedHost(raw);
      if (host) {
        const hit = cachedFaviconsByHost.get(host);
        if (hit) {
          cachedFaviconUrl = hit;
          break;
        }
      }
    }
  }
  const iconOptions =
    customIconUrl || cachedFaviconUrl ? { customIconUrl, cachedFaviconUrl } : null;

  if (customIconUrl) {
    return makeBrandOrMonogramBadge(item, size, iconOptions);
  }
  if (currentSettings?.show_website_icons !== false) {
    if (kind === "login") {
      return makeBrandOrMonogramBadge(item, size, iconOptions);
    }
    if (BRAND_ELIGIBLE_KINDS.has(kind) && (detectBrand(item) || cachedFaviconUrl)) {
      return makeBrandOrMonogramBadge(item, size, iconOptions);
    }
  }
  if (kind === "card" && item.card_network && CARD_NETWORK_MARKS[item.card_network]) {
    return makeCardNetworkBadge(item.card_network, item.card_network_label || "", size);
  }
  return makeCategoryBadge(kind, size);
}

/**
 * How each payment network is drawn in a badge: two overlapping discs, or its name on its colour.
 * @type {Record<string, { discs?: boolean, text?: string, small?: boolean }>}
 */
const CARD_NETWORK_MARKS = {
  visa: { text: "VISA" },
  mastercard: { discs: true },
  maestro: { discs: true },
  amex: { text: "AMEX" },
  discover: { text: "DISCOVER", small: true },
  diners: { text: "DINERS", small: true },
  jcb: { text: "JCB" },
  unionpay: { text: "UnionPay", small: true },
};

/**
 * The badge of a payment card whose network is known, in the sizes of the category badge.
 * @param {string} network @param {string} label @param {"sm" | "md" | "lg"} size
 */
function makeCardNetworkBadge(network, label, size) {
  const mark = CARD_NETWORK_MARKS[network];
  const sizeClass = size === "lg" ? " cat-badge-lg" : size === "sm" ? " cat-badge-sm" : "";
  const badge = el("span", "", `cat-badge card-net card-net-${network}${sizeClass}`);
  badge.setAttribute("role", "img");
  badge.setAttribute("aria-label", label);
  if (mark.discs) {
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns, "svg");
    svg.setAttribute("viewBox", "0 0 24 15");
    svg.setAttribute("class", "card-net-discs");
    const shape = (/** @type {string} */ tag, /** @type {Record<string, string>} */ attrs) => {
      const node = document.createElementNS(ns, tag);
      for (const [name, value] of Object.entries(attrs)) node.setAttribute(name, value);
      return node;
    };
    // Two discs and, drawn over them, the lens where they meet.
    svg.append(
      shape("circle", { cx: "7.5", cy: "7.5", r: "7.5", class: "card-net-disc-a" }),
      shape("circle", { cx: "16.5", cy: "7.5", r: "7.5", class: "card-net-disc-b" }),
      shape("path", { d: "M12 1.5a7.5 7.5 0 0 1 0 12a7.5 7.5 0 0 1 0-12Z", class: "card-net-disc-both" }),
    );
    badge.append(svg);
  } else {
    badge.append(el("span", mark.text || "", mark.small ? "card-net-text card-net-text-small" : "card-net-text"));
  }
  return badge;
}

/** @param {string} raw */
function normalizeSearchText(raw) {
  return String(raw || "")
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .trim();
}

/** @param {string} raw */
function stripUrlPrefix(raw) {
  return String(raw || "")
    .trim()
    .replace(/^https?:\/\//i, "")
    .replace(/^www\./i, "");
}

/** @param {string} raw */
function extractHostClean(raw) {
  const stripped = stripUrlPrefix(raw);
  return stripped.split(/[/?#:]/)[0].toLowerCase();
}

/** @param {string} raw */
function shortUrlDisplay(raw) {
  const clean = stripUrlPrefix(raw).replace(/\/+$/, "");
  return clean.length > 34 ? `${clean.slice(0, 33)}…` : clean;
}

/**
 * Compute relevance score for a vault item against a search query.
 * Higher is more relevant; 0 means no match across tokens.
 * @param {any} item
 * @param {string} query
 * @returns {number}
 */
function scoreItemForSearch(item, query) {
  const tokens = normalizeSearchText(query).split(/\s+/).filter(Boolean);
  if (!tokens.length) return 0;

  const title = normalizeSearchText(item?.title || "");
  const titleClean = stripUrlPrefix(title);
  const titleWords = titleClean.split(/[^a-z0-9]+/).filter(Boolean);
  const user = normalizeSearchText(item?.username || "");
  const urls = Array.isArray(item?.urls) ? item.urls : [];
  const tags = Array.isArray(item?.tags) ? item.tags.map(normalizeSearchText) : [];

  let total = 0;
  for (const token of tokens) {
    let best = 0;
    if (title) {
      if (title === token || titleClean === token) best = Math.max(best, 1000);
      else if (title.startsWith(token) || titleClean.startsWith(token)) best = Math.max(best, 880);
      else if (titleWords.some((w) => w.startsWith(token))) best = Math.max(best, 640);
      else if (title.includes(token)) best = Math.max(best, 460);
    }
    for (const rawUrl of urls) {
      const host = extractHostClean(rawUrl);
      const rootLabel = host.split(".")[0] || "";
      if (host) {
        if (host === token || rootLabel === token) best = Math.max(best, 960);
        else if (host.startsWith(token) || rootLabel.startsWith(token)) best = Math.max(best, 820);
        else if (host.includes(token)) best = Math.max(best, 580);
        else if (normalizeSearchText(rawUrl).includes(token)) best = Math.max(best, 320);
      }
    }
    if (user) {
      if (user === token) best = Math.max(best, 520);
      else if (user.startsWith(token)) best = Math.max(best, 380);
      else if (user.includes(token)) best = Math.max(best, 260);
    }
    for (const tag of tags) {
      if (tag === token) best = Math.max(best, 300);
      else if (tag.startsWith(token)) best = Math.max(best, 220);
      else if (tag.includes(token)) best = Math.max(best, 140);
    }
    if (best === 0) return 0;
    total += best;
  }
  if (item?.favorite) total += 20;
  return total;
}

/**
 * Normalize a title for alphabetical grouping (strips protocol, leading www.,
 * and bare root TLD so "Instagram" and "www.instagram.com" sort together).
 * @param {string} raw
 * @returns {string}
 */
function normalizedAlphaTitle(raw) {
  const cleaned = stripUrlPrefix(normalizeSearchText(raw || ""));
  const rootDomainMatch = cleaned.match(/^([a-z0-9-]+)\.[a-z]{2,}$/);
  return rootDomainMatch ? rootDomainMatch[1] : cleaned;
}

/**
 * Alphabetical ascending comparator for search results (service -> username -> raw title -> URL).
 * @param {any} a
 * @param {any} b
 * @returns {number}
 */
function compareItemsAlphabetically(a, b) {
  const titleCmp = normalizedAlphaTitle(a?.title).localeCompare(
    normalizedAlphaTitle(b?.title),
    "fr",
    { sensitivity: "base", numeric: true },
  );
  if (titleCmp !== 0) return titleCmp;
  const userCmp = String(a?.username || "").localeCompare(
    String(b?.username || ""),
    "fr",
    { sensitivity: "base", numeric: true },
  );
  if (userCmp !== 0) return userCmp;
  const rawTitleCmp = String(a?.title || "").localeCompare(
    String(b?.title || ""),
    "fr",
    { sensitivity: "base", numeric: true },
  );
  if (rawTitleCmp !== 0) return rawTitleCmp;
  const urlA = Array.isArray(a?.urls) && a.urls[0] ? String(a.urls[0]) : "";
  const urlB = Array.isArray(b?.urls) && b.urls[0] ? String(b.urls[0]) : "";
  return urlA.localeCompare(urlB, "fr", { sensitivity: "base", numeric: true });
}

/**
 * Filter matching items and sort by relevance score descending, then alphabetically ascending
 * (grouping domain variants like "Instagram" and "www.instagram.com" by username A -> Z).
 * @param {any[]} items
 * @param {string} query
 * @returns {any[]}
 */
function rankItemsForSearch(items, query) {
  const scored = [];
  for (const item of items) {
    const score = scoreItemForSearch(item, query);
    if (score > 0) scored.push({ item, score });
  }
  scored.sort((a, b) => {
    if (b.score !== a.score) return b.score - a.score;
    return compareItemsAlphabetically(a.item, b.item);
  });
  return scored.map((entry) => entry.item);
}

function closeSearchPopover() {
  document.querySelector(".search-popover")?.remove();
}

document.addEventListener("pointerdown", (event) => {
  const target = /** @type {HTMLElement | null} */ (event.target);
  if (!target) return;
  if (target.closest(".topbar-search") || target.closest(".search-popover")) return;
  closeSearchPopover();
});
window.addEventListener("resize", closeSearchPopover);

const app = document.querySelector("#app");

/** @type {"all" | "favorites" | "developer" | "vault" | "tag" | "archived" | "trash"} */
let navSection = "all";
/** @type {string} */
let selectedVault = "";
/** @type {string} */
let selectedTag = "";
/** @type {boolean} */
let tagsSectionOpen = (() => {
  try {
    return localStorage.getItem("lv_tags_section_open") === "1";
  } catch {
    return false;
  }
})();
/** @type {string} */
let selectedItem = "";
/**
 * Account (or collection) the current selection belongs to; when it changes, the open item and
 * vault of the previous account are dropped. `null` until the first unlocked draw.
 * @type {string | null}
 */
let selectionScope = null;
/** @type {"item" | "share" | "vault" | "wifi" | "chrome" | "generator" | "mcp" | "cli" | "import"} */
let activeView = "item";
/** @type {"closed" | "picker" | "editor"} */
let itemModalMode = "closed";
/** @type {string} */
let pickerQuery = "";
/** @type {boolean} */
let pickerShowMore = false;
/** @type {any} */
let editorDraft = null;
/** @type {{ label: string, text: string } | null} */
let largeTypeState = null;
/** @type {boolean} */
let recoveryModalOpen = false;
/** @type {string} */
let freshRecoveryCode = "";
/** @type {boolean} */
let gateRecoveryMode = false;
/** @type {boolean} */
let autoTouchAttempted = false;
/** @type {(() => void) | null} */
let pendingAutoTouch = null;
/** @type {boolean} */
let presetMenuOpen = false;
/** @type {boolean} */
let touchConfirmOpen = false;
/** @type {boolean} */
let optionKeyHeld = false;
/** @type {boolean} */
let sidebarCollapsed = false;
/** @type {boolean} */
let secretsForceRevealed = false;
/** @type {Array<(forceFlip: boolean) => void>} */
let secretRowUpdaters = [];
/** @type {string} */
let searchQuery = "";
/** @type {string} */
let appliedSearchQuery = "";
/** @type {string} */
let categoryFilter = "all";
/** @type {"updated_desc" | "updated_asc" | "created_desc" | "created_asc" | "title_asc" | "title_desc" | "favorites_first"} */
let sortMode = (() => {
  try {
    const saved = localStorage.getItem("lv_sort_mode");
    const allowed = [
      "updated_desc",
      "updated_asc",
      "created_desc",
      "created_asc",
      "title_asc",
      "title_desc",
      "favorites_first",
    ];
    if (saved && allowed.includes(saved)) return /** @type {any} */ (saved);
  } catch {
    // Ignore storage errors
  }
  return "updated_desc";
})();
/** @type {boolean} */
let inlineFilterOpen = false;
/** @type {string} */
let inlineFilterQuery = "";
/** @type {(() => void) | null} */
let activeColumnPopoverCleanup = null;
/** @type {boolean} */
let showNewVault = false;
/** @type {boolean} */
let accountMenuOpen = false;
/** @type {boolean} */
let profileModalOpen = false;
/** @type {boolean} */
let ownerOnboardingOpen = false;
/** @type {{ step: 2 | 3, accountId: string, accountName: string, recoveryCode: string, kitDownloaded: boolean, kitPath: string, confirmed: boolean, backupFolder: string } | null} */
let securityOnboardingState = null;
/** @type {"create" | "join"} */
let gateOnboardingTab = "create";
/** The invitation the welcome screen already switched to "create an account" for. */
let gateTabForcedFor = "";
/** @type {{ accountName: string, stepIndex: number } | null} */
let welcomeTourState = null;
/** @type {{ accountName: string, qrMode: "download" | "pair", showBrowsers: boolean } | null} */
let welcomeModalState = null;
/** @type {(() => void) | null} */
let welcomeTourCleanup = null;
/** @type {any} */
let currentStatus = null;
/** @type {boolean} */
let accountsModalOpen = false;
/** @type {boolean} */
let defaultManagerModalOpen = false;
/** @type {any} */
let defaultManagerEnv = null;
let defaultManagerEnvLoading = false;
let defaultManagerEnvRequested = false;
/** @type {boolean} */
let addAccountModalOpen = false;
/** @type {"create" | "join"} */
let addAccountTab = "create";
/** @type {string} */
let unlockAccountId = "";
/**
 * Unlock asked by the browser extension, approved here.
 * @type {{ requestId: string, accountId: string, needsVerify: boolean } | null}
 */
let browserUnlockRequest = null;
/** @type {number | null} */
let browserUnlockTimer = null;
let unlockAccountTouchBusy = false;
/**
 * @typedef {{
 *   token: number,
 *   slotEl: HTMLElement,
 *   accountId: string,
 *   path: string,
 *   active: boolean,
 *   pausedForFocus: boolean,
 *   resizeObserver: ResizeObserver | null,
 *   onResize: (() => void) | null,
 *   onSuccess: () => Promise<void> | void,
 *   onError: (payload: any) => void,
 *   onUnavailable: () => void,
 *   remount: () => void,
 * }} EmbeddedTouchSession
 */
/** @type {EmbeddedTouchSession | null} */
let embeddedTouchSession = null;
let embeddedTouchToken = 0;

/**
 * Unmount any active macOS embedded Touch ID view (LAAuthenticationView) and clear observers.
 * @param {boolean} [cancelNative]
 */
function teardownEmbeddedTouchId(cancelNative = true) {
  embeddedTouchToken += 1;
  const session = embeddedTouchSession;
  embeddedTouchSession = null;
  if (session) {
    if (session.resizeObserver) {
      session.resizeObserver.disconnect();
    }
    if (session.onResize) {
      window.removeEventListener("resize", session.onResize);
      window.removeEventListener("scroll", session.onResize, true);
    }
    session.slotEl.classList.remove("is-mounted");
  }
  if (cancelNative) {
    api({ cmd: "cancel_embedded_touch_id" }).catch(() => {});
  }
}

/**
 * Mount a native macOS LAAuthenticationView aligned directly over `slotEl`.
 * @param {{
 *   slotEl: HTMLElement,
 *   accountId?: string,
 *   path?: string,
 *   browserRequestId?: string,
 *   onSuccess: () => Promise<void> | void,
 *   onError: (payload: any) => void,
 *   onUnavailable: () => void,
 * }} opts
 */
function mountEmbeddedTouchId({
  slotEl,
  accountId = "",
  path = "",
  browserRequestId = "",
  onSuccess,
  onError,
  onUnavailable,
}) {
  teardownEmbeddedTouchId(true);
  const token = ++embeddedTouchToken;

  /** @type {EmbeddedTouchSession} */
  const session = {
    token,
    slotEl,
    accountId,
    path,
    active: false,
    pausedForFocus: false,
    resizeObserver: null,
    onResize: null,
    onSuccess,
    onError,
    onUnavailable,
    remount: () => {
      mountEmbeddedTouchId({
        slotEl,
        accountId,
        path,
        browserRequestId,
        onSuccess,
        onError,
        onUnavailable,
      });
    },
  };
  embeddedTouchSession = session;

  const syncRect = () => {
    if (
      !embeddedTouchSession ||
      embeddedTouchSession.token !== token ||
      !embeddedTouchSession.active
    ) {
      return;
    }
    if (!slotEl.isConnected) {
      teardownEmbeddedTouchId(true);
      return;
    }
    const rect = slotEl.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    api({
      cmd: "update_embedded_touch_id_rect",
      x: rect.left,
      y: rect.top,
      width: rect.width,
      height: rect.height,
    }).catch(() => {});
  };

  window.requestAnimationFrame(async () => {
    if (!embeddedTouchSession || embeddedTouchSession.token !== token) return;
    if (!slotEl.isConnected) {
      teardownEmbeddedTouchId(true);
      return;
    }
    if (!document.hasFocus()) {
      session.active = false;
      session.pausedForFocus = true;
      slotEl.classList.remove("is-mounted");
      return;
    }
    const rect = slotEl.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) {
      teardownEmbeddedTouchId(false);
      onUnavailable();
      return;
    }
    try {
      const res = await api({
        cmd: "start_embedded_touch_id",
        account_id: accountId,
        path,
        browser_request_id: browserRequestId || undefined,
        x: rect.left,
        y: rect.top,
        width: rect.width,
        height: rect.height,
      });
      if (!embeddedTouchSession || embeddedTouchSession.token !== token) {
        api({ cmd: "cancel_embedded_touch_id" }).catch(() => {});
        return;
      }
      if (!res?.started) {
        teardownEmbeddedTouchId(false);
        onUnavailable();
        return;
      }
      session.active = true;
      session.pausedForFocus = false;
      slotEl.classList.add("is-mounted");
      slotEl.classList.remove("is-retry");
      const resizeObserver = typeof ResizeObserver === "function" ? new ResizeObserver(syncRect) : null;
      if (resizeObserver) {
        resizeObserver.observe(document.body);
        resizeObserver.observe(slotEl);
        const containerEl = slotEl.closest("form");
        if (containerEl) {
          resizeObserver.observe(containerEl);
        }
      }
      session.resizeObserver = resizeObserver;
      session.onResize = syncRect;
      window.addEventListener("resize", syncRect);
      window.addEventListener("scroll", syncRect, true);
    } catch {
      if (embeddedTouchSession && embeddedTouchSession.token === token) {
        teardownEmbeddedTouchId(false);
        onUnavailable();
      }
    }
  });
}
/** @type {{ item: any, selectedVaultIds: Set<string> } | null} */
let copyItemState = null;
/** @type {string} */
let shareVaultId = "";
/** The tab shown on a vault's page: "people", "integrations" or "apps". */
let vaultPageTab = "people";
/** @type {string} */
let pairDeviceAccountId = "";
/** @type {boolean} */
let collectionsModalOpen = false;
/** @type {{ id: string, name: string, vault_ids: string[], include_new_vaults: boolean, isNew: boolean } | null} */
let collectionDraft = null;
/** @type {boolean} */
let pairDeviceModalOpen = false;
/** @type {"qr" | "options"} */
let pairDeviceView = "qr";
/** @type {{ svg: string, payload: string } | null} */
let pairDeviceQrData = null;
/** @type {boolean} */
let pairDeviceLoading = false;
/** @type {string} */
let pairDeviceError = "";
/** @type {boolean} */
let settingsOpen = false;
/** @type {boolean} */
let watchtowerOpen = false;
/** @type {"alerts" | "journal"} */
let watchtowerTab = "alerts";
/** @type {"all" | "breached" | "two_fa" | "passwords" | "account"} */
let watchtowerFilter = "all";
/** @type {boolean} */
let watchtowerHibpBusy = false;
/** @type {any} */
let cachedSecurityPayload = null;
/** @type {any[]} */
let cachedActivityEvents = [];
/** @type {boolean} */
let activityLoading = false;
/** @type {boolean} */
let tfaAutoRefreshAttempted = false;
/** @type {"account" | "people" | "general" | "pairing" | "backup" | "appearance" | "security" | "privacy" | "browser" | "autofill" | "shortcuts" | "developer" | "labs" | "advanced" | "about"} */
let settingsTab = "account";
/** @type {boolean} */
let initialViewApplied = false;
/** @type {any} */
let currentSettings = null;

/** Mac App Store edition: no browser link, no developer tools, updates through the store. */
function isAppStoreEdition() {
  return currentStatus?.edition === "app_store";
}
/** @type {any[]} */
let cachedAllItems = [];
/** @type {any[]} */
let cachedVaults = [];
/** @type {number | undefined} */
let totpTimer;
/** @type {number} */
let drawGeneration = 0;
/** @type {number | undefined} */
let toastTimer;

/**
 * @typedef {{
 *   source: "chrome" | "apple" | "firefox" | "1password" | "managers" | "cxf",
 *   browserVariant: "chrome" | "brave" | "edge" | "arc",
 *   tab: "1pux" | "csv" | "cxf",
 *   filePath: string,
 *   preview: any,
 *   loading: boolean,
 *   importing: boolean,
 *   mode: "preserve" | "single" | "attach_only",
 *   targetVaultId: string,
 *   deleteSource: boolean,
 *   csvText: string,
 *   showPasteCsv: boolean,
 *   error: string,
 *   report: any,
 *   dragActive: boolean,
 *   detectedFiles: any[],
 *   dismissedPaths: string[],
 *   clipboardUrlHint: string,
 * }} ImportViewState
 */

/** @returns {ImportViewState} */
function createInitialImportState() {
  return {
    source: "chrome",
    browserVariant: "chrome",
    tab: "csv",
    filePath: "",
    preview: null,
    loading: false,
    importing: false,
    mode: "preserve",
    targetVaultId: "",
    deleteSource: true,
    csvText: "",
    showPasteCsv: false,
    error: "",
    report: null,
    dragActive: false,
    detectedFiles: [],
    dismissedPaths: [],
    clipboardUrlHint: "",
  };
}

/** @type {ImportViewState} */
let importState = createInitialImportState();
/** @type {number | null} */
let importWatchTimer = null;
/** @type {boolean} */
let importWatchBusy = false;

/** @param {Record<string, unknown>} command */
/**
 * @param {string} commandName
 * @param {Record<string, unknown>} [args]
 * @returns {Promise<any>}
 */
async function invokeTauri(commandName, args) {
  const tauri = /** @type {any} */ (window).__TAURI__;
  if (!tauri?.core?.invoke) {
    throw new Error("Pont Tauri introuvable.");
  }
  return /** @type {any} */ (await tauri.core.invoke(commandName, args));
}

/**
 * @param {any} command
 * @returns {Promise<any>}
 */
async function api(command) {
  return invokeTauri("api", { command });
}

/** Refusal sent when a vault is opened on a computer that has never been shown the 2FA code. */
const NEW_DEVICE_NEEDS_TOTP = "Nouvel appareil : saisissez le code 2FA du compte pour l'ouvrir ici.";

/** @type {(() => void) | null} */
let closeVaultContextMenu = null;

const AUTOFILL_CARD_DISMISSED_KEY = "lv_autofill_card_dismissed";
/** Last answer from macOS on whether LocalVault fills passwords system-wide. */
let macosAutofillState = { enabled: /** @type {boolean | null} */ (null), checkedAt: 0, busy: false };

/** Asks macOS again (at most every 30 s) and redraws when the answer changed. */
function refreshMacosAutofillState() {
  if (macosAutofillState.busy || Date.now() - macosAutofillState.checkedAt < 30_000) return;
  macosAutofillState.busy = true;
  api({ cmd: "macos_autofill_state" })
    .then((/** @type {any} */ res) => {
      const enabled = typeof res?.enabled === "boolean" ? res.enabled : null;
      const changed = enabled !== macosAutofillState.enabled;
      macosAutofillState.enabled = enabled;
      macosAutofillState.checkedAt = Date.now();
      if (changed) draw().catch(() => {});
    })
    .catch(() => {
      macosAutofillState.checkedAt = Date.now();
    })
    .finally(() => {
      macosAutofillState.busy = false;
    });
}

window.addEventListener("focus", () => {
  macosAutofillState.checkedAt = 0;
  if (currentStatus?.unlocked && currentStatus?.macos_autofill_available) refreshMacosAutofillState();
});

/**
 * Sidebar card offering to turn on system-wide AutoFill, shown only while macOS reports it off.
 * @param {any} status
 * @returns {HTMLElement | null}
 */
function buildAutofillActivationCard(status) {
  if (!status?.macos_autofill_available) return null;
  refreshMacosAutofillState();
  if (macosAutofillState.enabled !== false) return null;
  try {
    if (localStorage.getItem(AUTOFILL_CARD_DISMISSED_KEY) === "1") return null;
  } catch {
    // storage unavailable: keep showing the card
  }
  const card = el("div", "", "autofill-card");
  const head = el("div", "", "autofill-card-head");
  head.append(el("strong", "Remplissez vos mots de passe partout sur ce Mac"));
  const closeBtn = el("button", "", "autofill-card-close");
  closeBtn.type = "button";
  closeBtn.title = "Masquer";
  closeBtn.setAttribute("aria-label", "Masquer");
  closeBtn.append(icon(ICONS.close, 12));
  closeBtn.addEventListener("click", () => {
    try {
      localStorage.setItem(AUTOFILL_CARD_DISMISSED_KEY, "1");
    } catch {
      // storage unavailable: the card only hides until the next redraw
    }
    card.remove();
  });
  head.append(closeBtn);
  const enableBtn = el("button", "Activer", "btn btn-primary btn-sm");
  enableBtn.type = "button";
  enableBtn.addEventListener("click", async () => {
    enableBtn.disabled = true;
    try {
      const res = await api({ cmd: "enable_macos_autofill" });
      if (res?.opened_settings) {
        showToast("Dans Réglages Système, activez LocalVault puis revenez ici.");
      } else if (res?.enabled) {
        showToast("Remplissage automatique activé.");
      } else {
        showToast("Remplissage automatique non activé.");
      }
      macosAutofillState.checkedAt = 0;
      refreshMacosAutofillState();
    } catch (error) {
      showToast(errorMessage(error));
    } finally {
      enableBtn.disabled = false;
    }
  });
  card.append(
    head,
    el("p", "Safari, Chrome et les apps du Mac proposeront vos identifiants, codes 2FA et clés d'accès.", "autofill-card-text"),
    enableBtn,
  );
  return card;
}

/**
 * Renames a vault and sets its picture and description, for every member.
 * @param {any} vault
 */
function openEditVaultModal(vault) {
  const backdrop = el("div", "", "modal-backdrop");
  const close = () => backdrop.remove();
  wireBackdropDismiss(backdrop, () => close());

  const modal = el("div", "", "compact-modal");
  modal.setAttribute("role", "dialog");
  modal.setAttribute("aria-modal", "true");
  modal.setAttribute("aria-label", "Modifier le coffre");
  modal.addEventListener("click", (event) => event.stopPropagation());

  const head = el("div", "", "compact-modal-head");
  head.append(el("h2", "Modifier le coffre"));
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", close);
  head.append(closeBtn);

  let chosenIcon = String(vault.icon || "");
  const body = el("div", "", "modal-form-stack");

  const preview = el("div", "", "vault-edit-preview");
  const drawPreview = () => {
    preview.replaceChildren(vaultIconNode({ kind: vault.kind, id: vault.id, icon: chosenIcon }, 56));
  };

  const grid = el("div", "", "vault-icon-grid");
  grid.setAttribute("role", "radiogroup");
  grid.setAttribute("aria-label", "Icône du coffre");
  const errNode = el("div", "", "form-error");
  errNode.hidden = true;

  const photoInput = document.createElement("input");
  photoInput.type = "file";
  photoInput.accept = "image/*";
  photoInput.hidden = true;
  photoInput.addEventListener("change", async () => {
    const file = photoInput.files?.[0];
    photoInput.value = "";
    if (!file) return;
    try {
      chosenIcon = await photoToVaultIcon(file);
      errNode.hidden = true;
      drawGrid();
    } catch (error) {
      errNode.textContent = errorMessage(error);
      errNode.hidden = false;
    }
  });

  /** @param {HTMLButtonElement} tile @param {string} value @param {string} label */
  const wireTile = (tile, value, label) => {
    tile.type = "button";
    tile.title = label;
    tile.setAttribute("role", "radio");
    tile.setAttribute("aria-label", label);
    tile.setAttribute("aria-checked", String(chosenIcon === value));
    if (chosenIcon === value) tile.classList.add("selected");
    tile.addEventListener("click", () => {
      chosenIcon = value;
      drawGrid();
    });
  };

  function drawGrid() {
    grid.replaceChildren();
    const addPhoto = el("button", "", "vault-icon-tile vault-icon-add");
    addPhoto.type = "button";
    addPhoto.title = "Importer une photo";
    addPhoto.setAttribute("aria-label", "Importer une photo");
    addPhoto.append(icon(ICONS.plus, 18));
    addPhoto.addEventListener("click", () => photoInput.click());
    grid.append(addPhoto);
    if (chosenIcon.startsWith("data:")) {
      const photoTile = el("button", "", "vault-icon-tile");
      photoTile.append(vaultIconNode({ icon: chosenIcon }, 30));
      wireTile(photoTile, chosenIcon, "Votre photo");
      grid.append(photoTile);
    }
    const plain = el("button", "", "vault-icon-tile");
    plain.append(vaultIconNode({ kind: vault.kind, id: vault.id, icon: "" }, 30));
    wireTile(plain, "", "Icône par défaut");
    grid.append(plain);
    for (const [slug, label] of FLUENT_VAULT_ICONS) {
      const tile = el("button", "", "vault-icon-tile");
      const img = document.createElement("img");
      img.src = fluentIconUrl(slug);
      img.alt = "";
      img.width = 30;
      img.height = 30;
      img.loading = "lazy";
      img.draggable = false;
      tile.append(img);
      wireTile(tile, `fluent:${slug}`, label);
      grid.append(tile);
    }
    drawPreview();
  }

  const nameField = el("label", "", "field");
  nameField.append(el("span", "Nom", "field-label"));
  const nameInput = document.createElement("input");
  nameInput.className = "input";
  nameInput.maxLength = 80;
  nameInput.value = String(vault.name || "");
  nameInput.required = true;
  nameField.append(nameInput);

  const descField = el("label", "", "field");
  descField.append(el("span", "Description", "field-label"));
  const descInput = document.createElement("textarea");
  descInput.className = "input";
  descInput.rows = 3;
  descInput.maxLength = 500;
  descInput.placeholder = "À quoi sert ce coffre ? (facultatif)";
  descInput.value = String(vault.description || "");
  descField.append(descInput);

  const iconField = el("div", "", "field");
  iconField.append(el("span", "Icône", "field-label"), grid);

  const sharedNote = vault.shared
    ? el("p", "Les membres du coffre verront ces changements à leur prochaine synchronisation.", "sec-note")
    : null;
  const credit = el("p", "Icônes 3D : Fluent Emoji de Microsoft, sous licence MIT.", "vault-icon-credit");

  const top = el("div", "", "vault-edit-top");
  const topFields = el("div", "", "vault-edit-top-fields");
  topFields.append(nameField);
  top.append(preview, topFields);

  body.append(top, descField, iconField, photoInput, errNode);
  if (sharedNote) body.append(sharedNote);
  body.append(credit);

  const foot = el("div", "", "compact-modal-foot");
  const cancelBtn = el("button", "Annuler", "btn btn-secondary");
  cancelBtn.type = "button";
  cancelBtn.addEventListener("click", close);
  const saveBtn = el("button", "Enregistrer", "btn btn-primary");
  saveBtn.type = "button";
  saveBtn.addEventListener("click", async () => {
    const name = nameInput.value.trim();
    if (!name) {
      errNode.textContent = "Donnez un nom au coffre.";
      errNode.hidden = false;
      nameInput.focus();
      return;
    }
    saveBtn.disabled = true;
    errNode.hidden = true;
    try {
      await api({
        cmd: "set_vault_details",
        vault_id: vault.id,
        name,
        icon: chosenIcon,
        description: descInput.value.trim(),
      });
      close();
      showToast("Coffre modifié.");
      await draw();
    } catch (error) {
      errNode.textContent = errorMessage(error);
      errNode.hidden = false;
      saveBtn.disabled = false;
    }
  });
  nameInput.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      saveBtn.click();
    }
  });
  foot.append(cancelBtn, saveBtn);

  drawGrid();
  modal.append(head, body, foot);
  backdrop.append(modal);
  app?.append(backdrop);
  nameInput.focus();
  nameInput.select();
}

/**
 * The app's own right-click menu on a vault of the sidebar: open, copy its id, edit, share, delete.
 * @param {MouseEvent} event
 * @param {any} vault
 */
function openVaultContextMenu(event, vault) {
  closeVaultContextMenu?.();
  const isPersonal = vault.kind === "personal";
  const menu = el("div", "", "account-menu vault-context-menu");
  menu.setAttribute("role", "menu");
  /** @param {string} label @param {() => void} onPick @param {string} [extra] */
  const entry = (label, onPick, extra = "") => {
    const btn = el("button", label, `menu-entry ${extra}`.trim());
    btn.type = "button";
    btn.setAttribute("role", "menuitem");
    btn.addEventListener("click", () => {
      close();
      onPick();
    });
    menu.append(btn);
    return btn;
  };
  entry("Ouvrir", () => {
    navSection = "vault";
    selectedVault = vault.id;
    selectedItem = "";
    activeView = "item";
    draw().catch(() => {});
  });
  entry("Copier l'identifiant du coffre", async () => {
    try {
      await api({ cmd: "copy", text: String(vault.id) });
      copiedToast("Identifiant du coffre");
    } catch (error) {
      showToast(errorMessage(error));
    }
  });
  if (vault.can_manage) {
    entry("Modifier le coffre…", () => openEditVaultModal(vault));
  }
  entry("Gérer l'accès…", () => openVaultPage(vault.id, "apps"));
  if (isPersonal) {
    const note = el("div", "Le coffre Personnel ne se partage pas.", "vault-context-note");
    menu.append(el("div", "", "menu-sep"), note);
  } else {
    entry(vault.shared ? "Gérer le partage…" : "Partager…", () => openVaultPage(vault.id, "people"));
    if (vault.can_manage) {
      menu.append(el("div", "", "menu-sep"));
      entry(
        "Supprimer le coffre…",
        async () => {
          const ok = window.confirm(
            `Supprimer définitivement le coffre « ${vault.name} » et tous ses éléments ? Ils ne pourront pas être récupérés.`,
          );
          if (!ok) return;
          try {
            await api({ cmd: "delete_vault", vault_id: vault.id });
            if (selectedVault === vault.id) {
              selectedVault = "";
              navSection = "all";
              selectedItem = "";
            }
            showToast("Coffre supprimé.");
            await draw();
          } catch (error) {
            showToast(errorMessage(error));
          }
        },
        "menu-entry-danger",
      );
    }
  }
  document.body.append(menu);
  const rect = menu.getBoundingClientRect();
  const left = Math.min(event.clientX, window.innerWidth - rect.width - 8);
  const top = Math.min(event.clientY, window.innerHeight - rect.height - 8);
  menu.style.left = `${Math.max(8, left)}px`;
  menu.style.top = `${Math.max(8, top)}px`;
  /** @param {Event} ev */
  const onOutside = (ev) => {
    if (ev.target instanceof Node && menu.contains(ev.target)) return;
    close();
  };
  /** @param {KeyboardEvent} ev */
  const onKey = (ev) => {
    if (ev.key !== "Escape") return;
    ev.stopPropagation();
    close();
  };
  function close() {
    menu.remove();
    document.removeEventListener("pointerdown", onOutside, true);
    document.removeEventListener("contextmenu", onOutside, true);
    document.removeEventListener("keydown", onKey, true);
    window.removeEventListener("blur", close);
    window.removeEventListener("resize", close);
    if (closeVaultContextMenu === close) closeVaultContextMenu = null;
  }
  document.addEventListener("pointerdown", onOutside, true);
  document.addEventListener("contextmenu", onOutside, true);
  document.addEventListener("keydown", onKey, true);
  window.addEventListener("blur", close);
  window.addEventListener("resize", close);
  closeVaultContextMenu = close;
  menu.querySelector("button")?.focus();
}

/**
 * "Personnel", "Partagé" (someone else has access) or "Privé" (shareable, no one invited yet).
 * @param {any} vault
 */
function vaultKindLabel(vault) {
  if (vault?.kind === "personal") return "Personnel";
  return vault?.shared ? "Partagé" : "Privé";
}

/** Puts the lock screen's unlock form back in place of the new-device code step. */
function restoreGateAfterCode() {
  const gateScreen = document.querySelector(".gate-screen");
  gateScreen?.querySelector(":scope > .gate-code-step")?.remove();
  const gateCard = gateScreen?.querySelector(":scope > .gate-card");
  if (gateCard instanceof HTMLElement) gateCard.hidden = false;
}

/**
 * Asks for the account's 2FA code the first time a vault opens on this computer.
 * @param {string} problem the previous attempt's error, if any
 * @returns {Promise<string | null>}
 */
function askNewDeviceCode(problem) {
  return new Promise((resolve) => {
    // On the lock screen the step takes the place of the unlock form, in the same window;
    // elsewhere (an account opened from inside the app) it opens over the page.
    const gateScreen = document.querySelector(".gate-screen");
    gateScreen?.querySelector(":scope > .gate-code-step")?.remove();
    const gateCard = gateScreen?.querySelector(":scope > .gate-card:not(.gate-code-step)") || null;
    const inline = Boolean(gateScreen && gateCard && !document.querySelector(".modal-backdrop"));
    if (inline) teardownEmbeddedTouchId(true);
    const backdrop = el("div", "", "modal-backdrop");
    /** @param {string | null} value */
    const close = (value) => {
      document.removeEventListener("keydown", onKey);
      if (inline && value) {
        // Stays on screen while the vault opens, so the unlock form never flashes back.
        codeInput.disabled = true;
        cancelBtn.disabled = true;
        confirmBtn.disabled = true;
        confirmBtn.textContent = "Ouverture…";
      } else if (inline) {
        restoreGateAfterCode();
      } else {
        backdrop.remove();
      }
      resolve(value);
    };
    /** @param {KeyboardEvent} event */
    const onKey = (event) => {
      if (event.key === "Escape") close(null);
    };
    document.addEventListener("keydown", onKey);
    const modal = el("form", "", inline ? "gate-card gate-code-step" : "compact-modal");
    modal.addEventListener("click", (event) => event.stopPropagation());
    const intro =
      "C'est la première fois que ce compte s'ouvre sur cet ordinateur. Saisissez le code à 6 chiffres de votre application d'authentification (Google Authenticator ou autre). Il ne sera plus demandé ici ensuite.";
    if (inline) {
      const head = el("div", "", "gate-head");
      const emblem = el("div", "", "gate-emblem");
      emblem.append(icon(ICONS.lock, 26));
      head.append(emblem, el("h1", "Nouvel appareil", "gate-title"), el("p", intro, "gate-subtitle"));
      modal.append(head);
    } else {
      modal.append(el("h2", "Nouvel appareil"), el("p", intro, "sec-note"));
    }
    const codeInput = document.createElement("input");
    codeInput.className = "input input-mono totp-code-input";
    codeInput.type = "text";
    codeInput.inputMode = "numeric";
    codeInput.autocomplete = "one-time-code";
    codeInput.maxLength = 7;
    codeInput.placeholder = "Code 2FA à 6 chiffres";
    codeInput.setAttribute("aria-label", "Code 2FA à 6 chiffres");
    const errBox = el("p", problem, "gate-error");
    errBox.hidden = !problem;
    const acts = el("div", "", inline ? "actions-row gate-code-actions" : "actions-row");
    const cancelBtn = el("button", "Annuler", "btn btn-ghost btn-sm");
    cancelBtn.type = "button";
    cancelBtn.addEventListener("click", () => close(null));
    const confirmBtn = el("button", "Ouvrir", inline ? "btn btn-primary" : "btn btn-primary btn-sm");
    confirmBtn.type = "submit";
    acts.append(cancelBtn, confirmBtn);
    modal.append(codeInput, errBox, acts);
    modal.addEventListener("submit", (event) => {
      event.preventDefault();
      const digits = codeInput.value.replace(/\D/g, "");
      if (digits.length !== 6) {
        errBox.textContent = "Saisissez le code 2FA à 6 chiffres.";
        errBox.hidden = false;
        codeInput.focus();
        return;
      }
      close(digits);
    });
    if (inline && gateScreen && gateCard instanceof HTMLElement) {
      gateCard.hidden = true;
      gateScreen.append(modal);
    } else {
      backdrop.append(modal);
      app?.append(backdrop);
    }
    codeInput.focus();
  });
}

/**
 * Runs an unlock command and, when this computer has never been shown the account's 2FA code,
 * asks for it and runs the command again with it.
 * @param {Record<string, unknown>} command
 * @param {{ knownNewDevice?: boolean }} [options] skip the first attempt when the refusal is known
 */
async function unlockApi(command, options = {}) {
  if (!options.knownNewDevice) {
    try {
      return await api(command);
    } catch (err) {
      if (errorMessage(err) !== NEW_DEVICE_NEEDS_TOTP) throw err;
    }
  }
  let problem = "";
  for (;;) {
    const code = await askNewDeviceCode(problem);
    if (!code) throw new Error("Ouverture annulée : le code 2FA est demandé une fois sur chaque nouvel appareil.");
    try {
      return await api({ ...command, totp_code: code });
    } catch (err) {
      const msg = errorMessage(err);
      if (!msg.startsWith("Code 2FA incorrect")) {
        restoreGateAfterCode();
        throw err;
      }
      problem = msg;
    }
  }
}

const CATEGORIES = [
  { id: "login", label: "Connexion", plural: "Connexions", icon: ICONS.lock, tone: "cat-teal", primary: true },
  { id: "securenote", label: "Note sécurisée", plural: "Notes sécurisées", icon: ICONS.note, tone: "cat-amber", primary: true },
  { id: "card", label: "Carte de crédit", plural: "Cartes de crédit", icon: ICONS.card, tone: "cat-blue", primary: true },
  { id: "identity", label: "Identité", plural: "Identités", icon: ICONS.identity, tone: "cat-green", primary: true },
  { id: "api", label: "Identifiants de l'API", plural: "Identifiants de l'API", icon: ICONS.code, tone: "cat-cyan", primary: true },
  { id: "ssh", label: "Clé SSH", plural: "Clés SSH", icon: ICONS.terminal, tone: "cat-slate", primary: true },
  { id: "server", label: "Serveur", plural: "Serveurs", icon: ICONS.server, tone: "cat-indigo", primary: false },
  { id: "database", label: "Base de données", plural: "Bases de données", icon: ICONS.database, tone: "cat-purple", primary: false },
  { id: "wifi", label: "Routeur Wi-Fi", plural: "Routeurs Wi-Fi", icon: ICONS.wifi, tone: "cat-sky", primary: false },
  { id: "bank", label: "Compte bancaire", plural: "Comptes bancaires", icon: ICONS.bank, tone: "cat-emerald", primary: false },
  { id: "license", label: "Licence logicielle", plural: "Licences logicielles", icon: ICONS.license, tone: "cat-rose", primary: false },
];

const FIELD_TYPES = [
  { kind: "text", label: "Texte", defaultName: "Champ texte", placeholder: "Saisir une valeur" },
  // Stored as "password" so that every app version, the mobile app and the extension mask them.
  { kind: "password", label: "Clé API ou jeton", defaultName: "Clé API ou jeton", placeholder: "Collez la clé ou le jeton" },
  { kind: "url", label: "URL", defaultName: "Site web", placeholder: "https://exemple.fr" },
  { kind: "email", label: "E-mail", defaultName: "E-mail", placeholder: "nom@exemple.fr" },
  { kind: "date", label: "Date", defaultName: "Date", placeholder: "JJ / MM / AAAA" },
  { kind: "totp", label: "Mot de passe à usage unique", defaultName: "Code 2FA (TOTP)", placeholder: "otpauth://totp/…" },
  { kind: "recovery_codes", label: "Codes de secours (2FA)", defaultName: "Codes de secours 2FA", placeholder: "Collez vos codes de secours (un par ligne)…" },
  { kind: "password", label: "Mot de passe", defaultName: "Mot de passe", placeholder: "Secret masqué" },
  { kind: "phone", label: "Téléphone", defaultName: "Téléphone", placeholder: "+33 6 00 00 00 00" },
  { kind: "security", label: "Questions de sécurité", defaultName: "Question de sécurité", placeholder: "Réponse secrète" },
];

/**
 * @param {any} raw
 * @returns {Array<{ code: string, used: boolean }>}
 */
function parseDesktopRecoveryCodes(raw) {
  if (Array.isArray(raw)) {
    const seen = new Set();
    /** @type {Array<{ code: string, used: boolean }>} */
    const out = [];
    for (const entry of raw) {
      const code = typeof entry === "string" ? entry.trim() : String(entry?.code || "").trim();
      if (!code || seen.has(code)) continue;
      seen.add(code);
      out.push({ code, used: Boolean(typeof entry === "object" && entry?.used) });
    }
    return out;
  }
  const text = String(raw || "").trim();
  if (!text) return [];
  if (text.startsWith("[")) {
    try {
      const parsed = JSON.parse(text);
      if (Array.isArray(parsed)) return parseDesktopRecoveryCodes(parsed);
    } catch {
      /* Fallback to plain text */
    }
  }
  const tokens = [];
  for (const line of text.split(/[\r\n,;\t]+/)) {
    const cleaned = line.trim().replace(/^[\d.)\-•*\s]+(?=[A-Za-z0-9]{4,})/, "").trim();
    if (!cleaned) continue;
    if (/^[A-Za-z0-9]{3,6}(?:[\s-][A-Za-z0-9]{3,6}){1,3}$/.test(cleaned)) {
      tokens.push(cleaned);
    } else {
      for (const part of cleaned.split(/\s+/)) {
        if (part.length >= 4 && part.length <= 64) tokens.push(part);
      }
    }
  }
  return parseDesktopRecoveryCodes(tokens);
}

/** @param {string} kind */
function categoryMeta(kind) {
  return CATEGORIES.find((c) => c.id === kind) || CATEGORIES[0];
}

/** @param {string} kind @param {"sm" | "md" | "lg"} [size] */
function makeCategoryBadge(kind, size = "md") {
  const meta = categoryMeta(kind);
  const cls =
    size === "lg"
      ? `cat-badge cat-badge-lg ${meta.tone}`
      : size === "sm"
        ? `cat-badge cat-badge-sm ${meta.tone}`
        : `cat-badge ${meta.tone}`;
  const badge = el("span", "", cls);
  badge.append(icon(meta.icon, size === "lg" ? 21 : size === "sm" ? 13 : 17));
  return badge;
}

/**
 * @param {string} kind
 * @returns {Array<{ name: string, value: string, kind: string, section: string, placeholder?: string }>}
 */
function defaultFieldsForKind(kind) {
  switch (kind) {
    case "card":
      return [
        { name: "Nom du titulaire de la carte", value: "", kind: "text", section: "" },
        { name: "Type", value: "", kind: "text", section: "", placeholder: "Visa, Mastercard, Amex…" },
        { name: "Numéro", value: "", kind: "text", section: "", placeholder: "0000 0000 0000 0000" },
        { name: "N° de vérification", value: "", kind: "password", section: "", placeholder: "CVV" },
        { name: "Date d'expiration", value: "", kind: "text", section: "", placeholder: "MM / AAAA" },
        { name: "Valide à partir de", value: "", kind: "text", section: "", placeholder: "MM / AAAA" },
        { name: "Banque émettrice", value: "", kind: "text", section: "Coordonnées" },
        { name: "Téléphone (local)", value: "", kind: "phone", section: "Coordonnées" },
        { name: "Code PIN", value: "", kind: "password", section: "Détails complémentaires" },
        { name: "Plafond de crédit", value: "", kind: "text", section: "Détails complémentaires" },
      ];
    case "identity":
      return [
        { name: "Identifiant / Pseudo", value: "", kind: "text", section: "" },
        { name: "Mot de passe habituel", value: "", kind: "password", section: "" },
        { name: "Prénom", value: "", kind: "text", section: "" },
        { name: "Nom", value: "", kind: "text", section: "" },
        { name: "E-mail", value: "", kind: "email", section: "Coordonnées" },
        { name: "Téléphone", value: "", kind: "phone", section: "Coordonnées" },
        { name: "Adresse", value: "", kind: "text", section: "Coordonnées" },
        { name: "Date de naissance", value: "", kind: "date", section: "Identification" },
        { name: "Organisation", value: "", kind: "text", section: "Identification" },
      ];
    case "api":
      return [
        { name: "Identifiant / Client ID", value: "", kind: "text", section: "" },
        { name: "Clé secrète", value: "", kind: "password", section: "" },
        { name: "Jeton / Token", value: "", kind: "password", section: "" },
        { name: "Endpoint / URL", value: "", kind: "url", section: "" },
        { name: "Type", value: "", kind: "text", section: "", placeholder: "Clé API, OAuth, Bearer…" },
      ];
    case "ssh":
      return [
        { name: "Clé publique", value: "", kind: "text", section: "", placeholder: "ssh-ed25519 AAAA…" },
        { name: "Clé privée", value: "", kind: "password", section: "" },
        { name: "Phrase secrète", value: "", kind: "password", section: "" },
        { name: "Empreinte", value: "", kind: "text", section: "", placeholder: "SHA256:…" },
      ];
    case "server":
      return [
        { name: "Hôte / IP", value: "", kind: "url", section: "" },
        { name: "Port", value: "22", kind: "text", section: "" },
        { name: "Utilisateur", value: "", kind: "text", section: "" },
        { name: "Mot de passe", value: "", kind: "password", section: "" },
        { name: "Console d'administration", value: "", kind: "url", section: "Administration" },
      ];
    case "database":
      return [
        { name: "Type", value: "", kind: "text", section: "", placeholder: "PostgreSQL, MySQL, SQLite…" },
        { name: "Serveur", value: "", kind: "text", section: "" },
        { name: "Port", value: "5432", kind: "text", section: "" },
        { name: "Base de données", value: "", kind: "text", section: "" },
        { name: "Utilisateur", value: "", kind: "text", section: "" },
        { name: "Mot de passe", value: "", kind: "password", section: "" },
      ];
    case "wifi":
      return [
        { name: "Nom du réseau (SSID)", value: "", kind: "text", section: "" },
        { name: "Mot de passe Wi-Fi", value: "", kind: "password", section: "" },
        { name: "Sécurité", value: "WPA3", kind: "text", section: "" },
        { name: "Adresse IP du routeur", value: "192.168.1.1", kind: "url", section: "Administration" },
        { name: "Mot de passe admin", value: "", kind: "password", section: "Administration" },
      ];
    case "bank":
      return [
        { name: "Nom de la banque", value: "", kind: "text", section: "" },
        { name: "Titulaire du compte", value: "", kind: "text", section: "" },
        { name: "IBAN", value: "", kind: "text", section: "" },
        { name: "BIC / SWIFT", value: "", kind: "text", section: "" },
        { name: "Code PIN", value: "", kind: "password", section: "Sécurité" },
      ];
    case "license":
      return [
        { name: "Clé de licence", value: "", kind: "password", section: "" },
        { name: "Version", value: "", kind: "text", section: "" },
        { name: "Titulaire", value: "", kind: "text", section: "" },
        { name: "E-mail enregistré", value: "", kind: "email", section: "" },
        { name: "Site éditeur", value: "", kind: "url", section: "" },
      ];
    default:
      return [];
  }
}

/** @param {any} settings */
function applyVisualSettings(settings) {
  if (!settings) return;
  currentSettings = settings;
  const root = document.documentElement;
  if (settings.theme === "light" || settings.theme === "dark") {
    root.dataset.theme = settings.theme;
  } else {
    delete root.dataset.theme;
  }
  root.dataset.density = settings.density === "compact" ? "compact" : "comfortable";
  const zoom = Math.max(80, Math.min(130, Number(settings.ui_zoom) || 100));
  root.style.setProperty("--ui-zoom", String(zoom / 100));
}

/** @param {string} text */
function showToast(text) {
  const existing = document.querySelector(".toast");
  if (existing) existing.remove();
  if (toastTimer) window.clearTimeout(toastTimer);
  const node = el("div", text, "toast");
  document.body.append(node);
  toastTimer = window.setTimeout(() => node.remove(), 2600);
}

/** @param {string} label */
function copiedToast(label) {
  const clearEnabled = currentSettings?.clipboard_clear_enabled !== false;
  const seconds = Number(currentSettings?.clipboard_clear_seconds ?? 90);
  if (clearEnabled && seconds > 0) {
    showToast(`${label} copié · effacé dans ${seconds} s.`);
  } else {
    showToast(`${label} copié.`);
  }
}

/** @param {string} raw */
function maskCardNumber(raw) {
  const digits = (raw || "").replace(/\s+/g, "");
  if (digits.length <= 4) return "••••";
  return `•••• •••• •••• ${digits.slice(-4)}`;
}

/** @param {number | null | undefined} deletedAtMs */
function daysRemainingInTrash(deletedAtMs) {
  if (!deletedAtMs) return 30;
  const elapsedDays = Math.floor((Date.now() - deletedAtMs) / 86_400_000);
  return Math.max(1, 30 - Math.max(0, elapsedDays));
}

const SECURITY_PRESETS = [
  {
    id: "convenience",
    label: "Pratique",
    description: "Touch ID ou mot de passe Mac toujours actif, sans verrouillage automatique.",
    values: {
      unlock_with_touch_id: true,
      unlock_with_mac_password: true,
      unlock_with_device: "always",
      require_master_password_days: 0,
      lock_on_sleep_or_screen_lock: false,
      auto_lock_minutes: 0,
    },
  },
  {
    id: "balanced",
    label: "Équilibré",
    description: "Touch ID actif, verrouillage en veille et après 10 min, mot de passe toutes les 2 semaines.",
    values: {
      unlock_with_touch_id: true,
      unlock_with_mac_password: true,
      unlock_with_device: "always",
      require_master_password_days: 14,
      lock_on_sleep_or_screen_lock: true,
      auto_lock_minutes: 10,
    },
  },
  {
    id: "strict",
    label: "Sécurité maximale",
    description: "Touch ID après saisie initiale, verrouillage en veille et après 5 min, mot de passe chaque jour.",
    values: {
      unlock_with_touch_id: true,
      unlock_with_mac_password: false,
      unlock_with_device: "after_master",
      require_master_password_days: 1,
      lock_on_sleep_or_screen_lock: true,
      auto_lock_minutes: 5,
    },
  },
];

/** @param {any} settings */
function detectSecurityPreset(settings) {
  for (const preset of SECURITY_PRESETS) {
    const v = preset.values;
    if (
      Boolean(settings.unlock_with_touch_id) === v.unlock_with_touch_id &&
      Boolean(settings.unlock_with_mac_password) === v.unlock_with_mac_password &&
      (settings.unlock_with_device || "always") === v.unlock_with_device &&
      Number(settings.require_master_password_days || 0) === v.require_master_password_days &&
      Boolean(settings.lock_on_sleep_or_screen_lock) === v.lock_on_sleep_or_screen_lock &&
      Number(settings.auto_lock_minutes || 0) === v.auto_lock_minutes
    ) {
      return preset.label;
    }
  }
  return "Personnalisé";
}

/** @param {string} label @param {string} text */
async function openLargeType(label, text) {
  if (!text) return;
  largeTypeState = { label, text };
  try {
    await api({ cmd: "set_large_type_active", active: true });
  } catch {
    // Non-fatal if caffeinate unavailable
  }
  drawLargeTypeOverlay();
}

async function closeLargeType() {
  if (!largeTypeState) return;
  largeTypeState = null;
  document.querySelector(".large-type-backdrop")?.remove();
  try {
    await api({ cmd: "set_large_type_active", active: false });
  } catch {
    // Ignore
  }
}

/**
 * Dismiss a modal on backdrop click ONLY when both pointerdown/mousedown AND click
 * started directly on the backdrop itself (never when dragging a text selection
 * out of an input inside the modal and releasing over the backdrop).
 * @param {HTMLElement} backdrop
 * @param {() => void} onDismiss
 */
function wireBackdropDismiss(backdrop, onDismiss) {
  let startedOnBackdrop = false;
  backdrop.addEventListener("pointerdown", (event) => {
    startedOnBackdrop = event.target === backdrop;
  });
  backdrop.addEventListener("mousedown", (event) => {
    startedOnBackdrop = event.target === backdrop;
  });
  backdrop.addEventListener("click", (event) => {
    const shouldClose = startedOnBackdrop && event.target === backdrop;
    startedOnBackdrop = false;
    if (shouldClose) onDismiss();
  });
}

function drawLargeTypeOverlay() {
  document.querySelector(".large-type-backdrop")?.remove();
  if (!largeTypeState) return;
  const backdrop = el("div", "", "large-type-backdrop");
  wireBackdropDismiss(backdrop, () => {
    closeLargeType().catch(() => {});
  });
  const card = el("div", "", "large-type-card");
  const head = el("div", "", "large-type-head");
  head.append(el("h3", largeTypeState.label));
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.style.color = "#f8fafc";
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", () => closeLargeType().catch(() => {}));
  head.append(closeBtn);

  const chars = el("div", "", "large-type-chars");
  [...largeTypeState.text].forEach((ch, idx) => {
    const cell = el("div", "", "lt-cell");
    const cls = /[0-9]/.test(ch)
      ? "lt-char lt-digit"
      : /[a-zA-Z]/.test(ch)
        ? "lt-char lt-letter"
        : "lt-char lt-symbol";
    cell.append(el("span", ch === " " ? "␣" : ch, cls), el("span", String(idx + 1), "lt-idx"));
    chars.append(cell);
  });

  const legend = el(
    "p",
    currentSettings?.keep_awake_large_type
      ? "Lettres en blanc · chiffres en bleu · symboles en ambre · Mac maintenu actif."
      : "Lettres en blanc · chiffres en bleu · symboles en ambre · Échap pour fermer.",
    "sec-note",
  );
  legend.style.textAlign = "center";
  legend.style.color = "rgba(248, 250, 252, 0.58)";

  card.append(head, chars, legend);
  backdrop.append(card);
  document.body.append(backdrop);
}

/** @param {unknown} error */
function errorMessage(error) {
  return error instanceof Error ? error.message : String(error);
}

/** @param {string} title */
function initials(title) {
  const clean = (title || "?").trim();
  const words = clean.split(/\s+/).filter(Boolean);
  if (words.length >= 2) return (words[0][0] + words[1][0]).toUpperCase();
  return clean.slice(0, 2).toUpperCase();
}

/** @param {string} code */
function formatTotp(code) {
  const clean = String(code || "").replace(/\s+/g, "");
  if (clean.length === 6) return `${clean.slice(0, 3)} • ${clean.slice(3)}`;
  if (clean.length === 8) return `${clean.slice(0, 4)} • ${clean.slice(4)}`;
  return clean;
}

/** @type {Array<{ domains: string[], service: string, setupUrl: string }>} */
const PASSKEY_DIRECTORY = [
  { domains: ["microsoft.com", "live.com", "outlook.com", "office.com", "xbox.com"], service: "Microsoft", setupUrl: "https://account.microsoft.com/security" },
  { domains: ["google.com", "gmail.com", "youtube.com"], service: "Google", setupUrl: "https://myaccount.google.com/signinoptions/passkeys" },
  { domains: ["apple.com", "icloud.com"], service: "Apple", setupUrl: "https://account.apple.com/" },
  { domains: ["github.com"], service: "GitHub", setupUrl: "https://github.com/settings/security" },
  { domains: ["cloudflare.com"], service: "Cloudflare", setupUrl: "https://dash.cloudflare.com/profile/authentication" },
  { domains: ["amazon.com", "amazon.fr", "amazon.co.uk", "amazon.de"], service: "Amazon", setupUrl: "https://www.amazon.fr/a/settings/approval" },
  { domains: ["paypal.com"], service: "PayPal", setupUrl: "https://www.paypal.com/myaccount/security/" },
  { domains: ["stripe.com"], service: "Stripe", setupUrl: "https://dashboard.stripe.com/settings/user" },
  { domains: ["linkedin.com"], service: "LinkedIn", setupUrl: "https://www.linkedin.com/mypreferences/d/categories/sign-in-and-security" },
  { domains: ["discord.com"], service: "Discord", setupUrl: "https://discord.com/channels/@me" },
  { domains: ["x.com", "twitter.com"], service: "X", setupUrl: "https://x.com/settings/security" },
  { domains: ["dropbox.com"], service: "Dropbox", setupUrl: "https://www.dropbox.com/account/security" },
  { domains: ["adobe.com"], service: "Adobe", setupUrl: "https://account.adobe.com/security" },
  { domains: ["shopify.com"], service: "Shopify", setupUrl: "https://accounts.shopify.com/security" },
  { domains: ["notion.so", "notion.site"], service: "Notion", setupUrl: "https://www.notion.so/" },
  { domains: ["slack.com"], service: "Slack", setupUrl: "https://slack.com/account/settings" },
  { domains: ["atlassian.com", "jira.com", "bitbucket.org"], service: "Atlassian", setupUrl: "https://id.atlassian.com/manage-profile/security" },
  { domains: ["proton.me", "protonmail.com"], service: "Proton", setupUrl: "https://account.proton.me/u/0/mail/account-password" },
  { domains: ["uber.com"], service: "Uber", setupUrl: "https://myprivacy.uber.com/privacy/exploreyourdata" },
  { domains: ["booking.com"], service: "Booking.com", setupUrl: "https://account.booking.com/mysettings/security" },
  { domains: ["airbnb.com", "airbnb.fr"], service: "Airbnb", setupUrl: "https://www.airbnb.fr/account-settings/login-and-security" },
  { domains: ["binance.com"], service: "Binance", setupUrl: "https://www.binance.com/en/my/security" },
  { domains: ["coinbase.com"], service: "Coinbase", setupUrl: "https://www.coinbase.com/settings/security_settings" },
  { domains: ["tiktok.com"], service: "TikTok", setupUrl: "https://www.tiktok.com/setting" },
  { domains: ["ebay.com", "ebay.fr"], service: "eBay", setupUrl: "https://accountsettings.ebay.fr/uas" },
  { domains: ["kayak.com", "kayak.fr"], service: "KAYAK", setupUrl: "https://www.kayak.fr/profile" },
  { domains: ["playstation.com", "sony.com"], service: "PlayStation", setupUrl: "https://www.playstation.com/acct/management" },
  { domains: ["nintendo.com", "nintendo.fr"], service: "Nintendo", setupUrl: "https://accounts.nintendo.com/security" },
  { domains: ["whatsapp.com"], service: "WhatsApp", setupUrl: "https://www.whatsapp.com/" },
  { domains: ["ovh.com", "ovhcloud.com"], service: "OVHcloud", setupUrl: "https://www.ovh.com/manager/" },
];

const DISMISSED_PASSKEYS_KEY = "lv_dismissed_passkeys";

/** @returns {Set<string>} */
function readDismissedPasskeys() {
  try {
    const raw = window.localStorage.getItem(DISMISSED_PASSKEYS_KEY);
    const parsed = raw ? JSON.parse(raw) : [];
    return new Set(Array.isArray(parsed) ? parsed.map(String) : []);
  } catch {
    return new Set();
  }
}

/** @param {string} itemId */
function dismissPasskeyForItem(itemId) {
  try {
    const set = readDismissedPasskeys();
    set.add(String(itemId));
    window.localStorage.setItem(DISMISSED_PASSKEYS_KEY, JSON.stringify([...set]));
  } catch {
    /* ignore storage errors */
  }
}

/** @param {number | null | undefined} createdAtUnix */
function formatPasskeyCreatedLabel(createdAtUnix) {
  const ts = Number(createdAtUnix || 0);
  if (!Number.isFinite(ts) || ts <= 0) {
    return "Clé d'accès enregistrée";
  }
  const ms = ts > 100_000_000_000 ? ts : ts * 1000;
  try {
    const formatted = new Intl.DateTimeFormat("fr-FR", {
      day: "numeric",
      month: "long",
      year: "numeric",
    }).format(new Date(ms));
    return `créé le ${formatted}`;
  } catch {
    return "Clé d'accès enregistrée";
  }
}

/** @param {number} [size] */
function createPasskeyGlyphSvg(size = 20) {
  const svgNS = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(svgNS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("fill", "currentColor");
  svg.setAttribute("aria-hidden", "true");

  const head = document.createElementNS(svgNS, "circle");
  head.setAttribute("cx", "9");
  head.setAttribute("cy", "7.5");
  head.setAttribute("r", "3.6");

  const body = document.createElementNS(svgNS, "path");
  body.setAttribute(
    "d",
    "M2.75 18.8c0-3.25 2.75-5.55 6.25-5.55 1.55 0 2.95.44 4.02 1.2a4.6 4.6 0 0 0-1.15 4.35H2.75Z",
  );

  const key = document.createElementNS(svgNS, "path");
  key.setAttribute(
    "d",
    "M17.2 11.4a3.3 3.3 0 1 0 2.02 5.9l1.03 1.03a.85.85 0 0 0 1.2 0l.75-.75a.85.85 0 0 0 0-1.2l-.38-.38.35-.35a.85.85 0 0 0 0-1.2l-.72-.72a3.3 3.3 0 0 0-4.25-2.33Zm.1 4.4a1.2 1.2 0 1 1 0-2.4 1.2 1.2 0 0 1 0 2.4Z",
  );

  svg.append(head, body, key);
  return svg;
}

/** @param {any} item */
function findPasskeyRecommendation(item) {
  if (!item || item.kind !== "login" || item.deleted || item.archived || item.autofill_only) {
    return null;
  }
  if (Array.isArray(item.passkeys) && item.passkeys.length > 0) return null;
  if (readDismissedPasskeys().has(String(item.id))) return null;
  const tags = Array.isArray(item.tags) ? item.tags : [];
  const fields = Array.isArray(item.custom_fields) ? item.custom_fields : [];
  const hasPasskey =
    tags.some((/** @type {string} */ t) => /passkey|cl[eé]\s*d['’]acc[eè]s/i.test(t)) ||
    fields.some((/** @type {any} */ f) => /passkey|cl[eé]\s*d['’]acc[eè]s/i.test(`${f?.name || ""} ${f?.kind || ""}`));
  if (hasPasskey) return null;

  const hosts = [];
  for (const rawUrl of Array.isArray(item.urls) ? item.urls : []) {
    try {
      const normalized = /^https?:\/\//i.test(rawUrl) ? rawUrl : `https://${rawUrl}`;
      hosts.push(new URL(normalized).hostname.toLowerCase().replace(/^www\./, ""));
    } catch {
      /* ignore invalid url */
    }
  }
  const titleLower = String(item.title || "").trim().toLowerCase();
  for (const entry of PASSKEY_DIRECTORY) {
    const domainMatch = hosts.some((host) =>
      entry.domains.some((d) => host === d || host.endsWith(`.${d}`)),
    );
    const titleMatch =
      !hosts.length && titleLower === entry.service.toLowerCase();
    if (domainMatch || titleMatch) {
      return entry;
    }
  }
  return null;
}

/**
 * @param {string} password
 * @returns {{ label: string, tone: "weak" | "medium" | "good" | "strong", ratio: number } | null}
 */
function evaluatePasswordStrength(password) {
  const value = String(password || "");
  if (!value) return null;
  let score = 0;
  if (value.length >= 8) score += 1;
  if (value.length >= 12) score += 1;
  if (value.length >= 16) score += 1;
  if (/[a-z]/.test(value) && /[A-Z]/.test(value)) score += 1;
  if (/\d/.test(value)) score += 1;
  if (/[^a-zA-Z0-9]/.test(value)) score += 1;
  if (score >= 5) return { label: "Fort", tone: "strong", ratio: 1 };
  if (score >= 4) return { label: "Bon", tone: "good", ratio: 0.78 };
  if (score >= 3) return { label: "Moyen", tone: "medium", ratio: 0.52 };
  return { label: "Faible", tone: "weak", ratio: 0.25 };
}

/** @param {string} raw */
function isValidLocalEmail(raw) {
  const clean = String(raw || "").trim();
  return /^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/.test(clean);
}

/** @param {string} password */
function isSolidMasterPassword(password) {
  const value = String(password || "");
  if (value.length < 12) return false;
  const strength = evaluatePasswordStrength(value);
  return Boolean(strength && (strength.tone === "good" || strength.tone === "strong"));
}

/**
 * Creates a password input wrapped with a native eye show/hide toggle button.
 * @param {{ placeholder: string, autocomplete: string, ariaLabel: string }} opts
 */
function createPasswordInputWithEye({ placeholder, autocomplete, ariaLabel }) {
  const box = el("div", "", "password-box");
  const input = document.createElement("input");
  input.type = "password";
  input.className = "input";
  input.autocomplete = /** @type {AutoFill} */ (autocomplete);
  input.placeholder = placeholder;
  input.setAttribute("aria-label", ariaLabel);

  const eyeBtn = el("button", "", "password-eye");
  eyeBtn.type = "button";
  eyeBtn.setAttribute("aria-label", "Afficher ou masquer le mot de passe");
  eyeBtn.append(icon(ICONS.eye, 16));
  eyeBtn.addEventListener("click", () => {
    const visible = input.type === "text";
    input.type = visible ? "password" : "text";
    eyeBtn.replaceChildren(icon(visible ? ICONS.eye : ICONS.eyeOff, 16));
    input.focus();
  });

  box.append(input, eyeBtn);
  return { box, input, eyeBtn };
}

/**
 * Live master password strength bar + criteria chips.
 */
/**
 * @param {any} [status]
 * @returns {{ supported: boolean, longLabel: string, shortLabel: string }}
 */
function getBiometricUi(status = currentStatus) {
  const supported = status?.biometric_supported !== undefined ? Boolean(status.biometric_supported) : true;
  const longLabel = String(status?.biometric_label || "Touch ID sur ce Mac");
  const shortLabel = String(status?.biometric_short_label || "Touch ID");
  return { supported, longLabel, shortLabel };
}

/**
 * @param {{ showMatch?: boolean }} [opts]
 */
function createMasterPasswordStrengthBlock(opts = {}) {
  const showMatch = Boolean(opts.showMatch);
  const wrap = el("div", "", "pwd-meter-wrap");
  const topRow = el("div", "", "pwd-meter-top");
  const track = el("div", "", "pwd-meter-track");
  const bar = el("div", "", "pwd-meter-bar");
  track.append(bar);
  const labelEl = el("span", "Saisissez un mot de passe solide", "pwd-meter-label");
  topRow.append(track, labelEl);

  const criteriaRow = el("div", "", "pwd-criteria-row");
  const critLen = el("span", "12+ caractères", "pwd-crit");
  const critCase = el("span", "Maj. & min.", "pwd-crit");
  const critNum = el("span", "Chiffre", "pwd-crit");
  const critSym = el("span", "Symbole", "pwd-crit");
  criteriaRow.append(critLen, critCase, critNum, critSym);
  /** @type {HTMLElement | null} */
  let critMatch = null;
  if (showMatch) {
    critMatch = el("span", "Identique", "pwd-crit");
    criteriaRow.append(critMatch);
  }

  wrap.append(topRow, criteriaRow);

  /**
   * @param {string} pw
   * @param {string} [confirmPw]
   */
  function update(pw, confirmPw = "") {
    const value = String(pw || "");
    const confirmValue = String(confirmPw || "");
    const strength = evaluatePasswordStrength(value);
    critLen.classList.toggle("is-met", value.length >= 12);
    critCase.classList.toggle("is-met", /[a-z]/.test(value) && /[A-Z]/.test(value));
    critNum.classList.toggle("is-met", /\d/.test(value));
    critSym.classList.toggle("is-met", /[^a-zA-Z0-9]/.test(value));
    if (critMatch) {
      const matches = value.length > 0 && value === confirmValue;
      critMatch.classList.toggle("is-met", matches);
      critMatch.textContent = matches ? "Identique ✓" : "Identique";
    }

    bar.className = "pwd-meter-bar";
    labelEl.className = "pwd-meter-label";
    if (!strength) {
      bar.style.width = "0%";
      labelEl.textContent = "12 caractères min. recommandés";
      return;
    }
    bar.style.width = `${Math.round(strength.ratio * 100)}%`;
    bar.classList.add(`tone-${strength.tone}`);
    labelEl.classList.add(`tone-${strength.tone}`);
    labelEl.textContent = isSolidMasterPassword(value)
      ? `${strength.label} ✓`
      : `${strength.label} (renforcez-le)`;
  }

  update("", "");
  return { wrap, update };
}

/**
 * @param {number} ratio
 * @param {string} color
 * @param {number} [size]
 */
function makeRingSvg(ratio, color, size = 18) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("viewBox", "0 0 20 20");
  svg.setAttribute("aria-hidden", "true");
  svg.classList.add("lv-ring-svg");

  const radius = 7;
  const circumference = 2 * Math.PI * radius;
  const clamped = Math.max(0, Math.min(1, ratio));

  const track = document.createElementNS(ns, "circle");
  track.setAttribute("cx", "10");
  track.setAttribute("cy", "10");
  track.setAttribute("r", String(radius));
  track.setAttribute("fill", "none");
  track.setAttribute("stroke", "currentColor");
  track.setAttribute("stroke-opacity", "0.16");
  track.setAttribute("stroke-width", "2.6");

  const arc = document.createElementNS(ns, "circle");
  arc.setAttribute("cx", "10");
  arc.setAttribute("cy", "10");
  arc.setAttribute("r", String(radius));
  arc.setAttribute("fill", "none");
  arc.setAttribute("stroke", color);
  arc.setAttribute("stroke-width", "2.6");
  arc.setAttribute("stroke-linecap", "round");
  arc.setAttribute("stroke-dasharray", circumference.toFixed(2));
  arc.setAttribute("stroke-dashoffset", (circumference * (1 - clamped)).toFixed(2));
  arc.setAttribute("transform", "rotate(-90 10 10)");

  svg.append(track, arc);
  return { svg, arc, circumference };
}

/** @param {string} kind */
function kindLabel(kind) {
  return categoryMeta(kind).label;
}

/** @param {any} settings */
function activeCollection(settings) {
  const id = settings?.active_collection_id || "";
  if (!id || !Array.isArray(settings?.collections)) return null;
  return settings.collections.find((/** @type {any} */ col) => col.id === id) || null;
}

/**
 * @param {{ name?: string, color?: string }} account
 * @param {"sm" | "md" | "lg"} [size]
 */
function accountAvatarNode(account, size = "md") {
  const name = (account?.name || "Compte personnel").trim();
  const color = account?.color || "blue";
  const node = el("span", "", `profile-avatar profile-avatar-${size} pav-${color}`);
  if (!name || name === "LocalVault") {
    node.append(icon(ICONS.lock, size === "lg" ? 18 : size === "sm" ? 12 : 14));
  } else {
    node.textContent = initials(name);
  }
  return node;
}

/**
 * @param {any} settings
 * @param {"sm" | "md" | "lg"} [size]
 */
function profileAvatarNode(settings, size = "md") {
  return accountAvatarNode(
    { name: settings?.profile_name || "Compte personnel", color: settings?.profile_color || "blue" },
    size,
  );
}

/** @returns {string} */
function mostCommonUsername() {
  const email = (currentSettings?.profile_email || "").trim();
  if (email) return email;
  /** @type {Map<string, number>} */
  const counts = new Map();
  for (const item of cachedAllItems) {
    const u = (item.username || "").trim();
    if (!u) continue;
    counts.set(u, (counts.get(u) || 0) + 1);
  }
  let best = "";
  let bestCount = 0;
  for (const [u, count] of counts.entries()) {
    if (count > bestCount) {
      best = u;
      bestCount = count;
    }
  }
  return best;
}

/**
 * Safe DOM-based Markdown renderer for secure notes (no raw HTML injection).
 * @param {string} raw
 * @returns {DocumentFragment}
 */
function renderMarkdownSafe(raw) {
  const frag = document.createDocumentFragment();
  const lines = String(raw || "").replace(/\r\n/g, "\n").split("\n");

  /** @param {string} text @param {HTMLElement} parent */
  function appendInline(text, parent) {
    const pattern = /(\*\*[^*]+\*\*|`[^`]+`|\*[^*]+\*|\[([^\]]+)\]\((https?:\/\/[^\s)]+)\))/g;
    let lastIndex = 0;
    let match;
    while ((match = pattern.exec(text)) !== null) {
      if (match.index > lastIndex) {
        parent.append(document.createTextNode(text.slice(lastIndex, match.index)));
      }
      const token = match[0];
      if (token.startsWith("**") && token.endsWith("**")) {
        parent.append(el("strong", token.slice(2, -2)));
      } else if (token.startsWith("`") && token.endsWith("`")) {
        parent.append(el("code", token.slice(1, -1), "md-inline-code"));
      } else if (token.startsWith("*") && token.endsWith("*")) {
        parent.append(el("em", token.slice(1, -1)));
      } else if (match[2] && match[3]) {
        const a = el("a", match[2], "md-link");
        a.href = match[3];
        a.target = "_blank";
        a.rel = "noopener noreferrer";
        parent.append(a);
      } else {
        parent.append(document.createTextNode(token));
      }
      lastIndex = pattern.lastIndex;
    }
    if (lastIndex < text.length) {
      parent.append(document.createTextNode(text.slice(lastIndex)));
    }
  }

  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (line.trim().startsWith("```")) {
      i += 1;
      const codeLines = [];
      while (i < lines.length && !lines[i].trim().startsWith("```")) {
        codeLines.push(lines[i]);
        i += 1;
      }
      if (i < lines.length) i += 1;
      frag.append(el("pre", codeLines.join("\n"), "md-code-block"));
      continue;
    }
    if (/^\s*([-*_])\1{2,}\s*$/.test(line)) {
      frag.append(document.createElement("hr"));
      i += 1;
      continue;
    }
    const headingMatch = line.match(/^(#{1,3})\s+(.+)$/);
    if (headingMatch) {
      const level = headingMatch[1].length;
      const h = el(level === 1 ? "h3" : level === 2 ? "h4" : "h5", "", `md-h${level}`);
      appendInline(headingMatch[2], h);
      frag.append(h);
      i += 1;
      continue;
    }
    if (/^\s*>\s?/.test(line)) {
      const quote = el("blockquote", "", "md-quote");
      const quoteLines = [];
      while (i < lines.length && /^\s*>\s?/.test(lines[i])) {
        quoteLines.push(lines[i].replace(/^\s*>\s?/, ""));
        i += 1;
      }
      appendInline(quoteLines.join(" "), quote);
      frag.append(quote);
      continue;
    }
    if (/^\s*[-*+]\s+/.test(line)) {
      const ul = el("ul", "", "md-list");
      while (i < lines.length && /^\s*[-*+]\s+/.test(lines[i])) {
        const content = lines[i].replace(/^\s*[-*+]\s+/, "");
        const li = document.createElement("li");
        const task = content.match(/^\[([ xX])\]\s*(.*)$/);
        if (task) {
          li.className = "md-task-item";
          const mark = el("span", task[1].toLowerCase() === "x" ? "✓" : "○", "md-task-mark");
          li.append(mark, document.createTextNode(" "));
          appendInline(task[2], li);
        } else {
          appendInline(content, li);
        }
        ul.append(li);
        i += 1;
      }
      frag.append(ul);
      continue;
    }
    if (/^\s*\d+\.\s+/.test(line)) {
      const ol = el("ol", "", "md-list");
      while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
        const content = lines[i].replace(/^\s*\d+\.\s+/, "");
        const li = document.createElement("li");
        appendInline(content, li);
        ol.append(li);
        i += 1;
      }
      frag.append(ol);
      continue;
    }
    if (!line.trim()) {
      i += 1;
      continue;
    }
    const p = el("p", "", "md-p");
    const paraLines = [];
    while (
      i < lines.length &&
      lines[i].trim() &&
      !/^(#{1,3}\s|```|\s*[-*+]\s+|\s*\d+\.\s+|\s*>\s?|\s*([-*_])\1{2,}\s*$)/.test(lines[i])
    ) {
      paraLines.push(lines[i]);
      i += 1;
    }
    paraLines.forEach((pLine, idx) => {
      if (idx > 0) p.append(document.createElement("br"));
      appendInline(pLine, p);
    });
    frag.append(p);
  }
  return frag;
}

function closeTopModals() {
  accountMenuOpen = false;
  profileModalOpen = false;
  accountsModalOpen = false;
  addAccountModalOpen = false;
  unlockAccountId = "";
  copyItemState = null;
  collectionsModalOpen = false;
  collectionDraft = null;
  pairDeviceModalOpen = false;
  settingsOpen = false;
}

/** @param {string} [accountId] */
async function openPairDeviceModal(accountId = "") {
  closeTopModals();
  pairDeviceModalOpen = true;
  pairDeviceAccountId = accountId || currentSettings?.active_account_id || "";
  pairDeviceView = "qr";
  pairDeviceQrData = null;
  pairDeviceLoading = true;
  pairDeviceError = "";
  await draw();
  try {
    const res = await loadPairingQr(pairDeviceAccountId, true);
    if (!res) throw new Error("Appairage annulé.");
    pairDeviceQrData = { svg: res.svg, payload: res.payload };
    pairDeviceLoading = false;
  } catch (error) {
    pairDeviceError = errorMessage(error);
    pairDeviceLoading = false;
  }
  await draw();
}

/** @param {string} [collectionId] */
function openCollectionsModal(collectionId = "") {
  closeTopModals();
  collectionsModalOpen = true;
  const cols = Array.isArray(currentSettings?.collections) ? currentSettings.collections : [];
  const existing = collectionId ? cols.find((/** @type {any} */ c) => c.id === collectionId) : null;
  if (existing) {
    collectionDraft = {
      id: existing.id,
      name: existing.name,
      vault_ids: [...(existing.vault_ids || [])],
      include_new_vaults: Boolean(existing.include_new_vaults),
      isNew: false,
    };
  } else {
    collectionDraft = {
      id: `col-${Date.now().toString(36)}`,
      name: "",
      vault_ids: [],
      include_new_vaults: false,
      isNew: true,
    };
  }
  draw().catch(() => {});
}

/**
 * @param {string} kind
 * @param {any[]} vaults
 * @param {any} [existing]
 */
function openItemEditor(kind, vaults, existing = null) {
  const configuredDefaultVault =
    currentSettings?.default_save_vault &&
    currentSettings.default_save_vault !== "suggest" &&
    vaults.some((v) => v.id === currentSettings.default_save_vault)
      ? currentSettings.default_save_vault
      : "";
  const activeAccId = currentSettings?.active_account_id || "";
  const personalForActive = activeAccId
    ? vaults.find((v) => v.kind === "personal" && v.account_id === activeAccId)
    : vaults.find((v) => v.kind === "personal" && v.account_id === "primary") ||
      vaults.find((v) => v.kind === "personal");
  const defaultVault =
    existing?.vault_id ||
    configuredDefaultVault ||
    personalForActive?.id ||
    vaults.find((v) => v.kind === "personal")?.id ||
    vaults[0]?.id ||
    "";
  const resolvedKind = existing?.kind || kind || "login";
  const existingRawFields = Array.isArray(existing?.custom_fields)
    ? existing.custom_fields
    : null;
  const hasStrictHostMatch = Boolean(
    existingRawFields?.some(
      (/** @type {any} */ f) =>
        f.kind === "strict_host_match" &&
        ["true", "1", "yes", "oui"].includes(String(f.value || "").trim().toLowerCase()),
    ),
  );
  const existingFields = existingRawFields
    ? existingRawFields
        .filter((/** @type {any} */ f) => f.kind !== "strict_host_match")
        .map((/** @type {any} */ f) => ({
          name: f.name || "",
          value: f.value || "",
          kind: f.kind || "text",
          section: f.section || "",
        }))
    : defaultFieldsForKind(resolvedKind);

  const prefilledUsername =
    !existing && resolvedKind === "login" && currentSettings?.prefill_username_opt_in === true
      ? mostCommonUsername()
      : "";

  editorDraft = {
    id: existing?.id || null,
    isEdit: Boolean(existing),
    kind: resolvedKind,
    vault_id: defaultVault,
    title: existing?.title || "",
    username: existing?.username || prefilledUsername,
    password: existing?.password || "",
    strict_host_match: hasStrictHostMatch,
    urls: Array.isArray(existing?.urls) && existing.urls.length ? [...existing.urls] : [""],
    totp_uri: existing?.totp_uri || "",
    notes: existing?.notes || "",
    favorite: Boolean(existing?.favorite),
    tags: Array.isArray(existing?.tags) ? [...existing.tags] : [],
    custom_fields: existingFields,
    extraSections: [],
    titleAutoFilled: false,
    pending_custom_icon: null,
    remove_custom_icon: false,
  };
  itemModalMode = "editor";
  closeTopModals();
  draw().catch(() => {});
}

function openNewItemPicker() {
  pickerQuery = "";
  pickerShowMore = false;
  editorDraft = null;
  itemModalMode = "picker";
  closeTopModals();
  draw().catch(() => {});
}

/** @param {Record<string, unknown>} patch */
async function updateSettings(patch) {
  const next = { ...(currentSettings || {}), ...patch };
  const saved = await api({ cmd: "save_settings", settings: next });
  applyVisualSettings(saved);
  return saved;
}

/** @param {any} status */
function mcpConfigSnippet(status) {
  const bin = status.mcp_path || "/Applications/LocalVault.app/Contents/MacOS/vault-mcp";
  return JSON.stringify(
    {
      mcpServers: {
        localvault: {
          command: bin,
        },
      },
    },
    null,
    2,
  );
}

const MCP_TOOLS = [
  ["list_vaults", "Lister les coffres : nom, type et rôle."],
  ["list_items", "Lister les éléments, sans montrer les mots de passe."],
  ["search_items", "Rechercher par titre, identifiant ou domaine."],
  ["get_item", "Lire un élément, y compris le secret, quand LocalVault est déverrouillé."],
  ["get_totp", "Obtenir le code de double authentification en cours."],
];

async function lockNow() {
  await closeLargeType();
  await api({ cmd: "lock" });
  selectedItem = "";
  activeView = "item";
  itemModalMode = "closed";
  editorDraft = null;
  recoveryModalOpen = false;
  freshRecoveryCode = "";
  presetMenuOpen = false;
  touchConfirmOpen = false;
  closeTopModals();
  pairDeviceQrData = null;
  gateRecoveryMode = false;
  autoTouchAttempted = true;
  pendingAutoTouch = null;
  initialViewApplied = false;
  await draw();
}

/** @type {string | null} */
let lastPendingHostKey = null;

/** @param {string | null | undefined} pendingKey */
function syncPendingHostBanner(pendingKey) {
  const key = typeof pendingKey === "string" && pendingKey ? pendingKey : null;
  if (key === lastPendingHostKey && Boolean(document.querySelector(".pending-host-float")) === Boolean(key)) {
    return;
  }
  lastPendingHostKey = key;
  document.querySelector(".pending-host-float")?.remove();
  if (!key) return;

  const bar = el("div", "", "pending-host-float");
  const text = el("div", "", "pending-host-float-text");
  text.append(
    el("strong", "Extension navigateur ou client local en attente d'autorisation"),
    el("span", `Clé locale : ${key.slice(0, 18)}…`),
  );
  const actions = el("div", "", "actions-row");
  const allowBtn = el("button", "Autoriser", "btn btn-primary btn-sm");
  allowBtn.type = "button";
  allowBtn.addEventListener("click", async () => {
    allowBtn.disabled = true;
    try {
      await api({ cmd: "approve_host", accept: true });
      syncPendingHostBanner(null);
      showToast("Extension navigateur autorisée.");
      await draw();
    } catch (error) {
      allowBtn.disabled = false;
      showToast(errorMessage(error));
    }
  });
  const denyBtn = el("button", "Refuser", "btn btn-danger btn-sm");
  denyBtn.type = "button";
  denyBtn.addEventListener("click", async () => {
    denyBtn.disabled = true;
    try {
      await api({ cmd: "approve_host", accept: false });
      syncPendingHostBanner(null);
      showToast("Demande refusée.");
      await draw();
    } catch (error) {
      denyBtn.disabled = false;
      showToast(errorMessage(error));
    }
  });
  actions.append(allowBtn, denyBtn);
  bar.append(text, actions);
  document.body.append(bar);
}

async function draw() {
  if (!app) return;
  const gen = ++drawGeneration;
  closeVaultContextMenu?.();
  teardownEmbeddedTouchId(true);
  closeSearchPopover();
  const status = await api({ cmd: "status" });
  if (gen !== drawGeneration) return;
  currentStatus = status;
  if (welcomeTourCleanup) {
    welcomeTourCleanup();
    welcomeTourCleanup = null;
  }
  applyVisualSettings(status.settings);
  syncPendingHostBanner(status.pending_host);
  if (!status.unlocked) {
    otpauthLinkState = null;
    if (totpTimer) window.clearInterval(totpTimer);
    syncImportDownloadsWatcher(false);
    secretRowUpdaters = [];
    dismissKeptDialogs();
    app.replaceChildren();
    drawGate(status);
    syncUpdateIndicators();
    return;
  }
  const unlockedIds = Array.isArray(status.accounts)
    ? status.accounts
        .filter((/** @type {any} */ account) => account.unlocked)
        .map((/** @type {any} */ account) => String(account.id))
        .sort()
        .join(",")
    : "";
  const scope = `${status.settings?.active_account_id || ""}|${status.settings?.active_collection_id || ""}|${unlockedIds}`;
  if (selectionScope !== null && selectionScope !== scope) {
    // Another account is shown: never leave the previous account's item or vault on screen.
    selectedItem = "";
    selectedVault = "";
    selectedTag = "";
    if (navSection === "vault" || navSection === "tag") navSection = "all";
    activeView = "item";
  }
  selectionScope = scope;
  const activeAccount = Array.isArray(status.accounts)
    ? status.accounts.find(
        (/** @type {any} */ account) =>
          account.unlocked && account.id === (status.settings?.active_account_id || "primary"),
      )
    : null;
  if (activeAccount && !activeAccount.has_totp_guard) {
    dismissKeptDialogs();
    app.replaceChildren();
    drawTotpRequiredGate(activeAccount);
    syncUpdateIndicators();
    return;
  }
  await drawShell(status, gen);
  applyPendingPostUpdateScroll();
  syncUpdateIndicators();
  syncImportDownloadsWatcher(true);
}

/**
 * Every account needs its two-factor code before its vaults open: shown right after unlocking an
 * account that has none yet.
 * @param {any} account
 */
function drawTotpRequiredGate(account) {
  const screen = el("section", "", "gate-screen");
  const card = el("div", "", "gate-card gate-card-wide");
  const head = el("div", "", "gate-head");
  const emblem = el("div", "", "gate-emblem");
  emblem.append(icon(ICONS.lock, 26));
  head.append(
    emblem,
    el("h1", "Activez la double authentification", "gate-title"),
    el(
      "p",
      `Chaque compte LocalVault est protégé par un code à 6 chiffres venu d'une autre application. Il est demandé pour ajouter un appareil, gérer les coffres partagés et ouvrir « ${account.name || "ce compte"} » sur un nouvel appareil.`,
      "gate-subtitle",
    ),
  );
  const already = el(
    "p",
    "Déjà activée sur un autre de vos appareils ? Synchronisez : elle arrive ici toute seule.",
    "sec-note",
  );
  const acts = el("div", "", "actions-row");
  const syncBtn = el("button", "Synchroniser", "btn btn-secondary btn-sm");
  syncBtn.type = "button";
  syncBtn.addEventListener("click", async () => {
    syncBtn.disabled = true;
    try {
      await api({ cmd: "sync_now", account_id: account.id });
      await draw();
    } catch (err) {
      showToast(errorMessage(err));
      syncBtn.disabled = false;
    }
  });
  const lockBtn = el("button", "Verrouiller", "btn btn-ghost btn-sm");
  lockBtn.type = "button";
  lockBtn.addEventListener("click", async () => {
    await api({ cmd: "lock" });
    await draw();
  });
  acts.append(syncBtn, lockBtn);
  const host = el("div", "", "totp-setup-panel");
  card.append(head, already, acts, host);
  screen.append(card);
  app?.append(screen);
  buildAccountTotpForm({
    account,
    replacing: false,
    onDone: async () => {
      showToast(`Double authentification activée pour « ${account.name || "ce compte"} ».`);
      await draw();
    },
  })
    .then((form) => host.append(form))
    .catch((err) => host.append(el("p", errorMessage(err), "gate-error")));
}

/**
 * The form that links the account to an authenticator app: on first use, or to move to another app.
 * @param {{ account: any, replacing: boolean, onDone: () => Promise<void>, onCancel?: () => void }} options
 * @returns {Promise<HTMLFormElement>}
 */
async function buildAccountTotpForm(options) {
  const { account, replacing } = options;
  const setup = await api({ cmd: "setup_account_totp", account_id: account.id });
  const setupForm = /** @type {HTMLFormElement} */ (el("form", "", "totp-setup-form"));
  const qrRow = el("div", "", "totp-setup-qr-row");
  const qrBox = el("div", "", "qr-box totp-qr-box");
  qrBox.innerHTML = String(setup.qr_svg || "");

  const instr = el("div", "", "totp-setup-steps");
  instr.append(
    el(
      "p",
      `1. Scannez ce QR code dans ${replacing ? "votre nouvelle application d'authentification" : "Google Authenticator ou une autre application d'authentification"}, jamais dans LocalVault : ce code protège LocalVault lui-même.`,
      "sec-note",
    ),
    el("p", "2. Conservez votre Kit d'urgence PDF : en cas de perte du téléphone, il permet de reprendre accès.", "sec-note"),
  );
  const secretRow = el("div", "", "totp-secret-row");
  const secretText = el("code", String(setup.secret || ""), "totp-secret-code");
  const copySecretBtn = el("button", "Copier la clé", "btn btn-ghost btn-sm");
  copySecretBtn.type = "button";
  copySecretBtn.addEventListener("click", async () => {
    await api({ cmd: "copy", text: String(setup.secret || "") });
    copiedToast("Clé 2FA");
  });
  secretRow.append(secretText, copySecretBtn);
  instr.append(secretRow);
  qrRow.append(qrBox, instr);

  /** @returns {HTMLInputElement} */
  const codeField = () => {
    const input = document.createElement("input");
    input.className = "input input-mono totp-code-input";
    input.type = "text";
    input.inputMode = "numeric";
    input.autocomplete = "one-time-code";
    input.maxLength = 7;
    input.placeholder = "Code à 6 chiffres (ex. 123456)";
    return input;
  };
  const passCtrl = createPasswordInputWithEye({
    placeholder: "Mot de passe actuel",
    autocomplete: "current-password",
    ariaLabel: "Mot de passe actuel",
  });
  const currentCodeInput = replacing ? codeField() : null;
  const newCodeInput = codeField();

  const fieldsGrid = el("div", "", "account-two-col");
  const pwWrap = el("div", "", "field-group");
  pwWrap.append(el("span", "Mot de passe actuel", "field-label"), passCtrl.box);
  fieldsGrid.append(pwWrap);
  if (currentCodeInput) {
    const currentWrap = el("div", "", "field-group");
    currentWrap.append(el("span", "Code de l'ancienne application", "field-label"), currentCodeInput);
    fieldsGrid.append(currentWrap);
  }
  const codeWrap = el("div", "", "field-group");
  codeWrap.append(
    el("span", replacing ? "Code de la nouvelle application" : "Code de vérification (6 chiffres)", "field-label"),
    newCodeInput,
  );
  fieldsGrid.append(codeWrap);

  const setupErr = el("p", "", "gate-error");
  setupErr.hidden = true;
  const setupActs = el("div", "", "actions-row");
  const confirmBtn = el(
    "button",
    replacing ? "Changer d'application 2FA" : "Confirmer et activer la 2FA",
    "btn btn-primary btn-sm",
  );
  confirmBtn.type = "submit";
  setupActs.append(confirmBtn);
  if (options.onCancel) {
    const onCancel = options.onCancel;
    const cancelBtn = el("button", "Annuler", "btn btn-ghost btn-sm");
    cancelBtn.type = "button";
    cancelBtn.addEventListener("click", () => onCancel());
    setupActs.append(cancelBtn);
  }

  setupForm.addEventListener("submit", async (event) => {
    event.preventDefault();
    setupErr.hidden = true;
    const digits = newCodeInput.value.replace(/\D/g, "");
    const currentDigits = currentCodeInput ? currentCodeInput.value.replace(/\D/g, "") : "";
    if (!passCtrl.input.value) {
      setupErr.textContent = "Saisissez votre mot de passe actuel.";
      setupErr.hidden = false;
      passCtrl.input.focus();
      return;
    }
    if (currentCodeInput && currentDigits.length !== 6) {
      setupErr.textContent = "Saisissez le code à 6 chiffres de l'ancienne application.";
      setupErr.hidden = false;
      currentCodeInput.focus();
      return;
    }
    if (digits.length !== 6) {
      setupErr.textContent = "Saisissez le code à 6 chiffres affiché dans votre application d'authentification.";
      setupErr.hidden = false;
      newCodeInput.focus();
      return;
    }
    confirmBtn.disabled = true;
    try {
      if (!replacing) {
        // Another device may already hold the account's code: fetch it first, never replace it.
        try {
          await api({ cmd: "sync_now", account_id: account.id });
        } catch {
          // Offline: enabling goes on; a code this device already holds is still never replaced.
        }
      }
      await api(
        replacing
          ? {
              cmd: "replace_account_totp",
              account_id: account.id,
              current_password: passCtrl.input.value,
              totp_code: currentDigits,
              secret: String(setup.secret || ""),
              code: digits,
            }
          : {
              cmd: "enable_account_totp",
              account_id: account.id,
              current_password: passCtrl.input.value,
              secret: String(setup.secret || ""),
              code: digits,
            },
      );
      await options.onDone();
    } catch (err) {
      // The code arrived from another device while syncing: the account is protected already.
      if (!replacing && errorMessage(err).includes("changez d'application 2FA")) {
        showToast("La double authentification est déjà active sur un autre de vos appareils : elle est maintenant active ici aussi.");
        await options.onDone();
        return;
      }
      setupErr.textContent = errorMessage(err);
      setupErr.hidden = false;
      confirmBtn.disabled = false;
    }
  });

  setupForm.append(qrRow, fieldsGrid, setupErr, setupActs);
  window.setTimeout(() => passCtrl.input.focus(), 0);
  return setupForm;
}

/** Dialogs kept across redraws answer "cancel" before a full-screen page replaces them. */
function dismissKeptDialogs() {
  for (const dialog of Array.from(app?.querySelectorAll(":scope > [data-keep-on-redraw]") || [])) {
    dialog.dispatchEvent(new Event("lv-dismiss"));
  }
}

/** @param {any} status */
function drawGate(status) {
  const invitationKey = pendingInvitation ? `${pendingInvitation.vault_name}|${pendingInvitation.email}|${pendingInvitation.expires_unix}` : "";
  if (pendingInvitation && !status.exists && gateTabForcedFor !== invitationKey) {
    gateOnboardingTab = "create";
    gateTabForcedFor = invitationKey;
  }
  const screen = el("section", "", "gate-screen");
  const card = document.createElement("form");
  card.className = "gate-card";

  const head = el("div", "", "gate-head");
  const emblem = el("div", "", "gate-emblem");
  emblem.append(icon(ICONS.lock, 26));
  head.append(
    emblem,
    el("h1", "LocalVault", "gate-title"),
    el(
      "p",
      gateRecoveryMode
        ? "Saisissez votre code de récupération pour définir un nouveau mot de passe."
        : pendingInvitation
          ? status.exists
            ? `Déverrouillez LocalVault pour rejoindre « ${pendingInvitation.vault_name} », à l'invitation de ${pendingInvitation.inviter_label}.`
            : `${pendingInvitation.inviter_label} vous invite dans « ${pendingInvitation.vault_name} ». Créez votre compte avec l'adresse ${pendingInvitation.email}, puis votre demande lui sera envoyée.`
        : status.exists
          ? "Votre coffre-fort universel local."
          : gateOnboardingTab === "join"
            ? "Collez le code d'appairage reçu pour rejoindre un compte partagé."
            : "Votre coffre-fort universel local. Choisissez un mot de passe.",
      "gate-subtitle",
    ),
  );
  if (browserUnlockRequest && !browserUnlockRequest.needsVerify && status.exists && !gateRecoveryMode) {
    head.append(el("p", "Votre navigateur attend ce déverrouillage pour ouvrir LocalVault.", "gate-browser-note"));
  }

  const errorBox = el("p", "", "gate-error");
  errorBox.hidden = true;

  // The vault's path, kept off screen: it is chosen in Settings.
  const pathInput = document.createElement("input");
  pathInput.value = status.path || "";

  if (gateRecoveryMode && status.exists && status.has_recovery_code) {
    const codeField = el("div", "", "field");
    codeField.append(el("label", "Code de récupération", "field-label"));
    const codeInput = document.createElement("input");
    codeInput.className = "input input-mono";
    codeInput.placeholder = "LV-XXXX-XXXX-XXXX-…";
    codeField.append(codeInput);

    const newPassField = el("div", "", "field");
    newPassField.append(el("label", "Nouveau mot de passe", "field-label"));
    const newPass = document.createElement("input");
    newPass.type = "password";
    newPass.className = "input";
    newPass.placeholder = "8 caractères minimum";
    newPassField.append(newPass);

    const confirmField = el("div", "", "field");
    confirmField.append(el("label", "Confirmer le nouveau mot de passe", "field-label"));
    const confirmPass = document.createElement("input");
    confirmPass.type = "password";
    confirmPass.className = "input";
    confirmPass.placeholder = "Confirmer";
    confirmField.append(confirmPass);

    const recBioUi = getBiometricUi(status);
    const touchSwitch = createSwitchRow(
      recBioUi.supported ? `Déverrouiller avec ${recBioUi.shortLabel}` : "Déverrouillage biométrique",
      "Met à jour le gestionnaire d'identifiants local avec le nouveau mot de passe.",
      recBioUi.supported && Boolean(status.touch_id),
      { iconPath: ICONS.touch },
    );
    if (!recBioUi.supported) {
      touchSwitch.row.hidden = true;
      touchSwitch.input.checked = false;
    }

    const submit = el("button", "Réinitialiser et ouvrir", "btn btn-primary btn-lg");
    submit.type = "submit";

    const backLink = el("button", "Retour à la connexion classique", "gate-recovery-link");
    backLink.type = "button";
    backLink.addEventListener("click", () => {
      gateRecoveryMode = false;
      draw().catch(() => {});
    });

    let busy = false;
    card.addEventListener("submit", async (event) => {
      event.preventDefault();
      if (busy) return;
      errorBox.hidden = true;
      if (!codeInput.value.trim()) {
        errorBox.textContent = "Saisissez votre code de récupération.";
        errorBox.hidden = false;
        return;
      }
      if (newPass.value.length < 8) {
        errorBox.textContent = "Le nouveau mot de passe doit contenir au moins 8 caractères.";
        errorBox.hidden = false;
        return;
      }
      if (newPass.value !== confirmPass.value) {
        errorBox.textContent = "Les deux mots de passe ne correspondent pas.";
        errorBox.hidden = false;
        return;
      }
      busy = true;
      submit.disabled = true;
      submit.textContent = "Récupération…";
      try {
        await api({
          cmd: "recover_with_code",
          path: pathInput.value,
          recovery_code: codeInput.value.trim(),
          new_password: newPass.value,
          remember_touch_id: touchSwitch.input.checked,
        });
        gateRecoveryMode = false;
        showToast("Mot de passe réinitialisé.");
        await draw();
      } catch (error) {
        errorBox.textContent = errorMessage(error);
        errorBox.hidden = false;
      } finally {
        busy = false;
        submit.disabled = false;
        submit.textContent = "Réinitialiser et ouvrir";
      }
    });

    card.append(head, codeField, newPassField, confirmField, touchSwitch.row, submit, errorBox, backLink);
    screen.append(card);
    app?.append(screen);
    codeInput.focus();
    return;
  }

  const canDeviceUnlock = Boolean(status.exists && status.can_device_unlock);
  pendingAutoTouch = null;

  const password = document.createElement("input");
  password.type = "password";
  password.className = "input";
  password.autocomplete = status.exists ? "current-password" : "new-password";
  password.placeholder = status.exists ? "Mot de passe" : "Choisir un mot de passe solide";
  password.setAttribute("aria-label", "Mot de passe");

  const eyeBtn = el("button", "", status.exists ? "password-eye gate-eye-btn" : "password-eye");
  eyeBtn.type = "button";
  eyeBtn.setAttribute("aria-label", "Afficher ou masquer le mot de passe");
  eyeBtn.append(icon(ICONS.eye, 16));
  eyeBtn.addEventListener("click", () => {
    const visible = password.type === "text";
    password.type = visible ? "password" : "text";
    eyeBtn.replaceChildren(icon(visible ? ICONS.eye : ICONS.eyeOff, 16));
    password.focus();
  });

  const bioUi = getBiometricUi(status);
  const isFirstJoin = !status.exists && gateOnboardingTab === "join";
  if (isFirstJoin) {
    password.placeholder = "Mot de passe local (8+ caractères)";
  }

  // First-run onboarding fields (name/pairing/email + confirm password with eye + strength meter)
  const joinNameInput = document.createElement("input");
  joinNameInput.type = "text";
  joinNameInput.className = "input";
  joinNameInput.placeholder = "Ex. Poste accueil, Mon compte…";
  joinNameInput.setAttribute("aria-label", "Nom du compte");

  const joinPayloadArea = document.createElement("textarea");
  joinPayloadArea.className = "input input-mono";
  joinPayloadArea.rows = 3;
  joinPayloadArea.placeholder = "Collez ici le code d'appairage envoyé par votre administrateur…";
  joinPayloadArea.setAttribute("aria-label", "Code d'appairage");

  const emailInput = document.createElement("input");
  emailInput.type = "email";
  emailInput.className = "input";
  emailInput.autocomplete = "email";
  emailInput.placeholder = "prenom@exemple.fr";
  emailInput.setAttribute("aria-label", "Adresse e-mail");
  // An invitation is for one address: the account is created with it, as the inviter expects.
  const invitedEmail = pendingInvitation && !status.exists ? pendingInvitation.email : "";
  if (invitedEmail) {
    emailInput.value = invitedEmail;
    emailInput.readOnly = true;
    emailInput.title = "L'adresse à laquelle vous avez été invité";
  }
  const emailFeedback = el(
    "p",
    "Utilisée localement (et sur votre Kit d'urgence PDF). Aucun e-mail n'est envoyé ; modifiable dans Réglages > Mon compte.",
    "field-hint",
  );

  const confirmPass = createPasswordInputWithEye({
    placeholder: "Répéter le mot de passe",
    autocomplete: "new-password",
    ariaLabel: "Confirmer le mot de passe",
  });
  const strengthBlock = createMasterPasswordStrengthBlock({ showMatch: true });

  const touchSwitch = createSwitchRow(
    bioUi.supported ? `Déverrouiller avec ${bioUi.shortLabel}` : "Déverrouillage biométrique",
    "Le mot de passe reste toujours utilisable en secours.",
    status.exists ? Boolean(status.touch_id) : bioUi.supported,
    { iconPath: ICONS.touch },
  );
  if (!bioUi.supported) {
    touchSwitch.row.hidden = true;
    touchSwitch.input.checked = false;
  }

  /** @type {HTMLButtonElement} */
  let submit;
  /** @type {HTMLButtonElement | null} */
  let touchUnlockBtn = null;

  if (status.exists) {
    submit = el("button", "", "gate-submit-arrow");
    submit.type = "submit";
    submit.setAttribute("aria-label", "Déverrouiller");
    submit.title = "Déverrouiller (Entrée)";
    submit.append(icon(ICONS.arrowRight, 16));
  } else {
    submit = el(
      "button",
      isFirstJoin ? "Rejoindre et synchroniser" : "Créer mon coffre",
      "btn btn-primary btn-lg",
    );
    submit.type = "submit";
  }

  const hint = el("p", "", "gate-hint");
  function updateGateControls() {
    if (status.exists) {
      submit.classList.toggle("has-value", password.value.length > 0);
      if (status.device_unlock_reason && !password.value) {
        hint.textContent = status.device_unlock_reason;
        hint.hidden = false;
      } else {
        hint.hidden = true;
      }
      return;
    }

    const confirmVal = confirmPass.input.value;
    const matches = password.value.length > 0 && password.value === confirmVal;
    strengthBlock.update(password.value, confirmVal);

    if (isFirstJoin) {
      const hasPayload = joinPayloadArea.value.trim().length > 0;
      const pwLenOk = password.value.length >= 8;
      submit.disabled = !hasPayload || !pwLenOk || !matches;
      hint.textContent =
        "Connexion directe chiffrée de bout en bout via le relais P2P. Choisissez un mot de passe local pour ce poste.";
      hint.hidden = false;
      return;
    }

    const emailVal = emailInput.value.trim();
    const emailOk = isValidLocalEmail(emailVal);
    if (emailVal.length > 0 && !emailOk) {
      emailFeedback.textContent = "Format d'adresse e-mail invalide (ex. nom@domaine.fr).";
      emailFeedback.className = "field-hint is-error";
    } else if (emailOk) {
      emailFeedback.textContent = "Adresse valide (stockée localement, modifiable à tout moment).";
      emailFeedback.className = "field-hint is-ok";
    } else {
      emailFeedback.textContent =
        "Utilisée localement et inscrite sur votre Kit d'urgence PDF. Aucun e-mail envoyé ; modifiable dans Mon compte.";
      emailFeedback.className = "field-hint";
    }

    const pwSolid = isSolidMasterPassword(password.value);

    submit.disabled = !emailOk || !pwSolid || !matches;
    hint.textContent =
      "Votre mot de passe ne quitte jamais votre appareil. À l'étape suivante, vous téléchargerez votre Kit d'urgence PDF.";
    hint.hidden = false;
  }
  updateGateControls();
  password.addEventListener("input", () => {
    if (password.value.length > 0) {
      autoTouchAttempted = true;
      pendingAutoTouch = null;
    }
    updateGateControls();
  });
  emailInput.addEventListener("input", updateGateControls);
  joinPayloadArea.addEventListener("input", updateGateControls);
  confirmPass.input.addEventListener("input", updateGateControls);
  touchSwitch.input.addEventListener("change", updateGateControls);

  let busy = false;

  async function triggerTouchUnlock() {
    if (busy || !canDeviceUnlock) return;
    autoTouchAttempted = true;
    pendingAutoTouch = null;
    errorBox.hidden = true;
    busy = true;
    submit.disabled = true;
    if (touchUnlockBtn) {
      touchUnlockBtn.disabled = true;
      touchUnlockBtn.classList.add("is-busy");
    }
    try {
      await unlockApi({ cmd: "unlock_touch_id", path: pathInput.value });
      autoTouchAttempted = false;
      await draw();
    } catch (err) {
      const msg = errorMessage(err);
      const isUserCancel =
        !msg ||
        msg.toLowerCase().includes("annulé") ||
        msg === "Saisissez votre mot de passe.";
      if (!isUserCancel) {
        errorBox.textContent = msg;
        errorBox.hidden = false;
      }
      password.focus();
    } finally {
      busy = false;
      submit.disabled = false;
      if (touchUnlockBtn) {
        touchUnlockBtn.disabled = false;
        touchUnlockBtn.classList.remove("is-busy");
      }
    }
  }

  if (canDeviceUnlock) {
    touchUnlockBtn = el("button", "", "gate-touch-btn");
    touchUnlockBtn.type = "button";
    const unlockLabel = bioUi.supported
      ? `Déverrouiller avec ${bioUi.shortLabel}`
      : "Déverrouiller avec l'appareil";
    touchUnlockBtn.setAttribute("aria-label", unlockLabel);
    touchUnlockBtn.title = unlockLabel;
    touchUnlockBtn.append(icon(ICONS.touch, 21));
    touchUnlockBtn.addEventListener("click", () => {
      triggerTouchUnlock().catch(() => {});
    });
  }

  card.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (busy) return;
    errorBox.hidden = true;

    const createdNewVault = !status.exists && !isFirstJoin;

    if (isFirstJoin) {
      if (!joinPayloadArea.value.trim()) {
        errorBox.textContent = "Collez le code d'appairage envoyé par votre administrateur.";
        errorBox.hidden = false;
        joinPayloadArea.focus();
        return;
      }
      if (password.value.length < 8) {
        errorBox.textContent = "Choisissez un mot de passe local d'au moins 8 caractères.";
        errorBox.hidden = false;
        password.focus();
        return;
      }
      if (password.value !== confirmPass.input.value) {
        errorBox.textContent = "Les deux mots de passe doivent être identiques.";
        errorBox.hidden = false;
        confirmPass.input.focus();
        return;
      }
    } else if (createdNewVault) {
      const cleanEmail = emailInput.value.trim();
      if (!isValidLocalEmail(cleanEmail)) {
        errorBox.textContent = "Saisissez une adresse e-mail valide.";
        errorBox.hidden = false;
        emailInput.focus();
        return;
      }
      if (!isSolidMasterPassword(password.value)) {
        errorBox.textContent =
          "Choisissez un mot de passe solide (au moins 12 caractères, niveau Bon ou Fort).";
        errorBox.hidden = false;
        password.focus();
        return;
      }
      if (password.value !== confirmPass.input.value) {
        errorBox.textContent = "Les deux mots de passe doivent être identiques.";
        errorBox.hidden = false;
        confirmPass.input.focus();
        return;
      }
    } else if (!password.value) {
      if (canUseEmbeddedTouch && embeddedPanel && !embeddedPanel.hidden && embeddedSlot) {
        if (!embeddedSlot.classList.contains("is-mounted")) {
          embeddedSlot.click();
        }
        return;
      }
      if (canDeviceUnlock) {
        await triggerTouchUnlock();
        return;
      }
      errorBox.textContent = "Saisissez votre mot de passe.";
      errorBox.hidden = false;
      password.focus();
      return;
    }

    busy = true;
    teardownEmbeddedTouchId(true);
    submit.disabled = true;
    if (touchUnlockBtn) touchUnlockBtn.disabled = true;
    if (status.exists) {
      submit.classList.add("is-busy");
    } else {
      submit.textContent = isFirstJoin ? "Connexion et synchronisation…" : "Création du coffre…";
    }

    try {
      if (isFirstJoin) {
        const joinedName = joinNameInput.value.trim() || "Compte partagé";
        const res = await api({
          cmd: "join_initial_account",
          name: joinedName,
          email: emailInput.value.trim(),
          password: password.value,
          payload: joinPayloadArea.value.trim(),
          remember_touch_id: bioUi.supported && touchSwitch.input.checked,
        });
        password.value = "";
        confirmPass.input.value = "";
        autoTouchAttempted = false;
        navSection = "all";
        selectedVault = "";
        selectedItem = "";
        activeView = "item";
        welcomeModalState = { accountName: joinedName, qrMode: "download", showBrowsers: false };
        showToast(
          `Compte rejoint (${res?.applied_ops || 0} opération(s) synchronisée(s)).`,
        );
      } else {
        const enteredPassword = password.value;
        await unlockApi({
          cmd: "unlock",
          path: pathInput.value,
          password: enteredPassword,
          create: createdNewVault,
          remember_touch_id: canDeviceUnlock ? true : bioUi.supported && touchSwitch.input.checked,
        });
        const enteredEmail = emailInput.value.trim();
        password.value = "";
        confirmPass.input.value = "";
        autoTouchAttempted = false;
        if (createdNewVault) {
          if (enteredEmail) {
            try {
              await updateSettings({ profile_email: enteredEmail });
            } catch (_) {
              // Non-blocking: user can still edit email in Settings > Mon compte
            }
          }
          try {
            const rec = await api({
              cmd: "create_recovery_code",
              current_password: enteredPassword,
            });
            securityOnboardingState = {
              step: 2,
              accountId: "",
              accountName: "",
              recoveryCode: String(rec?.code || ""),
              kitDownloaded: false,
              kitPath: "",
              confirmed: false,
              backupFolder: "",
            };
          } catch (_) {
            ownerOnboardingOpen = true;
          }
        }
      }
      await draw();
    } catch (error) {
      errorBox.textContent = errorMessage(error);
      errorBox.hidden = false;
      password.focus();
      password.select();
    } finally {
      busy = false;
      submit.disabled = false;
      if (touchUnlockBtn) touchUnlockBtn.disabled = false;
      if (status.exists) {
        submit.classList.remove("is-busy");
      } else {
        submit.textContent = isFirstJoin ? "Rejoindre et synchroniser" : "Créer mon coffre";
        updateGateControls();
      }
    }
  });

  const canUseEmbeddedTouch = Boolean(
    status.exists &&
      canDeviceUnlock &&
      status.embedded_touch_id_available &&
      status.settings?.unlock_with_touch_id !== false,
  );
  /** @type {HTMLElement | null} */
  let embeddedPanel = null;
  /** @type {HTMLButtonElement | null} */
  let embeddedSlot = null;
  /** @type {HTMLElement | null} */
  let embeddedCaption = null;

  if (status.exists) {
    if (canUseEmbeddedTouch) {
      embeddedPanel = el("div", "", "embedded-touch-panel");
      embeddedSlot = /** @type {HTMLButtonElement} */ (el("button", "", "embedded-touch-slot"));
      embeddedSlot.type = "button";
      embeddedSlot.setAttribute("aria-label", "Déverrouiller avec Touch ID");
      embeddedSlot.title = "Touch ID";
      embeddedSlot.append(icon(ICONS.touch, 26));
      embeddedCaption = el(
        "p",
        "Déverrouiller avec Touch ID ou le mot de passe",
        "embedded-touch-caption",
      );
      embeddedPanel.append(embeddedSlot, embeddedCaption);
    }

    const unlockRow = el("div", "", "gate-unlock-row");
    const passBox = el("div", "", "password-box gate-password-box");
    passBox.append(password, eyeBtn, submit);
    unlockRow.append(passBox);
    if (touchUnlockBtn) {
      if (canUseEmbeddedTouch) {
        touchUnlockBtn.hidden = true;
      }
      unlockRow.append(touchUnlockBtn);
    }
    if (embeddedPanel) {
      card.append(head, embeddedPanel, unlockRow);
    } else {
      card.append(head, unlockRow);
    }
    if (bioUi.supported && !canDeviceUnlock && !status.touch_id) {
      card.append(touchSwitch.row);
    }
    card.append(hint, errorBox);
  } else {
    card.classList.add("gate-card-onboarding");
    const modeSeg = el("div", "", "segmented");
    const createTabBtn = el("button", "Créer mon coffre", !isFirstJoin ? "active" : "");
    createTabBtn.type = "button";
    createTabBtn.addEventListener("click", () => {
      if (gateOnboardingTab === "create") return;
      gateOnboardingTab = "create";
      draw().catch(() => {});
    });
    const joinTabBtn = el("button", "Rejoindre un compte partagé", isFirstJoin ? "active" : "");
    joinTabBtn.type = "button";
    joinTabBtn.addEventListener("click", () => {
      if (gateOnboardingTab === "join") return;
      gateOnboardingTab = "join";
      draw().catch(() => {});
    });
    modeSeg.append(createTabBtn, joinTabBtn);

    if (isFirstJoin) {
      const payloadField = el("div", "", "field");
      payloadField.append(el("label", "Code d'appairage", "field-label"), joinPayloadArea);

      const nameField = el("div", "", "field");
      nameField.append(el("label", "Nom du compte (optionnel)", "field-label"), joinNameInput);

      const passField = el("div", "", "field");
      passField.append(el("label", "Mot de passe local", "field-label"));
      const passBox = el("div", "", "password-box");
      passBox.append(password, eyeBtn);
      passField.append(passBox, strengthBlock.wrap);

      const confirmField = el("div", "", "field");
      confirmField.append(
        el("label", "Confirmer le mot de passe", "field-label"),
        confirmPass.box,
      );

      card.append(
        head,
        modeSeg,
        payloadField,
        nameField,
        passField,
        confirmField,
        touchSwitch.row,
        submit,
        hint,
        errorBox,
      );
    } else {
      const stepsBar = el("div", "", "onboarding-steps");
      stepsBar.append(
        el("span", "1. Compte", "onboarding-step is-active"),
        el("span", "2. Kit d'urgence", "onboarding-step"),
        el("span", "3. Sauvegarde", "onboarding-step"),
      );

      const emailField = el("div", "", "field");
      emailField.append(el("label", "Adresse e-mail", "field-label"), emailInput, emailFeedback);

      const passField = el("div", "", "field");
      passField.append(el("label", "Mot de passe", "field-label"));
      const passBox = el("div", "", "password-box");
      passBox.append(password, eyeBtn);
      passField.append(passBox, strengthBlock.wrap);

      const confirmField = el("div", "", "field");
      confirmField.append(
        el("label", "Confirmer le mot de passe", "field-label"),
        confirmPass.box,
      );

      card.append(
        head,
        modeSeg,
        stepsBar,
        emailField,
        passField,
        confirmField,
        touchSwitch.row,
        submit,
        hint,
        errorBox,
      );
    }
  }

  if (status.exists && status.has_recovery_code) {
    const recLink = el("button", "Mot de passe oublié ? Utiliser un code de récupération", "gate-recovery-link");
    recLink.type = "button";
    recLink.addEventListener("click", () => {
      gateRecoveryMode = true;
      draw().catch(() => {});
    });
    card.append(recLink);
  }
  const restoreLink = el(
    "button",
    "Restaurer une sauvegarde (.lvbk ou proche gardien)",
    "gate-recovery-link",
  );
  restoreLink.type = "button";
  restoreLink.addEventListener("click", () => {
    teardownEmbeddedTouchId(true);
    openRestoreBackupModal({
      defaultTargetPath: pathInput.value,
      api,
      showToast,
      errorMessage,
      draw,
      openRestored: async (password, err) => {
        if (errorMessage(err) !== NEW_DEVICE_NEEDS_TOTP) return false;
        await unlockApi(
          {
            cmd: "unlock",
            path: pathInput.value || undefined,
            password,
            create: false,
            remember_touch_id: false,
          },
          { knownNewDevice: true },
        );
        return true;
      },
    });
  });
  // Restoring is for a computer with no vault yet: the only place it can start from.
  // The vault's location stays in Settings, not on the lock screen.
  if (!status.exists) card.append(restoreLink);
  screen.append(card);
  app?.append(screen);
  if (status.exists) {
    password.focus();
  } else if (isFirstJoin) {
    joinPayloadArea.focus();
  } else {
    emailInput.focus();
  }

  if (canUseEmbeddedTouch && embeddedSlot && embeddedPanel && embeddedCaption) {
    const slotEl = embeddedSlot;
    const panelEl = embeddedPanel;
    const captionEl = embeddedCaption;
    const armGateEmbeddedTouch = () => {
      if (busy) return;
      errorBox.hidden = true;
      captionEl.textContent = "Déverrouiller avec Touch ID ou le mot de passe";
      mountEmbeddedTouchId({
        slotEl,
        accountId: "",
        path: pathInput.value,
        onSuccess: async () => {
          autoTouchAttempted = false;
          await draw();
        },
        onError: (payload) => {
          const canceled = Boolean(payload?.canceled);
          const msg = String(payload?.error || "");
          if (msg === NEW_DEVICE_NEEDS_TOTP) {
            unlockApi({ cmd: "unlock_touch_id", path: pathInput.value }, { knownNewDevice: true })
              .then(async () => {
                autoTouchAttempted = false;
                await draw();
              })
              .catch((err) => {
                errorBox.textContent = errorMessage(err);
                errorBox.hidden = false;
              });
            return;
          }
          slotEl.classList.add("is-retry");
          captionEl.textContent = "Cliquez sur l'icône pour réessayer Touch ID";
          if (!canceled && msg) {
            errorBox.textContent = msg;
            errorBox.hidden = false;
          }
          password.focus();
        },
        onUnavailable: () => {
          panelEl.hidden = true;
          if (touchUnlockBtn && status.settings?.unlock_with_mac_password) {
            touchUnlockBtn.hidden = false;
          }
          password.focus();
        },
      });
    };
    slotEl.addEventListener("click", () => {
      if (!slotEl.classList.contains("is-mounted")) {
        armGateEmbeddedTouch();
      }
    });
    armGateEmbeddedTouch();
  } else if (canDeviceUnlock && !autoTouchAttempted) {
    if (document.hasFocus()) {
      window.setTimeout(() => {
        if (!autoTouchAttempted && !busy && !password.value && document.hasFocus()) {
          triggerTouchUnlock().catch(() => {});
        }
      }, 150);
    } else {
      pendingAutoTouch = () => {
        if (!autoTouchAttempted && !busy && !password.value) {
          triggerTouchUnlock().catch(() => {});
        }
      };
    }
  }
}

/**
 * @param {any} status
 * @param {number} [gen]
 */
async function drawShell(status, gen = drawGeneration) {
  const settings = status.settings || currentSettings || {};
  const accounts = Array.isArray(status.accounts) ? status.accounts : [];
  const unlockedAccounts = accounts.filter((/** @type {any} */ a) => a.unlocked);
  const currentCol = activeCollection(settings);
  const activeAccountId = !currentCol && settings.active_account_id ? settings.active_account_id : "";
  const activeAccount = activeAccountId
    ? accounts.find((/** @type {any} */ a) => a.id === activeAccountId && a.unlocked) || null
    : null;

  const [vaults, allItems, archivedItems, deletedItems, secPayload] = await Promise.all([
    api({ cmd: "list_vaults" }),
    api({ cmd: "list_all_items" }),
    api({ cmd: "list_archived_items" }),
    api({ cmd: "list_deleted_items" }),
    settings.check_password_health !== false
      ? api({ cmd: "security_audit", account_id: activeAccount?.id || "" }).catch(() => null)
      : Promise.resolve(null),
  ]);
  if (gen !== drawGeneration) return;
  cachedVaults = vaults;
  cachedAllItems = allItems;
  cachedSecurityPayload = secPayload;

  // Optional weekly 2FA Directory refresh (strictly opt-in via Privacy settings)
  if (settings.tfa_directory_auto_refresh && !tfaAutoRefreshAttempted) {
    const lastRefresh = Number(settings.tfa_directory_last_refresh_epoch || 0);
    const nowSec = Math.floor(Date.now() / 1000);
    if (nowSec - lastRefresh > 7 * 86400) {
      tfaAutoRefreshAttempted = true;
      api({ cmd: "refresh_tfa_directory" })
        .then(() => draw().catch(() => {}))
        .catch(() => {});
    }
  }
  const allowedVaultSet = currentCol
    ? new Set(currentCol.vault_ids || [])
    : activeAccount
      ? new Set(
          vaults
            .filter((/** @type {any} */ v) => v.account_id === activeAccount.id)
            .map((/** @type {any} */ v) => v.id),
        )
      : null;
  const visibleVaults = allowedVaultSet
    ? vaults.filter((/** @type {any} */ v) => allowedVaultSet.has(v.id))
    : vaults;
  const scopedItems = allowedVaultSet
    ? allItems.filter((/** @type {any} */ item) => allowedVaultSet.has(item.vault_id))
    : allItems;
  const scopedArchivedItems = allowedVaultSet
    ? archivedItems.filter((/** @type {any} */ item) => allowedVaultSet.has(item.vault_id))
    : archivedItems;
  const scopedDeletedItems = allowedVaultSet
    ? deletedItems.filter((/** @type {any} */ item) => allowedVaultSet.has(item.vault_id))
    : deletedItems;

  const personalVault =
    visibleVaults.find((/** @type {any} */ v) => v.kind === "personal") ||
    visibleVaults[0] ||
    vaults.find((/** @type {any} */ v) => v.kind === "personal") ||
    vaults[0];
  if (!selectedVault || !visibleVaults.some((/** @type {any} */ v) => v.id === selectedVault)) {
    selectedVault = personalVault?.id || "";
    if (navSection === "vault" && allowedVaultSet && !allowedVaultSet.has(selectedVault)) {
      navSection = "all";
    }
  }
  if (!initialViewApplied) {
    initialViewApplied = true;
    handlePendingOtpauthLink().catch(() => {});
    handlePendingInvitation()
      .catch(() => {})
      .finally(() => checkInvitationRequests().catch(() => {}));
    if (settings.default_view === "personal" && personalVault) {
      navSection = "vault";
      selectedVault = personalVault.id;
    } else if (settings.default_view === "favorites") {
      navSection = "favorites";
    } else {
      navSection = "all";
    }
  }
  if (navSection === "developer" && !settings.show_developer) {
    navSection = "all";
  }

  const favoriteCount = scopedItems.filter((/** @type {any} */ item) => item.favorite).length;
  const vaultMap = new Map(vaults.map((/** @type {any} */ v) => [v.id, v]));

  const shell = el("div", "", `app-shell${sidebarCollapsed ? " sidebar-collapsed" : ""}`);

  /* Sidebar */
  const sidebar = el("aside", "", "sidebar");

  const accountBtn = el("button", "", "account-trigger");
  accountBtn.type = "button";
  accountBtn.dataset.tour = "account";
  if (accountMenuOpen) accountBtn.classList.add("open");
  const accountLeft = el("span", "", "account-left");
  if (currentCol) {
    const colBadge = el("span", "", "profile-avatar profile-avatar-md pav-indigo");
    colBadge.append(icon(ICONS.collection, 14));
    accountLeft.append(colBadge, el("span", currentCol.name, "account-name"));
  } else if (activeAccount) {
    accountLeft.append(
      accountAvatarNode(activeAccount, "md"),
      el("span", activeAccount.name, "account-name"),
    );
  } else if (!settings.active_account_id) {
    const allBadge = el("span", "", "menu-all-icon");
    allBadge.append(icon(ICONS.lock, 14));
    accountLeft.append(allBadge, el("span", "Tous les comptes", "account-name"));
  } else {
    accountLeft.append(
      profileAvatarNode(settings, "md"),
      el("span", settings.profile_name || "Compte personnel", "account-name"),
    );
  }
  accountBtn.append(accountLeft, icon(ICONS.chevronDown, 14));
  accountBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    accountMenuOpen = !accountMenuOpen;
    draw().catch(() => {});
  });

  /* Primary smart views */
  const smartSection = el("div", "", "nav-section");

  /**
   * @param {string} label
   * @param {string} icPath
   * @param {string} tone
   * @param {boolean} isActive
   * @param {number | null} count
   * @param {(event: MouseEvent) => void} onClick
   */
  function makeNavItem(label, icPath, tone, isActive, count, onClick) {
    const btn = el("button", "", "nav-item");
    btn.type = "button";
    if (isActive) btn.classList.add("active");
    const ic = el("span", "", `nav-item-icon ${tone}`);
    ic.append(icon(icPath, 15));
    btn.append(ic, el("span", label, "nav-item-label"));
    if (count !== null) btn.append(el("span", String(count), "nav-count"));
    btn.addEventListener("click", onClick);
    return btn;
  }

  smartSection.append(
    makeNavItem(
      "Tous les éléments",
      ICONS.grid,
      "tone-blue",
      navSection === "all" && activeView === "item",
      scopedItems.length,
      () => {
        navSection = "all";
        appliedSearchQuery = "";
        activeView = "item";
        draw().catch(() => {});
      },
    ),
    makeNavItem(
      "Favoris",
      ICONS.star,
      "tone-amber",
      navSection === "favorites" && activeView === "item",
      favoriteCount,
      () => {
        navSection = "favorites";
        appliedSearchQuery = "";
        activeView = "item";
        draw().catch(() => {});
      },
    ),
    makeNavItem(
      "Watchtower",
      ICONS.shield,
      "tone-mint",
      watchtowerOpen,
      Number(cachedSecurityPayload?.report?.counts?.total || 0) || null,
      (event) => {
        // The click that opens the panel must not reach the document, which closes it.
        event.stopPropagation();
        watchtowerOpen = !watchtowerOpen;
        accountMenuOpen = false;
        presetMenuOpen = false;
        if (watchtowerOpen && watchtowerTab === "journal") {
          void loadActivityLogForScope(activeAccount?.id || "");
        }
        draw().catch(() => {});
      },
    ),
  );

  if (settings.show_developer && !isAppStoreEdition()) {
    smartSection.append(
      makeNavItem(
        "Développeur",
        ICONS.code,
        "tone-mint",
        navSection === "developer",
        null,
        () => {
          navSection = "developer";
          activeView = "item";
          draw().catch(() => {});
        },
      ),
    );
  }

  /* Vaults section */
  const vaultSection = el("div", "", "nav-section");
  vaultSection.dataset.tour = "vaults";
  const vaultHead = el("div", "", "nav-heading");
  vaultHead.append(el("span", currentCol ? `Coffres · ${currentCol.name}` : "Coffres"));
  const addVaultBtn = el("button", "", "btn-icon");
  addVaultBtn.type = "button";
  addVaultBtn.title = "Nouveau coffre";
  addVaultBtn.setAttribute("aria-label", "Nouveau coffre");
  addVaultBtn.append(icon(ICONS.plus, 14));
  addVaultBtn.addEventListener("click", () => {
    showNewVault = !showNewVault;
    draw().catch(() => {});
  });
  vaultHead.append(addVaultBtn);
  vaultSection.append(vaultHead);

  const showAccountGroups = !activeAccount && unlockedAccounts.length > 1;
  let lastAccountHeader = "";
  for (const vault of visibleVaults) {
    if (showAccountGroups && vault.account_id && vault.account_id !== lastAccountHeader) {
      lastAccountHeader = vault.account_id;
      vaultSection.append(el("div", vault.account_name || "Compte", "nav-account-subhead"));
    }
    const isPersonal = vault.kind === "personal";
    const rowWrap = el("div", "", "nav-vault-row");
    const btn = el("button", "", "nav-item");
    btn.type = "button";
    if (navSection === "vault" && vault.id === selectedVault && activeView === "item") {
      btn.classList.add("active");
    }
    btn.append(vaultIconNode(vault, 20), el("span", vault.name, "nav-item-label"));
    if (vault.shared) {
      const sharedMark = el("span", "", "nav-shared-mark");
      sharedMark.title = "Coffre partagé";
      sharedMark.append(icon(ICONS.users, 13));
      btn.append(sharedMark);
    } else if (isPersonal) {
      btn.title = "Coffre Personnel (privé, non partageable)";
    } else {
      btn.title = "Coffre privé : clic droit pour le partager";
    }
    if (vault.description) btn.title = vault.description;
    btn.addEventListener("contextmenu", (event) => {
      event.preventDefault();
      openVaultContextMenu(event, vault);
    });
    btn.addEventListener("click", () => {
      navSection = "vault";
      selectedVault = vault.id;
      selectedItem = "";
      appliedSearchQuery = "";
      activeView = "item";
      draw().catch(() => {});
    });
    rowWrap.append(btn);
    if (!isPersonal) {
      const quickShare = el("button", "", "nav-vault-share");
      quickShare.type = "button";
      quickShare.title = `Partager « ${vault.name} »…`;
      quickShare.setAttribute("aria-label", `Partager ${vault.name}`);
      quickShare.append(icon(ICONS.share, 13));
      quickShare.addEventListener("click", (event) => {
        event.stopPropagation();
        openVaultPage(vault.id, "people");
      });
      rowWrap.append(quickShare);
    }
    vaultSection.append(rowWrap);
  }

  if (showNewVault) {
    const form = document.createElement("form");
    form.className = "vault-create";
    let accountSelect = null;
    if (!activeAccount && unlockedAccounts.length > 1) {
      accountSelect = document.createElement("select");
      accountSelect.className = "input";
      for (const acc of unlockedAccounts) {
        const opt = document.createElement("option");
        opt.value = acc.id;
        opt.textContent = acc.name;
        accountSelect.append(opt);
      }
      form.append(accountSelect);
    }
    const row = el("div", "", "vault-create-row");
    const input = document.createElement("input");
    input.className = "input";
    input.placeholder = "Nom du coffre…";
    const ok = el("button", "Créer", "btn btn-primary btn-sm");
    ok.type = "submit";
    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      if (!input.value.trim()) return;
      const targetAccountId = activeAccount?.id || accountSelect?.value || null;
      const created = await api({
        cmd: "create_vault",
        account_id: targetAccountId,
        name: input.value.trim(),
        kind: "shared",
      });
      selectedVault = created.id;
      navSection = "vault";
      showNewVault = false;
      activeView = "item";
      showToast("Coffre créé. Clic droit sur son nom pour le partager.");
      await draw();
    });
    row.append(input, ok);
    form.append(row);
    vaultSection.append(form);
    window.setTimeout(() => input.focus(), 0);
  }

  /* Tags section */
  /** @type {Map<string, number>} */
  const tagCounts = new Map();
  for (const item of scopedItems) {
    if (Array.isArray(item.tags)) {
      for (const t of item.tags) {
        tagCounts.set(t, (tagCounts.get(t) || 0) + 1);
      }
    }
  }
  const sortedTags = [...tagCounts.entries()].sort((a, b) =>
    a[0].localeCompare(b[0], "fr", { sensitivity: "base" }),
  );
  if (navSection === "tag" && (!selectedTag || !tagCounts.has(selectedTag))) {
    navSection = "all";
    selectedTag = "";
  }

  const tagsSection = el("div", "", "nav-section");
  if (sortedTags.length) {
    const toggleBtn = el("button", "", "tag-nav-toggle");
    toggleBtn.type = "button";
    toggleBtn.setAttribute("aria-expanded", String(tagsSectionOpen));
    toggleBtn.append(icon(tagsSectionOpen ? ICONS.chevronDown : ICONS.chevronRight, 12), el("span", "Tags"));
    toggleBtn.addEventListener("click", () => {
      tagsSectionOpen = !tagsSectionOpen;
      try {
        localStorage.setItem("lv_tags_section_open", tagsSectionOpen ? "1" : "0");
      } catch {
        // Ignore storage errors
      }
      draw().catch(() => {});
    });
    tagsSection.append(toggleBtn);
    if (tagsSectionOpen) {
      for (const [tag, count] of sortedTags) {
        tagsSection.append(
          makeNavItem(
            tag,
            ICONS.tag,
            "tone-slate",
            navSection === "tag" && selectedTag === tag && activeView === "item",
            count,
            () => {
              navSection = "tag";
              selectedTag = tag;
              selectedItem = "";
              appliedSearchQuery = "";
              activeView = "item";
              draw().catch(() => {});
            },
          ),
        );
      }
    }
  }

  /* Archive & Recently Deleted section (below Vaults / Tags) */
  const archiveTrashSection = el("div", "", "nav-section nav-section-bottom");
  archiveTrashSection.append(
    makeNavItem(
      "Archivé",
      ICONS.archive,
      "tone-slate",
      navSection === "archived" && activeView === "item",
      scopedArchivedItems.length > 0 ? scopedArchivedItems.length : null,
      () => {
        navSection = "archived";
        selectedItem = "";
        appliedSearchQuery = "";
        activeView = "item";
        draw().catch(() => {});
      },
    ),
    makeNavItem(
      "Récemment supprimé",
      ICONS.minusCircle,
      "tone-slate",
      navSection === "trash" && activeView === "item",
      scopedDeletedItems.length > 0 ? scopedDeletedItems.length : null,
      () => {
        navSection = "trash";
        selectedItem = "";
        appliedSearchQuery = "";
        activeView = "item";
        draw().catch(() => {});
      },
    ),
  );

  const sidebarFooter = el("div", "", "sidebar-footer");
  const lockMinutes = Number(status.settings?.auto_lock_minutes ?? 0);
  const lockInfo = lockMinutes > 0 ? `Auto · ${lockMinutes} min` : "Actif jusqu'au verrouillage";
  sidebarFooter.append(el("span", lockInfo, "sidebar-status"));
  const footerActions = el("div", "", "sidebar-footer-actions");
  footerActions.id = "lv-sidebar-footer-actions";
  const updateCloudBtn = buildSidebarUpdateButton();
  if (updateCloudBtn) footerActions.append(updateCloudBtn);
  const settingsBtn = el("button", "", "btn-icon");
  settingsBtn.type = "button";
  settingsBtn.dataset.tour = "settings";
  settingsBtn.title = "Réglages (⌘,)";
  settingsBtn.setAttribute("aria-label", "Réglages");
  settingsBtn.append(icon(ICONS.gear, 15));
  settingsBtn.addEventListener("click", () => {
    closeUpdatePopover();
    settingsOpen = true;
    accountMenuOpen = false;
    draw().catch(() => {});
  });
  footerActions.append(settingsBtn);
  sidebarFooter.append(footerActions);

  const sidebarHeader = el("div", "", "sidebar-header");
  sidebarHeader.append(accountBtn);

  const sidebarScroll = el("div", "", "sidebar-scroll");
  const autofillCard = buildAutofillActivationCard(status);
  if (autofillCard) sidebarScroll.append(autofillCard);
  sidebarScroll.append(smartSection, vaultSection);
  if (sortedTags.length) sidebarScroll.append(tagsSection);
  sidebarScroll.append(archiveTrashSection);

  sidebar.append(sidebarHeader, sidebarScroll, sidebarFooter);

  /* Main area */
  const mainArea = el("div", "", "main-area");
  const topbar = el("header", "", "topbar");
  // The window has no title bar: the empty parts of this bar drag it.
  topbar.setAttribute("data-tauri-drag-region", "");

  const searchWrap = el("div", "", "topbar-search");
  searchWrap.dataset.tour = "search";
  const searchIc = el("span", "", "search-icon");
  searchIc.append(icon(ICONS.search, 14));
  const queryInput = document.createElement("input");
  queryInput.id = "global-search";
  queryInput.className = "search-input";
  const searchScopeLabel = currentCol
    ? currentCol.name
    : activeAccount
      ? activeAccount.name
      : "LocalVault";
  queryInput.placeholder = `Rechercher dans ${searchScopeLabel}`;
  queryInput.value = searchQuery;
  queryInput.autocomplete = "off";

  const clearSearchBtn = el("button", "×", "search-clear");
  clearSearchBtn.type = "button";
  clearSearchBtn.title = "Effacer la recherche";
  clearSearchBtn.setAttribute("aria-label", "Effacer la recherche");
  clearSearchBtn.hidden = !searchQuery;

  searchWrap.append(searchIc, queryInput, clearSearchBtn);

  /** @type {any[]} */
  let popMatches = [];
  let popActiveIdx = 0;

  /** @param {any} item */
  function openItemFromSearch(item) {
    closeSearchPopover();
    selectedItem = item.id;
    activeView = "item";
    if (navSection === "developer" || navSection === "archived" || navSection === "trash") {
      navSection = "all";
    }
    draw().catch(() => {});
  }

  function showAllMatchesFromSearch() {
    closeSearchPopover();
    appliedSearchQuery = queryInput.value.trim();
    if (isSinglePane) {
      navSection = "all";
      activeView = "item";
    }
    draw().catch(() => {});
  }

  function renderSearchPopover() {
    const q = queryInput.value.trim();
    clearSearchBtn.hidden = !queryInput.value;
    closeSearchPopover();
    if (!q || document.activeElement !== queryInput) {
      popMatches = [];
      return;
    }

    const pool =
      navSection === "archived"
        ? scopedArchivedItems
        : navSection === "trash"
          ? scopedDeletedItems
          : scopedItems;
    const ranked = rankItemsForSearch(pool, q);
    const totalCount = ranked.length;
    popMatches = ranked.slice(0, 8);
    if (popActiveIdx >= popMatches.length + 1) popActiveIdx = 0;
    if (popActiveIdx < 0) popActiveIdx = 0;

    const rect = searchWrap.getBoundingClientRect();
    const pop = el("div", "", "search-popover");
    const popWidth = Math.max(rect.width, Math.min(540, window.innerWidth - 32));
    const popLeft = Math.max(16, Math.min(rect.left, window.innerWidth - popWidth - 16));
    pop.style.left = `${popLeft}px`;
    pop.style.top = `${rect.bottom + 6}px`;
    pop.style.width = `${popWidth}px`;

    if (!popMatches.length) {
      pop.append(el("div", `Aucun résultat pour « ${q} »`, "search-pop-empty"));
      document.body.append(pop);
      return;
    }

    /** @type {HTMLElement[]} */
    const rowEls = [];
    popMatches.forEach((item, idx) => {
      const row = el("button", "", `search-pop-row${idx === popActiveIdx ? " active" : ""}`);
      row.type = "button";
      const badge = makeItemIcon(item, "sm");
      const text = el("span", "", "search-pop-text");
      const titleSpan = el("span", item.title || "Sans titre", "search-pop-title");
      const parts = [];
      if (item.username) {
        parts.push(currentSettings?.privacy_mask_subtitles ? "••••••••" : item.username);
      }
      if (Array.isArray(item.urls) && item.urls[0]) {
        parts.push(shortUrlDisplay(item.urls[0]));
      }
      text.append(titleSpan);
      if (parts.length) {
        text.append(el("span", `· ${parts.join(" · ")}`, "search-pop-meta"));
      }
      const enterHint = el("span", "↵", "search-pop-enter");
      row.append(badge, text, enterHint);

      row.addEventListener("mouseenter", () => {
        popActiveIdx = idx;
        rowEls.forEach((node, i) => node.classList.toggle("active", i === popActiveIdx));
      });
      row.addEventListener("mousedown", (event) => {
        event.preventDefault();
        openItemFromSearch(item);
      });
      rowEls.push(row);
      pop.append(row);
    });

    pop.append(el("div", "", "search-pop-sep"));
    const footer = el(
      "button",
      "",
      `search-pop-footer${popActiveIdx === popMatches.length ? " active" : ""}`,
    );
    footer.type = "button";
    footer.append(
      icon(ICONS.search, 13),
      document.createTextNode(
        `${q} : afficher tous les éléments correspondants (${totalCount})`,
      ),
    );
    footer.addEventListener("mouseenter", () => {
      popActiveIdx = popMatches.length;
      rowEls.forEach((node, i) => node.classList.toggle("active", i === popActiveIdx));
    });
    footer.addEventListener("mousedown", (event) => {
      event.preventDefault();
      showAllMatchesFromSearch();
    });
    rowEls.push(footer);
    pop.append(footer);

    document.body.append(pop);
  }

  clearSearchBtn.addEventListener("click", () => {
    const hadApplied = Boolean(appliedSearchQuery);
    queryInput.value = "";
    searchQuery = "";
    appliedSearchQuery = "";
    clearSearchBtn.hidden = true;
    closeSearchPopover();
    if (hadApplied) {
      draw().catch(() => {});
    } else {
      queryInput.focus();
    }
  });

  queryInput.addEventListener("focus", () => {
    if (queryInput.value.trim()) {
      popActiveIdx = 0;
      renderSearchPopover();
    }
  });

  queryInput.addEventListener("keydown", (event) => {
    const pop = document.querySelector(".search-popover");
    if (event.key === "Escape") {
      if (pop) {
        event.preventDefault();
        closeSearchPopover();
      } else if (queryInput.value || appliedSearchQuery) {
        event.preventDefault();
        const hadApplied = Boolean(appliedSearchQuery);
        queryInput.value = "";
        searchQuery = "";
        appliedSearchQuery = "";
        clearSearchBtn.hidden = true;
        if (hadApplied) draw().catch(() => {});
      }
      return;
    }
    if (!pop || !popMatches.length) return;
    const totalRows = popMatches.length + 1;
    if (event.key === "ArrowDown") {
      event.preventDefault();
      popActiveIdx = (popActiveIdx + 1) % totalRows;
      renderSearchPopover();
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      popActiveIdx = (popActiveIdx - 1 + totalRows) % totalRows;
      renderSearchPopover();
    } else if (event.key === "Enter") {
      event.preventDefault();
      if (popActiveIdx >= 0 && popActiveIdx < popMatches.length) {
        openItemFromSearch(popMatches[popActiveIdx]);
      } else {
        showAllMatchesFromSearch();
      }
    }
  });

  queryInput.addEventListener("input", () => {
    searchQuery = queryInput.value;
    popActiveIdx = 0;
    renderSearchPopover();
    if (!queryInput.value.trim() && appliedSearchQuery) {
      appliedSearchQuery = "";
      draw().catch(() => {});
    }
  });

  const topbarActions = el("div", "", "topbar-actions");

  const secCounts = cachedSecurityPayload?.report?.counts || {};
  const secTotal = Number(secCounts.total || 0);
  const secBellTone =
    Number(secCounts.critical || 0) > 0
      ? "is-critical"
      : Number(secCounts.warning || 0) > 0
        ? "is-warning"
        : secTotal > 0
          ? "is-notice"
          : "";
  const bellBtn = el(
    "button",
    "",
    `watchtower-bell-btn${watchtowerOpen ? " is-open" : ""}`,
  );
  bellBtn.type = "button";
  bellBtn.title =
    secTotal > 0
      ? `Centre de sécurité · ${secTotal} alerte${secTotal > 1 ? "s" : ""}`
      : "Centre de sécurité & Journal local";
  bellBtn.setAttribute("aria-label", bellBtn.title);
  bellBtn.append(icon(ICONS.bell, 16));
  if (secTotal > 0) {
    bellBtn.append(
      el(
        "span",
        secTotal > 99 ? "99+" : String(secTotal),
        `watchtower-bell-badge ${secBellTone}`,
      ),
    );
  }
  bellBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    watchtowerOpen = !watchtowerOpen;
    accountMenuOpen = false;
    presetMenuOpen = false;
    if (watchtowerOpen && watchtowerTab === "journal") {
      void loadActivityLogForScope(activeAccount?.id || "");
    }
    draw().catch(() => {});
  });

  const newBtn = el("button", "", "btn btn-primary");
  newBtn.type = "button";
  newBtn.dataset.tour = "new-item";
  newBtn.append(icon(ICONS.plus, 14), document.createTextNode("Nouvel élément"));
  newBtn.addEventListener("click", () => {
    openNewItemPicker();
  });

  topbarActions.append(bellBtn, newBtn);
  topbar.append(searchWrap, topbarActions);
  mainArea.append(topbar);

  const isSinglePane =
    (navSection === "developer" &&
      (activeView === "item" || activeView === "mcp" || activeView === "cli")) ||
    activeView === "share" ||
    activeView === "vault" ||
    activeView === "wifi" ||
    activeView === "chrome" ||
    activeView === "generator" ||
    activeView === "import";

  if (totpTimer) window.clearInterval(totpTimer);
  secretRowUpdaters = [];

  if (isSinglePane) {
    const single = el("section", "", "content-single");
    const inner = el("div", "", "detail-inner detail-inner-wide");
    single.append(inner);
    if (navSection === "developer" && activeView === "mcp") {
      drawDeveloperMcp(inner, status);
    } else if (navSection === "developer" && activeView === "cli") {
      drawDeveloperCli(inner, status);
    } else if (navSection === "developer" && activeView === "item") {
      drawDeveloperHub(inner, status);
    } else {
      await drawToolWorkspace(inner, status, vaults);
    }
    if (gen !== drawGeneration) return;
    mainArea.append(single);
  } else {
    const split = el("div", "", "content-split");
    const itemsCol = el("section", "", "items-col");
    const detailCol = el("section", "", "detail-col");
    const detailInner = el("div", "", "detail-inner");
    detailCol.append(detailInner);

    await drawItemsColumn(
      itemsCol,
      scopedItems,
      scopedArchivedItems,
      scopedDeletedItems,
      allowedVaultSet,
      activeAccount?.id || "",
    );
    if (gen !== drawGeneration) return;
    await drawItemView(detailInner, vaults, vaultMap);
    if (gen !== drawGeneration) {
      if (totpTimer) window.clearInterval(totpTimer);
      return;
    }

    split.append(itemsCol, detailCol);
    mainArea.append(split);
  }

  const prevSidebarScroll = app?.querySelector(".sidebar-scroll")?.scrollTop ?? 0;
  shell.append(sidebar, mainArea);
  // A question waiting for an answer (2FA confirmation of a join request…) outlives redraws
  // caused by a sync or by the window coming back to the front.
  const keptDialogs = app ? Array.from(app.querySelectorAll(":scope > [data-keep-on-redraw]")) : [];
  app?.replaceChildren(shell, ...keptDialogs);
  if (prevSidebarScroll > 0) {
    sidebarScroll.scrollTop = prevSidebarScroll;
  }

  if (accountMenuOpen) {
    drawAccountMenu(status, vaults);
  }
  if (watchtowerOpen) {
    const scopeAccId = activeAccount?.id || "";
    const drawer = buildWatchtowerDrawer({
      auditPayload: cachedSecurityPayload,
      tab: watchtowerTab,
      filter: watchtowerFilter,
      hibpBusy: watchtowerHibpBusy,
      activityEvents: cachedActivityEvents,
      activityLoading,
      showAccountBadges: !activeAccount && unlockedAccounts.length > 1,
      onTabChange: (nextTab) => {
        watchtowerTab = nextTab;
        if (nextTab === "journal") {
          void loadActivityLogForScope(scopeAccId);
        }
        draw().catch(() => {});
      },
      onFilterChange: (nextFilter) => {
        watchtowerFilter = nextFilter;
        draw().catch(() => {});
      },
      onRunHibp: async () => {
        if (watchtowerHibpBusy) return;
        watchtowerHibpBusy = true;
        draw().catch(() => {});
        try {
          const res = await api({
            cmd: "check_breached_passwords",
            account_id: scopeAccId,
          });
          if (res?.breached > 0) {
            showToast(
              `${res.breached} mot${res.breached > 1 ? "s" : ""} de passe compromis détecté${res.breached > 1 ? "s" : ""}.`,
            );
          } else {
            showToast(
              `Aucune fuite trouvée (${res?.checked || 0} mot${(res?.checked || 0) > 1 ? "s" : ""} de passe vérifiés).`,
            );
          }
        } catch (err) {
          showToast(errorMessage(err));
        } finally {
          watchtowerHibpBusy = false;
          await draw();
        }
      },
      onOpenAlert: (alert) => {
        watchtowerOpen = false;
        if (alert.item_id) {
          navSection = "all";
          selectedItem = alert.item_id;
          activeView = "item";
        } else if (
          alert.kind === "account_no_totp" ||
          alert.kind === "account_no_recovery_kit"
        ) {
          settingsOpen = true;
          settingsTab = "account";
        }
        draw().catch(() => {});
      },
      onOpenExternal: (url) => {
        api({ cmd: "open_external_url", url }).catch((err) => showToast(errorMessage(err)));
      },
      onDismissAlert: async (alertKey) => {
        try {
          await api({
            cmd: "dismiss_security_alert",
            account_id: scopeAccId,
            alert_key: alertKey,
          });
          showToast("Alerte ignorée.");
          await draw();
        } catch (err) {
          showToast(errorMessage(err));
        }
      },
      onRestoreAll: async () => {
        try {
          await api({
            cmd: "restore_all_security_alerts",
            account_id: scopeAccId,
          });
          showToast("Alertes ignorées réaffichées.");
          await draw();
        } catch (err) {
          showToast(errorMessage(err));
        }
      },
      onClearActivity: async () => {
        try {
          await api({ cmd: "clear_activity_log", account_id: scopeAccId });
          cachedActivityEvents = [];
          showToast("Journal local vidé.");
          await draw();
        } catch (err) {
          showToast(errorMessage(err));
        }
      },
      onClose: () => {
        watchtowerOpen = false;
        draw().catch(() => {});
      },
    });
    app?.append(drawer);
  }
  if (profileModalOpen) {
    drawProfileModal(status);
  }
  if (securityOnboardingState) {
    drawSecurityOnboardingModal(status);
  } else if (ownerOnboardingOpen && personalVault) {
    drawOwnerOnboardingModal(status, personalVault);
  } else if (welcomeModalState) {
    drawWelcomeOnboardingModal(status);
  }
  if (collectionsModalOpen) {
    drawCollectionsModal(status, vaults);
  }
  if (accountsModalOpen) {
    drawAccountsModal(status, vaults, allItems);
  }
  if (addAccountModalOpen) {
    drawAddAccountModal();
  }
  if (unlockAccountId) {
    const targetAcc = accounts.find((/** @type {any} */ a) => a.id === unlockAccountId);
    if (targetAcc) {
      drawUnlockAccountModal(targetAcc);
    } else {
      unlockAccountId = "";
    }
  }
  if (browserUnlockRequest) {
    const request = browserUnlockRequest;
    const requestAcc = accounts.find((/** @type {any} */ a) => a.id === request.accountId);
    if (!requestAcc || (!request.needsVerify && requestAcc.unlocked)) {
      clearBrowserUnlockRequest();
    } else if (request.needsVerify) {
      drawBrowserUnlockModal(requestAcc, request);
    } else if (!unlockAccountId) {
      // The app was fully locked when the browser asked for another account: ask for it now.
      unlockAccountId = requestAcc.id;
      drawUnlockAccountModal(requestAcc);
    }
  }
  if (copyItemState) {
    drawCopyToVaultsModal(copyItemState.item, vaults);
  }
  if (pairDeviceModalOpen) {
    drawPairDeviceModal();
  }
  if (settingsOpen) {
    drawSettingsModal(status, vaults);
  }
  if (defaultManagerModalOpen) {
    drawDefaultManagerModal(status);
  }
  if (recoveryModalOpen) {
    drawRecoveryModal(status);
  }
  if (itemModalMode !== "closed") {
    drawItemModal(vaults);
  }
  if (otpauthLinkState) {
    drawOtpauthLinkModal(vaults);
  }
  if (largeTypeState) {
    drawLargeTypeOverlay();
  }
  const hasBlockingModal =
    Boolean(securityOnboardingState) ||
    ownerOnboardingOpen ||
    Boolean(welcomeModalState) ||
    addAccountModalOpen ||
    Boolean(unlockAccountId) ||
    Boolean(browserUnlockRequest?.needsVerify) ||
    settingsOpen ||
    defaultManagerModalOpen ||
    recoveryModalOpen ||
    pairDeviceModalOpen ||
    accountsModalOpen ||
    collectionsModalOpen ||
    profileModalOpen ||
    itemModalMode !== "closed" ||
    Boolean(otpauthLinkState) ||
    Boolean(largeTypeState);
  if (welcomeTourState && !hasBlockingModal) {
    renderWelcomeTourOverlay();
  }
}

function clearBrowserUnlockRequest() {
  browserUnlockRequest = null;
  if (browserUnlockTimer) {
    window.clearTimeout(browserUnlockTimer);
    browserUnlockTimer = null;
  }
}

/**
 * The account is already open here: the person confirms with Touch ID or the master password
 * before the browser extension may use it.
 * @param {any} acc
 * @param {{ requestId: string, accountId: string, needsVerify: boolean }} request
 */
function drawBrowserUnlockModal(acc, request) {
  const finish = () => {
    teardownEmbeddedTouchId(true);
    clearBrowserUnlockRequest();
    draw().catch(() => {});
  };
  const deny = async () => {
    try {
      await api({ cmd: "browser_unlock_deny", request_id: request.requestId });
    } finally {
      finish();
    }
  };

  const backdrop = el("div", "", "modal-backdrop");
  const modal = el("form", "", "compact-modal");
  modal.addEventListener("click", (event) => event.stopPropagation());

  const head = el("div", "", "compact-modal-head");
  const titleWrap = el("div", "", "actions-row");
  titleWrap.append(accountAvatarNode(acc, "md"), el("h2", "Autoriser le navigateur"));
  head.append(titleWrap);

  const body = el("div", "", "modal-form-stack");
  body.append(
    el(
      "p",
      `Votre navigateur demande à ouvrir le compte « ${acc.name || "LocalVault"} ». Confirmez que c'est bien vous.`,
      "sec-note",
    ),
  );
  const errNode = el("p", "", "gate-error");
  errNode.hidden = true;

  /** @param {string} [password] */
  const approve = async (password) => {
    errNode.hidden = true;
    for (const control of Array.from(modal.querySelectorAll("button, input"))) {
      /** @type {HTMLButtonElement | HTMLInputElement} */ (control).disabled = true;
    }
    try {
      await api({ cmd: "browser_unlock_approve", request_id: request.requestId, password });
      showToast("Navigateur autorisé.");
      finish();
    } catch (error) {
      errNode.textContent = errorMessage(error);
      errNode.hidden = false;
      for (const control of Array.from(modal.querySelectorAll("button, input"))) {
        /** @type {HTMLButtonElement | HTMLInputElement} */ (control).disabled = false;
      }
    }
  };

  const bioUi = getBiometricUi();
  const canUseBiometrics = bioUi.supported && acc.touch_id && acc.can_device_unlock;
  // Same fingerprint as the app's own unlock screen, asked at once: no button, no system window.
  const useEmbedded = Boolean(
    canUseBiometrics &&
      currentStatus?.embedded_touch_id_available &&
      currentStatus?.settings?.unlock_with_touch_id !== false,
  );
  /** @type {HTMLButtonElement | null} */
  let fallbackTouchBtn = null;
  if (canUseBiometrics) {
    fallbackTouchBtn = /** @type {HTMLButtonElement} */ (
      el("button", `Autoriser avec ${bioUi.shortLabel}`, "btn btn-primary")
    );
    fallbackTouchBtn.type = "button";
    fallbackTouchBtn.addEventListener("click", () => {
      void approve();
    });
  }
  /** @type {HTMLButtonElement | null} */
  let embeddedSlot = null;
  /** @type {HTMLElement | null} */
  let embeddedPanel = null;
  /** @type {HTMLElement | null} */
  let embeddedCaption = null;
  if (useEmbedded) {
    embeddedPanel = el("div", "", "embedded-touch-panel is-modal");
    embeddedSlot = /** @type {HTMLButtonElement} */ (el("button", "", "embedded-touch-slot"));
    embeddedSlot.type = "button";
    embeddedSlot.setAttribute("aria-label", `Autoriser avec ${bioUi.shortLabel}`);
    embeddedSlot.title = bioUi.shortLabel;
    embeddedSlot.append(icon(ICONS.touch, 28));
    embeddedCaption = el(
      "p",
      `Autoriser avec ${bioUi.shortLabel} ou le mot de passe`,
      "embedded-touch-caption",
    );
    embeddedPanel.append(embeddedSlot, embeddedCaption);
    body.append(embeddedPanel);
    if (fallbackTouchBtn) {
      fallbackTouchBtn.hidden = true;
      body.append(fallbackTouchBtn);
    }
  } else if (fallbackTouchBtn) {
    body.append(fallbackTouchBtn, el("p", "ou avec votre mot de passe", "sec-note"));
  }

  const pwInput = document.createElement("input");
  pwInput.type = "password";
  pwInput.className = "input";
  pwInput.placeholder = "Mot de passe";
  pwInput.autocomplete = "current-password";
  const pwBtn = el("button", "Autoriser", "btn btn-secondary");
  pwBtn.type = "submit";
  modal.addEventListener("submit", (event) => {
    event.preventDefault();
    if (!pwInput.value) {
      errNode.textContent = "Saisissez votre mot de passe.";
      errNode.hidden = false;
      pwInput.focus();
      return;
    }
    void approve(pwInput.value);
  });

  const denyBtn = el("button", "Refuser", "btn btn-ghost");
  denyBtn.type = "button";
  denyBtn.addEventListener("click", () => {
    void deny();
  });

  body.append(pwInput, errNode, pwBtn, denyBtn);
  modal.append(head, body);
  backdrop.append(modal);
  document.body.append(backdrop);

  if (useEmbedded && embeddedSlot && embeddedPanel && embeddedCaption) {
    const slotEl = embeddedSlot;
    const panelEl = embeddedPanel;
    const captionEl = embeddedCaption;
    const armBrowserEmbeddedTouch = () => {
      errNode.hidden = true;
      captionEl.textContent = `Autoriser avec ${bioUi.shortLabel} ou le mot de passe`;
      mountEmbeddedTouchId({
        slotEl,
        accountId: acc.id,
        browserRequestId: request.requestId,
        onSuccess: () => {
          showToast("Navigateur autorisé.");
          finish();
        },
        onError: (payload) => {
          const canceled = Boolean(payload?.canceled);
          const msg = String(payload?.error || "");
          slotEl.classList.add("is-retry");
          captionEl.textContent = `Cliquez sur l'icône pour réessayer ${bioUi.shortLabel}`;
          if (!canceled && msg) {
            errNode.textContent = msg;
            errNode.hidden = false;
          }
          pwInput.focus();
        },
        onUnavailable: () => {
          panelEl.hidden = true;
          if (fallbackTouchBtn) fallbackTouchBtn.hidden = false;
          pwInput.focus();
        },
      });
    };
    slotEl.addEventListener("click", () => {
      if (!slotEl.classList.contains("is-mounted")) {
        armBrowserEmbeddedTouch();
      }
    });
    armBrowserEmbeddedTouch();
  }
}

/**
 * @param {any} status
 * @param {any[]} vaults
 */
function drawAccountMenu(status, vaults) {
  const settings = status.settings || currentSettings || {};
  const accounts = Array.isArray(status.accounts) ? status.accounts : [];
  const unlockedAccounts = accounts.filter((/** @type {any} */ a) => a.unlocked);
  const cols = Array.isArray(settings.collections) ? settings.collections : [];
  const activeColId = settings.active_collection_id || "";
  const activeAccId = !activeColId && settings.active_account_id ? settings.active_account_id : "";

  const menu = el("div", "", "account-menu");
  menu.addEventListener("click", (event) => event.stopPropagation());

  /* Top accounts / collections selector (1Password style) */
  const allAccBtn = el("button", "", "menu-account-row");
  allAccBtn.type = "button";
  const allIcon = el("span", "", "menu-all-icon");
  allIcon.append(icon(ICONS.lock, 14));
  const allMeta = el("span", "Tous les comptes", "menu-account-label");
  allAccBtn.append(allIcon, allMeta);
  if (!activeColId && !activeAccId) {
    const chk = el("span", "", "menu-check");
    chk.append(icon(ICONS.check, 15));
    allAccBtn.append(chk);
  }
  allAccBtn.addEventListener("click", async () => {
    accountMenuOpen = false;
    menu.remove(); // close at once, the new account may take a moment to draw
    if (activeColId || activeAccId) {
      await updateSettings({ active_collection_id: "", active_account_id: "" });
    }
    await draw();
  });
  menu.append(allAccBtn);

  for (const acc of accounts) {
    const row = el("button", "", "menu-account-row");
    row.type = "button";
    const labelWrap = el("span", "", "menu-account-label-stack");
    labelWrap.append(el("span", acc.name || "Compte", "menu-account-label"));
    if (acc.email) {
      labelWrap.append(el("span", acc.email, "menu-account-sub"));
    } else if (!acc.unlocked) {
      labelWrap.append(el("span", "Verrouillé · cliquer pour ouvrir", "menu-account-sub"));
    }
    row.append(accountAvatarNode(acc, "md"), labelWrap);
    if (!acc.unlocked) {
      const lockMark = el("span", "", "menu-lock-mark");
      lockMark.title = "Compte verrouillé";
      lockMark.append(icon(ICONS.lock, 13));
      row.append(lockMark);
    } else if (!activeColId && activeAccId === acc.id) {
      const chk = el("span", "", "menu-check");
      chk.append(icon(ICONS.check, 15));
      row.append(chk);
    }
    row.addEventListener("click", async () => {
      accountMenuOpen = false;
      menu.remove(); // close at once, the new account may take a moment to draw
      if (!acc.unlocked) {
        closeTopModals();
        await requestUnlockAccount(acc);
        return;
      }
      await updateSettings({ active_collection_id: "", active_account_id: acc.id });
      navSection = "all";
      activeView = "item";
      await draw();
    });
    menu.append(row);
  }

  const addAccBtn = el("button", "", "menu-account-row menu-add-account");
  addAccBtn.type = "button";
  const addIc = el("span", "", "menu-all-icon");
  addIc.append(icon(ICONS.plus, 14));
  addAccBtn.append(addIc, el("span", "Ajouter ou rejoindre un compte…", "menu-account-label"));
  addAccBtn.addEventListener("click", () => {
    closeTopModals();
    addAccountTab = "create";
    addAccountModalOpen = true;
    draw().catch(() => {});
  });
  menu.append(addAccBtn);

  if (cols.length) {
    menu.append(el("div", "", "menu-sep"));
    menu.append(el("div", "Collections", "menu-section-title"));
    for (const col of cols) {
      const colRow = el("button", "", "menu-account-row");
      colRow.type = "button";
      const colIc = el("span", "", "profile-avatar profile-avatar-sm pav-indigo");
      colIc.append(icon(ICONS.collection, 12));
      const labelWrap = el("span", "", "menu-account-label-stack");
      labelWrap.append(
        el("span", col.name, "menu-account-label"),
        el("span", `${(col.vault_ids || []).length} coffre(s)`, "menu-account-sub"),
      );
      colRow.append(colIc, labelWrap);
      if (activeColId === col.id) {
        const chk = el("span", "", "menu-check");
        chk.append(icon(ICONS.check, 15));
        colRow.append(chk);
      }
      colRow.addEventListener("click", async () => {
        accountMenuOpen = false;
        menu.remove(); // close at once, the new account may take a moment to draw
        await updateSettings({ active_collection_id: col.id, active_account_id: "" });
        navSection = "all";
        activeView = "item";
        await draw();
      });
      menu.append(colRow);
    }
  }

  menu.append(el("div", "", "menu-sep"));

  /** @param {string} label @param {string} kbd @param {() => void} onClick */
  function addEntry(label, kbd, onClick) {
    const btn = el("button", "", "menu-entry");
    btn.type = "button";
    btn.append(el("span", label));
    if (kbd) btn.append(el("span", kbd, "menu-kbd"));
    btn.addEventListener("click", () => {
      accountMenuOpen = false;
      onClick();
    });
    menu.append(btn);
  }

  addEntry("Profil…", "", () => {
    closeTopModals();
    profileModalOpen = true;
    draw().catch(() => {});
  });
  addEntry("Créer une collection…", "", () => {
    openCollectionsModal("");
  });
  addEntry("Gérer les comptes…", "", () => {
    closeTopModals();
    accountsModalOpen = true;
    draw().catch(() => {});
  });
  addEntry("Configurer un autre appareil…", "", () => {
    openPairDeviceModal(activeAccId).catch(() => {});
  });
  menu.append(el("div", "", "menu-sep"));
  addEntry("Réglages…", "⌘,", () => {
    closeTopModals();
    settingsOpen = true;
    draw().catch(() => {});
  });
  addEntry(unlockedAccounts.length > 1 ? "Tout verrouiller" : "Verrouiller", "⇧⌘L", () => {
    lockNow().catch(() => {});
  });

  /* Keep vaults referenced for future actions */
  void vaults;
  const triggerRect = document.querySelector(".account-trigger")?.getBoundingClientRect();
  if (triggerRect) {
    menu.style.top = `${Math.round(triggerRect.bottom + 6)}px`;
  }
  app?.append(menu);
}

/** @param {any} status */
function drawProfileModal(status) {
  const settings = status.settings || currentSettings || {};
  const backdrop = el("div", "", "modal-backdrop");
  wireBackdropDismiss(backdrop, () => {
    profileModalOpen = false;
    draw().catch(() => {});
  });

  const modal = el("form", "", "compact-modal");
  modal.addEventListener("click", (event) => event.stopPropagation());

  const head = el("div", "", "compact-modal-head");
  head.append(el("h2", "Profil"));
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", () => {
    profileModalOpen = false;
    draw().catch(() => {});
  });
  head.append(closeBtn);

  let selectedColor = settings.profile_color || "blue";

  const previewRow = el("div", "", "profile-preview-row");
  const avatarHolder = el("div", "");
  const nameInput = document.createElement("input");
  nameInput.className = "input";
  nameInput.value = settings.profile_name || "Compte personnel";
  nameInput.placeholder = "Votre nom ou nom du profil";

  const emailInput = document.createElement("input");
  emailInput.className = "input";
  emailInput.type = "email";
  emailInput.value = settings.profile_email || "";
  emailInput.placeholder = "nom@exemple.fr (utilisé pour préremplir les identifiants)";

  function refreshPreview() {
    avatarHolder.replaceChildren(
      profileAvatarNode(
        { profile_name: nameInput.value.trim() || "Compte personnel", profile_color: selectedColor },
        "lg",
      ),
    );
  }
  refreshPreview();
  nameInput.addEventListener("input", refreshPreview);

  const previewMeta = el("div", "", "profile-preview-meta");
  previewMeta.append(
    el("strong", "Profil local LocalVault"),
    el("span", "Stocké uniquement sur cet appareil, jamais envoyé en ligne.", "sec-note"),
  );
  previewRow.append(avatarHolder, previewMeta);

  const nameField = el("label", "", "field-group");
  nameField.append(el("span", "Nom affiché", "field-label"), nameInput);

  const emailField = el("label", "", "field-group");
  emailField.append(el("span", "E-mail par défaut", "field-label"), emailInput);

  const colorField = el("div", "", "field-group");
  colorField.append(el("span", "Couleur d'avatar", "field-label"));
  const swatches = el("div", "", "color-swatches");
  const colors = [
    ["blue", "Bleu"],
    ["indigo", "Indigo"],
    ["emerald", "Vert"],
    ["amber", "Ambre"],
    ["rose", "Rose"],
    ["slate", "Ardoise"],
  ];
  for (const [key, label] of colors) {
    const sw = el("button", "", `color-swatch pav-${key}${selectedColor === key ? " active" : ""}`);
    sw.type = "button";
    sw.title = label;
    sw.setAttribute("aria-label", label);
    sw.addEventListener("click", () => {
      selectedColor = key;
      for (const child of Array.from(swatches.children)) child.classList.remove("active");
      sw.classList.add("active");
      refreshPreview();
    });
    swatches.append(sw);
  }
  colorField.append(swatches);

  const foot = el("div", "", "compact-modal-foot");
  const cancelBtn = el("button", "Annuler", "btn btn-secondary");
  cancelBtn.type = "button";
  cancelBtn.addEventListener("click", () => {
    profileModalOpen = false;
    draw().catch(() => {});
  });
  const saveBtn = el("button", "Enregistrer", "btn btn-primary");
  saveBtn.type = "submit";
  foot.append(cancelBtn, saveBtn);

  modal.addEventListener("submit", async (event) => {
    event.preventDefault();
    await updateSettings({
      profile_name: nameInput.value.trim() || "Compte personnel",
      profile_email: emailInput.value.trim(),
      profile_color: selectedColor,
    });
    profileModalOpen = false;
    showToast("Profil mis à jour.");
    await draw();
  });

  modal.append(head, previewRow, nameField, emailField, colorField);
  const hasFavoriteIdentity = cachedAllItems.some(
    (item) => item.kind === "identity" && item.favorite,
  );
  if (!hasFavoriteIdentity) {
    const idBox = el("div", "", "profile-identity-callout");
    const idCopy = el("div", "", "profile-identity-copy");
    idCopy.append(
      el("strong", "Fiche d'identité favorite"),
      el(
        "span",
        "Créez votre fiche d'identité en favori pour la retrouver d'entrée dans le navigateur et remplir vos formulaires.",
        "sec-note",
      ),
    );
    const idBtn = el("button", "Configurer", "btn btn-secondary");
    idBtn.type = "button";
    idBtn.addEventListener("click", () => {
      profileModalOpen = false;
      ownerOnboardingOpen = true;
      draw().catch(() => {});
    });
    idBox.append(idCopy, idBtn);
    modal.append(idBox);
  }
  modal.append(foot);
  backdrop.append(modal);
  app?.append(backdrop);
  window.setTimeout(() => nameInput.focus(), 0);
}

/**
 * First-run (and on-demand) owner identity onboarding:
 * updates profile settings and creates a favorite Identity item in the Personal vault.
 * @param {any} status
 * @param {any} personalVault
 */
function drawOwnerOnboardingModal(status, personalVault) {
  const settings = status.settings || currentSettings || {};
  const backdrop = el("div", "", "modal-backdrop");
  wireBackdropDismiss(backdrop, () => {
    ownerOnboardingOpen = false;
    draw().catch(() => {});
  });

  const modal = el("form", "", "compact-modal onboarding-modal");
  modal.addEventListener("click", (event) => event.stopPropagation());

  const head = el("div", "", "compact-modal-head");
  const headText = el("div", "");
  headText.append(
    el("h2", "Votre fiche d'identité"),
    el(
      "p",
      "Enregistrée en favori dans votre coffre Personnel pour apparaître d'entrée sur Mac, iPhone et navigateur.",
      "sec-note",
    ),
  );
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", () => {
    ownerOnboardingOpen = false;
    draw().catch(() => {});
  });
  head.append(headText, closeBtn);

  /** @param {string} label @param {string} placeholder @param {string} [type] @param {string} [initial] */
  function makeInputField(label, placeholder, type = "text", initial = "") {
    const field = el("label", "", "field-group");
    const input = document.createElement("input");
    input.className = "input";
    input.type = type;
    input.placeholder = placeholder;
    input.value = initial;
    field.append(el("span", label, "field-label"), input);
    return { field, input };
  }

  const existingParts = String(settings.profile_name || "")
    .trim()
    .split(/\s+/)
    .filter((p) => p && p !== "LocalVault");
  const firstName = makeInputField("Prénom", "Camille", "text", existingParts[0] || "");
  const lastName = makeInputField("Nom", "Martin", "text", existingParts.slice(1).join(" "));
  const initialsField = makeInputField("Initiales", "CM", "text", "");

  let initialsTouched = false;
  function syncInitials() {
    if (initialsTouched) return;
    const f = firstName.input.value.trim();
    const l = lastName.input.value.trim();
    initialsField.input.value = `${f ? f[0] : ""}${l ? l[0] : ""}`.toUpperCase();
  }
  syncInitials();
  firstName.input.addEventListener("input", syncInitials);
  lastName.input.addEventListener("input", syncInitials);
  initialsField.input.addEventListener("input", () => {
    initialsTouched = initialsField.input.value.trim().length > 0;
  });

  const genderField = el("label", "", "field-group");
  const genderSelect = document.createElement("select");
  genderSelect.className = "input";
  for (const [val, label] of [
    ["", "Non précisé"],
    ["Masculin", "Masculin"],
    ["Féminin", "Féminin"],
    ["Autre", "Autre"],
  ]) {
    const opt = document.createElement("option");
    opt.value = val;
    opt.textContent = label;
    genderSelect.append(opt);
  }
  genderField.append(el("span", "Sexe (optionnel)", "field-label"), genderSelect);

  const birthDate = makeInputField("Date de naissance", "JJ/MM/AAAA", "text", "");
  const email = makeInputField("E-mail", "camille@exemple.fr", "email", settings.profile_email || "");
  const phone = makeInputField("Téléphone", "+33 6 00 00 00 00", "tel", "");
  const org = makeInputField("Organisation", "Mon entreprise", "text", "");
  const address = makeInputField("Adresse", "10 rue de l'Exemple, 75001 Paris", "text", "");

  const grid = el("div", "", "onboarding-grid");
  grid.append(
    firstName.field,
    lastName.field,
    initialsField.field,
    genderField,
    birthDate.field,
    email.field,
    phone.field,
    org.field,
  );

  const errorEl = el("p", "", "gate-error");
  errorEl.hidden = true;

  const foot = el("div", "", "compact-modal-foot");
  const skipBtn = el("button", "Passer", "btn btn-secondary");
  skipBtn.type = "button";
  skipBtn.addEventListener("click", () => {
    ownerOnboardingOpen = false;
    draw().catch(() => {});
  });
  const saveBtn = el("button", "Enregistrer dans les favoris", "btn btn-primary");
  saveBtn.type = "submit";
  foot.append(skipBtn, saveBtn);

  modal.addEventListener("submit", async (event) => {
    event.preventDefault();
    errorEl.hidden = true;
    const f = firstName.input.value.trim();
    const l = lastName.input.value.trim();
    const em = email.input.value.trim();
    const fullName = [f, l].filter(Boolean).join(" ");
    if (!fullName && !em) {
      errorEl.textContent = "Renseignez au moins votre prénom/nom ou votre e-mail, ou cliquez sur Passer.";
      errorEl.hidden = false;
      firstName.input.focus();
      return;
    }

    saveBtn.disabled = true;
    saveBtn.textContent = "Enregistrement…";
    try {
      const customFields = [];
      if (f) customFields.push({ name: "Prénom", value: f, kind: "text", section: "Identification" });
      if (initialsField.input.value.trim()) {
        customFields.push({
          name: "Initiales",
          value: initialsField.input.value.trim(),
          kind: "text",
          section: "Identification",
        });
      }
      if (l) customFields.push({ name: "Nom", value: l, kind: "text", section: "Identification" });
      if (genderSelect.value) {
        customFields.push({
          name: "Sexe",
          value: genderSelect.value,
          kind: "text",
          section: "Identification",
        });
      }
      if (birthDate.input.value.trim()) {
        customFields.push({
          name: "Date de naissance",
          value: birthDate.input.value.trim(),
          kind: "date",
          section: "Identification",
        });
      }
      if (org.input.value.trim()) {
        customFields.push({
          name: "Organisation",
          value: org.input.value.trim(),
          kind: "text",
          section: "Identification",
        });
      }
      if (em) customFields.push({ name: "E-mail", value: em, kind: "email", section: "Coordonnées" });
      if (phone.input.value.trim()) {
        customFields.push({
          name: "Téléphone",
          value: phone.input.value.trim(),
          kind: "phone",
          section: "Coordonnées",
        });
      }
      if (address.input.value.trim()) {
        customFields.push({
          name: "Adresse",
          value: address.input.value.trim(),
          kind: "text",
          section: "Coordonnées",
        });
      }

      if (fullName || em) {
        await updateSettings({
          profile_name: fullName || settings.profile_name || "Compte personnel",
          profile_email: em || settings.profile_email || "",
        });
      }

      const saved = await api({
        cmd: "put_item",
        vault_id: personalVault.id,
        item: {
          id: null,
          kind: "identity",
          title: fullName || em,
          urls: [],
          username: em,
          password: "",
          totp_uri: null,
          notes: "",
          custom_fields: customFields,
          tags: [],
          favorite: true,
        },
      });
      ownerOnboardingOpen = false;
      navSection = "favorites";
      selectedItem = saved?.id || "";
      showToast("Fiche d'identité ajoutée aux favoris.");
      await draw();
    } catch (err) {
      errorEl.textContent = errorMessage(err);
      errorEl.hidden = false;
      saveBtn.disabled = false;
      saveBtn.textContent = "Enregistrer dans les favoris";
    }
  });

  modal.append(head, grid, address.field, errorEl, foot);
  backdrop.append(modal);
  app?.append(backdrop);
  window.setTimeout(() => firstName.input.focus(), 0);
}

/**
 * 1Password-style Collections modal (2 columns)
 * @param {any} status
 * @param {any[]} vaults
 */
function drawCollectionsModal(status, vaults) {
  const settings = status.settings || currentSettings || {};
  const cols = Array.isArray(settings.collections) ? settings.collections : [];
  if (!collectionDraft) {
    collectionDraft = {
      id: `col-${Date.now().toString(36)}`,
      name: "",
      vault_ids: [],
      include_new_vaults: false,
      isNew: true,
    };
  }
  const draft = collectionDraft;

  const backdrop = el("div", "", "modal-backdrop");
  wireBackdropDismiss(backdrop, () => {
    collectionsModalOpen = false;
    collectionDraft = null;
    draw().catch(() => {});
  });

  const modal = el("div", "", "collections-modal");
  modal.addEventListener("click", (event) => event.stopPropagation());

  const topbar = el("div", "", "collections-topbar");
  topbar.append(el("h2", "Collections"));
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", () => {
    collectionsModalOpen = false;
    collectionDraft = null;
    draw().catch(() => {});
  });
  topbar.append(closeBtn);

  const grid = el("div", "", "collections-grid");

  /* Left column */
  const left = el("aside", "", "collections-sidebar");
  const newColBtn = el("button", "", "btn btn-secondary collections-new-btn");
  newColBtn.type = "button";
  newColBtn.append(icon(ICONS.plus, 14), el("span", "Nouvelle collection"));
  newColBtn.addEventListener("click", () => {
    collectionDraft = {
      id: `col-${Date.now().toString(36)}`,
      name: "",
      vault_ids: [],
      include_new_vaults: false,
      isNew: true,
    };
    draw().catch(() => {});
  });
  left.append(newColBtn);

  if (cols.length) {
    const colList = el("div", "", "collections-list");
    for (const col of cols) {
      const btn = el("button", "", `collections-list-item${!draft.isNew && draft.id === col.id ? " active" : ""}`);
      btn.type = "button";
      const ic = el("span", "", "collections-item-ic");
      ic.append(icon(ICONS.collection, 14));
      btn.append(ic, el("span", col.name, "collections-item-name"), el("span", String((col.vault_ids || []).length), "nav-count"));
      btn.addEventListener("click", () => {
        collectionDraft = {
          id: col.id,
          name: col.name,
          vault_ids: [...(col.vault_ids || [])],
          include_new_vaults: Boolean(col.include_new_vaults),
          isNew: false,
        };
        draw().catch(() => {});
      });
      colList.append(btn);
    }
    left.append(colList);
  }
  left.append(
    el("p", "Utilisez les collections pour regrouper et organiser les coffres associés.", "collections-help"),
  );

  /* Right column */
  const right = el("form", "", "collections-editor");

  const nameLabel = el("label", "", "collections-field");
  nameLabel.append(el("span", "Nom de la collection", "collections-section-title"));
  const nameInput = document.createElement("input");
  nameInput.className = "input";
  nameInput.placeholder = "Nommez votre collection";
  nameInput.value = draft.name;
  nameLabel.append(nameInput);

  const treeSection = el("div", "", "collections-tree");
  treeSection.append(el("span", "Comptes et coffres-forts", "collections-section-title"));

  const allVaultIds = vaults.map((/** @type {any} */ v) => v.id);
  const selectedSet = new Set(draft.vault_ids);

  const parentRow = document.createElement("label");
  parentRow.className = "collections-tree-parent";
  const parentChk = document.createElement("input");
  parentChk.type = "checkbox";
  const allChecked = allVaultIds.length > 0 && allVaultIds.every((id) => selectedSet.has(id));
  const someChecked = allVaultIds.some((id) => selectedSet.has(id));
  parentChk.checked = allChecked;
  parentChk.indeterminate = !allChecked && someChecked;
  parentChk.addEventListener("change", () => {
    draft.vault_ids = parentChk.checked ? [...allVaultIds] : [];
    draw().catch(() => {});
  });
  parentRow.append(
    parentChk,
    profileAvatarNode(settings, "sm"),
    el("span", settings.profile_name || "Compte personnel", "collections-parent-name"),
  );
  treeSection.append(parentRow);

  const childrenWrap = el("div", "", "collections-tree-children");
  for (const vault of vaults) {
    const isPersonal = vault.kind === "personal";
    const row = document.createElement("label");
    row.className = "collections-vault-row";
    const chk = document.createElement("input");
    chk.type = "checkbox";
    chk.checked = selectedSet.has(vault.id);
    chk.addEventListener("change", () => {
      if (chk.checked) {
        if (!draft.vault_ids.includes(vault.id)) draft.vault_ids.push(vault.id);
      } else {
        draft.vault_ids = draft.vault_ids.filter((id) => id !== vault.id);
      }
      draw().catch(() => {});
    });
    row.append(chk, vaultIconNode(vault, 18), el("span", vault.name, "collections-vault-name"));
    if (!isPersonal) {
      const sh = el("span", "", "nav-shared-mark");
      sh.append(icon(ICONS.users, 13));
      row.append(sh);
    }
    childrenWrap.append(row);
  }
  treeSection.append(childrenWrap);

  const includeNewRow = createSwitchRow(
    "Inclure les nouveaux coffres",
    "",
    Boolean(draft.include_new_vaults),
    { plain: true },
  );
  includeNewRow.row.classList.add("collections-include-row");
  includeNewRow.input.addEventListener("change", () => {
    draft.include_new_vaults = includeNewRow.input.checked;
  });

  const foot = el("div", "", "collections-foot");
  const footLeft = el("div", "");
  if (!draft.isNew) {
    const delBtn = el("button", "Supprimer", "btn btn-danger btn-sm");
    delBtn.type = "button";
    delBtn.addEventListener("click", async () => {
      const nextCols = cols.filter((/** @type {any} */ c) => c.id !== draft.id);
      const nextActive = settings.active_collection_id === draft.id ? "" : settings.active_collection_id;
      await updateSettings({ collections: nextCols, active_collection_id: nextActive });
      collectionDraft = null;
      showToast("Collection supprimée.");
      await draw();
    });
    footLeft.append(delBtn);
  }

  const footRight = el("div", "", "actions-row");
  const cancelBtn = el("button", "Annuler", "btn btn-secondary");
  cancelBtn.type = "button";
  cancelBtn.addEventListener("click", () => {
    collectionsModalOpen = false;
    collectionDraft = null;
    draw().catch(() => {});
  });
  const saveBtn = el("button", "Enregistrer", "btn btn-primary");
  saveBtn.type = "submit";
  saveBtn.disabled = !draft.name.trim();

  nameInput.addEventListener("input", () => {
    draft.name = nameInput.value;
    saveBtn.disabled = !draft.name.trim();
  });

  footRight.append(cancelBtn, saveBtn);
  foot.append(footLeft, footRight);

  right.addEventListener("submit", async (event) => {
    event.preventDefault();
    const cleanName = draft.name.trim();
    if (!cleanName) return;
    const savedCol = {
      id: draft.id,
      name: cleanName,
      vault_ids: [...draft.vault_ids],
      include_new_vaults: Boolean(draft.include_new_vaults),
    };
    const nextCols = draft.isNew
      ? [...cols, savedCol]
      : cols.map((/** @type {any} */ c) => (c.id === savedCol.id ? savedCol : c));
    await updateSettings({ collections: nextCols, active_collection_id: savedCol.id });
    collectionsModalOpen = false;
    collectionDraft = null;
    navSection = "all";
    activeView = "item";
    showToast(draft.isNew ? `Collection « ${cleanName} » créée.` : `Collection « ${cleanName} » mise à jour.`);
    await draw();
  });

  right.append(nameLabel, treeSection, includeNewRow.row, foot);
  grid.append(left, right);
  modal.append(topbar, grid);
  backdrop.append(modal);
  app?.append(backdrop);
  if (draft.isNew && !draft.name) {
    window.setTimeout(() => nameInput.focus(), 0);
  }
}

/**
 * @param {any} status
 * @param {any[]} vaults
 * @param {any[]} allItems
 */
function drawAccountsModal(status, vaults, allItems) {
  const accounts = Array.isArray(status.accounts) ? status.accounts : [];
  const backdrop = el("div", "", "modal-backdrop");
  wireBackdropDismiss(backdrop, () => {
    accountsModalOpen = false;
    draw().catch(() => {});
  });

  const modal = el("div", "", "compact-modal compact-modal-wide");
  modal.addEventListener("click", (event) => event.stopPropagation());

  const head = el("div", "", "compact-modal-head");
  head.append(el("h2", "Gérer les comptes"));
  const headRight = el("div", "", "actions-row");
  const addBtn = el("button", "+ Ajouter / rejoindre un compte", "btn btn-primary btn-sm");
  addBtn.type = "button";
  addBtn.addEventListener("click", () => {
    accountsModalOpen = false;
    addAccountTab = "create";
    addAccountModalOpen = true;
    draw().catch(() => {});
  });
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", () => {
    accountsModalOpen = false;
    draw().catch(() => {});
  });
  headRight.append(addBtn, closeBtn);
  head.append(headRight);

  const accountsList = el("div", "", "accounts-list-stack");
  for (const acc of accounts) {
    const accVaults = vaults.filter((/** @type {any} */ v) => v.account_id === acc.id);
    const accItems = allItems.filter((/** @type {any} */ it) => it.account_id === acc.id);
    const card = el("div", "", "account-summary-card");
    const top = el("div", "", "account-summary-top");
    top.append(accountAvatarNode(acc, "lg"));
    const info = el("div", "", "account-summary-info");
    const stateLabel = acc.unlocked
      ? `${accVaults.length} coffre(s) · ${accItems.length} élément(s)`
      : "Verrouillé";
    info.append(
      el("strong", acc.name || "Compte"),
      el("span", acc.email || "Coffre chiffré local", "sec-note"),
      el("span", stateLabel, "account-summary-stats"),
    );

    const rowActs = el("div", "", "actions-row");
    if (acc.unlocked) {
      const shareAccBtn = el("button", "Partager ce compte (QR)", "btn btn-secondary btn-sm");
      shareAccBtn.type = "button";
      shareAccBtn.title = "Afficher le QR / code pour donner accès à tout ce compte sur un autre appareil";
      shareAccBtn.addEventListener("click", () => {
        openPairDeviceModal(acc.id).catch(() => {});
      });
      rowActs.append(shareAccBtn);

    } else {
      const unlockBtn = el("button", "Déverrouiller", "btn btn-primary btn-sm");
      unlockBtn.type = "button";
      unlockBtn.addEventListener("click", () => {
        accountsModalOpen = false;
        requestUnlockAccount(acc).catch(() => {});
      });
      rowActs.append(unlockBtn);
    }

    if (acc.id === "primary") {
      const editProfileBtn = el("button", "Profil", "btn btn-secondary btn-sm");
      editProfileBtn.type = "button";
      editProfileBtn.addEventListener("click", () => {
        accountsModalOpen = false;
        profileModalOpen = true;
        draw().catch(() => {});
      });
      rowActs.append(editProfileBtn);
    } else {
      const removeBtn = el("button", "Retirer", "btn btn-danger btn-sm");
      removeBtn.type = "button";
      removeBtn.title = "Retirer ce compte de la liste (le fichier chiffré sur disque reste conservé)";
      removeBtn.addEventListener("click", async () => {
        try {
          await api({ cmd: "remove_account", account_id: acc.id });
          showToast(`Compte « ${acc.name} » retiré de l'application.`);
          await draw();
        } catch (error) {
          showToast(errorMessage(error));
        }
      });
      rowActs.append(removeBtn);
    }

    top.append(info, rowActs);
    card.append(top, el("pre", acc.path || "~/.localvault/vault.db", "code-block"));
    accountsList.append(card);
  }

  const quickActions = el("div", "", "accounts-actions-grid");
  const actionSpecs = [
    {
      title: "Partager un coffre précis",
      desc: "Partager un coffre (jamais Personnel) et révoquer l'accès à tout moment.",
      ic: ICONS.share,
      onClick: () => {
        accountsModalOpen = false;
        activeView = "share";
        draw().catch(() => {});
      },
    },
    {
      title: "Code de récupération",
      desc: status.has_recovery_code ? "Code actif · régénérer ou révoquer." : "Créer un code d'urgence 160 bits.",
      ic: ICONS.key,
      onClick: () => {
        accountsModalOpen = false;
        recoveryModalOpen = true;
        draw().catch(() => {});
      },
    },
    {
      title: "Importer des mots de passe",
      desc: "Chrome, Safari, Apple Mots de passe, Firefox, 1Password, Bitwarden…",
      ic: ICONS.importIcon,
      onClick: () => {
        accountsModalOpen = false;
        activeView = "import";
        draw().catch(() => {});
      },
    },
  ];
  for (const act of actionSpecs) {
    const btn = el("button", "", "accounts-action-tile");
    btn.type = "button";
    const ic = el("span", "", "accounts-action-ic");
    ic.append(icon(act.ic, 16));
    const txt = el("span", "", "accounts-action-copy");
    txt.append(el("strong", act.title), el("span", act.desc));
    btn.append(ic, txt, icon(ICONS.chevronRight, 14));
    btn.addEventListener("click", act.onClick);
    quickActions.append(btn);
  }

  modal.append(head, accountsList, quickActions);
  backdrop.append(modal);
  app?.append(backdrop);
}

/**
 * Add or join a secondary account modal
 */
function drawAddAccountModal() {
  const backdrop = el("div", "", "modal-backdrop");
  wireBackdropDismiss(backdrop, () => {
    addAccountModalOpen = false;
    draw().catch(() => {});
  });

  const isCreate = addAccountTab === "create";
  const modal = el("form", "", `compact-modal${isCreate ? " add-account-onboarding-modal" : ""}`);
  modal.addEventListener("click", (event) => event.stopPropagation());

  const head = el("div", "", "compact-modal-head");
  head.append(el("h2", "Ajouter un compte"));
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", () => {
    addAccountModalOpen = false;
    draw().catch(() => {});
  });
  head.append(closeBtn);

  const modeSeg = el("div", "", "segmented");
  const createTabBtn = el("button", "Créer un compte local");
  createTabBtn.type = "button";
  if (isCreate) createTabBtn.classList.add("active");
  const joinTabBtn = el("button", "Rejoindre un compte partagé");
  joinTabBtn.type = "button";
  if (!isCreate) joinTabBtn.classList.add("active");
  createTabBtn.addEventListener("click", () => {
    addAccountTab = "create";
    draw().catch(() => {});
  });
  joinTabBtn.addEventListener("click", () => {
    addAccountTab = "join";
    draw().catch(() => {});
  });
  modeSeg.append(createTabBtn, joinTabBtn);

  const hint = el(
    "p",
    isCreate
      ? "Crée un compte isolé avec sa propre base chiffrée, sa clé de secours PDF et son propre dossier Drive de synchro (partageable à distance)."
      : "Rejoignez un compte existant (par exemple celui d'une entreprise ou d'un partenaire) en collant le code d'appairage affiché dans « Configurer un autre appareil » sur l'autre appareil.",
    "section-desc",
  );

  const nameInput = document.createElement("input");
  nameInput.className = "input";
  nameInput.required = true;
  nameInput.placeholder = isCreate ? "Ex. Entreprise, Équipe, Perso 2…" : "Ex. Compte Équipe…";

  const emailInput = document.createElement("input");
  emailInput.type = "email";
  emailInput.className = "input";
  emailInput.required = isCreate;
  emailInput.placeholder = isCreate ? "equipe@exemple.fr" : "contact@exemple.fr (optionnel)";
  const emailHint = el(
    "p",
    "Utilisée localement et inscrite sur le Kit d'urgence PDF du compte. Aucun e-mail envoyé.",
    "field-hint",
  );

  const colors = ["indigo", "emerald", "amber", "rose", "blue", "slate"];
  let chosenColor = isCreate ? "indigo" : "emerald";
  const swatches = el("div", "", "color-swatches");
  for (const col of colors) {
    const sw = el("button", "", `color-swatch pav-${col}${col === chosenColor ? " active" : ""}`);
    sw.type = "button";
    sw.setAttribute("aria-label", col);
    sw.addEventListener("click", () => {
      chosenColor = col;
      for (const node of Array.from(swatches.querySelectorAll(".color-swatch"))) {
        node.classList.remove("active");
      }
      sw.classList.add("active");
    });
    swatches.append(sw);
  }

  /** @type {HTMLTextAreaElement | null} */
  let payloadArea = null;
  if (!isCreate) {
    payloadArea = document.createElement("textarea");
    payloadArea.className = "input input-mono";
    payloadArea.rows = 3;
    payloadArea.required = true;
    payloadArea.placeholder = "Coller le code d'appairage du compte à rejoindre…";
  }

  const passCtrl = createPasswordInputWithEye({
    placeholder: isCreate
      ? "Choisir un mot de passe solide (12+ caractères)"
      : "Mot de passe local (8 caractères min.)",
    autocomplete: "new-password",
    ariaLabel: "Mot de passe",
  });
  passCtrl.input.required = true;
  passCtrl.input.minLength = isCreate ? 12 : 8;

  const confirmCtrl = createPasswordInputWithEye({
    placeholder: "Répéter le mot de passe",
    autocomplete: "new-password",
    ariaLabel: "Confirmer le mot de passe",
  });
  const strengthBlock = createMasterPasswordStrengthBlock({ showMatch: true });
  const bioUi = getBiometricUi();

  const touchLabel = el("label", "", "check-inline");
  const touchCheck = document.createElement("input");
  touchCheck.type = "checkbox";
  touchCheck.checked = bioUi.supported;
  touchLabel.append(touchCheck, el("span", `Mémoriser avec ${bioUi.longLabel}`));
  if (!bioUi.supported) {
    touchLabel.hidden = true;
  }

  const errNode = el("p", "", "gate-error");
  errNode.hidden = true;

  const foot = el("div", "", "modal-foot");
  const cancelBtn = el("button", "Annuler", "btn btn-secondary");
  cancelBtn.type = "button";
  cancelBtn.addEventListener("click", () => {
    addAccountModalOpen = false;
    draw().catch(() => {});
  });
  const submitBtn = el(
    "button",
    isCreate ? "Créer et sécuriser le compte →" : "Rejoindre et synchroniser",
    "btn btn-primary",
  );
  submitBtn.type = "submit";
  foot.append(cancelBtn, submitBtn);

  function updateCreateValidation() {
    if (!isCreate) return;
    const nameOk = nameInput.value.trim().length > 0;
    const emailVal = emailInput.value.trim();
    const emailOk = isValidLocalEmail(emailVal);
    if (emailVal.length > 0 && !emailOk) {
      emailHint.textContent = "Format d'adresse e-mail invalide (ex. nom@domaine.fr).";
      emailHint.className = "field-hint is-error";
    } else if (emailOk) {
      emailHint.textContent = "Adresse valide (stockée localement et sur le Kit d'urgence PDF).";
      emailHint.className = "field-hint is-ok";
    } else {
      emailHint.textContent =
        "Utilisée localement et inscrite sur le Kit d'urgence PDF du compte. Aucun e-mail envoyé.";
      emailHint.className = "field-hint";
    }

    const confirmVal = confirmCtrl.input.value;
    strengthBlock.update(passCtrl.input.value, confirmVal);
    const pwSolid = isSolidMasterPassword(passCtrl.input.value);
    const matches = passCtrl.input.value.length > 0 && passCtrl.input.value === confirmVal;
    submitBtn.disabled = !nameOk || !emailOk || !pwSolid || !matches;
  }

  if (isCreate) {
    nameInput.addEventListener("input", updateCreateValidation);
    emailInput.addEventListener("input", updateCreateValidation);
    passCtrl.input.addEventListener("input", updateCreateValidation);
    confirmCtrl.input.addEventListener("input", updateCreateValidation);
    updateCreateValidation();
  }

  modal.addEventListener("submit", async (event) => {
    event.preventDefault();
    errNode.hidden = true;
    const trimmedName = nameInput.value.trim();
    const trimmedEmail = emailInput.value.trim();

    if (isCreate) {
      if (!trimmedName) {
        errNode.textContent = "Le nom du compte est requis.";
        errNode.hidden = false;
        nameInput.focus();
        return;
      }
      if (!isValidLocalEmail(trimmedEmail)) {
        errNode.textContent = "Saisissez une adresse e-mail valide.";
        errNode.hidden = false;
        emailInput.focus();
        return;
      }
      if (!isSolidMasterPassword(passCtrl.input.value)) {
        errNode.textContent =
          "Choisissez un mot de passe solide (12+ caractères, niveau Bon ou Fort).";
        errNode.hidden = false;
        passCtrl.input.focus();
        return;
      }
      if (passCtrl.input.value !== confirmCtrl.input.value) {
        errNode.textContent = "Les deux mots de passe doivent être identiques.";
        errNode.hidden = false;
        confirmCtrl.input.focus();
        return;
      }
    }

    submitBtn.disabled = true;
    submitBtn.textContent = isCreate ? "Création du compte…" : "Connexion…";
    try {
      if (isCreate) {
        const createdPassword = passCtrl.input.value;
        const res = await api({
          cmd: "add_account",
          name: trimmedName,
          email: trimmedEmail,
          color: chosenColor,
          password: createdPassword,
          remember_touch_id: bioUi.supported && touchCheck.checked,
        });
        const createdId = String(res?.created_account_id || "");
        passCtrl.input.value = "";
        confirmCtrl.input.value = "";
        addAccountModalOpen = false;
        navSection = "all";
        selectedVault = "";
        selectedItem = "";
        activeView = "item";
        if (createdId) {
          try {
            const rec = await api({
              cmd: "create_recovery_code",
              account_id: createdId,
              current_password: createdPassword,
            });
            securityOnboardingState = {
              step: 2,
              accountId: createdId,
              accountName: trimmedName,
              recoveryCode: String(rec?.code || ""),
              kitDownloaded: false,
              kitPath: "",
              confirmed: false,
              backupFolder: "",
            };
          } catch (_) {
            welcomeModalState = { accountName: trimmedName, qrMode: "download", showBrowsers: false };
            showToast(`Compte « ${trimmedName} » créé et ouvert.`);
          }
        } else {
          welcomeModalState = { accountName: trimmedName, qrMode: "download", showBrowsers: false };
          showToast(`Compte « ${trimmedName} » créé et ouvert.`);
        }
      } else {
        const res = await api({
          cmd: "join_account",
          name: trimmedName,
          email: trimmedEmail,
          color: chosenColor,
          password: passCtrl.input.value,
          payload: payloadArea?.value.trim() || "",
          remember_touch_id: bioUi.supported && touchCheck.checked,
        });
        addAccountModalOpen = false;
        navSection = "all";
        selectedVault = "";
        selectedItem = "";
        activeView = "item";
        welcomeModalState = { accountName: trimmedName, qrMode: "download", showBrowsers: false };
        showToast(
          `Compte « ${trimmedName} » rejoint (${res.applied_ops || 0} opération(s) synchronisée(s)).`,
        );
      }
      await draw();
    } catch (error) {
      errNode.textContent = errorMessage(error);
      errNode.hidden = false;
      submitBtn.textContent = isCreate ? "Créer et sécuriser le compte →" : "Rejoindre et synchroniser";
      if (isCreate) {
        updateCreateValidation();
      } else {
        submitBtn.disabled = false;
      }
    }
  });

  const body = el("div", "", "modal-form-stack");
  body.append(modeSeg);
  if (isCreate) {
    const stepsBar = el("div", "", "onboarding-steps");
    stepsBar.append(
      el("span", "1. Compte", "onboarding-step is-active"),
      el("span", "2. Kit d'urgence", "onboarding-step"),
      el("span", "3. Dossier Drive", "onboarding-step"),
    );
    body.append(stepsBar);
  }
  body.append(
    hint,
    el("label", "Nom du compte", "field-label"),
    nameInput,
    el("label", isCreate ? "Adresse e-mail" : "Email (optionnel)", "field-label"),
    emailInput,
  );
  if (isCreate) {
    body.append(emailHint);
  }
  body.append(el("label", "Couleur", "field-label"), swatches);
  if (payloadArea) {
    body.append(el("label", "Code d'appairage", "field-label"), payloadArea);
  }
  body.append(
    el("label", isCreate ? "Mot de passe" : "Mot de passe local", "field-label"),
    passCtrl.box,
  );
  if (isCreate) {
    body.append(
      strengthBlock.wrap,
      el("label", "Confirmer le mot de passe", "field-label"),
      confirmCtrl.box,
    );
  }
  body.append(touchLabel, errNode);

  modal.append(head, body, foot);
  backdrop.append(modal);
  app?.append(backdrop);
  window.setTimeout(() => nameInput.focus(), 0);
}

/**
 * Open the secondary account unlock modal with embedded macOS Touch ID when available,
 * or trigger the system biometric flow directly on platforms without embedded Touch ID.
 * @param {any} acc
 */
async function requestUnlockAccount(acc) {
  if (!acc) return;
  const bioUi = getBiometricUi();
  const useEmbedded = Boolean(
    currentStatus?.embedded_touch_id_available &&
      acc.touch_id &&
      acc.can_device_unlock &&
      currentStatus?.settings?.unlock_with_touch_id !== false,
  );
  if (useEmbedded) {
    unlockAccountId = acc.id;
    await draw();
    return;
  }
  if (bioUi.supported && acc.touch_id && acc.can_device_unlock) {
    if (unlockAccountTouchBusy) return;
    unlockAccountTouchBusy = true;
    try {
      await unlockApi({ cmd: "unlock_touch_id", account_id: acc.id, path: acc.path });
      unlockAccountId = "";
      await updateSettings({ active_account_id: acc.id, active_collection_id: "" });
      showToast(`Compte « ${acc.name} » déverrouillé.`);
      await draw();
      return;
    } catch {
      // Fallback to master password modal if user switched to password or biometric failed
    } finally {
      unlockAccountTouchBusy = false;
    }
  }
  unlockAccountId = acc.id;
  await draw();
}

/**
 * Unlock a locked secondary account modal
 * @param {any} acc
 */
function drawUnlockAccountModal(acc) {
  const closeModal = () => {
    teardownEmbeddedTouchId(true);
    unlockAccountId = "";
    // Closing the prompt the browser asked for answers it, so the browser stops waiting.
    if (browserUnlockRequest && browserUnlockRequest.accountId === acc.id) {
      api({ cmd: "browser_unlock_deny", request_id: browserUnlockRequest.requestId }).catch(() => {});
      clearBrowserUnlockRequest();
    }
    draw().catch(() => {});
  };

  const backdrop = el("div", "", "modal-backdrop");
  wireBackdropDismiss(backdrop, () => {
    closeModal();
  });

  const modal = el("form", "", "compact-modal");
  modal.addEventListener("click", (event) => event.stopPropagation());

  const head = el("div", "", "compact-modal-head");
  const titleWrap = el("div", "", "actions-row");
  titleWrap.append(accountAvatarNode(acc, "md"), el("h2", `Déverrouiller ${acc.name || "le compte"}`));
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", closeModal);
  head.append(titleWrap, closeBtn);

  const body = el("div", "", "modal-form-stack");
  if (browserUnlockRequest && !browserUnlockRequest.needsVerify && browserUnlockRequest.accountId === acc.id) {
    body.append(el("p", "Votre navigateur attend ce déverrouillage pour ouvrir LocalVault.", "gate-browser-note"));
  }
  const errNode = el("p", "", "gate-error");
  errNode.hidden = true;

  const bioUi = getBiometricUi();
  const useEmbedded = Boolean(
    currentStatus?.embedded_touch_id_available &&
      acc.touch_id &&
      acc.can_device_unlock &&
      currentStatus?.settings?.unlock_with_touch_id !== false,
  );

  /** @type {HTMLElement | null} */
  let embeddedPanel = null;
  /** @type {HTMLButtonElement | null} */
  let embeddedSlot = null;
  /** @type {HTMLElement | null} */
  let embeddedCaption = null;
  /** @type {HTMLButtonElement | null} */
  let fallbackTouchBtn = null;

  if (bioUi.supported && acc.touch_id && acc.can_device_unlock) {
    fallbackTouchBtn = /** @type {HTMLButtonElement} */ (
      el("button", `Déverrouiller avec ${bioUi.shortLabel}`, "btn btn-primary")
    );
    fallbackTouchBtn.type = "button";
    fallbackTouchBtn.addEventListener("click", async () => {
      errNode.hidden = true;
      if (fallbackTouchBtn) fallbackTouchBtn.disabled = true;
      try {
        await unlockApi({ cmd: "unlock_touch_id", account_id: acc.id, path: acc.path });
        unlockAccountId = "";
        await updateSettings({ active_account_id: acc.id, active_collection_id: "" });
        showToast(`Compte « ${acc.name} » déverrouillé.`);
        await draw();
      } catch (error) {
        errNode.textContent = errorMessage(error);
        errNode.hidden = false;
        if (fallbackTouchBtn) fallbackTouchBtn.disabled = false;
      }
    });
  }

  if (useEmbedded) {
    embeddedPanel = el("div", "", "embedded-touch-panel is-modal");
    embeddedSlot = /** @type {HTMLButtonElement} */ (el("button", "", "embedded-touch-slot"));
    embeddedSlot.type = "button";
    embeddedSlot.setAttribute("aria-label", "Déverrouiller avec Touch ID");
    embeddedSlot.title = "Touch ID";
    embeddedSlot.append(icon(ICONS.touch, 28));
    embeddedCaption = el(
      "p",
      "Déverrouiller avec Touch ID ou le mot de passe",
      "embedded-touch-caption",
    );
    embeddedPanel.append(embeddedSlot, embeddedCaption);
    body.append(embeddedPanel);
    if (fallbackTouchBtn) {
      fallbackTouchBtn.hidden = true;
      body.append(fallbackTouchBtn);
    }
  } else if (fallbackTouchBtn) {
    body.append(fallbackTouchBtn);
  }

  const passInput = document.createElement("input");
  passInput.type = "password";
  passInput.className = "input";
  passInput.required = true;
  passInput.placeholder = "Mot de passe de ce compte";

  const rememberLabel = el("label", "", "check-inline");
  const rememberCheck = document.createElement("input");
  rememberCheck.type = "checkbox";
  rememberCheck.checked = bioUi.supported && Boolean(acc.touch_id);
  rememberLabel.append(rememberCheck, el("span", `Mémoriser avec ${bioUi.shortLabel}`));
  if (!bioUi.supported) {
    rememberLabel.hidden = true;
  }

  body.append(el("label", "Mot de passe", "field-label"), passInput, rememberLabel, errNode);

  const foot = el("div", "", "modal-foot");
  const cancelBtn = el("button", "Annuler", "btn btn-secondary");
  cancelBtn.type = "button";
  cancelBtn.addEventListener("click", closeModal);
  const submitBtn = el("button", "Déverrouiller", "btn btn-primary");
  submitBtn.type = "submit";
  foot.append(cancelBtn, submitBtn);

  modal.addEventListener("submit", async (event) => {
    event.preventDefault();
    errNode.hidden = true;
    submitBtn.disabled = true;
    teardownEmbeddedTouchId(true);
    try {
      await unlockApi({
        cmd: "unlock",
        account_id: acc.id,
        path: acc.path,
        password: passInput.value,
        create: !acc.exists,
        remember_touch_id: rememberCheck.checked,
      });
      unlockAccountId = "";
      await updateSettings({ active_account_id: acc.id, active_collection_id: "" });
      showToast(`Compte « ${acc.name} » déverrouillé.`);
      await draw();
    } catch (error) {
      errNode.textContent = errorMessage(error);
      errNode.hidden = false;
      submitBtn.disabled = false;
    }
  });

  modal.append(head, body, foot);
  backdrop.append(modal);
  app?.append(backdrop);
  window.setTimeout(() => passInput.focus(), 0);

  if (useEmbedded && embeddedSlot && embeddedPanel && embeddedCaption) {
    const slotEl = embeddedSlot;
    const panelEl = embeddedPanel;
    const captionEl = embeddedCaption;
    const armModalEmbeddedTouch = () => {
      errNode.hidden = true;
      captionEl.textContent = "Déverrouiller avec Touch ID ou le mot de passe";
      mountEmbeddedTouchId({
        slotEl,
        accountId: acc.id,
        path: acc.path || "",
        onSuccess: async () => {
          unlockAccountId = "";
          await updateSettings({ active_account_id: acc.id, active_collection_id: "" });
          showToast(`Compte « ${acc.name} » déverrouillé.`);
          await draw();
        },
        onError: (payload) => {
          const canceled = Boolean(payload?.canceled);
          const msg = String(payload?.error || "");
          if (msg === NEW_DEVICE_NEEDS_TOTP) {
            unlockApi(
              { cmd: "unlock_touch_id", account_id: acc.id, path: acc.path },
              { knownNewDevice: true },
            )
              .then(async () => {
                unlockAccountId = "";
                await updateSettings({ active_account_id: acc.id, active_collection_id: "" });
                showToast(`Compte « ${acc.name} » déverrouillé.`);
                await draw();
              })
              .catch((err) => {
                errNode.textContent = errorMessage(err);
                errNode.hidden = false;
              });
            return;
          }
          slotEl.classList.add("is-retry");
          captionEl.textContent = "Cliquez sur l'icône pour réessayer Touch ID";
          if (!canceled && msg) {
            errNode.textContent = msg;
            errNode.hidden = false;
          }
          passInput.focus();
        },
        onUnavailable: () => {
          panelEl.hidden = true;
          if (fallbackTouchBtn && currentStatus?.settings?.unlock_with_mac_password) {
            fallbackTouchBtn.hidden = false;
          }
          passInput.focus();
        },
      });
    };
    slotEl.addEventListener("click", () => {
      if (!slotEl.classList.contains("is-mounted")) {
        armModalEmbeddedTouch();
      }
    });
    armModalEmbeddedTouch();
  }
}

/* otpauth:// links opened from Safari or another app. Rust keeps the link while LocalVault is locked. */

/** @type {{ link: { uri: string, issuer: string, account: string }, query: string, confirmReplaceId: string } | null} */
let otpauthLinkState = null;

async function handlePendingOtpauthLink() {
  const status = await api({ cmd: "status" });
  if (!status.unlocked) return;
  /** @type {{ uri: string, issuer: string, account: string } | null} */
  let link = null;
  try {
    link = await invokeTauri("take_otpauth_link");
  } catch (error) {
    showToast(errorMessage(error));
    return;
  }
  if (!link) return;
  otpauthLinkState = { link, query: "", confirmReplaceId: "" };
  await draw();
}

/** @param {string} value */
function otpauthMatchKey(value) {
  return String(value || "")
    .toLowerCase()
    .replace(/[^a-z0-9]/g, "");
}

/**
 * Logins of the active account that can receive a code, those matching the issuer first.
 * @param {any[]} vaults
 * @param {string} issuer
 * @param {string} query
 */
function otpauthLinkCandidates(vaults, issuer, query) {
  const activeAccId = currentSettings?.active_account_id || "";
  const editableVaultIds = new Set(
    vaults
      .filter((v) => (v.role === "admin" || v.role === "manager" || v.role === "owner" || v.role === "editor") && (!activeAccId || v.account_id === activeAccId))
      .map((v) => v.id),
  );
  const issuerKey = otpauthMatchKey(issuer);
  const q = query.trim().toLowerCase();
  /** @param {any} item */
  const matchesIssuer = (item) =>
    Boolean(issuerKey) &&
    (otpauthMatchKey(item.title).includes(issuerKey) ||
      (Array.isArray(item.urls) ? item.urls : []).some((/** @type {string} */ u) =>
        otpauthMatchKey(extractNormalizedHost(u) || "").includes(issuerKey),
      ));
  return cachedAllItems
    .filter(
      (/** @type {any} */ item) =>
        item.kind === "login" && !item.archived && !item.deleted && editableVaultIds.has(item.vault_id),
    )
    .filter(
      (/** @type {any} */ item) =>
        !q ||
        String(item.title || "").toLowerCase().includes(q) ||
        String(item.username || "").toLowerCase().includes(q) ||
        (Array.isArray(item.urls) ? item.urls : []).some((/** @type {string} */ u) => u.toLowerCase().includes(q)),
    )
    .map((/** @type {any} */ item) => ({ item, match: matchesIssuer(item) }))
    .sort(
      (a, b) =>
        Number(b.match) - Number(a.match) ||
        String(a.item.title || "").localeCompare(String(b.item.title || ""), "fr", { sensitivity: "base" }),
    )
    .map((entry) => entry.item);
}

/** @param {any[]} vaults */
function drawOtpauthLinkModal(vaults) {
  if (!otpauthLinkState) return;
  const state = otpauthLinkState;
  const { link } = state;
  const close = () => {
    otpauthLinkState = null;
    draw().catch(() => {});
  };

  const backdrop = el("div", "", "modal-backdrop");
  wireBackdropDismiss(backdrop, close);
  const modal = el("div", "", "compact-modal");
  modal.addEventListener("click", (event) => event.stopPropagation());

  const head = el("div", "", "compact-modal-head");
  head.append(el("h2", "Ajouter un code 2FA"));
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", close);
  head.append(closeBtn);

  const summary = el("div", "", "profile-preview-row");
  const summaryMeta = el("div", "", "profile-preview-meta");
  summaryMeta.append(
    el("strong", link.issuer || "Service inconnu"),
    el("span", link.account || "Compte non précisé", "sec-note"),
  );
  summary.append(summaryMeta);

  const body = el("div", "", "modal-form-stack");
  const errNode = el("p", "", "gate-error");
  errNode.hidden = true;

  const newBtn = el("button", "", "copy-vault-option otpauth-link-option");
  newBtn.type = "button";
  const newMeta = el("span", "", "copy-vault-meta");
  newMeta.append(el("strong", "Nouvelle fiche"), el("span", "Créer une connexion avec ce code.", "sec-note"));
  newBtn.append(newMeta);
  newBtn.addEventListener("click", () => {
    otpauthLinkState = null;
    openItemEditor("login", vaults, null);
    if (editorDraft) {
      editorDraft.title = link.issuer;
      editorDraft.username = link.account;
      editorDraft.totp_uri = link.uri;
    }
  });

  const searchBox = el("div", "", "picker-search otpauth-link-search");
  const sIcon = el("span", "", "search-icon");
  sIcon.append(icon(ICONS.search, 14));
  const searchInput = document.createElement("input");
  searchInput.className = "search-input";
  searchInput.placeholder = "Rechercher une connexion…";
  searchInput.setAttribute("aria-label", "Rechercher une connexion");
  searchInput.value = state.query;
  searchBox.append(sIcon, searchInput);

  const listWrap = el("div", "", "copy-vault-list");

  /** @param {any} item */
  const addToItem = async (item) => {
    if (item.has_totp && state.confirmReplaceId !== item.id) {
      state.confirmReplaceId = item.id;
      errNode.textContent = `« ${item.title || "Sans titre"} » a déjà un code 2FA. Cliquez à nouveau pour le remplacer.`;
      errNode.hidden = false;
      return;
    }
    errNode.hidden = true;
    listWrap.querySelectorAll("button").forEach((b) => {
      /** @type {HTMLButtonElement} */ (b).disabled = true;
    });
    try {
      const detail = await api({ cmd: "get_item", item_id: item.id });
      if (detail?.autofill_only) {
        throw new Error("Modification impossible en mode Remplissage seul.");
      }
      const saved = await api({
        cmd: "put_item",
        vault_id: detail.vault_id,
        item: {
          id: detail.id,
          kind: detail.kind,
          title: detail.title,
          urls: detail.urls || [],
          username: detail.username || "",
          password: detail.password || "",
          totp_uri: link.uri,
          notes: detail.notes || "",
          custom_fields: Array.isArray(detail.custom_fields) ? detail.custom_fields : [],
          tags: detail.tags || [],
          favorite: Boolean(detail.favorite),
        },
      });
      otpauthLinkState = null;
      selectedItem = saved?.id || detail.id;
      activeView = "item";
      showToast(`Code 2FA ajouté à « ${detail.title || "Sans titre"} ».`);
      await draw();
    } catch (error) {
      errNode.textContent = errorMessage(error);
      errNode.hidden = false;
      listWrap.querySelectorAll("button").forEach((b) => {
        /** @type {HTMLButtonElement} */ (b).disabled = false;
      });
    }
  };

  const renderList = () => {
    state.query = searchInput.value;
    const candidates = otpauthLinkCandidates(vaults, link.issuer, state.query);
    listWrap.replaceChildren();
    if (!candidates.length) {
      listWrap.append(el("p", "Aucune connexion trouvée.", "sec-note"));
      return;
    }
    for (const item of candidates.slice(0, 100)) {
      const row = el("button", "", "copy-vault-option otpauth-link-option");
      row.type = "button";
      const meta = el("span", "", "copy-vault-meta");
      const sub = [item.username || "", item.has_totp ? "2FA déjà configurée" : ""].filter(Boolean).join(" · ");
      meta.append(el("strong", item.title || "Sans titre"), el("span", sub || "Sans identifiant", "sec-note"));
      row.append(makeItemIcon(item, "sm"), meta);
      row.addEventListener("click", () => {
        addToItem(item).catch(() => {});
      });
      listWrap.append(row);
    }
  };
  searchInput.addEventListener("input", renderList);
  renderList();

  body.append(newBtn, el("p", "Ou ajoutez-le à une connexion existante :", "section-desc"), searchBox, listWrap, errNode);

  const foot = el("div", "", "compact-modal-foot");
  const cancelBtn = el("button", "Annuler", "btn btn-secondary");
  cancelBtn.type = "button";
  cancelBtn.addEventListener("click", close);
  foot.append(cancelBtn);

  modal.append(head, summary, body, foot);
  backdrop.append(modal);
  app?.append(backdrop);
}

const otpauthLinkEvents = /** @type {any} */ (window).__TAURI__?.event;
if (otpauthLinkEvents?.listen) {
  otpauthLinkEvents.listen("otpauth-link", () => {
    handlePendingOtpauthLink().catch(() => {});
  });
  otpauthLinkEvents.listen("invitation-file", () => {
    refreshPendingInvitation()
      .then(() => draw())
      .then(() => handlePendingInvitation())
      .catch(() => {});
  });
}

/* Invitations sent as a file attached to an email (.localvault). Rust keeps an opened file
   until the person has an account and is signed in. */

/** @type {{ vault_name: string, inviter_label: string, inviter_device_name: string, email: string, role: string, expires_unix: number } | null} */
let pendingInvitation = null;
/** Join requests already shown to the person who invited, in this session. @type {Set<string>} */
const shownInvitationRequests = new Set();

/** @param {string} role */
function invitationRoleLabel(role) {
  return role === "admin" || role === "owner"
    ? "Propriétaire"
    : role === "manager"
      ? "Administrateur"
      : role === "editor"
        ? "Édition"
        : role === "autofill"
          ? "Remplissage seul"
          : "Lecture seule";
}

async function refreshPendingInvitation() {
  /** @type {any} */
  let info = null;
  try {
    info = await api({ cmd: "pending_invitation_file" });
  } catch {
    info = null;
  }
  if (info?.error) {
    pendingInvitation = null;
    showToast(String(info.error));
    return;
  }
  pendingInvitation = info || null;
}

/**
 * Asks whether to send the join request of an opened invitation.
 * @param {NonNullable<typeof pendingInvitation>} info
 * @returns {Promise<"join" | "later" | "drop">}
 */
function askJoinInvitation(info) {
  return new Promise((resolve) => {
    const backdrop = el("div", "", "modal-backdrop");
    backdrop.dataset.keepOnRedraw = "";
    /** @param {"join" | "later" | "drop"} value */
    const close = (value) => {
      document.removeEventListener("keydown", onKey);
      backdrop.remove();
      resolve(value);
    };
    backdrop.addEventListener("lv-dismiss", () => close("later"));
    /** @param {KeyboardEvent} event */
    const onKey = (event) => {
      if (event.key === "Escape") close("later");
    };
    document.addEventListener("keydown", onKey);
    wireBackdropDismiss(backdrop, () => close("later"));
    const modal = el("div", "", "compact-modal");
    modal.addEventListener("click", (event) => event.stopPropagation());
    const until = new Date(info.expires_unix * 1000).toLocaleDateString("fr-FR", {
      day: "numeric",
      month: "long",
    });
    modal.append(
      el("h2", `Rejoindre « ${info.vault_name} »`),
      el(
        "p",
        `${info.inviter_label} vous invite avec le rôle ${invitationRoleLabel(info.role)}. Votre demande part vers son appareil « ${info.inviter_device_name} » : le coffre apparaîtra ici dès que votre demande sera acceptée. Invitation valable jusqu'au ${until}.`,
        "sec-note",
      ),
    );
    const acts = el("div", "", "actions-row");
    const dropBtn = el("button", "Ignorer l'invitation", "btn btn-ghost btn-sm");
    dropBtn.type = "button";
    dropBtn.addEventListener("click", () => close("drop"));
    const laterBtn = el("button", "Plus tard", "btn btn-secondary btn-sm");
    laterBtn.type = "button";
    laterBtn.addEventListener("click", () => close("later"));
    const joinBtn = el("button", "Envoyer ma demande", "btn btn-primary btn-sm");
    joinBtn.type = "button";
    joinBtn.addEventListener("click", () => close("join"));
    acts.append(dropBtn, laterBtn, joinBtn);
    modal.append(acts);
    backdrop.append(modal);
    app?.append(backdrop);
    joinBtn.focus();
  });
}

/** Once signed in, offers to send the join request of an opened invitation file. */
async function handlePendingInvitation() {
  const status = await api({ cmd: "status" });
  if (!status.unlocked) return;
  await refreshPendingInvitation();
  const info = pendingInvitation;
  if (!info) return;
  const choice = await askJoinInvitation(info);
  if (choice === "later") return;
  if (choice === "drop") {
    await api({ cmd: "dismiss_invitation_file" });
    pendingInvitation = null;
    showToast("Invitation ignorée.");
    return;
  }
  try {
    await api({
      cmd: "join_invitation_file",
      account_id: status.settings?.active_account_id || null,
    });
    pendingInvitation = null;
    showToast(
      `Demande envoyée à ${info.inviter_label}. « ${info.vault_name} » apparaîtra dès qu'elle sera acceptée.`,
    );
  } catch (error) {
    showToast(errorMessage(error));
  }
  await draw();
}

/** Shows the person who invited each new join request, to let them in with their 2FA code. */
async function checkInvitationRequests() {
  if (!currentStatus?.unlocked) return;
  /** @type {any[]} */
  let list = [];
  try {
    list = (await api({ cmd: "list_email_invitations" })).invitations || [];
  } catch {
    return;
  }
  const fresh = list.filter((invite) => invite.requested && !shownInvitationRequests.has(invite.token));
  if (!fresh.length) return;
  /** @type {any[]} */
  const vaults = await api({ cmd: "list_vaults" });
  for (const invite of fresh) {
    shownInvitationRequests.add(invite.token);
    const vault = vaults.find((candidate) => candidate.id === invite.vault_id);
    const vaultName = vault?.name || "un coffre";
    const proof = await askMemberChange({
      title: `Quelqu'un a ouvert l'invitation envoyée à ${invite.email}`,
      detail: `Elle a été ouverte ${invite.requested.device_name ? `sur l'appareil « ${invite.requested.device_name} »` : "sur un appareil inconnu"}, ${invite.full_access ? "pour administrer tous vos coffres partagés, y compris ceux que vous créerez ensuite (là où elle avait un rôle plus bas ou avait été retirée, elle devient administratrice)" : `pour rejoindre « ${vaultName} » avec le rôle ${invitationRoleLabel(invite.role)}`}. Un e-mail peut être transféré : avant d'accepter, demandez à ${invite.email} (par téléphone ou par message) le code affiché dans son LocalVault. Il doit être ${invite.requested.code}. S'il est différent, fermez cette fenêtre et refusez la demande dans la page du coffre, rubrique Invitations envoyées.`,
      accountId: vault?.account_id,
      needsTotp: true,
      keepOnRedraw: true,
    });
    if (!proof) continue;
    try {
      await api({ cmd: "accept_email_invitation", vault_id: invite.vault_id, token: invite.token, ...proof });
      showToast(`${invite.email} a maintenant accès à « ${vaultName} ».`);
    } catch (error) {
      showToast(errorMessage(error));
    }
  }
  await draw();
}

/** The LocalVault extension on the Chrome Web Store, for Chrome, Brave and Edge. */
const CHROME_WEB_STORE_URL = "https://chromewebstore.google.com/detail/localvault/dklehdpjfphipppijcanlfhklnammneb";

/** The LocalVault page of the Lobby Suite site, with every download. */
const LOCALVAULT_DOWNLOAD_PAGE = "https://lobby.antoinep-templates.workers.dev/apps/localvault";
/** The phone apps' store pages; `live` turns true once the store has published the app. */
const LOCALVAULT_IPHONE_APP = { url: "https://apps.apple.com/app/id6846352307", live: false };
const LOCALVAULT_ANDROID_APP = {
  url: "https://play.google.com/store/apps/details?id=com.soflution.localvault",
  live: false,
};

/**
 * The invitation email, in French on a French system and in English elsewhere.
 * @param {string} vaultName @param {string} inviter @param {string} fileName
 * @param {boolean} [allVaults] the person administers every shared vault of the inviter
 */
function invitationEmailText(vaultName, inviter, fileName, allVaults = false) {
  if (String(navigator.language || "").toLowerCase().startsWith("fr")) {
    return {
      subject: `${inviter} vous invite sur LocalVault`,
      body: [
        "Bonjour,",
        "",
        `Je vous invite à utiliser LocalVault pour sécuriser vos mots de passe. C'est un gestionnaire de mots de passe gratuit qui garde tout sur vos propres appareils, sans serveur. ${allVaults ? "Je vous nomme administrateur de tous mes coffres partagés." : `Je partage avec vous le coffre « ${vaultName} ».`}`,
        "",
        `1. Téléchargez l'application (Windows, Mac ou Linux) : ${LOCALVAULT_DOWNLOAD_PAGE}`,
        `2. Une fois LocalVault installé, double-cliquez sur le fichier joint « ${fileName} » : l'application s'ouvre sur l'invitation.`,
        "3. Créez votre compte avec cette adresse e-mail, puis cliquez sur « Envoyer ma demande ». Je confirmerai de mon côté.",
        "",
        "L'invitation est valable 7 jours.",
        "",
        "Bien à vous,",
        inviter,
      ].join("\n"),
    };
  }
  return {
    subject: `${inviter} invites you to LocalVault`,
    body: [
      "Hello,",
      "",
      `I'd like you to use LocalVault to keep your passwords safe. It's a free password manager that keeps everything on your own devices, with no server. ${allVaults ? "I'm making you an administrator of all my shared vaults." : `I'm sharing the “${vaultName}” vault with you.`}`,
      "",
      `1. Download the app (Windows, Mac or Linux): ${LOCALVAULT_DOWNLOAD_PAGE}`,
      `2. Once LocalVault is installed, double-click the attached file “${fileName}”: the app opens on the invitation.`,
      "3. Create your account with this email address, then click “Send my request”. I'll confirm on my side.",
      "",
      "This invitation is valid for 7 days.",
      "",
      "Best regards,",
      inviter,
    ].join("\n"),
  };
}

/**
 * The message inviting someone to install LocalVault, with no vault shared yet.
 * @param {string} inviter
 */
function appInvitationEmailText(inviter) {
  if (String(navigator.language || "").toLowerCase().startsWith("fr")) {
    return {
      subject: `${inviter} vous invite sur LocalVault`,
      body: [
        "Bonjour,",
        "",
        "Je vous invite à utiliser LocalVault pour sécuriser vos mots de passe. C'est un gestionnaire de mots de passe gratuit qui garde tout sur vos propres appareils, sans serveur.",
        "",
        `1. Téléchargez l'application (Windows, Mac ou Linux) : ${LOCALVAULT_DOWNLOAD_PAGE}`,
        "2. Créez votre compte avec cette adresse e-mail.",
        "3. Je pourrai ensuite partager des coffres avec vous.",
        "",
        "Bien à vous,",
        inviter,
      ].join("\n"),
    };
  }
  return {
    subject: `${inviter} invites you to LocalVault`,
    body: [
      "Hello,",
      "",
      "I'd like you to use LocalVault to keep your passwords safe. It's a free password manager that keeps everything on your own devices, with no server.",
      "",
      `1. Download the app (Windows, Mac or Linux): ${LOCALVAULT_DOWNLOAD_PAGE}`,
      "2. Create your account with this email address.",
      "3. I'll then be able to share vaults with you.",
      "",
      "Best regards,",
      inviter,
    ].join("\n"),
  };
}

/**
 * Settings > Organisation: invite someone to a vault or only to the app, and see everyone who
 * shares a vault with you or has an invitation waiting.
 * @param {HTMLElement} pane
 * @param {any} status
 * @param {any[]} vaults
 */
async function drawPeopleSettings(pane, status, vaults) {
  const accounts = Array.isArray(status?.accounts) ? status.accounts : [];
  const manageable = vaults.filter((vault) => vault.kind !== "personal" && vault.can_manage);
  const showAccount = new Set(vaults.map((vault) => vault.account_id || "primary")).size > 1;
  /** @param {any} vault */
  const vaultLabel = (vault) =>
    showAccount ? `${vault.name} (${vault.account_name || "Compte"})` : vault.name;
  /** @param {string | undefined} accountId */
  const emailOf = (accountId) =>
    String(
      accounts.find((/** @type {any} */ account) => account.id === (accountId || "primary"))?.email || "",
    ).trim();

  const inviteGrp = el("div", "", "setting-group");
  inviteGrp.append(
    el("h3", "Inviter une personne"),
    el(
      "p",
      "Invitez-la sur un coffre pour partager ses entrées, ou seulement sur l'application : vous partagerez des coffres plus tard, depuis cette page ou celle du coffre. Un administrateur de tous les coffres reçoit d'un coup tous vos coffres partagés, et ceux que vous créerez ensuite. Le coffre Personnel n'est jamais partagé.",
      "section-desc",
    ),
  );
  const email = document.createElement("input");
  email.type = "email";
  email.className = "input";
  email.placeholder = "prenom@exemple.fr";
  email.setAttribute("aria-label", "Adresse e-mail de la personne");

  const target = document.createElement("select");
  target.className = "input";
  target.setAttribute("aria-label", "Coffre à partager");
  const appOnly = document.createElement("option");
  appOnly.value = "";
  appOnly.textContent = "Aucun coffre pour l'instant (seulement l'application)";
  target.append(appOnly);
  for (const vault of manageable) {
    const option = document.createElement("option");
    option.value = vault.id;
    option.textContent = vaultLabel(vault);
    target.append(option);
  }
  // One choice per account that owns shared vaults: the person administers them all.
  const ALL_VAULTS = "all:";
  /** @param {string} accountId */
  const ownedIn = (accountId) =>
    manageable.filter((vault) => vault.role === "admin" && (vault.account_id || "primary") === accountId);
  for (const accountId of new Set(manageable.filter((vault) => vault.role === "admin").map((vault) => vault.account_id || "primary"))) {
    const option = document.createElement("option");
    option.value = `${ALL_VAULTS}${accountId}`;
    const accountName = ownedIn(accountId)[0].account_name || "Compte";
    option.textContent = showAccount
      ? `Tous les coffres partagés (${accountName}), comme administrateur`
      : "Tous les coffres partagés, comme administrateur";
    target.append(option);
  }
  if (manageable.length) target.value = manageable[0].id;

  let chosenRole = "editor";
  const roleSeg = el("div", "", "segmented");
  /** @type {Array<{btn: HTMLButtonElement, role: string}>} */
  let roleBtns = [];
  const drawRoles = () => {
    roleSeg.replaceChildren();
    if (target.value.startsWith(ALL_VAULTS)) {
      // Every vault at once is an administrator's access: there is no role to pick.
      roleSeg.hidden = false;
      const only = el("button", "Administrateur");
      only.type = "button";
      only.classList.add("active");
      roleSeg.append(only);
      roleBtns = [];
      return;
    }
    const vault = manageable.find((candidate) => candidate.id === target.value);
    roleSeg.hidden = !vault;
    if (!vault) return;
    // A vault has one owner. The highest role it gives is administrator, in a protected vault.
    roleBtns = [
      ...(vault.role === "admin" ? [{ role: "manager", text: "Administrateur" }] : []),
      { role: "editor", text: "Édition" },
      { role: "readonly", text: "Lecture seule" },
      { role: "autofill", text: "Remplissage seul" },
    ].map(({ role, text }) => {
      const btn = el("button", text);
      btn.type = "button";
      btn.addEventListener("click", () => {
        chosenRole = role;
        for (const other of roleBtns) other.btn.classList.toggle("active", other.role === role);
      });
      roleSeg.append(btn);
      return { btn, role };
    });
    if (!roleBtns.some((entry) => entry.role === chosenRole)) chosenRole = "editor";
    for (const entry of roleBtns) entry.btn.classList.toggle("active", entry.role === chosenRole);
  };
  target.addEventListener("change", drawRoles);
  drawRoles();

  const inviteErr = el("p", "", "gate-error");
  inviteErr.hidden = true;
  const sendBtn = el("button", "Inviter par e-mail", "btn btn-primary");
  sendBtn.type = "button";
  sendBtn.addEventListener("click", async () => {
    inviteErr.hidden = true;
    const address = email.value.trim();
    if (!isValidLocalEmail(address)) {
      inviteErr.textContent = "Saisissez l'adresse e-mail de la personne à inviter.";
      inviteErr.hidden = false;
      email.focus();
      return;
    }
    const allVaults = target.value.startsWith(ALL_VAULTS);
    // An invitation file names one vault: the first one stands for them all.
    const vault = allVaults
      ? ownedIn(target.value.slice(ALL_VAULTS.length))[0]
      : manageable.find((candidate) => candidate.id === target.value);
    const inviter = emailOf(vault ? vault.account_id : currentSettings?.active_account_id);
    if (!inviter) {
      inviteErr.textContent = "Ajoutez votre adresse e-mail dans Réglages > Mon compte avant d'inviter.";
      inviteErr.hidden = false;
      return;
    }
    try {
      if (!vault) {
        const text = appInvitationEmailText(inviter);
        await api({ cmd: "compose_app_invitation", email: address, subject: text.subject, body: text.body });
        email.value = "";
        showToast("Message prêt dans votre messagerie : vérifiez-le puis envoyez-le.");
        return;
      }
      const proof = await askMemberChange({
        title: "Inviter par e-mail",
        detail: `Un message à ${address} s'ouvrira dans votre messagerie, avec l'invitation à ${allVaults ? "tous vos coffres partagés, comme administrateur," : `« ${vault.name} »`} en pièce jointe (valable 7 jours). Rien ne part sans vous, et la personne n'entre qu'après votre accord.`,
        accountId: vault.account_id,
        needsTotp: true,
      });
      if (!proof) return;
      // The app puts the attached file's real name in place of {file}.
      const text = invitationEmailText(vault.name, inviter, "{file}", allVaults);
      const result = await api({
        cmd: "create_email_invitation",
        vault_id: vault.id,
        email: address,
        role: allVaults ? "manager" : chosenRole,
        all_vaults: allVaults,
        subject: text.subject,
        body: text.body,
        ...proof,
      });
      email.value = "";
      if (result.composed && result.attached) {
        showToast("Message prêt dans votre messagerie : vérifiez-le puis envoyez-le.");
      } else if (result.composed) {
        showToast(`Message prêt : glissez-y le fichier « ${result.file_name} » affiché à l'écran, puis envoyez-le.`);
      } else {
        showToast(`${result.error || "Messagerie indisponible"}. Joignez à un e-mail le fichier « ${result.file_name} », affiché à l'écran.`);
      }
      await drawPeople();
    } catch (error) {
      inviteErr.textContent = errorMessage(error);
      inviteErr.hidden = false;
    }
  });
  const sendRow = el("div", "", "actions-row");
  sendRow.append(sendBtn);
  inviteGrp.append(
    el("span", "Adresse e-mail", "field-label"),
    email,
    el("span", "Coffre", "field-label"),
    target,
    roleSeg,
    inviteErr,
    sendRow,
  );
  if (!manageable.length) {
    inviteGrp.append(
      el(
        "p",
        "Pour partager un coffre, créez d'abord un coffre autre que Personnel : le coffre Personnel n'est jamais partagé.",
        "section-desc",
      ),
    );
  }

  const peopleGrp = el("div", "", "setting-group");
  const peopleList = el("div");
  peopleGrp.append(el("h3", "Personnes de vos coffres"), peopleList);

  const drawPeople = async () => {
    const shared = vaults.filter((vault) => vault.kind !== "personal");
    const [memberLists, invitations] = await Promise.all([
      Promise.all(
        shared.map((vault) =>
          api({ cmd: "list_members", vault_id: vault.id })
            .then((/** @type {any} */ access) => ({ vault, members: access.members || [] }))
            .catch(() => ({ vault, members: [] })),
        ),
      ),
      api({ cmd: "list_email_invitations" })
        .then((/** @type {any} */ answer) => answer.invitations || [])
        .catch(() => []),
    ]);
    peopleList.replaceChildren();
    // One row per person, with every vault they share and each invitation still waiting.
    /** @type {Map<string, {name: string, places: Array<{vault: any, text: string}>, everywhere: Array<{vault_id: string, ed25519: string}>}>} */
    const people = new Map();
    /**
     * @param {string} name
     * @param {any} vault
     * @param {string} text
     */
    const addPlace = (name, vault, text) => {
      const key = name.toLowerCase();
      const person = people.get(key) || { name, places: [], everywhere: [] };
      person.places.push({ vault, text });
      people.set(key, person);
      return person;
    };
    for (const { vault, members } of memberLists) {
      for (const member of members) {
        // Your own devices (this one and the others of your account) are not other people.
        if (member.me || member.own || member.removed) continue;
        const person = addPlace(member.label || "Personne sans nom", vault, invitationRoleLabel(member.role));
        if (member.full_access) person.everywhere.push({ vault_id: vault.id, ed25519: member.ed25519 });
      }
    }
    for (const invite of invitations) {
      const vault = vaults.find((candidate) => candidate.id === invite.vault_id);
      if (!vault) continue;
      const until = new Date(invite.expires_unix * 1000).toLocaleDateString("fr-FR", {
        day: "numeric",
        month: "long",
      });
      addPlace(
        invite.email,
        vault,
        invite.full_access
          ? `Administrateur de tous les coffres partagés, invitation en attente jusqu'au ${until}`
          : `${invitationRoleLabel(invite.role)}, invitation en attente jusqu'au ${until}`,
      );
    }
    const count = people.size;
    for (const person of people.values()) {
      const row = el("div", "", "member-row");
      const info = el("div", "", "member-info");
      info.append(
        el("span", person.name, "member-email"),
        el(
          "span",
          person.places.map((place) => `${vaultLabel(place.vault)} : ${place.text}`).join(" · "),
          "member-role",
        ),
      );
      const actions = el("div", "", "actions-row");
      if (person.everywhere.length) {
        info.append(
          el("span", "Administre tous vos coffres partagés, y compris les prochains.", "member-role"),
        );
        const stop = el("button", "Retirer l'accès à tout", "btn btn-ghost btn-sm");
        stop.type = "button";
        stop.title = "La personne garde ses coffres actuels, mais ne reçoit plus les prochains.";
        stop.addEventListener("click", async () => {
          try {
            // The list is kept per device key: each key of the person is withdrawn once.
            const seen = new Set();
            for (const entry of person.everywhere) {
              if (seen.has(entry.ed25519)) continue;
              seen.add(entry.ed25519);
              await api({ cmd: "withdraw_full_access", vault_id: entry.vault_id, ed25519: entry.ed25519 });
            }
            showToast(`${person.name} garde ses coffres actuels, sans recevoir les prochains.`);
            await drawPeople();
          } catch (error) {
            showToast(errorMessage(error));
          }
        });
        actions.append(stop);
      }
      for (const vault of new Set(person.places.map((place) => place.vault))) {
        const open = el("button", vault.name, "btn btn-secondary btn-sm");
        open.type = "button";
        open.title = `Gérer l'accès au coffre « ${vault.name} »`;
        open.addEventListener("click", () => {
          settingsOpen = false;
          openVaultPage(vault.id, "people");
        });
        actions.append(open);
      }
      row.append(info, actions);
      peopleList.append(row);
    }
    if (!count) {
      peopleList.append(el("p", "Personne ne partage encore un coffre avec vous.", "section-desc"));
    }
  };

  const shareGrp = el("div", "", "setting-group");
  shareGrp.append(
    el("h3", "Partager LocalVault"),
    el("p", "Le lien ou le QR code de chaque version, à envoyer ou à faire scanner.", "section-desc"),
  );
  const shareGrid = el("div", "", "share-links-grid");
  const shareLinks = [
    { title: "Ordinateur", detail: "Mac, Windows et Linux", url: LOCALVAULT_DOWNLOAD_PAGE, live: true, soon: "" },
    { title: "Extension Chrome", detail: "Chrome, Brave et Edge", url: CHROME_WEB_STORE_URL, live: true, soon: "" },
    { title: "iPhone", detail: "App Store", ...LOCALVAULT_IPHONE_APP, soon: "En cours de validation par Apple." },
    { title: "Android", detail: "Google Play", ...LOCALVAULT_ANDROID_APP, soon: "En cours de publication sur Google Play." },
  ];
  for (const link of shareLinks) {
    const card = el("div", "", "share-link-card");
    card.append(el("strong", link.title), el("span", link.detail, "member-role"));
    if (!link.live) {
      card.append(el("p", link.soon || "Bientôt disponible.", "section-desc"));
      shareGrid.append(card);
      continue;
    }
    const qr = el("div", "", "qr-box share-link-qr");
    api({ cmd: "qr_svg", payload: link.url })
      .then((/** @type {any} */ res) => {
        if (qr.isConnected && res?.svg) qr.innerHTML = res.svg;
      })
      .catch(() => qr.remove());
    const actions = el("div", "", "actions-row");
    const copy = el("button", "Copier le lien", "btn btn-secondary btn-sm");
    copy.type = "button";
    copy.addEventListener("click", async () => {
      await api({ cmd: "copy", text: link.url });
      showToast(`Lien « ${link.title} » copié.`);
    });
    const open = el("button", "Ouvrir", "btn btn-ghost btn-sm");
    open.type = "button";
    open.addEventListener("click", () => {
      api({ cmd: "open_external_url", url: link.url }).catch((err) => showToast(errorMessage(err)));
    });
    actions.append(copy, open);
    card.append(qr, actions);
    shareGrid.append(card);
  }
  shareGrp.append(shareGrid);

  pane.append(
    inviteGrp,
    el("div", "", "sec-divider"),
    peopleGrp,
    el("div", "", "sec-divider"),
    shareGrp,
  );
  await drawPeople();
}

/**
 * Copy item to one or more other vaults while keeping the original intact
 * @param {any} item
 * @param {any[]} vaults
 */
function drawCopyToVaultsModal(item, vaults) {
  const sourceVault = vaults.find((v) => v.id === item.vault_id);
  const candidateVaults = vaults.filter((v) => v.id !== item.vault_id && v.role !== "readonly");

  const backdrop = el("div", "", "modal-backdrop");
  wireBackdropDismiss(backdrop, () => {
    copyItemState = null;
    draw().catch(() => {});
  });

  const modal = el("div", "", "compact-modal");
  modal.addEventListener("click", (event) => event.stopPropagation());

  const head = el("div", "", "compact-modal-head");
  head.append(el("h2", `Ajouter « ${item.title || "Élément"} » à d'autres coffres`));
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", () => {
    copyItemState = null;
    draw().catch(() => {});
  });
  head.append(closeBtn);

  const body = el("div", "", "modal-form-stack");
  body.append(
    el(
      "p",
      `L'élément reste dans « ${sourceVault?.name || "Personnel"} ». Choisissez les autres coffres où il doit apparaître. Quand vous le modifierez ici, toutes ses copies seront mises à jour (nom, adresses, identifiant, mot de passe, 2FA, notes et champs). Un coffre d'un autre compte reçoit une copie indépendante.`,
      "section-desc",
    ),
  );

  const listWrap = el("div", "", "copy-vault-list");
  if (!candidateVaults.length) {
    listWrap.append(
      el(
        "p",
        "Aucun autre coffre disponible. Créez un coffre dans la barre latérale ou déverrouillez un autre compte.",
        "sec-note",
      ),
    );
  } else {
    const multiAccounts = new Set(candidateVaults.map((v) => v.account_id)).size > 1;
    for (const v of candidateVaults) {
      const row = el("label", "", "copy-vault-option");
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.checked = Boolean(copyItemState?.selectedVaultIds.has(v.id));
      cb.addEventListener("change", () => {
        if (!copyItemState) return;
        if (cb.checked) {
          copyItemState.selectedVaultIds.add(v.id);
        } else {
          copyItemState.selectedVaultIds.delete(v.id);
        }
        updateCopyBtn();
      });
      const copyInfo = el("span", "", "copy-vault-meta");
      copyInfo.append(
        el("strong", v.name),
        el(
          "span",
          multiAccounts
            ? `${v.account_name || "Compte"} · ${vaultKindLabel(v)}`
            : v.kind === "personal"
              ? "Coffre Personnel"
              : `Coffre ${vaultKindLabel(v).toLowerCase()}`,
          "sec-note",
        ),
      );
      row.append(cb, copyInfo);
      listWrap.append(row);
    }
  }
  body.append(listWrap);

  const errNode = el("p", "", "gate-error");
  errNode.hidden = true;
  body.append(errNode);

  const foot = el("div", "", "modal-foot");
  const cancelBtn = el("button", "Annuler", "btn btn-secondary");
  cancelBtn.type = "button";
  cancelBtn.addEventListener("click", () => {
    copyItemState = null;
    draw().catch(() => {});
  });
  const confirmBtn = el("button", "Ajouter", "btn btn-primary");
  confirmBtn.type = "button";

  function updateCopyBtn() {
    const count = copyItemState?.selectedVaultIds.size || 0;
    confirmBtn.disabled = count === 0;
    confirmBtn.textContent = count > 0 ? `Ajouter à ${count} coffre${count > 1 ? "s" : ""}` : "Ajouter";
  }
  updateCopyBtn();

  confirmBtn.addEventListener("click", async () => {
    if (!copyItemState || !copyItemState.selectedVaultIds.size) return;
    errNode.hidden = true;
    confirmBtn.disabled = true;
    try {
      const targets = [...copyItemState.selectedVaultIds];
      const res = await api({
        cmd: "copy_item_to_vaults",
        item_id: item.id,
        target_vault_ids: targets,
      });
      copyItemState = null;
      showToast(
        `Ajouté dans ${res.copied} coffre${res.copied > 1 ? "s" : ""}. Il reste aussi dans « ${sourceVault?.name || "Personnel"} ».`,
      );
      await draw();
    } catch (error) {
      errNode.textContent = errorMessage(error);
      errNode.hidden = false;
      updateCopyBtn();
    }
  });

  foot.append(cancelBtn, confirmBtn);
  modal.append(head, body, foot);
  backdrop.append(modal);
  app?.append(backdrop);
}

/**
 * Shows the other vaults an entry also lives in and, when a copy was changed by someone else,
 * lets the person choose which version every copy keeps.
 * @param {any} item
 * @param {HTMLElement} banner
 */
async function drawLinkedCopies(item, banner) {
  if (item.deleted) return;
  /** @type {{ linked: boolean, copies: Array<{ id: string, vault_id: string, vault_name: string, same: boolean }> }} */
  const res = await api({ cmd: "linked_copies", item_id: item.id });
  if (!res.linked || !res.copies.length) return;
  banner.replaceChildren();
  const names = res.copies.map((copy) => `« ${copy.vault_name} »`).join(", ");
  const text = el("span", `Aussi dans ${names}. Une modification faite ici met à jour toutes les copies.`);
  const row = el("div", "", "actions-row");
  const unlinkBtn = el("button", "Détacher", "btn btn-secondary btn-sm");
  unlinkBtn.type = "button";
  unlinkBtn.title = "Cet élément ne suivra plus ses copies";
  unlinkBtn.addEventListener("click", async () => {
    try {
      await api({ cmd: "unlink_item", item_id: item.id });
      showToast("Élément détaché : il ne suit plus ses copies.");
      await draw();
    } catch (error) {
      showToast(errorMessage(error));
    }
  });
  row.append(unlinkBtn);
  banner.append(text);
  for (const copy of res.copies.filter((entry) => !entry.same)) {
    const diff = el("div", "", "item-linked-diff");
    diff.append(el("span", `La version de « ${copy.vault_name} » est différente : quelqu'un l'a modifiée.`));
    const keepMine = el("button", "Garder celle-ci partout", "btn btn-secondary btn-sm");
    keepMine.type = "button";
    keepMine.addEventListener("click", async () => {
      try {
        await api({ cmd: "use_linked_version", item_id: item.id });
        showToast("Toutes les copies reprennent cette version.");
        await draw();
      } catch (error) {
        showToast(errorMessage(error));
      }
    });
    const takeTheirs = el("button", `Prendre celle de « ${copy.vault_name} »`, "btn btn-primary btn-sm");
    takeTheirs.type = "button";
    takeTheirs.addEventListener("click", async () => {
      try {
        await api({ cmd: "use_linked_version", item_id: copy.id });
        showToast(`Toutes les copies reprennent la version de « ${copy.vault_name} ».`);
        await draw();
      } catch (error) {
        showToast(errorMessage(error));
      }
    });
    const diffActions = el("div", "", "actions-row");
    diffActions.append(keepMine, takeTheirs);
    diff.append(diffActions);
    banner.append(diff);
  }
  banner.append(row);
  banner.hidden = false;
}

/**
 * Move the 2FA secret (and optionally recovery codes) from one item to another
 * @param {any} sourceItem
 */
async function openMoveTotpModal(sourceItem) {
  const allItems = await api({ cmd: "list_all_items" });
  const candidates = (Array.isArray(allItems) ? allItems : []).filter(
    (it) =>
      it.id !== sourceItem.id &&
      !it.deleted &&
      (!sourceItem.account_id || !it.account_id || it.account_id === sourceItem.account_id),
  );
  const hasRecovery = Array.isArray(sourceItem.custom_fields)
    && sourceItem.custom_fields.some(
      (f) => f && f.kind === "recovery_codes" && String(f.value || "").trim().length > 0,
    );

  const backdrop = el("div", "", "modal-backdrop");
  const close = () => backdrop.remove();
  wireBackdropDismiss(backdrop, () => close());

  const modal = el("div", "", "compact-modal");
  modal.addEventListener("click", (event) => event.stopPropagation());

  const head = el("div", "", "compact-modal-head");
  head.append(el("h2", "Déplacer le code 2FA"));
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", close);
  head.append(closeBtn);

  const body = el("div", "", "modal-form-stack");
  body.append(
    el(
      "p",
      `Choisissez la fiche qui doit recevoir le 2FA de « ${sourceItem.title || "cet élément"} ». La clé sera retirée de cette fiche une fois le transfert enregistré.`,
      "section-desc",
    ),
  );

  const searchInput = document.createElement("input");
  searchInput.type = "search";
  searchInput.className = "input";
  searchInput.placeholder = "Rechercher une fiche (site, e-mail)…";
  body.append(searchInput);

  let includeRecovery = hasRecovery;
  if (hasRecovery) {
    const recLabel = el("label", "", "copy-vault-option");
    const recCb = document.createElement("input");
    recCb.type = "checkbox";
    recCb.checked = true;
    recCb.addEventListener("change", () => {
      includeRecovery = recCb.checked;
    });
    recLabel.append(recCb, el("span", "Déplacer aussi les codes de secours 2FA"));
    body.append(recLabel);
  }

  /** @type {any | null} */
  let chosen = null;
  const listWrap = el("div", "", "copy-vault-list");
  listWrap.style.maxHeight = "260px";
  listWrap.style.overflowY = "auto";

  const errNode = el("div", "", "form-error");
  errNode.hidden = true;

  const foot = el("div", "", "compact-modal-foot");
  const cancelBtn = el("button", "Annuler", "btn btn-secondary");
  cancelBtn.type = "button";
  cancelBtn.addEventListener("click", close);
  const confirmBtn = el("button", "Déplacer le 2FA", "btn btn-primary");
  confirmBtn.type = "button";
  confirmBtn.disabled = true;

  function renderCandidates() {
    listWrap.innerHTML = "";
    const q = searchInput.value.trim().toLowerCase();
    const filtered = candidates.filter((it) => {
      if (!q) return true;
      const hay = `${it.title || ""} ${it.username || ""} ${(it.urls || []).join(" ")}`.toLowerCase();
      return hay.includes(q);
    });
    if (!filtered.length) {
      listWrap.append(el("p", "Aucune fiche correspondante.", "sec-note"));
      return;
    }
    for (const cand of filtered.slice(0, 60)) {
      const row = el("label", "", "copy-vault-option");
      const radio = document.createElement("input");
      radio.type = "radio";
      radio.name = "move-totp-target";
      radio.checked = chosen?.id === cand.id;
      radio.addEventListener("change", () => {
        chosen = cand;
        confirmBtn.disabled = false;
        errNode.hidden = true;
      });
      const meta = el("span", "", "copy-vault-meta");
      meta.append(
        el("strong", cand.title || "Sans titre"),
        el(
          "span",
          `${cand.username || "Sans identifiant"}${cand.has_totp ? " · a déjà un 2FA" : ""}`,
          "sec-note",
        ),
      );
      row.append(radio, meta);
      listWrap.append(row);
    }
  }

  searchInput.addEventListener("input", renderCandidates);
  renderCandidates();

  confirmBtn.addEventListener("click", async () => {
    if (!chosen) return;
    let overwrite = false;
    if (chosen.has_totp) {
      const ok = window.confirm(
        `« ${chosen.title || "Cette fiche"} » possède déjà un code 2FA. Voulez-vous le remplacer ?`,
      );
      if (!ok) return;
      overwrite = true;
    }
    confirmBtn.disabled = true;
    errNode.hidden = true;
    try {
      await api({
        cmd: "move_totp",
        from_item_id: sourceItem.id,
        to_item_id: chosen.id,
        include_recovery_codes: includeRecovery,
        overwrite_target: overwrite,
      });
      close();
      selectedItem = chosen.id;
      showToast(`Code 2FA déplacé vers « ${chosen.title || "la fiche"} ».`);
      await draw();
    } catch (error) {
      errNode.textContent = errorMessage(error);
      errNode.hidden = false;
      confirmBtn.disabled = false;
    }
  });

  body.append(listWrap, errNode);
  foot.append(cancelBtn, confirmBtn);
  modal.append(head, body, foot);
  backdrop.append(modal);
  app?.append(backdrop);
  searchInput.focus();
}

/**
 * 1Password-style "Configurer un autre appareil" QR code modal
 */
function drawPairDeviceModal() {
  const backdrop = el("div", "", "modal-backdrop");
  wireBackdropDismiss(backdrop, () => {
    pairDeviceModalOpen = false;
    draw().catch(() => {});
  });

  const modal = el("div", "", "pair-modal");
  modal.addEventListener("click", (event) => event.stopPropagation());

  const head = el("div", "", "compact-modal-head");
  head.append(el("h2", "Configurer un autre appareil"));
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", () => {
    pairDeviceModalOpen = false;
    draw().catch(() => {});
  });
  head.append(closeBtn);
  modal.append(head);

  if (pairDeviceView === "qr") {
    const body = el("div", "", "pair-qr-body");
    const qrCol = el("div", "", "pair-qr-col");
    const qrFrame = el("div", "", "pair-qr-frame");
    if (pairDeviceLoading) {
      qrFrame.append(el("span", "Génération du code QR…", "sec-note"));
    } else if (pairDeviceError) {
      qrFrame.append(el("span", pairDeviceError, "gate-error"));
    } else if (pairDeviceQrData?.svg) {
      qrFrame.innerHTML = pairDeviceQrData.svg;
    }
    const regenBtn = el("button", "Actualiser le code QR", "btn-link-subtle");
    regenBtn.type = "button";
    regenBtn.addEventListener("click", () => {
      openPairDeviceModal().catch(() => {});
    });
    qrCol.append(qrFrame, regenBtn);

    const stepsCol = el("div", "", "pair-steps-col");
    stepsCol.append(el("h3", "Utiliser le code QR", "pair-steps-title"));
    const stepsList = el("ol", "", "pair-steps-list");
    const steps = [
      "Ouvrez l'application mobile LocalVault sur un appareil auquel vous n'êtes pas connecté.",
      "Sélectionnez « Se connecter ».",
      "Sélectionnez « Scanner le code QR ».",
    ];
    steps.forEach((stepText, idx) => {
      const li = el("li", "", "pair-step-item");
      li.append(el("span", String(idx + 1), "pair-step-num"), el("span", stepText));
      stepsList.append(li);
    });
    stepsCol.append(
      stepsList,
      el(
        "p",
        "Wi-Fi local ou à distance (relais chiffré) · valable 5 minutes, à usage unique.",
        "pair-qr-footnote",
      ),
    );

    body.append(qrCol, stepsCol);

    const otherBtn = el("button", "", "pair-other-btn");
    otherBtn.type = "button";
    otherBtn.append(el("span", "Autres options"), icon(ICONS.chevronRight, 15));
    otherBtn.addEventListener("click", () => {
      pairDeviceView = "options";
      draw().catch(() => {});
    });

    modal.append(body, otherBtn);
  } else {
    const backBtn = el("button", "", "btn-link-subtle pair-back-btn");
    backBtn.type = "button";
    backBtn.append(icon(ICONS.arrowLeft, 14), el("span", "Retour au code QR"));
    backBtn.addEventListener("click", () => {
      pairDeviceView = "qr";
      draw().catch(() => {});
    });

    const manualBox = el("div", "", "pair-options-section");
    manualBox.append(el("h3", "Code de jumelage manuel"));
    const codeArea = document.createElement("textarea");
    codeArea.className = "input input-mono";
    codeArea.rows = 3;
    codeArea.readOnly = true;
    codeArea.value = pairDeviceQrData?.payload || "";
    const manualActs = el("div", "", "actions-row");
    const copyBtn = el("button", "Copier le code", "btn btn-secondary btn-sm");
    copyBtn.type = "button";
    copyBtn.disabled = !pairDeviceQrData?.payload;
    copyBtn.addEventListener("click", async () => {
      if (pairDeviceQrData?.payload) {
        await api({ cmd: "copy", text: pairDeviceQrData.payload });
        copiedToast("Code de jumelage");
      }
    });
    const syncBtn = el("button", "Synchroniser maintenant", "btn btn-primary btn-sm");
    syncBtn.type = "button";
    syncBtn.addEventListener("click", async () => {
      try {
        const res = await api({ cmd: "sync_now" });
        showToast(`${res.peers} pair(s) synchronisé(s).`);
      } catch (error) {
        showToast(errorMessage(error));
      }
    });
    manualActs.append(copyBtn, syncBtn);
    manualBox.append(codeArea, manualActs);

    const pasteBox = el("div", "", "pair-options-section");
    pasteBox.append(el("h3", "Coller un code d'un autre appareil"));
    const pasteArea = document.createElement("textarea");
    pasteArea.className = "input input-mono";
    pasteArea.rows = 2;
    pasteArea.placeholder = "Coller le texte d'appairage reçu de l'autre appareil…";
    const errNode = el("p", "", "gate-error");
    errNode.hidden = true;
    const acceptBtn = el("button", "Appairer cet appareil", "btn btn-primary btn-sm");
    acceptBtn.type = "button";
    acceptBtn.addEventListener("click", async () => {
      errNode.hidden = true;
      try {
        await api({
          cmd: "accept_pairing",
          account_id: pairDeviceAccountId || null,
          payload: pasteArea.value.trim(),
        });
        pasteArea.value = "";
        showToast("Appareil jumelé et synchronisé.");
        pairDeviceModalOpen = false;
        await draw();
      } catch (error) {
        errNode.textContent = errorMessage(error);
        errNode.hidden = false;
      }
    });
    pasteBox.append(pasteArea, errNode, acceptBtn);

    modal.append(backBtn, manualBox, pasteBox);
  }

  backdrop.append(modal);
  app?.append(backdrop);
}

/**
 * @param {HTMLElement} container
 * @param {any[]} allItems
 * @param {any[]} archivedItems
 * @param {any[]} deletedItems
 * @param {Set<string> | null} [allowedVaultSet]
 */
const SORT_MODES = [
  { id: "updated_desc", label: "Date de modification (récent → ancien)", groupBy: "updated" },
  { id: "updated_asc", label: "Date de modification (ancien → récent)", groupBy: "updated" },
  { id: "created_desc", label: "Date de création (récent → ancien)", groupBy: "created" },
  { id: "created_asc", label: "Date de création (ancien → récent)", groupBy: "created" },
  { id: "title_asc", label: "Titre (A → Z)", groupBy: null },
  { id: "title_desc", label: "Titre (Z → A)", groupBy: null },
  { id: "favorites_first", label: "Favoris en premier", groupBy: null },
];

const MONTH_FORMATTER = new Intl.DateTimeFormat("fr-FR", { month: "long", year: "numeric" });

function itemTimestampForSort(item, field) {
  const primary = field === "created" ? Number(item?.created_at || 0) : Number(item?.updated_at || 0);
  if (Number.isFinite(primary) && primary > 0) return primary;
  const fallback = Number(item?.updated_at || item?.created_at || 0);
  return Number.isFinite(fallback) && fallback > 0 ? fallback : 0;
}

function formatMonthBucket(tsMs) {
  if (!Number.isFinite(tsMs) || tsMs <= 0) {
    return { key: "none", label: "SANS DATE" };
  }
  const date = new Date(tsMs);
  if (Number.isNaN(date.getTime())) {
    return { key: "none", label: "SANS DATE" };
  }
  const key = `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}`;
  return { key, label: MONTH_FORMATTER.format(date).toUpperCase() };
}

function compareDesktopItems(a, b, mode) {
  const titleCmp = (a?.title || "").localeCompare(b?.title || "", "fr", { sensitivity: "base" });
  if (mode === "title_asc") return titleCmp;
  if (mode === "title_desc") return -titleCmp;
  if (mode === "favorites_first") {
    const favDiff = (b?.favorite ? 1 : 0) - (a?.favorite ? 1 : 0);
    return favDiff !== 0 ? favDiff : titleCmp;
  }
  const isCreated = mode === "created_desc" || mode === "created_asc";
  const isDesc = mode === "updated_desc" || mode === "created_desc";
  const ta = itemTimestampForSort(a, isCreated ? "created" : "updated");
  const tb = itemTimestampForSort(b, isCreated ? "created" : "updated");
  if (ta !== tb) return isDesc ? tb - ta : ta - tb;
  return titleCmp;
}

function matchesInlineListFilter(item, query) {
  const needle = query.trim().toLowerCase();
  if (!needle) return true;
  const hay = [
    item?.title || "",
    item?.username || "",
    ...(Array.isArray(item?.urls) ? item.urls : []),
    ...(Array.isArray(item?.tags) ? item.tags : []),
  ]
    .join(" ")
    .toLowerCase();
  return hay.includes(needle);
}

function closeColumnPopover() {
  if (activeColumnPopoverCleanup) {
    const fn = activeColumnPopoverCleanup;
    activeColumnPopoverCleanup = null;
    fn();
  }
}

async function drawItemsColumn(
  container,
  allItems,
  archivedItems,
  deletedItems,
  allowedVaultSet = null,
  activeAccountId = "",
) {
  closeColumnPopover();

  const bar = el("div", "", "items-bar");
  const catWrap = el("div", "", "col-popover-anchor");
  const catTrigger = el("button", "", "cat-trigger");
  catTrigger.type = "button";
  catTrigger.setAttribute("aria-haspopup", "menu");
  catTrigger.setAttribute("aria-expanded", "false");

  const actions = el("div", "", "items-bar-actions");

  const filterToggleBtn = el("button", "", `btn-icon${inlineFilterOpen || inlineFilterQuery.trim() ? " active" : ""}`);
  filterToggleBtn.type = "button";
  filterToggleBtn.title = "Filtrer la liste affichée";
  filterToggleBtn.setAttribute("aria-label", "Filtrer la liste affichée");
  filterToggleBtn.append(icon(ICONS.filterList, 15));

  const sortWrap = el("div", "", "col-popover-anchor");
  const sortBtn = el("button", "", "btn-icon");
  sortBtn.type = "button";
  sortBtn.setAttribute("aria-haspopup", "menu");
  sortBtn.setAttribute("aria-expanded", "false");
  const updateSortTitle = () => {
    const meta = SORT_MODES.find((m) => m.id === sortMode) || SORT_MODES[0];
    sortBtn.title = `Tri : ${meta.label}`;
    sortBtn.setAttribute("aria-label", sortBtn.title);
  };
  updateSortTitle();
  sortBtn.append(icon(ICONS.sort, 15));
  sortWrap.append(sortBtn);

  actions.append(filterToggleBtn, sortWrap);
  catWrap.append(catTrigger);
  bar.append(catWrap, actions);

  const inlineFilterRow = el("div", "", `inline-filter-row${inlineFilterOpen || inlineFilterQuery.trim() ? "" : " hidden"}`);
  const inlineFilterIcon = el("span", "", "inline-filter-icon");
  inlineFilterIcon.append(icon(ICONS.search, 13));
  const inlineFilterInput = document.createElement("input");
  inlineFilterInput.type = "text";
  inlineFilterInput.className = "inline-filter-input";
  inlineFilterInput.placeholder = "Filtrer cette liste…";
  inlineFilterInput.value = inlineFilterQuery;
  const inlineClearBtn = el("button", "", `inline-filter-clear${inlineFilterQuery ? "" : " hidden"}`);
  inlineClearBtn.type = "button";
  inlineClearBtn.title = "Effacer le filtre";
  inlineClearBtn.append(icon(ICONS.close, 12));
  inlineFilterRow.append(inlineFilterIcon, inlineFilterInput, inlineClearBtn);

  /** @type {any[]} */
  let lastScopeItems = [];

  function paintCatTrigger() {
    catTrigger.replaceChildren();
    if (categoryFilter === "all") {
      const badge = el("span", "", "cat-trigger-ico cat-all");
      badge.append(icon(ICONS.grid, 13));
      catTrigger.append(badge, el("span", "Toutes les catégories", "cat-trigger-label"));
    } else {
      const cat = CATEGORIES.find((c) => c.id === categoryFilter);
      const badge = el("span", "", `cat-trigger-ico ${cat?.tone || ""}`);
      badge.append(icon(cat?.icon || ICONS.grid, 13));
      catTrigger.append(badge, el("span", cat?.plural || categoryFilter, "cat-trigger-label"));
    }
    const chev = el("span", "", "cat-trigger-chev");
    chev.append(icon(ICONS.chevronDown, 13));
    catTrigger.append(chev);
  }
  paintCatTrigger();

  function openPopover(anchorWrap, triggerBtn, popoverEl) {
    const alreadyOpen = anchorWrap.querySelector(".col-popover");
    closeColumnPopover();
    if (alreadyOpen) return;

    anchorWrap.append(popoverEl);
    triggerBtn.setAttribute("aria-expanded", "true");

    const onOutsideDown = (/** @type {MouseEvent} */ event) => {
      if (!anchorWrap.contains(/** @type {Node} */ (event.target))) {
        closeColumnPopover();
      }
    };
    const onKeyDown = (/** @type {KeyboardEvent} */ event) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        closeColumnPopover();
      }
    };
    document.addEventListener("mousedown", onOutsideDown, true);
    document.addEventListener("keydown", onKeyDown, true);
    activeColumnPopoverCleanup = () => {
      popoverEl.remove();
      triggerBtn.setAttribute("aria-expanded", "false");
      document.removeEventListener("mousedown", onOutsideDown, true);
      document.removeEventListener("keydown", onKeyDown, true);
    };
  }

  catTrigger.addEventListener("click", () => {
    const counts = new Map();
    for (const item of lastScopeItems) {
      counts.set(item.kind, (counts.get(item.kind) || 0) + 1);
    }
    const pop = el("div", "", "col-popover");
    pop.setAttribute("role", "menu");

    const entries = [
      { id: "all", label: "Toutes les catégories", iconPath: ICONS.grid, tone: "cat-all", count: lastScopeItems.length },
      ...CATEGORIES.map((c) => ({
        id: c.id,
        label: c.plural,
        iconPath: c.icon,
        tone: c.tone,
        count: counts.get(c.id) || 0,
      })),
    ];

    for (const entry of entries) {
      const btn = el("button", "", `col-popover-item${categoryFilter === entry.id ? " active" : ""}`);
      btn.type = "button";
      btn.setAttribute("role", "menuitemradio");
      btn.setAttribute("aria-checked", String(categoryFilter === entry.id));

      const ico = el("span", "", `col-popover-ico ${entry.tone}`);
      ico.append(icon(entry.iconPath, 14));
      const lbl = el("span", entry.label, "col-popover-label");
      const cnt = el("span", String(entry.count), "col-popover-count");
      btn.append(ico, lbl, cnt);
      if (categoryFilter === entry.id) {
        const chk = el("span", "", "col-popover-check");
        chk.append(icon(ICONS.check, 13));
        btn.append(chk);
      }
      btn.addEventListener("click", () => {
        categoryFilter = entry.id;
        paintCatTrigger();
        closeColumnPopover();
        renderList().catch(() => {});
      });
      pop.append(btn);
    }
    openPopover(catWrap, catTrigger, pop);
  });

  sortBtn.addEventListener("click", () => {
    const pop = el("div", "", "col-popover col-popover-right");
    pop.setAttribute("role", "menu");
    pop.append(el("div", "Trier par", "col-popover-head"));
    for (const mode of SORT_MODES) {
      const active = sortMode === mode.id;
      const btn = el("button", "", `col-popover-item${active ? " active" : ""}`);
      btn.type = "button";
      btn.setAttribute("role", "menuitemradio");
      btn.setAttribute("aria-checked", String(active));
      const lbl = el("span", mode.label, "col-popover-label");
      btn.append(lbl);
      if (active) {
        const chk = el("span", "", "col-popover-check");
        chk.append(icon(ICONS.check, 13));
        btn.append(chk);
      }
      btn.addEventListener("click", () => {
        sortMode = /** @type {any} */ (mode.id);
        try {
          localStorage.setItem("lv_sort_mode", sortMode);
        } catch {
          // Ignore storage errors
        }
        updateSortTitle();
        closeColumnPopover();
        renderList().catch(() => {});
      });
      pop.append(btn);
    }
    openPopover(sortWrap, sortBtn, pop);
  });

  filterToggleBtn.addEventListener("click", () => {
    inlineFilterOpen = !inlineFilterOpen;
    if (!inlineFilterOpen) {
      inlineFilterQuery = "";
      inlineFilterInput.value = "";
      inlineClearBtn.classList.add("hidden");
      inlineFilterRow.classList.add("hidden");
      filterToggleBtn.classList.remove("active");
      renderList().catch(() => {});
    } else {
      inlineFilterRow.classList.remove("hidden");
      filterToggleBtn.classList.add("active");
      inlineFilterInput.focus();
    }
  });

  inlineFilterInput.addEventListener("input", () => {
    inlineFilterQuery = inlineFilterInput.value;
    inlineClearBtn.classList.toggle("hidden", !inlineFilterQuery);
    filterToggleBtn.classList.toggle("active", inlineFilterOpen || Boolean(inlineFilterQuery.trim()));
    renderList().catch(() => {});
  });

  inlineFilterInput.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      inlineFilterQuery = "";
      inlineFilterInput.value = "";
      inlineFilterOpen = false;
      inlineClearBtn.classList.add("hidden");
      inlineFilterRow.classList.add("hidden");
      filterToggleBtn.classList.remove("active");
      renderList().catch(() => {});
    }
  });

  inlineClearBtn.addEventListener("click", () => {
    inlineFilterQuery = "";
    inlineFilterInput.value = "";
    inlineClearBtn.classList.add("hidden");
    inlineFilterInput.focus();
    renderList().catch(() => {});
  });

  const trashBanner = el("div", "", "trash-bar");
  if (navSection === "trash" && deletedItems.length > 0) {
    trashBanner.append(el("span", "Purge auto après 30 jours"));
    const emptyBtn = el("button", "Vider la corbeille", "btn btn-danger btn-sm");
    emptyBtn.type = "button";
    emptyBtn.addEventListener("click", async () => {
      if (activeAccountId) {
        await api({ cmd: "empty_trash", account_id: activeAccountId });
      } else if (allowedVaultSet) {
        for (const item of deletedItems) {
          await api({ cmd: "purge_item", item_id: item.id });
        }
      } else {
        await api({ cmd: "empty_trash" });
      }
      selectedItem = "";
      showToast("Corbeille vidée définitivement.");
      await draw();
    });
    trashBanner.append(emptyBtn);
  }

  const list = el("div", "", "items-list");
  let searchSeq = 0;

  async function renderList() {
    const seq = ++searchSeq;
    const q = appliedSearchQuery.trim();
    let items;
    if (navSection === "archived") {
      items = q ? rankItemsForSearch(archivedItems, q) : [...archivedItems];
    } else if (navSection === "trash") {
      items = q ? rankItemsForSearch(deletedItems, q) : [...deletedItems];
    } else if (q) {
      items = await api({ cmd: "search", query: q });
      if (seq !== searchSeq) return;
      if (allowedVaultSet) {
        items = items.filter((/** @type {any} */ item) => allowedVaultSet.has(item.vault_id));
      }
    } else if (navSection === "vault" && selectedVault) {
      items = await api({ cmd: "list_items", vault_id: selectedVault });
      if (seq !== searchSeq) return;
    } else if (navSection === "favorites") {
      items = allItems.filter((item) => item.favorite);
    } else if (navSection === "tag" && selectedTag) {
      items = allItems.filter((item) => Array.isArray(item.tags) && item.tags.includes(selectedTag));
    } else {
      items = [...allItems];
    }

    lastScopeItems = items;

    if (categoryFilter !== "all") {
      items = items.filter((/** @type {any} */ item) => item.kind === categoryFilter);
    }

    const inlineQ = inlineFilterQuery.trim();
    if (inlineQ) {
      items = items.filter((/** @type {any} */ item) => matchesInlineListFilter(item, inlineQ));
    }

    if (!q) {
      items.sort((/** @type {any} */ a, /** @type {any} */ b) => compareDesktopItems(a, b, sortMode));
    }

    await hydrateCachedFavicons(items);

    list.replaceChildren();
    if (
      navSection === "all" &&
      !q &&
      !inlineQ &&
      categoryFilter === "all" &&
      !isDefaultManagerBannerDismissed()
    ) {
      if (!defaultManagerEnvRequested) {
        defaultManagerEnvRequested = true;
        refreshDefaultManagerEnv(false)
          .then(() => {
            if (defaultManagerHasRecommendations(defaultManagerEnv)) {
              renderList().catch(() => {});
            }
          })
          .catch(() => {});
      }
      if (defaultManagerHasRecommendations(defaultManagerEnv)) {
        list.append(buildDefaultManagerQuickBanner(defaultManagerEnv));
      }
    }
    if (!items.length) {
      list.append(
        el(
          "div",
          q || inlineQ
            ? "Aucun résultat."
            : navSection === "favorites"
              ? "Aucun favori pour le moment."
              : navSection === "archived"
                ? "Aucun élément archivé."
                : navSection === "trash"
                  ? "Aucun élément récemment supprimé."
                  : navSection === "tag"
                    ? `Aucun élément avec le tag « ${selectedTag} ».`
                    : "Aucun élément ici.",
          "empty-list",
        ),
      );
      return;
    }

    const activeSortMeta = SORT_MODES.find((m) => m.id === sortMode);
    const groupByField = !q && activeSortMeta?.groupBy ? activeSortMeta.groupBy : null;
    let lastBucketKey = "";

    for (const item of items) {
      if (groupByField) {
        const ts = itemTimestampForSort(item, groupByField);
        const bucket = formatMonthBucket(ts);
        if (bucket.key !== lastBucketKey) {
          lastBucketKey = bucket.key;
          list.append(el("div", bucket.label, "month-header"));
        }
      }

      const row = el("button", "", "item-row");
      row.type = "button";
      if (item.id === selectedItem && activeView === "item") row.classList.add("active");
      const av = makeItemIcon(item, "md");
      const meta = el("span", "", "item-meta");
      const rawSub = item.subtitle || item.username || item.urls?.[0] || kindLabel(item.kind);
      const subText =
        navSection === "trash"
          ? `Expire dans ${daysRemainingInTrash(item.deleted_at)} j`
          : // The setting hides what a line gives away: a user name, a card's digits, a name, how a note begins.
            currentSettings?.privacy_mask_subtitles && (item.username || item.subtitle)
            ? "••••••••"
            : rawSub;
      meta.append(
        el("span", item.title || "Sans titre", "item-title"),
        el("span", subText, "item-sub"),
      );
      row.append(av, meta);
      const trailing = el("span", "", "row-trailing");
      if (item.favorite && navSection !== "trash") {
        const star = el("span", "", "star-dot");
        star.append(icon(ICONS.star, 13));
        trailing.append(star);
      }
      if (item.has_totp && navSection !== "trash") trailing.append(el("span", "2FA", "badge-2fa"));
      if (trailing.childElementCount) row.append(trailing);

      row.addEventListener("click", () => {
        selectedItem = item.id;
        activeView = "item";
        draw().catch(() => {});
      });
      list.append(row);
    }
  }

  container.append(bar, inlineFilterRow);
  if (navSection === "trash" && deletedItems.length > 0) container.append(trashBanner);
  container.append(list);
  await renderList();
}

/** @returns {HTMLElement} */
function buildEmptyVaultIllustration() {
  const wrap = el("div", "", "empty-illustration");
  wrap.setAttribute("aria-hidden", "true");
  const svgNs = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(svgNs, "svg");
  svg.setAttribute("viewBox", "0 0 240 240");
  svg.setAttribute("fill", "none");

  /**
   * @param {string} tag
   * @param {Record<string, string>} attrs
   * @param {SVGElement} [parent]
   */
  function addSvg(tag, attrs, parent = svg) {
    const node = document.createElementNS(svgNs, tag);
    for (const [key, val] of Object.entries(attrs)) {
      node.setAttribute(key, val);
    }
    parent.append(node);
    return node;
  }

  /* Soft decorative rays above the vault */
  const rays = [
    ["120", "16", "120", "28"],
    ["88", "24", "93", "35"],
    ["152", "24", "147", "35"],
    ["62", "44", "71", "52"],
    ["178", "44", "169", "52"],
  ];
  for (const [x1, y1, x2, y2] of rays) {
    addSvg("line", {
      x1,
      y1,
      x2,
      y2,
      stroke: "currentColor",
      "stroke-opacity": "0.18",
      "stroke-width": "2.2",
      "stroke-linecap": "round",
    });
  }

  /* Top tilted padlock */
  const lockGroup = addSvg("g", { transform: "translate(106 30) rotate(14 20 20)" });
  addSvg(
    "path",
    {
      d: "M12 18V12a8 8 0 0 1 16 0v6",
      stroke: "currentColor",
      "stroke-opacity": "0.2",
      "stroke-width": "2.4",
      "stroke-linecap": "round",
    },
    lockGroup,
  );
  addSvg(
    "rect",
    {
      x: "4",
      y: "18",
      width: "32",
      height: "26",
      rx: "6",
      fill: "currentColor",
      "fill-opacity": "0.06",
      stroke: "currentColor",
      "stroke-opacity": "0.22",
      "stroke-width": "2",
    },
    lockGroup,
  );

  /* Left tilted document / secure note */
  const docGroup = addSvg("g", { transform: "translate(28 74) rotate(-26 22 26)" });
  addSvg(
    "rect",
    {
      x: "0",
      y: "0",
      width: "44",
      height: "54",
      rx: "6",
      fill: "currentColor",
      "fill-opacity": "0.05",
      stroke: "currentColor",
      "stroke-opacity": "0.22",
      "stroke-width": "2",
    },
    docGroup,
  );
  addSvg(
    "line",
    {
      x1: "10",
      y1: "16",
      x2: "30",
      y2: "16",
      stroke: "currentColor",
      "stroke-opacity": "0.18",
      "stroke-width": "2",
      "stroke-linecap": "round",
    },
    docGroup,
  );
  addSvg(
    "line",
    {
      x1: "10",
      y1: "25",
      x2: "34",
      y2: "25",
      stroke: "currentColor",
      "stroke-opacity": "0.18",
      "stroke-width": "2",
      "stroke-linecap": "round",
    },
    docGroup,
  );

  /* Right tilted payment card */
  const cardGroup = addSvg("g", { transform: "translate(160 112) rotate(24 28 18)" });
  addSvg(
    "rect",
    {
      x: "0",
      y: "0",
      width: "56",
      height: "36",
      rx: "6",
      fill: "currentColor",
      "fill-opacity": "0.05",
      stroke: "currentColor",
      "stroke-opacity": "0.22",
      "stroke-width": "2",
    },
    cardGroup,
  );
  addSvg(
    "rect",
    {
      x: "1",
      y: "9",
      width: "54",
      height: "7",
      fill: "currentColor",
      "fill-opacity": "0.12",
    },
    cardGroup,
  );

  /* Upper-right small coin / token badge */
  addSvg("circle", {
    cx: "178",
    cy: "82",
    r: "16",
    fill: "currentColor",
    "fill-opacity": "0.05",
    stroke: "currentColor",
    "stroke-opacity": "0.22",
    "stroke-width": "2",
  });
  addSvg("circle", {
    cx: "178",
    cy: "82",
    r: "9",
    stroke: "currentColor",
    "stroke-opacity": "0.14",
    "stroke-width": "1.6",
  });

  /* Subtle ground shadow */
  addSvg("ellipse", {
    cx: "120",
    cy: "208",
    rx: "68",
    ry: "8",
    fill: "currentColor",
    "fill-opacity": "0.05",
  });

  /* Main circular vault door */
  addSvg("circle", {
    cx: "120",
    cy: "132",
    r: "68",
    fill: "var(--bg-detail)",
  });
  addSvg("circle", {
    cx: "120",
    cy: "132",
    r: "68",
    fill: "currentColor",
    "fill-opacity": "0.04",
    stroke: "currentColor",
    "stroke-opacity": "0.24",
    "stroke-width": "2.4",
  });
  addSvg("circle", {
    cx: "120",
    cy: "132",
    r: "56",
    fill: "var(--bg-detail)",
    stroke: "currentColor",
    "stroke-opacity": "0.18",
    "stroke-width": "2",
  });

  /* Four wheel spokes */
  const spokes = [
    ["88", "100", "105", "117"],
    ["152", "100", "135", "117"],
    ["88", "164", "105", "147"],
    ["152", "164", "135", "147"],
  ];
  for (const [x1, y1, x2, y2] of spokes) {
    addSvg("line", {
      x1,
      y1,
      x2,
      y2,
      stroke: "currentColor",
      "stroke-opacity": "0.24",
      "stroke-width": "7",
      "stroke-linecap": "round",
    });
    addSvg("line", {
      x1,
      y1,
      x2,
      y2,
      stroke: "var(--bg-detail)",
      "stroke-width": "3",
      "stroke-linecap": "round",
    });
  }

  /* Center lock hub + keyhole */
  addSvg("circle", {
    cx: "120",
    cy: "132",
    r: "22",
    fill: "var(--bg-detail)",
    stroke: "currentColor",
    "stroke-opacity": "0.26",
    "stroke-width": "2.4",
  });
  addSvg("circle", {
    cx: "120",
    cy: "132",
    r: "15",
    fill: "currentColor",
    "fill-opacity": "0.07",
    stroke: "currentColor",
    "stroke-opacity": "0.14",
    "stroke-width": "1.6",
  });
  addSvg("path", {
    d: "M120 124a4 4 0 0 1 2.2 7.3l1.1 8.7h-6.6l1.1-8.7A4 4 0 0 1 120 124Z",
    fill: "currentColor",
    "fill-opacity": "0.34",
  });

  wrap.append(svg);
  return wrap;
}

/**
 * @param {HTMLElement} inner
 * @param {any[]} vaults
 * @param {Map<string, any>} vaultMap
 */
async function drawItemView(inner, vaults, vaultMap) {
  if (!selectedItem) {
    const empty = el("div", "", "empty-state");
    const activeVault = navSection === "vault" ? vaultMap.get(selectedVault) : null;
    empty.append(buildEmptyVaultIllustration());

    if (navSection === "archived") {
      empty.append(
        el("h3", "Éléments archivés"),
        el(
          "p",
          "Les éléments archivés restent chiffrés localement mais n'apparaissent plus dans vos coffres ni dans l'extension.",
        ),
      );
    } else if (navSection === "trash") {
      empty.append(
        el("h3", "Récemment supprimé"),
        el(
          "p",
          "Les éléments supprimés restent récupérables 30 jours avant d'être détruits définitivement.",
        ),
      );
    } else if (activeVault && activeVault.kind === "shared") {
      empty.append(
        el("h3", activeVault.name),
        el(
          "p",
          activeVault.shared
            ? "Coffre partagé chiffré de bout en bout."
            : "Coffre privé, chiffré sur vos appareils. Partagez-le quand vous voulez.",
        ),
      );
      const actions = el("div", "", "actions-row");
      const shareBtn = el(
        "button",
        activeVault.shared ? "Gérer le partage" : "Partager ce coffre",
        "btn btn-secondary",
      );
      shareBtn.type = "button";
      shareBtn.addEventListener("click", () => openVaultPage(activeVault.id, "people"));
      const accessBtn = el("button", "Gérer l'accès", "btn btn-secondary");
      accessBtn.type = "button";
      accessBtn.addEventListener("click", () => openVaultPage(activeVault.id, "apps"));
      actions.append(shareBtn, accessBtn);

      if (activeVault.can_manage) {
        const delVault = el("button", "Supprimer ce coffre", "btn btn-danger");
        delVault.type = "button";
        delVault.addEventListener("click", async () => {
          const ok = window.confirm(
            `Supprimer définitivement le coffre « ${activeVault.name} » et tous ses éléments ? Ils ne pourront pas être récupérés.`,
          );
          if (!ok) return;
          try {
            await api({ cmd: "delete_vault", vault_id: activeVault.id });
            selectedVault = vaults.find((v) => v.kind === "personal")?.id || "";
            navSection = "all";
            showToast("Coffre supprimé.");
            await draw();
          } catch (error) {
            showToast(errorMessage(error));
          }
        });
        actions.append(delVault);
      }
      empty.append(actions);
    }
    inner.append(empty);
    return;
  }

  const item = await api({ cmd: "get_item", item_id: selectedItem });
  const itemVault = vaultMap.get(item.vault_id);

  if (item.deleted) {
    const banner = el("div", "", "item-status-banner trash");
    const daysLeft = daysRemainingInTrash(item.deleted_at);
    banner.append(
      el(
        "span",
        `Dans la corbeille · suppression définitive dans ${daysLeft} jour${daysLeft > 1 ? "s" : ""}.`,
      ),
    );
    const bActs = el("div", "", "actions-row");
    const restoreBtn = el("button", "Restaurer", "btn btn-primary btn-sm");
    restoreBtn.type = "button";
    restoreBtn.addEventListener("click", async () => {
      await api({ cmd: "restore_item", item_id: item.id });
      navSection = "all";
      showToast("Élément restauré.");
      await draw();
    });
    const purgeBtn = el("button", "Supprimer définitivement", "btn btn-danger btn-sm");
    purgeBtn.type = "button";
    purgeBtn.addEventListener("click", async () => {
      await api({ cmd: "purge_item", item_id: item.id });
      selectedItem = "";
      showToast("Élément détruit définitivement.");
      await draw();
    });
    bActs.append(restoreBtn, purgeBtn);
    banner.append(bActs);
    inner.append(banner);
  } else if (item.archived) {
    const banner = el("div", "", "item-status-banner");
    banner.append(el("span", "Cet élément est archivé et masqué des vues courantes."));
    const bActs = el("div", "", "actions-row");
    const unarchiveBtn = el("button", "Désarchiver", "btn btn-primary btn-sm");
    unarchiveBtn.type = "button";
    unarchiveBtn.addEventListener("click", async () => {
      await api({ cmd: "archive_item", item_id: item.id, archived: false });
      navSection = "all";
      showToast("Élément désarchivé.");
      await draw();
    });
    const trashBtn = el("button", "Supprimer", "btn btn-danger btn-sm");
    trashBtn.type = "button";
    trashBtn.addEventListener("click", async () => {
      await api({ cmd: "delete_item", item_id: item.id });
      selectedItem = "";
      showToast("Déplacé vers Récemment supprimé.");
      await draw();
    });
    bActs.append(unarchiveBtn, trashBtn);
    banner.append(bActs);
    inner.append(banner);
  }

  const passkeyRec = findPasskeyRecommendation(item);
  if (passkeyRec) {
    let passkeyExpanded = true;
    const pkCard = el("div", "", "passkey-banner");
    const pkHead = el("button", "", "passkey-banner-head");
    pkHead.type = "button";
    const pkHeadLeft = el("span", "", "passkey-banner-title-wrap");
    pkHeadLeft.append(
      icon(ICONS.key, 15),
      el("strong", "Clé d'accès disponible", "passkey-banner-title"),
    );
    const pkChevron = el("span", "", "passkey-banner-chevron");
    pkChevron.append(icon(ICONS.chevronDown, 15));
    pkHead.append(pkHeadLeft, pkChevron);

    const pkBody = el("div", "", "passkey-banner-body");
    pkBody.append(
      el(
        "p",
        "Vous pouvez désormais utiliser une clé d'accès pour cet élément. Cela est plus facile et plus sûr qu'un mot de passe.",
        "passkey-banner-text",
      ),
    );
    const pkActions = el("div", "", "actions-row");
    const usePkBtn = el("button", "Utiliser une clé d'accès", "btn btn-secondary btn-sm");
    usePkBtn.type = "button";
    usePkBtn.addEventListener("click", async () => {
      try {
        await api({ cmd: "open_external_url", url: passkeyRec.setupUrl });
        showToast(`Page de sécurité ${passkeyRec.service} ouverte dans votre navigateur.`);
      } catch (error) {
        showToast(errorMessage(error));
      }
    });
    const ignorePkBtn = el("button", "Ignorer", "btn btn-ghost btn-sm");
    ignorePkBtn.type = "button";
    ignorePkBtn.addEventListener("click", () => {
      dismissPasskeyForItem(item.id);
      pkCard.remove();
    });
    pkActions.append(usePkBtn, ignorePkBtn);
    pkBody.append(pkActions);

    pkHead.addEventListener("click", () => {
      passkeyExpanded = !passkeyExpanded;
      pkBody.hidden = !passkeyExpanded;
      pkCard.classList.toggle("is-collapsed", !passkeyExpanded);
    });

    pkCard.append(pkHead, pkBody);
    inner.append(pkCard);
  }

  const head = el("div", "", "detail-head");
  const identity = el("div", "", "detail-identity");
  identity.append(makeItemIcon(item, "lg"));
  const titleWrap = el("div");
  titleWrap.append(el("h2", item.title || "Sans titre", "detail-title"));
  if (item.urls?.[0]) {
    titleWrap.append(el("p", item.urls[0], "detail-sub"));
  } else {
    titleWrap.append(el("p", kindLabel(item.kind), "detail-sub"));
  }
  if (itemVault) titleWrap.append(el("span", itemVault.name, "vault-pill"));
  identity.append(titleWrap);

  const actions = el("div", "", "actions-row");
  if (!item.deleted && !item.archived && !item.autofill_only) {
    const favBtn = el("button", "", `btn-icon${item.favorite ? " is-starred" : ""}`);
    favBtn.type = "button";
    favBtn.title = item.favorite ? "Retirer des favoris" : "Ajouter aux favoris";
    favBtn.append(icon(ICONS.star, 16));
    favBtn.addEventListener("click", async () => {
      await api({ cmd: "toggle_favorite", item_id: item.id, favorite: !item.favorite });
      await draw();
    });

    const editBtn = el("button", "Modifier", "btn btn-secondary btn-sm");
    editBtn.type = "button";
    editBtn.addEventListener("click", () => {
      openItemEditor(item.kind, vaults, item);
    });

    const copyToVaultBtn = el("button", "Ajouter aussi à…", "btn btn-secondary btn-sm");
    copyToVaultBtn.type = "button";
    copyToVaultBtn.title = "Mettre cet élément dans d'autres coffres sans le retirer d'ici : les copies restent identiques";
    copyToVaultBtn.addEventListener("click", () => {
      copyItemState = { item, selectedVaultIds: new Set() };
      draw().catch(() => {});
    });

    const archiveBtn = el("button", "Archiver", "btn btn-secondary btn-sm");
    archiveBtn.type = "button";
    archiveBtn.addEventListener("click", async () => {
      await api({ cmd: "archive_item", item_id: item.id, archived: true });
      selectedItem = "";
      showToast("Élément archivé.");
      await draw();
    });

    const deleteBtn = el("button", "Supprimer", "btn btn-danger btn-sm");
    deleteBtn.type = "button";
    deleteBtn.addEventListener("click", async () => {
      await api({ cmd: "delete_item", item_id: item.id });
      selectedItem = "";
      showToast("Déplacé vers Récemment supprimé.");
      await draw();
    });

    actions.append(favBtn, editBtn, copyToVaultBtn, archiveBtn, deleteBtn);
  }
  head.append(identity, actions);
  inner.append(head);

  if (item.autofill_only) {
    const afBanner = el("div", "", "item-status-banner");
    afBanner.append(
      el(
        "span",
        "Mode Remplissage seul · les mots de passe restent masqués ici et s'utilisent uniquement via le remplissage automatique dans le navigateur.",
      ),
    );
    inner.append(afBanner);
  }

  const linkedBanner = el("div", "", "item-status-banner item-linked-banner");
  linkedBanner.hidden = true;
  inner.append(linkedBanner);
  drawLinkedCopies(item, linkedBanner).catch(() => {});

  /**
   * @param {string} label
   * @param {string} value
   * @param {{ secret?: boolean, cardNumber?: boolean, primaryCopy?: boolean, showStrength?: boolean, isUrl?: boolean }} [opts]
   */
  function makeDetailRow(label, value, opts = {}) {
    const row = el("div", "", "group-row");
    const copyCol = el("div", "", "group-copy");
    if (opts.secret || opts.cardNumber) {
      let baseRevealed = Boolean(currentSettings?.always_reveal_passwords);
      const maskedText = opts.cardNumber ? maskCardNumber(value) : "••••••••••••";
      const valNode = el("span", "", "group-value group-value-mono");
      copyCol.append(el("span", label, "group-label"), valNode);
      const btns = el("div", "", "actions-row");

      if (opts.showStrength && value) {
        const strength = evaluatePasswordStrength(value);
        if (strength) {
          const colorMap = {
            strong: "#248a3d",
            good: "#68b92e",
            medium: "#f59e0b",
            weak: "#ff3b30",
          };
          const badge = el("span", "", `pwd-strength-pill tone-${strength.tone}`);
          const ring = makeRingSvg(strength.ratio, colorMap[strength.tone], 16);
          badge.append(el("span", strength.label), ring.svg);
          btns.append(badge);
        }
      }

      const revealBtn = el("button", "", "btn-icon");
      revealBtn.type = "button";
      revealBtn.title = "Afficher ou masquer";

      const updateVisibility = (/** @type {boolean} */ flip) => {
        const shown = flip ? !baseRevealed : baseRevealed;
        valNode.textContent = shown ? value || "-" : value ? maskedText : "-";
        revealBtn.replaceChildren(icon(shown ? ICONS.eyeOff : ICONS.eye, 16));
      };
      updateVisibility(optionKeyHeld && Boolean(currentSettings?.hold_option_to_reveal));
      secretRowUpdaters.push(updateVisibility);

      revealBtn.addEventListener("click", () => {
        baseRevealed = !baseRevealed;
        updateVisibility(optionKeyHeld && Boolean(currentSettings?.hold_option_to_reveal));
      });

      const largeBtn = el("button", "", "btn-icon");
      largeBtn.type = "button";
      largeBtn.title = "Gros caractères";
      largeBtn.disabled = !value;
      largeBtn.append(icon(ICONS.largeType, 15));
      largeBtn.addEventListener("click", () => {
        openLargeType(label, value).catch(() => {});
      });

      const copyBtn = el(
        "button",
        "Copier",
        opts.primaryCopy ? "btn btn-primary btn-sm" : "btn btn-secondary btn-sm",
      );
      copyBtn.type = "button";
      copyBtn.disabled = !value;
      copyBtn.addEventListener("click", async () => {
        await api({ cmd: "copy", text: value });
        copiedToast(label);
      });
      btns.append(largeBtn, revealBtn, copyBtn);
      row.append(copyCol, btns);
    } else if (opts.isUrl && value) {
      const normalizedUrl = /^https?:\/\//i.test(value) ? value : `https://${value}`;
      const linkBtn = el("button", value, "group-value group-url-link");
      linkBtn.type = "button";
      linkBtn.title = `Ouvrir ${normalizedUrl}`;
      linkBtn.addEventListener("click", async () => {
        try {
          await api({ cmd: "open_external_url", url: normalizedUrl });
        } catch (error) {
          showToast(errorMessage(error));
        }
      });
      copyCol.append(el("span", label, "group-label"), linkBtn);
      const copyBtn = el("button", "Copier", "btn btn-secondary btn-sm");
      copyBtn.type = "button";
      copyBtn.addEventListener("click", async () => {
        await api({ cmd: "copy", text: value });
        copiedToast(label);
      });
      row.append(copyCol, copyBtn);
    } else {
      copyCol.append(el("span", label, "group-label"), el("span", value || "-", "group-value"));
      const copyBtn = el("button", "Copier", "btn btn-secondary btn-sm");
      copyBtn.type = "button";
      copyBtn.disabled = !value;
      copyBtn.addEventListener("click", async () => {
        await api({ cmd: "copy", text: value });
        copiedToast(label);
      });
      row.append(copyCol, copyBtn);
    }
    return row;
  }

  /* Core card: Login credentials + TOTP + URLs + unsectioned custom fields */
  const mainCard = el("div", "", "group-card");

  if (item.username || item.kind === "login") {
    mainCard.append(makeDetailRow("Nom d'utilisateur", item.username || ""));
  }

  if (Array.isArray(item.passkeys) && item.passkeys.length > 0) {
    for (const pk of item.passkeys) {
      const pkRow = el("div", "", "group-row passkey-row");
      const pkCopy = el("div", "", "group-copy");
      const pkLabel = el("span", "passkey", "group-label passkey-row-label");
      const createdText = formatPasskeyCreatedLabel(pk.created_at_unix);
      const pkVal = el("span", createdText, "group-value passkey-row-date");
      const detailsParts = [pk.rp_id, pk.user_name].filter(Boolean);
      if (detailsParts.length) {
        pkRow.title = `Passkey · ${detailsParts.join(" · ")}`;
      }
      pkCopy.append(pkLabel, pkVal);

      const pkRight = el("div", "", "passkey-row-right");
      if (!item.deleted && !item.archived && !item.autofill_only && pk.credential_id) {
        const delPkBtn = el("button", "", "btn-icon passkey-delete-btn");
        delPkBtn.type = "button";
        delPkBtn.title = "Supprimer cette passkey";
        delPkBtn.append(icon(ICONS.trash, 14));
        delPkBtn.addEventListener("click", async () => {
          const confirmed = window.confirm(
            `Supprimer cette passkey ?\nLa clé d'accès${pk.rp_id ? ` pour ${pk.rp_id}` : ""} sera retirée de cette fiche.`,
          );
          if (!confirmed) return;
          try {
            await api({
              cmd: "remove_passkey",
              item_id: item.id,
              credential_id: pk.credential_id,
            });
            showToast("Passkey supprimée.");
            await draw();
          } catch (error) {
            showToast(errorMessage(error));
          }
        });
        pkRight.append(delPkBtn);
      }
      const pkGlyph = el("span", "", "passkey-row-glyph");
      pkGlyph.append(createPasskeyGlyphSvg(21));
      pkRight.append(pkGlyph);

      pkRow.append(pkCopy, pkRight);
      mainCard.append(pkRow);
    }
  }

  if (item.autofill_only && (item.has_password || item.kind === "login")) {
    const row = el("div", "", "group-row");
    const copyCol = el("div", "", "group-copy");
    copyCol.append(
      el("span", "Mot de passe", "group-label"),
      el("span", "•••••••••••• (masqué · Remplissage seul)", "group-value group-value-mono"),
    );
    row.append(copyCol);
    mainCard.append(row);
  } else if (item.password || item.kind === "login") {
    mainCard.append(
      makeDetailRow("Mot de passe", item.password || "", {
        secret: true,
        primaryCopy: true,
        showStrength: true,
      }),
    );
  }

  if (item.totp) {
    const totpRow = el("div", "", "group-row totp-row");
    const totpCopy = el("div", "", "group-copy");
    const codeLine = el("div", "", "totp-inline-line");
    const codeNode = el("span", formatTotp(item.totp), "totp-digits");
    const period = Math.max(1, Number(item.totp_period || 30));
    const initialLeft = Math.max(0, Number(item.totp_seconds || 0));
    const ringColorFor = (/** @type {number} */ sec) =>
      sec <= 5 ? "#ff3b30" : sec <= 10 ? "#f59e0b" : "#34c759";
    const ring = makeRingSvg(initialLeft / period, ringColorFor(initialLeft), 17);
    const leftNode = el("span", String(initialLeft), "totp-timer");
    const countdownWrap = el("span", "", "totp-countdown");
    countdownWrap.append(ring.svg, leftNode);
    codeLine.append(codeNode, countdownWrap);
    totpCopy.append(el("span", "Mot de passe à usage unique", "group-label"), codeLine);

    const right = el("div", "", "actions-row");
    let currentCode = String(item.totp);
    const largeCodeBtn = el("button", "", "btn-icon");
    largeCodeBtn.type = "button";
    largeCodeBtn.title = "Gros caractères";
    largeCodeBtn.append(icon(ICONS.largeType, 15));
    largeCodeBtn.addEventListener("click", () => {
      openLargeType("Mot de passe à usage unique", formatTotp(currentCode)).catch(() => {});
    });
    const moveCodeBtn = el("button", "Déplacer", "btn btn-secondary btn-sm");
    moveCodeBtn.type = "button";
    moveCodeBtn.title = "Déplacer ce code 2FA vers une autre fiche";
    moveCodeBtn.addEventListener("click", () => {
      openMoveTotpModal(item).catch((err) => showToast(errorMessage(err)));
    });
    const copyCode = el("button", "Copier", "btn btn-secondary btn-sm");
    copyCode.type = "button";
    copyCode.addEventListener("click", async () => {
      const next = await api({ cmd: "totp", item_id: item.id });
      currentCode = String(next.code || currentCode);
      await api({ cmd: "copy", text: currentCode });
      copiedToast("Code 2FA");
    });
    right.append(largeCodeBtn, moveCodeBtn, copyCode);
    totpRow.append(totpCopy, right);
    mainCard.append(totpRow);

    totpTimer = window.setInterval(async () => {
      try {
        const next = await api({ cmd: "totp", item_id: item.id });
        currentCode = String(next.code || "");
        const rem = Math.max(0, Number(next.seconds_remaining || 0));
        const p = Math.max(1, Number(next.period || period));
        codeNode.textContent = formatTotp(currentCode);
        leftNode.textContent = String(rem);
        ring.arc.setAttribute(
          "stroke-dashoffset",
          (ring.circumference * (1 - Math.min(1, rem / p))).toFixed(2),
        );
        ring.arc.setAttribute("stroke", ringColorFor(rem));
      } catch {
        // Ignore tick while switching item
      }
    }, 1000);
  } else if (item.totp_uri || item.totp_error) {
    const totpErrRow = el("div", "", "group-row");
    const totpErrCopy = el("div", "", "group-copy");
    totpErrCopy.append(
      el("span", "Mot de passe à usage unique", "group-label"),
      el(
        "span",
        `Clé 2FA illisible (${item.totp_error || "format non reconnu"}) — modifiez la fiche pour la corriger.`,
        "group-value totp-error-text",
      ),
    );
    totpErrRow.append(totpErrCopy);
    mainCard.append(totpErrRow);
  }

  if (Array.isArray(item.urls)) {
    item.urls.forEach((/** @type {string} */ siteUrl, /** @type {number} */ idx) => {
      if (siteUrl) {
        mainCard.append(
          makeDetailRow(idx === 0 ? "Site web" : `Site web ${idx + 1}`, siteUrl, { isUrl: true }),
        );
      }
    });
  }

  const customFields = Array.isArray(item.custom_fields) ? item.custom_fields : [];
  const recoveryFields = customFields.filter((/** @type {any} */ f) => f.kind === "recovery_codes");
  const isStrictHostMatch = customFields.some(
    (/** @type {any} */ f) =>
      f.kind === "strict_host_match" &&
      ["true", "1", "yes", "oui"].includes(String(f.value || "").trim().toLowerCase()),
  );
  if (isStrictHostMatch) {
    mainCard.append(
      makeDetailRow("Correspondance URL", "Stricte sur ce sous-domaine uniquement"),
    );
  }
  const regularCustomFields = customFields.filter(
    (/** @type {any} */ f) => f.kind !== "recovery_codes" && f.kind !== "strict_host_match",
  );
  /** @type {Map<string, any[]>} */
  const sectionGroups = new Map();
  for (const field of regularCustomFields) {
    const sec = (field.section || "").trim();
    if (!sectionGroups.has(sec)) sectionGroups.set(sec, []);
    sectionGroups.get(sec)?.push(field);
  }

  /** @param {any} field */
  function isCardNumberField(field) {
    return item.kind === "card" && /num[eé]ro|card\s*number/i.test(field.name || "");
  }

  const rootFields = sectionGroups.get("") || [];
  for (const field of rootFields) {
    if (!field.name && !field.value) continue;
    mainCard.append(
      makeDetailRow(field.name || "Champ", field.value || "", {
        secret: field.kind === "password" || field.kind === "security",
        cardNumber: isCardNumberField(field),
      }),
    );
  }

  if (mainCard.childElementCount > 0) {
    inner.append(mainCard);
  }

  /* Named sections */
  for (const [secName, fields] of sectionGroups.entries()) {
    if (!secName) continue;
    const nonEmpty = fields.filter((f) => f.name || f.value);
    if (!nonEmpty.length) continue;
    inner.append(el("h3", secName, "detail-section-title"));
    const secCard = el("div", "", "group-card");
    for (const field of nonEmpty) {
      secCard.append(
        makeDetailRow(field.name || "Champ", field.value || "", {
          secret: field.kind === "password" || field.kind === "security",
          cardNumber: isCardNumberField(field),
        }),
      );
    }
    inner.append(secCard);
  }

  /* Recovery codes 2FA dedicated 2-column grid card */
  for (const recField of recoveryFields) {
    let entries = parseDesktopRecoveryCodes(recField.value);
    if (!entries.length) continue;
    let revealed = false;

    const recCard = el("div", "", "group-card recovery-card");
    const recHead = el("div", "", "recovery-head");
    const recTitle = el("span", "", "group-label");
    const recActions = el("div", "", "row-actions");
    const grid = el("div", "", "recovery-grid");

    const persistEntries = async (/** @type {Array<{ code: string, used: boolean }>} */ nextEntries) => {
      const serialized = JSON.stringify(nextEntries);
      const nextFields = customFields.map((/** @type {any} */ f) =>
        f === recField ? { ...f, value: serialized } : f,
      );
      await api({
        cmd: "put_item",
        vault_id: item.vault_id,
        item: {
          id: item.id,
          kind: item.kind,
          title: item.title,
          urls: item.urls || [],
          username: item.username || "",
          password: item.password || "",
          totp_uri: item.totp_uri || null,
          notes: item.notes || "",
          custom_fields: nextFields,
          tags: item.tags || [],
          favorite: Boolean(item.favorite),
        },
      });
      recField.value = serialized;
      entries = nextEntries;
      paintRecoveryGrid();
    };

    const visBtn = el("button", "Afficher", "btn btn-ghost btn-sm");
    visBtn.type = "button";
    visBtn.addEventListener("click", () => {
      revealed = !revealed;
      visBtn.textContent = revealed ? "Masquer" : "Afficher";
      paintRecoveryGrid();
    });

    const copyAllBtn = el("button", "Copier les codes", "btn btn-ghost btn-sm");
    copyAllBtn.type = "button";
    copyAllBtn.addEventListener("click", async () => {
      const active = entries.filter((e) => !e.used).map((e) => e.code);
      const text = (active.length ? active : entries.map((e) => e.code)).join("\n");
      await api({ cmd: "copy", text });
      showToast("Codes de secours copiés.");
    });

    const dlBtn = el("button", "Télécharger (.txt)", "btn btn-ghost btn-sm");
    dlBtn.type = "button";
    dlBtn.addEventListener("click", () => {
      const content = entries
        .map((e) => `${e.code}${e.used ? " (utilisé)" : ""}`)
        .join("\n");
      const blob = new Blob([content], { type: "text/plain;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `${(item.title || "localvault").replace(/[^a-z0-9_-]+/gi, "-").toLowerCase()}-codes-secours.txt`;
      a.click();
      URL.revokeObjectURL(url);
    });

    recActions.append(visBtn, copyAllBtn, dlBtn);
    recHead.append(recTitle, recActions);
    recCard.append(recHead, grid);

    function paintRecoveryGrid() {
      const available = entries.filter((e) => !e.used).length;
      recTitle.textContent = `${recField.name || "Codes de secours 2FA"} · ${available}/${entries.length} disponibles`;
      grid.replaceChildren();
      entries.forEach((entry, idx) => {
        const pill = el("div", "", `recovery-pill${entry.used ? " is-used" : ""}`);
        const codeBtn = el(
          "button",
          revealed ? entry.code : `${entry.code.slice(0, 2)}••••${entry.code.slice(-2)}`,
          "recovery-pill-code",
        );
        codeBtn.type = "button";
        codeBtn.title = "Cliquer pour copier ce code";
        codeBtn.addEventListener("click", async () => {
          await api({ cmd: "copy", text: entry.code });
          showToast("Code de secours copié.");
        });
        const usedBtn = el(
          "button",
          entry.used ? "✕" : "✓",
          `recovery-pill-toggle${entry.used ? " is-used" : ""}`,
        );
        usedBtn.type = "button";
        usedBtn.title = entry.used
          ? "Déjà utilisé · Cliquer pour marquer comme disponible"
          : "Marquer comme utilisé";
        usedBtn.setAttribute(
          "aria-label",
          entry.used ? "Code déjà utilisé, marquer comme disponible" : "Marquer ce code comme utilisé",
        );
        usedBtn.addEventListener("click", () => {
          const next = entries.map((e, i) => (i === idx ? { ...e, used: !e.used } : e));
          persistEntries(next);
        });
        pill.append(codeBtn, usedBtn);
        grid.append(pill);
      });
    }

    paintRecoveryGrid();
    inner.append(recCard);
  }

  /* Wi-Fi QR code card for Routeur Wi-Fi items */
  if (item.kind === "wifi") {
    const ssidField = customFields.find((/** @type {any} */ f) => /ssid|r[eé]seau/i.test(f.name || ""));
    const passField = customFields.find(
      (/** @type {any} */ f) =>
        f.kind === "password" && !/admin|cl[eé] api|api key|jeton|token/i.test(f.name || ""),
    );
    const secField = customFields.find((/** @type {any} */ f) => /s[eé]curit/i.test(f.name || ""));
    const ssid = (ssidField?.value || item.title || "").trim();
    const wifiPass = passField?.value || item.password || "";
    const wifiSec = secField?.value || "WPA";

    if (ssid) {
      const qrCard = el("div", "", "wifi-qr-card");
      qrCard.append(el("span", `Code QR Wi-Fi · ${ssid}`, "group-label"));
      const qrHolder = el("div", "", "qr-box");
      const loadQr = async () => {
        try {
          const res = await api({
            cmd: "wifi_qr",
            ssid,
            password: wifiPass,
            security: wifiSec,
          });
          qrHolder.innerHTML = res.svg;
        } catch {
          qrHolder.textContent = "Impossible de générer le code QR Wi-Fi.";
        }
      };

      if (currentSettings?.always_show_wifi_qr !== false) {
        qrCard.append(qrHolder);
        loadQr();
      } else {
        const showQrBtn = el("button", "Afficher le code QR Wi-Fi", "btn btn-secondary btn-sm");
        showQrBtn.type = "button";
        showQrBtn.addEventListener("click", () => {
          showQrBtn.remove();
          qrCard.append(qrHolder);
          loadQr();
        });
        qrCard.append(showQrBtn);
      }
      inner.append(qrCard);
    }
  }

  /* Notes card */
  if (item.notes) {
    const notesCard = el("div", "", "group-card");
    const noteRow = el("div", "", "group-row");
    const noteCopy = el("div", "", "group-copy");
    noteCopy.append(el("span", "Remarques", "group-label"));
    if (currentSettings?.markdown_notes !== false) {
      const mdWrap = el("div", "", "markdown-body");
      mdWrap.append(renderMarkdownSafe(item.notes));
      noteCopy.append(mdWrap);
    } else {
      noteCopy.append(el("span", item.notes, "group-value"));
    }
    noteRow.append(noteCopy);
    notesCard.append(noteRow);
    inner.append(notesCard);
  }

  /* Encrypted file attachments card */
  const attachments = Array.isArray(item.attachments) ? item.attachments : [];
  if (attachments.length > 0 || (!item.deleted && !item.autofill_only)) {
    const attCard = el("div", "", "group-card attachments-card");
    const attHead = el("div", "", "attachments-head");
    attHead.append(
      el(
        "span",
        attachments.length > 0
          ? `Pièces jointes chiffrées (${attachments.length})`
          : "Pièces jointes chiffrées",
        "group-label",
      ),
    );
    if (!item.deleted && !item.autofill_only) {
      const addAttBtn = el("button", "+ Joindre un fichier", "btn btn-ghost btn-sm");
      addAttBtn.type = "button";
      addAttBtn.addEventListener("click", async () => {
        try {
          addAttBtn.disabled = true;
          const res = await api({ cmd: "pick_attachment", item_id: item.id });
          if (res && !res.cancelled) {
            showToast("Fichier chiffré ajouté à la fiche.");
            await draw();
          }
        } catch (error) {
          showToast(errorMessage(error));
        } finally {
          addAttBtn.disabled = false;
        }
      });
      attHead.append(addAttBtn);
    }
    attCard.append(attHead);

    if (attachments.length === 0) {
      attCard.append(
        el(
          "p",
          "Aucune pièce jointe. Certificats (.p12, .pem), clés privées, licences, fichiers .env ou PDF jusqu'à 25 Mo.",
          "sec-note attachments-empty",
        ),
      );
    } else {
      const attList = el("div", "", "attachments-list");
      for (const att of attachments) {
        const row = el("div", "", "attachment-row");
        const meta = el("div", "", "attachment-meta");
        meta.append(
          el("span", att.name || "fichier", "attachment-name"),
          el(
            "span",
            `${formatAttachmentSize(Number(att.size || 0))}${att.mime ? ` · ${att.mime}` : ""}`,
            "attachment-sub",
          ),
        );
        const actions = el("div", "", "attachment-actions");
        if (isPreviewableAttachment(att) && !item.autofill_only) {
          const previewBtn = el("button", "Aperçu", "btn btn-ghost btn-sm");
          previewBtn.type = "button";
          previewBtn.addEventListener("click", async () => {
            try {
              const res = await api({
                cmd: "preview_attachment",
                item_id: item.id,
                attachment_id: att.id,
              });
              openAttachmentPreviewModal(res);
            } catch (error) {
              showToast(errorMessage(error));
            }
          });
          actions.append(previewBtn);
        }
        if (!item.autofill_only) {
          const saveBtn = el("button", "Enregistrer", "btn btn-secondary btn-sm");
          saveBtn.type = "button";
          saveBtn.addEventListener("click", async () => {
            try {
              const res = await api({
                cmd: "save_attachment",
                item_id: item.id,
                attachment_id: att.id,
              });
              if (res && !res.cancelled) {
                showToast(`Fichier enregistré : ${res.name || att.name}`);
              }
            } catch (error) {
              showToast(errorMessage(error));
            }
          });
          actions.append(saveBtn);
        }
        if (!item.deleted && !item.autofill_only) {
          const delBtn = el("button", "Supprimer", "btn btn-ghost btn-sm btn-danger-text");
          delBtn.type = "button";
          delBtn.addEventListener("click", async () => {
            try {
              await api({
                cmd: "remove_attachment",
                item_id: item.id,
                attachment_id: att.id,
              });
              showToast(`Pièce jointe « ${att.name} » supprimée.`);
              await draw();
            } catch (error) {
              showToast(errorMessage(error));
            }
          });
          actions.append(delBtn);
        }
        row.append(meta, actions);
        attList.append(row);
      }
      attCard.append(attList);
    }
    inner.append(attCard);
  }

  /* Tags chips */
  if (Array.isArray(item.tags) && item.tags.length && !item.deleted) {
    const tagsRow = el("div", "", "detail-tags-row");
    for (const tag of item.tags) {
      const chip = el("button", `# ${tag}`, "tag-chip");
      chip.type = "button";
      chip.addEventListener("click", () => {
        navSection = "tag";
        selectedTag = tag;
        draw().catch(() => {});
      });
      tagsRow.append(chip);
    }
    inner.append(tagsRow);
  }
}

/** @param {number} bytes */
function formatAttachmentSize(bytes) {
  if (!Number.isFinite(bytes) || bytes < 1024) return `${Math.max(0, Math.round(bytes || 0))} o`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1).replace(".", ",")} Ko`;
  return `${(bytes / (1024 * 1024)).toFixed(2).replace(".", ",")} Mo`;
}

/** @param {any} att */
function isPreviewableAttachment(att) {
  const size = Number(att?.size || 0);
  if (size > 512 * 1024) return false;
  const mime = String(att?.mime || "").toLowerCase();
  if (mime.startsWith("text/") || mime === "application/json" || mime === "application/x-pem-file") {
    return true;
  }
  const name = String(att?.name || "").toLowerCase();
  return /\.(txt|md|json|env|pem|key|pub|crt|cer|csv|xml|yml|yaml|toml|ini|cfg|conf|sh|log|lic|license)$/.test(
    name,
  );
}

/** @param {{ name?: string; mime?: string; size?: number; text?: string }} payload */
function openAttachmentPreviewModal(payload) {
  const backdrop = el("div", "", "modal-backdrop");
  const modal = el("div", "", "modal");
  modal.style.maxWidth = "640px";
  const head = el("div", "", "modal-header");
  head.append(
    el("h3", payload.name || "Aperçu de la pièce jointe"),
    el("span", formatAttachmentSize(Number(payload.size || 0)), "sec-note"),
  );
  const pre = document.createElement("pre");
  pre.className = "attachment-preview-pre";
  pre.textContent = String(payload.text || "");
  const actions = el("div", "", "actions-row");
  const copyBtn = el("button", "Copier le contenu", "btn btn-primary");
  copyBtn.type = "button";
  copyBtn.addEventListener("click", async () => {
    await api({ cmd: "copy", text: String(payload.text || "") });
    showToast("Contenu de la pièce jointe copié.");
  });
  const closeBtn = el("button", "Fermer", "btn btn-secondary");
  closeBtn.type = "button";
  closeBtn.addEventListener("click", () => backdrop.remove());
  actions.append(copyBtn, closeBtn);
  modal.append(head, pre, actions);
  backdrop.append(modal);
  wireBackdropDismiss(backdrop, () => backdrop.remove());
  document.body.append(backdrop);
}

/**
 * 1Password-style 2-step modal:
 * Step 1 ("picker"): "Que souhaitez-vous ajouter ?" category grid + search + import link
 * Step 2 ("editor"): Structured item form with typed fields, sections, tags, sticky vault footer
 * @param {any[]} vaults
 */
function drawItemModal(vaults) {
  const backdrop = el("div", "", "modal-backdrop");
  // Never dismiss the item editor on backdrop click/drag so selecting text in inputs
  // or misclicking near the modal edge can never wipe the user's draft.
  if (itemModalMode === "picker") {
    wireBackdropDismiss(backdrop, () => {
      itemModalMode = "closed";
      editorDraft = null;
      draw().catch(() => {});
    });
  }

  if (itemModalMode === "picker") {
    const modal = el("div", "", "picker-modal");
    modal.addEventListener("click", (event) => event.stopPropagation());

    const top = el("div", "", "picker-top");
    const closeBtn = el("button", "", "btn-icon");
    closeBtn.type = "button";
    closeBtn.setAttribute("aria-label", "Fermer");
    closeBtn.append(icon(ICONS.close, 16));
    closeBtn.addEventListener("click", () => {
      itemModalMode = "closed";
      draw().catch(() => {});
    });
    top.append(closeBtn);

    const heading = el("h2", "Que souhaitez-vous ajouter ?", "picker-title");

    const searchBox = el("div", "", "picker-search");
    const sIcon = el("span", "", "search-icon");
    sIcon.append(icon(ICONS.search, 14));
    const searchInput = document.createElement("input");
    searchInput.className = "search-input";
    searchInput.placeholder = "Rechercher une catégorie…";
    searchInput.value = pickerQuery;
    searchBox.append(sIcon, searchInput);

    const grid = el("div", "", "picker-grid");
    const moreWrap = el("div");

    function renderGrid() {
      const q = searchInput.value.trim().toLowerCase();
      pickerQuery = searchInput.value;
      const filtered = q
        ? CATEGORIES.filter(
            (c) =>
              c.label.toLowerCase().includes(q) ||
              c.plural.toLowerCase().includes(q) ||
              c.id.includes(q),
          )
        : pickerShowMore
          ? CATEGORIES
          : CATEGORIES.filter((c) => c.primary);

      grid.replaceChildren();
      for (const cat of filtered) {
        const card = el("button", "", "cat-card");
        card.type = "button";
        card.append(makeCategoryBadge(cat.id, "md"), el("span", cat.label, "cat-card-label"));
        card.addEventListener("click", () => {
          openItemEditor(cat.id, vaults, null);
        });
        grid.append(card);
      }

      if (!filtered.length) {
        grid.append(el("div", "Aucune catégorie trouvée.", "empty-list"));
      }

      moreWrap.replaceChildren();
      if (!q && !pickerShowMore) {
        const moreBtn = el("button", "", "more-cats-btn");
        moreBtn.type = "button";
        moreBtn.append(el("span", "Plus de catégories"));
        const iconsPreview = el("span", "", "more-cats-icons");
        for (const extra of CATEGORIES.filter((c) => !c.primary)) {
          iconsPreview.append(icon(extra.icon, 15));
        }
        moreBtn.append(iconsPreview);
        moreBtn.addEventListener("click", () => {
          pickerShowMore = true;
          renderGrid();
        });
        moreWrap.append(moreBtn);
      }
    }

    searchInput.addEventListener("input", renderGrid);
    searchInput.addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        const firstCard = /** @type {HTMLButtonElement | null} */ (grid.querySelector(".cat-card"));
        if (firstCard) {
          event.preventDefault();
          firstCard.click();
        }
      }
    });

    renderGrid();

    const footer = el("div", "", "picker-footer");
    const importBtn = el("button", "", "picker-import-link");
    importBtn.type = "button";
    importBtn.append(icon(ICONS.importIcon, 15), el("span", "Importer depuis un navigateur ou gestionnaire"));
    importBtn.addEventListener("click", () => {
      itemModalMode = "closed";
      activeView = "import";
      draw().catch(() => {});
    });
    footer.append(importBtn);

    modal.append(top, heading, searchBox, grid, moreWrap, footer);
    backdrop.append(modal);
    app?.append(backdrop);
    window.setTimeout(() => searchInput.focus(), 0);
    return;
  }

  /* Step 2: Structured Item Editor Modal */
  if (!editorDraft) return;
  const draft = editorDraft;
  let openFieldMenuSection = /** @type {string | null} */ (null);
  let vaultPickerOpen = false;
  let addingTag = false;
  let saving = false;

  const modal = el("form", "", "editor-modal");
  modal.addEventListener("click", (event) => {
    event.stopPropagation();
    const target = /** @type {HTMLElement | null} */ (event.target);
    if (
      (openFieldMenuSection !== null || vaultPickerOpen) &&
      !target?.closest(".editor-add-wrap") &&
      !target?.closest(".vault-picker-wrap")
    ) {
      openFieldMenuSection = null;
      vaultPickerOpen = false;
      renderEditorBody();
      renderFooter();
    }
  });

  /* Header */
  const header = el("div", "", "editor-header");
  if (!draft.isEdit) {
    const backBtn = el("button", "", "btn-icon");
    backBtn.type = "button";
    backBtn.title = "Changer de catégorie";
    backBtn.setAttribute("aria-label", "Retour aux catégories");
    backBtn.append(icon(ICONS.arrowLeft, 16));
    backBtn.addEventListener("click", () => {
      itemModalMode = "picker";
      draw().catch(() => {});
    });
    header.append(backBtn);
  } else {
    header.append(el("span"));
  }
  header.append(el("h2", draft.isEdit ? "Modifier l'élément" : "Nouvel élément"));
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", () => {
    itemModalMode = "closed";
    editorDraft = null;
    draw().catch(() => {});
  });
  header.append(closeBtn);

  const body = el("div", "", "editor-body");
  const footer = el("div", "", "editor-footer");
  const errorBox = el("p", "", "gate-error");
  errorBox.hidden = true;

  /** @param {string} sectionKey */
  function buildAddFieldButton(sectionKey, standalone = false) {
    const wrap = el("div", "", "editor-add-wrap");
    const btn = el(
      "button",
      "",
      standalone ? "editor-add-row editor-add-standalone" : "editor-add-row",
    );
    btn.type = "button";
    btn.append(el("span", "+ ajouter un autre champ"), icon(ICONS.chevronDown, 14));
    btn.addEventListener("click", (event) => {
      event.stopPropagation();
      vaultPickerOpen = false;
      openFieldMenuSection = openFieldMenuSection === sectionKey ? null : sectionKey;
      renderEditorBody();
    });
    wrap.append(btn);

    if (openFieldMenuSection === sectionKey) {
      const menu = el("div", "", "field-type-menu");
      for (const ft of FIELD_TYPES) {
        const opt = el("button", "", "field-type-opt");
        opt.type = "button";
        opt.append(el("span", ft.label));
        opt.addEventListener("click", (event) => {
          event.stopPropagation();
          openFieldMenuSection = null;
          if (ft.kind === "totp") {
            draft.totp_uri = draft.totp_uri || "";
            draft.showTotpRow = true;
          } else {
            draft.custom_fields.push({
              name: ft.defaultName,
              value: "",
              kind: ft.kind,
              section: sectionKey,
              placeholder: ft.placeholder,
            });
          }
          renderEditorBody();
        });
        menu.append(opt);
      }

      menu.append(el("div", "", "menu-sep"));

      const secOpt = el("button", "", "field-type-opt");
      secOpt.type = "button";
      secOpt.append(el("span", "Section"), el("small", "Regrouper plusieurs champs"));
      secOpt.addEventListener("click", (event) => {
        event.stopPropagation();
        openFieldMenuSection = null;
        const idx = draft.extraSections.length + 1;
        const name = idx === 1 ? "Nouvelle section" : `Section ${idx}`;
        draft.extraSections.push(name);
        draft.custom_fields.push({
          name: "Champ",
          value: "",
          kind: "text",
          section: name,
        });
        renderEditorBody();
      });
      menu.append(secOpt);
      wrap.append(menu);
    }

    return wrap;
  }

  /**
   * @param {any} field
   * @param {number} index
   */
  function buildCustomFieldRow(field, index) {
    const row = el("div", "", "editor-field-row");
    const main = el("div", "", "editor-field-main");

    const nameInput = document.createElement("input");
    nameInput.className = "editor-field-name";
    nameInput.value = field.name;
    nameInput.placeholder = "Nom du champ";
    nameInput.addEventListener("input", () => {
      field.name = nameInput.value;
    });

    const isRecovery = field.kind === "recovery_codes";
    const isSecret = field.kind === "password" || field.kind === "security";
    /** @type {HTMLInputElement | HTMLTextAreaElement} */
    let valInput;
    if (isRecovery) {
      const area = document.createElement("textarea");
      area.className = "editor-field-value input-mono editor-recovery-area";
      area.rows = 4;
      const existingEntries = parseDesktopRecoveryCodes(field.value);
      if (!field._usedSet) {
        field._usedSet = new Set(existingEntries.filter((e) => e.used).map((e) => e.code));
      }
      area.value = existingEntries.map((e) => e.code).join("\n");
      area.placeholder = field.placeholder || "Collez vos codes de secours (un par ligne)…";
      const updateFromText = () => {
        const parsed = parseDesktopRecoveryCodes(area.value).map((e) => ({
          code: e.code,
          used: field._usedSet.has(e.code),
        }));
        field.value = parsed.length ? JSON.stringify(parsed) : "";
      };
      area.addEventListener("input", updateFromText);
      valInput = area;
    } else {
      const inp = document.createElement("input");
      inp.className = isSecret ? "editor-field-value input-mono" : "editor-field-value";
      inp.type = isSecret ? "password" : field.kind === "email" ? "email" : "text";
      inp.value = field.value;
      inp.placeholder = field.placeholder || "Saisir une valeur";
      inp.addEventListener("input", () => {
        field.value = inp.value;
      });
      valInput = inp;
    }

    main.append(nameInput, valInput);
    const acts = el("div", "", "editor-field-actions");

    if (isSecret && valInput instanceof HTMLInputElement) {
      const secretInput = valInput;
      const eye = el("button", "", "btn-icon");
      eye.type = "button";
      eye.title = "Afficher ou masquer";
      eye.append(icon(ICONS.eye, 15));
      eye.addEventListener("click", () => {
        const shown = secretInput.type === "text";
        secretInput.type = shown ? "password" : "text";
        eye.replaceChildren(icon(shown ? ICONS.eye : ICONS.eyeOff, 15));
      });
      const gen = el("button", "Générer", "btn btn-ghost btn-sm");
      gen.type = "button";
      gen.addEventListener("click", async () => {
        const res = await api({ cmd: "generate", length: 24, digits: true, symbols: true });
        field.value = res.password;
        secretInput.value = res.password;
        secretInput.type = "text";
        eye.replaceChildren(icon(ICONS.eyeOff, 15));
      });
      acts.append(gen, eye);
    }

    const del = el("button", "", "btn-remove-field");
    del.type = "button";
    del.title = "Retirer ce champ";
    del.append(icon(ICONS.minusCircle, 16));
    del.addEventListener("click", () => {
      draft.custom_fields.splice(index, 1);
      renderEditorBody();
    });
    acts.append(del);

    row.append(main, acts);
    return row;
  }

  let titleInputRef = /** @type {HTMLInputElement | null} */ (null);
  let titleIconWrapRef = /** @type {HTMLElement | null} */ (null);

  function hasDraftCustomIcon() {
    if (draft.remove_custom_icon) return false;
    if (draft.pending_custom_icon) return true;
    return Boolean(draft.id && cachedFaviconsByItem.get(String(draft.id)));
  }

  function refreshEditorTitleIcon() {
    if (!titleIconWrapRef) return;
    titleIconWrapRef.replaceChildren();

    const iconBtn = document.createElement("button");
    iconBtn.type = "button";
    iconBtn.className = "editor-icon-picker-btn";
    iconBtn.title = "Cliquer pour choisir un logo personnalisé (image locale)";
    iconBtn.setAttribute("aria-label", "Choisir un logo personnalisé");
    iconBtn.append(makeItemIcon(draft, "lg"));

    const fileInput = document.createElement("input");
    fileInput.type = "file";
    fileInput.accept = "image/png,image/jpeg,image/webp,image/gif,image/x-icon";
    fileInput.hidden = true;
    fileInput.addEventListener("change", async () => {
      const file = fileInput.files?.[0];
      fileInput.value = "";
      if (!file) return;
      try {
        const pngDataUrl = await rasterizeCustomIconFile(file);
        draft.pending_custom_icon = pngDataUrl;
        draft.remove_custom_icon = false;
        refreshEditorTitleIcon();
        showToast("Logo personnalisé prêt (enregistrez la fiche pour le conserver).");
      } catch (err) {
        showToast(errorMessage(err));
      }
    });

    iconBtn.addEventListener("click", () => fileInput.click());
    iconBtn.addEventListener("paste", async (ev) => {
      const items = ev.clipboardData?.items;
      if (!items) return;
      for (let i = 0; i < items.length; i += 1) {
        const it = items[i];
        if (it && it.type && it.type.startsWith("image/")) {
          const file = it.getAsFile();
          if (file) {
            ev.preventDefault();
            try {
              const pngDataUrl = await rasterizeCustomIconFile(file);
              draft.pending_custom_icon = pngDataUrl;
              draft.remove_custom_icon = false;
              refreshEditorTitleIcon();
              showToast("Logo collé.");
            } catch (err) {
              showToast(errorMessage(err));
            }
            return;
          }
        }
      }
    });

    titleIconWrapRef.append(iconBtn, fileInput);

    if (hasDraftCustomIcon()) {
      const clearBtn = document.createElement("button");
      clearBtn.type = "button";
      clearBtn.className = "editor-icon-clear-btn";
      clearBtn.title = "Retirer le logo personnalisé";
      clearBtn.setAttribute("aria-label", "Retirer le logo personnalisé");
      clearBtn.textContent = "×";
      clearBtn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        draft.pending_custom_icon = null;
        draft.remove_custom_icon = true;
        refreshEditorTitleIcon();
      });
      titleIconWrapRef.append(clearBtn);
    }
  }

  /**
   * Analyze a newly entered URL (on blur) to auto-fill the brand title when not manually edited,
   * and refresh the icon preview immediately (brand SVG, locally cached favicon, or monogram).
   * @param {string} rawUrl
   */
  async function analyzeUrlForTitleAndIcon(rawUrl) {
    const primaryUrl = (draft.urls[0] || rawUrl || "").trim();
    const targetUrl = primaryUrl || String(rawUrl || "").trim();
    if (!targetUrl) {
      refreshEditorTitleIcon();
      return;
    }
    const inferred = inferBrandTitleFromUrl(targetUrl);
    if (inferred && (!draft.title.trim() || draft.titleAutoFilled)) {
      draft.title = inferred;
      draft.titleAutoFilled = true;
      if (titleInputRef) {
        titleInputRef.value = inferred;
      }
    }
    refreshEditorTitleIcon();
    const cached = await fetchCachedFaviconForHost(targetUrl);
    if (cached && editorDraft === draft) {
      refreshEditorTitleIcon();
    }
  }

  function renderEditorBody() {
    const prevScroll = body.scrollTop;
    body.replaceChildren();

    /* Title row with interactive brand/custom icon */
    const titleRow = el("div", "", "editor-title-row");
    const iconSlot = el("div", "", "editor-icon-slot");
    titleIconWrapRef = iconSlot;
    refreshEditorTitleIcon();
    titleRow.append(iconSlot);

    const titleInput = document.createElement("input");
    titleInput.className = "editor-title-input";
    titleInput.placeholder = `Titre (${kindLabel(draft.kind)})`;
    titleInput.value = draft.title;
    titleInput.addEventListener("input", () => {
      draft.title = titleInput.value;
      draft.titleAutoFilled = !draft.title.trim();
      refreshEditorTitleIcon();
    });
    titleInputRef = titleInput;
    titleRow.append(titleInput);
    body.append(titleRow);

    /**
     * Focus an editor input when clicking anywhere in its cell (outside buttons).
     * @param {HTMLElement} row
     * @param {HTMLInputElement} input
     */
    const wireCellFocus = (row, input) => {
      row.addEventListener("click", (ev) => {
        const target = /** @type {HTMLElement | null} */ (ev.target);
        if (target && target.closest("button, a, label, input")) return;
        input.focus();
      });
    };

    /**
     * Decode a 2FA QR code locally from a PNG/image data URL using bundled jsQR.
     * @param {string} dataUrl
     * @returns {Promise<{ ok: boolean, value?: string, error?: string }>}
     */
    const decodeTotpQrFromDataUrl = async (dataUrl) => {
      const jsQrFn = /** @type {any} */ (window).jsQR;
      if (typeof jsQrFn !== "function") {
        return { ok: false, error: "Décodeur QR indisponible." };
      }
      /** @type {HTMLImageElement} */
      const img = await new Promise((resolve, reject) => {
        const image = new Image();
        image.onload = () => resolve(image);
        image.onerror = () => reject(new Error("Format d'image non pris en charge."));
        image.src = dataUrl;
      });
      const srcW = img.naturalWidth || img.width;
      const srcH = img.naturalHeight || img.height;
      if (!srcW || !srcH) {
        return { ok: false, error: "Image vide ou illisible." };
      }
      const maxDim = Math.max(srcW, srcH);
      const targetDims = [Math.min(maxDim, 2200), 1400, 900, 600];
      const tried = new Set();
      let decoded = "";
      for (const dim of targetDims) {
        const scale = maxDim > dim ? dim / maxDim : 1;
        const w = Math.max(1, Math.round(srcW * scale));
        const h = Math.max(1, Math.round(srcH * scale));
        const key = `${w}x${h}`;
        if (tried.has(key)) continue;
        tried.add(key);
        const canvas = document.createElement("canvas");
        canvas.width = w;
        canvas.height = h;
        const ctx = canvas.getContext("2d", { willReadFrequently: true });
        if (!ctx) continue;
        ctx.fillStyle = "#ffffff";
        ctx.fillRect(0, 0, w, h);
        ctx.drawImage(img, 0, 0, w, h);
        const imageData = ctx.getImageData(0, 0, w, h);
        const result = jsQrFn(imageData.data, w, h, { inversionAttempts: "attemptBoth" });
        if (result && typeof result.data === "string" && result.data.trim()) {
          decoded = result.data.trim();
          break;
        }
      }
      if (!decoded) {
        return { ok: false, error: "Aucun QR code détecté dans cette capture d'écran." };
      }
      const lower = decoded.toLowerCase();
      if (lower.startsWith("otpauth://totp/") || lower.startsWith("otpauth://hotp/")) {
        return { ok: true, value: decoded };
      }
      if (lower.startsWith("otpauth-migration://")) {
        return {
          ok: false,
          error: "Export Google Authenticator détecté : utilisez l'import Google Authenticator dans Réglages.",
        };
      }
      const compact = decoded.toUpperCase().replace(/[\s-]+/g, "");
      if (compact.length >= 16 && /^[A-Z2-7]+=*$/.test(compact)) {
        return { ok: true, value: compact };
      }
      return { ok: false, error: "Ce QR code ne contient pas de clé 2FA valide." };
    };

    /**
     * Decode a 2FA QR code locally from an imported/pasted/dropped screenshot image.
     * Uses FileReader data URLs (compatible with strict CSP img-src 'self' data:) + bundled jsQR.
     * @param {File} file
     * @returns {Promise<{ ok: boolean, value?: string, error?: string }>}
     */
    const decodeTotpQrFromImageFile = async (file) => {
      /** @type {string} */
      const dataUrl = await new Promise((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result || ""));
        reader.onerror = () => reject(new Error("Impossible de lire le fichier image."));
        reader.readAsDataURL(file);
      });
      return decodeTotpQrFromDataUrl(dataUrl);
    };

    /* Core Login fields card (for login or if already populated) */
    if (draft.kind === "login" || draft.username || draft.password || draft.showTotpRow || draft.totp_uri) {
      const loginCard = el("div", "", "editor-card");

      if (draft.kind === "login" || draft.username) {
        const uRow = el("div", "", "editor-field-row");
        const uMain = el("div", "", "editor-field-main");
        uMain.append(el("span", "Identifiant", "editor-field-name"));
        const uInput = document.createElement("input");
        uInput.className = "editor-field-value";
        uInput.placeholder = "nom@exemple.fr ou identifiant";
        uInput.value = draft.username;
        uInput.addEventListener("input", () => {
          draft.username = uInput.value;
        });
        uMain.append(uInput);
        uRow.append(uMain);
        wireCellFocus(uRow, uInput);
        loginCard.append(uRow);
      }

      if (draft.kind === "login" || draft.password) {
        const pRow = el("div", "", "editor-field-row");
        const pMain = el("div", "", "editor-field-main");
        pMain.append(el("span", "Mot de passe", "editor-field-name"));
        const pInput = document.createElement("input");
        pInput.className = "editor-field-value input-mono";
        pInput.type = "password";
        pInput.placeholder = "Mot de passe";
        pInput.value = draft.password;
        pInput.addEventListener("input", () => {
          draft.password = pInput.value;
        });
        pMain.append(pInput);
        const pActs = el("div", "", "editor-field-actions");
        const genBtn = el("button", "Générer", "btn btn-ghost btn-sm");
        genBtn.type = "button";
        genBtn.addEventListener("click", async () => {
          const res = await api({ cmd: "generate", length: 24, digits: true, symbols: true });
          draft.password = res.password;
          pInput.value = res.password;
          pInput.type = "text";
          eyeBtn.replaceChildren(icon(ICONS.eyeOff, 15));
        });
        const eyeBtn = el("button", "", "btn-icon");
        eyeBtn.type = "button";
        eyeBtn.title = "Afficher ou masquer";
        eyeBtn.append(icon(ICONS.eye, 15));
        eyeBtn.addEventListener("click", () => {
          const shown = pInput.type === "text";
          pInput.type = shown ? "password" : "text";
          eyeBtn.replaceChildren(icon(shown ? ICONS.eye : ICONS.eyeOff, 15));
        });
        pActs.append(genBtn, eyeBtn);
        pRow.append(pMain, pActs);
        wireCellFocus(pRow, pInput);
        loginCard.append(pRow);
      }

      if (draft.kind === "login") {
        draft.urls.forEach((/** @type {string} */ u, /** @type {number} */ idx) => {
          const urlRow = el("div", "", "editor-field-row");
          const urlMain = el("div", "", "editor-field-main");
          urlMain.append(el("span", idx === 0 ? "Site web" : `Site web ${idx + 1}`, "editor-field-name"));
          const urlInput = document.createElement("input");
          urlInput.className = "editor-field-value";
          urlInput.placeholder = "https://exemple.fr";
          urlInput.value = u;
          urlInput.addEventListener("input", () => {
            draft.urls[idx] = urlInput.value;
          });
          urlInput.addEventListener("blur", () => {
            draft.urls[idx] = urlInput.value.trim();
            analyzeUrlForTitleAndIcon(draft.urls[idx]).catch(() => {});
          });
          urlMain.append(urlInput);
          urlRow.append(urlMain);
          if (draft.urls.length > 1) {
            const rmUrl = el("button", "", "btn-remove-field");
            rmUrl.type = "button";
            rmUrl.title = "Retirer ce site web";
            rmUrl.append(icon(ICONS.minusCircle, 16));
            rmUrl.addEventListener("click", () => {
              draft.urls.splice(idx, 1);
              renderEditorBody();
            });
            urlRow.append(rmUrl);
          }
          wireCellFocus(urlRow, urlInput);
          loginCard.append(urlRow);
        });

        const addSiteRow = el("button", "+ Ajouter un site web", "editor-add-row");
        addSiteRow.type = "button";
        addSiteRow.addEventListener("click", () => {
          draft.urls.push("");
          renderEditorBody();
        });
        loginCard.append(addSiteRow);

        const strictSwitch = createSwitchRow(
          "Correspondance stricte sur ce sous-domaine uniquement",
          "Ne suggérer cette fiche que sur le sous-domaine exact (utile pour plusieurs outils internes sur un même domaine).",
          Boolean(draft.strict_host_match),
          { plain: true },
        );
        strictSwitch.input.addEventListener("change", () => {
          draft.strict_host_match = strictSwitch.input.checked;
        });
        strictSwitch.row.style.padding = "10px 14px";
        loginCard.append(strictSwitch.row);
      }

      if (draft.kind === "login" || draft.showTotpRow || draft.totp_uri) {
        const tRow = el("div", "", "editor-field-row");
        const tMain = el("div", "", "editor-field-main");
        tMain.append(el("span", "Mot de passe à usage unique (2FA)", "editor-field-name"));
        const tInput = document.createElement("input");
        tInput.className = "editor-field-value input-mono";
        tInput.placeholder = "Collez la clé secrète ou importez une capture QR";
        tInput.value = draft.totp_uri;
        const tStatus = el("span", "", "editor-field-status");
        tStatus.hidden = true;
        tInput.addEventListener("input", () => {
          draft.totp_uri = tInput.value;
          tStatus.hidden = true;
        });

        /** @param {{ ok: boolean, value?: string, error?: string }} res */
        const applyDecodedQrResult = (res) => {
          if (res.ok && res.value) {
            draft.totp_uri = res.value;
            tInput.value = res.value;
            tStatus.className = "editor-field-status is-ok";
            tStatus.textContent = "Clé 2FA extraite de la capture d'écran.";
            showToast("QR code 2FA importé.");
          } else {
            tStatus.className = "editor-field-status is-error";
            tStatus.textContent = res.error || "Aucun QR code 2FA détecté.";
          }
        };

        /** @param {File} file */
        const handleQrImageFile = async (file) => {
          tStatus.hidden = false;
          tStatus.className = "editor-field-status";
          tStatus.textContent = "Lecture du QR code…";
          try {
            applyDecodedQrResult(await decodeTotpQrFromImageFile(file));
          } catch (err) {
            tStatus.className = "editor-field-status is-error";
            tStatus.textContent = errorMessage(err);
          }
        };

        let captureInFlight = false;
        const handleInteractiveScreenQrCapture = async () => {
          if (captureInFlight) return;
          captureInFlight = true;
          importQrBtn.disabled = true;
          tStatus.hidden = false;
          tStatus.className = "editor-field-status";
          tStatus.textContent = "Sélectionnez la zone du QR code à l'écran… (Échap pour annuler)";
          try {
            const cap = await api({ cmd: "capture_qr_screen" });
            if (cap && cap.cancelled) {
              tStatus.hidden = true;
              return;
            }
            if (cap && typeof cap.data_url === "string" && cap.data_url) {
              tStatus.textContent = "Lecture du QR code…";
              applyDecodedQrResult(await decodeTotpQrFromDataUrl(cap.data_url));
            } else {
              tStatus.className = "editor-field-status is-error";
              tStatus.textContent = "Aucune image capturée.";
            }
          } catch (err) {
            tStatus.className = "editor-field-status is-error";
            tStatus.textContent = errorMessage(err);
          } finally {
            captureInFlight = false;
            importQrBtn.disabled = false;
          }
        };

        tInput.addEventListener("paste", (ev) => {
          const items = ev.clipboardData?.items;
          if (!items) return;
          for (let i = 0; i < items.length; i += 1) {
            const item = items[i];
            if (item && item.type && item.type.startsWith("image/")) {
              const file = item.getAsFile();
              if (file) {
                ev.preventDefault();
                handleQrImageFile(file).catch(() => {});
                return;
              }
            }
          }
        });

        tRow.addEventListener("dragover", (ev) => {
          ev.preventDefault();
          tRow.classList.add("editor-totp-drop-active");
        });
        tRow.addEventListener("dragleave", () => {
          tRow.classList.remove("editor-totp-drop-active");
        });
        tRow.addEventListener("drop", (ev) => {
          ev.preventDefault();
          tRow.classList.remove("editor-totp-drop-active");
          const file = ev.dataTransfer?.files?.[0];
          if (file && file.type.startsWith("image/")) {
            handleQrImageFile(file).catch(() => {});
          }
        });

        const fileInput = document.createElement("input");
        fileInput.type = "file";
        fileInput.accept = "image/*";
        fileInput.hidden = true;
        fileInput.addEventListener("change", () => {
          const file = fileInput.files?.[0];
          fileInput.value = "";
          if (file) {
            handleQrImageFile(file).catch(() => {});
          }
        });

        const tActs = el("div", "", "editor-field-actions");
        const importQrBtn = el("button", "", "btn btn-ghost btn-sm editor-qr-import-btn");
        importQrBtn.type = "button";
        importQrBtn.title = "Capturer directement une zone d'écran contenant un QR code 2FA (multi-écrans)";
        importQrBtn.append(icon(ICONS.qr, 14), document.createTextNode("Capture QR"));
        importQrBtn.addEventListener("click", () => {
          handleInteractiveScreenQrCapture().catch(() => {});
        });

        const importQrFileBtn = el("button", "", "btn-icon");
        importQrFileBtn.type = "button";
        importQrFileBtn.title = "Importer un fichier image contenant un QR code 2FA (PNG, JPG, WebP…)";
        importQrFileBtn.setAttribute("aria-label", "Importer un fichier image QR");
        importQrFileBtn.append(icon(ICONS.importIcon, 14));
        importQrFileBtn.addEventListener("click", () => fileInput.click());

        tActs.append(importQrBtn, importQrFileBtn, fileInput);

        tMain.append(tInput, tStatus);
        tRow.append(tMain, tActs);
        wireCellFocus(tRow, tInput);
        loginCard.append(tRow);
      }

      body.append(loginCard);
    }

    /* Group custom fields by section */
    /** @type {string[]} */
    const sectionOrder = [];
    for (const f of draft.custom_fields) {
      const s = f.section || "";
      if (!sectionOrder.includes(s)) sectionOrder.push(s);
    }
    for (const s of draft.extraSections) {
      if (!sectionOrder.includes(s)) sectionOrder.push(s);
    }

    const rootIndexes = draft.custom_fields
      .map((/** @type {any} */ f, /** @type {number} */ i) => ({ f, i }))
      .filter((/** @type {any} */ pair) => !(pair.f.section || ""));

    if (rootIndexes.length > 0) {
      const rootCard = el("div", "", "editor-card");
      for (const pair of rootIndexes) {
        rootCard.append(buildCustomFieldRow(pair.f, pair.i));
      }
      rootCard.append(buildAddFieldButton(""));
      body.append(rootCard);
    } else {
      body.append(buildAddFieldButton("", true));
    }

    for (const secName of sectionOrder) {
      if (!secName) continue;
      const pairs = draft.custom_fields
        .map((/** @type {any} */ f, /** @type {number} */ i) => ({ f, i }))
        .filter((/** @type {any} */ pair) => (pair.f.section || "") === secName);

      const secCard = el("div", "", "editor-card");
      const secHead = el("div", "", "editor-section-head");
      const secTitleInput = document.createElement("input");
      secTitleInput.className = "editor-section-input";
      secTitleInput.value = secName;
      secTitleInput.placeholder = "Nom de la section";
      secTitleInput.addEventListener("change", () => {
        const nextName = secTitleInput.value.trim() || "Section";
        for (const p of pairs) p.f.section = nextName;
        const exIdx = draft.extraSections.indexOf(secName);
        if (exIdx >= 0) draft.extraSections[exIdx] = nextName;
        renderEditorBody();
      });
      const delSecBtn = el("button", "", "btn-remove-field");
      delSecBtn.type = "button";
      delSecBtn.title = "Supprimer cette section";
      delSecBtn.append(icon(ICONS.minusCircle, 16));
      delSecBtn.addEventListener("click", () => {
        draft.custom_fields = draft.custom_fields.filter(
          (/** @type {any} */ f) => (f.section || "") !== secName,
        );
        draft.extraSections = draft.extraSections.filter((/** @type {string} */ s) => s !== secName);
        renderEditorBody();
      });
      secHead.append(secTitleInput, delSecBtn);
      secCard.append(secHead);

      for (const pair of pairs) {
        secCard.append(buildCustomFieldRow(pair.f, pair.i));
      }
      secCard.append(buildAddFieldButton(secName));
      body.append(secCard);
    }

    /* Remarques (Notes) */
    const notesCard = el("div", "", "editor-notes-card");
    notesCard.append(el("span", "Remarques", "editor-field-name"));
    const notesArea = document.createElement("textarea");
    notesArea.placeholder = "Ajoutez toute remarque sur cet élément ici.";
    notesArea.value = draft.notes;
    if (draft.kind === "securenote") notesArea.style.minHeight = "160px";
    notesArea.addEventListener("input", () => {
      draft.notes = notesArea.value;
    });
    notesCard.append(notesArea);
    body.append(notesCard);

    /* Tags chips */
    const tagsWrap = el("div", "", "tags-wrap");
    for (const tag of draft.tags) {
      const chip = el("span", "", "tag-chip");
      chip.append(el("span", tag));
      const rmTag = el("button", "", "");
      rmTag.type = "button";
      rmTag.setAttribute("aria-label", `Retirer ${tag}`);
      rmTag.append(icon(ICONS.close, 12));
      rmTag.addEventListener("click", () => {
        draft.tags = draft.tags.filter((/** @type {string} */ t) => t !== tag);
        renderEditorBody();
      });
      chip.append(rmTag);
      tagsWrap.append(chip);
    }

    if (addingTag) {
      const tagInput = document.createElement("input");
      tagInput.className = "tag-input";
      tagInput.placeholder = "Nouveau tag…";
      const commitTag = () => {
        const val = tagInput.value.trim();
        if (val && !draft.tags.includes(val)) {
          draft.tags.push(val);
        }
        addingTag = false;
        renderEditorBody();
      };
      tagInput.addEventListener("keydown", (event) => {
        if (event.key === "Enter") {
          event.preventDefault();
          commitTag();
        } else if (event.key === "Escape") {
          event.stopPropagation();
          addingTag = false;
          renderEditorBody();
        }
      });
      tagInput.addEventListener("blur", commitTag);
      tagsWrap.append(tagInput);
      window.setTimeout(() => tagInput.focus(), 0);
    } else {
      const addTagBtn = el("button", "+ Ajouter un tag", "tag-add-btn");
      addTagBtn.type = "button";
      addTagBtn.addEventListener("click", () => {
        addingTag = true;
        renderEditorBody();
      });
      tagsWrap.append(addTagBtn);
    }
    body.append(tagsWrap);

    /* Favorite toggle */
    const favRow = createSwitchRow("Favori", "Épingler cet élément dans Favoris", draft.favorite);
    favRow.input.addEventListener("change", () => {
      draft.favorite = favRow.input.checked;
    });
    body.append(favRow.row, errorBox);
    body.scrollTop = prevScroll;
  }

  function renderFooter() {
    footer.replaceChildren();
    const chosenVault = vaults.find((v) => v.id === draft.vault_id) || vaults[0];

    const pickerWrap = el("div", "", "vault-picker-wrap");
    const pickerBtn = el("button", "", "vault-picker-btn");
    pickerBtn.type = "button";
    pickerBtn.disabled = Boolean(draft.isEdit);
    if (chosenVault) {
      pickerBtn.append(vaultIconNode(chosenVault, 16), el("span", chosenVault.name));
      if (!draft.isEdit) pickerBtn.append(icon(ICONS.chevronDown, 13));
    }
    pickerBtn.addEventListener("click", (event) => {
      event.stopPropagation();
      openFieldMenuSection = null;
      vaultPickerOpen = !vaultPickerOpen;
      renderFooter();
    });
    pickerWrap.append(pickerBtn);

    if (vaultPickerOpen && !draft.isEdit) {
      const pop = el("div", "", "vault-picker-popover");
      pop.append(el("div", "Coffres", "vault-picker-heading"));
      for (const v of vaults) {
        const opt = el("button", "", "vault-picker-opt");
        opt.type = "button";
        opt.append(
          icon(v.kind === "personal" ? ICONS.shield : ICONS.vault, 15),
          el("span", v.name),
        );
        if (v.id === draft.vault_id) {
          const chk = el("span", "", "vault-picker-check");
          chk.append(icon(ICONS.check, 15));
          opt.append(chk);
        }
        opt.addEventListener("click", (event) => {
          event.stopPropagation();
          draft.vault_id = v.id;
          vaultPickerOpen = false;
          renderFooter();
        });
        pop.append(opt);
      }
      pickerWrap.append(pop);
    }

    const saveBtn = el("button", saving ? "Enregistrement…" : "Enregistrer", "btn btn-primary");
    saveBtn.type = "submit";
    saveBtn.disabled = saving;

    footer.append(pickerWrap, saveBtn);
  }

  let unfillableConfirmed = false;
  modal.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (saving || !draft.vault_id) return;

    const cleanedUrls = draft.urls
      .map((/** @type {string} */ u) => u.trim())
      .filter(Boolean);

    const hasValidWebUrl = cleanedUrls.some((/** @type {string} */ u) =>
      /^(https?:\/\/)?[a-z0-9-]+(\.[a-z0-9-]+)+/i.test(u),
    );
    if (
      draft.kind === "login" &&
      currentSettings?.warn_unfillable_login !== false &&
      !hasValidWebUrl &&
      !unfillableConfirmed
    ) {
      unfillableConfirmed = true;
      errorBox.textContent =
        "Aucun site web renseigné : cet identifiant ne pourra pas être rempli automatiquement. Ajoutez une URL ou cliquez à nouveau sur Enregistrer pour confirmer.";
      errorBox.hidden = false;
      return;
    }

    saving = true;
    errorBox.hidden = true;
    renderFooter();

    const cleanedFields = draft.custom_fields
      .filter((/** @type {any} */ f) => (f.value || "").trim() !== "" && f.kind !== "strict_host_match")
      .map((/** @type {any} */ f) => ({
        name: (f.name || "Champ").trim(),
        value: (f.value || "").trim(),
        kind: f.kind || "text",
        section: (f.section || "").trim(),
      }));
    if (draft.kind === "login" && draft.strict_host_match) {
      cleanedFields.push({
        name: "Correspondance stricte du sous-domaine",
        value: "true",
        kind: "strict_host_match",
        section: "Sécurité",
      });
    }

    try {
      const saved = await api({
        cmd: "put_item",
        vault_id: draft.vault_id,
        item: {
          id: draft.id,
          kind: draft.kind,
          title: draft.title.trim() || kindLabel(draft.kind),
          urls: cleanedUrls,
          username: draft.username.trim(),
          password: draft.password,
          totp_uri: draft.totp_uri.trim() || null,
          notes: draft.notes,
          custom_fields: cleanedFields,
          tags: draft.tags,
          favorite: draft.favorite,
        },
      });
      if (draft.pending_custom_icon && saved?.id) {
        try {
          const iconRes = await api({
            cmd: "save_favicon",
            item_id: saved.id,
            data_url: draft.pending_custom_icon,
          });
          const savedDataUrl = iconRes?.data_url || draft.pending_custom_icon;
          cachedFaviconsByItem.set(String(saved.id), savedDataUrl);
        } catch {
          // Non-blocking: item itself is already saved
        }
      } else if (draft.remove_custom_icon && saved?.id) {
        try {
          await api({ cmd: "delete_favicon", item_id: saved.id });
          cachedFaviconsByItem.set(String(saved.id), null);
        } catch {
          // Non-blocking
        }
      }
      itemModalMode = "closed";
      editorDraft = null;
      selectedItem = saved.id;
      if (navSection === "developer") navSection = "all";
      activeView = "item";
      showToast(draft.isEdit ? "Élément mis à jour." : "Élément enregistré.");
      await draw();
    } catch (error) {
      saving = false;
      errorBox.textContent = errorMessage(error);
      errorBox.hidden = false;
      renderFooter();
    }
  });

  renderEditorBody();
  renderFooter();
  modal.append(header, body, footer);
  backdrop.append(modal);
  app?.append(backdrop);
  if (!draft.isEdit) {
    window.setTimeout(() => titleInputRef?.focus(), 0);
  }
}

/**
 * @param {HTMLElement} inner
 * @param {any} status
 */
function drawDeveloperHub(inner, status) {
  const head = el("div", "", "detail-head");
  const identity = el("div", "", "detail-identity");
  const badge = el("div", "", "dev-badge mint");
  badge.append(icon(ICONS.code, 18));
  const titleWrap = el("div");
  titleWrap.append(
    el("h2", "Développeur", "detail-title"),
    el("p", "Outils pour les assistants, le terminal et la surveillance des mots de passe.", "detail-sub"),
  );
  identity.append(badge, titleWrap);
  head.append(identity);

  /**
   * @param {string} iconName
   * @param {string} tone
   * @param {string} title
   * @param {string} text
   * @param {string} buttonLabel
   * @param {() => void} onClick
   */
  const devCard = (iconName, tone, title, text, buttonLabel, onClick) => {
    const card = el("div", "", "dev-card");
    const titleRow = el("div", "", "dev-card-title-row");
    const badge = el("span", "", `dev-badge ${tone}`);
    badge.append(icon(iconName, 17));
    titleRow.append(badge, el("h3", title));
    const btn = el("button", buttonLabel, "btn btn-secondary btn-sm");
    btn.type = "button";
    btn.addEventListener("click", onClick);
    card.append(titleRow, el("p", text), btn);
    return card;
  };

  const grid = el("div", "", "dev-grid");
  const mcpCard = devCard(
    ICONS.mcp,
    "mint",
    "MCP Server",
    "Exécute un serveur local pour que Cursor ou Claude Code lisent vos coffres quand LocalVault est déverrouillé.",
    "Afficher le serveur MCP →",
    () => {
      navSection = "developer";
      activeView = "mcp";
      draw().catch(() => {});
    },
  );
  const mcpStatus = el(
    "span",
    status.settings?.mcp_enabled ? "Actif" : "Désactivé",
    `status-pill ${status.settings?.mcp_enabled ? "on" : "off"}`,
  );
  mcpCard.querySelector(".dev-card-title-row")?.append(mcpStatus);
  const cliCard = devCard(
    ICONS.terminal,
    "slate",
    "CLI",
    "Listez, ajoutez ou importez des éléments depuis le terminal, sur un fichier de coffre de cet ordinateur.",
    "Afficher le CLI →",
    () => {
      navSection = "developer";
      activeView = "cli";
      draw().catch(() => {});
    },
  );
  const watchCard = devCard(
    ICONS.shield,
    "amber",
    "Watchtower",
    "Signale les mots de passe faibles, réutilisés ou compromis, et les sites où la double authentification est disponible.",
    "Afficher Watchtower →",
    () => {
      watchtowerOpen = true;
      draw().catch(() => {});
    },
  );
  const chromeCard = devCard(
    ICONS.globe,
    "blue",
    "Extension",
    "Remplit les formulaires dans Chrome ou Brave, et propose d'enregistrer une clé API affichée sur une page.",
    "Afficher l'extension →",
    () => {
      activeView = "chrome";
      draw().catch(() => {});
    },
  );
  const genCard = devCard(
    ICONS.key,
    "amber",
    "Générateur",
    "Génère un mot de passe fort sur cet ordinateur, sans l'envoyer nulle part.",
    "Ouvrir le générateur →",
    () => {
      activeView = "generator";
      draw().catch(() => {});
    },
  );
  grid.append(mcpCard, cliCard, watchCard, chromeCard, genCard);
  inner.append(head);

  if (status.pending_host) {
    const banner = el("div", "", "banner");
    banner.append(el("span", `Client local (Chrome ou MCP) en attente d'autorisation : ${status.pending_host.slice(0, 16)}…`));
    const btns = el("div", "", "actions-row");
    const ok = el("button", "Autoriser", "btn btn-primary btn-sm");
    ok.type = "button";
    ok.addEventListener("click", async () => {
      await api({ cmd: "approve_host", accept: true });
      showToast("Client autorisé.");
      await draw();
    });
    const no = el("button", "Refuser", "btn btn-danger btn-sm");
    no.type = "button";
    no.addEventListener("click", async () => {
      await api({ cmd: "approve_host", accept: false });
      await draw();
    });
    btns.append(ok, no);
    banner.append(btns);
    inner.append(banner);
  }

  inner.append(grid);
}

/**
 * @param {HTMLElement} parent
 * @param {any} status
 */
function appendMcpSetup(parent, status) {
  const steps = el("ol", "", "dev-steps");

  const step1 = el("li", "", "dev-step");
  const step1Copy = el("div", "", "dev-step-copy");
  step1Copy.append(el("strong", "Intégrer le serveur MCP aux outils de développement"));
  const mcpToggle = createSwitchRow(
    "Autoriser les clients MCP",
    "Cursor, Claude Code ou McpHub peuvent lire et modifier vos coffres tant que LocalVault est déverrouillé. Chaque modification montre d'abord un plan, appliqué seulement après accord.",
    Boolean(status.settings?.mcp_enabled),
    { plain: true },
  );
  mcpToggle.input.addEventListener("change", async () => {
    await updateSettings({ mcp_enabled: mcpToggle.input.checked });
    showToast(mcpToggle.input.checked ? "Serveur MCP activé." : "Serveur MCP désactivé.");
    await draw();
  });
  step1Copy.append(mcpToggle.row);
  step1.append(el("span", "1", "dev-step-num"), step1Copy);

  const step2 = el("li", "", "dev-step");
  const step2Copy = el("div", "", "dev-step-copy");
  step2Copy.append(
    el("strong", "Collez cette configuration dans le client"),
    el(
      "p",
      "Par exemple dans ~/.cursor/mcp.json pour Cursor, ou dans le fichier mcp.json du projet.",
      "section-desc",
    ),
    el("pre", mcpConfigSnippet(status), "code-block"),
  );
  const copySnippet = el("button", "Copier la configuration", "btn btn-secondary btn-sm");
  copySnippet.type = "button";
  copySnippet.addEventListener("click", async () => {
    await api({ cmd: "copy", text: mcpConfigSnippet(status) });
    showToast("Configuration MCP copiée.");
  });
  const clearBtn = el("button", "Effacer les autorisations", "btn btn-secondary btn-sm");
  clearBtn.type = "button";
  clearBtn.addEventListener("click", async () => {
    await api({ cmd: "clear_mcp_auth" });
    showToast("Autorisations MCP effacées.");
    await draw();
  });
  const mcpBtns = el("div", "", "actions-row");
  mcpBtns.append(copySnippet, clearBtn);
  step2Copy.append(mcpBtns);
  step2.append(el("span", "2", "dev-step-num"), step2Copy);

  const step3 = el("li", "", "dev-step");
  const step3Copy = el("div", "", "dev-step-copy");
  step3Copy.append(
    el("strong", "Redémarrez le client et approuvez la première connexion"),
    el(
      "p",
      "LocalVault demande une confirmation la première fois qu'un client se connecte. Rien n'est lisible tant que l'application est verrouillée.",
      "section-desc",
    ),
  );
  step3.append(el("span", "3", "dev-step-num"), step3Copy);
  steps.append(step1, step2, step3);
  parent.append(steps);

  const tools = el("div", "", "dev-tools");
  tools.append(
    el("h3", "Outils disponibles"),
    el(
      "p",
      "Ces outils sont proposés aux clients autorisés. Le secret d'un élément ne sort que par « Lire un élément », et seulement coffre ouvert.",
      "section-desc",
    ),
  );
  for (const [name, desc] of MCP_TOOLS) {
    const row = el("div", "", "dev-tool-row");
    row.append(el("p", desc), el("code", name, "dev-tool-name"));
    tools.append(row);
  }
  parent.append(tools);
}

/**
 * @param {HTMLElement} inner
 * @param {any} status
 */
function drawDeveloperMcp(inner, status) {
  const crumb = el("div", "", "dev-crumb");
  const back = el("button", "Développeur", "dev-crumb-link");
  back.type = "button";
  back.addEventListener("click", () => {
    navSection = "developer";
    activeView = "item";
    draw().catch(() => {});
  });
  crumb.append(back, el("span", "/", "dev-crumb-sep"), el("span", "MCP Server"));
  const head = el("div", "", "detail-head");
  const identity = el("div", "", "detail-identity");
  const badge = el("div", "", "dev-badge mint");
  badge.append(icon(ICONS.mcp, 18));
  const titleWrap = el("div");
  titleWrap.append(
    el("h2", "MCP Server", "detail-title"),
    el(
      "p",
      "Branchez un client compatible MCP pour qu'il parle à LocalVault sur cet ordinateur.",
      "detail-sub",
    ),
  );
  identity.append(badge, titleWrap);
  head.append(identity);
  inner.append(crumb, head);
  appendMcpSetup(inner, status);
}

/**
 * @param {HTMLElement} inner
 * @param {any} status
 */
function drawDeveloperCli(inner, status) {
  const cliPath = status.cli_path || "localvault";
  const crumb = el("div", "", "dev-crumb");
  const back = el("button", "Développeur", "dev-crumb-link");
  back.type = "button";
  back.addEventListener("click", () => {
    navSection = "developer";
    activeView = "item";
    draw().catch(() => {});
  });
  crumb.append(back, el("span", "/", "dev-crumb-sep"), el("span", "CLI"));
  const head = el("div", "", "detail-head");
  const identity = el("div", "", "detail-identity");
  const badge = el("div", "", "dev-badge slate");
  badge.append(icon(ICONS.terminal, 18));
  const titleWrap = el("div");
  titleWrap.append(
    el("h2", "CLI", "detail-title"),
    el(
      "p",
      "Le terminal lit un fichier de coffre sur cet ordinateur. Il ne passe pas par un serveur.",
      "detail-sub",
    ),
  );
  identity.append(badge, titleWrap);
  head.append(identity);
  const listCmd = `${cliPath} list --path coffre.vault --vault Personnel`;
  const genCmd = `${cliPath} gen-password --length 20`;
  const card = el("div", "", "dev-card");
  card.append(
    el("p", "Deux commandes utiles. Le mot de passe du coffre se demande dans le terminal, il n'est pas écrit dans la commande."),
    el("pre", listCmd, "code-block"),
    el("pre", genCmd, "code-block"),
  );
  const copyBtn = el("button", "Copier la commande de liste", "btn btn-secondary btn-sm");
  copyBtn.type = "button";
  copyBtn.addEventListener("click", async () => {
    await api({ cmd: "copy", text: listCmd });
    showToast("Commande copiée.");
  });
  card.append(copyBtn);
  inner.append(crumb, head, card);
}

/**
 * @param {HTMLElement} inner
 * @param {any} status
 * @param {any[]} vaults
 */
async function drawToolWorkspace(inner, status, vaults) {
  if (activeView === "vault") {
    await drawVaultPage(inner, vaults);
    return;
  }
  if (activeView === "share") {
    await drawShareView(inner, vaults);
    return;
  }
  if (activeView === "wifi") {
    drawWifiView(inner);
    return;
  }
  if (activeView === "chrome") {
    drawChromeView(inner, status);
    return;
  }
  if (activeView === "generator") {
    await drawGeneratorView(inner);
    return;
  }
  if (activeView === "import") {
    drawImportView(inner, vaults);
  }
}

/** @param {string} title @param {string} subtitle */
function toolHeader(title, subtitle) {
  const head = el("div", "", "detail-head");
  const titleWrap = el("div");
  titleWrap.append(el("h2", title, "detail-title"));
  if (subtitle) titleWrap.append(el("p", subtitle, "detail-sub"));
  const back = el("button", "Fermer", "btn btn-secondary btn-sm");
  back.type = "button";
  back.addEventListener("click", () => {
    activeView = "item";
    draw().catch(() => {});
  });
  head.append(titleWrap, back);
  return head;
}

/**
 * @param {HTMLElement} inner
 * @param {any[]} vaults
 */
/**
 * @param {HTMLElement} inner
 * @param {any[]} vaults
 * @param {boolean} [embedded] inside a vault's page: only its members and the invitation
 */
async function drawShareView(inner, vaults, embedded = false) {
  const shareableVaults = vaults.filter((vault) => vault.kind !== "personal");
  const unlockedAccountIds = [...new Set(vaults.map((v) => v.account_id).filter(Boolean))];
  const accountNameById = new Map(
    vaults.map((v) => [v.account_id || "primary", v.account_name || "LocalVault"]),
  );
  let targetVault =
    shareableVaults.find((v) => v.id === shareVaultId) ||
    shareableVaults.find((v) => v.id === selectedVault) ||
    shareableVaults[0] ||
    null;
  if (targetVault) {
    shareVaultId = targetVault.id;
  }
  /** @type {{ protected: boolean, can_manage: boolean, members: any[] }} */
  let access = { protected: false, can_manage: false, members: [] };
  if (targetVault) {
    access = await api({ cmd: "list_members", vault_id: targetVault.id });
  }

  const head = toolHeader(
    "Partage de coffre",
    targetVault
      ? `Coffre sélectionné : « ${targetVault.name} ». Le coffre Personnel n'est jamais partageable. Synchronisation chiffrée en Wi-Fi local et via relais E2EE à distance.`
      : "Le coffre Personnel est strictement privé. Créez un autre coffre pour collaborer et retirer l'accès à tout moment.",
  );

  let selectedIdentityAccount =
    currentSettings?.active_account_id || unlockedAccountIds[0] || "primary";

  const myCard = el("div", "", "section-card");
  myCard.append(
    el("h3", "1. Ma carte d'identité"),
    el(
      "p",
      "À envoyer à la personne qui vous partage un coffre. Elle ne contient aucun secret.",
      "section-desc",
    ),
  );
  if (unlockedAccountIds.length > 1) {
    const accSel = document.createElement("select");
    accSel.className = "input";
    for (const accId of unlockedAccountIds) {
      const opt = document.createElement("option");
      opt.value = accId;
      opt.textContent = `Compte : ${accountNameById.get(accId) || accId}`;
      opt.selected = accId === selectedIdentityAccount;
      accSel.append(opt);
    }
    accSel.addEventListener("change", () => {
      selectedIdentityAccount = accSel.value;
    });
    myCard.append(accSel);
  }
  const cardQr = el("div", "", "qr-box");
  cardQr.hidden = true;
  const cardText = document.createElement("textarea");
  cardText.className = "input input-mono";
  cardText.readOnly = true;
  cardText.hidden = true;
  const cardActions = el("div", "", "actions-row");
  const showCardBtn = el("button", "Afficher ma carte", "btn btn-secondary");
  showCardBtn.type = "button";
  const copyCardBtn = el("button", "Copier ma carte", "btn btn-primary");
  copyCardBtn.type = "button";
  copyCardBtn.hidden = true;
  showCardBtn.addEventListener("click", async () => {
    const result = await api({
      cmd: "identity_card",
      account_id: selectedIdentityAccount || null,
    });
    cardText.value = result.payload;
    cardText.hidden = false;
    cardQr.innerHTML = result.svg;
    cardQr.hidden = false;
    copyCardBtn.hidden = false;
  });
  copyCardBtn.addEventListener("click", async () => {
    await api({ cmd: "copy", text: cardText.value });
    showToast("Carte copiée.");
  });
  cardActions.append(showCardBtn, copyCardBtn);
  myCard.append(cardActions, cardQr, cardText);

  const inviteCard = el("div", "", "section-card");
  inviteCard.append(
    el("h3", "2. Inviter une personne sur un coffre"),
    el(
      "p",
      "Choisissez le coffre (jamais Personnel), l'adresse e-mail et le niveau d'accès. L'invitation part en pièce jointe depuis votre propre messagerie, et vous confirmez l'arrivée de la personne avec votre code 2FA.",
      "section-desc",
    ),
  );

  if (!shareableVaults.length) {
    const emptyNote = el(
      "p",
      "Vous n'avez pas encore de coffre à partager. Créez-en un maintenant pour y copier des mots de passe depuis votre coffre Personnel.",
      "sec-note",
    );
    const quickCreateForm = document.createElement("form");
    quickCreateForm.className = "vault-create-row";
    const quickName = document.createElement("input");
    quickName.className = "input";
    quickName.placeholder = "Ex. Projet, Équipe, Partenaire…";
    const quickBtn = el("button", "Créer un coffre", "btn btn-primary btn-sm");
    quickBtn.type = "submit";
    quickCreateForm.addEventListener("submit", async (event) => {
      event.preventDefault();
      if (!quickName.value.trim()) return;
      const created = await api({
        cmd: "create_vault",
        account_id: selectedIdentityAccount || null,
        name: quickName.value.trim(),
        kind: "shared",
      });
      shareVaultId = created.id;
      selectedVault = created.id;
      showToast("Coffre créé.");
      await draw();
    });
    quickCreateForm.append(quickName, quickBtn);
    inviteCard.append(emptyNote, quickCreateForm);
  } else {
    const vaultSelect = document.createElement("select");
    vaultSelect.className = "input";
    for (const v of shareableVaults) {
      const opt = document.createElement("option");
      opt.value = v.id;
      opt.textContent =
        unlockedAccountIds.length > 1
          ? `${v.name} (${v.account_name || "Compte"})`
          : v.name;
      opt.selected = targetVault && v.id === targetVault.id;
      vaultSelect.append(opt);
    }
    vaultSelect.addEventListener("change", async () => {
      shareVaultId = vaultSelect.value;
      await draw();
    });

    const incoming = document.createElement("textarea");
    incoming.className = "input input-mono";
    incoming.placeholder = "Coller la carte reçue…";
    const email = document.createElement("input");
    email.type = "email";
    email.className = "input";
    email.placeholder = "prenom@exemple.fr";

    let chosenRole = "editor";
    const roleSeg = el("div", "", "segmented");
    const edBtn = el("button", "Édition");
    edBtn.type = "button";
    edBtn.className = "active";
    const roBtn = el("button", "Lecture seule");
    roBtn.type = "button";
    const afBtn = el("button", "Remplissage seul");
    afBtn.type = "button";
    const owBtn = el("button", "Administrateur");
    owBtn.type = "button";
    // A vault has one owner. Only the owner of a protected vault names an administrator; an
    // administrator invites the roles below its own.
    const mayNameAdmin = access.protected && targetVault?.role === "admin";
    const roleBtns = [
      ...(mayNameAdmin ? [{ btn: owBtn, role: "manager" }] : []),
      { btn: edBtn, role: "editor" },
      { btn: roBtn, role: "readonly" },
      { btn: afBtn, role: "autofill" },
    ];
    for (const entry of roleBtns) {
      entry.btn.addEventListener("click", () => {
        chosenRole = entry.role;
        for (const other of roleBtns) {
          other.btn.classList.toggle("active", other.role === chosenRole);
        }
      });
      roleSeg.append(entry.btn);
    }

    const inviteOut = document.createElement("textarea");
    inviteOut.className = "input input-mono";
    inviteOut.readOnly = true;
    inviteOut.hidden = true;
    const inviteErr = el("p", "", "gate-error");
    inviteErr.hidden = true;
    const inviteActions = el("div", "", "actions-row");
    const mailBtn = el("button", "Inviter par e-mail", "btn btn-primary");
    mailBtn.type = "button";
    mailBtn.addEventListener("click", async () => {
      if (!targetVault) return;
      const vault = targetVault;
      inviteErr.hidden = true;
      const address = email.value.trim();
      if (!isValidLocalEmail(address)) {
        inviteErr.textContent = "Saisissez l'adresse e-mail de la personne à inviter.";
        inviteErr.hidden = false;
        email.focus();
        return;
      }
      const accounts = Array.isArray(currentStatus?.accounts) ? currentStatus.accounts : [];
      const account = accounts.find(
        (/** @type {any} */ candidate) => candidate.id === (vault.account_id || "primary"),
      );
      const inviter = String(account?.email || "").trim();
      if (!inviter) {
        inviteErr.textContent = "Ajoutez votre adresse e-mail dans Réglages > Mon compte avant d'inviter.";
        inviteErr.hidden = false;
        return;
      }
      const proof = await askMemberChange({
        title: "Inviter par e-mail",
        detail: `Un message à ${address} s'ouvrira dans votre messagerie, avec l'invitation à « ${vault.name} » en pièce jointe (valable 7 jours). Rien ne part sans vous, et la personne n'entre qu'après votre accord.`,
        accountId: vault.account_id,
        needsTotp: true,
      });
      if (!proof) return;
      // The app puts the attached file's real name in place of {file}.
      const text = invitationEmailText(vault.name, inviter, "{file}");
      try {
        const result = await api({
          cmd: "create_email_invitation",
          vault_id: vault.id,
          email: address,
          role: chosenRole,
          subject: text.subject,
          body: text.body,
          ...proof,
        });
        email.value = "";
        if (result.composed && result.attached) {
          showToast("Message prêt dans votre messagerie : vérifiez-le puis envoyez-le.");
        } else if (result.composed) {
          showToast(`Message prêt : glissez-y le fichier « ${result.file_name} » affiché à l'écran, puis envoyez-le.`);
        } else {
          showToast(`${result.error || "Messagerie indisponible"}. Joignez à un e-mail le fichier « ${result.file_name} », affiché à l'écran.`);
        }
        await renderSentInvitations();
      } catch (error) {
        inviteErr.textContent = errorMessage(error);
        inviteErr.hidden = false;
      }
    });
    const prepBtn = el("button", "Préparer l'invitation", "btn btn-secondary");
    prepBtn.type = "button";
    const copyInviteBtn = el("button", "Copier l'invitation", "btn btn-secondary");
    copyInviteBtn.type = "button";
    copyInviteBtn.hidden = true;
    prepBtn.addEventListener("click", async () => {
      if (!targetVault) return;
      inviteErr.hidden = true;
      const proof = await askMemberChange({
        title: "Confirmer l'invitation",
        detail: `Inviter ${email.value.trim() || "cette personne"} dans « ${targetVault.name} ».`,
        accountId: targetVault.account_id,
        needsTotp: true,
      });
      if (!proof) return;
      try {
        const result = await api({
          cmd: "share_invite",
          vault_id: targetVault.id,
          card: incoming.value.trim(),
          label: email.value.trim(),
          role: chosenRole,
          ...proof,
        });
        inviteOut.value = result.payload;
        inviteOut.hidden = false;
        copyInviteBtn.hidden = false;
        await api({ cmd: "copy", text: result.payload });
        showToast("Invitation copiée. Envoyez-la par message, email ou AirDrop.");
        await renderMembers();
      } catch (error) {
        inviteErr.textContent = errorMessage(error);
        inviteErr.hidden = false;
      }
    });
    copyInviteBtn.addEventListener("click", async () => {
      await api({ cmd: "copy", text: inviteOut.value });
      showToast("Invitation copiée.");
    });
    inviteActions.append(prepBtn, copyInviteBtn);
    const mailRow = el("div", "", "actions-row");
    mailRow.append(mailBtn);
    const cardWay = document.createElement("details");
    cardWay.className = "invite-card-way";
    cardWay.append(
      el("summary", "Inviter avec la carte d'identité de la personne"),
      el(
        "p",
        "Si elle a déjà LocalVault, collez la carte qu'elle vous a envoyée : l'invitation à lui renvoyer est copiée aussitôt.",
        "section-desc",
      ),
      incoming,
      inviteActions,
      inviteOut,
    );
    if (access.can_manage) {
      inviteCard.append(vaultSelect, email, roleSeg, mailRow, inviteErr, cardWay);
    } else {
      inviteCard.append(
        vaultSelect,
        el(
          "p",
          "Seuls le propriétaire et les administrateurs de ce coffre peuvent inviter, retirer ou changer le rôle d'une personne.",
          "sec-note",
        ),
      );
    }
  }

  const acceptCard = el("div", "", "section-card");
  acceptCard.append(
    el("h3", "3. Accepter une invitation reçue"),
    el(
      "p",
      "Les éléments (mots de passe, 2FA, notes) se synchronisent automatiquement en chiffré de bout en bout, en Wi-Fi ou à distance.",
      "section-desc",
    ),
  );
  const received = document.createElement("textarea");
  received.className = "input input-mono";
  received.placeholder = "Coller l'invitation reçue…";
  const acceptErr = el("p", "", "gate-error");
  acceptErr.hidden = true;
  const acceptBtn = el("button", "Accepter l'invitation", "btn btn-primary");
  acceptBtn.type = "button";
  acceptBtn.addEventListener("click", async () => {
    acceptErr.hidden = true;
    try {
      await api({
        cmd: "accept_share",
        account_id: selectedIdentityAccount || null,
        payload: received.value.trim(),
      });
      received.value = "";
      showToast("Invitation acceptée et synchronisation lancée.");
      await draw();
    } catch (error) {
      acceptErr.textContent = errorMessage(error);
      acceptErr.hidden = false;
    }
  });
  const acceptRow = el("div", "", "actions-row");
  acceptRow.append(acceptBtn);
  acceptCard.append(received, acceptErr, acceptRow);
  try {
    /** @type {any[]} */
    const waiting = (await api({ cmd: "joined_invitations" })).invitations || [];
    for (const joined of waiting) {
      const waitingNote = el(
        "p",
        `En attente de l'accord de ${joined.inviter_label} pour rejoindre « ${joined.vault_name} ». Si on vous le demande, votre code est ${joined.code}. Le coffre apparaîtra dès que votre demande sera acceptée.`,
        "sec-note",
      );
      const giveUpBtn = el("button", "Abandonner", "btn btn-secondary btn-sm");
      giveUpBtn.type = "button";
      giveUpBtn.addEventListener("click", async () => {
        giveUpBtn.disabled = true;
        try {
          await api({ cmd: "give_up_invitation", vault_id: joined.vault_id });
          showToast(`Vous ne demandez plus à rejoindre « ${joined.vault_name} ».`);
          await draw();
        } catch (error) {
          giveUpBtn.disabled = false;
          showToast(errorMessage(error));
        }
      });
      const waitingRow = el("div", "", "actions-row");
      waitingRow.append(giveUpBtn);
      acceptCard.append(waitingNote, waitingRow);
    }
  } catch {
    // Waiting invitations are only a reminder: the rest of the page works without them.
  }

  const membersCard = el("div", "", "section-card");
  membersCard.append(el("h3", "Membres, rôles et transfert"));
  if (access.protected) {
    membersCard.append(
      el(
        "p",
        "Le propriétaire gère tout. Les administrateurs gèrent les personnes en dessous d'eux. Personne ne peut retirer le propriétaire : il ne change que par un transfert. Chaque changement demande le code 2FA du compte puis la confirmation sur l'ordinateur.",
        "section-desc",
      ),
    );
  }
  const membersList = el("div");
  const sentList = el("div", "", "sent-invitations");
  membersCard.append(membersList, sentList);

  /** Invitations sent by email for this vault: who opened one waits for an answer. */
  async function renderSentInvitations() {
    sentList.replaceChildren();
    if (!targetVault || !access.can_manage) return;
    const vault = targetVault;
    /** @type {any[]} */
    let sent = [];
    try {
      sent = ((await api({ cmd: "list_email_invitations" })).invitations || []).filter(
        (/** @type {any} */ invite) => invite.vault_id === vault.id,
      );
    } catch {
      return;
    }
    if (!sent.length) return;
    sentList.append(el("h4", "Invitations envoyées", "sent-invitations-title"));
    for (const invite of sent) {
      const row = el("div", "", "member-row");
      const info = el("div", "", "member-info");
      const until = new Date(invite.expires_unix * 1000).toLocaleDateString("fr-FR", {
        day: "numeric",
        month: "long",
      });
      info.append(
        el("span", invite.email, "member-email"),
        el(
          "span",
          invite.requested
            ? `${invite.full_access ? "Administrateur de tous les coffres partagés" : invitationRoleLabel(invite.role)} · ${invite.requested.device_name ? `ouverte sur « ${invite.requested.device_name} »` : "ouverte"} · code ${invite.requested.code}`
            : `${invite.full_access ? "Administrateur de tous les coffres partagés" : invitationRoleLabel(invite.role)} · en attente, valable jusqu'au ${until}`,
          "member-role",
        ),
      );
      row.append(info);
      if (invite.requested) {
        const letIn = el("button", "Accepter", "btn btn-primary btn-sm");
        letIn.type = "button";
        letIn.addEventListener("click", async () => {
          await changeMembers(
            `Laisser entrer ${invite.email}`,
            `Un e-mail peut être transféré : avant d'accepter, demandez à ${invite.email} (par téléphone ou par message) le code affiché dans son LocalVault. Il doit être ${invite.requested.code}. Si c'est bien le cas, cette personne ${invite.full_access ? "administrera tous vos coffres partagés, y compris ceux que vous créerez ensuite" : `rejoindra « ${vault.name} » avec le rôle ${invitationRoleLabel(invite.role)}`}.`,
            (proof) =>
              api({ cmd: "accept_email_invitation", vault_id: vault.id, token: invite.token, ...proof }),
            invite.full_access
              ? `${invite.email} administre maintenant tous vos coffres partagés.`
              : `${invite.email} a maintenant accès à « ${vault.name} ».`,
          );
        });
        row.append(letIn);
      }
      const drop = el("button", invite.requested ? "Refuser" : "Annuler", "btn btn-ghost btn-sm");
      drop.type = "button";
      drop.addEventListener("click", async () => {
        try {
          await api({ cmd: "cancel_email_invitation", vault_id: vault.id, token: invite.token });
          showToast(invite.requested ? "Demande refusée : l'invitation n'est plus valable." : "Invitation annulée.");
        } catch (error) {
          showToast(errorMessage(error));
        }
        await renderSentInvitations();
      });
      row.append(drop);
      sentList.append(row);
    }
  }

  /** @param {string} role */
  function roleLabel(role) {
    return role === "admin" || role === "owner"
      ? "Propriétaire"
      : role === "manager"
        ? "Administrateur"
        : role === "editor"
          ? "Édition"
          : role === "autofill"
            ? "Remplissage seul"
            : "Lecture seule";
  }

  /**
   * Runs a member change once the person confirmed it, then shows the members again.
   * @param {string} title @param {string} detail @param {(proof: object) => Promise<unknown>} run
   * @param {string} done
   */
  async function changeMembers(title, detail, run, done) {
    if (!targetVault) return;
    const proof = await askMemberChange({
      title,
      detail,
      accountId: targetVault.account_id,
      needsTotp: true,
    });
    if (!proof) {
      await draw();
      return;
    }
    try {
      await run(proof);
      showToast(done);
    } catch (error) {
      showToast(errorMessage(error));
    }
    await draw();
  }

  async function renderMembers() {
    membersList.replaceChildren();
    if (!targetVault) {
      membersList.append(el("p", "Aucun coffre sélectionné.", "section-desc"));
      return;
    }
    const vault = targetVault;
    const rank = (/** @type {string} */ role) =>
      ["admin", "owner", "manager", "editor", "readonly", "autofill"].indexOf(role);
    const visible = access.members
      .filter((/** @type {any} */ member) => !member.removed)
      .sort((/** @type {any} */ a, /** @type {any} */ b) => rank(a.role) - rank(b.role));
    if (!visible.length) {
      membersList.append(el("p", "Aucun membre invité.", "section-desc"));
      return;
    }
    const isOwner = vault.role === "admin";
    // No second owner is named, in an older unprotected vault either.
    const roleChoices = !access.protected
      ? ["editor", "readonly", "autofill"]
      : isOwner
        ? ["manager", "editor", "readonly", "autofill"]
        : ["editor", "readonly", "autofill"];
    const limited = (/** @type {string} */ role) => ["editor", "readonly", "autofill"].includes(role);
    for (const member of visible) {
      const row = el("div", "", "member-row");
      const info = el("div", "", "member-info");
      const who = member.me ? "Vous (cet appareil)" : member.label || "Autre appareil";
      info.append(el("span", who, "member-email"), el("span", roleLabel(member.role), "member-role"));
      row.append(info);
      // The owner is untouchable: only its own lost devices can be removed, by the owner.
      if (access.can_manage && !member.me && access.protected && member.role === "admin") {
        if (isOwner) {
          const dropBtn = el("button", "Retirer cet appareil", "btn btn-danger btn-sm");
          dropBtn.type = "button";
          dropBtn.addEventListener("click", async () => {
            await changeMembers(
              "Retirer cet appareil",
              `${who} ne recevra plus rien de « ${vault.name} » et la clé du coffre sera renouvelée.`,
              (proof) => api({ cmd: "revoke_member", vault_id: vault.id, ed25519: member.ed25519, ...proof }),
              "Appareil retiré et clé du coffre renouvelée.",
            );
          });
          row.append(dropBtn);
        }
      } else if (
        access.can_manage &&
        !member.me &&
        (!access.protected || isOwner || limited(member.role))
      ) {
        const roleSelect = document.createElement("select");
        roleSelect.className = "input";
        roleSelect.setAttribute("aria-label", `Rôle de ${who}`);
        const choices = roleChoices.includes(member.role) ? roleChoices : [member.role, ...roleChoices];
        for (const role of choices) {
          const opt = document.createElement("option");
          opt.value = role;
          opt.textContent = roleLabel(role);
          opt.selected = role === member.role;
          roleSelect.append(opt);
        }
        roleSelect.addEventListener("change", async () => {
          const role = roleSelect.value;
          await changeMembers(
            "Changer le rôle",
            `${who} passe à « ${roleLabel(role)} » dans « ${vault.name} ».`,
            (proof) =>
              api({ cmd: "set_member_role", vault_id: vault.id, ed25519: member.ed25519, role, ...proof }),
            "Rôle modifié.",
          );
        });
        const removeBtn = el("button", "Retirer l'accès", "btn btn-danger btn-sm");
        removeBtn.type = "button";
        removeBtn.addEventListener("click", async () => {
          await changeMembers(
            "Retirer l'accès",
            `${who} ne recevra plus rien de « ${vault.name} » et la clé du coffre sera renouvelée.`,
            (proof) => api({ cmd: "revoke_member", vault_id: vault.id, ed25519: member.ed25519, ...proof }),
            "Accès retiré et clé du coffre renouvelée. Synchronisation de la révocation en cours.",
          );
        });
        row.append(roleSelect, removeBtn);
        if (access.protected && isOwner && member.role === "manager") {
          const transferBtn = el("button", "Transférer le coffre", "btn btn-secondary btn-sm");
          transferBtn.type = "button";
          transferBtn.addEventListener("click", async () => {
            await changeMembers(
              "Transférer le coffre",
              `${who} deviendra propriétaire de « ${vault.name} » après son accord, puis vos appareils sortiront du coffre 24 heures après cette demande. Vous pourrez annuler d'ici là.`,
              (proof) =>
                api({ cmd: "offer_vault_transfer", vault_id: vault.id, ed25519: member.ed25519, ...proof }),
              "Transfert proposé. Il attend l'accord de la personne.",
            );
          });
          row.append(transferBtn);
        }
      }
      membersList.append(row);
    }
  }

  const transfersCard = await drawTransfersCard();

  await renderMembers();
  await renderSentInvitations();
  if (embedded) {
    inviteCard.querySelector("select")?.setAttribute("hidden", "");
    const inviteTitle = inviteCard.querySelector("h3");
    if (inviteTitle) inviteTitle.textContent = "Inviter une personne";
    const inviteDesc = inviteCard.querySelector(".section-desc");
    if (inviteDesc) {
      inviteDesc.textContent =
        "Saisissez l'adresse e-mail et le niveau d'accès : l'invitation part en pièce jointe depuis votre messagerie, et vous confirmez l'arrivée de la personne avec votre code 2FA.";
    }
    inner.append(membersCard, inviteCard);
    if (transfersCard) inner.append(transfersCard);
    return;
  }
  inner.append(head);
  if (transfersCard) inner.append(transfersCard);
  inner.append(myCard, inviteCard, acceptCard, membersCard);
}

/**
 * Opens a vault's page on one of its tabs.
 * @param {string} vaultId
 * @param {string} [tab]
 */
function openVaultPage(vaultId, tab = "people") {
  selectedVault = vaultId;
  shareVaultId = vaultId;
  vaultPageTab = tab;
  activeView = "vault";
  draw().catch(() => {});
}

/**
 * A vault's page: its picture, name and description, then who has access, which AI agents
 * may use it, and which apps may open it.
 * @param {HTMLElement} inner
 * @param {any[]} vaults
 */
async function drawVaultPage(inner, vaults) {
  const vault = vaults.find((v) => v.id === selectedVault);
  if (!vault) {
    activeView = "item";
    await draw();
    return;
  }
  const isPersonal = vault.kind === "personal";
  const access = {
    desktop: vault.access?.desktop !== false,
    mobile: vault.access?.mobile !== false,
    browser: vault.access?.browser !== false,
    cli: vault.access?.cli !== false,
    agents: String(vault.access?.agents || "write"),
  };

  const head = el("div", "", "vault-page-head");
  const identity = el("div", "", "vault-page-identity");
  const text = el("div", "", "vault-page-text");
  text.append(el("h2", vault.name, "detail-title"));
  text.append(
    el(
      "p",
      vault.description || (isPersonal ? "Votre coffre privé." : "Aucune description."),
      "detail-sub",
    ),
  );
  identity.append(vaultIconNode(vault, 56), text);
  const headActions = el("div", "", "actions-row");
  if (vault.can_manage) {
    const editBtn = el("button", "Modifier", "btn btn-secondary btn-sm");
    editBtn.type = "button";
    editBtn.addEventListener("click", () => openEditVaultModal(vault));
    headActions.append(editBtn);
  }
  const openBtn = el("button", "Afficher les éléments", "btn btn-secondary btn-sm");
  openBtn.type = "button";
  openBtn.addEventListener("click", () => {
    navSection = "vault";
    selectedItem = "";
    activeView = "item";
    draw().catch(() => {});
  });
  const closeBtn = el("button", "Fermer", "btn btn-secondary btn-sm");
  closeBtn.type = "button";
  closeBtn.addEventListener("click", () => {
    activeView = "item";
    draw().catch(() => {});
  });
  headActions.append(openBtn, closeBtn);
  head.append(identity, headActions);

  const tabs = el("div", "", "segmented vault-page-tabs");
  tabs.setAttribute("role", "tablist");
  const body = el("div", "", "vault-page-body");
  for (const [key, label] of [
    ["people", "Personnes"],
    ["integrations", "Intégrations"],
    ["apps", "Accès à l'application"],
  ]) {
    const tab = el("button", label);
    tab.type = "button";
    tab.setAttribute("role", "tab");
    tab.setAttribute("aria-selected", String(vaultPageTab === key));
    if (vaultPageTab === key) tab.className = "active";
    tab.addEventListener("click", () => {
      vaultPageTab = key;
      draw().catch(() => {});
    });
    tabs.append(tab);
  }

  const managerNote = vault.can_manage
    ? null
    : el("p", "Seule une personne qui gère ce coffre peut changer ces réglages.", "sec-note");

  /** @param {Partial<typeof access>} change */
  const saveAccess = async (change) => {
    try {
      await api({ cmd: "set_vault_access", vault_id: vault.id, ...access, ...change });
      showToast("Accès du coffre mis à jour.");
    } catch (error) {
      showToast(errorMessage(error));
    }
    await draw();
  };

  if (vaultPageTab === "people") {
    if (isPersonal) {
      const card = el("div", "", "section-card");
      card.append(
        el("h3", "Personnes"),
        el("p", "Le coffre Personnel est à vous seul et ne se partage pas. Vos autres appareils y ont accès.", "section-desc"),
      );
      body.append(card);
    } else {
      await drawShareView(body, vaults, true);
      const more = el("button", "Montrer ma carte ou accepter une invitation…", "btn btn-secondary btn-sm");
      more.type = "button";
      more.addEventListener("click", () => {
        activeView = "share";
        draw().catch(() => {});
      });
      body.append(more);
    }
  } else if (vaultPageTab === "integrations") {
    const card = el("div", "", "section-card");
    card.append(
      el("h3", "Agents IA"),
      el(
        "p",
        "Ce que les agents IA (Claude, Cursor, ChatGPT…) peuvent faire dans ce coffre, pour tous ses membres.",
        "section-desc",
      ),
    );
    const seg = el("div", "", "segmented");
    for (const [value, label] of [
      ["none", "Aucun accès"],
      ["read", "Lecture seule"],
      ["write", "Lecture et écriture"],
    ]) {
      const btn = el("button", label);
      btn.type = "button";
      if (access.agents === value) btn.className = "active";
      btn.disabled = !vault.can_manage;
      btn.addEventListener("click", () => {
        if (access.agents !== value) saveAccess({ agents: value });
      });
      seg.append(btn);
    }
    card.append(seg);
    if (!currentSettings?.mcp_enabled) {
      card.append(
        el(
          "p",
          "Les agents IA sont désactivés sur cet ordinateur : aucun agent ne voit ce coffre pour l'instant. Activez-les dans la section Développeur de la barre latérale.",
          "sec-note",
        ),
      );
    }
    if (managerNote) card.append(managerNote);
    body.append(card);
    if (!isPersonal && access.agents !== "none") {
      const lockedCard = el("div", "", "section-card");
      const openNow = (currentSettings?.agent_open_vaults || []).some(
        (/** @type {{ vault_id: string }} */ entry) => entry.vault_id === vault.id,
      );
      const sw = createSwitchRow(
        "Lisible par les agents même quand LocalVault est verrouillé",
        "Sur cet ordinateur seulement. Les agents peuvent lire ce coffre (identifiants, mots de passe, codes 2FA) sans que vous le déverrouilliez ; vos autres coffres restent fermés. Pour modifier, il faut toujours déverrouiller. Chaque lecture est inscrite dans l'activité. Réservez-le aux comptes que vos agents doivent utiliser.",
        openNow,
      );
      sw.input.addEventListener("change", async () => {
        sw.input.disabled = true;
        try {
          await api({ cmd: "set_agent_open_vault", vault_id: vault.id, open: sw.input.checked });
          applyVisualSettings(await api({ cmd: "get_settings" }));
          showToast(
            sw.input.checked
              ? `« ${vault.name} » reste lisible par les agents quand LocalVault est verrouillé.`
              : `« ${vault.name} » se ferme aux agents avec le reste de LocalVault.`,
          );
        } catch (error) {
          sw.input.checked = !sw.input.checked;
          showToast(errorMessage(error));
        } finally {
          sw.input.disabled = false;
        }
      });
      lockedCard.append(sw.row);
      body.append(lockedCard);
    }
  } else {
    const card = el("div", "", "section-card");
    card.append(
      el("h3", "Accès à l'application"),
      el(
        "p",
        "Choisissez dans quelles apps LocalVault ce coffre s'ouvre, pour tous ses membres. Les changements s'appliquent sur leurs appareils à la prochaine synchronisation.",
        "section-desc",
      ),
    );
    for (const [key, title, desc] of [
      ["desktop", "App de bureau", "Mac, Windows et Linux. Les personnes qui gèrent le coffre gardent toujours l'accès dans cette app."],
      ["mobile", "App mobile", "iPhone, iPad et Android, avec le remplissage automatique et l'extension Safari du téléphone."],
      ["browser", "Extension de navigateur", "Chrome, Brave, Edge et Firefox sur ordinateur."],
      ["cli", "Ligne de commande", "L'outil localvault dans le Terminal."],
    ]) {
      const sw = createSwitchRow(title, desc, Boolean(access[/** @type {"desktop"|"mobile"|"browser"|"cli"} */ (key)]));
      sw.input.disabled = !vault.can_manage;
      sw.input.addEventListener("change", () => {
        saveAccess({ [key]: sw.input.checked });
      });
      card.append(sw.row);
    }
    card.append(
      el(
        "p",
        "Ces règles sont respectées par toutes les apps LocalVault. Elles ne remplacent pas le retrait d'une personne : quelqu'un qui ne doit plus voir ce coffre doit en être retiré.",
        "sec-note",
      ),
    );
    if (managerNote) card.append(managerNote);
    body.append(card);
  }

  inner.append(head, tabs, body);
}

/** @param {number} ms */
function formatTransferDate(ms) {
  return new Date(ms).toLocaleString("fr-FR", { dateStyle: "long", timeStyle: "short" });
}

/**
 * Vault hand-overs still under way: offers to answer, and those this device made.
 * @returns {Promise<HTMLElement | null>}
 */
async function drawTransfersCard() {
  const transfers = (await api({ cmd: "list_vault_transfers" })).filter(
    (/** @type {any} */ transfer) => transfer.state === "offered" || transfer.state === "accepted",
  );
  if (!transfers.length) return null;
  const card = el("div", "", "section-card");
  card.append(el("h3", "Transferts de coffre en cours"));
  for (const transfer of transfers) {
    const row = el("div", "", "member-row");
    const from = transfer.from_label || "Un administrateur";
    const to = transfer.to_label || "la personne choisie";
    const due = formatTransferDate(transfer.due_at);
    /** @type {string} */
    let text;
    if (transfer.direction === "incoming") {
      text =
        transfer.state === "offered"
          ? `${from} veut vous confier « ${transfer.vault_name} » : vous en deviendrez le propriétaire et ${from} en sortira.`
          : `Vous avez accepté. « ${transfer.vault_name} » vous sera confié au plus tôt le ${due}.`;
    } else if (transfer.direction === "outgoing") {
      text =
        transfer.state === "offered"
          ? `Transfert de « ${transfer.vault_name} » à ${to} : en attente de son accord.`
          : `${to} a accepté. Le transfert de « ${transfer.vault_name} » aura lieu le ${due}. Vous pouvez encore l'annuler.`;
    } else {
      text = `Transfert de « ${transfer.vault_name} » à ${to} en cours.`;
    }
    row.append(el("p", text, "member-info"));
    const actions = el("div", "", "actions-row");
    if (transfer.direction === "incoming" && transfer.state === "offered") {
      const acceptBtn = el("button", "Accepter", "btn btn-primary btn-sm");
      acceptBtn.type = "button";
      acceptBtn.addEventListener("click", async () => {
        const proof = await askMemberChange({
          title: "Accepter le coffre",
          detail: `Vous deviendrez responsable de « ${transfer.vault_name} » et de ses membres.`,
          accountId: transfer.account_id,
          needsTotp: false,
        });
        if (!proof) return;
        try {
          await api({
            cmd: "answer_vault_transfer",
            vault_id: transfer.vault_id,
            transfer_id: transfer.transfer_id,
            accept: true,
            current_password: proof.current_password,
          });
          showToast("Transfert accepté.");
        } catch (error) {
          showToast(errorMessage(error));
        }
        await draw();
      });
      const declineBtn = el("button", "Refuser", "btn btn-ghost btn-sm");
      declineBtn.type = "button";
      declineBtn.addEventListener("click", async () => {
        try {
          await api({
            cmd: "answer_vault_transfer",
            vault_id: transfer.vault_id,
            transfer_id: transfer.transfer_id,
            accept: false,
          });
          showToast("Transfert refusé.");
        } catch (error) {
          showToast(errorMessage(error));
        }
        await draw();
      });
      actions.append(acceptBtn, declineBtn);
    }
    if (transfer.direction === "outgoing") {
      const cancelBtn = el("button", "Annuler le transfert", "btn btn-danger btn-sm");
      cancelBtn.type = "button";
      cancelBtn.addEventListener("click", async () => {
        try {
          await api({
            cmd: "cancel_vault_transfer",
            vault_id: transfer.vault_id,
            transfer_id: transfer.transfer_id,
          });
          showToast("Transfert annulé.");
        } catch (error) {
          showToast(errorMessage(error));
        }
        await draw();
      });
      actions.append(cancelBtn);
    }
    if (actions.childElementCount) row.append(actions);
    card.append(row);
  }
  return card;
}

/**
 * Fetches the account's pairing QR. A device paired to an account that administers a protected
 * vault becomes its administrator, so the app then asks for the 2FA code and Touch ID first.
 * @param {string} accountId empty for the main account
 * @param {boolean} ask false to get null instead of asking, for screens that load the QR on their own
 * @returns {Promise<{ svg: string, payload: string } | null>}
 */
async function loadPairingQr(accountId, ask) {
  const request = { cmd: "pairing_qr", account_id: accountId || null };
  const first = await api(request);
  if (!first?.needs_proof) return first;
  if (!ask) return null;
  const provingAccount = String(first.account_id || accountId || "") || undefined;
  const proof = await askMemberChange({
    title: "Appairer un nouvel appareil",
    detail:
      "Ce compte administre un coffre protégé : le nouvel appareil en deviendra administrateur. Confirmez avec le code 2FA du compte.",
    accountId: provingAccount,
    needsTotp: true,
    hasTotp: Boolean(first.has_totp),
  });
  if (!proof) throw new Error("Appairage annulé.");
  return api({ ...request, account_id: provingAccount || null, ...proof });
}

/**
 * Asks, before a member change, for the account's 2FA code and, on a computer without Touch ID
 * or Windows Hello, the master password. The app then asks Touch ID / Windows Hello itself.
 * @param {{ title: string, detail: string, accountId: string | undefined, needsTotp: boolean, hasTotp?: boolean, keepOnRedraw?: boolean }} options
 * @returns {Promise<{ totp_code: string | null, current_password: string | null } | null>}
 */
function askMemberChange(options) {
  const accounts = Array.isArray(currentStatus?.accounts) ? currentStatus.accounts : [];
  const account = accounts.find(
    (/** @type {any} */ candidate) => candidate.id === (options.accountId || "primary"),
  );
  // The server's answer wins: the account list only knows the 2FA of unlocked accounts.
  const hasTotp = options.hasTotp ?? Boolean(account?.has_totp_guard);
  const biometric = Boolean(currentStatus?.biometric_supported);
  const shortLabel = String(currentStatus?.biometric_short_label || "Touch ID");
  return new Promise((resolve) => {
    const backdrop = el("div", "", "modal-backdrop");
    if (options.keepOnRedraw) backdrop.dataset.keepOnRedraw = "";
    /** @param {{ totp_code: string | null, current_password: string | null } | null} value */
    const close = (value) => {
      document.removeEventListener("keydown", onKey);
      backdrop.remove();
      resolve(value);
    };
    backdrop.addEventListener("lv-dismiss", () => close(null));
    /** @param {KeyboardEvent} event */
    const onKey = (event) => {
      if (event.key === "Escape") close(null);
    };
    document.addEventListener("keydown", onKey);
    wireBackdropDismiss(backdrop, () => close(null));
    const modal = el("form", "", "compact-modal");
    modal.addEventListener("click", (event) => event.stopPropagation());
    modal.append(el("h2", options.title), el("p", options.detail, "sec-note"));
    const acts = el("div", "", "actions-row");
    const cancelBtn = el("button", "Annuler", "btn btn-ghost btn-sm");
    cancelBtn.type = "button";
    cancelBtn.addEventListener("click", () => close(null));

    if (options.needsTotp && !hasTotp) {
      modal.append(
        el(
          "p",
          "Cette action demande la double authentification du compte, qui n'est pas encore activée. Activez-la, puis recommencez.",
          "sec-note",
        ),
      );
      const enableBtn = el("button", "Activer la double authentification", "btn btn-primary btn-sm");
      enableBtn.type = "button";
      enableBtn.addEventListener("click", () => {
        close(null);
        settingsTab = "security";
        settingsOpen = true;
        draw().catch(() => {});
      });
      acts.append(cancelBtn, enableBtn);
      modal.append(acts);
      backdrop.append(modal);
      app?.append(backdrop);
      enableBtn.focus();
      return;
    }

    const form = el("div", "", "modal-form-stack");
    /** @type {HTMLInputElement | null} */
    let totpInput = null;
    if (options.needsTotp) {
      totpInput = document.createElement("input");
      totpInput.className = "input input-mono totp-code-input";
      totpInput.type = "text";
      totpInput.inputMode = "numeric";
      totpInput.autocomplete = "one-time-code";
      totpInput.maxLength = 7;
      totpInput.placeholder = "Code 2FA à 6 chiffres";
      const codeField = el("div", "", "field-group");
      codeField.append(el("span", "Code 2FA du compte", "field-label"), totpInput);
      form.append(codeField);
    }
    /** @type {ReturnType<typeof createPasswordInputWithEye> | null} */
    let passCtrl = null;
    if (!biometric) {
      passCtrl = createPasswordInputWithEye({
        placeholder: "Mot de passe",
        autocomplete: "current-password",
        ariaLabel: "Mot de passe",
      });
      const passField = el("div", "", "field-group");
      passField.append(el("span", "Mot de passe", "field-label"), passCtrl.box);
      form.append(passField);
    } else {
      form.append(el("p", `${shortLabel} vous sera ensuite demandé.`, "sec-note"));
    }
    const errBox = el("p", "", "gate-error");
    errBox.hidden = true;
    form.append(errBox);
    modal.append(form);

    const confirmBtn = el("button", "Confirmer", "btn btn-primary btn-sm");
    confirmBtn.type = "submit";
    acts.append(cancelBtn, confirmBtn);
    modal.append(acts);
    modal.addEventListener("submit", (event) => {
      event.preventDefault();
      errBox.hidden = true;
      const digits = totpInput ? totpInput.value.replace(/\D/g, "") : "";
      if (totpInput && digits.length !== 6) {
        errBox.textContent = "Saisissez le code 2FA à 6 chiffres.";
        errBox.hidden = false;
        totpInput.focus();
        return;
      }
      if (passCtrl && !passCtrl.input.value) {
        errBox.textContent = "Saisissez votre mot de passe.";
        errBox.hidden = false;
        passCtrl.input.focus();
        return;
      }
      close({
        totp_code: totpInput ? digits : null,
        current_password: passCtrl ? passCtrl.input.value : null,
      });
    });
    backdrop.append(modal);
    app?.append(backdrop);
    (totpInput || passCtrl?.input || confirmBtn).focus();
  });
}

/** @param {HTMLElement} inner */
function drawWifiView(inner) {
  const head = toolHeader(
    "Synchronisation Wi-Fi",
    "Synchronise directement vos appareils sur le réseau local, sans serveur ni relais.",
  );

  const qrCard = el("div", "", "section-card");
  qrCard.append(
    el("h3", "Appairer un autre appareil"),
    el("p", "Le QR code d'appairage est valable 5 minutes pour un seul appareil.", "section-desc"),
  );
  const qrBox = el("div", "", "qr-box");
  qrBox.hidden = true;
  const qrText = document.createElement("textarea");
  qrText.className = "input input-mono";
  qrText.readOnly = true;
  qrText.hidden = true;
  const qrActions = el("div", "", "actions-row");
  const showQr = el("button", "Afficher le QR d'appairage", "btn btn-secondary");
  showQr.type = "button";
  const syncNow = el("button", "Synchroniser maintenant", "btn btn-primary");
  syncNow.type = "button";
  showQr.addEventListener("click", async () => {
    let result;
    try {
      result = await loadPairingQr("", true);
    } catch (err) {
      showToast(errorMessage(err));
      return;
    }
    if (!result) return;
    qrBox.innerHTML = result.svg;
    qrBox.hidden = false;
    qrText.value = result.payload;
    qrText.hidden = false;
  });
  syncNow.addEventListener("click", async () => {
    try {
      const result = await api({ cmd: "sync_now" });
      showToast(`${result.peers} pair(s) synchronisé(s).`);
    } catch (error) {
      showToast(errorMessage(error));
    }
  });
  qrActions.append(syncNow, showQr);
  qrCard.append(qrActions, qrBox, qrText);

  const pairCard = el("div", "", "section-card");
  pairCard.append(el("h3", "Coller un code d'appairage"));
  const payload = document.createElement("textarea");
  payload.className = "input input-mono";
  payload.placeholder = "Coller le texte d'appairage de l'autre appareil…";
  const pairErr = el("p", "", "gate-error");
  pairErr.hidden = true;
  const pairBtn = el("button", "Appairer", "btn btn-primary");
  pairBtn.type = "button";
  pairBtn.addEventListener("click", async () => {
    pairErr.hidden = true;
    try {
      await api({ cmd: "accept_pairing", payload: payload.value.trim() });
      payload.value = "";
      showToast("Appareil appairé.");
    } catch (error) {
      pairErr.textContent = errorMessage(error);
      pairErr.hidden = false;
    }
  });
  const pairRow = el("div", "", "actions-row");
  pairRow.append(pairBtn);
  pairCard.append(payload, pairErr, pairRow);

  inner.append(head, qrCard, pairCard);
}

/**
 * @param {HTMLElement} inner
 * @param {any} status
 */
function drawChromeView(inner, status) {
  const head = toolHeader(
    "Extension Chrome",
    "Remplissage local par messagerie native. Aucun serveur HTTP.",
  );
  const card = el("div", "", "section-card");
  card.append(el("h3", "Installer l'hôte natif"));
  const host = document.createElement("input");
  host.className = "input input-mono";
  host.value = status.host_path || "";
  host.placeholder = "Chemin de vault-native-host";
  const ext = document.createElement("input");
  ext.className = "input input-mono";
  ext.placeholder = "Identifiant de l'extension Chrome (32 lettres a-p)";
  const installBtn = el("button", "Installer l'hôte Chrome", "btn btn-primary");
  installBtn.type = "button";
  installBtn.addEventListener("click", async () => {
    try {
      await api({ cmd: "install_host", host_path: host.value, extension_id: ext.value.trim() });
      showToast("Manifeste installé. Rechargez l'extension dans Chrome.");
    } catch (error) {
      showToast(errorMessage(error));
    }
  });
  const row = el("div", "", "actions-row");
  row.append(installBtn);
  card.append(host, ext, row);

  const approval = el("div", "", "section-card");
  approval.append(el("h3", "Autorisations locales"));
  if (status.pending_host) {
    const banner = el("div", "", "banner");
    banner.append(el("span", `Demande en attente : ${status.pending_host.slice(0, 16)}…`));
    const btns = el("div", "", "actions-row");
    const ok = el("button", "Autoriser", "btn btn-primary btn-sm");
    ok.type = "button";
    ok.addEventListener("click", async () => {
      await api({ cmd: "approve_host", accept: true });
      showToast("Hôte autorisé.");
      await draw();
    });
    const no = el("button", "Refuser", "btn btn-danger btn-sm");
    no.type = "button";
    no.addEventListener("click", async () => {
      await api({ cmd: "approve_host", accept: false });
      await draw();
    });
    btns.append(ok, no);
    banner.append(btns);
    approval.append(banner);
  } else {
    approval.append(
      el(
        "p",
        `Aucun client en attente (${status.trusted_hosts_count || 0} client(s) local(aux) autorisé(s)).`,
        "section-desc",
      ),
    );
  }

  inner.append(head, card, approval);
}

/** @param {HTMLElement} inner */
async function drawGeneratorView(inner) {
  const head = toolHeader("Générateur de mots de passe", "Entropie locale sécurisée.");

  const card = el("div", "", "section-card");
  const out = el("div", "…", "generated-box");
  const lengthInput = document.createElement("input");
  lengthInput.type = "range";
  lengthInput.min = "12";
  lengthInput.max = "64";
  lengthInput.value = "24";
  const lenLabel = el("span", "Longueur : 24 caractères", "field-label");

  const digits = createSwitchRow("Chiffres", "Inclure 0 à 9", true);
  const symbols = createSwitchRow("Symboles", "Inclure les caractères spéciaux", true);

  async function regen() {
    const len = Number(lengthInput.value) || 24;
    lenLabel.textContent = `Longueur : ${len} caractères`;
    const result = await api({
      cmd: "generate",
      length: len,
      digits: digits.input.checked,
      symbols: symbols.input.checked,
    });
    out.textContent = result.password;
  }

  lengthInput.addEventListener("input", () => regen().catch(() => {}));
  digits.input.addEventListener("change", () => regen().catch(() => {}));
  symbols.input.addEventListener("change", () => regen().catch(() => {}));

  const actions = el("div", "", "actions-row");
  const copyBtn = el("button", "Copier", "btn btn-primary");
  copyBtn.type = "button";
  copyBtn.addEventListener("click", async () => {
    await api({ cmd: "copy", text: out.textContent || "" });
    copiedToast("Mot de passe");
  });
  const nextBtn = el("button", "Nouveau", "btn btn-secondary");
  nextBtn.type = "button";
  nextBtn.addEventListener("click", () => regen().catch(() => {}));
  actions.append(copyBtn, nextBtn);

  card.append(out, lenLabel, lengthInput, digits.row, symbols.row, actions);
  inner.append(head, card);
  await regen();
}

/** @param {string} path */
function fileBaseName(path) {
  const parts = String(path || "").split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

/** @param {boolean} unlocked */
function syncImportDownloadsWatcher(unlocked) {
  const shouldWatch =
    unlocked &&
    activeView === "import" &&
    !importState.importing &&
    !importState.preview &&
    !importState.report;
  if (!shouldWatch) {
    if (importWatchTimer !== null) {
      window.clearInterval(importWatchTimer);
      importWatchTimer = null;
    }
    return;
  }
  if (importWatchTimer !== null) return;
  const runScan = async () => {
    if (importWatchBusy || activeView !== "import" || importState.importing || importState.preview) {
      return;
    }
    importWatchBusy = true;
    try {
      const res = await api({ cmd: "scan_downloads_imports" });
      const incoming = Array.isArray(res?.candidates) ? res.candidates : [];
      const dismissed = new Set(importState.dismissedPaths || []);
      const filtered = incoming.filter((/** @type {any} */ c) => c?.path && !dismissed.has(c.path));
      const sig = (/** @type {any[]} */ list) =>
        list.map((c) => `${c.path}|${c.modified_ms}|${c.total_items}`).join(";");
      if (sig(filtered) !== sig(importState.detectedFiles || [])) {
        importState.detectedFiles = filtered;
        if (activeView === "import" && !importState.importing && !importState.preview) {
          await draw();
        }
      }
    } catch {
      /* Ignore transient scan errors while browser finishes writing file */
    } finally {
      importWatchBusy = false;
    }
  };
  void runScan();
  importWatchTimer = window.setInterval(() => {
    void runScan();
  }, 2000);
}

/** @param {string} path */
async function handleImportFileSelected(path) {
  if (!path) return;
  const lower = path.toLowerCase();
  importState.error = "";
  importState.report = null;
  importState.dragActive = false;

  if (lower.endsWith(".1pux")) {
    importState.source = "1password";
    importState.tab = "1pux";
    importState.filePath = path;
    importState.preview = null;
    importState.loading = true;
    await draw();
    try {
      importState.preview = await api({ cmd: "preview_1pux", path });
    } catch (error) {
      importState.error = errorMessage(error);
      importState.preview = null;
    } finally {
      importState.loading = false;
      await draw();
    }
    return;
  }

  if (lower.endsWith(".cxf") || lower.endsWith(".json")) {
    importState.tab = "cxf";
    importState.filePath = path;
    importState.preview = null;
    importState.loading = true;
    await draw();
    try {
      importState.preview = await api({ cmd: "preview_cxf", path });
    } catch (error) {
      importState.error = errorMessage(error);
      importState.preview = null;
    } finally {
      importState.loading = false;
      await draw();
    }
    return;
  }

  if (lower.endsWith(".zip")) {
    importState.filePath = path;
    importState.preview = null;
    importState.loading = true;
    await draw();
    try {
      const cxfPreview = await api({ cmd: "preview_cxf", path });
      importState.tab = "cxf";
      importState.preview = cxfPreview;
    } catch {
      try {
        const csvPreview = await api({ cmd: "preview_csv", path });
        importState.tab = "csv";
        importState.preview = csvPreview;
      } catch (error) {
        importState.error = errorMessage(error);
        importState.preview = null;
      }
    } finally {
      importState.loading = false;
      await draw();
    }
    return;
  }

  if (lower.endsWith(".csv")) {
    importState.tab = "csv";
    importState.filePath = path;
    importState.preview = null;
    importState.loading = true;
    await draw();
    try {
      importState.preview = await api({ cmd: "preview_csv", path });
    } catch (error) {
      importState.error = errorMessage(error);
      importState.preview = null;
    } finally {
      importState.loading = false;
      await draw();
    }
    return;
  }

  importState.error =
    "Format non reconnu. Sélectionnez un fichier .csv, .1pux, .cxf, .json ou .zip.";
  await draw();
}

const IMPORT_SOURCE_CARDS = [
  { id: "chrome", label: "Chrome & Chromium", sub: "Chrome, Brave, Edge, Arc" },
  { id: "apple", label: "Safari & Apple", sub: "Apple Mots de passe (CSV / CXF)" },
  { id: "firefox", label: "Firefox", sub: "Export about:logins" },
  { id: "1password", label: "1Password", sub: ".1pux complet ou CSV" },
  { id: "managers", label: "Autres gestionnaires", sub: "Bitwarden, Proton, KeePass, Dashlane" },
  { id: "cxf", label: "Passkeys (CXF)", sub: "FIDO / Apple / 1Password" },
];

const CHROMIUM_VARIANTS = [
  { id: "chrome", label: "Google Chrome", url: "chrome://password-manager/settings" },
  { id: "brave", label: "Brave", url: "brave://password-manager/settings" },
  { id: "edge", label: "Edge", url: "edge://wallet/passwords" },
  { id: "arc", label: "Arc", url: "arc://settings/passwords" },
];

/**
 * @param {HTMLElement} inner
 * @param {any[]} vaults
 */
function drawImportView(inner, vaults) {
  const head = toolHeader(
    "Importer des mots de passe",
    "Import express depuis Chrome, Safari, Apple Mots de passe, Firefox ou un autre gestionnaire. Tout est chiffré en local.",
  );

  const defaultVaultId =
    importState.targetVaultId ||
    selectedVault ||
    vaults.find((v) => v.kind === "personal")?.id ||
    vaults[0]?.id ||
    "";
  importState.targetVaultId = defaultVaultId;

  /* Express source picker grid */
  const sourceGrid = el("div", "", "import-source-grid");
  for (const src of IMPORT_SOURCE_CARDS) {
    const btn = el(
      "button",
      "",
      `import-source-card${importState.source === src.id ? " active" : ""}`,
    );
    btn.type = "button";
    btn.append(el("strong", src.label), el("span", src.sub));
    btn.addEventListener("click", () => {
      importState.source = /** @type {any} */ (src.id);
      importState.error = "";
      importState.report = null;
      importState.preview = null;
      importState.filePath = "";
      importState.clipboardUrlHint = "";
      if (src.id === "1password") {
        importState.tab = "1pux";
      } else if (src.id === "cxf") {
        importState.tab = "cxf";
      } else {
        importState.tab = "csv";
      }
      draw().catch(() => {});
    });
    sourceGrid.append(btn);
  }

  const card = el("div", "", "section-card import-card");

  /* Live Downloads auto-detection banner (shown when waiting for an export file) */
  const detected = (importState.detectedFiles || []).filter(
    (c) => c?.path && !(importState.dismissedPaths || []).includes(c.path),
  );
  if (detected.length > 0 && !importState.preview && !importState.report && !importState.loading) {
    const topFile = detected[0];
    const banner = el("div", "", "import-detected-banner");
    const info = el("div", "", "import-detected-info");
    const badgeText = topFile.source_label || "Export détecté";
    const metaParts = [
      badgeText,
      `${topFile.total_items} élément(s)`,
      topFile.with_totp > 0 ? `${topFile.with_totp} code(s) 2FA` : "",
      topFile.passkeys_count > 0 ? `${topFile.passkeys_count} passkey(s)` : "",
    ]
      .filter(Boolean)
      .join(" · ");
    info.append(
      el("span", "Fichier détecté dans Téléchargements", "import-detected-kicker"),
      el("strong", topFile.name || fileBaseName(topFile.path)),
      el("span", metaParts, "sec-note"),
    );
    const acts = el("div", "", "import-detected-actions");
    const useBtn = el("button", "Importer ce fichier", "btn btn-primary btn-sm");
    useBtn.type = "button";
    useBtn.addEventListener("click", () => {
      handleImportFileSelected(topFile.path).catch(() => {});
    });
    const dismissBtn = el("button", "Ignorer", "btn btn-secondary btn-sm");
    dismissBtn.type = "button";
    dismissBtn.addEventListener("click", () => {
      importState.dismissedPaths = [...(importState.dismissedPaths || []), topFile.path];
      draw().catch(() => {});
    });
    acts.append(useBtn, dismissBtn);
    banner.append(info, acts);
    card.append(banner);
  }

  if (importState.tab === "1pux") {
    const guide = el("div", "", "import-guide");
    const guideHead = el("div", "", "import-guide-head");
    const guideText = el("div", "");
    guideText.append(
      el("strong", "Exporter depuis 1Password (.1pux)"),
      el(
        "p",
        "Menu Fichier > Exporter > choisissez votre compte > « 1Password Unencrypted Export (.1pux) ». Coffres, 2FA, tags, favoris, archives et pièces jointes chiffrées sont conservés.",
      ),
    );
    const open1pBtn = el("button", "Ouvrir 1Password", "btn btn-secondary btn-sm");
    open1pBtn.type = "button";
    open1pBtn.addEventListener("click", async () => {
      await api({ cmd: "open_browser_export", source: "1password" }).catch(() => {});
    });
    guideHead.append(guideText, open1pBtn);
    guide.append(guideHead);
    card.append(guide);

    if (importState.report) {
      const rep = importState.report;
      const done = el("div", "", "import-report");
      const titleRow = el("div", "", "import-report-head");
      titleRow.append(icon(ICONS.check, 18), el("strong", "Import terminé"));
      done.append(titleRow);

      const summary = [
        rep.imported > 0 ? `${rep.imported} nouveau(x) élément(s)` : "",
        rep.items_updated > 0 ? `${rep.items_updated} fiche(s) complétée(s)` : "",
        rep.items_skipped > 0 ? `${rep.items_skipped} doublon(s) ignoré(s)` : "",
        rep.attachments_imported > 0 ? `${rep.attachments_imported} pièce(s) jointe(s) chiffrée(s)` : "",
        rep.archived > 0 ? `${rep.archived} archivé(s)` : "",
        Array.isArray(rep.vaults_created) && rep.vaults_created.length
          ? `${rep.vaults_created.length} coffre(s) créé(s) : ${rep.vaults_created.join(", ")}`
          : "",
        rep.skipped_trashed > 0 ? `${rep.skipped_trashed} élément(s) de la corbeille 1Password ignoré(s)` : "",
      ]
        .filter(Boolean)
        .join(" · ");
      done.append(el("p", summary || "Aucune modification nécessaire (tout était déjà présent).", "sec-note"));

      if (rep.source_deleted) {
        done.append(el("p", "Le fichier .1pux non chiffré a bien été supprimé du disque.", "import-ok-note"));
      } else if (rep.delete_error) {
        done.append(
          el(
            "p",
            `Impossible de supprimer automatiquement le fichier .1pux (${rep.delete_error}). Pensez à le supprimer manuellement.`,
            "import-warn-note",
          ),
        );
      } else {
        done.append(
          el(
            "p",
            "Pensez à supprimer le fichier .1pux et à vider la Corbeille macOS : ce fichier contient vos données en clair.",
            "import-warn-note",
          ),
        );
      }

      if (Array.isArray(rep.attachments_skipped) && rep.attachments_skipped.length) {
        done.append(
          el(
            "p",
            `Pièces jointes non importées (${rep.attachments_skipped.length}) : ${rep.attachments_skipped.slice(0, 8).join(", ")}${rep.attachments_skipped.length > 8 ? "…" : ""}.`,
            "import-warn-note",
          ),
        );
      }

      const doneActions = el("div", "", "actions-row");
      const viewBtn = el("button", "Voir mes éléments", "btn btn-primary");
      viewBtn.type = "button";
      viewBtn.addEventListener("click", () => {
        importState = createInitialImportState();
        navSection = "all";
        activeView = "item";
        draw().catch(() => {});
      });
      const againBtn = el("button", "Importer un autre fichier", "btn btn-secondary");
      againBtn.type = "button";
      againBtn.addEventListener("click", () => {
        importState = createInitialImportState();
        draw().catch(() => {});
      });
      doneActions.append(viewBtn, againBtn);
      done.append(doneActions);
      card.append(done);
    } else if (!importState.filePath || (!importState.preview && !importState.loading)) {
      const dropzone = el(
        "button",
        "",
        `import-dropzone${importState.dragActive ? " drag-active" : ""}`,
      );
      dropzone.type = "button";
      dropzone.append(
        icon(ICONS.importIcon, 26),
        el("strong", "Choisir un fichier .1pux ou le déposer ici"),
        el("span", "Tout est lu et chiffré localement. Aucune donnée ne quitte ce Mac.", "sec-note"),
      );
      dropzone.addEventListener("click", async () => {
        try {
          const picked = await api({ cmd: "pick_import_file" });
          if (picked?.path) {
            await handleImportFileSelected(picked.path);
          }
        } catch (error) {
          importState.error = errorMessage(error);
          await draw();
        }
      });
      card.append(dropzone);
    } else if (importState.loading) {
      const loadingBox = el("div", "", "import-loading");
      loadingBox.append(el("p", `Analyse de ${fileBaseName(importState.filePath)}…`, "sec-note"));
      card.append(loadingBox);
    } else if (importState.preview) {
      const prev = importState.preview;
      const fileHead = el("div", "", "import-file-head");
      const fileMeta = el("div", "", "import-file-meta");
      const attCount = Number(prev.attachments_count || 0);
      fileMeta.append(
        el("strong", fileBaseName(importState.filePath)),
        el(
          "span",
          [
            prev.account_name ? `Compte 1Password : ${prev.account_name}` : "",
            `${prev.total_items} élément(s)`,
            attCount > 0 ? `${attCount} pièce(s) jointe(s)` : "",
          ]
            .filter(Boolean)
            .join(" · "),
          "sec-note",
        ),
      );
      const changeBtn = el("button", "Changer de fichier", "btn btn-secondary btn-sm");
      changeBtn.type = "button";
      changeBtn.disabled = importState.importing;
      changeBtn.addEventListener("click", async () => {
        try {
          const picked = await api({ cmd: "pick_import_file" });
          if (picked?.path) {
            await handleImportFileSelected(picked.path);
          }
        } catch (error) {
          importState.error = errorMessage(error);
          await draw();
        }
      });
      fileHead.append(fileMeta, changeBtn);
      card.append(fileHead);

      /* Vault breakdown */
      const vaultList = el("div", "", "import-vault-list");
      const existingLower = new Set(vaults.map((v) => String(v.name || "").trim().toLowerCase()));
      for (const v of prev.vaults || []) {
        const count = Number(v.active_count || 0) + Number(v.archived_count || 0);
        if (count === 0) continue;
        const row = el("div", "", "import-vault-row");
        const nameLower = String(v.name || "").trim().toLowerCase();
        const isPersonal =
          String(v.vault_type || "").toUpperCase() === "P" ||
          ["personal", "personnel", "private", "privé"].includes(nameLower);
        const badgeText = isPersonal
          ? "Fusionné dans Personnel"
          : existingLower.has(nameLower)
            ? "Coffre existant"
            : "Nouveau coffre";
        const left = el("div", "", "import-vault-left");
        left.append(
          el("span", v.name || "Sans nom", "import-vault-name"),
          el("span", badgeText, `import-vault-badge${isPersonal || existingLower.has(nameLower) ? "" : " is-new"}`),
        );
        const rightText =
          v.archived_count > 0
            ? `${v.active_count} actif(s) · ${v.archived_count} archivé(s)`
            : `${v.active_count} élément(s)`;
        row.append(left, el("span", rightText, "sec-note"));
        vaultList.append(row);
      }
      card.append(vaultList);

      if (prev.skipped_trashed > 0) {
        card.append(
          el(
            "p",
            `${prev.skipped_trashed} élément(s) dans la corbeille 1Password seront ignorés.`,
            "sec-note",
          ),
        );
      }

      if (Array.isArray(prev.attachments_skipped) && prev.attachments_skipped.length) {
        card.append(
          el(
            "p",
            `Remarque : ${prev.attachments_skipped.length} pièce(s) jointe(s) introuvable(s) dans l'archive ou dépassant 25 Mo (${prev.attachments_skipped.slice(0, 5).join(", ")}${prev.attachments_skipped.length > 5 ? "…" : ""}). Les champs texte et secrets de ces fiches seront bien importés.`,
            "import-warn-note",
          ),
        );
      }

      /* Destination mode */
      const modeBox = el("div", "", "import-mode-box");
      const modePreserve = document.createElement("label");
      modePreserve.className = "import-radio";
      const radioPreserve = document.createElement("input");
      radioPreserve.type = "radio";
      radioPreserve.name = "import-mode";
      radioPreserve.checked = importState.mode === "preserve";
      radioPreserve.disabled = importState.importing;
      radioPreserve.addEventListener("change", () => {
        importState.mode = "preserve";
        draw().catch(() => {});
      });
      modePreserve.append(
        radioPreserve,
        el(
          "span",
          "Conserver les coffres de 1Password (recommandé : ignore les doublons et complète les 2FA / mots de passe manquants)",
        ),
      );

      const modeSingle = document.createElement("label");
      modeSingle.className = "import-radio";
      const radioSingle = document.createElement("input");
      radioSingle.type = "radio";
      radioSingle.name = "import-mode";
      radioSingle.checked = importState.mode === "single";
      radioSingle.disabled = importState.importing;
      radioSingle.addEventListener("change", () => {
        importState.mode = "single";
        draw().catch(() => {});
      });
      modeSingle.append(radioSingle, el("span", "Tout fusionner dans un seul coffre (sans doublons) :"));

      const modeAttachOnly = document.createElement("label");
      modeAttachOnly.className = "import-radio";
      const radioAttachOnly = document.createElement("input");
      radioAttachOnly.type = "radio";
      radioAttachOnly.name = "import-mode";
      radioAttachOnly.checked = importState.mode === "attach_only";
      radioAttachOnly.disabled = importState.importing;
      radioAttachOnly.addEventListener("change", () => {
        importState.mode = "attach_only";
        draw().catch(() => {});
      });
      modeAttachOnly.append(
        radioAttachOnly,
        el(
          "span",
          "Compléter uniquement les fiches déjà importées (2FA, mots de passe, pièces jointes, sans créer de nouveaux éléments)",
        ),
      );

      modeBox.append(modePreserve, modeSingle, modeAttachOnly);

      if (importState.mode === "single") {
        const vaultSelect = document.createElement("select");
        vaultSelect.className = "input";
        vaultSelect.disabled = importState.importing;
        for (const v of vaults) {
          const opt = document.createElement("option");
          opt.value = v.id;
          opt.textContent = v.name;
          opt.selected = v.id === importState.targetVaultId;
          vaultSelect.append(opt);
        }
        vaultSelect.addEventListener("change", () => {
          importState.targetVaultId = vaultSelect.value;
        });
        modeBox.append(vaultSelect);
      }
      card.append(modeBox);

      /* Optional post-import deletion of unencrypted .1pux */
      const deleteLabel = document.createElement("label");
      deleteLabel.className = "import-radio import-delete-opt";
      const deleteCheck = document.createElement("input");
      deleteCheck.type = "checkbox";
      deleteCheck.checked = importState.deleteSource;
      deleteCheck.disabled = importState.importing;
      deleteCheck.addEventListener("change", () => {
        importState.deleteSource = deleteCheck.checked;
      });
      deleteLabel.append(
        deleteCheck,
        el(
          "span",
          "Supprimer le fichier .1pux du disque dès que l'import a réussi (fichier en clair)",
        ),
      );
      card.append(deleteLabel);

      const runBtn = el(
        "button",
        importState.importing
          ? "Chiffrement et fusion en cours…"
          : importState.mode === "attach_only"
            ? `Compléter depuis ${prev.total_items} élément(s)`
            : `Importer et fusionner (${prev.total_items} élément(s))`,
        "btn btn-primary",
      );
      runBtn.type = "button";
      runBtn.disabled = importState.importing || Number(prev.total_items || 0) === 0;
      runBtn.addEventListener("click", async () => {
        importState.error = "";
        importState.importing = true;
        await draw();
        try {
          const result = await api({
            cmd: "import_1pux",
            path: importState.filePath,
            mode: importState.mode,
            vault_id: importState.mode === "single" ? importState.targetVaultId : null,
            delete_source: importState.deleteSource,
          });
          importState.report = result;
          importState.preview = null;
          if (importState.mode === "attach_only") {
            showToast(
              `${result.items_updated || 0} fiche(s) complétée(s) · ${result.items_skipped || 0} déjà à jour.`,
            );
          } else {
            showToast(
              `${result.imported || 0} nouveau(x) · ${result.items_updated || 0} complétée(s) · ${result.items_skipped || 0} doublon(s) ignoré(s).`,
            );
          }
        } catch (error) {
          importState.error = errorMessage(error);
        } finally {
          importState.importing = false;
          await draw();
        }
      });

      const cancelBtn = el("button", "Annuler", "btn btn-secondary");
      cancelBtn.type = "button";
      cancelBtn.disabled = importState.importing;
      cancelBtn.addEventListener("click", () => {
        importState = createInitialImportState();
        draw().catch(() => {});
      });

      const row = el("div", "", "actions-row");
      row.append(runBtn, cancelBtn);
      card.append(row);
    }
  } else if (importState.tab === "cxf") {
    const guide = el("div", "", "import-guide");
    guide.append(
      el("strong", "Importer vos passkeys (1Password iOS 26+ ou fichier FIDO CXF) :"),
      el(
        "p",
        "1Password Desktop n'inclut pas les passkeys dans les fichiers .1pux. Pour transférer vos passkeys 1Password : sur votre iPhone (iOS 26+), ouvrez 1Password > Réglages > Avancé > Exporter > choisissez LocalVault. Vos passkeys et leurs dates de création sont fusionnées sur vos fiches existantes puis synchronisées automatiquement vers ce Mac. Vous pouvez aussi importer ici un fichier FIDO CXF (.cxf / .json).",
      ),
    );
    card.append(guide);

    if (importState.report) {
      const rep = importState.report;
      const done = el("div", "", "import-report");
      const titleRow = el("div", "", "import-report-head");
      titleRow.append(icon(ICONS.check, 18), el("strong", "Import des passkeys terminé"));
      done.append(titleRow);
      const summary = [
        rep.passkeys_imported > 0 ? `${rep.passkeys_imported} passkey(s) importée(s)` : "",
        rep.items_updated > 0 ? `${rep.items_updated} fiche(s) enrichie(s)` : "",
        rep.items_created > 0 ? `${rep.items_created} nouvelle(s) fiche(s)` : "",
        rep.passkeys_skipped > 0 ? `${rep.passkeys_skipped} déjà présente(s)` : "",
      ]
        .filter(Boolean)
        .join(" · ");
      done.append(el("p", summary || "Aucune nouvelle passkey à importer.", "sec-note"));
      const doneActions = el("div", "", "actions-row");
      const viewBtn = el("button", "Voir mes éléments", "btn btn-primary");
      viewBtn.type = "button";
      viewBtn.addEventListener("click", () => {
        importState = createInitialImportState();
        navSection = "all";
        activeView = "item";
        draw().catch(() => {});
      });
      doneActions.append(viewBtn);
      done.append(doneActions);
      card.append(done);
    } else if (!importState.filePath || (!importState.preview && !importState.loading)) {
      const dropzone = el(
        "button",
        "",
        `import-dropzone${importState.dragActive ? " drag-active" : ""}`,
      );
      dropzone.type = "button";
      dropzone.append(
        createPasskeyGlyphSvg(26),
        el("strong", "Choisir un fichier .cxf / .json ou le déposer ici"),
        el("span", "Les passkeys sont fusionnées sur vos fiches existantes (même domaine + identifiant).", "sec-note"),
      );
      dropzone.addEventListener("click", async () => {
        try {
          const picked = await api({ cmd: "pick_cxf_file" });
          if (picked?.path) {
            await handleImportFileSelected(picked.path);
          }
        } catch (error) {
          importState.error = errorMessage(error);
          await draw();
        }
      });
      card.append(dropzone);
    } else if (importState.loading) {
      const loadingBox = el("div", "", "import-loading");
      loadingBox.append(el("p", `Analyse de ${fileBaseName(importState.filePath)}…`, "sec-note"));
      card.append(loadingBox);
    } else if (importState.preview) {
      const prev = importState.preview;
      const fileHead = el("div", "", "import-file-head");
      const fileMeta = el("div", "", "import-file-meta");
      fileMeta.append(
        el("strong", fileBaseName(importState.filePath)),
        el(
          "span",
          [
            prev.exporter ? `Source : ${prev.exporter}` : "",
            `${prev.passkeys_count || 0} passkey(s)`,
            `${prev.total_items || 0} élément(s)`,
          ]
            .filter(Boolean)
            .join(" · "),
          "sec-note",
        ),
      );
      const changeBtn = el("button", "Changer de fichier", "btn btn-secondary btn-sm");
      changeBtn.type = "button";
      changeBtn.disabled = importState.importing;
      changeBtn.addEventListener("click", async () => {
        try {
          const picked = await api({ cmd: "pick_cxf_file" });
          if (picked?.path) await handleImportFileSelected(picked.path);
        } catch (error) {
          importState.error = errorMessage(error);
          await draw();
        }
      });
      fileHead.append(fileMeta, changeBtn);
      card.append(fileHead);

      const deleteLabel = document.createElement("label");
      deleteLabel.className = "import-radio import-delete-opt";
      const deleteCheck = document.createElement("input");
      deleteCheck.type = "checkbox";
      deleteCheck.checked = importState.deleteSource;
      deleteCheck.disabled = importState.importing;
      deleteCheck.addEventListener("change", () => {
        importState.deleteSource = deleteCheck.checked;
      });
      deleteLabel.append(
        deleteCheck,
        el("span", "Supprimer le fichier CXF du disque après l'import (contient des clés en clair)"),
      );
      card.append(deleteLabel);

      const runBtn = el(
        "button",
        importState.importing
          ? "Import et fusion en cours…"
          : `Importer ${prev.passkeys_count || prev.total_items} passkey(s) / élément(s)`,
        "btn btn-primary",
      );
      runBtn.type = "button";
      runBtn.disabled = importState.importing || Number(prev.total_items || 0) === 0;
      runBtn.addEventListener("click", async () => {
        importState.error = "";
        importState.importing = true;
        await draw();
        try {
          const result = await api({
            cmd: "import_cxf",
            path: importState.filePath,
            vault_id: null,
            delete_source: importState.deleteSource,
          });
          importState.report = result;
          importState.preview = null;
          showToast(`${result.passkeys_imported || 0} passkey(s) importée(s).`);
        } catch (error) {
          importState.error = errorMessage(error);
        } finally {
          importState.importing = false;
          await draw();
        }
      });
      const cancelBtn = el("button", "Annuler", "btn btn-secondary");
      cancelBtn.type = "button";
      cancelBtn.disabled = importState.importing;
      cancelBtn.addEventListener("click", () => {
        importState = createInitialImportState();
        importState.tab = "cxf";
        draw().catch(() => {});
      });
      const row = el("div", "", "actions-row");
      row.append(runBtn, cancelBtn);
      card.append(row);
    }
  } else {
    /* Express browser & universal CSV import (Chrome, Safari/Apple, Firefox, Bitwarden, Proton Pass, KeePass, Dashlane, LastPass…) */
    const guide = el("div", "", "import-guide");

    if (importState.source === "chrome") {
      const variantsRow = el("div", "", "import-variant-pills");
      for (const variant of CHROMIUM_VARIANTS) {
        const pill = el(
          "button",
          variant.label,
          `import-variant-pill${importState.browserVariant === variant.id ? " active" : ""}`,
        );
        pill.type = "button";
        pill.addEventListener("click", () => {
          importState.browserVariant = /** @type {any} */ (variant.id);
          importState.clipboardUrlHint = "";
          draw().catch(() => {});
        });
        variantsRow.append(pill);
      }
      const activeVar =
        CHROMIUM_VARIANTS.find((v) => v.id === importState.browserVariant) || CHROMIUM_VARIANTS[0];
      const guideHead = el("div", "", "import-guide-head");
      const guideText = el("div", "");
      guideText.append(
        el("strong", `Importer depuis ${activeVar.label} (2 étapes)`),
        el(
          "p",
          `1. Cliquez sur « Ouvrir ${activeVar.label} » puis collez l'adresse copiée (${activeVar.url}) dans la barre d'adresse (⌘L, ⌘V, Entrée). 2. Cliquez sur « Exporter les mots de passe » et enregistrez dans Téléchargements : LocalVault le détecte tout seul.`,
        ),
      );
      const launchBtn = el("button", `Ouvrir ${activeVar.label}`, "btn btn-primary btn-sm");
      launchBtn.type = "button";
      launchBtn.addEventListener("click", async () => {
        try {
          const res = await api({ cmd: "open_browser_export", source: activeVar.id });
          importState.clipboardUrlHint = res?.clipboard_url || activeVar.url;
          showToast(`Adresse copiée (${activeVar.url}) : collez-la avec ⌘L puis ⌘V.`);
          await draw();
        } catch (error) {
          importState.error = errorMessage(error);
          await draw();
        }
      });
      guideHead.append(guideText, launchBtn);
      guide.append(variantsRow, guideHead);
    } else if (importState.source === "apple") {
      const guideHead = el("div", "", "import-guide-head");
      const guideText = el("div", "");
      guideText.append(
        el("strong", "Importer depuis Safari et Apple Mots de passe (2 étapes)"),
        el(
          "p",
          "1. Ouvrez Apple Mots de passe > menu Fichier > « Exporter tous les mots de passe… » (CSV) ou « Exporter des données vers une autre app… » (ZIP / CXF avec passkeys). 2. Enregistrez dans Téléchargements : LocalVault le détecte automatiquement.",
        ),
      );
      const launchBtn = el("button", "Ouvrir Apple Mots de passe", "btn btn-primary btn-sm");
      launchBtn.type = "button";
      launchBtn.addEventListener("click", async () => {
        try {
          await api({ cmd: "open_browser_export", source: "apple" });
          showToast("Apple Mots de passe ouvert : menu Fichier > Exporter.");
        } catch (error) {
          importState.error = errorMessage(error);
          await draw();
        }
      });
      guideHead.append(guideText, launchBtn);
      guide.append(guideHead);
    } else if (importState.source === "firefox") {
      const guideHead = el("div", "", "import-guide-head");
      const guideText = el("div", "");
      guideText.append(
        el("strong", "Importer depuis Firefox (2 étapes)"),
        el(
          "p",
          "1. Cliquez sur « Ouvrir Firefox » puis collez about:logins dans la barre d'adresse (⌘L, ⌘V, Entrée). 2. Menu « … » en haut à droite > « Exporter les identifiants… » > enregistrez dans Téléchargements.",
        ),
      );
      const launchBtn = el("button", "Ouvrir Firefox", "btn btn-primary btn-sm");
      launchBtn.type = "button";
      launchBtn.addEventListener("click", async () => {
        try {
          const res = await api({ cmd: "open_browser_export", source: "firefox" });
          importState.clipboardUrlHint = res?.clipboard_url || "about:logins";
          showToast("about:logins copié : collez-le dans Firefox avec ⌘L puis ⌘V.");
          await draw();
        } catch (error) {
          importState.error = errorMessage(error);
          await draw();
        }
      });
      guideHead.append(guideText, launchBtn);
      guide.append(guideHead);
    } else {
      guide.append(
        el("strong", "Bitwarden, Proton Pass, KeePassXC, Dashlane, LastPass, NordPass…"),
        el(
          "p",
          "Exportez vos mots de passe au format CSV (ou archive ZIP) dans Téléchargements : LocalVault reconnaît automatiquement la source, récupère vos codes 2FA, dossiers et favoris, et dédoublonne à la volée.",
        ),
      );
    }

    if (importState.clipboardUrlHint) {
      const hintRow = el("div", "", "import-url-hint");
      hintRow.append(
        el("span", "Adresse copiée dans le presse-papiers :"),
        el("code", importState.clipboardUrlHint),
      );
      guide.append(hintRow);
    }

    card.append(guide);

    if (importState.report) {
      const rep = importState.report;
      const done = el("div", "", "import-report");
      const titleRow = el("div", "", "import-report-head");
      titleRow.append(
        icon(ICONS.check, 18),
        el("strong", `Import terminé${rep.source_label ? ` (${rep.source_label})` : ""}`),
      );
      done.append(titleRow);

      const summary = [
        rep.imported > 0 ? `${rep.imported} nouveau(x) élément(s)` : "",
        rep.items_updated > 0 ? `${rep.items_updated} fiche(s) complétée(s)` : "",
        rep.items_skipped > 0 ? `${rep.items_skipped} doublon(s) ignoré(s)` : "",
        rep.with_totp > 0 ? `${rep.with_totp} code(s) 2FA` : "",
      ]
        .filter(Boolean)
        .join(" · ");
      done.append(el("p", summary || "Tout était déjà à jour dans ce coffre.", "sec-note"));

      if (rep.source_deleted) {
        done.append(
          el("p", "Le fichier d'export en clair a été supprimé du disque.", "import-ok-note"),
        );
      } else if (rep.delete_error) {
        done.append(
          el(
            "p",
            `Impossible de supprimer automatiquement le fichier (${rep.delete_error}). Supprimez-le manuellement.`,
            "import-warn-note",
          ),
        );
      } else if (importState.filePath) {
        done.append(
          el(
            "p",
            "Pensez à supprimer votre fichier CSV de Téléchargements : il contient vos mots de passe en clair.",
            "import-warn-note",
          ),
        );
      }

      const doneActions = el("div", "", "actions-row");
      const viewBtn = el("button", "Voir mes éléments", "btn btn-primary");
      viewBtn.type = "button";
      viewBtn.addEventListener("click", () => {
        importState = createInitialImportState();
        navSection = "all";
        activeView = "item";
        draw().catch(() => {});
      });
      const againBtn = el("button", "Importer une autre source", "btn btn-secondary");
      againBtn.type = "button";
      againBtn.addEventListener("click", () => {
        const keepSource = importState.source;
        importState = createInitialImportState();
        importState.source = keepSource;
        draw().catch(() => {});
      });
      doneActions.append(viewBtn, againBtn);
      done.append(doneActions);
      card.append(done);
    } else if (importState.loading) {
      const loadingBox = el("div", "", "import-loading");
      loadingBox.append(el("p", `Analyse de ${fileBaseName(importState.filePath)}…`, "sec-note"));
      card.append(loadingBox);
    } else if (importState.preview) {
      const prev = importState.preview;
      const fileHead = el("div", "", "import-file-head");
      const fileMeta = el("div", "", "import-file-meta");
      const metaBits = [
        prev.source_label ? `Source : ${prev.source_label}` : "",
        `${prev.total_items || 0} élément(s)`,
        prev.with_totp > 0 ? `${prev.with_totp} code(s) 2FA` : "",
        prev.favorites_count > 0 ? `${prev.favorites_count} favori(s)` : "",
      ]
        .filter(Boolean)
        .join(" · ");
      fileMeta.append(
        el("strong", fileBaseName(importState.filePath)),
        el("span", metaBits, "sec-note"),
      );
      const changeBtn = el("button", "Changer de fichier", "btn btn-secondary btn-sm");
      changeBtn.type = "button";
      changeBtn.disabled = importState.importing;
      changeBtn.addEventListener("click", async () => {
        try {
          const picked = await api({ cmd: "pick_import_file" });
          if (picked?.path) await handleImportFileSelected(picked.path);
        } catch (error) {
          importState.error = errorMessage(error);
          await draw();
        }
      });
      fileHead.append(fileMeta, changeBtn);
      card.append(fileHead);

      if (Array.isArray(prev.sample_titles) && prev.sample_titles.length > 0) {
        const sampleRow = el("div", "", "import-sample-row");
        sampleRow.append(el("span", "Aperçu :", "sec-note"));
        for (const title of prev.sample_titles) {
          sampleRow.append(el("span", title, "import-sample-chip"));
        }
        if (Number(prev.total_items || 0) > prev.sample_titles.length) {
          sampleRow.append(
            el(
              "span",
              `+${Number(prev.total_items) - prev.sample_titles.length} autres`,
              "sec-note",
            ),
          );
        }
        card.append(sampleRow);
      }

      const vaultLabel = el("label", "Coffre de destination", "field-label");
      const vaultSelect = document.createElement("select");
      vaultSelect.className = "input";
      vaultSelect.disabled = importState.importing;
      for (const v of vaults) {
        const opt = document.createElement("option");
        opt.value = v.id;
        opt.textContent = v.name;
        opt.selected = v.id === importState.targetVaultId;
        vaultSelect.append(opt);
      }
      vaultSelect.addEventListener("change", () => {
        importState.targetVaultId = vaultSelect.value;
      });
      card.append(vaultLabel, vaultSelect);

      const deleteLabel = document.createElement("label");
      deleteLabel.className = "import-radio import-delete-opt";
      const deleteCheck = document.createElement("input");
      deleteCheck.type = "checkbox";
      deleteCheck.checked = importState.deleteSource;
      deleteCheck.disabled = importState.importing;
      deleteCheck.addEventListener("change", () => {
        importState.deleteSource = deleteCheck.checked;
      });
      deleteLabel.append(
        deleteCheck,
        el(
          "span",
          "Supprimer automatiquement le fichier en clair après l'import (recommandé)",
        ),
      );
      card.append(deleteLabel);

      const runBtn = el(
        "button",
        importState.importing
          ? "Import et chiffrement en cours…"
          : `Importer ${prev.total_items || 0} élément(s)`,
        "btn btn-primary",
      );
      runBtn.type = "button";
      runBtn.disabled = importState.importing || Number(prev.total_items || 0) === 0;
      runBtn.addEventListener("click", async () => {
        const target = vaultSelect.value || importState.targetVaultId;
        if (!target || !importState.filePath) return;
        importState.error = "";
        importState.importing = true;
        await draw();
        try {
          const result = await api({
            cmd: "import_csv_file",
            vault_id: target,
            path: importState.filePath,
            delete_source: importState.deleteSource,
          });
          importState.report = result;
          importState.preview = null;
          showToast(
            `${result.imported || 0} importé(s)${result.items_updated ? ` · ${result.items_updated} complété(s)` : ""}.`,
          );
        } catch (error) {
          importState.error = errorMessage(error);
        } finally {
          importState.importing = false;
          await draw();
        }
      });
      const cancelBtn = el("button", "Annuler", "btn btn-secondary");
      cancelBtn.type = "button";
      cancelBtn.disabled = importState.importing;
      cancelBtn.addEventListener("click", () => {
        importState.filePath = "";
        importState.preview = null;
        importState.error = "";
        draw().catch(() => {});
      });
      const row = el("div", "", "actions-row");
      row.append(runBtn, cancelBtn);
      card.append(row);
    } else {
      const dropzone = el(
        "button",
        "",
        `import-dropzone${importState.dragActive ? " drag-active" : ""}`,
      );
      dropzone.type = "button";
      dropzone.append(
        icon(ICONS.importIcon, 26),
        el("strong", "Déposer votre fichier d'export ici ou cliquer pour choisir"),
        el(
          "span",
          "Formats acceptés : .csv, .1pux, .cxf, .json, .zip · Surveillance automatique de Téléchargements active.",
          "sec-note",
        ),
      );
      dropzone.addEventListener("click", async () => {
        try {
          const picked = await api({ cmd: "pick_import_file" });
          if (picked?.path) {
            await handleImportFileSelected(picked.path);
          }
        } catch (error) {
          importState.error = errorMessage(error);
          await draw();
        }
      });
      card.append(dropzone);

      const watchNote = el("div", "", "import-watch-status");
      watchNote.append(
        el("span", "", "import-watch-dot"),
        el(
          "span",
          "Détection automatique active dans Téléchargements : dès que le navigateur enregistre le fichier, il apparaît ici.",
        ),
      );
      card.append(watchNote);

      const togglePasteBtn = el(
        "button",
        importState.showPasteCsv
          ? "Masquer le collage manuel CSV"
          : "Ou coller un texte CSV manuellement…",
        "btn btn-secondary btn-sm import-paste-toggle",
      );
      togglePasteBtn.type = "button";
      togglePasteBtn.addEventListener("click", () => {
        importState.showPasteCsv = !importState.showPasteCsv;
        draw().catch(() => {});
      });
      card.append(togglePasteBtn);

      if (importState.showPasteCsv) {
        const vaultLabel = el("label", "Coffre de destination", "field-label");
        const vaultSelect = document.createElement("select");
        vaultSelect.className = "input";
        for (const v of vaults) {
          const opt = document.createElement("option");
          opt.value = v.id;
          opt.textContent = v.name;
          opt.selected = v.id === importState.targetVaultId;
          vaultSelect.append(opt);
        }
        vaultSelect.addEventListener("change", () => {
          importState.targetVaultId = vaultSelect.value;
        });

        const csv = document.createElement("textarea");
        csv.className = "input input-mono";
        csv.placeholder = "Collez ici le contenu CSV (Chrome, Firefox, Safari, Bitwarden, 1Password…)";
        csv.value = importState.csvText;
        csv.disabled = importState.importing;
        csv.addEventListener("input", () => {
          importState.csvText = csv.value;
        });

        const runBtn = el(
          "button",
          importState.importing ? "Import en cours…" : "Importer ce texte CSV",
          "btn btn-primary",
        );
        runBtn.type = "button";
        runBtn.disabled = importState.importing;
        runBtn.addEventListener("click", async () => {
          const target = vaultSelect.value || importState.targetVaultId;
          if (!target || !csv.value.trim()) return;
          importState.error = "";
          importState.importing = true;
          await draw();
          try {
            const result = await api({
              cmd: "import_csv",
              vault_id: target,
              csv: csv.value,
            });
            importState.report = result;
            importState.csvText = "";
            importState.showPasteCsv = false;
            showToast(
              `${result.imported || 0} importé(s)${result.items_updated ? ` · ${result.items_updated} complété(s)` : ""}.`,
            );
          } catch (error) {
            importState.error = errorMessage(error);
          } finally {
            importState.importing = false;
            await draw();
          }
        });
        const row = el("div", "", "actions-row");
        row.append(runBtn);
        card.append(vaultLabel, vaultSelect, csv, row);
      }
    }
  }

  if (importState.error) {
    card.append(el("p", importState.error, "gate-error"));
  }

  inner.append(head, sourceGrid, card);
}

/**
 * @param {any} status
 * @param {any[]} vaults
 */
function drawSettingsModal(status, vaults = cachedVaults) {
  const settings = status.settings || currentSettings || {};
  // A page over the whole window, not a dialog: the app stays as it was underneath, so leaving
  // the settings brings back the same vault and item.
  const page = el("div", "", "settings-page");
  const closeSettings = () => {
    settingsOpen = false;
    draw().catch(() => {});
  };

  const modal = el("div", "", "settings-modal");
  const side = el("nav", "", "settings-sidebar");
  const sideTitle = el("div", "", "settings-sidebar-title");
  const backBtn = el("button", "", "settings-back");
  backBtn.type = "button";
  backBtn.setAttribute("aria-label", "Retour à LocalVault");
  backBtn.append(el("span", "‹", "settings-back-chevron"), el("span", "Retour"));
  backBtn.addEventListener("click", closeSettings);
  sideTitle.append(backBtn, el("span", "Réglages", "settings-sidebar-heading"));
  const sideScroll = el("div", "", "settings-sidebar-scroll");
  side.append(sideTitle, sideScroll);

  /** @type {Array<{id: typeof settingsTab, label: string, ic: string, color: string, sepBefore?: boolean}>} */
  const allTabs = [
    { id: "account", label: "Mon compte", ic: ICONS.user, color: "c-indigo" },
    { id: "people", label: "Organisation", ic: ICONS.users, color: "c-purple" },
    { id: "general", label: "Général", ic: ICONS.gear, color: "c-blue" },
    { id: "pairing", label: "Appareillage", ic: ICONS.qr, color: "c-teal" },
    { id: "backup", label: "Sauvegarde", ic: ICONS.shield, color: "c-green" },
    { id: "appearance", label: "Apparence", ic: ICONS.palette, color: "c-pink" },
    { id: "security", label: "Sécurité", ic: ICONS.lock, color: "c-amber" },
    { id: "privacy", label: "Confidentialité", ic: ICONS.privacy, color: "c-green" },
    { id: "browser", label: "Navigateur", ic: ICONS.globe, color: "c-gray" },
    { id: "autofill", label: "Remplissage automatique", ic: ICONS.autofill, color: "c-orange" },
    { id: "shortcuts", label: "Raccourcis clavier", ic: ICONS.keyboard, color: "c-slate" },
    { id: "developer", label: "Développeur", ic: ICONS.code, color: "c-mint" },
    { id: "labs", label: "Ateliers", ic: ICONS.flask, color: "c-purple", sepBefore: true },
    { id: "advanced", label: "Avancé", ic: ICONS.sliders, color: "c-teal" },
    { id: "about", label: "À propos", ic: ICONS.info, color: "c-indigo" },
  ];
  const tabs = allTabs.filter(
    (tab) => !(isAppStoreEdition() && (tab.id === "browser" || tab.id === "developer")),
  );

  /** @type {Map<typeof settingsTab, HTMLButtonElement>} */
  const tabButtons = new Map();
  for (const tab of tabs) {
    if (tab.sepBefore) {
      sideScroll.append(el("div", "", "settings-sep"));
    }
    const btn = el("button", "", `settings-tab${settingsTab === tab.id ? " active" : ""}`);
    btn.type = "button";
    const ic = el("span", "", `settings-icon ${tab.color}`);
    ic.append(icon(tab.ic, 14));
    btn.append(ic, el("span", tab.label));
    tabButtons.set(tab.id, btn);
    sideScroll.append(btn);
  }

  const body = el("div", "", "settings-body");
  const currentTabInfo = tabs.find((t) => t.id === settingsTab) || tabs[0];
  const header = el("div", "", "settings-header");
  const headerTitle = el("h2", currentTabInfo.label);
  header.append(headerTitle);
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer les réglages");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", closeSettings);
  header.append(closeBtn);

  const pane = el("div", "", "settings-pane");
  renderSettingsPane(pane, status, settings, vaults);

  for (const tab of tabs) {
    const btn = tabButtons.get(tab.id);
    if (!btn) continue;
    btn.addEventListener("click", () => {
      if (settingsTab === tab.id) return;
      settingsTab = tab.id;
      for (const [id, tabBtn] of tabButtons) {
        tabBtn.classList.toggle("active", id === settingsTab);
      }
      headerTitle.textContent = tab.label;
      pane.replaceChildren();
      renderSettingsPane(pane, status, currentSettings || status.settings || {}, vaults);
      pane.scrollTop = 0;
    });
  }

  body.append(header, pane);
  modal.append(side, body);
  page.append(modal);
  app?.append(page);
}

/**
 * @param {string} labelText
 * @param {string} descText
 * @param {boolean} checked
 * @param {(next: boolean) => Promise<void> | void} onChange
 */
function makeSettingCheckBlock(labelText, descText, checked, onChange) {
  const wrap = el("div", "", "mac-check-block");
  const label = document.createElement("label");
  label.className = "sec-check mac-check-label";
  const input = document.createElement("input");
  input.type = "checkbox";
  input.checked = checked;
  input.addEventListener("change", () => {
    Promise.resolve(onChange(input.checked)).catch((err) => {
      input.checked = !input.checked;
      showToast(errorMessage(err));
    });
  });
  label.append(input, el("span", labelText));
  wrap.append(label);
  if (descText) {
    wrap.append(el("p", descText, "mac-check-desc"));
  }
  return { wrap, input };
}

/**
 * @param {HTMLElement} pane
 * @param {any} status
 * @param {any} settings
 * @param {any[]} vaults
 */
function renderSettingsPane(pane, status, settings, vaults = cachedVaults) {
  if (settingsTab === "people") {
    drawPeopleSettings(pane, status, vaults).catch((err) => showToast(errorMessage(err)));
    return;
  }
  if (settingsTab === "account") {
    const stack = el("div", "", "account-settings-stack");
    const accountsList = Array.isArray(status.accounts) ? status.accounts : [];
    const unlockedAccounts = accountsList.filter((/** @type {any} */ a) => Boolean(a.unlocked));
    const activeId = String(settings.active_account_id || "");
    const selectedAcc =
      (activeId ? unlockedAccounts.find((/** @type {any} */ a) => a.id === activeId) : null) ||
      unlockedAccounts[0] ||
      accountsList[0] || {
        id: "primary",
        name: settings.profile_name || "Compte personnel",
        email: settings.profile_email || "",
        color: settings.profile_color || "blue",
        unlocked: true,
        has_recovery_code: Boolean(status.has_recovery_code),
        has_totp_guard: false,
      };
    const hasTotpGuard = Boolean(selectedAcc.has_totp_guard);

    // 0. En-tête du compte actif uniquement (aucun mélange avec les autres comptes)
    const accountBanner = el("div", "", "account-context-banner");
    const bannerInfo = el("div", "", "account-context-info");
    bannerInfo.append(accountAvatarNode(selectedAcc, "md"));
    const bannerText = el("div", "", "account-context-text");
    const bannerTitleRow = el("div", "", "account-context-title-row");
    bannerTitleRow.append(el("strong", selectedAcc.name || "Compte personnel"));
    bannerText.append(
      bannerTitleRow,
      el(
        "span",
        selectedAcc.email || "Aucune adresse e-mail renseignée",
        "account-context-sub",
      ),
    );
    bannerInfo.append(bannerText);
    accountBanner.append(bannerInfo);
    stack.append(accountBanner);

    // 1. Profil & Adresse e-mail du compte sélectionné
    const profileCard = el("form", "", "setting-group account-section-card");
    const profileHead = el("div", "", "account-card-head");
    const avatarHolder = el("div", "");
    let selectedColor = selectedAcc.color || "blue";

    const nameInput = document.createElement("input");
    nameInput.className = "input";
    nameInput.value = selectedAcc.name || "Compte personnel";
    nameInput.placeholder = "Ex. Compte personnel, Mon entreprise…";

    const emailInput = document.createElement("input");
    emailInput.className = "input";
    emailInput.type = "email";
    emailInput.value = selectedAcc.email || "";
    emailInput.placeholder = "prenom@exemple.fr";

    function refreshAvatar() {
      avatarHolder.replaceChildren(
        profileAvatarNode(
          { profile_name: nameInput.value.trim() || "Compte personnel", profile_color: selectedColor },
          "lg",
        ),
      );
    }
    refreshAvatar();
    nameInput.addEventListener("input", refreshAvatar);

    const headText = el("div", "", "account-card-title-col");
    headText.append(
      el("h3", "Profil & adresse e-mail"),
      el(
        "p",
        "Informations stockées localement pour ce compte, affichées dans le sélecteur et sur son Kit d'urgence PDF.",
        "sec-note",
      ),
    );
    profileHead.append(avatarHolder, headText);

    const gridFields = el("div", "", "account-two-col");
    const nameField = el("label", "", "field-group");
    nameField.append(el("span", "Nom du compte", "field-label"), nameInput);
    const emailField = el("label", "", "field-group");
    emailField.append(el("span", "Adresse e-mail", "field-label"), emailInput);
    gridFields.append(nameField, emailField);

    const emailStatusHint = el(
      "p",
      "Aucun e-mail de vérification n'est envoyé : LocalVault fonctionne 100 % hors ligne.",
      "field-hint",
    );

    const swatches = el("div", "", "color-swatches");
    const colors = [
      ["blue", "Bleu"],
      ["indigo", "Indigo"],
      ["emerald", "Vert"],
      ["amber", "Ambre"],
      ["rose", "Rose"],
      ["slate", "Ardoise"],
    ];
    for (const [key, label] of colors) {
      const sw = el("button", "", `color-swatch pav-${key}${selectedColor === key ? " active" : ""}`);
      sw.type = "button";
      sw.title = label;
      sw.setAttribute("aria-label", label);
      sw.addEventListener("click", () => {
        selectedColor = key;
        for (const child of Array.from(swatches.children)) child.classList.remove("active");
        sw.classList.add("active");
        refreshAvatar();
      });
      swatches.append(sw);
    }

    const profileActions = el("div", "", "actions-row");
    const saveProfileBtn = el("button", "Enregistrer le compte", "btn btn-primary btn-sm");
    saveProfileBtn.type = "submit";
    profileActions.append(saveProfileBtn);

    profileCard.addEventListener("submit", async (event) => {
      event.preventDefault();
      const cleanName = nameInput.value.trim();
      if (!cleanName) {
        emailStatusHint.textContent = "Le nom du compte ne peut pas être vide.";
        emailStatusHint.className = "field-hint is-error";
        nameInput.focus();
        return;
      }
      const cleanEmail = emailInput.value.trim();
      if (cleanEmail && !isValidLocalEmail(cleanEmail)) {
        emailStatusHint.textContent = "Format d'adresse e-mail invalide (ex. nom@domaine.fr).";
        emailStatusHint.className = "field-hint is-error";
        emailInput.focus();
        return;
      }
      saveProfileBtn.disabled = true;
      try {
        await api({
          cmd: "update_account",
          account_id: selectedAcc.id,
          name: cleanName,
          email: cleanEmail,
          color: selectedColor,
        });
        emailStatusHint.textContent = "Compte enregistré localement.";
        emailStatusHint.className = "field-hint is-ok";
        showToast(`Compte « ${cleanName} » mis à jour.`);
        await draw();
      } catch (err) {
        showToast(errorMessage(err));
      } finally {
        saveProfileBtn.disabled = false;
      }
    });

    profileCard.append(profileHead, gridFields, emailStatusHint, swatches, profileActions);

    // 2. Account two-factor code (TOTP): mandatory, can move to another app, never turned off
    const totpCard = el("div", "", "setting-group account-section-card");
    const totpHeadRow = el("div", "", "account-card-head-between");
    totpHeadRow.append(
      el("h3", "Double authentification du compte (2FA)"),
      el(
        "span",
        hasTotpGuard ? "Active ✓" : "Non activée",
        `account-status-badge${hasTotpGuard ? " is-ok" : " is-off"}`,
      ),
    );
    totpCard.append(
      totpHeadRow,
      el(
        "p",
        "Obligatoire. Un code à 6 chiffres (Google Authenticator, Apple Mots de passe, Authy…) en plus du mot de passe, à la première ouverture du compte sur un nouvel appareil, pour ajouter un appareil, gérer les coffres partagés, changer le mot de passe ou le Kit d'urgence. La double authentification peut changer d'application, elle ne se désactive pas.",
        "sec-note",
      ),
    );

    const totpBody = el("div", "", "totp-guard-body");
    const startTotpBtn = el(
      "button",
      hasTotpGuard ? "Changer d'application 2FA" : "Activer la 2FA (Google Authenticator)",
      hasTotpGuard ? "btn btn-secondary btn-sm" : "btn btn-primary btn-sm",
    );
    startTotpBtn.type = "button";
    const setupHost = el("div", "", "totp-setup-panel");
    setupHost.hidden = true;
    startTotpBtn.addEventListener("click", async () => {
      startTotpBtn.disabled = true;
      try {
        const form = await buildAccountTotpForm({
          account: selectedAcc,
          replacing: hasTotpGuard,
          onCancel: () => {
            setupHost.hidden = true;
            setupHost.replaceChildren();
            startTotpBtn.hidden = false;
            startTotpBtn.disabled = false;
          },
          onDone: async () => {
            showToast(
              hasTotpGuard
                ? `La 2FA de « ${selectedAcc.name} » utilise maintenant la nouvelle application.`
                : `Double authentification activée pour « ${selectedAcc.name} ».`,
            );
            await draw();
          },
        });
        setupHost.replaceChildren(form);
        setupHost.hidden = false;
        startTotpBtn.hidden = true;
      } catch (err) {
        showToast(errorMessage(err));
        startTotpBtn.disabled = false;
      }
    });
    const totpActs = el("div", "", "actions-row");
    totpActs.append(startTotpBtn);
    totpBody.append(totpActs, setupHost);
    totpCard.append(totpBody);

    // 3. Changer le mot de passe du compte sélectionné
    const bioUiAccount = getBiometricUi(status);
    const pwCard = el("form", "", "setting-group account-section-card");
    pwCard.append(
      el("h3", `Mot de passe · ${selectedAcc.name || "Compte"}`),
      el(
        "p",
        `Modifie immédiatement la clé de déverrouillage de ce compte (et met à jour ${bioUiAccount.shortLabel} si activé). Son Kit d'urgence reste valide.${hasTotpGuard ? " Un code 2FA (Google Authenticator) est requis." : ""}`,
        "sec-note",
      ),
    );

    const curPass = createPasswordInputWithEye({
      placeholder: "Mot de passe actuel",
      autocomplete: "current-password",
      ariaLabel: "Mot de passe actuel",
    });
    const newPass = createPasswordInputWithEye({
      placeholder: "Nouveau mot de passe solide (12+ caractères)",
      autocomplete: "new-password",
      ariaLabel: "Nouveau mot de passe",
    });
    const confirmNewPass = createPasswordInputWithEye({
      placeholder: "Confirmer le nouveau mot de passe",
      autocomplete: "new-password",
      ariaLabel: "Confirmer le nouveau mot de passe",
    });
    const pwTotpInput = document.createElement("input");
    pwTotpInput.className = "input input-mono totp-code-input";
    pwTotpInput.type = "text";
    pwTotpInput.inputMode = "numeric";
    pwTotpInput.autocomplete = "one-time-code";
    pwTotpInput.maxLength = 7;
    pwTotpInput.placeholder = "Code 2FA à 6 chiffres (Google Authenticator)";

    const pwMeter = createMasterPasswordStrengthBlock({ showMatch: true });
    const pwErrorBox = el("p", "", "gate-error");
    pwErrorBox.hidden = true;

    const savePwBtn = el("button", "Mettre à jour le mot de passe", "btn btn-primary btn-sm");
    savePwBtn.type = "submit";
    savePwBtn.disabled = true;

    function updatePwFormState() {
      const confirmVal = confirmNewPass.input.value;
      pwMeter.update(newPass.input.value, confirmVal);
      const curOk = curPass.input.value.length > 0;
      const newSolid = isSolidMasterPassword(newPass.input.value);
      const matches = newPass.input.value.length > 0 && newPass.input.value === confirmVal;
      const totpOk = !hasTotpGuard || pwTotpInput.value.replace(/\D/g, "").length === 6;
      savePwBtn.disabled = !curOk || !newSolid || !matches || !totpOk;
    }
    curPass.input.addEventListener("input", updatePwFormState);
    newPass.input.addEventListener("input", updatePwFormState);
    confirmNewPass.input.addEventListener("input", updatePwFormState);
    pwTotpInput.addEventListener("input", updatePwFormState);

    const curField = el("div", "", "field-group");
    curField.append(el("span", "Mot de passe actuel", "field-label"), curPass.box);
    const newField = el("div", "", "field-group");
    newField.append(el("span", "Nouveau mot de passe", "field-label"), newPass.box, pwMeter.wrap);
    const confField = el("div", "", "field-group");
    confField.append(el("span", "Confirmer le nouveau mot de passe", "field-label"), confirmNewPass.box);
    const pwTotpField = el("div", "", "field-group");
    pwTotpField.append(el("span", "Code 2FA (Google Authenticator)", "field-label"), pwTotpInput);

    pwCard.addEventListener("submit", async (event) => {
      event.preventDefault();
      pwErrorBox.hidden = true;
      if (!isSolidMasterPassword(newPass.input.value)) {
        pwErrorBox.textContent = "Choisissez un nouveau mot de passe solide (12+ caractères, niveau Bon ou Fort).";
        pwErrorBox.hidden = false;
        return;
      }
      if (newPass.input.value !== confirmNewPass.input.value) {
        pwErrorBox.textContent = "Les deux nouveaux mots de passe doivent être identiques.";
        pwErrorBox.hidden = false;
        return;
      }
      const totpDigits = pwTotpInput.value.replace(/\D/g, "");
      if (hasTotpGuard && totpDigits.length !== 6) {
        pwErrorBox.textContent = "Saisissez le code 2FA à 6 chiffres de votre application d'authentification.";
        pwErrorBox.hidden = false;
        pwTotpInput.focus();
        return;
      }
      savePwBtn.disabled = true;
      savePwBtn.textContent = "Mise à jour…";
      try {
        await api({
          cmd: "change_master_password",
          account_id: selectedAcc.id,
          current_password: curPass.input.value,
          new_password: newPass.input.value,
          totp_code: hasTotpGuard ? totpDigits : null,
        });
        curPass.input.value = "";
        newPass.input.value = "";
        confirmNewPass.input.value = "";
        pwTotpInput.value = "";
        updatePwFormState();
        showToast(`Mot de passe mis à jour pour « ${selectedAcc.name} ».`);
      } catch (err) {
        pwErrorBox.textContent = errorMessage(err);
        pwErrorBox.hidden = false;
      } finally {
        savePwBtn.textContent = "Mettre à jour le mot de passe";
        updatePwFormState();
      }
    });

    const pwActions = el("div", "", "actions-row");
    pwActions.append(savePwBtn);
    pwCard.append(curField, newField, confField);
    if (hasTotpGuard) {
      pwCard.append(pwTotpField);
    }
    pwCard.append(pwErrorBox, pwActions);

    // 4. Kit d'urgence PDF (clé de récupération 160 bits) protégé par mot de passe (+ 2FA si active)
    const kitCard = el("div", "", "setting-group account-section-card");
    const hasRec = Boolean(selectedAcc.has_recovery_code);
    const kitStatusText = hasRec
      ? "Clé de récupération 160 bits active pour ce compte. Le document PDF contient son code secret, un QR code et la procédure en cas de vol ou d'oubli."
      : "Aucune clé de récupération active pour ce compte. Générez son Kit d'urgence PDF pour le protéger contre la perte du mot de passe ou du téléphone 2FA.";
    kitCard.append(
      el("h3", `Kit d'urgence PDF · ${selectedAcc.name || "Compte"}`),
      el("p", kitStatusText, "sec-note"),
    );

    /** @type {"generate" | "revoke" | null} */
    let pendingKitAction = null;
    const kitConfirmForm = el("form", "", "totp-setup-panel");
    kitConfirmForm.hidden = true;
    const kitConfirmTitle = el("p", "", "sec-note");
    const kitPass = createPasswordInputWithEye({
      placeholder: "Mot de passe actuel",
      autocomplete: "current-password",
      ariaLabel: "Mot de passe actuel",
    });
    const kitTotp = document.createElement("input");
    kitTotp.className = "input input-mono totp-code-input";
    kitTotp.type = "text";
    kitTotp.inputMode = "numeric";
    kitTotp.autocomplete = "one-time-code";
    kitTotp.maxLength = 7;
    kitTotp.placeholder = "Code 2FA à 6 chiffres";
    const kitErr = el("p", "", "gate-error");
    kitErr.hidden = true;

    const kitConfirmGrid = el("div", "", hasTotpGuard ? "account-two-col" : "field-group");
    if (hasTotpGuard) {
      const kPw = el("div", "", "field-group");
      kPw.append(el("span", "Mot de passe actuel", "field-label"), kitPass.box);
      const kCode = el("div", "", "field-group");
      kCode.append(el("span", "Code 2FA (Google Authenticator)", "field-label"), kitTotp);
      kitConfirmGrid.append(kPw, kCode);
    } else {
      kitConfirmGrid.append(el("span", "Mot de passe actuel", "field-label"), kitPass.box);
    }

    const kitConfirmActs = el("div", "", "actions-row");
    const kitSubmitBtn = el("button", "Confirmer", "btn btn-primary btn-sm");
    kitSubmitBtn.type = "submit";
    const kitCancelBtn = el("button", "Annuler", "btn btn-ghost btn-sm");
    kitCancelBtn.type = "button";
    kitCancelBtn.addEventListener("click", () => {
      pendingKitAction = null;
      kitConfirmForm.hidden = true;
      kitPass.input.value = "";
      kitTotp.value = "";
      kitErr.hidden = true;
    });
    kitConfirmActs.append(kitSubmitBtn, kitCancelBtn);
    kitConfirmForm.append(kitConfirmTitle, kitConfirmGrid, kitErr, kitConfirmActs);

    kitConfirmForm.addEventListener("submit", async (event) => {
      event.preventDefault();
      if (!pendingKitAction) return;
      kitErr.hidden = true;
      const totpDigits = kitTotp.value.replace(/\D/g, "");
      if (!kitPass.input.value) {
        kitErr.textContent = "Saisissez votre mot de passe actuel.";
        kitErr.hidden = false;
        kitPass.input.focus();
        return;
      }
      if (hasTotpGuard && totpDigits.length !== 6) {
        kitErr.textContent = "Saisissez le code 2FA à 6 chiffres.";
        kitErr.hidden = false;
        kitTotp.focus();
        return;
      }
      kitSubmitBtn.disabled = true;
      try {
        if (pendingKitAction === "generate") {
          const rec = await api({
            cmd: "create_recovery_code",
            account_id: selectedAcc.id,
            current_password: kitPass.input.value,
            totp_code: hasTotpGuard ? totpDigits : null,
          });
          const exported = await api({
            cmd: "export_emergency_kit",
            account_id: selectedAcc.id,
            recovery_code: rec.code,
          });
          if (!exported?.cancelled && exported?.path) {
            showToast(`Kit d'urgence PDF enregistré : ${exported.path}`);
          }
        } else {
          await api({
            cmd: "revoke_recovery_code",
            account_id: selectedAcc.id,
            current_password: kitPass.input.value,
            totp_code: hasTotpGuard ? totpDigits : null,
          });
          showToast("Clé de récupération révoquée.");
        }
        pendingKitAction = null;
        kitPass.input.value = "";
        kitTotp.value = "";
        await draw();
      } catch (err) {
        const msg = errorMessage(err);
        if (!msg.includes("annul")) {
          kitErr.textContent = msg;
          kitErr.hidden = false;
        }
        kitSubmitBtn.disabled = false;
      }
    });

    const kitActions = el("div", "", "actions-row");
    const genKitBtn = el(
      "button",
      hasRec ? "Régénérer et télécharger le Kit d'urgence (.pdf)" : "Générer et télécharger le Kit d'urgence (.pdf)",
      "btn btn-primary btn-sm",
    );
    genKitBtn.type = "button";
    genKitBtn.addEventListener("click", () => {
      pendingKitAction = "generate";
      kitConfirmTitle.textContent =
        "Confirmez votre identité pour générer le Kit d'urgence PDF de ce compte :";
      kitSubmitBtn.textContent = "Générer et télécharger (.pdf)";
      kitSubmitBtn.className = "btn btn-primary btn-sm";
      kitErr.hidden = true;
      kitConfirmForm.hidden = false;
      kitPass.input.focus();
    });
    kitActions.append(genKitBtn);

    if (hasRec) {
      const revokeBtn = el("button", "Révoquer la clé actuelle", "btn btn-danger btn-sm");
      revokeBtn.type = "button";
      revokeBtn.addEventListener("click", () => {
        pendingKitAction = "revoke";
        kitConfirmTitle.textContent =
          "Confirmez votre identité pour révoquer la clé de récupération de ce compte :";
        kitSubmitBtn.textContent = "Révoquer la clé";
        kitSubmitBtn.className = "btn btn-danger btn-sm";
        kitErr.hidden = true;
        kitConfirmForm.hidden = false;
        kitPass.input.focus();
      });
      kitActions.append(revokeBtn);
    }

    kitCard.append(kitActions, kitConfirmForm);
    stack.append(profileCard, totpCard, pwCard, kitCard);
    pane.append(stack);
    return;
  }

  if (settingsTab === "general") {
    const grp = el("div", "", "setting-group general-check-stack");

    const menuBar = makeSettingCheckBlock(
      "Conserver LocalVault dans la barre de menus",
      "Cette option est nécessaire pour déverrouiller l'appareil à l'aide de Touch ID et pour accéder rapidement au coffre et à l'intégration MCP.",
      Boolean(settings.keep_in_menu_bar),
      async (next) => {
        await updateSettings({ keep_in_menu_bar: next });
        showToast("Préférence barre de menus enregistrée.");
        await draw();
      },
    );
    grp.append(menuBar.wrap);

    const clickRow = el("div", "", "sec-inline-select mac-indented-row");
    clickRow.append(el("span", "Cliquez sur l'icône pour :"));
    const clickSel = document.createElement("select");
    clickSel.className = "input input-compact";
    clickSel.disabled = !settings.keep_in_menu_bar;
    for (const [val, label] of [
      ["menu", "Afficher un menu"],
      ["open", "Ouvrir LocalVault"],
    ]) {
      const opt = document.createElement("option");
      opt.value = val;
      opt.textContent = label;
      opt.selected = (settings.menu_bar_click_action || "menu") === val;
      clickSel.append(opt);
    }
    clickSel.addEventListener("change", async () => {
      await updateSettings({ menu_bar_click_action: clickSel.value });
      showToast("Action de l'icône de barre de menus mise à jour.");
    });
    clickRow.append(clickSel);
    grp.append(clickRow);

    const loginStart = makeSettingCheckBlock(
      "Ouvrir avec la session",
      "LocalVault démarre avec votre ordinateur, discrètement dans la barre des menus, sans ouvrir de fenêtre.",
      Boolean(settings.launch_at_login),
      async (next) => {
        await updateSettings({ launch_at_login: next });
        showToast(next ? "LocalVault s'ouvrira avec la session." : "LocalVault ne s'ouvrira plus avec la session.");
      },
    );
    grp.append(loginStart.wrap);

    const autoUpdateChk = makeSettingCheckBlock(
      "Mettre à jour LocalVault automatiquement",
      "Télécharge les nouvelles versions en silence et les installe automatiquement lors d'une pause, en restaurant exactement votre écran.",
      settings.auto_update !== false,
      async (next) => {
        await updateSettings({ auto_update: next });
        showToast(
          next
            ? "Mises à jour automatiques activées."
            : "Mises à jour automatiques désactivées (installation manuelle).",
        );
        if (next) {
          void checkForUpdates();
        }
        await draw();
      },
    );
    if (!isAppStoreEdition()) grp.append(autoUpdateChk.wrap);
    if (availableUpdate && availableUpdate.version) {
      const banner = buildSettingsUpdateBanner();
      if (banner) grp.append(banner);
    }

    const mdNotes = makeSettingCheckBlock(
      "Mettre en forme les notes sécurisées avec Markdown",
      "Affiche les titres, listes, liens et blocs de code dans les remarques et notes sécurisées.",
      settings.markdown_notes !== false,
      async (next) => {
        await updateSettings({ markdown_notes: next });
        showToast(next ? "Rendu Markdown activé." : "Rendu Markdown désactivé.");
        await draw();
      },
    );
    grp.append(mdNotes.wrap);

    const prefillUser = makeSettingCheckBlock(
      "Préremplir le nom d'utilisateur lors de la création d'un nouvel élément",
      "Cela préremplira le champ du nom d'utilisateur avec l'un des noms d'utilisateur les plus couramment utilisés (désactivé par défaut).",
      settings.prefill_username_opt_in === true,
      async (next) => {
        await updateSettings({ prefill_username_opt_in: next });
        showToast("Préférence de préremplissage enregistrée.");
      },
    );
    grp.append(prefillUser.wrap);

    const warnUnfillable = makeSettingCheckBlock(
      "Avertir lors de l'enregistrement d'un identifiant qui ne peut pas être rempli automatiquement",
      "",
      settings.warn_unfillable_login !== false,
      async (next) => {
        await updateSettings({ warn_unfillable_login: next });
        showToast("Préférence d'avertissement enregistrée.");
      },
    );
    grp.append(warnUnfillable.wrap);

    const defGrp = el("div", "", "setting-group");
    defGrp.append(el("h3", "Par défaut"));

    const saveVaultRow = el("div", "", "sec-inline-select");
    saveVaultRow.append(el("span", "Enregistrer les nouveaux éléments dans :"));
    const saveVaultSel = document.createElement("select");
    saveVaultSel.className = "input input-compact";
    const suggestOpt = document.createElement("option");
    suggestOpt.value = "suggest";
    suggestOpt.textContent = "Suggérer un coffre";
    suggestOpt.selected = (settings.default_save_vault || "suggest") === "suggest";
    saveVaultSel.append(suggestOpt);
    for (const v of vaults) {
      const opt = document.createElement("option");
      opt.value = v.id;
      opt.textContent = v.name;
      opt.selected = settings.default_save_vault === v.id;
      saveVaultSel.append(opt);
    }
    saveVaultSel.addEventListener("change", async () => {
      await updateSettings({ default_save_vault: saveVaultSel.value });
      showToast("Coffre par défaut enregistré.");
    });
    saveVaultRow.append(saveVaultSel);

    const openRow = el("div", "", "sec-inline-select");
    openRow.append(el("span", "Ouvrir LocalVault aux :"));
    const openSel = document.createElement("select");
    openSel.className = "input input-compact";
    for (const [val, label] of [
      ["all", "Tous les éléments"],
      ["favorites", "Favoris"],
      ["personal", "Personnel"],
    ]) {
      const opt = document.createElement("option");
      opt.value = val;
      opt.textContent = label;
      opt.selected = (settings.default_view || "all") === val;
      openSel.append(opt);
    }
    openSel.addEventListener("change", async () => {
      await updateSettings({ default_view: openSel.value });
      showToast("Vue par défaut enregistrée.");
    });
    openRow.append(openSel);

    defGrp.append(saveVaultRow, openRow);
    pane.append(grp, el("div", "", "sec-divider"), defGrp);
    return;
  }

  if (settingsTab === "pairing") {
    const qrGrp = el("div", "", "setting-group");
    qrGrp.append(
      el("h3", "Connecter un appareil par QR code"),
      el(
        "p",
        "Scannez ce code QR depuis votre iPhone ou un autre appareil LocalVault. La synchronisation fonctionne en Wi-Fi local comme à distance via relais chiffré de bout en bout, sans serveur cloud.",
        "sec-note",
      ),
    );

    const qrBody = el("div", "", "pair-qr-body");
    const qrCol = el("div", "", "pair-qr-col");
    const qrFrame = el("div", "", "pair-qr-frame");
    qrFrame.append(el("span", "Génération du code QR…", "sec-note"));

    /** @type {string} */
    let currentPayload = "";
    const copyCodeBtn = el("button", "Copier le code texte", "btn btn-secondary btn-sm");
    copyCodeBtn.type = "button";
    copyCodeBtn.disabled = true;

    /** @param {boolean} [ask] */
    const loadQr = async (ask = false) => {
      qrFrame.replaceChildren(el("span", "Génération du code QR…", "sec-note"));
      copyCodeBtn.disabled = true;
      try {
        const result = await loadPairingQr("", ask);
        if (!result) {
          const unlockBtn = el("button", "Afficher le code QR", "btn btn-secondary btn-sm");
          unlockBtn.type = "button";
          unlockBtn.addEventListener("click", () => {
            loadQr(true).catch(() => {});
          });
          qrFrame.replaceChildren(
            el("span", "Code 2FA demandé : ce compte administre un coffre protégé.", "sec-note"),
            unlockBtn,
          );
          return;
        }
        currentPayload = String(result?.payload || "");
        qrFrame.innerHTML = String(result?.svg || "");
        copyCodeBtn.disabled = !currentPayload;
      } catch (err) {
        const retryBtn = el("button", "Afficher le code QR", "btn btn-secondary btn-sm");
        retryBtn.type = "button";
        retryBtn.addEventListener("click", () => {
          loadQr(true).catch(() => {});
        });
        qrFrame.replaceChildren(el("span", errorMessage(err), "gate-error"), retryBtn);
      }
    };

    const regenBtn = el("button", "Actualiser le code QR", "btn-link-subtle");
    regenBtn.type = "button";
    regenBtn.addEventListener("click", () => {
      loadQr(true).catch(() => {});
    });
    qrCol.append(qrFrame, regenBtn);

    const stepsCol = el("div", "", "pair-steps-col");
    stepsCol.append(el("h3", "Comment connecter un appareil", "pair-steps-title"));
    const stepsList = el("ol", "", "pair-steps-list");
    for (const [idx, stepText] of [
      "Ouvrez LocalVault sur votre iPhone ou votre autre ordinateur.",
      "Choisissez « S'identifier » ou « Scanner QR » dans Synchronisation.",
      "Scannez ce code QR (valable 5 minutes, à usage unique).",
    ].entries()) {
      const li = el("li", "", "pair-step-item");
      li.append(el("span", String(idx + 1), "pair-step-num"), el("span", stepText));
      stepsList.append(li);
    }

    const actionsRow = el("div", "", "actions-row");
    copyCodeBtn.addEventListener("click", async () => {
      if (!currentPayload) return;
      try {
        await api({ cmd: "copy", text: currentPayload });
        showToast("Code d'appairage copié.");
      } catch (err) {
        showToast(errorMessage(err));
      }
    });
    const syncNowBtn = el("button", "Synchroniser maintenant", "btn btn-primary btn-sm");
    syncNowBtn.type = "button";
    syncNowBtn.addEventListener("click", async () => {
      syncNowBtn.disabled = true;
      try {
        const res = await api({ cmd: "sync_now" });
        showToast(`${Number(res?.peers || 0)} appareil(s) synchronisé(s).`);
      } catch (err) {
        showToast(errorMessage(err));
      } finally {
        syncNowBtn.disabled = false;
      }
    });
    actionsRow.append(syncNowBtn, copyCodeBtn);
    stepsCol.append(
      stepsList,
      el(
        "p",
        "Wi-Fi local ou à distance (relais chiffré) · aucun serveur cloud.",
        "pair-qr-footnote",
      ),
      actionsRow,
    );
    qrBody.append(qrCol, stepsCol);
    qrGrp.append(qrBody);
    pane.append(qrGrp);

    const manualGrp = el("div", "", "setting-group");
    manualGrp.append(el("h3", "Appairer avec un code reçu"));
    const payloadInput = document.createElement("textarea");
    payloadInput.className = "input input-mono";
    payloadInput.rows = 3;
    payloadInput.placeholder = "Coller ici le code d'appairage généré par votre autre appareil…";
    const pairErr = el("p", "", "gate-error");
    pairErr.hidden = true;
    const pairSubmit = el("button", "Connecter et synchroniser", "btn btn-primary btn-sm");
    pairSubmit.type = "button";
    pairSubmit.addEventListener("click", async () => {
      const raw = payloadInput.value.trim();
      if (!raw) return;
      pairErr.hidden = true;
      pairSubmit.disabled = true;
      try {
        await api({ cmd: "accept_pairing", payload: raw });
        payloadInput.value = "";
        showToast("Appareil connecté et synchronisé.");
      } catch (err) {
        pairErr.textContent = errorMessage(err);
        pairErr.hidden = false;
      } finally {
        pairSubmit.disabled = false;
      }
    });
    const manualActs = el("div", "", "actions-row");
    manualActs.append(pairSubmit);
    manualGrp.append(payloadInput, pairErr, manualActs);
    pane.append(manualGrp);

    const peersGrp = el("div", "", "setting-group");
    peersGrp.append(
      el("h3", "Appareils appairés (P2P)"),
      el(
        "p",
        "En cas de perte ou de vol d'un appareil, révoquez-le ici : il est retiré de la synchro et toutes les clés de vos coffres tournent immédiatement.",
        "sec-note",
      ),
    );
    const peersList = el("div", "", "recovery-list");
    peersList.append(el("p", "Chargement des appareils…", "sec-note"));
    peersGrp.append(peersList);
    pane.append(peersGrp);

    const loadPeers = async () => {
      try {
        const list = await api({ cmd: "peer_summaries" });
        const rows = Array.isArray(list) ? list : [];
        peersList.replaceChildren();
        if (rows.length === 0) {
          peersList.append(el("p", "Aucun autre appareil appairé pour le moment.", "sec-note"));
          return;
        }
        for (const peer of rows) {
          const row = el("div", "", "recovery-row");
          const meta = el("div", "", "recovery-row-meta");
          meta.append(
            el("strong", String(peer.device_name || "Appareil LocalVault")),
            el("span", String(peer.endpoint_id || "").slice(0, 18) + "…", "sec-note mono-small"),
          );
          const revokeBtn = el("button", "Révoquer", "btn btn-danger btn-sm");
          revokeBtn.type = "button";
          revokeBtn.addEventListener("click", async () => {
            const ok = window.confirm(
              `Révoquer « ${peer.device_name || "cet appareil"} » ? Les clés de vos coffres seront renouvelées immédiatement.`,
            );
            if (!ok) return;
            revokeBtn.disabled = true;
            try {
              await api({ cmd: "revoke_peer", endpoint_id: String(peer.endpoint_id) });
              showToast("Appareil révoqué.");
              await loadPeers();
            } catch (err) {
              showToast(errorMessage(err));
              revokeBtn.disabled = false;
            }
          });
          row.append(meta, revokeBtn);
          peersList.append(row);
        }
      } catch (err) {
        peersList.replaceChildren(el("p", errorMessage(err), "gate-error"));
      }
    };

    loadQr().catch(() => {});
    loadPeers().catch(() => {});
    return;
  }

  if (settingsTab === "backup") {
    renderBackupSettingsPane({
      pane,
      status,
      settings,
      api,
      updateSettings,
      showToast,
      errorMessage,
      draw,
      makeSettingCheckBlock,
    });
    return;
  }

  if (settingsTab === "appearance") {
    const themeGrp = el("div", "", "setting-group");
    const themeRow = el("div", "", "setting-row");
    themeRow.append(el("span", "Thème"));
    const themeSel = document.createElement("select");
    themeSel.className = "input input-compact";
    for (const [val, label] of [
      ["system", "Système"],
      ["light", "Clair"],
      ["dark", "Sombre"],
    ]) {
      const opt = document.createElement("option");
      opt.value = val;
      opt.textContent = label;
      opt.selected = (settings.theme || "system") === val;
      themeSel.append(opt);
    }
    themeSel.addEventListener("change", async () => {
      await updateSettings({ theme: themeSel.value });
    });
    themeRow.append(themeSel);
    themeGrp.append(themeRow);

    const densGrp = el("div", "", "setting-group");
    densGrp.append(el("h3", "Densité"));
    const cards = el("div", "", "density-cards");
    for (const [val, label] of [
      ["comfortable", "Confortable"],
      ["compact", "Compact"],
    ]) {
      const card = el("button", "", `density-card${(settings.density || "comfortable") === val ? " active" : ""}`);
      card.type = "button";
      const preview = el("div", "", `density-preview${val === "compact" ? " compact" : ""}`);
      for (let i = 0; i < 3; i += 1) {
        const line = el("div", "", "density-line");
        line.append(el("span", "", "density-dot"), el("span", "Aa"));
        preview.append(line);
      }
      card.append(preview, el("span", label));
      card.addEventListener("click", async () => {
        await updateSettings({ density: val });
        await draw();
      });
      cards.append(card);
    }
    densGrp.append(cards);

    const zoomGrp = el("div", "", "setting-group");
    zoomGrp.append(el("h3", "Réduire / agrandir l'interface"));
    const zoomRow = el("div", "", "zoom-control");
    const currentZoom = Number(settings.ui_zoom) || 100;
    const minus = el("button", "−", "zoom-btn");
    minus.type = "button";
    const pct = el("span", `${currentZoom} %`);
    const plus = el("button", "+", "zoom-btn");
    plus.type = "button";
    const reset = el("button", "Rétablir", "btn btn-secondary btn-sm");
    reset.type = "button";
    reset.disabled = currentZoom === 100;

    /** @param {number} nextZoom */
    async function setZoom(nextZoom) {
      const clamped = Math.max(80, Math.min(130, nextZoom));
      await updateSettings({ ui_zoom: clamped });
      await draw();
    }
    minus.addEventListener("click", () => setZoom(currentZoom - 10).catch(() => {}));
    plus.addEventListener("click", () => setZoom(currentZoom + 10).catch(() => {}));
    reset.addEventListener("click", () => setZoom(100).catch(() => {}));
    zoomRow.append(minus, pct, plus, reset);
    zoomGrp.append(zoomRow);

    pane.append(themeGrp, densGrp, zoomGrp);
    return;
  }

  if (settingsTab === "security") {
    /**
     * @param {string} labelText
     * @param {boolean} checked
     * @param {(checked: boolean) => void} onChange
     */
    function makeCheckbox(labelText, checked, onChange) {
      const wrap = document.createElement("label");
      wrap.className = "sec-check";
      const input = document.createElement("input");
      input.type = "checkbox";
      input.checked = checked;
      input.addEventListener("change", () => onChange(input.checked));
      wrap.append(input, el("span", labelText));
      return { row: wrap, input };
    }

    /* 1. Unlock preset header */
    const presetGrp = el("div", "", "setting-group");
    const presetHead = el("div", "", "preset-header");
    const titleLine = el("p", "", "preset-title");
    titleLine.append(
      document.createTextNode("Préréglage de déverrouillage de l'application : "),
      el("span", `(${detectSecurityPreset(settings)})`),
    );

    const presetWrap = el("div", "", "preset-wrap");
    const presetBtn = el("button", "Choisir un préréglage", "btn btn-secondary btn-sm");
    presetBtn.type = "button";
    presetBtn.addEventListener("click", (event) => {
      event.stopPropagation();
      presetMenuOpen = !presetMenuOpen;
      draw().catch(() => {});
    });
    presetWrap.append(presetBtn);

    if (presetMenuOpen) {
      const pop = el("div", "", "preset-popover");
      pop.addEventListener("click", (event) => event.stopPropagation());
      for (const preset of SECURITY_PRESETS) {
        const opt = el("button", "", "preset-opt");
        opt.type = "button";
        opt.append(el("strong", preset.label), el("small", preset.description));
        opt.addEventListener("click", async () => {
          presetMenuOpen = false;
          await updateSettings(preset.values);
          showToast(`Préréglage « ${preset.label} » appliqué.`);
          await draw();
        });
        pop.append(opt);
      }
      presetWrap.append(pop);
    }

    presetHead.append(
      titleLine,
      presetWrap,
      el(
        "p",
        "Ces paramètres s'appliquent uniquement à cet appareil et à toutes les extensions de navigateur connectées.",
        "sec-note",
      ),
    );
    presetGrp.append(presetHead);

    /* 2. Déverrouiller */
    const bioUiSec = getBiometricUi(status);
    const unlockGrp = el("div", "", "setting-group");
    unlockGrp.append(el("h3", "Déverrouiller"));

    if (bioUiSec.supported) {
      const touchChecked = Boolean(status.touch_id && settings.unlock_with_touch_id !== false);
      const touchChk = makeCheckbox(
        `Déverrouiller avec ${bioUiSec.shortLabel}`,
        touchChecked,
        async (next) => {
          if (!next) {
            touchConfirmOpen = false;
            await api({ cmd: "disable_touch_id" });
            showToast(`${bioUiSec.shortLabel} désactivé.`);
            await draw();
          } else if (status.touch_id) {
            await updateSettings({ unlock_with_touch_id: true });
            showToast(`${bioUiSec.shortLabel} activé.`);
            await draw();
          } else {
            touchConfirmOpen = true;
            await draw();
          }
        },
      );
      unlockGrp.append(touchChk.row);

      if (touchConfirmOpen && !status.touch_id) {
        const confirmBox = el("form", "", "touch-confirm-box");
        confirmBox.append(
          el(
            "span",
            "Confirmez votre mot de passe pour l'enregistrer dans le gestionnaire d'identifiants local :",
            "sec-note",
          ),
        );
        const pwInput = document.createElement("input");
        pwInput.type = "password";
        pwInput.className = "input";
        pwInput.placeholder = "Mot de passe";
        const errNode = el("p", "", "gate-error");
        errNode.hidden = true;
        const actRow = el("div", "", "actions-row");
        const okBtn = el("button", `Activer ${bioUiSec.shortLabel}`, "btn btn-primary btn-sm");
        okBtn.type = "submit";
        const cancelBtn = el("button", "Annuler", "btn btn-ghost btn-sm");
        cancelBtn.type = "button";
        cancelBtn.addEventListener("click", () => {
          touchConfirmOpen = false;
          draw().catch(() => {});
        });
        actRow.append(okBtn, cancelBtn);
        confirmBox.addEventListener("submit", async (event) => {
          event.preventDefault();
          errNode.hidden = true;
          try {
            await api({ cmd: "enable_touch_id", password: pwInput.value });
            touchConfirmOpen = false;
            showToast(`${bioUiSec.longLabel} activé.`);
            await draw();
          } catch (error) {
            errNode.textContent = errorMessage(error);
            errNode.hidden = false;
          }
        });
        confirmBox.append(pwInput, errNode, actRow);
        unlockGrp.append(confirmBox);
        window.setTimeout(() => pwInput.focus(), 0);
      }
    } else {
      unlockGrp.append(
        el(
          "p",
          "Déverrouillage biométrique indisponible sur cet appareil. Le mot de passe reste requis.",
          "sec-note",
        ),
      );
    }

    const macPassChk = makeCheckbox(
      "Déverrouiller l'application avec le mot de passe Mac",
      settings.unlock_with_mac_password !== false,
      async (next) => {
        await updateSettings({ unlock_with_mac_password: next });
        await draw();
      },
    );
    unlockGrp.append(macPassChk.row);

    const devRow = el("div", "", "sec-inline-select");
    devRow.append(el("span", "Déverrouiller avec l'appareil :"));
    const devSel = document.createElement("select");
    devSel.className = "input";
    for (const [val, label] of [
      ["always", "Toujours"],
      ["after_master", "Après le mot de passe"],
      ["never", "Jamais"],
    ]) {
      const opt = document.createElement("option");
      opt.value = val;
      opt.textContent = label;
      opt.selected = (settings.unlock_with_device || "always") === val;
      devSel.append(opt);
    }
    devSel.addEventListener("change", async () => {
      await updateSettings({ unlock_with_device: devSel.value });
      await draw();
    });
    devRow.append(devSel);
    unlockGrp.append(devRow);

    const reqRow = el("div", "", "sec-inline-select");
    reqRow.append(el("span", "Exiger le mot de passe :"));
    const reqSel = document.createElement("select");
    reqSel.className = "input";
    for (const [val, label] of [
      ["0", "Jamais"],
      ["1", "Chaque jour"],
      ["7", "Toutes les semaines"],
      ["14", "Toutes les 2 semaines"],
      ["30", "Tous les mois"],
    ]) {
      const opt = document.createElement("option");
      opt.value = val;
      opt.textContent = label;
      opt.selected = String(settings.require_master_password_days ?? 0) === val;
      reqSel.append(opt);
    }
    reqSel.addEventListener("change", async () => {
      await updateSettings({ require_master_password_days: Number(reqSel.value) });
      await draw();
    });
    reqRow.append(reqSel);
    unlockGrp.append(reqRow);

    const recNote = el("p", "", "sec-note");
    recNote.append(
      document.createTextNode(
        "LocalVault ne peut pas réinitialiser votre mot de passe à distance. Pour éviter de l'oublier, ressaisissez-le régulièrement ou configurez un code de récupération local. ",
      ),
    );
    const recLink = el(
      "button",
      status.has_recovery_code
        ? "Gérer le code de récupération (configuré)"
        : "Configurer le code de récupération",
      "sec-link",
    );
    recLink.type = "button";
    recLink.addEventListener("click", () => {
      freshRecoveryCode = "";
      recoveryModalOpen = true;
      draw().catch(() => {});
    });
    recNote.append(recLink);
    unlockGrp.append(recNote);

    /* 3. Verrouillage auto */
    const autoGrp = el("div", "", "setting-group");
    autoGrp.append(el("h3", "Verrouillage auto"));

    const sleepChk = makeCheckbox(
      "Verrouiller lorsque l'appareil se verrouille ou se met en veille",
      Boolean(settings.lock_on_sleep_or_screen_lock),
      async (next) => {
        await updateSettings({ lock_on_sleep_or_screen_lock: next });
        await draw();
      },
    );
    autoGrp.append(sleepChk.row);

    const idleWrap = el("div", "", "setting-group");
    idleWrap.style.gap = "8px";
    idleWrap.append(
      el("span", "Verrouiller après que l'appareil soit resté inactif pendant :", "sec-check"),
    );
    const idleSel = document.createElement("select");
    idleSel.className = "input input-compact";
    for (const [val, label] of [
      ["0", "Jamais"],
      ["1", "1 minute"],
      ["2", "2 minutes"],
      ["5", "5 minutes"],
      ["10", "10 minutes"],
      ["15", "15 minutes"],
      ["30", "30 minutes"],
      ["60", "1 heure"],
      ["240", "4 heures"],
    ]) {
      const opt = document.createElement("option");
      opt.value = val;
      opt.textContent = label;
      opt.selected = String(settings.auto_lock_minutes ?? 0) === val;
      idleSel.append(opt);
    }
    idleSel.addEventListener("change", async () => {
      await updateSettings({ auto_lock_minutes: Number(idleSel.value) });
      await draw();
      showToast("Délai de verrouillage mis à jour.");
    });
    idleWrap.append(idleSel);
    autoGrp.append(idleWrap);

    /* 4. Presse-papiers */
    const clipGrp = el("div", "", "setting-group");
    clipGrp.append(el("h3", "Presse-papiers"));

    const clipCheckRow = el("div", "", "sec-check");
    const clipBox = document.createElement("input");
    clipBox.type = "checkbox";
    clipBox.checked = settings.clipboard_clear_enabled !== false;
    clipBox.addEventListener("change", async () => {
      await updateSettings({ clipboard_clear_enabled: clipBox.checked });
      await draw();
    });
    const clipInline = el("div", "", "sec-check-inline");
    clipInline.append(
      el("span", "Supprimer les informations copiées et les mots de passe à usage unique après"),
    );
    const clipSel = document.createElement("select");
    clipSel.className = "input";
    clipSel.style.width = "auto";
    clipSel.style.height = "28px";
    clipSel.style.padding = "0 8px";
    clipSel.disabled = !clipBox.checked;
    for (const [val, label] of [
      ["30", "30 secondes"],
      ["60", "60 secondes"],
      ["90", "90 secondes"],
      ["180", "3 minutes"],
    ]) {
      const opt = document.createElement("option");
      opt.value = val;
      opt.textContent = label;
      opt.selected = String(settings.clipboard_clear_seconds ?? 90) === val;
      clipSel.append(opt);
    }
    clipSel.addEventListener("change", async () => {
      await updateSettings({ clipboard_clear_seconds: Number(clipSel.value) });
      showToast("Délai presse-papiers enregistré.");
    });
    clipInline.append(clipSel);
    clipCheckRow.append(clipBox, clipInline);

    const universalChk = makeCheckbox(
      "Utiliser le presse-papiers universel pour copier vers d'autres appareils",
      Boolean(settings.use_universal_clipboard),
      async (next) => {
        await updateSettings({ use_universal_clipboard: next });
        showToast(
          next
            ? "Presse-papiers universel autorisé."
            : "Secrets isolés sur ce Mac (marqueurs confidentiels macOS).",
        );
      },
    );
    clipGrp.append(clipCheckRow, universalChk.row);

    /* 5. Champs masqués */
    const maskedGrp = el("div", "", "setting-group");
    maskedGrp.append(el("h3", "Champs masqués"));

    const awakeChk = makeCheckbox(
      "Maintenir l'appareil actif pour les gros caractères",
      Boolean(settings.keep_awake_large_type),
      async (next) => {
        await updateSettings({ keep_awake_large_type: next });
      },
    );
    const alwaysRevealChk = makeCheckbox(
      "Toujours afficher les mots de passe et tous les numéros complets de cartes de crédit",
      Boolean(settings.always_reveal_passwords),
      async (next) => {
        await updateSettings({ always_reveal_passwords: next });
        await draw();
      },
    );
    const optRevealChk = makeCheckbox(
      "Maintenez la touche Option pour activer/désactiver les champs révélés",
      Boolean(settings.hold_option_to_reveal),
      async (next) => {
        await updateSettings({ hold_option_to_reveal: next });
      },
    );
    const wifiQrChk = makeCheckbox(
      "Toujours afficher les codes QR Wi-Fi",
      settings.always_show_wifi_qr !== false,
      async (next) => {
        await updateSettings({ always_show_wifi_qr: next });
        await draw();
      },
    );
    maskedGrp.append(awakeChk.row, alwaysRevealChk.row, optRevealChk.row, wifiQrChk.row);

    /* 6. Agents IA (MCP) */
    const agentGrp = el("div", "", "setting-group");
    agentGrp.append(el("h3", "Agents IA (MCP)"));
    const agentConfirmChk = makeCheckbox(
      "Confirmer les actions sensibles des agents avec Touch ID",
      settings.mcp_confirm_sensitive !== false,
      async (next) => {
        await updateSettings({ mcp_confirm_sensitive: next });
        showToast(
          next
            ? "Les actions sensibles des agents attendront votre confirmation."
            : "Les agents peuvent agir sans votre confirmation.",
        );
        await draw();
      },
    );
    agentGrp.append(
      agentConfirmChk.row,
      el(
        "p",
        settings.mcp_confirm_sensitive !== false
          ? "Suppression définitive, déplacement vers un autre coffre et lecture d'une pièce jointe attendent votre empreinte ou le mot de passe de votre session. Seule l'app peut changer ce réglage, jamais un agent."
          : "Moins sûr : un agent, ou un programme qui se fait passer pour lui, peut supprimer, déplacer ou lire une pièce jointe sans vous. Le plan avant chaque modification reste demandé.",
        "sec-note",
      ),
    );

    pane.append(
      presetGrp,
      el("div", "", "sec-divider"),
      unlockGrp,
      el("div", "", "sec-divider"),
      autoGrp,
      el("div", "", "sec-divider"),
      clipGrp,
      el("div", "", "sec-divider"),
      maskedGrp,
      el("div", "", "sec-divider"),
      agentGrp,
    );
    return;
  }

  if (settingsTab === "privacy") {
    const grp = el("div", "", "setting-group general-check-stack");
    grp.append(el("h3", "Confidentialité locale"));

    const iconsChk = makeSettingCheckBlock(
      "Afficher les logos de marques et initiales des sites web",
      "Affiche localement les logos des services reconnus (Microsoft, Google, Instagram, Cloudflare…) et des initiales colorées pour les autres, sans aucune requête réseau externe.",
      settings.show_website_icons !== false,
      async (next) => {
        await updateSettings({ show_website_icons: next });
        await draw();
      },
    );
    const healthChk = makeSettingCheckBlock(
      "Analyser localement la robustesse des mots de passe",
      "Évalue l'entropie et la longueur des mots de passe directement sur cet appareil.",
      settings.check_password_health !== false,
      async (next) => {
        await updateSettings({ check_password_health: next });
        showToast("Analyse locale mise à jour.");
      },
    );
    const maskSubChk = makeSettingCheckBlock(
      "Masquer les noms d'utilisateur dans la liste d'éléments",
      "Remplace les adresses e-mail et identifiants par des puces dans la colonne de gauche.",
      Boolean(settings.privacy_mask_subtitles),
      async (next) => {
        await updateSettings({ privacy_mask_subtitles: next });
        await draw();
      },
    );
    grp.append(iconsChk.wrap, healthChk.wrap, maskSubChk.wrap);

    const zeroNet = el("div", "", "setting-group");
    zeroNet.append(
      el("h3", "Alertes sécurité & annuaire 2FA (opt-in)"),
      el(
        "p",
        "Par défaut, LocalVault fonctionne 100 % hors ligne grâce à l'annuaire 2FA Directory embarqué. Les options ci-dessous sont désactivées par défaut et respectent la vie privée.",
        "section-desc",
      ),
    );

    const hibpChk = makeSettingCheckBlock(
      "Autoriser la vérification des fuites de mots de passe (Have I Been Pwned)",
      "Utilise le protocole anonyme k-anonymity : seuls les 5 premiers caractères d'une empreinte SHA-1 locale sont envoyés. Aucun mot de passe, site ni e-mail ne quitte cet appareil.",
      Boolean(settings.hibp_breach_check_enabled),
      async (next) => {
        await updateSettings({ hibp_breach_check_enabled: next });
        showToast(
          next
            ? "Vérification des fuites HIBP activée."
            : "Vérification des fuites HIBP désactivée.",
        );
      },
    );

    const tfaRefreshChk = makeSettingCheckBlock(
      "Actualiser automatiquement l'annuaire 2FA Directory chaque semaine",
      "Télécharge uniquement la liste publique des sites compatibles 2FA (sans jamais envoyer vos sites) pour détecter dès qu'un service ajoute la double authentification.",
      Boolean(settings.tfa_directory_auto_refresh),
      async (next) => {
        await updateSettings({ tfa_directory_auto_refresh: next });
        showToast(
          next
            ? "Mise à jour hebdomadaire de l'annuaire 2FA activée."
            : "Annuaire 2FA en mode strictement hors ligne.",
        );
      },
    );

    const optInActions = el("div", "", "actions-row");
    const runHibpBtn = el(
      "button",
      watchtowerHibpBusy ? "Vérification…" : "Vérifier les fuites maintenant",
      "btn btn-secondary btn-sm",
    );
    runHibpBtn.type = "button";
    runHibpBtn.disabled = watchtowerHibpBusy;
    runHibpBtn.addEventListener("click", async () => {
      if (watchtowerHibpBusy) return;
      watchtowerHibpBusy = true;
      runHibpBtn.disabled = true;
      runHibpBtn.textContent = "Vérification…";
      try {
        const res = await api({
          cmd: "check_breached_passwords",
          account_id: currentSettings?.active_account_id || "",
        });
        if (res?.breached > 0) {
          showToast(
            `${res.breached} mot${res.breached > 1 ? "s" : ""} de passe compromis détecté${res.breached > 1 ? "s" : ""}.`,
          );
        } else {
          showToast(
            `Aucune fuite détectée (${res?.checked || 0} mot${(res?.checked || 0) > 1 ? "s" : ""} de passe vérifiés).`,
          );
        }
      } catch (err) {
        showToast(errorMessage(err));
      } finally {
        watchtowerHibpBusy = false;
        await draw();
      }
    });

    const refreshTfaBtn = el("button", "Actualiser l'annuaire 2FA", "btn btn-secondary btn-sm");
    refreshTfaBtn.type = "button";
    refreshTfaBtn.addEventListener("click", async () => {
      refreshTfaBtn.disabled = true;
      refreshTfaBtn.textContent = "Actualisation…";
      try {
        const res = await api({ cmd: "refresh_tfa_directory" });
        showToast(
          `Annuaire 2FA actualisé (${Number(res?.domain_count || 0).toLocaleString("fr-FR")} sites).`,
        );
        await draw();
      } catch (err) {
        showToast(errorMessage(err));
        refreshTfaBtn.disabled = false;
        refreshTfaBtn.textContent = "Actualiser l'annuaire 2FA";
      }
    });
    optInActions.append(runHibpBtn, refreshTfaBtn);

    const tfaMeta = el(
      "p",
      `Annuaire intégré : ${Number(cachedSecurityPayload?.tfa_domain_count || 1654).toLocaleString("fr-FR")} sites TOTP · Dernière actualisation : ${formatRelativeFrench(Number(settings.tfa_directory_last_refresh_epoch || 0))} · Données 2FA Directory (2factorauth, licence MIT).`,
      "sec-note",
    );
    zeroNet.append(hibpChk.wrap, tfaRefreshChk.wrap, optInActions, tfaMeta);

    pane.append(grp, el("div", "", "sec-divider"), zeroNet);
    return;
  }

  if (settingsTab === "browser" && !isAppStoreEdition()) {
    if (!defaultManagerEnvRequested) {
      defaultManagerEnvRequested = true;
      refreshDefaultManagerEnv(false)
        .then(() => {
          if (settingsOpen && settingsTab === "browser") {
            draw().catch(() => {});
          }
        })
        .catch(() => {});
    }

    const defaultMgrGrp = el("div", "", "setting-group");
    defaultMgrGrp.append(
      el("h3", "Gestionnaire par défaut et anciens outils"),
      el(
        "p",
        buildDefaultManagerSummaryText(defaultManagerEnv),
        "section-desc",
      ),
    );
    const defaultMgrRow = el("div", "", "actions-row");
    const openDefaultMgrBtn = el("button", "Configurer LocalVault par défaut…", "btn btn-primary");
    openDefaultMgrBtn.type = "button";
    openDefaultMgrBtn.addEventListener("click", () => {
      openDefaultManagerModal();
    });
    const refreshEnvBtn = el("button", "Réanalyser", "btn btn-secondary");
    refreshEnvBtn.type = "button";
    refreshEnvBtn.disabled = defaultManagerEnvLoading;
    refreshEnvBtn.addEventListener("click", async () => {
      await refreshDefaultManagerEnv(true);
      await draw();
    });
    defaultMgrRow.append(openDefaultMgrBtn, refreshEnvBtn);
    defaultMgrGrp.append(defaultMgrRow);

    const iconGrp = el("div", "", "setting-group");
    iconGrp.append(el("h3", "Icône et affichage dans le navigateur"));
    const badgeToggle = makeSettingCheckBlock(
      "Afficher le compteur d'éléments sur l'icône du navigateur",
      "Affiche le badge bleu avec le nombre d'identifiants disponibles sur l'icône LocalVault dans Chrome / Brave. Désactivez pour garder une icône épurée sans compteur.",
      settings.browser_show_badge !== false,
      async (next) => {
        await updateSettings({ browser_show_badge: next });
        showToast(
          next
            ? "Compteur sur l'icône navigateur activé."
            : "Compteur sur l'icône navigateur masqué.",
        );
      },
    );
    iconGrp.append(badgeToggle.wrap);

    const grp = el("div", "", "setting-group");
    grp.append(
      el("h3", "Extension Chrome"),
      el(
        "p",
        "Installez l'extension depuis le Chrome Web Store (Chrome, Brave, Edge) : elle se connecte toute seule à cette application, par la messagerie native chiffrée, sans aucun serveur.",
        "section-desc",
      ),
    );
    const storeBtn = el("button", "Installer depuis le Chrome Web Store", "btn btn-primary");
    storeBtn.type = "button";
    storeBtn.addEventListener("click", () => {
      api({ cmd: "open_external_url", url: CHROME_WEB_STORE_URL }).catch((err) => showToast(errorMessage(err)));
    });
    const storeRow = el("div", "", "actions-row");
    storeRow.append(storeBtn);
    grp.append(storeRow);
    const devDetails = document.createElement("details");
    devDetails.append(
      el("summary", "Extension chargée à la main (développement)"),
      el(
        "p",
        "Seulement pour une copie de l'extension que vous avez construite vous-même : collez son identifiant pour l'autoriser.",
        "section-desc",
      ),
    );
    const host = document.createElement("input");
    host.className = "input input-mono";
    host.value = status.host_path || "";
    host.placeholder = "Chemin de vault-native-host";
    const ext = document.createElement("input");
    ext.className = "input input-mono";
    ext.placeholder = "Identifiant de l'extension Chrome (32 lettres a-p)";
    const installBtn = el("button", "Autoriser cette extension", "btn btn-secondary");
    installBtn.type = "button";
    installBtn.addEventListener("click", async () => {
      try {
        await api({ cmd: "install_host", host_path: host.value, extension_id: ext.value.trim() });
        showToast("Manifeste installé.");
      } catch (error) {
        showToast(errorMessage(error));
      }
    });
    const actions = el("div", "", "actions-row");
    actions.append(installBtn);
    devDetails.append(host, ext, actions);
    grp.append(devDetails);

    let macAfGrp = null;
    if (status.macos_autofill_available) {
      macAfGrp = el("div", "", "setting-group");
      macAfGrp.append(
        el("h3", "Clés d'accès et remplissage système macOS"),
        el(
          "p",
          "Fait apparaître LocalVault dans la fenêtre système « Enregistrer une clé d'accès » (Safari, Chrome, apps macOS) et dans Réglages Système > Général > Remplissage automatique et mots de passe.",
          "section-desc",
        ),
      );
      const macAfRow = el("div", "", "actions-row");
      const openMacAfBtn = el("button", "Activer dans Réglages Système", "btn btn-primary");
      openMacAfBtn.type = "button";
      openMacAfBtn.addEventListener("click", async () => {
        try {
          await api({ cmd: "open_macos_autofill_settings" });
        } catch (error) {
          showToast(errorMessage(error));
        }
      });
      const syncMacAfBtn = el("button", "Synchroniser maintenant", "btn btn-secondary");
      syncMacAfBtn.type = "button";
      syncMacAfBtn.addEventListener("click", async () => {
        try {
          const res = await api({ cmd: "sync_macos_autofill" });
          showToast(`${res?.synced || 0} identifiant(s) et clé(s) d'accès synchronisé(s) avec macOS.`);
        } catch (error) {
          showToast(errorMessage(error));
        }
      });
      macAfRow.append(openMacAfBtn, syncMacAfBtn);
      macAfGrp.append(macAfRow);
    }

    const authGrp = el("div", "", "setting-group");
    authGrp.append(
      el("h3", "Clients autorisés"),
      el(
        "p",
        `${status.trusted_hosts_count || 0} client(s) local(aux) autorisé(s) sur le socket IPC.`,
        "section-desc",
      ),
    );

    const restrictGrp = el("div", "", "setting-group");
    restrictGrp.append(
      el("h3", "Restriction navigateur (poste partagé)"),
      el(
        "p",
        "Limite strictement ce que l'extension Chrome peut voir et remplir sur ce Mac. Imposé côté application et protégé par votre mot de passe.",
        "section-desc",
      ),
    );

    let draftRestricted = Boolean(settings.browser_restricted_mode);
    let draftAutofillOnly = Boolean(settings.browser_autofill_only);
    let draftHideEye = settings.browser_hide_page_eye !== false;
    const draftAllowed = new Set(
      Array.isArray(settings.browser_allowed_vault_ids) ? settings.browser_allowed_vault_ids : [],
    );

    const restrictToggle = makeSettingCheckBlock(
      "Activer la restriction navigateur",
      "L'extension Chrome n'accédera qu'aux coffres cochés ci-dessous, même si quelqu'un ouvre les options de Chrome.",
      draftRestricted,
      (next) => {
        draftRestricted = next;
      },
    );
    const afOnlyToggle = makeSettingCheckBlock(
      "Mode Remplissage seul (masquer les mots de passe dans Chrome)",
      "Désactive l'affichage et la copie des mots de passe, la liste globale et la modification dans l'extension. Seules les suggestions et le remplissage du site ouvert restent actifs.",
      draftAutofillOnly,
      (next) => {
        draftAutofillOnly = next;
      },
    );
    const hideEyeToggle = makeSettingCheckBlock(
      "Masquer le bouton « œil » sur les pages web après remplissage",
      "Masque les boutons standards « afficher le mot de passe » à côté du champ rempli et bloque la copie du champ (atténuation anti-curiosité).",
      draftHideEye,
      (next) => {
        draftHideEye = next;
      },
    );

    const vaultsBox = el("div", "", "copy-vault-list");
    for (const v of vaults) {
      const opt = el("label", "", "copy-vault-option");
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.checked = draftAllowed.has(v.id);
      cb.addEventListener("change", () => {
        if (cb.checked) draftAllowed.add(v.id);
        else draftAllowed.delete(v.id);
      });
      const meta = el("span", "", "copy-vault-meta");
      meta.append(
        el("strong", v.name),
        el(
          "span",
          `${v.account_name || "LocalVault"} · ${vaultKindLabel(v)}`,
          "sec-note",
        ),
      );
      opt.append(cb, meta);
      vaultsBox.append(opt);
    }

    const masterInput = document.createElement("input");
    masterInput.type = "password";
    masterInput.className = "input";
    masterInput.placeholder = "Mot de passe requis pour enregistrer la restriction";

    const restrictErr = el("p", "", "gate-error");
    restrictErr.hidden = true;
    const saveRestrictBtn = el("button", "Enregistrer la restriction navigateur", "btn btn-primary");
    saveRestrictBtn.type = "button";
    saveRestrictBtn.addEventListener("click", async () => {
      restrictErr.hidden = true;
      if (!masterInput.value) {
        restrictErr.textContent = "Saisissez votre mot de passe pour valider.";
        restrictErr.hidden = false;
        return;
      }
      saveRestrictBtn.disabled = true;
      try {
        const updated = await api({
          cmd: "set_browser_restriction",
          password: masterInput.value,
          restricted_mode: draftRestricted,
          allowed_vault_ids: [...draftAllowed],
          autofill_only: draftAutofillOnly,
          hide_page_eye: draftHideEye,
        });
        currentSettings = updated;
        masterInput.value = "";
        showToast(
          draftRestricted
            ? "Restriction navigateur activée et verrouillée."
            : "Restriction navigateur désactivée.",
        );
        await draw();
      } catch (error) {
        restrictErr.textContent = errorMessage(error);
        restrictErr.hidden = false;
        saveRestrictBtn.disabled = false;
      }
    });
    const restrictRow = el("div", "", "actions-row");
    restrictRow.append(saveRestrictBtn);

    restrictGrp.append(
      restrictToggle.wrap,
      afOnlyToggle.wrap,
      hideEyeToggle.wrap,
      el("label", "Coffres autorisés dans Chrome", "field-label"),
      vaultsBox,
      masterInput,
      restrictErr,
      restrictRow,
    );

    pane.append(
      defaultMgrGrp,
      el("div", "", "sec-divider"),
      iconGrp,
      el("div", "", "sec-divider"),
      grp,
      ...(macAfGrp ? [el("div", "", "sec-divider"), macAfGrp] : []),
      el("div", "", "sec-divider"),
      restrictGrp,
      el("div", "", "sec-divider"),
      authGrp,
    );
    return;
  }

  if (settingsTab === "autofill") {
    const grp = el("div", "", "setting-group general-check-stack");
    grp.append(el("h3", "Remplissage automatique dans le navigateur"));

    const inlineChk = makeSettingCheckBlock(
      "Afficher les suggestions de remplissage dans les formulaires",
      "Affiche le menu LocalVault dans les champs d'identifiant et de mot de passe des pages web.",
      settings.autofill_suggest_inline !== false,
      async (next) => {
        await updateSettings({ autofill_suggest_inline: next });
        showToast("Suggestions de remplissage mises à jour.");
      },
    );
    const savePromptChk = makeSettingCheckBlock(
      "Proposer d'enregistrer les nouveaux identifiants",
      "Affiche une bannière pour sauvegarder un nouvel identifiant ou un mot de passe modifié.",
      settings.autofill_prompt_save !== false,
      async (next) => {
        await updateSettings({ autofill_prompt_save: next });
        showToast("Proposition d'enregistrement mise à jour.");
      },
    );
    const copyTotpChk = makeSettingCheckBlock(
      "Copier automatiquement le code 2FA (TOTP) après le remplissage",
      "Place le code à 6 chiffres dans le presse-papiers ou le remplit automatiquement dès qu'un champ 2FA apparaît.",
      settings.autofill_copy_totp !== false,
      async (next) => {
        await updateSettings({ autofill_copy_totp: next });
        showToast("Option TOTP automatique mise à jour.");
      },
    );
    const autoSubmitChk = makeSettingCheckBlock(
      "Soumettre automatiquement les formulaires de connexion",
      "Valide le formulaire immédiatement après le remplissage quand un seul compte correspond.",
      Boolean(settings.autofill_auto_submit),
      async (next) => {
        await updateSettings({ autofill_auto_submit: next });
        showToast("Auto-soumission mise à jour.");
      },
    );

    grp.append(inlineChk.wrap, savePromptChk.wrap, copyTotpChk.wrap, autoSubmitChk.wrap);
    pane.append(grp);
    return;
  }

  if (settingsTab === "shortcuts") {
    const grp = el("div", "", "setting-group");
    const list = [
      ["Ouvrir les réglages", "⌘ ,"],
      ["Rechercher dans LocalVault", "⌘ F"],
      ["Nouvel élément", "⌘ N"],
      ["Verrouiller LocalVault", "⇧ ⌘ L"],
      ["Fermer une fenêtre modale", "Échap"],
    ];
    for (const [label, keys] of list) {
      const row = el("div", "", "shortcut-row");
      row.append(el("span", label), el("span", keys, "kbd-pill"));
      grp.append(row);
    }
    pane.append(grp);
    return;
  }

  if (settingsTab === "developer" && !isAppStoreEdition()) {
    const devGrp = el("div", "", "setting-group");
    devGrp.append(el("h3", "Section Développeur"));
    const showDev = createSwitchRow(
      "Afficher la section Développeur",
      "Affiche Développeur dans la barre latérale : MCP, terminal, Watchtower, extension et générateur.",
      Boolean(settings.show_developer),
      { plain: true },
    );
    showDev.input.addEventListener("change", async () => {
      await updateSettings({ show_developer: showDev.input.checked });
      await draw();
    });
    devGrp.append(showDev.row);
    pane.append(devGrp);
    appendMcpSetup(pane, { ...status, settings });
    return;
  }

  if (settingsTab === "labs") {
    const grp = el("div", "", "setting-group general-check-stack");
    grp.append(
      el("h3", "Fonctionnalités expérimentales"),
      el(
        "p",
        "Activez ou désactivez les nouveautés locales en cours de déploiement dans l'application et l'extension navigateur.",
        "section-desc",
      ),
    );

    const qr2faChk = makeSettingCheckBlock(
      "Détection automatique des codes QR 2FA dans le navigateur",
      "Repère les codes QR d'authentification à deux facteurs sur les pages web et propose de les lier en un clic.",
      settings.labs_qr_2fa_detect !== false,
      async (next) => {
        await updateSettings({ labs_qr_2fa_detect: next });
        showToast("Détection QR 2FA mise à jour.");
      },
    );
    const recoveryDetectChk = makeSettingCheckBlock(
      "Capture automatique des codes de secours 2FA",
      "Détecte les pages de codes de récupération et propose de les enregistrer dans l'élément associé.",
      settings.labs_recovery_codes_detect !== false,
      async (next) => {
        await updateSettings({ labs_recovery_codes_detect: next });
        showToast("Capture codes de secours mise à jour.");
      },
    );
    const lanSyncChk = makeSettingCheckBlock(
      "Synchronisation P2P Wi-Fi automatique entre appareils jumelés",
      "Synchronise les modifications chiffrées sur le réseau local dès que deux appareils jumelés se voient.",
      settings.labs_lan_auto_sync !== false,
      async (next) => {
        await updateSettings({ labs_lan_auto_sync: next });
        showToast("Synchronisation LAN mise à jour.");
      },
    );

    grp.append(qr2faChk.wrap, recoveryDetectChk.wrap, lanSyncChk.wrap);
    pane.append(grp);
    return;
  }

  if (settingsTab === "advanced") {
    const syncGrp = el("div", "", "setting-group");
    syncGrp.append(el("h3", "Synchronisation réseau"));
    const syncToggle = makeSettingCheckBlock(
      "Synchronisation à distance chiffrée (relais E2EE iroh)",
      "Permet de synchroniser vos coffres partagés et révocations à distance (en plus du Wi-Fi local). Le relais ne transmet que des paquets QUIC chiffrés de bout en bout, sans jamais pouvoir lire vos données. Effet au prochain déverrouillage.",
      settings.remote_relay_sync !== false,
      async (checked) => {
        await updateSettings({ remote_relay_sync: checked });
        showToast(
          checked
            ? "Relais chiffré E2EE activé (effectif au prochain déverrouillage)."
            : "Mode Wi-Fi local uniquement activé (effectif au prochain déverrouillage).",
        );
      },
    );
    syncGrp.append(syncToggle.wrap);

    const folderSyncCard = el("div", "", "byo-sync-card");
    const folderHead = el("div", "", "byo-sync-head");
    const folderCopy = el("div", "", "byo-sync-copy");
    folderCopy.append(
      el("strong", "Synchronisation par dossier chiffré (BYO Sync)"),
      el(
        "p",
        "Synchronise vos appareils même quand l'un est éteint, via votre propre cloud (iCloud Drive, Google Drive, Dropbox, OneDrive, Syncthing ou NAS). Aucun serveur LocalVault : seuls des fichiers de deltas chiffrés (.lvdelta) sont déposés.",
        "sec-note",
      ),
    );
    folderHead.append(folderCopy);

    const currentFolder = String(settings.sync_folder_path || "").trim();
    const folderStatus = el(
      "div",
      currentFolder ? `Dossier actif : ${currentFolder}` : "Aucun dossier configuré (P2P / Relais uniquement).",
      `byo-sync-status${currentFolder ? " is-active" : ""}`,
    );

    const providerRow = el("div", "", "byo-sync-providers");
    /** @param {string} nextPath @param {string} [label] */
    async function applySyncFolder(nextPath, label) {
      try {
        const res = await api({ cmd: "set_sync_folder", path: nextPath });
        if (nextPath) {
          const ops = Number(res?.applied_ops || 0);
          showToast(
            ops > 0
              ? `Synchro ${label || "dossier"} activée (${ops} mise${ops > 1 ? "s" : ""} à jour importée${ops > 1 ? "s" : ""}).`
              : `Synchro ${label || "dossier"} activée.`,
          );
        } else {
          showToast("Synchronisation par dossier désactivée.");
        }
        await draw();
      } catch (err) {
        showToast(errorMessage(err));
      }
    }

    const pickBtn = el("button", "Choisir un dossier…", "btn btn-secondary");
    pickBtn.type = "button";
    pickBtn.addEventListener("click", async () => {
      try {
        const picked = await api({
          cmd: "pick_sync_folder",
          initial_dir: currentFolder || undefined,
        });
        if (picked?.path) {
          await applySyncFolder(String(picked.path), "dossier personnalisé");
        }
      } catch (err) {
        showToast(errorMessage(err));
      }
    });
    providerRow.append(pickBtn);

    if (currentFolder) {
      const syncNowBtn = el("button", "Synchroniser maintenant", "btn btn-primary");
      syncNowBtn.type = "button";
      syncNowBtn.addEventListener("click", async () => {
        syncNowBtn.disabled = true;
        syncNowBtn.textContent = "Synchronisation…";
        try {
          await api({ cmd: "sync_now" });
          showToast("Synchronisation terminée.");
          await draw();
        } catch (err) {
          showToast(errorMessage(err));
        } finally {
          syncNowBtn.disabled = false;
          syncNowBtn.textContent = "Synchroniser maintenant";
        }
      });

      const disableBtn = el("button", "Désactiver", "btn btn-secondary");
      disableBtn.type = "button";
      disableBtn.addEventListener("click", () => {
        void applySyncFolder("", "");
      });
      providerRow.append(syncNowBtn, disableBtn);
    }

    /** @param {string} folder @param {string} root */
    const isFolderInsideRoot = (folder, root) => {
      const cleanFolder = String(folder || "").replace(/\/+$/, "");
      const cleanRoot = String(root || "").replace(/\/+$/, "");
      if (!cleanFolder || !cleanRoot) return false;
      return cleanFolder === cleanRoot || cleanFolder.startsWith(`${cleanRoot}/`);
    };

    api({ cmd: "detect_cloud_folders" })
      .then((res) => {
        const list = Array.isArray(res?.providers) ? res.providers : [];
        for (const prov of list) {
          const rootDir = String(prov?.root || prov?.path || "").trim();
          if (!rootDir || !prov?.label) continue;
          const label = String(prov.label);
          const isCurrent =
            isFolderInsideRoot(currentFolder, rootDir) || currentFolder === String(prov.path || "");
          const btn = el(
            "button",
            isCurrent ? `✓ ${label}…` : `${label}…`,
            isCurrent ? "btn btn-primary" : "btn btn-secondary",
          );
          btn.type = "button";
          btn.title = isCurrent
            ? `Changer de dossier sur ${label}`
            : `Choisir un dossier sur ${label}`;
          btn.addEventListener("click", async () => {
            try {
              const picked = await api({
                cmd: "pick_sync_folder",
                initial_dir: isCurrent ? currentFolder : rootDir,
                title: `Choisir un dossier sur ${label}`,
              });
              if (picked?.path) {
                await applySyncFolder(String(picked.path), label);
              }
            } catch (err) {
              showToast(errorMessage(err));
            }
          });
          providerRow.insertBefore(btn, pickBtn);
        }
      })
      .catch(() => {});

    folderSyncCard.append(folderHead, folderStatus, providerRow);
    syncGrp.append(folderSyncCard);

    const backupGrp = el("div", "", "setting-group");
    backupGrp.append(
      el("h3", "Sauvegarde chiffrée"),
      el(
        "p",
        "Exporte un fichier .lvbk chiffré avec Argon2id + XChaCha20-Poly1305 dans ~/.localvault/backups/.",
        "section-desc",
      ),
    );
    const pass = document.createElement("input");
    pass.type = "password";
    pass.className = "input";
    pass.placeholder = "Phrase secrète de sauvegarde (8 caractères min.)";
    const err = el("p", "", "gate-error");
    err.hidden = true;
    const exportBtn = el("button", "Exporter une sauvegarde chiffrée", "btn btn-primary");
    exportBtn.type = "button";
    exportBtn.addEventListener("click", async () => {
      err.hidden = true;
      try {
        const res = await api({ cmd: "export_backup", passphrase: pass.value });
        pass.value = "";
        showToast(`Sauvegarde écrite : ${res.path}`);
      } catch (error) {
        err.textContent = errorMessage(error);
        err.hidden = false;
      }
    });
    const row = el("div", "", "actions-row");
    const openExportModalBtn = el("button", "Assistant d'exportation (.lvbk / .csv)…", "btn btn-secondary");
    openExportModalBtn.type = "button";
    openExportModalBtn.addEventListener("click", () => {
      openExportModal();
    });
    row.append(exportBtn, openExportModalBtn);
    backupGrp.append(pass, err, row);

    const toolsGrp = el("div", "", "setting-group");
    toolsGrp.append(el("h3", "Appareils, récupération et import"));
    const toolsRow = el("div", "", "actions-row");
    const pairBtn = el("button", "Configurer un autre appareil…", "btn btn-secondary btn-sm");
    pairBtn.type = "button";
    pairBtn.addEventListener("click", () => {
      openPairDeviceModal().catch(() => {});
    });
    const recBtn = el("button", "Code de récupération…", "btn btn-secondary btn-sm");
    recBtn.type = "button";
    recBtn.addEventListener("click", () => {
      settingsOpen = false;
      recoveryModalOpen = true;
      draw().catch(() => {});
    });
    const impBtn = el("button", "Importer des mots de passe…", "btn btn-secondary btn-sm");
    impBtn.type = "button";
    impBtn.addEventListener("click", () => {
      settingsOpen = false;
      activeView = "import";
      draw().catch(() => {});
    });
    toolsRow.append(pairBtn, recBtn, impBtn);
    toolsGrp.append(toolsRow);

    const pathGrp = el("div", "", "setting-group");
    pathGrp.append(
      el("h3", "Base locale"),
      el("pre", status.path || "~/.localvault/vault.db", "code-block"),
    );
    pane.append(
      syncGrp,
      el("div", "", "sec-divider"),
      backupGrp,
      el("div", "", "sec-divider"),
      toolsGrp,
      el("div", "", "sec-divider"),
      pathGrp,
    );
    return;
  }

  /* About */
  const about = el("div", "", "about-hero");
  const emblem = el("div", "", "gate-emblem");
  emblem.append(icon(ICONS.lock, 26));
  const updateRow = el("div", "", "about-update-row");
  if (availableUpdate && availableUpdate.version) {
    const installNowBtn = el(
      "button",
      `Installer LocalVault ${availableUpdate.version} et relancer`,
      "btn btn-primary",
    );
    installNowBtn.type = "button";
    installNowBtn.disabled = updateInProgress;
    installNowBtn.addEventListener("click", () => {
      void startUpdateInstall();
    });
    updateRow.append(installNowBtn);
  }
  const checkUpdateBtn = el("button", "Rechercher des mises à jour", "btn btn-secondary");
  checkUpdateBtn.type = "button";
  checkUpdateBtn.addEventListener("click", async () => {
    checkUpdateBtn.disabled = true;
    checkUpdateBtn.textContent = "Vérification…";
    try {
      await checkForUpdates({ manual: true, currentVersion: status.version || "" });
    } finally {
      checkUpdateBtn.disabled = false;
      checkUpdateBtn.textContent = "Rechercher des mises à jour";
    }
  });
  const openWelcomeBtn = el("button", "Écran de bienvenue & Visite guidée", "btn btn-ghost");
  openWelcomeBtn.type = "button";
  openWelcomeBtn.addEventListener("click", () => {
    settingsOpen = false;
    welcomeModalState = {
      accountName: (status.settings || currentSettings || {}).profile_name || "LocalVault",
      qrMode: "download",
      showBrowsers: false,
    };
    draw().catch(() => {});
  });
  updateRow.append(checkUpdateBtn, openWelcomeBtn);

  const brandCard = el("div", "", "about-soflution-card");
  const brandHead = el("div", "", "about-soflution-head");
  const brandLogo = document.createElement("img");
  brandLogo.src = "soflution-logo.png";
  brandLogo.alt = "Soflution";
  brandLogo.className = "about-soflution-logo";
  const brandMeta = el("div", "", "about-soflution-meta");
  const brandTitle = el("div", "", "about-soflution-title");
  brandTitle.append(
    el("span", "Conçu par ", "about-soflution-by"),
    el("strong", "Soflution"),
  );
  brandMeta.append(
    brandTitle,
    el("div", "Structure. Products. Execution.", "about-soflution-tagline"),
  );
  brandHead.append(brandLogo, brandMeta);

  const brandLinks = el("div", "", "about-soflution-links");
  const soflutionLinks = [
    { label: "soflution.com", url: "https://soflution.com", ic: ICONS.globe, filled: false },
    {
      label: "X · @Soflutionltd",
      url: "https://x.com/Soflutionltd",
      ic: "M18.244 2.25h3.308l-7.227 8.26 8.502 11.24H16.17l-5.214-6.817L4.99 21.75H1.68l7.73-8.835L1.254 2.25H8.08l4.713 6.231zm-1.161 17.52h1.833L7.084 4.126H5.117z",
      filled: true,
    },
    {
      label: "GitHub",
      url: "https://github.com/Soflutionltd",
      ic: "M12 2a10 10 0 0 0-3.16 19.49c.5.09.68-.22.68-.48v-1.7c-2.78.6-3.37-1.18-3.37-1.18-.45-1.16-1.11-1.47-1.11-1.47-.91-.62.07-.61.07-.61 1 .07 1.53 1.03 1.53 1.03.9 1.53 2.35 1.09 2.92.83.09-.65.35-1.09.63-1.34-2.22-.25-4.55-1.11-4.55-4.95 0-1.09.39-1.99 1.03-2.69-.1-.25-.45-1.27.1-2.65 0 0 .84-.27 2.75 1.02a9.56 9.56 0 0 1 5 0c1.91-1.29 2.75-1.02 2.75-1.02.55 1.38.2 2.4.1 2.65.64.7 1.03 1.6 1.03 2.69 0 3.85-2.34 4.7-4.57 4.95.36.31.68.92.68 1.85v2.74c0 .27.18.58.69.48A10 10 0 0 0 12 2z",
      filled: true,
    },
  ];
  for (const item of soflutionLinks) {
    const linkBtn = el("button", "", "about-soflution-link");
    linkBtn.type = "button";
    linkBtn.title = item.url;
    const svg = icon(item.ic, 14);
    if (item.filled) {
      svg.setAttribute("fill", "currentColor");
      svg.setAttribute("stroke", "none");
    }
    linkBtn.append(svg, el("span", item.label));
    linkBtn.addEventListener("click", async () => {
      try {
        await api({ cmd: "open_external_url", url: item.url });
      } catch (err) {
        showToast(err instanceof Error ? err.message : String(err));
      }
    });
    brandLinks.append(linkBtn);
  }

  brandCard.append(brandHead, brandLinks);

  about.append(
    emblem,
    el("h2", "LocalVault", "gate-title"),
    el("p", `LocalVault · version ${status.version || "0.1.0"}`, "detail-sub"),
    el(
      "p",
      "Gestionnaire de mots de passe chiffré de bout en bout écrit en Rust. Zéro compte, zéro serveur central. Licence source-available PolyForm Shield 1.0.0.",
      "section-desc",
    ),
    updateRow,
    brandCard,
  );
  pane.append(about);
}

/** @param {any} status */
function drawSecurityOnboardingModal(status) {
  const st = securityOnboardingState;
  if (!st) return;

  const targetAccountId = st.accountId || undefined;
  const accountLabel = st.accountName ? ` (${st.accountName})` : "";

  const backdrop = el("div", "", "modal-backdrop");
  const modal = el("div", "", "recovery-modal security-onboarding-modal");
  modal.addEventListener("click", (event) => event.stopPropagation());

  const stepsBar = el("div", "", "onboarding-steps");
  stepsBar.append(
    el("span", "1. Compte ✓", "onboarding-step is-done"),
    el("span", "2. Kit d'urgence", `onboarding-step${st.step === 2 ? " is-active" : " is-done"}`),
    el("span", "3. Dossier Drive", `onboarding-step${st.step === 3 ? " is-active" : ""}`),
  );
  modal.append(stepsBar);

  if (st.step === 2) {
    modal.append(
      el("h2", `Téléchargez votre Kit d'urgence PDF${accountLabel}`, "detail-title"),
      el(
        "p",
        "Votre coffre est créé et chiffré. Voici sa clé de récupération 160 bits unique : imprimez le PDF ou rangez-le hors de cet ordinateur. Il permet de débloquer ce compte si vous oubliez son mot de passe, ou de restaurer ses données après un vol.",
        "sec-note",
      ),
      el("div", st.recoveryCode, "recovery-code-box"),
    );

    const downloadRow = el("div", "", "actions-row");
    const dlBtn = el(
      "button",
      st.kitDownloaded ? "Télécharger à nouveau (.pdf)" : "Télécharger mon Kit d'urgence (.pdf)",
      "btn btn-primary",
    );
    dlBtn.type = "button";
    dlBtn.addEventListener("click", async () => {
      dlBtn.disabled = true;
      try {
        const res = await api({
          cmd: "export_emergency_kit",
          account_id: targetAccountId,
          recovery_code: st.recoveryCode,
        });
        if (!res?.cancelled && res?.path) {
          st.kitDownloaded = true;
          st.kitPath = String(res.path);
          st.confirmed = true;
          showToast(`Kit d'urgence PDF enregistré : ${st.kitPath}`);
          await draw();
        }
      } catch (err) {
        const msg = errorMessage(err);
        if (!msg.includes("annul")) showToast(msg);
      } finally {
        dlBtn.disabled = false;
      }
    });

    const copyBtn = el("button", "Copier le code", "btn btn-secondary");
    copyBtn.type = "button";
    copyBtn.addEventListener("click", async () => {
      await api({ cmd: "copy", text: st.recoveryCode });
      copiedToast("Clé de récupération");
    });
    downloadRow.append(dlBtn, copyBtn);
    modal.append(downloadRow);

    if (st.kitDownloaded && st.kitPath) {
      modal.append(
        el("p", `PDF enregistré : ${st.kitPath}`, "pwd-match-hint is-match"),
      );
    }

    modal.append(
      el(
        "p",
        "Conseil de sécurité : imprimez le document ou déplacez-le sur une clé USB ou un coffre physique, puis supprimez la copie du dossier Téléchargements.",
        "field-hint",
      ),
    );

    const confirmLabel = document.createElement("label");
    confirmLabel.className = "sec-check onboarding-confirm-check";
    const confirmInput = document.createElement("input");
    confirmInput.type = "checkbox";
    confirmInput.checked = st.confirmed;
    const nextBtn = el("button", "Continuer vers le dossier Drive →", "btn btn-primary");
    nextBtn.type = "button";
    nextBtn.disabled = !st.confirmed;

    confirmInput.addEventListener("change", () => {
      st.confirmed = confirmInput.checked;
      nextBtn.disabled = !st.confirmed;
    });
    confirmLabel.append(
      confirmInput,
      el("span", "J'ai téléchargé ou noté mon Kit d'urgence en lieu sûr"),
    );
    modal.append(confirmLabel);

    const foot = el("div", "", "onboarding-foot");
    const laterBtn = el("button", "Plus tard", "btn btn-ghost btn-sm");
    laterBtn.type = "button";
    laterBtn.addEventListener("click", () => {
      st.step = 3;
      draw().catch(() => {});
    });
    nextBtn.addEventListener("click", () => {
      st.step = 3;
      draw().catch(() => {});
    });
    foot.append(laterBtn, nextBtn);
    modal.append(foot);
  } else {
    modal.append(
      el("h2", `Choisissez le dossier Drive de ce compte${accountLabel}`, "detail-title"),
      el(
        "p",
        "Sélectionnez un dossier synchronisé (Google Drive, iCloud Drive, Dropbox, OneDrive) ou une clé USB dédié à ce compte. LocalVault y dépose ses sauvegardes chiffrées (.lvbk) et ses deltas chiffrés (.lvdelta) sans toucher à vos autres comptes.",
        "sec-note",
      ),
    );

    if (st.accountId) {
      modal.append(
        el(
          "p",
          "Partage à distance : vos collaborateurs peuvent rejoindre ce compte sur leur propre connexion internet via « Configurer un autre appareil / Rejoindre un compte partagé » (relais P2P chiffré actif par défaut) et partager le même dossier Drive pour la synchro hors ligne.",
          "field-hint",
        ),
      );
    }

    const folderList = el("div", "", "onboarding-folder-list");
    const folderNote = el("p", "Recherche de vos dossiers synchronisés…", "field-hint");
    folderList.append(folderNote);
    modal.append(folderList);

    const statusLine = el("p", "", "pwd-match-hint is-match");
    statusLine.hidden = !st.backupFolder;
    if (st.backupFolder) {
      statusLine.textContent = `Dossier actif pour ce compte : ${st.backupFolder}`;
    }
    modal.append(statusLine);

    /** @param {string} folderPath */
    async function activateBackupFolder(folderPath) {
      const clean = String(folderPath || "").trim();
      if (!clean) return;
      await api({
        cmd: "set_sync_folder",
        path: clean,
        account_id: targetAccountId,
      });
      await api({
        cmd: "run_auto_backup",
        account_id: targetAccountId,
      }).catch(() => {});
      st.backupFolder = clean;
      showToast("Dossier de sauvegarde et synchro activé pour ce compte !");
      await draw();
    }

    api({ cmd: "detect_cloud_folders" })
      .then((res) => {
        const providers = Array.isArray(res?.providers) ? res.providers : [];
        folderList.replaceChildren();
        for (const prov of providers) {
          const rootDir = String(prov?.root || prov?.path || "").trim();
          if (!rootDir || !prov?.label) continue;
          const label = String(prov.label);
          const isChosen =
            Boolean(st.backupFolder) &&
            (st.backupFolder === rootDir || st.backupFolder.startsWith(`${rootDir}/`));
          const btn = el(
            "button",
            isChosen ? `✓ ${label}…` : `${label}…`,
            `btn ${isChosen ? "btn-primary" : "btn-secondary"} btn-sm`,
          );
          btn.type = "button";
          btn.addEventListener("click", async () => {
            btn.disabled = true;
            try {
              const picked = await api({
                cmd: "pick_sync_folder",
                initial_dir: rootDir,
                title: `Choisir un dossier sur ${label}${accountLabel}`,
              });
              if (picked?.path) {
                await activateBackupFolder(String(picked.path));
              }
            } catch (err) {
              const msg = errorMessage(err);
              if (!msg.includes("annul")) showToast(msg);
            } finally {
              btn.disabled = false;
            }
          });
          folderList.append(btn);
        }
        const customBtn = el("button", "Choisir un autre dossier / clé USB…", "btn btn-ghost btn-sm");
        customBtn.type = "button";
        customBtn.addEventListener("click", async () => {
          try {
            const picked = await api({
              cmd: "pick_sync_folder",
              title: `Choisir un dossier pour ce compte${accountLabel}`,
            });
            if (picked?.path) {
              await activateBackupFolder(String(picked.path));
            }
          } catch (err) {
            const msg = errorMessage(err);
            if (!msg.includes("annul")) showToast(msg);
          }
        });
        folderList.append(customBtn);
      })
      .catch(() => {
        folderList.replaceChildren(
          el("p", "Vous pourrez choisir un dossier à tout moment dans Réglages > Sauvegarde.", "field-hint"),
        );
      });

    const foot = el("div", "", "onboarding-foot");
    const backBtn = el("button", "← Retour au Kit", "btn btn-ghost btn-sm");
    backBtn.type = "button";
    backBtn.addEventListener("click", () => {
      st.step = 2;
      draw().catch(() => {});
    });
    const finishBtn = el(
      "button",
      st.accountId ? "Terminer et ouvrir le compte" : "Ouvrir mon coffre",
      "btn btn-primary",
    );
    finishBtn.type = "button";
    finishBtn.addEventListener("click", () => {
      const createdSecondary = Boolean(st.accountId);
      const tourAccountName =
        st.accountName ||
        (status.settings || currentSettings || {}).profile_name ||
        "LocalVault";
      // Wipe recovery code from UI memory
      securityOnboardingState = null;
      navSection = "all";
      selectedVault = "";
      selectedItem = "";
      activeView = "item";
      welcomeModalState = { accountName: tourAccountName, qrMode: "download", showBrowsers: false };
      if (!createdSecondary) {
        const emailPresent = Boolean((status.settings || currentSettings || {}).profile_email);
        if (!emailPresent) {
          ownerOnboardingOpen = true;
        }
      }
      draw().catch(() => {});
    });
    foot.append(backBtn, finishBtn);
    modal.append(foot);
  }

  backdrop.append(modal);
  app?.append(backdrop);
}

/**
 * Écran d'accueil post-création : logo LocalVault, 100 % Rust / chiffrement local,
 * QR code mobile (téléchargement + appairage), extension navigateur, footer Soflution,
 * et bouton OK qui lance la visite guidée interactive.
 * @param {any} status
 */
function drawWelcomeOnboardingModal(status) {
  const st = welcomeModalState;
  if (!st || !app) return;

  const mobileReleasesUrl = "https://github.com/Soflutionltd/localvault/releases/latest";

  const backdrop = el("div", "", "modal-backdrop");
  const modal = el("div", "", "welcome-modal");
  modal.setAttribute("role", "dialog");
  modal.setAttribute("aria-modal", "true");
  modal.setAttribute("aria-label", "Bienvenue sur LocalVault");
  modal.addEventListener("click", (event) => event.stopPropagation());

  // Hero header: emblem + title + "100 % Rust · Chiffrement local"
  const hero = el("div", "", "welcome-hero");
  const emblem = el("div", "", "gate-emblem welcome-emblem");
  emblem.append(icon(ICONS.lock, 26));
  const titleWrap = el("div", "", "welcome-title-wrap");
  const titleRow = el("div", "", "welcome-title-row");
  titleRow.append(
    el("h2", "Bienvenue sur LocalVault", "welcome-title"),
    el("span", "100 % Rust · Chiffrement local", "welcome-rust-pill"),
  );
  titleWrap.append(
    titleRow,
    el(
      "p",
      "Vos mots de passe, passkeys et codes 2FA restent chiffrés localement sur vos appareils, sans serveur central ni abonnement.",
      "welcome-sub",
    ),
  );
  hero.append(emblem, titleWrap);

  // 2-column setup grid: Mobile QR + Browser Extension
  const grid = el("div", "", "welcome-grid");

  // Left card: Mobile App QR code (Download or Pair account)
  const mobileCard = el("div", "", "welcome-card");
  const mobileHead = el("div", "", "welcome-card-head");
  mobileHead.append(el("h3", "Application mobile (iOS & Android)"));
  const qrTabs = el("div", "", "welcome-qr-tabs");
  const dlTab = el("button", "Télécharger", `welcome-qr-tab${st.qrMode === "download" ? " is-active" : ""}`);
  dlTab.type = "button";
  const pairTab = el("button", "Appairer cet appareil", `welcome-qr-tab${st.qrMode === "pair" ? " is-active" : ""}`);
  pairTab.type = "button";
  dlTab.addEventListener("click", () => {
    st.qrMode = "download";
    draw().catch(() => {});
  });
  pairTab.addEventListener("click", () => {
    st.qrMode = "pair";
    draw().catch(() => {});
  });
  qrTabs.append(dlTab, pairTab);

  const qrBox = el("div", "", "welcome-qr-box");
  qrBox.append(el("span", "Chargement du QR…", "welcome-qr-loading"));
  const qrCaption = el(
    "p",
    st.qrMode === "download"
      ? "Scannez pour télécharger LocalVault sur iPhone ou Android (GitHub Releases)."
      : "Déjà installé sur iPhone ? Scannez ce QR dans LocalVault Mobile > S'identifier.",
    "welcome-card-desc",
  );

  mobileCard.append(mobileHead, qrTabs, qrBox, qrCaption);

  (async () => {
    try {
      if (st.qrMode === "download") {
        const res = await api({ cmd: "qr_svg", payload: mobileReleasesUrl });
        if (qrBox.isConnected && res?.svg) {
          qrBox.innerHTML = res.svg;
        }
      } else {
        const res = await loadPairingQr("", false);
        if (qrBox.isConnected && !res) {
          const unlockBtn = el("button", "Afficher le QR", "btn btn-secondary btn-sm");
          unlockBtn.type = "button";
          unlockBtn.addEventListener("click", async () => {
            try {
              const unlocked = await loadPairingQr("", true);
              if (qrBox.isConnected && unlocked?.svg) qrBox.innerHTML = unlocked.svg;
            } catch (err) {
              showToast(errorMessage(err));
            }
          });
          qrBox.replaceChildren(unlockBtn);
        } else if (qrBox.isConnected && res?.svg) {
          qrBox.innerHTML = res.svg;
        }
      }
    } catch (_) {
      if (qrBox.isConnected) {
        qrBox.textContent = "QR indisponible";
      }
    }
  })();

  // Right card: Browser Extension picker
  const extCard = el("div", "", "welcome-card");
  extCard.append(
    el("h3", "Extension navigateur"),
    el(
      "p",
      "Remplissage automatique des mots de passe, passkeys et codes 2FA dans Chrome, Brave et Edge, et dans Safari par le remplissage automatique de macOS.",
      "welcome-card-desc",
    ),
  );

  const openBrowserPickerBtn = el(
    "button",
    st.showBrowsers ? "Masquer les navigateurs" : "Installer l'extension navigateur",
    "btn btn-secondary welcome-ext-btn",
  );
  openBrowserPickerBtn.type = "button";
  openBrowserPickerBtn.addEventListener("click", () => {
    st.showBrowsers = !st.showBrowsers;
    draw().catch(() => {});
  });
  extCard.append(openBrowserPickerBtn);

  if (st.showBrowsers) {
    const browserList = el("div", "", "welcome-browser-list");
    const browsers = [
      {
        name: "Google Chrome",
        badge: "Chrome Web Store",
        actionLabel: "Installer",
        onClick: () => {
          api({ cmd: "open_external_url", url: CHROME_WEB_STORE_URL }).catch((err) => showToast(errorMessage(err)));
        },
      },
      {
        name: "Brave",
        badge: "Chrome Web Store",
        actionLabel: "Installer",
        onClick: () => {
          api({ cmd: "open_external_url", url: CHROME_WEB_STORE_URL }).catch((err) => showToast(errorMessage(err)));
        },
      },
      {
        name: "Safari (macOS)",
        badge: "Remplissage natif",
        actionLabel: "Activer",
        onClick: async () => {
          try {
            if (status.macos_autofill_available) {
              await api({ cmd: "open_macos_autofill_settings" });
            } else {
              welcomeModalState = null;
              settingsTab = "browser";
              settingsOpen = true;
              await draw();
            }
          } catch (err) {
            showToast(errorMessage(err));
          }
        },
      },
      {
        name: "Microsoft Edge",
        badge: "Chrome Web Store",
        actionLabel: "Installer",
        onClick: () => {
          api({ cmd: "open_external_url", url: CHROME_WEB_STORE_URL }).catch((err) => showToast(errorMessage(err)));
        },
      },
    ];
    for (const b of browsers) {
      const row = el("div", "", "welcome-browser-row");
      const info = el("div", "", "welcome-browser-info");
      info.append(el("strong", b.name), el("span", b.badge, "welcome-browser-badge"));
      const btn = el("button", b.actionLabel, "btn btn-ghost btn-sm");
      btn.type = "button";
      btn.addEventListener("click", b.onClick);
      row.append(info, btn);
      browserList.append(row);
    }
    extCard.append(browserList);
  } else {
    const extHint = el(
      "div",
      "Communication locale chiffrée via Native Messaging · aucun serveur HTTP.",
      "welcome-ext-hint",
    );
    const defaultBtn = el("button", "Définir par défaut (Mac / Windows / Navigateurs)", "btn btn-ghost btn-sm");
    defaultBtn.type = "button";
    defaultBtn.addEventListener("click", () => {
      welcomeModalState = null;
      openDefaultManagerModal();
    });
    extCard.append(extHint, defaultBtn);
  }

  grid.append(mobileCard, extCard);

  // Footer: Soflution brand links on left + "OK" button on right
  const foot = el("div", "", "welcome-foot");

  const brandWrap = el("div", "", "welcome-soflution");
  const brandLogo = document.createElement("img");
  brandLogo.src = "soflution-logo.png";
  brandLogo.alt = "Soflution";
  brandLogo.className = "welcome-soflution-logo";
  const brandCopy = el("div", "", "welcome-soflution-copy");
  brandCopy.append(el("span", "Conçu par Soflution", "welcome-soflution-label"));
  const linksRow = el("div", "", "welcome-soflution-links");
  for (const link of [
    { label: "GitHub", url: "https://github.com/Soflutionltd/localvault" },
    { label: "X · @Soflutionltd", url: "https://x.com/Soflutionltd" },
    { label: "soflution.com", url: "https://soflution.com" },
  ]) {
    const aBtn = el("button", link.label, "welcome-link-btn");
    aBtn.type = "button";
    aBtn.addEventListener("click", async () => {
      try {
        await api({ cmd: "open_external_url", url: link.url });
      } catch (err) {
        showToast(errorMessage(err));
      }
    });
    linksRow.append(aBtn);
  }
  brandCopy.append(linksRow);
  brandWrap.append(brandLogo, brandCopy);

  const okBtn = el("button", "OK", "btn btn-primary");
  okBtn.type = "button";
  okBtn.addEventListener("click", () => {
    const accName = st.accountName || "votre compte";
    welcomeModalState = null;
    welcomeTourState = { accountName: accName, stepIndex: 0 };
    draw().catch(() => {});
  });

  foot.append(brandWrap, okBtn);

  modal.append(hero, grid, foot);
  backdrop.append(modal);
  app.append(backdrop);
}

const DEFAULT_MANAGER_BANNER_KEY = "lv_default_mgr_banner_dismissed";

function isDefaultManagerBannerDismissed() {
  try {
    return localStorage.getItem(DEFAULT_MANAGER_BANNER_KEY) === "1";
  } catch {
    return false;
  }
}

function dismissDefaultManagerBanner() {
  try {
    localStorage.setItem(DEFAULT_MANAGER_BANNER_KEY, "1");
  } catch {}
}

/** @param {any} env */
function defaultManagerHasRecommendations(env) {
  if (!env) return false;
  const apps = Array.isArray(env.competing_apps) ? env.competing_apps.length : 0;
  const activeExt = Number(env.active_competing_extensions_count || 0);
  const builtin = Number(env.browsers_with_builtin_enabled_count || 0);
  return apps > 0 || activeExt > 0 || builtin > 0;
}

/** @param {any} env */
function buildDefaultManagerSummaryText(env) {
  if (!env) {
    return "Définissez LocalVault comme remplissage par défaut sur cet ordinateur et désactivez les anciens gestionnaires (1Password, mots de passe intégrés des navigateurs, etc.).";
  }
  const parts = [];
  const apps = Array.isArray(env.competing_apps) ? env.competing_apps : [];
  if (apps.length > 0) {
    const names = apps.slice(0, 3).map((/** @type {any} */ a) => a.name).join(", ");
    parts.push(`${apps.length} ancien(s) gestionnaire(s) détecté(s) (${names})`);
  }
  const activeExt = Number(env.active_competing_extensions_count || 0);
  if (activeExt > 0) {
    parts.push(`${activeExt} extension(s) concurrente(s) active(s) dans vos navigateurs`);
  }
  const builtin = Number(env.browsers_with_builtin_enabled_count || 0);
  if (builtin > 0) {
    parts.push(`gestionnaire intégré encore actif dans ${builtin} navigateur(s)`);
  }
  if (!parts.length) {
    return "Aucun conflit détecté dans vos navigateurs ou applications. Vous pouvez vérifier à tout moment vos réglages système et navigateurs ici.";
  }
  return `${parts.join(" · ")}.`;
}

/** @param {boolean} [force] */
async function refreshDefaultManagerEnv(force = false) {
  if (defaultManagerEnvLoading) return defaultManagerEnv;
  if (defaultManagerEnv && !force) return defaultManagerEnv;
  defaultManagerEnvLoading = true;
  try {
    defaultManagerEnv = await api({ cmd: "inspect_default_manager_environment" });
  } catch {
    defaultManagerEnv = null;
  } finally {
    defaultManagerEnvLoading = false;
  }
  return defaultManagerEnv;
}

function openDefaultManagerModal() {
  defaultManagerModalOpen = true;
  draw().catch(() => {});
  refreshDefaultManagerEnv(true)
    .then(() => {
      if (defaultManagerModalOpen) draw().catch(() => {});
    })
    .catch(() => {});
}

/** @param {any} env */
function buildDefaultManagerQuickBanner(env) {
  const card = el("div", "", "dm-quick-banner");
  const head = el("div", "", "dm-quick-head");
  const copy = el("div");
  copy.append(
    el("div", "Définir LocalVault par défaut", "dm-quick-title"),
    el("div", buildDefaultManagerSummaryText(env), "dm-quick-desc"),
  );
  const closeBtn = el("button", "×", "dm-quick-dismiss");
  closeBtn.type = "button";
  closeBtn.title = "Masquer";
  closeBtn.setAttribute("aria-label", "Masquer");
  closeBtn.addEventListener("click", () => {
    dismissDefaultManagerBanner();
    card.remove();
  });
  head.append(copy, closeBtn);

  const actions = el("div", "", "dm-quick-actions");
  const btn = el("button", "Configurer", "btn btn-primary btn-sm");
  btn.type = "button";
  btn.addEventListener("click", () => openDefaultManagerModal());
  actions.append(btn);

  card.append(head, actions);
  return card;
}

/** @param {any} status */
function drawDefaultManagerModal(status) {
  if (!app) return;
  const backdrop = el("div", "", "modal-backdrop");
  backdrop.addEventListener("click", (event) => {
    if (event.target === backdrop) {
      defaultManagerModalOpen = false;
      draw().catch(() => {});
    }
  });

  const modal = el("div", "", "modal dm-modal");
  const head = el("div", "", "modal-head");
  head.append(el("h2", "Définir LocalVault par défaut"));
  const headActions = el("div", "", "dm-row-actions");
  const refreshBtn = el(
    "button",
    defaultManagerEnvLoading ? "Analyse…" : "Actualiser",
    "btn btn-secondary btn-sm",
  );
  refreshBtn.type = "button";
  refreshBtn.disabled = defaultManagerEnvLoading;
  refreshBtn.addEventListener("click", async () => {
    await refreshDefaultManagerEnv(true);
    await draw();
  });
  const closeBtn = el("button", "×", "btn btn-ghost btn-sm");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.addEventListener("click", () => {
    defaultManagerModalOpen = false;
    draw().catch(() => {});
  });
  headActions.append(refreshBtn, closeBtn);
  head.append(headActions);

  const body = el("div", "", "dm-body");
  const env = defaultManagerEnv;
  const platform = env?.platform || (status?.macos_autofill_available ? "macos" : "macos");

  // Step 1: System AutoFill (macOS / Windows)
  const step1 = el("section", "", "dm-step");
  const s1Head = el("div", "", "dm-step-head");
  s1Head.append(
    el("span", "1", "dm-step-num"),
    el(
      "div",
      platform === "windows"
        ? "Remplissage système et clés d'accès Windows"
        : platform === "macos"
          ? "Remplissage automatique système macOS"
          : "Remplissage automatique système",
      "dm-step-title",
    ),
  );
  step1.append(s1Head);
  if (platform === "macos") {
    step1.append(
      el(
        "p",
        "Ouvrez Réglages Système > Général > Remplissage automatique et mots de passe : activez LocalVault, puis décochez Mots de passe Apple et votre ancien gestionnaire (ex. 1Password).",
        "dm-step-desc",
      ),
    );
    const row = el("div", "", "actions-row");
    const openSysBtn = el("button", "Ouvrir Réglages Système", "btn btn-primary");
    openSysBtn.type = "button";
    openSysBtn.addEventListener("click", async () => {
      try {
        await api({ cmd: "open_default_manager_target", action: "open_system_autofill" });
      } catch (err) {
        showToast(errorMessage(err));
      }
    });
    row.append(openSysBtn);
    if (status?.macos_autofill_available) {
      const syncBtn = el("button", "Synchroniser mes identifiants", "btn btn-secondary");
      syncBtn.type = "button";
      syncBtn.addEventListener("click", async () => {
        try {
          const res = await api({ cmd: "sync_macos_autofill" });
          showToast(`${res?.synced || 0} identifiant(s) et clé(s) d'accès synchronisé(s).`);
        } catch (err) {
          showToast(errorMessage(err));
        }
      });
      row.append(syncBtn);
    }
    step1.append(row);
  } else if (platform === "windows") {
    step1.append(
      el(
        "p",
        "Dans Windows 11, ouvrez Paramètres > Comptes > Clés d'accès pour choisir votre gestionnaire par défaut. Pour les mots de passe classiques dans les navigateurs, passez à l'étape 2 ci-dessous.",
        "dm-step-desc",
      ),
    );
    const row = el("div", "", "actions-row");
    const openWinBtn = el("button", "Ouvrir Paramètres Clés d'accès", "btn btn-primary");
    openWinBtn.type = "button";
    openWinBtn.addEventListener("click", async () => {
      try {
        await api({ cmd: "open_default_manager_target", action: "open_system_autofill" });
      } catch (err) {
        showToast(errorMessage(err));
      }
    });
    row.append(openWinBtn);
    step1.append(row);
  } else {
    step1.append(
      el(
        "p",
        "Sur Linux, le remplissage automatique est géré directement par l'extension navigateur (étape 2 ci-dessous).",
        "dm-step-desc",
      ),
    );
  }
  body.append(step1);

  // Step 2: Browsers (disable built-in password manager & competing extensions)
  const step2 = el("section", "", "dm-step");
  const s2Head = el("div", "", "dm-step-head");
  s2Head.append(
    el("span", "2", "dm-step-num"),
    el("div", "Navigateurs : couper les anciens gestionnaires", "dm-step-title"),
  );
  step2.append(
    s2Head,
    el(
      "p",
      "Dans chaque navigateur, désactivez ou supprimez l'ancienne extension (1Password, Bitwarden…) et coupez l'enregistrement intégré du navigateur. L'extension LocalVault coupe automatiquement le gestionnaire intégré dès qu'elle est seule active.",
      "dm-step-desc",
    ),
  );

  const browsers = Array.isArray(env?.browsers) ? env.browsers : [];
  if (defaultManagerEnvLoading && !env) {
    step2.append(el("p", "Analyse des navigateurs installés…", "dm-step-desc"));
  } else if (!browsers.length) {
    step2.append(el("p", "Aucun navigateur Chromium ou Firefox détecté.", "dm-step-desc"));
  } else {
    const bList = el("div", "", "dm-list");
    for (const browser of browsers) {
      const row = el("div", "", "dm-row");
      const info = el("div", "", "dm-row-info");
      info.append(el("div", browser.name, "dm-row-name"));
      const pills = el("div", "", "dm-pills");
      const activeCompeting = (browser.competing_extensions || []).filter(
        (/** @type {any} */ e) => e.enabled,
      );
      for (const extItem of activeCompeting) {
        const profSuffix =
          extItem.profile && extItem.profile !== "Default" ? ` (${extItem.profile})` : "";
        pills.append(el("span", `${extItem.name} actif${profSuffix}`, "dm-pill dm-pill-warn"));
      }
      if (browser.built_in_password_manager_enabled === true) {
        pills.append(el("span", "Mots de passe intégrés actifs", "dm-pill dm-pill-warn"));
      } else if (browser.built_in_password_manager_enabled === false) {
        pills.append(el("span", "Mots de passe intégrés coupés", "dm-pill dm-pill-ok"));
      }
      if (browser.localvault_installed) {
        pills.append(el("span", "LocalVault installé", "dm-pill dm-pill-ok"));
      }
      if (!pills.childElementCount) {
        pills.append(el("span", "Aucun conflit détecté", "dm-pill dm-pill-muted"));
      }
      info.append(pills);

      const acts = el("div", "", "dm-row-actions");
      const extBtn = el("button", "Extensions", "btn btn-secondary btn-sm");
      extBtn.type = "button";
      extBtn.addEventListener("click", async () => {
        try {
          const res = await api({
            cmd: "open_default_manager_target",
            action: "open_browser_extensions",
            target: browser.id,
          });
          showToast(
            `${browser.name} ouvert · ${res?.url || browser.extensions_url} copié dans le presse-papiers (collez dans la barre d'adresse si besoin).`,
          );
        } catch (err) {
          showToast(errorMessage(err));
        }
      });
      const pwdBtn = el("button", "Mots de passe", "btn btn-ghost btn-sm");
      pwdBtn.type = "button";
      pwdBtn.addEventListener("click", async () => {
        try {
          const res = await api({
            cmd: "open_default_manager_target",
            action: "open_browser_passwords",
            target: browser.id,
          });
          showToast(
            `${browser.name} ouvert · ${res?.url || browser.passwords_url} copié dans le presse-papiers.`,
          );
        } catch (err) {
          showToast(errorMessage(err));
        }
      });
      acts.append(extBtn, pwdBtn);
      row.append(info, acts);
      bList.append(row);
    }
    step2.append(bList);
  }
  body.append(step2);

  // Step 3: Uninstall competing desktop apps (after import)
  const step3 = el("section", "", "dm-step");
  const s3Head = el("div", "", "dm-step-head");
  s3Head.append(
    el("span", "3", "dm-step-num"),
    el("div", "Supprimer votre ancien gestionnaire (après import)", "dm-step-title"),
  );
  step3.append(s3Head);

  const competingApps = Array.isArray(env?.competing_apps) ? env.competing_apps : [];
  if (!competingApps.length) {
    step3.append(
      el(
        "p",
        "Aucun autre gestionnaire de mots de passe (1Password, Bitwarden, Dashlane, LastPass…) détecté sur cet ordinateur.",
        "dm-step-desc",
      ),
    );
  } else {
    const warn = el("div", "", "dm-warning-box");
    warn.append(
      el(
        "span",
        "Ne supprimez votre ancien outil qu'après avoir importé tous vos coffres dans LocalVault.",
      ),
    );
    const goImportBtn = el("button", "Ouvrir l'import", "btn btn-secondary btn-sm");
    goImportBtn.type = "button";
    goImportBtn.addEventListener("click", () => {
      defaultManagerModalOpen = false;
      settingsOpen = false;
      activeView = "import";
      draw().catch(() => {});
    });
    warn.append(goImportBtn);
    step3.append(warn);

    const aList = el("div", "", "dm-list");
    for (const oldApp of competingApps) {
      const row = el("div", "", "dm-row");
      const info = el("div", "", "dm-row-info");
      info.append(
        el("div", oldApp.name, "dm-row-name"),
        el("div", oldApp.path, "dm-row-sub"),
      );
      const actBtn = el(
        "button",
        platform === "windows" ? "Désinstaller dans Windows" : "Afficher dans le Finder",
        "btn btn-secondary btn-sm",
      );
      actBtn.type = "button";
      actBtn.addEventListener("click", async () => {
        try {
          await api({
            cmd: "open_default_manager_target",
            action: "open_system_apps",
            target: oldApp.id,
          });
          showToast(
            platform === "windows"
              ? "Paramètres Applications installées ouverts."
              : `${oldApp.name} affiché dans le Finder : déplacez-le vers la Corbeille si l'import est terminé.`,
          );
        } catch (err) {
          showToast(errorMessage(err));
        }
      });
      row.append(info, actBtn);
      aList.append(row);
    }
    step3.append(aList);
  }
  body.append(step3);

  const foot = el("div", "", "modal-foot");
  const doneBtn = el("button", "Terminé", "btn btn-primary");
  doneBtn.type = "button";
  doneBtn.addEventListener("click", () => {
    defaultManagerModalOpen = false;
    draw().catch(() => {});
  });
  foot.append(doneBtn);

  modal.append(head, body, foot);
  backdrop.append(modal);
  app.append(backdrop);
}

/**
 * Mini visite guidée post-création ou post-rejoindre (5 étapes, éclairage doux).
 */
function renderWelcomeTourOverlay() {
  if (!welcomeTourState || !app) return;
  if (welcomeTourCleanup) {
    welcomeTourCleanup();
    welcomeTourCleanup = null;
  }

  const accountLabel = welcomeTourState.accountName || "votre compte";
  const allSteps = [
    {
      selector: '[data-tour="account"]',
      iconPath: ICONS.users,
      title: `Bienvenue dans ${accountLabel}`,
      body: "Basculez entre vos comptes, créez un nouveau profil ou rejoignez un compte partagé depuis ce menu en haut à gauche.",
    },
    {
      selector: '[data-tour="search"]',
      iconPath: ICONS.search,
      title: "Recherche instantanée",
      body: "Retrouvez n'importe quel identifiant, code 2FA ou note en un instant (raccourci Ctrl/⌘+K).",
    },
    {
      selector: '[data-tour="new-item"]',
      iconPath: ICONS.plus,
      title: "Ajouter un élément",
      body: "Enregistrez un mot de passe, une carte bancaire, une note sécurisée ou un code 2FA en quelques secondes.",
    },
    {
      selector: '[data-tour="vaults"]',
      iconPath: ICONS.vault,
      title: "Organiser par coffres",
      body: "Classez vos accès par équipe, client ou usage dans des coffres distincts. Chaque compte garde ses propres coffres et corbeilles.",
    },
    {
      selector: '[data-tour="settings"]',
      iconPath: ICONS.gear,
      title: "Réglages, synchronisation et sauvegardes",
      body: "Associez un téléphone ou un poste Windows/Mac, gérez la sécurité et configurez vos sauvegardes automatiques.",
    },
  ];

  const steps = allSteps.filter((step) => Boolean(document.querySelector(step.selector)));
  if (steps.length === 0) {
    welcomeTourState = null;
    return;
  }

  const idx = Math.max(0, Math.min(welcomeTourState.stepIndex || 0, steps.length - 1));
  welcomeTourState.stepIndex = idx;
  const step = steps[idx];
  const isLast = idx === steps.length - 1;

  const layer = el("div", "", "tour-layer");
  layer.setAttribute("role", "dialog");
  layer.setAttribute("aria-modal", "true");
  layer.setAttribute("aria-label", `Visite guidée : ${step.title}`);

  const spotlight = el("div", "", "tour-spotlight");
  const bubble = el("div", "", "tour-bubble");

  const topRow = el("div", "", "tour-bubble-top");
  const iconBadge = el("span", "", "tour-bubble-icon");
  iconBadge.append(icon(step.iconPath, 16));
  const stepCounter = el("span", `${idx + 1} / ${steps.length}`, "tour-step-counter");
  topRow.append(iconBadge, stepCounter);

  const titleEl = el("h3", step.title, "tour-bubble-title");
  const bodyEl = el("p", step.body, "tour-bubble-body");

  const dotsRow = el("div", "", "tour-dots");
  for (let i = 0; i < steps.length; i += 1) {
    dotsRow.append(el("span", "", `tour-dot${i === idx ? " is-active" : i < idx ? " is-done" : ""}`));
  }

  const foot = el("div", "", "tour-bubble-foot");
  const skipBtn = el("button", "Ignorer", "btn btn-ghost btn-sm");
  skipBtn.type = "button";
  const nextBtn = el("button", isLast ? "Terminer" : "Suivant", "btn btn-primary btn-sm");
  nextBtn.type = "button";
  foot.append(skipBtn, nextBtn);

  bubble.append(topRow, titleEl, bodyEl, dotsRow, foot);
  layer.append(spotlight, bubble);
  app.append(layer);

  function closeTour() {
    if (welcomeTourCleanup) {
      welcomeTourCleanup();
      welcomeTourCleanup = null;
    }
    welcomeTourState = null;
    layer.remove();
  }

  function advanceTour() {
    if (isLast) {
      closeTour();
      return;
    }
    if (welcomeTourState) {
      welcomeTourState.stepIndex = idx + 1;
    }
    layer.remove();
    renderWelcomeTourOverlay();
  }

  skipBtn.addEventListener("click", closeTour);
  nextBtn.addEventListener("click", advanceTour);
  layer.addEventListener("click", (event) => {
    if (event.target === layer) {
      closeTour();
    }
  });

  function positionElements() {
    const target = document.querySelector(step.selector);
    if (!target) {
      closeTour();
      return;
    }
    const rect = target.getBoundingClientRect();
    const pad = 6;
    const spotLeft = Math.max(4, rect.left - pad);
    const spotTop = Math.max(4, rect.top - pad);
    const spotW = Math.min(window.innerWidth - 8, rect.width + pad * 2);
    const spotH = Math.min(window.innerHeight - 8, rect.height + pad * 2);

    spotlight.style.left = `${Math.round(spotLeft)}px`;
    spotlight.style.top = `${Math.round(spotTop)}px`;
    spotlight.style.width = `${Math.round(spotW)}px`;
    spotlight.style.height = `${Math.round(spotH)}px`;

    const bubbleRect = bubble.getBoundingClientRect();
    const bw = bubbleRect.width || 320;
    const bh = bubbleRect.height || 190;
    const margin = 16;

    // Prefer right side for left-sidebar targets, below for topbar targets, above for bottom targets.
    let bx = spotLeft;
    let by = spotTop + spotH + 14;
    if (rect.left < 260 && spotLeft + spotW + 14 + bw <= window.innerWidth - margin) {
      bx = spotLeft + spotW + 14;
      by = Math.max(margin, Math.min(spotTop, window.innerHeight - bh - margin));
    } else if (by + bh > window.innerHeight - margin) {
      by = Math.max(margin, spotTop - bh - 14);
    }
    bx = Math.max(margin, Math.min(bx, window.innerWidth - bw - margin));

    bubble.style.left = `${Math.round(bx)}px`;
    bubble.style.top = `${Math.round(by)}px`;
  }

  function onKeyDown(event) {
    if (event.key === "Escape") {
      event.preventDefault();
      closeTour();
    } else if (event.key === "Enter" || event.key === "ArrowRight") {
      event.preventDefault();
      advanceTour();
    }
  }

  window.addEventListener("resize", positionElements);
  window.addEventListener("keydown", onKeyDown);
  welcomeTourCleanup = () => {
    window.removeEventListener("resize", positionElements);
    window.removeEventListener("keydown", onKeyDown);
    layer.remove();
  };

  window.requestAnimationFrame(() => {
    positionElements();
    nextBtn.focus();
  });
}

/** @param {any} status */
function drawRecoveryModal(status) {
  const settings = status.settings || currentSettings || {};
  const accountsList = Array.isArray(status.accounts) ? status.accounts : [];
  const activeId = String(settings.active_account_id || "primary");
  const targetAcc =
    accountsList.find((/** @type {any} */ a) => a.id === activeId && a.unlocked) ||
    accountsList.find((/** @type {any} */ a) => a.unlocked) ||
    accountsList[0] || {
      id: "primary",
      name: settings.profile_name || "Compte personnel",
      has_recovery_code: Boolean(status.has_recovery_code),
      has_totp_guard: false,
    };
  const hasRec = Boolean(targetAcc.has_recovery_code);
  const hasTotpGuard = Boolean(targetAcc.has_totp_guard);

  const backdrop = el("div", "", "modal-backdrop");
  wireBackdropDismiss(backdrop, () => {
    recoveryModalOpen = false;
    freshRecoveryCode = "";
    draw().catch(() => {});
  });

  const modal = el("div", "", "recovery-modal");
  modal.addEventListener("click", (event) => event.stopPropagation());

  const head = el("div", "", "dev-card-head");
  head.append(el("h3", `Code de récupération · ${targetAcc.name || "Compte"}`, "detail-title"));
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", () => {
    recoveryModalOpen = false;
    freshRecoveryCode = "";
    draw().catch(() => {});
  });
  head.append(closeBtn);
  modal.append(head);

  if (freshRecoveryCode) {
    modal.append(
      el(
        "p",
        "Conservez ce code en lieu sûr (imprimé ou dans un coffre physique). Il ne sera plus jamais affiché après fermeture de cette fenêtre et permet de réinitialiser votre mot de passe sans perdre vos données.",
        "sec-note",
      ),
      el("div", freshRecoveryCode, "recovery-code-box"),
    );
    const acts = el("div", "", "actions-row");
    const copyBtn = el("button", "Copier le code", "btn btn-primary btn-sm");
    copyBtn.type = "button";
    copyBtn.addEventListener("click", async () => {
      await api({ cmd: "copy", text: freshRecoveryCode });
      copiedToast("Code de récupération");
    });
    const printBtn = el("button", "Télécharger le Kit d'urgence (.pdf)", "btn btn-secondary btn-sm");
    printBtn.type = "button";
    printBtn.addEventListener("click", async () => {
      printBtn.disabled = true;
      try {
        const res = await api({
          cmd: "export_emergency_kit",
          account_id: targetAcc.id,
          recovery_code: freshRecoveryCode,
        });
        if (!res?.cancelled && res?.path) {
          showToast(`Kit d'urgence PDF enregistré : ${res.path}`);
        }
      } catch (err) {
        const msg = errorMessage(err);
        if (!msg.includes("annul")) showToast(msg);
      } finally {
        printBtn.disabled = false;
      }
    });
    const doneBtn = el("button", "J'ai enregistré ce code", "btn btn-ghost btn-sm");
    doneBtn.type = "button";
    doneBtn.addEventListener("click", () => {
      recoveryModalOpen = false;
      freshRecoveryCode = "";
      draw().catch(() => {});
    });
    acts.append(copyBtn, printBtn, doneBtn);
    modal.append(acts);
  } else {
    const desc = hasRec
      ? "Un code de récupération est déjà actif sur ce compte. En générer un nouveau invalidera automatiquement le précédent."
      : "Crée un code cryptographique aléatoire (160 bits) qui enveloppe votre identité locale. Si vous oubliez votre mot de passe, ce code vous permet d'en définir un nouveau sans rien perdre.";
    modal.append(el("p", desc, "sec-note"));

    const authForm = el("div", "", "modal-form-stack");
    const passCtrl = createPasswordInputWithEye({
      placeholder: "Mot de passe actuel",
      autocomplete: "current-password",
      ariaLabel: "Mot de passe actuel",
    });
    const passField = el("div", "", "field-group");
    passField.append(el("span", "Mot de passe actuel", "field-label"), passCtrl.box);
    authForm.append(passField);

    /** @type {HTMLInputElement | null} */
    let totpInput = null;
    if (hasTotpGuard) {
      totpInput = document.createElement("input");
      totpInput.className = "input input-mono totp-code-input";
      totpInput.type = "text";
      totpInput.inputMode = "numeric";
      totpInput.autocomplete = "one-time-code";
      totpInput.maxLength = 7;
      totpInput.placeholder = "Code 2FA à 6 chiffres (Google Authenticator)";
      const codeField = el("div", "", "field-group");
      codeField.append(el("span", "Code 2FA (Google Authenticator)", "field-label"), totpInput);
      authForm.append(codeField);
    }

    const errBox = el("p", "", "gate-error");
    errBox.hidden = true;
    authForm.append(errBox);
    modal.append(authForm);

    const readAuth = () => {
      errBox.hidden = true;
      if (!passCtrl.input.value) {
        errBox.textContent = "Saisissez votre mot de passe actuel.";
        errBox.hidden = false;
        passCtrl.input.focus();
        return null;
      }
      const digits = totpInput ? totpInput.value.replace(/\D/g, "") : "";
      if (hasTotpGuard && digits.length !== 6) {
        errBox.textContent = "Saisissez le code 2FA à 6 chiffres.";
        errBox.hidden = false;
        totpInput?.focus();
        return null;
      }
      return { current_password: passCtrl.input.value, totp_code: hasTotpGuard ? digits : null };
    };

    const acts = el("div", "", "actions-row");
    const genBtn = el(
      "button",
      hasRec ? "Générer un nouveau code" : "Générer le code de récupération",
      "btn btn-primary btn-sm",
    );
    genBtn.type = "button";
    genBtn.addEventListener("click", async () => {
      const auth = readAuth();
      if (!auth) return;
      genBtn.disabled = true;
      try {
        const res = await api({
          cmd: "create_recovery_code",
          account_id: targetAcc.id,
          current_password: auth.current_password,
          totp_code: auth.totp_code,
        });
        freshRecoveryCode = res.code;
        showToast("Code de récupération créé.");
        await draw();
      } catch (err) {
        errBox.textContent = errorMessage(err);
        errBox.hidden = false;
        genBtn.disabled = false;
      }
    });
    acts.append(genBtn);

    if (hasRec) {
      const revokeBtn = el("button", "Révoquer le code", "btn btn-danger btn-sm");
      revokeBtn.type = "button";
      revokeBtn.addEventListener("click", async () => {
        const auth = readAuth();
        if (!auth) return;
        revokeBtn.disabled = true;
        try {
          await api({
            cmd: "revoke_recovery_code",
            account_id: targetAcc.id,
            current_password: auth.current_password,
            totp_code: auth.totp_code,
          });
          showToast("Code de récupération révoqué.");
          recoveryModalOpen = false;
          await draw();
        } catch (err) {
          errBox.textContent = errorMessage(err);
          errBox.hidden = false;
          revokeBtn.disabled = false;
        }
      });
      acts.append(revokeBtn);
    }
    modal.append(acts);
  }

  backdrop.append(modal);
  app?.append(backdrop);
}

/* Global interactions & keyboard shortcuts */
const SCROLL_CONTAINED_POPOVER_SELECTOR =
  ".field-type-menu, .vault-picker-popover, .search-popover, .col-popover, .preset-popover, .account-menu, .copy-vault-list, .accounts-list-stack, .watchtower-list, .watchtower-journal-list";

document.addEventListener(
  "wheel",
  (event) => {
    if (event.ctrlKey) return;
    const targetEl =
      event.target instanceof Element
        ? event.target
        : event.target instanceof Node
          ? event.target.parentElement
          : null;
    const container = targetEl?.closest(SCROLL_CONTAINED_POPOVER_SELECTOR);
    if (!container) return;

    const maxScrollTop = container.scrollHeight - container.clientHeight;
    if (maxScrollTop <= 0) {
      event.preventDefault();
      return;
    }

    const deltaPx =
      event.deltaMode === 1
        ? event.deltaY * 40
        : event.deltaMode === 2
          ? event.deltaY * container.clientHeight
          : event.deltaY;

    if (deltaPx === 0) {
      if (event.deltaX !== 0) event.preventDefault();
      return;
    }

    const nextScrollTop = container.scrollTop + deltaPx;
    if (deltaPx < 0 && nextScrollTop <= 0) {
      container.scrollTop = 0;
      event.preventDefault();
    } else if (deltaPx > 0 && nextScrollTop >= maxScrollTop) {
      container.scrollTop = maxScrollTop;
      event.preventDefault();
    }
  },
  { passive: false },
);

/**
 * Load the encrypted local activity log for the active account scope.
 * @param {string} accountId
 */
async function loadActivityLogForScope(accountId) {
  activityLoading = true;
  try {
    const res = await api({
      cmd: "list_activity_log",
      account_id: accountId,
      limit: 120,
    });
    cachedActivityEvents = Array.isArray(res?.events) ? res.events : [];
  } catch {
    cachedActivityEvents = [];
  } finally {
    activityLoading = false;
    if (watchtowerOpen && watchtowerTab === "journal") {
      draw().catch(() => {});
    }
  }
}

document.addEventListener("click", () => {
  let dirty = false;
  if (accountMenuOpen) {
    accountMenuOpen = false;
    dirty = true;
  }
  if (watchtowerOpen) {
    watchtowerOpen = false;
    dirty = true;
  }
  if (presetMenuOpen) {
    presetMenuOpen = false;
    dirty = true;
  }
  if (dirty) draw().catch(() => {});
});

document.addEventListener("keydown", (event) => {
  if (event.key === "Alt" && !optionKeyHeld && currentSettings?.hold_option_to_reveal) {
    optionKeyHeld = true;
    for (const update of secretRowUpdaters) update(true);
    return;
  }
  const mod = event.metaKey || event.ctrlKey;
  if (mod && event.key === ",") {
    event.preventDefault();
    settingsOpen = !settingsOpen;
    accountMenuOpen = false;
    draw().catch(() => {});
    return;
  }
  if (mod && event.shiftKey && event.key.toLowerCase() === "l") {
    event.preventDefault();
    lockNow().catch(() => {});
    return;
  }
  if (mod && event.key.toLowerCase() === "f") {
    const search = /** @type {HTMLInputElement | null} */ (document.querySelector("#global-search"));
    if (search) {
      event.preventDefault();
      search.focus();
      search.select();
    }
    return;
  }
  if (mod && event.key.toLowerCase() === "n" && !settingsOpen && itemModalMode === "closed") {
    event.preventDefault();
    openNewItemPicker();
    return;
  }
  if (event.key === "Escape") {
    if (largeTypeState) {
      closeLargeType().catch(() => {});
    } else if (recoveryModalOpen) {
      recoveryModalOpen = false;
      freshRecoveryCode = "";
      draw().catch(() => {});
    } else if (pairDeviceModalOpen) {
      pairDeviceModalOpen = false;
      draw().catch(() => {});
    } else if (collectionsModalOpen) {
      collectionsModalOpen = false;
      collectionDraft = null;
      draw().catch(() => {});
    } else if (ownerOnboardingOpen) {
      ownerOnboardingOpen = false;
      draw().catch(() => {});
    } else if (profileModalOpen) {
      profileModalOpen = false;
      draw().catch(() => {});
    } else if (accountsModalOpen) {
      accountsModalOpen = false;
      draw().catch(() => {});
    } else if (itemModalMode !== "closed") {
      itemModalMode = "closed";
      editorDraft = null;
      draw().catch(() => {});
    } else if (defaultManagerModalOpen) {
      defaultManagerModalOpen = false;
      draw().catch(() => {});
    } else if (settingsOpen) {
      settingsOpen = false;
      presetMenuOpen = false;
      touchConfirmOpen = false;
      draw().catch(() => {});
    } else if (watchtowerOpen) {
      watchtowerOpen = false;
      draw().catch(() => {});
    } else if (accountMenuOpen) {
      accountMenuOpen = false;
      draw().catch(() => {});
    }
  }
});

document.addEventListener("keyup", (event) => {
  if (event.key === "Alt" && optionKeyHeld) {
    optionKeyHeld = false;
    for (const update of secretRowUpdaters) update(false);
  }
});

window.addEventListener("focus", () => {
  if (
    embeddedTouchSession &&
    embeddedTouchSession.slotEl.isConnected &&
    (embeddedTouchSession.pausedForFocus || !embeddedTouchSession.active)
  ) {
    embeddedTouchSession.pausedForFocus = false;
    embeddedTouchSession.remount();
    return;
  }
  if (pendingAutoTouch && !autoTouchAttempted) {
    const fn = pendingAutoTouch;
    pendingAutoTouch = null;
    window.setTimeout(fn, 120);
  }
});

window.addEventListener("blur", () => {
  if (optionKeyHeld) {
    optionKeyHeld = false;
    for (const update of secretRowUpdaters) update(false);
  }
  if (embeddedTouchSession && !embeddedTouchSession.pausedForFocus) {
    embeddedTouchSession.active = false;
    embeddedTouchSession.pausedForFocus = true;
    embeddedTouchSession.slotEl.classList.remove("is-mounted");
    api({ cmd: "cancel_embedded_touch_id" }).catch(() => {});
  }
});

/* Sync UI if locked from macOS menu bar or idle timer */
const tauriEvent = /** @type {any} */ (window).__TAURI__?.event;
if (tauriEvent?.listen) {
  tauriEvent.listen("embedded-touch-result", (/** @type {any} */ event) => {
    const payload = event?.payload || {};
    const session = embeddedTouchSession;
    if (!session) return;
    if (payload.ok) {
      const onSuccess = session.onSuccess;
      teardownEmbeddedTouchId(false);
      Promise.resolve(onSuccess()).catch(() => {});
      return;
    }
    if (payload.unavailable) {
      const onUnavailable = session.onUnavailable;
      teardownEmbeddedTouchId(false);
      onUnavailable();
      return;
    }
    if (payload.canceled && !document.hasFocus()) {
      // macOS paused Touch ID while window lost focus; auto-rearm when window regains focus
      session.active = false;
      session.pausedForFocus = true;
      session.slotEl.classList.remove("is-mounted");
      session.slotEl.classList.add("is-retry");
      return;
    }
    const onError = session.onError;
    teardownEmbeddedTouchId(false);
    onError(payload);
  });

  tauriEvent.listen("vault-locked", () => {
    closeLargeType().catch(() => {});
    selectedItem = "";
    activeView = "item";
    itemModalMode = "closed";
    editorDraft = null;
    importState = createInitialImportState();
    recoveryModalOpen = false;
    freshRecoveryCode = "";
    presetMenuOpen = false;
    touchConfirmOpen = false;
    watchtowerOpen = false;
    cachedSecurityPayload = null;
    cachedActivityEvents = [];
    closeTopModals();
    pairDeviceQrData = null;
    gateRecoveryMode = false;
    autoTouchAttempted = true;
    pendingAutoTouch = null;
    initialViewApplied = false;
    draw().catch(() => {});
  });

  tauriEvent.listen("vault-unlocked", () => {
    initialViewApplied = false;
    draw().catch(() => {});
  });

  tauriEvent.listen("browser-unlock-request", async (/** @type {any} */ event) => {
    const payload = event?.payload || {};
    const requestId = typeof payload.request_id === "string" ? payload.request_id : "";
    const accountId = typeof payload.account_id === "string" ? payload.account_id : "";
    if (!requestId || !accountId) return;
    clearBrowserUnlockRequest();
    browserUnlockRequest = { requestId, accountId, needsVerify: Boolean(payload.needs_verify) };
    // The app forgets a request after two minutes; drop the prompt at the same time.
    browserUnlockTimer = window.setTimeout(() => {
      clearBrowserUnlockRequest();
      draw().catch(() => {});
    }, 120_000);
    try {
      const st = await api({ cmd: "status" });
      const accounts = Array.isArray(st?.accounts) ? st.accounts : [];
      const acc = accounts.find((/** @type {any} */ a) => a.id === accountId);
      if (acc) {
        settingsOpen = false;
        defaultManagerModalOpen = false;
        if (acc.unlocked) {
          unlockAccountId = "";
          await updateSettings({ active_account_id: acc.id, active_collection_id: "" });
        } else if (st?.unlocked) {
          unlockAccountId = acc.id;
        }
      }
    } catch {
      // The prompt still shows on the next draw.
    }
    await draw();
  });

  tauriEvent.listen("browser-unlock-request-ended", (/** @type {any} */ event) => {
    if (browserUnlockRequest && event?.payload === browserUnlockRequest.requestId) {
      clearBrowserUnlockRequest();
      draw().catch(() => {});
    }
  });

  tauriEvent.listen("focus-unlock-account", async (/** @type {any} */ event) => {
    const targetId = typeof event?.payload === "string" ? event.payload.trim() : "";
    if (!targetId) return;
    try {
      const st = await api({ cmd: "status" });
      const accounts = Array.isArray(st?.accounts) ? st.accounts : [];
      const acc = accounts.find((/** @type {any} */ a) => a.id === targetId);
      if (!acc) return;
      settingsOpen = false;
      defaultManagerModalOpen = false;
      if (acc.unlocked) {
        unlockAccountId = "";
        await updateSettings({ active_account_id: acc.id, active_collection_id: "" });
      } else {
        unlockAccountId = acc.id;
      }
      await draw();
    } catch {
      // Ignore transient focus errors
    }
  });

  tauriEvent.listen("menu-action", (/** @type {any} */ event) => {
    const action = typeof event?.payload === "string" ? event.payload : "";
    if (action) {
      void handleMenuAction(action);
    }
  });

  /** @type {number | null} */
  let vaultChangedTimer = null;
  tauriEvent.listen("vault-changed", () => {
    // A join request is signalled once: look for it even while an item is being edited.
    if (itemModalMode !== "closed" || importState.importing) {
      checkInvitationRequests().catch(() => {});
      return;
    }
    if (vaultChangedTimer) window.clearTimeout(vaultChangedTimer);
    vaultChangedTimer = window.setTimeout(() => {
      vaultChangedTimer = null;
      if (itemModalMode === "closed" && !importState.importing) {
        draw().catch(() => {});
      }
      checkInvitationRequests().catch(() => {});
    }, 180);
  });

  tauriEvent.listen("tauri://drag-enter", () => {
    if (activeView === "import" && !importState.dragActive) {
      importState.dragActive = true;
      draw().catch(() => {});
    }
  });

  tauriEvent.listen("tauri://drag-leave", () => {
    if (importState.dragActive) {
      importState.dragActive = false;
      draw().catch(() => {});
    }
  });

  tauriEvent.listen("tauri://drag-drop", (/** @type {any} */ event) => {
    importState.dragActive = false;
    const paths = event?.payload?.paths;
    if (!Array.isArray(paths) || !paths.length) return;
    const candidate = paths.find((/** @type {unknown} */ p) => {
      if (typeof p !== "string") return false;
      const lower = p.toLowerCase();
      return (
        lower.endsWith(".csv") ||
        lower.endsWith(".1pux") ||
        lower.endsWith(".cxf") ||
        lower.endsWith(".json") ||
        lower.endsWith(".zip")
      );
    });
    if (candidate && activeView === "import") {
      handleImportFileSelected(candidate).catch(() => {});
    }
  });
}

window.setInterval(() => {
  api({ cmd: "pending_host" })
    .then((res) => syncPendingHostBanner(res?.public_key || null))
    .catch(() => {});
}, 1500);

/* ── Auto-update discret (nuage bleu + badge 1 + MAJ auto à l'inactivité) ── */
const UPDATE_FOCUS_THROTTLE_MS = 60_000;
const UPDATE_POLL_INTERVAL_MS = 3 * 60_000;
const UPDATE_IDLE_DELAY_MS = 3 * 60_000;
const UPDATE_IDLE_CHECK_MS = 15_000;
const POST_UPDATE_RESTORE_KEY = "lv_post_update_restore_v1";
const POST_UPDATE_RESTORE_TTL_MS = 5 * 60_000;

/** @type {{ version: string, current_version?: string, notes?: string | null, ready?: boolean } | null} */
let availableUpdate = null;
/** @type {boolean} */
let updateInProgress = false;
/** @type {number} */
let updateDownloadPct = 0;
/** @type {string} */
let updateErrorText = "";
/** @type {number} */
let lastUpdateCheckAt = 0;
/** @type {number} */
let lastUserActivityAt = Date.now();
/** @type {boolean} */
let updatePopoverOpen = false;
/** @type {{ sidebar?: number, list?: number, detail?: number } | null} */
let pendingPostUpdateScroll = null;

function markUserActivity() {
  lastUserActivityAt = Date.now();
}

for (const evName of ["pointerdown", "keydown", "wheel", "touchstart", "input"]) {
  window.addEventListener(evName, markUserActivity, { passive: true, capture: true });
}

function savePostUpdateRestore() {
  try {
    const sidebarScroll = document.querySelector(".sidebar-scroll");
    const itemsList = document.querySelector(".items-list");
    const detailPane = document.querySelector(".detail-pane");
    const snapshot = {
      savedAt: Date.now(),
      navSection,
      selectedVault,
      selectedTag,
      selectedItem,
      activeView,
      searchQuery,
      appliedSearchQuery,
      categoryFilter,
      sidebarCollapsed,
      settingsOpen,
      settingsTab,
      scroll: {
        sidebar: sidebarScroll ? sidebarScroll.scrollTop : 0,
        list: itemsList ? itemsList.scrollTop : 0,
        detail: detailPane ? detailPane.scrollTop : 0,
      },
    };
    localStorage.setItem(POST_UPDATE_RESTORE_KEY, JSON.stringify(snapshot));
  } catch {
    // ignore storage errors
  }
}

function restorePostUpdateState() {
  try {
    const raw = localStorage.getItem(POST_UPDATE_RESTORE_KEY);
    if (!raw) return;
    localStorage.removeItem(POST_UPDATE_RESTORE_KEY);
    const snap = JSON.parse(raw);
    if (!snap || typeof snap !== "object") return;
    if (typeof snap.savedAt !== "number" || Date.now() - snap.savedAt > POST_UPDATE_RESTORE_TTL_MS) {
      return;
    }
    if (typeof snap.navSection === "string") navSection = /** @type {any} */ (snap.navSection);
    if (typeof snap.selectedVault === "string") selectedVault = snap.selectedVault;
    if (typeof snap.selectedTag === "string") selectedTag = snap.selectedTag;
    if (typeof snap.selectedItem === "string") selectedItem = snap.selectedItem;
    if (typeof snap.activeView === "string") activeView = /** @type {any} */ (snap.activeView);
    if (typeof snap.searchQuery === "string") searchQuery = snap.searchQuery;
    if (typeof snap.appliedSearchQuery === "string") appliedSearchQuery = snap.appliedSearchQuery;
    if (typeof snap.categoryFilter === "string") categoryFilter = snap.categoryFilter;
    if (typeof snap.sidebarCollapsed === "boolean") sidebarCollapsed = snap.sidebarCollapsed;
    if (typeof snap.settingsOpen === "boolean") settingsOpen = snap.settingsOpen;
    if (typeof snap.settingsTab === "string") settingsTab = /** @type {any} */ (snap.settingsTab);
    if (snap.scroll && typeof snap.scroll === "object") {
      pendingPostUpdateScroll = {
        sidebar: Number(snap.scroll.sidebar || 0),
        list: Number(snap.scroll.list || 0),
        detail: Number(snap.scroll.detail || 0),
      };
    }
  } catch {
    // ignore malformed restore payloads
  }
}

function applyPendingPostUpdateScroll() {
  if (!pendingPostUpdateScroll) return;
  const target = pendingPostUpdateScroll;
  pendingPostUpdateScroll = null;
  window.requestAnimationFrame(() => {
    const sidebarScroll = document.querySelector(".sidebar-scroll");
    const itemsList = document.querySelector(".items-list");
    const detailPane = document.querySelector(".detail-pane");
    if (sidebarScroll && target.sidebar) sidebarScroll.scrollTop = target.sidebar;
    if (itemsList && target.list) itemsList.scrollTop = target.list;
    if (detailPane && target.detail) detailPane.scrollTop = target.detail;
  });
}

restorePostUpdateState();

/** @returns {HTMLButtonElement | null} */
function buildSidebarUpdateButton() {
  if (!availableUpdate || !availableUpdate.version) return null;
  const btn = el("button", "", "btn-icon sidebar-update-btn");
  btn.type = "button";
  btn.id = "lv-sidebar-update-btn";
  const readyLabel = availableUpdate.ready
    ? `LocalVault ${availableUpdate.version} prêt à installer`
    : `Mise à jour LocalVault ${availableUpdate.version} disponible`;
  btn.title = readyLabel;
  btn.setAttribute("aria-label", readyLabel);
  btn.append(icon(ICONS.cloudDownload, 15));
  const badge = el("span", "1", "sidebar-update-badge");
  badge.setAttribute("aria-hidden", "true");
  btn.append(badge);
  btn.addEventListener("click", (event) => {
    event.stopPropagation();
    if (updatePopoverOpen) {
      closeUpdatePopover();
    } else {
      openUpdatePopover();
    }
  });
  return btn;
}

/** @returns {HTMLElement | null} */
function buildSettingsUpdateBanner() {
  if (!availableUpdate || !availableUpdate.version) return null;
  const wrap = el("div", "", "settings-update-banner");
  const text = el("div", "", "settings-update-banner-text");
  text.append(
    el("div", `LocalVault ${availableUpdate.version} disponible`, "settings-update-banner-title"),
    el(
      "div",
      availableUpdate.ready
        ? "Téléchargée et vérifiée. Votre écran sera restauré exactement à l'identique."
        : "Prête à être téléchargée et installée sans réinstallation manuelle.",
      "settings-update-banner-sub",
    ),
  );
  const btn = el(
    "button",
    updateInProgress ? "Installation…" : "Installer et relancer",
    "btn btn-primary",
  );
  btn.type = "button";
  btn.disabled = updateInProgress;
  btn.addEventListener("click", () => {
    void startUpdateInstall();
  });
  wrap.append(text, btn);
  return wrap;
}

function closeUpdatePopover() {
  updatePopoverOpen = false;
  const existing = document.getElementById("lv-update-popover");
  if (existing) existing.remove();
}

function renderUpdatePopover() {
  const existing = document.getElementById("lv-update-popover");
  if (!updatePopoverOpen || !availableUpdate || !availableUpdate.version) {
    if (existing) existing.remove();
    return;
  }

  const pop = el("div", "", "lv-update-popover");
  pop.id = "lv-update-popover";
  pop.setAttribute("role", "dialog");
  pop.setAttribute("aria-label", "Mise à jour LocalVault");

  const head = el("div", "", "lv-update-popover-head");
  const iconWrap = el("span", "", "lv-update-popover-icon");
  iconWrap.setAttribute("aria-hidden", "true");
  iconWrap.append(icon(ICONS.cloudDownload, 16));
  const titleWrap = el("div", "", "");
  titleWrap.append(
    el(
      "div",
      availableUpdate.ready ? "Mise à jour prête" : "Mise à jour disponible",
      "lv-update-popover-title",
    ),
    el("div", `LocalVault ${availableUpdate.version}`, "lv-update-popover-sub"),
  );
  head.append(iconWrap, titleWrap);
  pop.append(head);

  if (typeof availableUpdate.notes === "string" && availableUpdate.notes.trim()) {
    const cleanNotes = availableUpdate.notes.trim().replace(/\s+/g, " ").slice(0, 140);
    pop.append(el("div", cleanNotes, "lv-update-popover-notes"));
  }

  if (updateInProgress || (!availableUpdate.ready && updateDownloadPct > 0 && updateDownloadPct < 100)) {
    const progress = el("div", "", "lv-update-progress");
    const bar = el("div", "", "lv-update-progress-bar");
    bar.style.width = `${Math.max(8, updateDownloadPct)}%`;
    progress.append(bar);
    pop.append(
      el(
        "div",
        updateInProgress
          ? "Sauvegarde locale et installation…"
          : `Téléchargement silencieux (${updateDownloadPct} %)…`,
        "lv-update-popover-meta",
      ),
      progress,
    );
  } else if (updateErrorText) {
    pop.append(el("div", updateErrorText, "lv-update-popover-meta"));
  } else {
    const autoOn = currentSettings?.auto_update !== false;
    pop.append(
      el(
        "div",
        autoOn
          ? "S'installera aussi automatiquement après quelques minutes d'inactivité, en restaurant votre écran."
          : "Mise à jour automatique désactivée : cliquez pour installer quand vous le souhaitez.",
        "lv-update-popover-meta",
      ),
    );
  }

  const actions = el("div", "", "lv-update-popover-actions");
  const closeBtn = el("button", "Fermer", "btn btn-ghost");
  closeBtn.type = "button";
  closeBtn.disabled = updateInProgress;
  closeBtn.addEventListener("click", () => closeUpdatePopover());

  const installBtn = el(
    "button",
    updateInProgress
      ? "Installation…"
      : availableUpdate.ready
        ? "Installer et relancer"
        : "Mettre à jour",
    "btn btn-primary",
  );
  installBtn.type = "button";
  installBtn.disabled = updateInProgress;
  installBtn.addEventListener("click", () => {
    void startUpdateInstall();
  });
  actions.append(closeBtn, installBtn);
  pop.append(actions);

  if (existing) {
    existing.replaceWith(pop);
  } else {
    document.body.append(pop);
  }
}

function openUpdatePopover() {
  if (!availableUpdate || !availableUpdate.version) return;
  updatePopoverOpen = true;
  renderUpdatePopover();
}

function syncUpdateIndicators() {
  const footerActions = document.getElementById("lv-sidebar-footer-actions");
  const existingSidebarBtn = document.getElementById("lv-sidebar-update-btn");
  if (footerActions) {
    if (existingSidebarBtn) existingSidebarBtn.remove();
    const freshBtn = buildSidebarUpdateButton();
    if (freshBtn) {
      footerActions.prepend(freshBtn);
    }
  }

  const existingGateCorner = document.getElementById("lv-gate-update-corner");
  if (!footerActions && availableUpdate && availableUpdate.version) {
    const corner = el("div", "", "gate-update-corner");
    corner.id = "lv-gate-update-corner";
    const freshBtn = buildSidebarUpdateButton();
    if (freshBtn) corner.append(freshBtn);
    if (existingGateCorner) {
      existingGateCorner.replaceWith(corner);
    } else {
      document.body.append(corner);
    }
  } else if (existingGateCorner) {
    existingGateCorner.remove();
  }

  if (updatePopoverOpen) {
    renderUpdatePopover();
  }
}

document.addEventListener("click", (event) => {
  if (!updatePopoverOpen) return;
  const target = /** @type {HTMLElement | null} */ (event.target instanceof HTMLElement ? event.target : null);
  if (!target) return;
  if (target.closest("#lv-update-popover") || target.closest("#lv-sidebar-update-btn")) return;
  closeUpdatePopover();
});

/**
 * @param {{ version: string, current_version?: string, notes?: string | null, ready?: boolean }} info
 */
function registerAvailableUpdate(info) {
  if (!info || !info.version) return;
  const prevReady = availableUpdate && availableUpdate.version === info.version && availableUpdate.ready;
  availableUpdate = {
    version: info.version,
    current_version: info.current_version,
    notes: info.notes ?? null,
    ready: Boolean(info.ready || prevReady),
  };
  if (availableUpdate.ready) {
    updateDownloadPct = 100;
  }
  updateErrorText = "";
  syncUpdateIndicators();
}

/**
 * @param {{ manual?: boolean, currentVersion?: string }} [options]
 */
async function checkForUpdates(options = {}) {
  if (updateInProgress) return;
  try {
    lastUpdateCheckAt = Date.now();
    const info = await invokeTauri("check_for_update");
    if (info && typeof info.version === "string" && info.version) {
      registerAvailableUpdate(info);
      if (options.manual) {
        openUpdatePopover();
      }
    } else if (options.manual) {
      const ver = options.currentVersion ? ` (v${options.currentVersion})` : "";
      showToast(`LocalVault est à jour${ver}.`);
    }
  } catch {
    if (options.manual) {
      showToast("Impossible de vérifier les mises à jour (hors ligne).");
    }
  }
}

function maybeCheckForUpdates() {
  if (updateInProgress) return;
  if (Date.now() - lastUpdateCheckAt < UPDATE_FOCUS_THROTTLE_MS) return;
  void checkForUpdates();
}

function canRunIdleAutoUpdate() {
  if (updateInProgress) return false;
  if (!availableUpdate || !availableUpdate.ready) return false;
  if (currentSettings?.auto_update === false) return false;
  if (Date.now() - lastUserActivityAt < UPDATE_IDLE_DELAY_MS) return false;
  if (itemModalMode !== "closed" || recoveryModalOpen || welcomeModalState) return false;
  if (document.querySelector(".modal-backdrop")) return false;
  return true;
}

async function startUpdateInstall() {
  if (updateInProgress) return;
  updateInProgress = true;
  updateErrorText = "";
  if (updateDownloadPct < 10) updateDownloadPct = 10;
  savePostUpdateRestore();
  renderUpdatePopover();

  try {
    await invokeTauri("install_update");
  } catch {
    updateInProgress = false;
    updateErrorText = "Échec de la mise à jour. Vos données locales sont intactes.";
    renderUpdatePopover();
    if (!updatePopoverOpen) {
      showToast("Échec de la mise à jour. Vos données locales sont intactes.");
    }
  }
}

if (tauriEvent?.listen) {
  tauriEvent.listen("localvault-update-available", (/** @type {any} */ event) => {
    const info = event?.payload;
    if (info && typeof info.version === "string" && info.version) {
      registerAvailableUpdate(info);
    }
  });
  tauriEvent.listen("localvault-update-progress", (/** @type {any} */ event) => {
    const payload = event?.payload || {};
    if (payload.total && payload.total > 0) {
      updateDownloadPct = Math.min(
        100,
        Math.max(6, Math.round((payload.downloaded / payload.total) * 100)),
      );
      if (updatePopoverOpen) renderUpdatePopover();
    }
  });
}

window.setTimeout(() => {
  void checkForUpdates();
}, 3500);
window.setInterval(() => {
  void checkForUpdates();
}, UPDATE_POLL_INTERVAL_MS);
window.setInterval(() => {
  if (canRunIdleAutoUpdate()) {
    void startUpdateInstall();
  }
}, UPDATE_IDLE_CHECK_MS);
window.addEventListener("focus", maybeCheckForUpdates);
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) maybeCheckForUpdates();
});

/**
 * 3-step export assistant: format choice (.lvbk encrypted vs .csv plaintext) -> progress spinner -> Done + Reveal in Finder
 */
function openExportModal() {
  const existing = document.getElementById("lv-export-modal");
  if (existing) existing.remove();

  const backdrop = el("div", "", "modal-backdrop");
  backdrop.id = "lv-export-modal";
  const modal = el("div", "", "modal export-modal");
  backdrop.append(modal);

  /** @type {"choose" | "progress" | "done"} */
  let step = "choose";
  /** @type {"lvbk" | "cxf" | "csv"} */
  let format = "lvbk";
  let passphrase = "";
  let errorText = "";
  let exportedPath = "";
  let exportedCount = 0;
  let exportedPasskeys = 0;

  function renderStep() {
    modal.replaceChildren();
    if (step === "choose") {
      const head = el("div", "", "modal-header");
      head.append(el("h3", "Exporter les données"));
      const closeX = el("button", "✕", "btn btn-ghost btn-sm");
      closeX.type = "button";
      closeX.addEventListener("click", () => backdrop.remove());
      head.append(closeX);

      const list = el("div", "", "export-format-list");

      const optLvbk = document.createElement("label");
      optLvbk.className = `export-format-card${format === "lvbk" ? " is-selected" : ""}`;
      const rLvbk = document.createElement("input");
      rLvbk.type = "radio";
      rLvbk.name = "export-format";
      rLvbk.checked = format === "lvbk";
      rLvbk.addEventListener("change", () => {
        format = "lvbk";
        errorText = "";
        renderStep();
      });
      const bLvbk = el("div", "", "export-format-body");
      bLvbk.append(
        el("span", "Sauvegarde chiffrée LocalVault (.lvbk) · Recommandé", "export-format-title"),
        el(
          "span",
          "Conserve tous vos coffres, clés d'accès (passkeys), pièces jointes, codes 2FA et champs personnalisés, chiffrés avec Argon2id + XChaCha20-Poly1305.",
          "export-format-desc",
        ),
      );
      optLvbk.append(rLvbk, bLvbk);

      const optCxf = document.createElement("label");
      optCxf.className = `export-format-card${format === "cxf" ? " is-selected" : ""}`;
      const rCxf = document.createElement("input");
      rCxf.type = "radio";
      rCxf.name = "export-format";
      rCxf.checked = format === "cxf";
      rCxf.addEventListener("change", () => {
        format = "cxf";
        errorText = "";
        renderStep();
      });
      const bCxf = el("div", "", "export-format-body");
      bCxf.append(
        el("span", "Export portable FIDO CXF (.cxf) avec clés d'accès", "export-format-title"),
        el(
          "span",
          "Format standard FIDO Credential Exchange v1.0 : inclut vos clés d'accès (passkeys), mots de passe, codes 2FA, notes et coffres.",
          "export-format-desc",
        ),
      );
      optCxf.append(rCxf, bCxf);

      const optCsv = document.createElement("label");
      optCsv.className = `export-format-card${format === "csv" ? " is-selected" : ""}`;
      const rCsv = document.createElement("input");
      rCsv.type = "radio";
      rCsv.name = "export-format";
      rCsv.checked = format === "csv";
      rCsv.addEventListener("change", () => {
        format = "csv";
        errorText = "";
        renderStep();
      });
      const bCsv = el("div", "", "export-format-body");
      bCsv.append(
        el("span", "Tableau CSV (.csv)", "export-format-title"),
        el(
          "span",
          "Format lisible par les tableurs et gestionnaires sans CXF (sans clés d'accès ni pièces jointes).",
          "export-format-desc",
        ),
      );
      optCsv.append(rCsv, bCsv);
      list.append(optLvbk, optCxf, optCsv);

      modal.append(head, list);

      if (format === "lvbk") {
        const passInput = document.createElement("input");
        passInput.type = "password";
        passInput.className = "input";
        passInput.placeholder = "Phrase secrète de sauvegarde (8 caractères min.)";
        passInput.value = passphrase;
        passInput.addEventListener("input", () => {
          passphrase = passInput.value;
        });
        modal.append(passInput);
      } else if (format === "cxf") {
        const warn = el(
          "div",
          "Attention : un fichier .cxf contient vos clés d'accès (clés privées), mots de passe et codes 2FA en clair, sans chiffrement. Stockez-le en lieu sûr et supprimez-le (Corbeille vidée) après transfert.",
          "export-warn-box",
        );
        modal.append(warn);
      } else {
        const warn = el(
          "div",
          "Attention : un fichier CSV contient vos mots de passe en clair, sans chiffrement. Stockez-le en lieu sûr et supprimez-le (Corbeille vidée) dès qu'il n'est plus nécessaire.",
          "export-warn-box",
        );
        modal.append(warn);
      }

      if (errorText) {
        modal.append(el("p", errorText, "gate-error"));
      }

      const actions = el("div", "", "actions-row");
      const startBtn = el(
        "button",
        format === "lvbk"
          ? "Exporter en .lvbk…"
          : format === "cxf"
            ? "Exporter en .cxf…"
            : "Exporter en .csv…",
        "btn btn-primary",
      );
      startBtn.type = "button";
      startBtn.addEventListener("click", async () => {
        if (format === "lvbk" && passphrase.length < 8) {
          errorText = "La phrase secrète de sauvegarde doit faire au moins 8 caractères.";
          renderStep();
          return;
        }
        errorText = "";
        step = "progress";
        renderStep();
        try {
          const res =
            format === "lvbk"
              ? await api({ cmd: "export_backup", passphrase, choose_path: true })
              : format === "cxf"
                ? await api({ cmd: "export_cxf" })
                : await api({ cmd: "export_csv" });
          if (res?.cancelled) {
            step = "choose";
            renderStep();
            return;
          }
          exportedPath = String(res?.path || "");
          exportedCount = Number(res?.count || 0);
          exportedPasskeys = Number(res?.passkeys_count || 0);
          passphrase = "";
          step = "done";
          renderStep();
        } catch (error) {
          errorText = errorMessage(error);
          step = "choose";
          renderStep();
        }
      });
      const cancelBtn = el("button", "Annuler", "btn btn-secondary");
      cancelBtn.type = "button";
      cancelBtn.addEventListener("click", () => backdrop.remove());
      actions.append(startBtn, cancelBtn);
      modal.append(actions);
      return;
    }

    if (step === "progress") {
      const box = el("div", "", "export-progress-box");
      box.append(
        el("div", "", "export-spinner"),
        el("h3", "Exportation des données…"),
        el(
          "p",
          format === "lvbk"
            ? "Chiffrement et écriture de votre sauvegarde locale en cours."
            : format === "cxf"
              ? "Préparation du fichier FIDO CXF (mots de passe, 2FA et clés d'accès) en cours."
              : "Préparation du fichier CSV local en cours.",
          "sec-note",
        ),
      );
      modal.append(box);
      return;
    }

    const doneBox = el("div", "", "export-done-box");
    const badge = el("div", "", "export-done-badge");
    badge.append(icon(ICONS.check, 22));
    const subtitle =
      format === "cxf"
        ? `${exportedCount} élément(s) et ${exportedPasskeys} clé(s) d'accès exporté(s) au format FIDO CXF.`
        : format === "csv" && exportedCount > 0
          ? `${exportedCount} élément(s) exporté(s) avec succès.`
          : "Votre sauvegarde chiffrée a été enregistrée avec succès.";
    doneBox.append(badge, el("h3", "Exportation finie"), el("p", subtitle, "sec-note"));
    if (exportedPath) {
      doneBox.append(el("div", exportedPath, "export-path-pill"));
    }
    const actions = el("div", "", "actions-row");
    if (exportedPath) {
      const revealBtn = el("button", "Afficher le fichier", "btn btn-secondary");
      revealBtn.type = "button";
      revealBtn.addEventListener("click", async () => {
        try {
          await api({ cmd: "reveal_in_finder", path: exportedPath });
        } catch (error) {
          showToast(errorMessage(error));
        }
      });
      actions.append(revealBtn);
    }
    const okBtn = el("button", "OK", "btn btn-primary");
    okBtn.type = "button";
    okBtn.addEventListener("click", () => backdrop.remove());
    actions.append(okBtn);
    doneBox.append(actions);
    modal.append(doneBox);
  }

  wireBackdropDismiss(backdrop, () => {
    if (step !== "progress") backdrop.remove();
  });
  renderStep();
  document.body.append(backdrop);
}

/** @param {string} action */
async function handleMenuAction(action) {
  // Actions available even while locked
  if (action === "menu_check_updates") {
    await checkForUpdates({ manual: true });
    return;
  }
  if (action === "menu_zoom_in" || action === "menu_zoom_out" || action === "menu_zoom_reset") {
    const cur = Number(currentSettings?.ui_zoom) || 100;
    const next =
      action === "menu_zoom_reset"
        ? 100
        : Math.max(80, Math.min(130, cur + (action === "menu_zoom_in" ? 10 : -10)));
    await updateSettings({ ui_zoom: next });
    showToast(`Zoom de l'interface : ${next} %`);
    return;
  }

  const status = await api({ cmd: "status" }).catch(() => null);
  const unlocked = Boolean(status?.unlocked);

  if (action === "menu_about" || action === "menu_shortcuts" || action === "menu_settings") {
    if (!unlocked) {
      showToast("Déverrouillez LocalVault pour accéder aux paramètres.");
      return;
    }
    settingsOpen = true;
    settingsTab =
      action === "menu_about" ? "about" : action === "menu_shortcuts" ? "shortcuts" : "general";
    await draw();
    return;
  }

  if (!unlocked) {
    if (action.startsWith("menu_account:")) {
      const targetId = action.slice("menu_account:".length);
      unlockAccountId = targetId;
      await draw();
      return;
    }
    showToast("Déverrouillez LocalVault pour effectuer cette action.");
    return;
  }

  if (action === "menu_new_item") {
    settingsOpen = false;
    openNewItemPicker();
    return;
  }
  if (action.startsWith("menu_new_kind:")) {
    const kind = action.slice("menu_new_kind:".length);
    settingsOpen = false;
    openItemEditor(kind, cachedVaults);
    return;
  }
  if (action === "menu_new_vault") {
    settingsOpen = false;
    sidebarCollapsed = false;
    showNewVault = true;
    await draw();
    return;
  }
  if (action === "menu_import") {
    settingsOpen = false;
    activeView = "import";
    await draw();
    return;
  }
  if (action === "menu_export") {
    openExportModal();
    return;
  }
  if (action === "menu_generator") {
    settingsOpen = false;
    activeView = "generator";
    await draw();
    return;
  }
  if (action === "menu_focus_search") {
    settingsOpen = false;
    activeView = "item";
    await draw();
    const input = document.querySelector(".search-input");
    if (input instanceof HTMLInputElement) {
      input.focus();
      input.select();
    }
    return;
  }
  if (action === "menu_toggle_sidebar") {
    sidebarCollapsed = !sidebarCollapsed;
    await draw();
    return;
  }
  if (action === "menu_toggle_reveal_secrets") {
    secretsForceRevealed = !secretsForceRevealed;
    for (const update of secretRowUpdaters) update(secretsForceRevealed);
    showToast(
      secretsForceRevealed
        ? "Secrets affichés sur la fiche courante."
        : "Secrets masqués.",
    );
    return;
  }
  if (action === "menu_add_account") {
    settingsOpen = false;
    addAccountModalOpen = true;
    await draw();
    return;
  }
  if (action === "menu_manage_accounts") {
    settingsOpen = false;
    accountsModalOpen = true;
    await draw();
    return;
  }
  if (action.startsWith("menu_account:")) {
    const targetId = action.slice("menu_account:".length);
    const accList = Array.isArray(status?.accounts) ? status.accounts : [];
    const targetAcc = accList.find((/** @type {any} */ a) => a.id === targetId);
    if (targetAcc && !targetAcc.unlocked) {
      await requestUnlockAccount(targetAcc);
      return;
    }
    await updateSettings({ active_account_id: targetId, active_collection_id: "" });
    navSection = "all";
    activeView = "item";
    await draw();
    return;
  }

  // Item-scoped actions
  if (
    [
      "menu_copy_password",
      "menu_copy_totp",
      "menu_copy_username",
      "menu_edit_item",
      "menu_toggle_favorite",
      "menu_duplicate_item",
      "menu_toggle_archive",
      "menu_delete_item",
    ].includes(action)
  ) {
    if (!selectedItem) {
      showToast("Sélectionnez d'abord un élément.");
      return;
    }
    try {
      const detail = await api({ cmd: "get_item", item_id: selectedItem });
      if (action === "menu_copy_password") {
        if (!detail?.password) {
          showToast("Aucun mot de passe sur cette fiche.");
          return;
        }
        await api({ cmd: "copy", text: detail.password });
        showToast("Mot de passe copié.");
      } else if (action === "menu_copy_totp") {
        if (!detail?.totp) {
          showToast("Aucun code 2FA configuré sur cette fiche.");
          return;
        }
        await api({ cmd: "copy", text: detail.totp });
        showToast("Code 2FA copié.");
      } else if (action === "menu_copy_username") {
        if (!detail?.username) {
          showToast("Aucun identifiant sur cette fiche.");
          return;
        }
        await api({ cmd: "copy", text: detail.username });
        showToast("Identifiant copié.");
      } else if (action === "menu_edit_item") {
        if (detail?.autofill_only) {
          showToast("Modification désactivée en mode Remplissage seul.");
          return;
        }
        openItemEditor(detail.kind, cachedVaults, detail);
      } else if (action === "menu_toggle_favorite") {
        await api({
          cmd: "toggle_favorite",
          item_id: detail.id,
          favorite: !detail.favorite,
        });
        showToast(detail.favorite ? "Retiré des favoris." : "Ajouté aux favoris.");
        await draw();
      } else if (action === "menu_duplicate_item") {
        if (detail?.autofill_only) {
          showToast("Duplication désactivée en mode Remplissage seul.");
          return;
        }
        const copy = await api({
          cmd: "put_item",
          vault_id: detail.vault_id,
          item: {
            kind: detail.kind,
            title: `${detail.title || "Sans titre"} (copie)`,
            urls: Array.isArray(detail.urls) ? detail.urls : [],
            username: detail.username || "",
            password: detail.password || "",
            totp_uri: detail.totp_uri || null,
            notes: detail.notes || "",
            custom_fields: Array.isArray(detail.custom_fields) ? detail.custom_fields : [],
            tags: Array.isArray(detail.tags) ? detail.tags : [],
            favorite: false,
          },
        });
        selectedItem = copy?.id || selectedItem;
        showToast("Élément dupliqué.");
        await draw();
      } else if (action === "menu_toggle_archive") {
        await api({
          cmd: "archive_item",
          item_id: detail.id,
          archived: !detail.archived,
        });
        showToast(detail.archived ? "Élément désarchivé." : "Élément archivé.");
        await draw();
      } else if (action === "menu_delete_item") {
        await api({ cmd: "delete_item", item_id: detail.id });
        selectedItem = "";
        showToast("Élément déplacé dans la corbeille.");
        await draw();
      }
    } catch (error) {
      showToast(errorMessage(error));
    }
  }
}

refreshPendingInvitation()
  .then(() => draw())
  .catch((error) => {
    if (!app) return;
    const wrap = el("section", "", "gate-screen");
    const card = el("div", "", "gate-card");
    card.append(el("h1", "LocalVault", "gate-title"), el("p", errorMessage(error), "gate-error"));
    wrap.append(card);
    app.replaceChildren(wrap);
  });
