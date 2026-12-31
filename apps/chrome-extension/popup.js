const ext = globalThis.browser || globalThis.chrome;
const detect = globalThis.LocalVaultDetect;
const root = document.querySelector("#app");
const popupUrlParams = new URLSearchParams(location.search);

let statusState = {
  ok: false,
  unlocked: false,
  loading: true,
  hostMissing: false,
  offline: false,
  exists: true,
  touchIdAvailable: false,
  touchIdReason: "",
  error: "",
  browserRestricted: false,
  browserAutofillOnly: false,
  browserLocked: false,
  browserPendingAuth: false,
};
let unlockBusy = false;
let unlockBusyLabel = "";
let unlockError = "";
let unlockShowPassword = false;
/** @type {string | null} */
let appUnlockRequestId = null;
let showMasterForm = false;
let browserOverrideState = null;
let unlockWatchTimer = null;
let liveSyncTimer = null;
let lastSyncRevision = null;
let pageInfo = { url: "", domain: "", title: "" };
let siteMatches = [];
let allItems = [];
let identities = [];
let cards = [];
let searchResults = [];
let pendingSave = null;
function compareExtensionItemsAlpha(a, b) {
  return detect.compareItemsAlphabetically(a, b);
}

function compareFavThenAlpha(a, b) {
  const favDiff = (b?.favorite ? 1 : 0) - (a?.favorite ? 1 : 0);
  if (favDiff !== 0) return favDiff;
  return compareExtensionItemsAlpha(a, b);
}

let allVaults = [];
let allAccounts = [];
let enabledVaultIds = [];
let activeAccountScopeId = null;
let activeVaultScopeId = null;
let hydratedFromSnapshot = false;
let snapshotRevision = null;
let snapshotAllItemsComplete = false;
let snapshotVaultFilterKey = "";
let siteMatchesByDomain = {};
let selectSeq = 0;
let loadSeq = 0;

const POPUP_SNAPSHOT_KEY = "lv_popup_snapshot";
/** Outcome of an unlock confirmed in the desktop app, written by the background. */
const APP_UNLOCK_KEY = "lv_app_unlock";
const POPUP_SNAPSHOT_TTL_MS = 30 * 60 * 1000;
const POPUP_SNAPSHOT_MAX_ITEMS = 1500;
const POPUP_SNAPSHOT_MAX_DOMAINS = 20;
const LIST_INITIAL_RENDER_LIMIT = 150;
let listRenderLimit = LIST_INITIAL_RENDER_LIMIT;

let showAccountsDrawer = false;
let editingVaultFilter = false;
let pendingUnlockAccountId = null;
let draftEnabledVaultIds = new Set();

let searchQuery = "";
let searchSeq = 0;
let searchTimer;
let searchPending = false;

function clearSearch() {
  clearTimeout(searchTimer);
  searchSeq++;
  searchPending = false;
  searchQuery = "";
  searchResults = [];
}

// Render authorized summaries immediately. The desktop can also match tags and
// rank partial matches, so merge its answer after typing pauses.
function catalogMatches(query) {
  const terms = query.toLowerCase().split(/\s+/);
  return allItems.filter(item => {
    if (!matchesVaultScope(item) || item.archived || item.deleted) return false;
    const text = [item.title, item.username, ...(item.urls || []), ...(item.tags || [])].join(" ").toLowerCase();
    return terms.every(term => text.includes(term));
  });
}

function updateGlobalSearch(value) {
  clearTimeout(searchTimer);
  const seq = ++searchSeq;
  searchQuery = value;
  const query = value.trim();
  listRenderLimit = LIST_INITIAL_RENDER_LIMIT;
  showFilterMenu = false;
  searchPending = Boolean(query);
  searchResults = query ? catalogMatches(query) : [];
  if (!query) {
    syncSelectionAfterSearch(seq);
    return;
  }
  // Do not request details for every intermediate keystroke.
  if (!isUserEditingRightPane() && rightMode === "detail" &&
      !searchResults.some(item => item.id === selectedId)) {
    selectSeq++;
    selectedId = null;
    selectedDetail = null;
  }
  if (isUserEditingRightPane()) refreshLeftPaneOnly();
  else renderPanesOnly();
  searchTimer = setTimeout(async () => {
    if (seq !== searchSeq || !statusState.unlocked || statusState.browserAutofillOnly) return;
    const response = await send({cmd: "search", query});
    if (seq !== searchSeq || !statusState.unlocked || statusState.browserAutofillOnly) return;
    searchPending = false;
    if (response?.locked || response?.browser_locked) {
      clearSearch();
      await loadState();
      return;
    }
    if (response?.ok === false || !Array.isArray(response?.items)) {
      searchResults = [];
      await syncSelectionAfterSearch(seq);
      return;
    }
    const ranked = response.items.filter(item => matchesVaultScope(item) && !item.archived && !item.deleted);
    const ids = new Set(ranked.map(item => item.id));
    searchResults = [...ranked, ...catalogMatches(query).filter(item => !ids.has(item.id))];
    await syncSelectionAfterSearch(seq);
  }, 140);
}
let activeTabId = null;
let userManuallySelected = false;
let listFilter = "favorites"; // favorites | suggestions | all | identities | cards
let listFilterManuallyChosen = false;
let rightMode = "detail"; // detail | generator | create
let selectedId = null;
let selectedDetail = null;
let failedDetailId = null;
let revealedFields = new Set();
let showTotpSetup = false;
let showRecoverySetup = false;
let showRecoveryCodes = false;
let showMenu = false;
let showFilterMenu = false;
let confirmDelete = false;
let pendingReplaceTotp = null;
let currentAutosubmit = false;
let editMode = false;
let totpInterval = null;
let createKind = "login";
const POPUP_CREATE_DRAFT_KEY = "lvCreateDraft";
let createDraft = null;
let createDraftSaveTimer = null;

function persistCreateDraftSoon() {
  if (!ext.storage?.session) return;
  if (createDraftSaveTimer) clearTimeout(createDraftSaveTimer);
  createDraftSaveTimer = setTimeout(() => {
    createDraftSaveTimer = null;
    if (createDraft && rightMode === "create") {
      ext.storage.session.set({ [POPUP_CREATE_DRAFT_KEY]: createDraft }).catch(() => {});
    }
  }, 120);
}

function clearCreateDraft() {
  createDraft = null;
  if (createDraftSaveTimer) {
    clearTimeout(createDraftSaveTimer);
    createDraftSaveTimer = null;
  }
  if (ext.storage?.session) {
    ext.storage.session.remove(POPUP_CREATE_DRAFT_KEY).catch(() => {});
  }
}

function enterCreateMode(kind = createKind) {
  selectSeq += 1;
  if (totpInterval) {
    clearInterval(totpInterval);
    totpInterval = null;
  }
  createKind = kind;
  rightMode = "create";
  selectedId = null;
  editMode = false;
  showMenu = false;
  showFilterMenu = false;
  draw();
}

function isUserEditingRightPane() {
  return rightMode === "create" || editMode;
}

function refreshLeftPaneOnly() {
  const left = document.getElementById("left-pane");
  if (left) renderLeftPane(left);
}

let genMode = "random"; // random | memorable | pin
let genLength = 20;
let genWords = 4;
let genDigits = true;
let genSymbols = true;
let generatedPassword = "";
let toastTimer = null;

function el(tag, text = "", className = "") {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  if (className) node.className = className;
  return node;
}

/** @param {HTMLInputElement} inp a secret, hidden until the user asks to see it */
function maskedInputRow(inp) {
  inp.autocomplete = "off";
  inp.style.flex = "1";
  const row = el("div");
  row.style.display = "flex";
  row.style.gap = "8px";
  const labels = passwordLabels();
  const toggle = el("button", labels.show, "btn btn-secondary btn-sm");
  toggle.type = "button";
  toggle.addEventListener("click", () => {
    const isHidden = inp.type === "password";
    inp.type = isHidden ? "text" : "password";
    toggle.textContent = isHidden ? labels.hide : labels.show;
  });
  row.append(inp, toggle);
  return row;
}

const SVG_NS = "http://www.w3.org/2000/svg";
const SVG_PATHS = {
  fingerprint: [
    ["path", { d: "M3 11a9 9 0 0 1 18 0v2M6.5 18C8 16 9 14 9 11a3 3 0 0 1 6 0c0 4-1 7-3 10" }],
    ["path", { d: "M3.5 15C5 14 6 13 6 11a6 6 0 0 1 12 0c0 4-.5 6-1.5 8M12 11c0 4-1 6-3 9" }],
  ],
  eye: [
    ["path", { d: "M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0" }],
    ["circle", { cx: "12", cy: "12", r: "3" }],
  ],
  eyeOff: [
    ["path", { d: "M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49" }],
    ["path", { d: "M14.084 14.158a3 3 0 0 1-4.242-4.242" }],
    ["path", { d: "M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143" }],
    ["path", { d: "m2 2 20 20" }],
  ],
  "chevrons-right": [
    ["polyline", { points: "6 17 11 12 6 7" }],
    ["polyline", { points: "13 17 18 12 13 7" }],
  ],
  search: [
    ["circle", { cx: "11", cy: "11", r: "7" }],
    ["line", { x1: "21", y1: "21", x2: "16.65", y2: "16.65" }],
  ],
  key: [
    ["circle", { cx: "7.5", cy: "15.5", r: "4.5" }],
    ["path", { d: "M10.8 12.2 20 3" }],
    ["path", { d: "M16 7 19 10" }],
    ["path", { d: "M19 4 21 6" }],
  ],
  settings: [
    ["circle", { cx: "12", cy: "12", r: "3" }],
    [
      "path",
      {
        d: "M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51h.01a1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z",
      },
    ],
  ],
  pencil: [
    ["path", { d: "M17 3a2.83 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z" }],
  ],
  close: [
    ["line", { x1: "18", y1: "6", x2: "6", y2: "18" }],
    ["line", { x1: "6", y1: "6", x2: "18", y2: "18" }],
  ],
  lock: [
    ["rect", { x: "4", y: "11", width: "16", height: "10", rx: "2" }],
    ["path", { d: "M8 11V7a4 4 0 0 1 8 0v4" }],
  ],
  help: [
    ["circle", { cx: "12", cy: "12", r: "9" }],
    ["path", { d: "M9.1 9a3 3 0 0 1 5.8 1c0 2-3 2.5-3 4" }],
    ["line", { x1: "12", y1: "17.5", x2: "12.01", y2: "17.5" }],
  ],
  alert: [
    ["circle", { cx: "12", cy: "12", r: "9" }],
    ["line", { x1: "12", y1: "8", x2: "12", y2: "12.5" }],
    ["line", { x1: "12", y1: "16.5", x2: "12.01", y2: "16.5" }],
  ],
  plus: [
    ["line", { x1: "12", y1: "5", x2: "12", y2: "19" }],
    ["line", { x1: "5", y1: "12", x2: "19", y2: "12" }],
  ],
  ...LocalVaultVaults.paths,
  "all-items": [
    ["rect", { x: "3", y: "4", width: "18", height: "16", rx: "2.5" }],
    ["line", { x1: "3", y1: "9.5", x2: "21", y2: "9.5" }],
    ["line", { x1: "9", y1: "14", x2: "15", y2: "14" }],
  ],
  suggestions: [
    ["ellipse", { cx: "12", cy: "12", rx: "9", ry: "4", transform: "rotate(45 12 12)" }],
    ["ellipse", { cx: "12", cy: "12", rx: "9", ry: "4", transform: "rotate(-45 12 12)" }],
    ["circle", { cx: "12", cy: "12", r: "2" }],
  ],
  star: [
    [
      "path",
      {
        d: "M12 2.5 14.9 8.4l6.5.9-4.7 4.6 1.1 6.5L12 17.3 6.2 20.4l1.1-6.5-4.7-4.6 6.5-.9L12 2.5Z",
        fill: "currentColor",
      },
    ],
  ],
  check: [["polyline", { points: "5 13 9 17 19 7" }]],
  "chevrons-up-down": [
    ["polyline", { points: "7 9 12 4 17 9" }],
    ["polyline", { points: "7 15 12 20 17 15" }],
  ],
  card: [
    ["rect", { x: "2.5", y: "5", width: "19", height: "14", rx: "2.5" }],
    ["line", { x1: "2.5", y1: "10", x2: "21.5", y2: "10" }],
    ["line", { x1: "6", y1: "15", x2: "10", y2: "15" }],
  ],
  note: [
    ["rect", { x: "5", y: "3", width: "14", height: "18", rx: "2.5" }],
    ["line", { x1: "8.5", y1: "8", x2: "15.5", y2: "8" }],
    ["line", { x1: "8.5", y1: "12", x2: "15.5", y2: "12" }],
    ["line", { x1: "8.5", y1: "16", x2: "12.5", y2: "16" }],
  ],
  identity: [
    ["rect", { x: "2.5", y: "4.5", width: "19", height: "15", rx: "2.5" }],
    ["circle", { cx: "8.5", cy: "10.5", r: "2" }],
    ["path", { d: "M5.5 16c.6-1.7 1.8-2.4 3-2.4s2.4.7 3 2.4" }],
    ["line", { x1: "14", y1: "9.5", x2: "18.5", y2: "9.5" }],
    ["line", { x1: "14", y1: "13", x2: "18.5", y2: "13" }],
    ["line", { x1: "14", y1: "16", x2: "17", y2: "16" }],
  ],
  code: [
    ["polyline", { points: "8 9 4 12 8 15" }],
    ["polyline", { points: "16 9 20 12 16 15" }],
    ["line", { x1: "13.5", y1: "6", x2: "10.5", y2: "18" }],
  ],
  terminal: [
    ["polyline", { points: "4 17 10 12 4 7" }],
    ["line", { x1: "12", y1: "19", x2: "20", y2: "19" }],
  ],
  server: [
    ["rect", { x: "3", y: "4", width: "18", height: "6.5", rx: "2" }],
    ["rect", { x: "3", y: "13.5", width: "18", height: "6.5", rx: "2" }],
    ["circle", { cx: "7", cy: "7.2", r: "0.8", fill: "currentColor" }],
    ["circle", { cx: "7", cy: "16.8", r: "0.8", fill: "currentColor" }],
  ],
  database: [
    ["ellipse", { cx: "12", cy: "6", rx: "8", ry: "3" }],
    ["path", { d: "M4 6v12c0 1.66 3.58 3 8 3s8-1.34 8-3V6" }],
    ["path", { d: "M4 12c0 1.66 3.58 3 8 3s8-1.34 8-3" }],
  ],
  wifi: [
    ["path", { d: "M5 12.6a10 10 0 0 1 14 0" }],
    ["path", { d: "M8.5 16.1a5 5 0 0 1 7 0" }],
    ["circle", { cx: "12", cy: "19.5", r: "1", fill: "currentColor" }],
  ],
  bank: [
    ["path", { d: "M3 10h18M4 10 12 4l8 6M5 10v8M10 10v8M14 10v8M19 10v8M3 18h18M2 21h20" }],
  ],
  license: [
    ["circle", { cx: "12", cy: "9", r: "5.5" }],
    ["path", { d: "M9 14l-1.5 7 4.5-2.5 4.5 2.5L15 14" }],
  ],
};

const POPUP_VIEW_FILTERS = [
  { id: "all", label: "Tous les éléments", icon: "all-items", tone: "tone-slate" },
  { id: "suggestions", label: "Suggestions", icon: "suggestions", tone: "tone-green" },
  { id: "favorites", label: "Favoris", icon: "star", tone: "tone-orange" },
];

const POPUP_CATEGORIES = [
  { id: "login", label: "Identifiants", icon: "lock", tone: "tone-teal", primary: true },
  { id: "card", label: "Cartes de crédit", icon: "card", tone: "tone-blue", primary: true },
  { id: "securenote", label: "Notes sécurisées", icon: "note", tone: "tone-amber", primary: true },
  { id: "identity", label: "Identités", icon: "identity", tone: "tone-green", primary: true },
  { id: "api", label: "Identifiants de l'API", icon: "code", tone: "tone-cyan", primary: true },
  { id: "ssh", label: "Clés SSH", icon: "terminal", tone: "tone-slate", primary: false },
  { id: "server", label: "Serveurs", icon: "server", tone: "tone-indigo", primary: false },
  { id: "database", label: "Bases de données", icon: "database", tone: "tone-purple", primary: false },
  { id: "wifi", label: "Routeurs Wi-Fi", icon: "wifi", tone: "tone-sky", primary: false },
  { id: "bank", label: "Comptes bancaires", icon: "bank", tone: "tone-emerald", primary: false },
  { id: "license", label: "Licences logicielles", icon: "license", tone: "tone-rose", primary: false },
];

function popupCategoryMeta(kind) {
  return POPUP_CATEGORIES.find((c) => c.id === kind) || null;
}

function popupFilterMeta(filterId) {
  if (filterId === "identities") return popupCategoryMeta("identity");
  if (filterId === "cards") return popupCategoryMeta("card");
  return (
    POPUP_VIEW_FILTERS.find((v) => v.id === filterId) ||
    popupCategoryMeta(filterId) ||
    POPUP_VIEW_FILTERS[0]
  );
}

const brandIcon = globalThis.LocalVaultBrandIcon;

// Query the local browser cache first. A vault URL must never become
// the src of an image request or be sent to a third-party favicon service.
const canReadFavicons = ext.runtime.getManifest().permissions.includes("favicon");
const faviconCache = new Map();
const faviconCandidates = new WeakMap();
let defaultFavicon;
const iconLabels = {
  en: { fetch: "Get site icon", saved: "Icon saved", unavailable: "Icon unavailable" },
  fr: { fetch: "Récupérer l’icône du site", saved: "Icône enregistrée", unavailable: "Icône indisponible" },
};
const iconText = iconLabels[document.documentElement.lang.split("-")[0]] || iconLabels.en;
let faviconExclusions = [];
let allowSiteIcons = false;
let iconController = new AbortController();
const iconDownloads = new Map();

function iconPage(pages) {
  if (!allowSiteIcons || pageInfo.incognito || ext.extension?.inIncognitoContext) return null;
  // Only use URLs already parsed by faviconPages. Prefer an exact origin
  // match for entries with multiple sign-in addresses.
  const active = pageInfo.url ? new URL(pageInfo.url) : null;
  const raw = (active && Array.from(pages).find(url => url.startsWith(active.origin + "/"))) ||
    pages.values().next().value;
  if (!raw) return null;
  const page = new URL(raw);
  const host = page.hostname.toLowerCase().replace(/\.$/, "");
  if (
    page.protocol !== "https:" || page.port || page.username || page.password ||
    !host.includes(".") || host.includes(":") || /^\d+(?:\.\d+){3}$/.test(host) ||
    /(?:^|\.)(?:localhost|local|lan|internal|home|invalid|onion|arpa)$/.test(host) ||
    faviconExclusions.some((domain) => host === domain || host.endsWith("." + domain))
  ) return null;
  return page;
}

async function fallbackIcon(page, force = false) {
  if (!page || !statusState.unlocked) return null;
  const signal = iconController.signal;
  const active = pageInfo.url ? new URL(pageInfo.url) : null;
  try {
    const { siteIcon } = await import("./popup-favicons.js");
    if (signal.aborted) return null;
    return await siteIcon(page, { active, iconUrl: pageInfo.iconUrl, force, signal, downloads: iconDownloads });
  } catch {
    return null;
  }
}

async function readBrowserIcon(page) {
  const local = new URL(ext.runtime.getURL("/_favicon/"));
  local.searchParams.set("pageUrl", page);
  local.searchParams.set("size", "64");
  const response = await fetch(local);
  if (!response.ok) return null;
  const blob = await response.blob();
  if (!blob.size || blob.size > 65536) return null;
  // Chromium may omit the content type even when returning a valid PNG.
  const bytes = new Uint8Array(await blob.arrayBuffer());
  const png = [137, 80, 78, 71, 13, 10, 26, 10];
  return png.every((byte, i) => bytes[i] === byte) ? bytes : null;
}

async function lookupFavicon(page) {
  // Chromium returns a successful PNG of its generic globe even for cache misses.
  defaultFavicon ??= readBrowserIcon("https://localvault-favicon.invalid/").catch(() => null);
  const [icon, globe] = await Promise.all([readBrowserIcon(page), defaultFavicon]);
  if (!icon || (icon.length === globe?.length && icon.every((byte, i) => byte === globe[i]))) return null;
  return new Blob([icon], { type: "image/png" });
}

function faviconPages(item) {
  const pages = new Set();
  const roots = new Set();
  const active = pageInfo.url ? new URL(pageInfo.url) : null;
  const urls = Array.isArray(item.urls) && item.urls.length ? item.urls : [item.sitePage];
  for (const raw of urls) {
    if (typeof raw !== "string" || !raw.trim()) continue;
    try {
      const url = new URL(/^https?:\/\//i.test(raw) ? raw : "https://" + raw);
      if (url.username || url.password || !/^https?:$/.test(url.protocol)) continue;
      if (active?.origin === url.origin && active.pathname === url.pathname) pages.add(active.href);
      pages.add(url.href);
      pages.add(url.origin + url.pathname);
      if (active?.origin === url.origin) pages.add(active.href);
      roots.add(url.origin + "/");
    } catch {
      // Ignore malformed URLs from imported entries.
    }
  }
  for (const root of roots) pages.add(root);
  return pages;
}

async function* faviconSources(avatar) {
  const pages = faviconCandidates.get(avatar);
  for (const page of pages) {
    if (!canReadFavicons) break;
    if (!avatar.isConnected) return;
    if (!faviconCache.has(page)) {
      faviconCache.set(page, lookupFavicon(page).catch(() => null));
    }
    const icon = await faviconCache.get(page);
    if (icon) yield icon;
  }
  if (avatar.isConnected) yield await fallbackIcon(iconPage(pages));
}

async function showFavicon(avatar) {
  for await (const icon of faviconSources(avatar)) {
    if (!icon || !avatar.isConnected) return;
    const image = new Image();
    image.alt = "";
    const src = URL.createObjectURL(icon);
    try {
      image.src = src;
      await image.decode();
      if (!avatar.isConnected) return;
      avatar.classList.add("site-icon");
      avatar.firstChild.replaceWith(image);
      return;
    } catch {
      // Keep the existing fallback if the browser cannot decode an icon.
    } finally {
      URL.revokeObjectURL(src);
    }
  }
}

// Only load visible rows, even when the user expands a large vault.
const faviconObserver = new IntersectionObserver((entries) => {
  for (const { target, isIntersecting } of entries) {
    if (!isIntersecting) continue;
    faviconObserver.unobserve(target);
    showFavicon(target);
  }
}, { rootMargin: "80px" });

function buildPopupAvatar(item, isDetail = false) {
  const kind = item?.kind || "login";
  const cat = popupCategoryMeta(kind);
  const logoPath = kind === "login" && brandIcon.forLogin(item);
  const av = el("div", "", `row-avatar${isDetail ? " detail-avatar" : ""} ${kind}`);
  const network = kind === "card" && brandIcon.forCard(item.brand ? item :
    cards.find(card => card.id === item.id && (!item.vault_id || card.vault_id === item.vault_id)) || item);
  if (network) {
    av.append(network);
  } else if (kind !== "login" && cat) {
    av.classList.add(cat.tone);
    av.append(svgIcon(cat.icon, isDetail ? 22 : 17));
  } else if (logoPath) {
    const logo = document.createElement("img");
    logo.src = logoPath;
    logo.alt = "";
    logo.width = logo.height = isDetail ? 38 : 30;
    av.classList.add("brand-logo");
    av.append(logo);
  } else {
    av.append(document.createTextNode(initials(item?.title)));
    if (kind === "login") {
      const pages = faviconPages(item);
      if (pages.size) {
        faviconCandidates.set(av, pages);
        faviconObserver.observe(av);
      }
    }
  }
  if (item?.favorite) {
    av.append(el("span", "★", "row-fav-badge"));
  }
  return av;
}

function svgIcon(name, size = 16) {
  const svg = document.createElementNS(SVG_NS, "svg");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.9");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  for (const [tag, attrs] of SVG_PATHS[name] || []) {
    const child = document.createElementNS(SVG_NS, tag);
    for (const [k, v] of Object.entries(attrs)) child.setAttribute(k, v);
    svg.append(child);
  }
  return svg;
}

const { colorForAccount, vaultImage } = LocalVaultVaults;

function isVaultEnabled(vaultId) {
  if (!enabledVaultIds || enabledVaultIds.length === 0) return true;
  return enabledVaultIds.includes(vaultId);
}

function getVaultById(vaultId, accountId) {
  return allVaults.find((v) => v.id === vaultId &&
    (!accountId || (v.account_id || "primary") === accountId)) || null;
}

function sendOnce(message, timeoutMs) {
  return new Promise((resolve) => {
    let settled = false;
    const timer = timeoutMs == null ? null : setTimeout(() => {
      if (settled) return;
      settled = true;
      resolve({ ok: false, offline: true, connection_error: "unreachable", error: "LocalVault ne répond pas à temps." });
    }, timeoutMs);
    try {
      if (!ext || !ext.runtime || !ext.runtime.id || typeof ext.runtime.sendMessage !== "function") {
        settled = true;
        clearTimeout(timer);
        resolve({ ok: false, transient: true, error: "Contexte d'extension indisponible." });
        return;
      }
      ext.runtime.sendMessage(message, (res) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        const lastErr = ext?.runtime?.lastError;
        if (lastErr) {
          resolve({ ok: false, transient: true, error: lastErr.message || "Erreur d'extension." });
          return;
        }
        resolve(res);
      });
    } catch (err) {
      if (!settled) {
        settled = true;
        clearTimeout(timer);
        resolve({ ok: false, transient: true, error: String(err && err.message ? err.message : err) });
      }
    }
  });
}

async function send(message) {
  // The worker owns the Touch ID request and reports actual port failures.
  const timeoutMs = message?.cmd === "unlock_touch_id" ? null : 8_000;
  const first = await sendOnce(message, timeoutMs);
  if (first && first.transient && message.cmd !== "unlock_touch_id") {
    await new Promise((r) => setTimeout(r, 120));
    const retry = await sendOnce(message, timeoutMs);
    if (retry && retry.transient) {
      return { ok: false, offline: true, error: retry.error };
    }
    return retry;
  }
  return first;
}

function deriveProfilesFromAllItems(items) {
  const list = Array.isArray(items) ? items : [];
  const nextIdentities = [];
  const nextCards = [];
  for (const item of list) {
    if (!item || !item.id) continue;
    if (item.kind === "identity") {
      nextIdentities.push({
        id: item.id,
        kind: "identity",
        title: item.title,
        subtitle: item.username || "Identité",
        favorite: Boolean(item.favorite),
        vault_id: item.vault_id,
      });
    } else if (item.kind === "card") {
      nextCards.push({
        id: item.id,
        kind: "card",
        title: item.title,
        brand: item.brand,
        subtitle: item.subtitle || item.username || "Carte",
        favorite: Boolean(item.favorite),
        vault_id: item.vault_id,
      });
    }
  }
  identities = nextIdentities.sort(compareExtensionItemsAlpha);
  cards = nextCards.sort(compareExtensionItemsAlpha);
}

async function resolveActiveTabInfo() {
  const [queried] = await ext.tabs.query({ active: true, currentWindow: true });
  const tab = queried || null;
  activeTabId = tab?.id || null;
  if (tab && tab.url && /^https?:\/\//i.test(tab.url)) {
    const parsed = new URL(tab.url);
    pageInfo = {
      url: tab.url,
      domain: detect.localProject(parsed.href) || parsed.hostname.replace(/^www\./, ""),
      title: tab.title || parsed.hostname,
      iconUrl: tab.favIconUrl || "",
      incognito: Boolean(tab.incognito),
    };
  } else {
    pageInfo = { url: "", domain: "", title: "", incognito: Boolean(tab?.incognito) };
  }
}

async function hydratePopupSnapshot(preloadedSession = null) {
  if (!preloadedSession && !ext.storage?.session) return false;
  try {
    if (ext.storage?.local) {
      const lockState = await ext.storage.local
        .get(["lv_browser_locked", "lv_browser_enrolled"])
        .catch(() => ({}));
      if (!lockState || lockState.lv_browser_locked || !lockState.lv_browser_enrolled) return false;
    }
    const data = preloadedSession || (await ext.storage.session.get(POPUP_SNAPSHOT_KEY));
    const snap = data && data[POPUP_SNAPSHOT_KEY];
    if (!snap || !snap.unlocked || Date.now() - Number(snap.savedAt || 0) > POPUP_SNAPSHOT_TTL_MS) {
      return false;
    }
    statusState.ok = true;
    statusState.unlocked = true;
    statusState.loading = false;
    statusState.offline = false;
    statusState.hostMissing = false;
    statusState.browserRestricted = Boolean(snap.browserRestricted);
    statusState.browserAutofillOnly = Boolean(snap.browserAutofillOnly);
    allAccounts = Array.isArray(snap.allAccounts) ? snap.allAccounts : [];
    allVaults = Array.isArray(snap.allVaults) ? snap.allVaults : [];
    enabledVaultIds = Array.isArray(snap.enabledVaultIds) ? snap.enabledVaultIds : [];
    allItems = Array.isArray(snap.allItems) ? snap.allItems : [];
    deriveProfilesFromAllItems(allItems);
    snapshotRevision = typeof snap.revision === "number" ? snap.revision : null;
    snapshotAllItemsComplete = Boolean(snap.allItemsComplete);
    snapshotVaultFilterKey = typeof snap.vaultFilterKey === "string" ? snap.vaultFilterKey : "";
    siteMatchesByDomain =
      snap.siteMatchesByDomain && typeof snap.siteMatchesByDomain === "object"
        ? { ...snap.siteMatchesByDomain }
        : {};
    if (pageInfo.domain && Array.isArray(siteMatchesByDomain[pageInfo.domain])) {
      // Re-rank the domain snapshot for this page, without storing browsing paths.
      const urlsById = new Map(allItems.map(item => [item.id, item.urls]));
      const cached = siteMatchesByDomain[pageInfo.domain].filter(detect.isLoginSuggestion).map(item => ({ ...item, urls: urlsById.get(item.id) }));
      siteMatches = detect.rankLoginMatchesForQuery(cached, "", "", pageInfo.url);
    }
    if (siteMatches.some(matchesVaultScope)) {
      listFilter = "suggestions";
    } else if (typeof snap.listFilter === "string" && snap.listFilter) {
      listFilter = snap.listFilter;
    }
    if (!generatedPassword) regenPassword();
    hydratedFromSnapshot = true;
    return true;
  } catch {
    return false;
  }
}

function persistPopupSnapshot() {
  if (!ext.storage?.session) return;
  if (!statusState.unlocked) {
    clearPopupSnapshot();
    return;
  }
  // Only non-secret list metadata is cached in memory-only session storage for instant open.
  const lightweightItems = allItems.slice(0, POPUP_SNAPSHOT_MAX_ITEMS).map((item) => ({
    id: item.id,
    kind: item.kind,
    title: item.title,
    username: item.username,
    has_totp: Boolean(item.has_totp),
    favorite: Boolean(item.favorite),
    vault_id: item.vault_id,
    urls: Array.isArray(item.urls) ? item.urls.slice(0, 2) : [],
  }));
  if (pageInfo.domain) {
    siteMatchesByDomain[pageInfo.domain] = siteMatches.slice(0, 30).map((m) => ({
      id: m.id,
      kind: m.kind || "login",
      title: m.title,
      username: m.username,
      favorite: Boolean(m.favorite),
      vault_id: m.vault_id,
      has_totp: Boolean(m.has_totp),
      brandIcon: brandIcon.forLogin({ ...m, sitePage: pageInfo.url }),
      _recentScore: Number(m._recentScore) || 0,
      _recentAt: Number(m._recentAt) || 0,
    }));
    const domainKeys = Object.keys(siteMatchesByDomain);
    if (domainKeys.length > POPUP_SNAPSHOT_MAX_DOMAINS) {
      for (const oldKey of domainKeys.slice(0, domainKeys.length - POPUP_SNAPSHOT_MAX_DOMAINS)) {
        delete siteMatchesByDomain[oldKey];
      }
    }
  }
  ext.storage.session
    .set({
      [POPUP_SNAPSHOT_KEY]: {
        savedAt: Date.now(),
        unlocked: true,
        revision: snapshotRevision,
        allItemsComplete: allItems.length <= POPUP_SNAPSHOT_MAX_ITEMS && snapshotAllItemsComplete,
        vaultFilterKey: scopeFilterKey(),
        browserRestricted: Boolean(statusState.browserRestricted),
        browserAutofillOnly: Boolean(statusState.browserAutofillOnly),
        allAccounts,
        allVaults,
        enabledVaultIds,
        allItems: lightweightItems,
        siteMatchesByDomain,
        activeAccountScopeId,
        activeVaultScopeId,
        listFilter,
      },
    })
    .catch(() => {});
}

function clearPopupSnapshot() {
  if (!ext.storage?.session) return;
  ext.storage.session.remove(POPUP_SNAPSHOT_KEY).catch(() => {});
}

function initials(title) {
  const clean = String(title || "?").trim();
  const words = clean.split(/\s+/).filter(Boolean);
  if (words.length >= 2) return (words[0][0] + words[1][0]).toUpperCase();
  return clean.slice(0, 2).toUpperCase();
}

function showToast(message) {
  document.querySelector(".toast")?.remove();
  if (toastTimer) clearTimeout(toastTimer);
  const node = el("div", message, "toast");
  document.body.append(node);
  toastTimer = setTimeout(() => node.remove(), 1800);
}

async function copyText(value, label) {
  if (!value) return;
  await navigator.clipboard.writeText(value);
  if (selectedId && pageInfo.url && siteMatches.some((m) => m.id === selectedId)) {
    send({ cmd: "record-item-usage", itemId: selectedId, url: pageInfo.url, tabId: activeTabId }).catch(
      () => {},
    );
  }
  showToast(`${label} copié`);
}

function regenPassword() {
  generatedPassword = detect.generateSmartPassword({
    mode: genMode,
    length: genMode === "pin" ? Math.min(12, Math.max(4, genLength)) : genLength,
    words: genWords,
    digits: genDigits,
    symbols: genSymbols,
  });
}

function buildColoredPasswordNode(password) {
  const box = el("div", "", "gen-box");
  for (const ch of String(password || "")) {
    if (/\d/.test(ch)) box.append(el("span", ch, "pw-digit"));
    else if (/[^a-zA-Z0-9]/.test(ch)) box.append(el("span", ch, "pw-symbol"));
    else box.append(document.createTextNode(ch));
  }
  return box;
}

async function refreshVaultCatalog(currentLoadSeq, targetRevision, vaultFilterKey) {
  const [vaultsRes, itemsRes] = await Promise.all([
    send({ cmd: "vaults", ignoreVaultFilter: true }),
    statusState.browserAutofillOnly ? Promise.resolve({ items: [] }) : send({ cmd: "list_items" }),
  ]);
  if (currentLoadSeq !== loadSeq || !statusState.unlocked) return;

  allVaults = vaultsRes && Array.isArray(vaultsRes.vaults) ? vaultsRes.vaults : [];
  if (vaultsRes && Array.isArray(vaultsRes.accounts) && vaultsRes.accounts.length > 0) {
    allAccounts = vaultsRes.accounts;
  } else {
    const accMap = new Map();
    for (const v of allVaults) {
      const accId = v.account_id || "primary";
      if (!accMap.has(accId)) {
        accMap.set(accId, {
          id: accId,
          name: v.account_name || "Compte personnel",
          color: v.account_color || "blue",
          unlocked: true,
        });
      }
    }
    allAccounts = [...accMap.values()];
  }
  if (!pendingUnlockAccountId && ext.storage?.session) {
    try {
      const sess = await ext.storage.session.get("pendingUnlockAccountId");
      if (typeof sess?.pendingUnlockAccountId === "string" && sess.pendingUnlockAccountId) {
        pendingUnlockAccountId = sess.pendingUnlockAccountId;
      }
    } catch {}
  }
  if (pendingUnlockAccountId) {
    const unlockedAcc = allAccounts.find(
      (a) => a.id === pendingUnlockAccountId && a.unlocked !== false,
    );
    if (unlockedAcc) {
      pendingUnlockAccountId = null;
      ext.storage?.session?.remove("pendingUnlockAccountId").catch(() => {});
    }
  }
  const catalog = Array.isArray(itemsRes?.items) ? itemsRes.items.slice().sort(compareExtensionItemsAlpha) : [];
  if (!statusState.browserAutofillOnly && catalog.some(item => item.kind === "card" && !item.autofill_only)) {
    const profiles = await send({cmd: "autofill_profiles"});
    if (currentLoadSeq !== loadSeq || !statusState.unlocked || statusState.browserAutofillOnly) return;
    const networks = new Map((profiles?.cards || []).map(card => [card.id, card]));
    for (const item of catalog) {
      const card = networks.get(item.id);
      if (item.kind === "card" && !item.autofill_only && card && card.vault_id === item.vault_id) {
        item.brand = detect.cardNetwork(card.brand);
      }
    }
  }
  allItems = catalog;
  deriveProfilesFromAllItems(allItems);
  if (searchQuery.trim() && !statusState.browserAutofillOnly) {
    updateGlobalSearch(searchQuery);
  }
  snapshotRevision = typeof targetRevision === "number" ? targetRevision : snapshotRevision;
  snapshotAllItemsComplete = !statusState.browserAutofillOnly;
  snapshotVaultFilterKey = vaultFilterKey;
  hydratedFromSnapshot = false;
  persistPopupSnapshot();

  if (!statusState.browserAutofillOnly && !listFilterManuallyChosen) {
    const hasScopedMatches = siteMatches.some(matchesVaultScope);
    const hasFavorites = allItems.some((item) => item.favorite && matchesVaultScope(item));
    if (hasScopedMatches) {
      listFilter = "suggestions";
    } else if (hasFavorites) {
      listFilter = "favorites";
    } else if (allItems.length > 0) {
      listFilter = "all";
    } else {
      listFilter = "favorites";
    }
  }

  if (rightMode === "detail" && !selectedId && !editMode) {
    const visible = getVisibleList();
    if (visible[0]) {
      await selectItem(visible[0].id, true, { allowInterruptEdit: false });
      return;
    }
  }
  if (isUserEditingRightPane()) {
    refreshLeftPaneOnly();
    return;
  }
  draw();
}

async function loadState(preloadedSession = null, openingStatus = null, polledStatus = null) {
  const currentLoadSeq = ++loadSeq;
  let session = preloadedSession;
  if (!session) {
    const [, fetchedSession] = await Promise.all([
      resolveActiveTabInfo(),
      ext.storage.session
        ? ext.storage.session.get(["pendingSave", "openCreateKind"])
        : Promise.resolve({}),
    ]);
    session = fetchedSession || {};
  }
  const pending = session.pendingSave?.[activeTabId] || session.pendingSave;
  pendingSave = globalThis.localVaultSetupTab !== activeTabId && !detect.isRecoveryCodesPage(pageInfo.url) &&
    pending?.tabId === activeTabId && (pending.expiresAt === null || pending.expiresAt > Date.now()) &&
    pageInfo.url && new URL(pending.url).origin === new URL(pageInfo.url).origin ? pending : null;
  if (session.openCreateKind) {
    createKind = session.openCreateKind;
    rightMode = "create";
    ext.storage.session.remove("openCreateKind").catch(() => {});
  }
  const urlParams = new URLSearchParams(location.search);
  if (urlParams.get("create")) {
    createKind = urlParams.get("create");
    rightMode = "create";
  }

  const wasAutofillOnly = statusState.browserAutofillOnly;
  const wasHydrated = hydratedFromSnapshot && statusState.unlocked;
  if (!wasHydrated) {
    statusState.loading = true;
  }

  let status = null;
  let scopeRes = null;
  let prefsRes = null;
  let overrideRes = null;
  try {
    // The unlock screen needs only a fresh status. Preferences and the
    // browser's password-manager settings belong to the unlocked view.
    status = polledStatus || await (openingStatus || send({ cmd: "status" }));
    if (currentLoadSeq !== loadSeq) return;
    if (openingStatus && status?.ok && status.unlocked) {
      const heading = root.querySelector(".offline-card h2");
      if (heading) {
        const labels = {
          en: "Loading entries…", fr: "Chargement des fiches…", es: "Cargando entradas…",
          it: "Caricamento delle voci…", de: "Einträge werden geladen…", pt: "A carregar entradas…",
        };
        const language = (ext.i18n?.getUILanguage?.() || navigator.language || "en").split("-")[0];
        heading.textContent = labels[language] || labels.en;
      }
    }
    if (status?.unlocked) {
      [scopeRes, prefsRes, overrideRes] = await Promise.all([
        ext.storage.local.get("lv_suggestion_scope"),
        send({ cmd: "get-prefs" }),
        send({ cmd: "get-browser-override-status" }),
      ]);
    }
  } catch (err) {
    status = { ok: false, offline: true, error: String(err && err.message ? err.message : err) };
  }
  if (currentLoadSeq !== loadSeq) return;
  if (scopeRes) {
    const scope = scopeRes.lv_suggestion_scope;
    activeAccountScopeId = scope?.accountId || null;
    activeVaultScopeId = scope?.vaultId || null;
  }
  if (overrideRes) {
    browserOverrideState = overrideRes;
  }

  faviconExclusions = Array.isArray(prefsRes?.excludedDomains) ? prefsRes.excludedDomains : [];
  allowSiteIcons = prefsRes?.desktopIntegration === true;
  enabledVaultIds =
    prefsRes && Array.isArray(prefsRes.enabledVaultIds) ? prefsRes.enabledVaultIds : [];

  // A session snapshot is only a rendering optimization. Wait for the
  // desktop's current lock state, revision and permissions before showing it.
  const unlocked = status?.ok === true && status.unlocked === true;
  const snapshot = session[POPUP_SNAPSHOT_KEY];
  if (
    openingStatus && unlocked && snapshot &&
    typeof status.revision === "number" && snapshot.revision === status.revision &&
    snapshot.vaultFilterKey === scopeFilterKey() &&
    Boolean(snapshot.browserRestricted) === Boolean(status.browser_restricted) &&
    Boolean(snapshot.browserAutofillOnly) === Boolean(status.browser_autofill_only) &&
    await hydratePopupSnapshot(session)
  ) {
    if (currentLoadSeq !== loadSeq) return;
    if (!isUserEditingRightPane() && !selectedId) selectedId = getVisibleList()[0]?.id || null;
    draw();
  }

  statusState = {
    ok: unlocked,
    unlocked,
    loading: false,
    hostMissing: Boolean(status && status.hostMissing),
    offline: Boolean(status && status.offline),
    connectionError: status?.connection_error || "",
    exists: status && typeof status.exists === "boolean" ? status.exists : true,
    touchIdAvailable: Boolean(status && status.touch_id_available),
    toolbarTouch: status?.toolbar_touch === true && !navigator.userAgent.includes('Firefox/'),
    touchIdReason: status && status.touch_id_reason ? status.touch_id_reason : "",
    error: status && status.error ? status.error : "",
    browserRestricted: Boolean(status && status.browser_restricted),
    browserAutofillOnly: Boolean(status && status.browser_autofill_only),
    browserLocked: Boolean(status && status.browser_locked),
    browserPendingAuth: Boolean(status && status.browser_pending_auth),
  };
  if (statusState.unlocked) {
    unlockError = "";
    unlockBusy = false;
    unlockBusyLabel = "";
    showMasterForm = false;
    if (status && typeof status.revision === "number") {
      lastSyncRevision = status.revision;
    }
    stopUnlockWatch();
    startLiveSyncWatch();
  } else {
    stopLiveSyncWatch();
    await restoreAppUnlock();
    if (currentLoadSeq !== loadSeq) return;
    if (!unlockBusy) {
      showMasterForm = Boolean(
        status?.resume_password || !statusState.touchIdAvailable || popupUrlParams.has("create"),
      );
      unlockShowPassword = false;
    }
    if (statusState.connectionError === "denied") stopUnlockWatch();
    else startUnlockWatch();
  }

  if (statusState.browserAutofillOnly) {
    if (!wasAutofillOnly) clearSearch();
    listFilter = "suggestions";
    if (rightMode === "create" || rightMode === "generator") {
      rightMode = "detail";
    }
    pendingSave = null;
  }

  if (!generatedPassword) regenPassword();

  if (!statusState.unlocked) {
    clearSearch();
    selectSeq++;
    allVaults = [];
    allAccounts = [];
    activeAccountScopeId = null;
    activeVaultScopeId = null;
    siteMatches = [];
    siteMatchesByDomain = {};
    allItems = [];
    identities = [];
    cards = [];
    selectedId = null;
    selectedDetail = null;
    revealedFields = new Set();
    if (totpInterval) {
      clearInterval(totpInterval);
      totpInterval = null;
    }
    snapshotRevision = null;
    snapshotAllItemsComplete = false;
    snapshotVaultFilterKey = "";
    hydratedFromSnapshot = false;
    clearPopupSnapshot();
    if (status?.touch_pending && !unlockBusy) {
      await startTouchUnlock(true, true);
      return;
    }
    // Only the first live status of an actual toolbar popup may prompt.
    // Never prompt on a background poll, a first authorization or a lock.
    if (
      openingStatus && status?.ok === true && status.unlocked === false &&
      statusState.exists && !statusState.offline && !statusState.hostMissing &&
      !statusState.browserPendingAuth && !unlockBusy && !showMasterForm &&
      !session.openCreateKind &&
      navigator.platform.startsWith("Mac") &&
      ext.extension?.getViews?.({ type: "popup" }).includes(window)
    ) {
      await startTouchUnlock(true);
    }
    return;
  }

  // Priority 1 fast path: fetch ONLY current-site matches first so the 2FA code
  // appears immediately without waiting behind full-vault list_items decryption.
  const matchRes = pageInfo.url
    ? await send({ cmd: "matches", url: pageInfo.url, tabId: activeTabId })
    : { matches: [] };
  if (currentLoadSeq !== loadSeq) return;

  if (matchRes?.offline || matchRes?.hostMissing) {
    // Drop any snapshot and let the existing read-only watch reconnect.
    return loadState(session, null, matchRes);
  }
  siteMatches =
    matchRes && Array.isArray(matchRes.matches)
      ? detect.rankLoginMatchesForQuery(matchRes.matches, "", "", pageInfo.url)
      : [];

  if (!statusState.browserAutofillOnly && !listFilterManuallyChosen) {
    const hasScopedMatches = siteMatches.some(matchesVaultScope);
    const hasFavorites = allItems.some((item) => item.favorite && matchesVaultScope(item));
    if (hasScopedMatches) {
      listFilter = "suggestions";
    } else if (hasFavorites) {
      listFilter = "favorites";
    } else if (allItems.length > 0) {
      listFilter = "all";
    } else {
      listFilter = "favorites";
    }
  }

  let revealedOnFastPath = false;
  if (rightMode === "detail" && !editMode) {
    const visible = getVisibleList();
    const useTopSuggestion = listFilter === "suggestions" && !searchQuery.trim() &&
      !userManuallySelected && siteMatches.some(item => item.id === visible[0]?.id);
    const keepSelected = !useTopSuggestion && selectedId && visible.some((item) => item.id === selectedId);
    const first = keepSelected ? { id: selectedId } : visible[0];
    if (first) {
      selectedId = first.id;
      if (!isUserEditingRightPane()) draw();
      await selectItem(first.id, true, { allowInterruptEdit: false });
      revealedOnFastPath = true;
    } else {
      selectedId = null;
      selectedDetail = null;
    }
  }

  if (currentLoadSeq !== loadSeq) return;

  // Priority 2: reuse cached vault catalog when revision & vault filter are unchanged;
  // otherwise refresh in the background so the already-displayed 2FA stays instant.
  const vaultFilterKey = scopeFilterKey();
  const catalogCacheValid =
    typeof status.revision === "number" &&
    snapshotRevision !== null &&
    status.revision === snapshotRevision &&
    snapshotVaultFilterKey === vaultFilterKey &&
    allVaults.length > 0 &&
    (statusState.browserAutofillOnly || snapshotAllItemsComplete);

  if (catalogCacheValid) {
    hydratedFromSnapshot = false;
    persistPopupSnapshot();
    return;
  }

  if (revealedOnFastPath) {
    refreshVaultCatalog(currentLoadSeq, status.revision, vaultFilterKey).catch(() => {});
  } else {
    await refreshVaultCatalog(currentLoadSeq, status.revision, vaultFilterKey);
  }
}

async function selectItem(itemId, redraw = true, options = {}) {
  const allowInterruptEdit = options.allowInterruptEdit !== false;
  if (!allowInterruptEdit && isUserEditingRightPane()) return;
  const reqSeq = ++selectSeq;
  const changedItem = selectedDetail?.id !== itemId;
  selectedId = itemId;
  failedDetailId = null;
  if (changedItem) selectedDetail = null;
  rightMode = "detail";
  revealedFields = new Set();
  showTotpSetup = false;
  showRecoverySetup = false;
  showRecoveryCodes = false;
  showMenu = false;
  confirmDelete = false;
  pendingReplaceTotp = null;
  editMode = false;
  if (totpInterval) {
    clearInterval(totpInterval);
    totpInterval = null;
  }
  if (changedItem && redraw && allowInterruptEdit) renderPanesOnly();
  const [detail, autosubmitRes] = await Promise.all([
    send({ cmd: "reveal", itemId }),
    pageInfo.domain ? send({ cmd: "autosubmit", domain: pageInfo.domain }) : Promise.resolve(false),
  ]);
  if (reqSeq !== selectSeq) return;
  if (!allowInterruptEdit && isUserEditingRightPane()) return;
  selectedDetail =
    detail && detail.ok !== false
      ? {
          ...detail,
          brandIcon: siteMatches.some(m => m.id === itemId)
            ? brandIcon.forLogin({ ...detail, sitePage: pageInfo.url })
            : undefined,
          id: detail.item_id || itemId,
          _totpExpiresAt: detail.totp
            ? Date.now() + Math.max(1, Number(detail.totp_seconds || 30)) * 1000
            : 0,
        }
      : null;
  if (!selectedDetail) failedDetailId = itemId;
  if (pageInfo.domain) {
    currentAutosubmit = Boolean(autosubmitRes);
  }
  if (redraw) renderPanesOnly();
}

// Asked for from a page's new password menu, for an identity that has none yet.
async function editUsualPassword(itemId) {
  await selectItem(itemId, false);
  if (selectedDetail?.id !== itemId) return draw();
  editMode = selectedDetail.kind === "identity" && !selectedDetail.autofill_only && !statusState.browserAutofillOnly;
  draw();
  document.querySelector("#right-pane [data-usual-password]")?.focus();
}

function scopeFilterKey() {
  return JSON.stringify([enabledVaultIds, activeAccountScopeId, activeVaultScopeId]);
}

function matchesVaultScope(item) {
  if (!isVaultEnabled(item.vault_id)) return false;
  if (!activeVaultScopeId) return true;
  return item.vault_id === activeVaultScopeId &&
    (!item.account_id || item.account_id === activeAccountScopeId);
}

function getVisibleList() {
  if (searchQuery.trim()) {
    // Preserve relevance ordering returned by desktop `rank_search_items`
    // (relevance score descending, then normalized service & username ascending).
    return searchResults
      .filter(matchesVaultScope)
      .map((item) => ({
        id: item.id,
        kind: item.kind || "login",
        title: item.title,
        urls: item.urls,
        has_totp: item.has_totp,
        subtitle: item.username || item.kind || "",
        favorite: Boolean(item.favorite),
      }));
  }
  if (listFilter === "identities" || listFilter === "identity") {
    return identities.filter(matchesVaultScope).sort(compareFavThenAlpha);
  }
  if (listFilter === "cards" || listFilter === "card") {
    return cards.filter(matchesVaultScope).sort(compareFavThenAlpha);
  }
  if (listFilter === "favorites") {
    return allItems
      .filter((item) => item.favorite && matchesVaultScope(item))
      .sort(compareExtensionItemsAlpha)
      .map((item) => ({
        id: item.id,
        kind: item.kind || "login",
        title: item.title,
        urls: item.urls,
        has_totp: item.has_totp,
        subtitle: item.username || "",
        favorite: true,
      }));
  }
  if (listFilter === "all") {
    return allItems
      .filter(matchesVaultScope)
      .map((item) => ({
        id: item.id,
        kind: item.kind || "login",
        title: item.title,
        urls: item.urls,
        has_totp: item.has_totp,
        subtitle: item.username || "",
        favorite: Boolean(item.favorite),
      }));
  }
  if (popupCategoryMeta(listFilter)) {
    return allItems
      .filter((item) => (item.kind || "login") === listFilter && matchesVaultScope(item))
      .sort(compareFavThenAlpha)
      .map((item) => ({
        id: item.id,
        kind: item.kind || "login",
        title: item.title,
        urls: item.urls,
        has_totp: item.has_totp,
        subtitle: item.username || popupCategoryMeta(listFilter)?.label || "",
        favorite: Boolean(item.favorite),
      }));
  }

  // Site suggestions cover every account in scope, independently of the form email.
  const out = [];
  const seen = new Set();
  for (const m of siteMatches.filter(matchesVaultScope)) {
    if (seen.has(m.id)) continue;
    seen.add(m.id);
    out.push({
      id: m.id,
      kind: m.kind || "login",
      title: m.title,
      urls: m.urls,
      sitePage: pageInfo.url,
      has_totp: m.has_totp,
      brandIcon: m.brandIcon,
      subtitle: m.username || pageInfo.domain,
      favorite: Boolean(m.favorite),
    });
  }
  if (out.length) return out;
  for (const fav of allItems.filter((item) => item.favorite && matchesVaultScope(item))) {
    if (fav.kind === "login" && !detect.matchesProject(fav, detect.localProject(pageInfo.url))) continue;
    if (seen.has(fav.id) || !(fav.kind === "identity" || fav.kind === "card" || detect.isLoginSuggestion(fav))) continue;
    seen.add(fav.id);
    out.push({
      id: fav.id,
      kind: fav.kind || "login",
      title: fav.title,
      urls: fav.urls,
      has_totp: fav.has_totp,
      subtitle: fav.username || (fav.kind === "identity" ? "Identité" : fav.kind === "card" ? "Carte" : ""),
      favorite: true,
    });
  }
  for (const id of identities.filter(matchesVaultScope).sort(compareFavThenAlpha).slice(0, 6)) {
    if (seen.has(id.id)) continue;
    seen.add(id.id);
    out.push({
      id: id.id,
      kind: "identity",
      title: id.title,
      subtitle: id.subtitle || "Identité",
      favorite: Boolean(id.favorite),
    });
  }
  for (const c of cards.filter(matchesVaultScope).sort(compareFavThenAlpha).slice(0, 6)) {
    if (seen.has(c.id)) continue;
    seen.add(c.id);
    out.push({
      id: c.id,
      kind: "card",
      title: c.title,
      subtitle: c.subtitle || c.brand || "Carte",
      favorite: Boolean(c.favorite),
    });
  }
  return out;
}

async function performLock() {
  showAccountsDrawer = false;
  editingVaultFilter = false;
  clearPopupSnapshot();
  await send({ cmd: "lock" });
  await loadState();
  draw();
}

function renderLockButtonWithMenu() {
  const lockBtn = el("button", "", "icon-btn");
  lockBtn.type = "button";
  lockBtn.title = "Verrouiller LocalVault";
  lockBtn.setAttribute("aria-label", "Verrouiller LocalVault");
  lockBtn.disabled = !statusState.unlocked;
  lockBtn.append(svgIcon("lock", 16));
  lockBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    performLock();
  });
  return lockBtn;
}

function showLockIcon() {
  return !statusState.loading && !statusState.unlocked && !statusState.hostMissing &&
    !statusState.offline && statusState.exists;
}

function renderTopbar() {
  const bar = el("header", "", "topbar");

  const brandBtn = el("button", "", `brand-btn${showAccountsDrawer ? " active" : ""}`);
  brandBtn.type = "button";
  brandBtn.title = statusState.unlocked ? "Comptes et coffres" : "Paramètres LocalVault";
  brandBtn.setAttribute("aria-label", brandBtn.title);
  const img = document.createElement("img");
  img.src = showLockIcon() ? "icons/icon-locked-32.png" : "icons/icon-32.png";
  img.alt = "LocalVault";
  brandBtn.append(img);
  const chev = el("span", "", "brand-chevrons");
  chev.append(svgIcon("chevrons-right", 14));
  brandBtn.append(chev);
  const scopedSiteMatchesCount = siteMatches.filter(matchesVaultScope).length;
  if (scopedSiteMatchesCount > 0 && !showAccountsDrawer) {
    brandBtn.append(
      el("span", scopedSiteMatchesCount > 9 ? "9+" : String(scopedSiteMatchesCount), "brand-badge"),
    );
  }
  brandBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    if (!statusState.unlocked) {
      ext.runtime.openOptionsPage();
      return;
    }
    showAccountsDrawer = !showAccountsDrawer;
    editingVaultFilter = false;
    draw();
  });

  const settingsBtn = el("button", "", "icon-btn");
  settingsBtn.type = "button";
  settingsBtn.title = "Paramètres";
  settingsBtn.setAttribute("aria-label", "Paramètres");
  settingsBtn.append(svgIcon("settings", 17));
  settingsBtn.addEventListener("click", () => ext.runtime.openOptionsPage());

  const lockControl = renderLockButtonWithMenu();

  if (statusState.browserAutofillOnly) {
    const searchBox = el("div", "", "search-box");
    const sIcon = el("span", "", "search-icon");
    sIcon.append(svgIcon("search", 14));
    searchBox.append(sIcon);
    const input = document.createElement("input");
    input.type = "search";
    input.className = "search-input";
    input.placeholder = "Filtrer les identifiants de ce site…";
    input.value = searchQuery;
    input.disabled = !statusState.unlocked;
    input.addEventListener("input", async () => {
      const seq = ++searchSeq;
      searchQuery = input.value;
      const needle = searchQuery.trim().toLowerCase();
      searchResults = needle
        ? siteMatches.filter(
            (m) =>
              (m.title || "").toLowerCase().includes(needle) ||
              (m.username || "").toLowerCase().includes(needle),
          )
        : [];
      await syncSelectionAfterSearch(seq);
    });
    searchBox.append(input);

    bar.append(brandBtn, searchBox, lockControl, settingsBtn);
    return bar;
  }

  const searchBox = el("div", "", "search-box");
  const sIcon = el("span", "", "search-icon");
  sIcon.append(svgIcon("search", 14));
  searchBox.append(sIcon);
  const input = document.createElement("input");
  input.type = "search";
  input.className = "search-input";
  input.placeholder = "Rechercher dans LocalVault";
  input.value = searchQuery;
  input.disabled = !statusState.unlocked;
  input.addEventListener("input", () => updateGlobalSearch(input.value));
  searchBox.append(input);

  const genBtn = el("button", "", `icon-btn${rightMode === "generator" ? " active" : ""}`);
  genBtn.type = "button";
  genBtn.title = "Générateur de mot de passe";
  genBtn.setAttribute("aria-label", "Générateur de mot de passe");
  genBtn.append(svgIcon("key", 17));
  genBtn.addEventListener("click", () => {
    rightMode = "generator";
    selectedId = null;
    draw();
  });

  const addBtn = el("button", "", "add-btn");
  addBtn.type = "button";
  addBtn.title = "Nouvel élément";
  addBtn.setAttribute("aria-label", "Nouvel élément");
  addBtn.disabled = !statusState.unlocked;
  addBtn.append(svgIcon("plus", 18));
  addBtn.addEventListener("click", () => {
    enterCreateMode(createKind);
  });

  bar.append(brandBtn, searchBox, genBtn, lockControl, settingsBtn, addBtn);
  return bar;
}

function renderLeftPane(left) {
  left.replaceChildren();

  const filterBar = el("div", "", "filter-bar");
  if (statusState.browserAutofillOnly) {
    const scopedMatchesCount = siteMatches.filter(matchesVaultScope).length;
    filterBar.append(
      el(
        "div",
        `Ce site · ${scopedMatchesCount} identifiant${scopedMatchesCount > 1 ? "s" : ""} (Remplissage seul)`,
        "note",
      ),
    );
  } else {
    const scopedItems = allItems.filter(matchesVaultScope);
    const countsByKind = new Map();
    for (const entry of scopedItems) {
      const k = entry.kind || "login";
      countsByKind.set(k, (countsByKind.get(k) || 0) + 1);
    }
    const activeMeta = popupFilterMeta(searchQuery.trim() ? "all" : listFilter);
    const triggerWrap = el("div", "", "filter-menu-wrap");
    const trigger = el("button", "", `filter-trigger${showFilterMenu ? " open" : ""}`);
    trigger.type = "button";
    trigger.setAttribute("aria-haspopup", "menu");
    trigger.setAttribute("aria-expanded", String(showFilterMenu));

    const triggerIco = el("span", "", `filter-ico ${activeMeta.tone}`);
    triggerIco.append(svgIcon(activeMeta.icon, 15));
    const triggerLabel = el("span", activeMeta.label, "filter-trigger-label");
    const triggerChev = el("span", "", "filter-trigger-chev");
    triggerChev.append(svgIcon("chevrons-up-down", 13));
    trigger.append(triggerIco, triggerLabel, triggerChev);

    trigger.addEventListener("click", (event) => {
      event.stopPropagation();
      showMenu = false;
      showFilterMenu = !showFilterMenu;
      renderPanesOnly();
    });
    triggerWrap.append(trigger);

    if (showFilterMenu) {
      const popover = el("div", "", "filter-popover");
      popover.setAttribute("role", "menu");
      popover.addEventListener("click", (event) => event.stopPropagation());

      const addFilterOption = (opt) => {
        const isCurrent = searchQuery.trim() ? opt.id === "all" :
          listFilter === opt.id ||
          (listFilter === "identities" && opt.id === "identity") ||
          (listFilter === "cards" && opt.id === "card");
        const btn = el("button", "", `filter-option${isCurrent ? " active" : ""}`);
        btn.type = "button";
        btn.setAttribute("role", "menuitemradio");
        btn.setAttribute("aria-checked", String(isCurrent));

        const ico = el("span", "", `filter-ico ${opt.tone}`);
        ico.append(svgIcon(opt.icon, 15));
        const lbl = el("span", opt.label, "filter-option-label");
        btn.append(ico, lbl);
        if (isCurrent) {
          const chk = el("span", "", "filter-option-check");
          chk.append(svgIcon("check", 14));
          btn.append(chk);
        }
        btn.addEventListener("click", () => {
          if (opt.id !== "all" && searchQuery) {
            clearSearch();
            document.querySelector(".search-input").value = "";
          }
          listFilter = opt.id;
          listFilterManuallyChosen = true;
          listRenderLimit = LIST_INITIAL_RENDER_LIMIT;
          showFilterMenu = false;
          rightMode = "detail";
          selectSeq++;
          selectedId = null;
          selectedDetail = null;
          renderPanesOnly();
          const nextList = getVisibleList();
          if (nextList[0]) {
            selectItem(nextList[0].id, true).catch(() => {});
          }
        });
        popover.append(btn);
      };

      for (const viewOpt of POPUP_VIEW_FILTERS) {
        addFilterOption(viewOpt);
      }
      popover.append(el("div", "", "filter-popover-sep"));
      for (const catOpt of POPUP_CATEGORIES) {
        if (!catOpt.primary && (countsByKind.get(catOpt.id) || 0) === 0 && listFilter !== catOpt.id) {
          continue;
        }
        addFilterOption(catOpt);
      }
      triggerWrap.append(popover);
    }

    filterBar.append(triggerWrap);
  }
  left.append(filterBar);

  if (activeVaultScopeId) {
    const vault = isVaultEnabled(activeVaultScopeId)
      ? getVaultById(activeVaultScopeId, activeAccountScopeId) : null;
    const account = allAccounts.find((a) => a.id === activeAccountScopeId);
    const chipBar = el("div", "", "vault-scope-bar");
    const dot = el("span", "", "vault-scope-dot");
    if (vault) dot.append(vaultImage(vault, 18));
    const label = vault ? [account?.name, vault.name].filter(Boolean).join(" › ") : "Coffre indisponible";
    const name = el("span", label, "vault-scope-name");
    name.title = label;
    const clearBtn = el("button", "×", "vault-scope-clear");
    clearBtn.type = "button";
    clearBtn.title = "Afficher tous les coffres actifs";
    clearBtn.setAttribute("aria-label", clearBtn.title);
    clearBtn.addEventListener("click", () => applyDrawerScopeSelection(null));
    chipBar.append(dot, name, clearBtn);
    left.append(chipBar);
  }

  const scroll = el("div", "", "list-scroll");

  const items = getVisibleList();
  if (!items.length && searchPending) {
    const progress = document.createElement("progress");
    progress.setAttribute("aria-label", document.querySelector(".search-input").placeholder);
    scroll.append(progress);
  } else if (!items.length) {
    const emptyMsg =
      listFilter === "favorites" && !searchQuery.trim()
        ? "Aucun favori pour le moment."
        : "Aucun élément correspondant.";
    scroll.append(el("p", emptyMsg, "note"));
  } else {
    const frag = document.createDocumentFragment();
    const visibleSlice = items.length > listRenderLimit ? items.slice(0, listRenderLimit) : items;
    for (const item of visibleSlice) {
      const isSelected = rightMode === "detail" && selectedId === item.id;
      const row = el("button", "", `list-row${isSelected ? " selected" : ""}`);
      row.type = "button";
      const av = buildPopupAvatar(item, false);
      row.append(av);
      const meta = el("div", "", "row-meta");
      const heading = el("div", "", "row-heading");
      heading.append(el("span", item.title || "Sans titre", "row-title"));
      if (item.kind === "login" && item.has_totp) {
        heading.append(el("span", "2FA", "row-2fa"));
      }
      meta.append(heading, el("div", item.subtitle || "LocalVault", "row-sub"));
      row.append(meta);
      row.addEventListener("click", () => {
        userManuallySelected = true;
        selectItem(item.id);
      });
      frag.append(row);
    }
    if (items.length > visibleSlice.length) {
      const moreBtn = el(
        "button",
        `Afficher les ${items.length - visibleSlice.length} autres éléments`,
        "btn btn-secondary btn-sm",
      );
      moreBtn.type = "button";
      moreBtn.style.margin = "8px 10px 10px";
      moreBtn.addEventListener("click", () => {
        listRenderLimit = items.length;
        renderPanesOnly();
      });
      frag.append(moreBtn);
    }
    scroll.append(frag);
  }

  left.append(scroll);
}

function renderGeneratorPane(right) {
  const actions = el("div", "", "detail-actions");

  const copyBtn = el("button", "Copier", "btn btn-secondary");
  copyBtn.type = "button";
  copyBtn.addEventListener("click", () => copyText(generatedPassword, "Mot de passe"));

  const refreshBtn = el("button", "↻", "icon-btn");
  refreshBtn.type = "button";
  refreshBtn.title = "Regénérer";
  refreshBtn.addEventListener("click", () => {
    regenPassword();
    renderPanesOnly();
  });

  const fillBtn = el("button", "Remplir sur la page", "btn");
  fillBtn.type = "button";
  fillBtn.style.marginLeft = "auto";
  fillBtn.addEventListener("click", async () => {
    const res = await send({ cmd: "fill-tab", tabId: activeTabId, passwordOverride: generatedPassword });
    if (res && res.ok === false) showToast(res.error || "Aucun champ détecté");
    else {
      showToast("Mot de passe inséré");
      window.close();
    }
  });

  actions.append(copyBtn, refreshBtn, fillBtn);
  right.append(actions, buildColoredPasswordNode(generatedPassword), el("div", "", "strength-bar"));

  const controls = el("div", "");

  const typeRow = el("div", "", "setting-row");
  typeRow.append(el("span", "Type"));
  const modeSel = document.createElement("select");
  modeSel.className = "select-pill";
  for (const [val, label] of [
    ["random", "Mot de passe aléatoire"],
    ["memorable", "Mot de passe mémorisable"],
    ["pin", "Code PIN"],
  ]) {
    const o = document.createElement("option");
    o.value = val;
    o.textContent = label;
    if (val === genMode) o.selected = true;
    modeSel.append(o);
  }
  modeSel.addEventListener("change", () => {
    genMode = modeSel.value;
    if (genMode === "pin" && genLength > 12) genLength = 6;
    if (genMode === "random" && genLength < 12) genLength = 20;
    regenPassword();
    renderPanesOnly();
  });
  typeRow.append(modeSel);
  controls.append(typeRow);

  const lenRow = el("div", "", "setting-row");
  const isWords = genMode === "memorable";
  lenRow.append(el("span", isWords ? `Mots : ${genWords}` : `Longueur : ${genLength}`));
  const range = document.createElement("input");
  range.type = "range";
  range.min = isWords ? "3" : genMode === "pin" ? "4" : "12";
  range.max = isWords ? "8" : genMode === "pin" ? "12" : "48";
  range.value = String(isWords ? genWords : genLength);
  range.addEventListener("input", () => {
    if (isWords) genWords = Number(range.value);
    else genLength = Number(range.value);
    regenPassword();
    renderPanesOnly();
  });
  lenRow.append(range);
  controls.append(lenRow);

  if (genMode !== "pin") {
    const digRow = el("label", "", "setting-row");
    digRow.append(el("span", "Inclure des chiffres"));
    const dig = document.createElement("input");
    dig.type = "checkbox";
    dig.checked = genDigits;
    dig.addEventListener("change", () => {
      genDigits = dig.checked;
      regenPassword();
      renderPanesOnly();
    });
    digRow.append(dig);
    controls.append(digRow);
  }

  if (genMode === "random") {
    const symRow = el("label", "", "setting-row");
    symRow.append(el("span", "Inclure des symboles"));
    const sym = document.createElement("input");
    sym.type = "checkbox";
    sym.checked = genSymbols;
    sym.addEventListener("change", () => {
      genSymbols = sym.checked;
      regenPassword();
      renderPanesOnly();
    });
    symRow.append(sym);
    controls.append(symRow);
  }

  right.append(
    controls,
    el(
      "p",
      "Généré 100 % localement par cryptographie navigateur (CSPRNG), sans aucun envoi réseau.",
      "note",
    ),
  );
}

function appendFieldRow(card, label, value, { secret = false, mono = false, fieldKey = label } = {}) {
  if (!value) return;
  const row = el("div", "", "field-row");
  const info = el("div", "", "field-info");
  info.append(el("div", label, "field-label"));
  const shown = !secret || revealedFields.has(fieldKey);
  const valNode = el("div", shown ? value : "••••••••••••", `field-value${mono ? " mono" : ""}`);
  info.append(valNode);
  row.append(info);

  if (secret) {
    const eye = el("button", shown ? "🙈" : "👁", "icon-btn");
    eye.type = "button";
    eye.title = shown ? passwordLabels().hide : passwordLabels().show;
    eye.addEventListener("click", () => {
      if (revealedFields.has(fieldKey)) revealedFields.delete(fieldKey);
      else revealedFields.add(fieldKey);
      renderPanesOnly();
    });
    row.append(eye);
  }

  const copy = el("button", "Copier", "btn btn-secondary btn-sm");
  copy.type = "button";
  copy.addEventListener("click", () => copyText(value, label));
  row.append(copy);
  card.append(row);
}

function renderDetailPane(right) {
  if (pendingSave && pendingSave.url) {
    const banner = el("div", "", "pending-banner");
    banner.append(
      el("strong", `Enregistrer ${pendingSave.title || "ce compte"} ?`),
      el("span", pendingSave.username || pendingSave.url, "note"),
    );
    const bar = el("div", "", "detail-actions");
    const saveBtn = el("button", "Enregistrer", "btn btn-sm");
    saveBtn.type = "button";
    saveBtn.addEventListener("click", async () => {
      const saved = await send({ cmd: "save", kind: "login", ...pendingSave });
      if (!saved || saved.ok === false) return showToast(saved?.error || "Impossible d'enregistrer dans LocalVault.");
      await send({cmd:"clear-pending-save", tabId:activeTabId, pendingId:pendingSave.pendingId});
      pendingSave = null;
      showToast("Enregistré dans LocalVault");
      await loadState();
      draw();
    });
    const skipBtn = el("button", "Ignorer", "btn btn-secondary btn-sm");
    skipBtn.type = "button";
    skipBtn.addEventListener("click", async () => {
      await send({cmd:"clear-pending-save", tabId:activeTabId, pendingId:pendingSave.pendingId});
      pendingSave = null;
      renderPanesOnly();
    });
    bar.append(saveBtn, skipBtn);
    banner.append(bar);
    right.append(banner);
  }

  if (selectedId && selectedDetail?.id !== selectedId) {
    const labels = failedDetailId === selectedId
      ? {en:"Entry unavailable", fr:"Fiche indisponible", es:"Entrada no disponible", it:"Voce non disponibile", de:"Eintrag nicht verfügbar", pt:"Entrada indisponível"}
      : {en:"Loading entry…", fr:"Chargement de la fiche…", es:"Cargando entrada…", it:"Caricamento della voce…", de:"Eintrag wird geladen…", pt:"A carregar entrada…"};
    const language = (ext.i18n?.getUILanguage?.() || navigator.language || "en").split("-")[0];
    const message = el("div", labels[language] || labels.en, "empty-state");
    message.setAttribute("role", "status");
    right.append(message);
    return;
  }
  if (!selectedDetail) {
    if (statusState.browserAutofillOnly) {
      const box = el("div", "", "empty-state");
      box.append(
        el("strong", "Aucun identifiant autorisé pour ce site"),
        el(
          "p",
          "Ce navigateur est en mode Remplissage seul. Ouvrez un site autorisé pour remplir automatiquement vos identifiants.",
          "note",
        ),
      );
      right.append(box);
      return;
    }
    const box = el("div", "", "empty-state");
    const isFavEmpty = listFilter === "favorites" && !searchQuery.trim();
    box.append(
      el("strong", isFavEmpty ? "Aucun favori pour le moment" : "Aucun élément sélectionné"),
      el(
        "p",
        isFavEmpty
          ? "Ajoutez votre fiche d'identité ou vos identifiants importants en favoris pour y accéder immédiatement ici."
          : "Sélectionnez un élément à gauche ou créez-en un nouveau.",
        "note",
      ),
    );
    const actions = el("div", "", "detail-actions");
    const newIdentityBtn = el("button", "+ Fiche d'identité", "btn btn-sm");
    newIdentityBtn.type = "button";
    newIdentityBtn.addEventListener("click", () => {
      enterCreateMode("identity");
    });
    const newLoginBtn = el("button", "+ Nouvel identifiant", "btn btn-secondary btn-sm");
    newLoginBtn.type = "button";
    newLoginBtn.addEventListener("click", () => {
      enterCreateMode("login");
    });
    actions.append(newIdentityBtn, newLoginBtn);
    box.append(actions);
    right.append(box);
    return;
  }

  const item = selectedDetail;
  const isAutofillOnly = Boolean(item.autofill_only || statusState.browserAutofillOnly);

  // Vault & account breadcrumb + ⋮ menu (1Password style)
  const itemVault = getVaultById(item.vault_id, activeAccountScopeId || item.account_id);
  const vaultBar = el("div", "", "detail-vault-bar");
  const crumb = el("div", "", "detail-crumb");
  const accAvatar = el("span", initials(item.account_name || "LV"), "crumb-avatar");
  accAvatar.style.background = colorForAccount(item.account_color);
  crumb.append(accAvatar);
  if (itemVault) {
    crumb.append(el("span", "", "crumb-sep"));
    const vBadge = el("span", "", "crumb-vault-dot");
    vBadge.append(vaultImage(itemVault));
    crumb.append(vBadge, el("span", itemVault.name, "crumb-vault-name"));
  } else if (item.account_name) {
    crumb.append(el("span", item.account_name, "crumb-vault-name"));
  }
  vaultBar.append(crumb);

  if (editMode && !isAutofillOnly) {
    const cancelBtn = el("button", editLabels().cancel, "btn btn-secondary btn-sm");
    cancelBtn.type = "button";
    cancelBtn.addEventListener("click", () => {
      editMode = false;
      renderPanesOnly();
    });
    vaultBar.append(cancelBtn);
  } else if (!isAutofillOnly) {
    const rightActions = el("div", "", "detail-vault-actions");
    const editBtn = el("button", "Modifier", "btn btn-secondary btn-sm");
    editBtn.type = "button";
    editBtn.addEventListener("click", () => {
      showMenu = false;
      editMode = true;
      renderPanesOnly();
    });
    rightActions.append(editBtn);

    const menuWrap = el("div", "", "menu-wrap");
    const menuBtn = el("button", "⋮", `icon-btn${showMenu ? " active" : ""}`);
    menuBtn.type = "button";
    menuBtn.title = "Plus d'actions";
    menuBtn.addEventListener("click", (event) => {
      event.stopPropagation();
      showMenu = !showMenu;
      renderPanesOnly();
    });
    menuWrap.append(menuBtn);

    if (showMenu) {
      menuWrap.append(buildItemActionsMenu(item));
    }
    rightActions.append(menuWrap);
    vaultBar.append(rightActions);
  }
  right.append(vaultBar);

  const head = el("div", "", "detail-head");
  const headAvatar = buildPopupAvatar(item, true);
  head.append(headAvatar);
  const meta = el("div", "", "detail-meta");
  const catLabel = popupCategoryMeta(item.kind || "login")?.label;
  meta.append(
    el("h2", item.title || "Sans titre", "detail-title"),
    el(
      "p",
      item.kind && item.kind !== "login"
        ? catLabel || item.kind
        : item.urls?.[0] || "Identifiant",
      "detail-sub",
    ),
  );
  head.append(meta);
  right.append(head);

  if (editMode && !isAutofillOnly) {
    renderEditItemPane(right, item);
    return;
  }

  if (pageInfo.url && (!item.kind || item.kind === "login" || item.kind === "card" || item.kind === "identity")) {
    const actionsBar = el("div", "", "detail-actions detail-topbar");
    const fillBtn = el("button", "Remplir automatiquement", "btn btn-outline-accent");
    fillBtn.type = "button";
    fillBtn.style.flex = "1";
    fillBtn.addEventListener("click", async () => {
      const res = await send({ cmd: "fill-tab", tabId: activeTabId, itemId: item.id, kind: item.kind || "login" });
      if (res && res.ok === false) showToast(res.error || "Remplissage impossible");
      else window.close();
    });
    actionsBar.append(fillBtn);
    right.append(actionsBar);
  }

  if (pendingReplaceTotp) {
    const warn = el("div", "", "pending-banner");
    warn.append(
      el("strong", "Remplacer la 2FA existante ?"),
      el("span", "Un code à usage unique est déjà configuré sur cet identifiant.", "note"),
    );
    const bar = el("div", "", "detail-actions");
    const yesBtn = el("button", "Remplacer", "btn btn-sm");
    yesBtn.type = "button";
    yesBtn.addEventListener("click", async () => {
      const uri = pendingReplaceTotp;
      pendingReplaceTotp = null;
      await saveTotpForItem(item, uri);
    });
    const noBtn = el("button", "Annuler", "btn btn-secondary btn-sm");
    noBtn.type = "button";
    noBtn.addEventListener("click", () => {
      pendingReplaceTotp = null;
      renderPanesOnly();
    });
    bar.append(yesBtn, noBtn);
    warn.append(bar);
    right.append(warn);
  }

  if (confirmDelete) {
    const delBox = el("div", "", "pending-banner danger-banner");
    delBox.append(
      el("strong", "Déplacer vers la corbeille ?"),
      el("span", "Récupérable pendant 30 jours dans LocalVault.", "note"),
    );
    const bar = el("div", "", "detail-actions");
    const yesBtn = el("button", "Supprimer", "btn btn-danger btn-sm");
    yesBtn.type = "button";
    yesBtn.addEventListener("click", async () => {
      const res = await send({ cmd: "delete_item", itemId: item.id });
      confirmDelete = false;
      if (res && res.ok !== false) {
        showToast("Élément déplacé vers la corbeille");
        selectedId = null;
        selectedDetail = null;
        await loadState();
        draw();
      } else {
        showToast(res?.error || "Suppression impossible");
      }
    });
    const noBtn = el("button", "Annuler", "btn btn-secondary btn-sm");
    noBtn.type = "button";
    noBtn.addEventListener("click", () => {
      confirmDelete = false;
      renderPanesOnly();
    });
    bar.append(yesBtn, noBtn);
    delBox.append(bar);
    right.append(delBox);
  }

/** @param {number | null | undefined} createdAtUnix */
function formatPasskeyCreatedLabel(createdAtUnix) {
  const ts = Number(createdAtUnix || 0);
  if (!Number.isFinite(ts) || ts <= 0) return "Clé d'accès enregistrée";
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
function createPasskeyGlyphSvg(size = 19) {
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

function appendPasskeyRow(card, pk) {
  const row = el("div", "", "field-row passkey-row");
  const info = el("div", "", "field-info");
  info.append(
    el("span", "passkey", "field-label passkey-row-label"),
    el("div", formatPasskeyCreatedLabel(pk?.created_at_unix), "field-value passkey-row-date"),
  );
  const detailsParts = [pk?.rp_id, pk?.user_name].filter(Boolean);
  if (detailsParts.length) {
    row.title = `Passkey · ${detailsParts.join(" · ")}`;
  }
  const glyph = el("span", "", "passkey-row-glyph");
  glyph.append(createPasskeyGlyphSvg(19));
  row.append(info, glyph);
  card.append(row);
}

  const card = el("div", "", "field-card");
  const fields = Array.isArray(item.custom_fields) ? item.custom_fields : [];
  function appendPositionedFields(slot) {
    for (const [index, field] of fields.entries()) {
      if (!field?.value?.trim() || customFieldSlot(field) !== slot) continue;
      const label = field.name || (slot === "email" ? editLabels().email : editLabels().website);
      appendFieldRow(card, label, field.value, { fieldKey: `custom:${index}` });
    }
  }
  appendPositionedFields("email");
  if (item.username?.trim()) appendFieldRow(card, "Nom d'utilisateur", item.username);
  if (isAutofillOnly && (item.has_password || item.password)) {
    const row = el("div", "", "field-row");
    const info = el("div", "", "field-info");
    info.append(
      el("span", "Mot de passe", "field-label"),
      el("div", "•••••••••••• (Remplissage seul)", "field-value mono"),
    );
    row.append(info);
    card.append(row);
  } else if (!isAutofillOnly && item.password) {
    const strength = detect.evaluatePasswordStrength(item.password);
    const row = el("div", "", "field-row");
    const info = el("div", "", "field-info");
    const labelLine = el("div", "", "field-label-line");
    labelLine.append(el("span", "Mot de passe", "field-label"));
    if (strength.label) {
      labelLine.append(el("span", strength.label, `strength-pill ${strength.tone}`));
    }
    const shown = revealedFields.has("Mot de passe");
    info.append(
      labelLine,
      el("div", shown ? item.password : "••••••••••••", "field-value mono"),
    );
    const btnGroup = el("div", "", "field-actions");
    const toggle = el("button", shown ? "Masquer" : "Voir", "btn btn-secondary btn-sm");
    toggle.type = "button";
    toggle.addEventListener("click", () => {
      if (shown) revealedFields.delete("Mot de passe");
      else revealedFields.add("Mot de passe");
      renderPanesOnly();
    });
    const copy = el("button", "Copier", "btn btn-secondary btn-sm");
    copy.type = "button";
    copy.addEventListener("click", () => copyText(item.password, "Mot de passe"));
    btnGroup.append(toggle, copy);
    row.append(info, btnGroup);
    card.append(row);
  }
  if (Array.isArray(item.urls) && item.urls.length > 0) {
    for (const url of item.urls) {
      if (!url?.trim()) continue;
      const row = el("div", "", "field-row");
      const info = el("div", "", "field-info");
      info.append(el("div", editLabels().website, "field-label"));
      const link = document.createElement("a");
      link.href = url;
      link.textContent = url;
      link.className = "field-link";
      link.addEventListener("click", (event) => {
        event.preventDefault();
        ext.tabs.create({ url });
      });
      info.append(link);
      row.append(info);
      card.append(row);
    }
  }

  appendPositionedFields("url");
  if (Array.isArray(item.passkeys) && item.passkeys.length > 0) {
    for (const pk of item.passkeys) {
      appendPasskeyRow(card, pk);
    }
  }
  if (item.totp) {
    const row = el("div", "", "field-row");
    const info = el("div", "", "field-info");
    const getRemaining = () =>
      item._totpExpiresAt
        ? Math.max(0, Math.ceil((item._totpExpiresAt - Date.now()) / 1000))
        : Math.max(1, Number(item.totp_seconds || 30));
    const labelNode = el("div", `Mot de passe à usage unique (${getRemaining()}s)`, "field-label");
    const codeNode = el("div", detect.formatTotpDisplay(item.totp), "totp-code");
    codeNode.title = "Cliquer pour copier";
    codeNode.style.cursor = "pointer";
    codeNode.addEventListener("click", () => copyText(item.totp, "Code 2FA"));
    info.append(labelNode, codeNode);

    if (totpInterval) clearInterval(totpInterval);
    totpInterval = setInterval(async () => {
      if (!selectedDetail || selectedDetail.id !== item.id || rightMode !== "detail" || editMode) {
        clearInterval(totpInterval);
        totpInterval = null;
        return;
      }
      const left = getRemaining();
      if (left <= 0) {
        clearInterval(totpInterval);
        totpInterval = null;
        await selectItem(item.id, true);
        return;
      }
      labelNode.textContent = `Mot de passe à usage unique (${left}s)`;
    }, 1000);

    const btnGroup = el("div", "", "field-actions");
    if (pageInfo.url) {
      const fillCode = el("button", "Remplir", "btn btn-sm");
      fillCode.type = "button";
      fillCode.addEventListener("click", async () => {
        const res = await send({ cmd: "fill-totp-tab", tabId: activeTabId, code: item.totp, itemId: item.id });
        if (res && res.filled) {
          window.close();
        } else if (!res || res.ok === false) {
          const language = (ext.i18n?.getUILanguage?.() || navigator.language || "en").split("-")[0];
          const failed = {
            en: "Cannot fill on this page.", fr: "Remplissage impossible sur cette page.",
            es: "No se puede rellenar en esta página.", it: "Compilazione non disponibile su questa pagina.",
            de: "Ausfüllen auf dieser Seite nicht möglich.", pt: "Não é possível preencher nesta página.",
          };
          showToast(res?.error || failed[language] || failed.en);
        } else {
          await navigator.clipboard.writeText(item.totp);
          showToast("Aucun champ 2FA trouvé · Code copié");
        }
      });
      btnGroup.append(fillCode);
    }
    const copy = el("button", "Copier", "btn btn-secondary btn-sm");
    copy.type = "button";
    copy.addEventListener("click", () => copyText(item.totp, "Code 2FA"));
    btnGroup.append(copy);
    row.append(info, btnGroup);
    card.append(row);
  }

  let recoveryEntries = [];
  let isStrictHostMatch = false;
  if (Array.isArray(item.custom_fields)) {
    for (const [index, field] of item.custom_fields.entries()) {
      if (!field?.value || customFieldSlot(field) !== "other") continue;
      if (field.kind === "recovery_codes") {
        recoveryEntries = detect.parseRecoveryCodes(field.value);
        continue;
      }
      if (field.kind === "strict_host_match") {
        isStrictHostMatch = ["true", "1", "yes", "oui"].includes(
          String(field.value).trim().toLowerCase(),
        );
        continue;
      }
      const isSecret = isSecretCustomField(field);
      if (isAutofillOnly && isSecret) continue;
      const label = item.kind === "identity" && detect.isUsualPasswordField(field) ? passwordLabels().usual : field.name;
      appendFieldRow(card, label, field.value, {
        secret: isSecret,
        mono: isSecret || /numéro|numero|number/i.test(field.name),
        fieldKey: `custom:${index}`,
      });
    }
  }
  if (isStrictHostMatch) {
    appendFieldRow(card, "Correspondance URL", "Stricte sur ce sous-domaine uniquement", {
      copyable: false,
    });
  }
  if (card.childElementCount > 0) right.append(card);

  if (recoveryEntries.length > 0 || showRecoverySetup) {
    renderRecoveryCodesCard(right, item, recoveryEntries);
  }

  if ((!item.kind || item.kind === "login") && (!item.totp || showTotpSetup)) {
    renderTotpSetupSection(right, item);
  }

  if (item.notes) {
    const notesCard = el("div", "", "field-card");
    const row = el("div", "", "field-row");
    const info = el("div", "", "field-info");
    info.append(
      el("div", "Notes", "field-label"),
      el("div", item.notes, "field-value multiline"),
    );
    const btnGroup = el("div", "", "field-actions");
    const copy = el("button", "Copier", "btn btn-secondary btn-sm");
    copy.type = "button";
    copy.addEventListener("click", () => copyText(item.notes, "Notes"));
    btnGroup.append(copy);
    if (!isAutofillOnly) {
      const clearNote = el("button", "Supprimer", "btn btn-secondary btn-sm");
      clearNote.type = "button";
      clearNote.title = "Supprimer cette note";
      clearNote.addEventListener("click", async () => {
        const res = await send({ cmd: "save", itemId: item.id, notes: "" });
        if (res && res.ok !== false) {
          showToast("Note supprimée");
          await selectItem(item.id, false);
          renderPanesOnly();
        } else {
          showToast(res?.error || "Impossible de supprimer la note");
        }
      });
      btnGroup.append(clearNote);
    }
    row.append(info, btnGroup);
    notesCard.append(row);
    right.append(notesCard);
  }
}

// Keep the list and its session snapshot current without caching a code or secret.
function updateTotpBadge(itemId, enabled) {
  for (const rows of [siteMatches, allItems, searchResults, ...Object.values(siteMatchesByDomain)]) {
    const row = rows.find((entry) => entry.id === itemId);
    if (row) row.has_totp = enabled;
  }
  persistPopupSnapshot();
}

async function saveTotpForItem(item, rawValue) {
  const normalized = detect.normalizeTotpInput(rawValue, {
    issuer: item.title || pageInfo.domain || "LocalVault",
    account: item.username || "",
  });
  if (!normalized) {
    showToast("Clé 2FA invalide (Base32 ou otpauth://)");
    return;
  }
  const res = await send({
    cmd: "save",
    itemId: item.id,
    totpUri: normalized,
  });
  if (!res || res.ok === false) {
    showToast(res?.error || "Impossible d'enregistrer la 2FA");
    return;
  }
  updateTotpBadge(item.id, true);
  let filled = false;
  if (res.totp && pageInfo.url) {
    const fillRes = await send({ cmd: "fill-totp-tab", tabId: activeTabId, code: res.totp, itemId: item.id });
    filled = Boolean(fillRes && fillRes.filled);
  }
  showTotpSetup = false;
  await selectItem(item.id, false);
  renderPanesOnly();
  showToast(filled ? `2FA activée · code ${res.totp} rempli` : "2FA enregistrée");
}

function buildItemActionsMenu(item) {
  const menu = el("div", "", "actions-menu");
  const isLogin = !item.kind || item.kind === "login";

  function addMenuItem(icon, label, onClick, { danger = false } = {}) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `menu-item${danger ? " danger" : ""}`;
    btn.append(el("span", icon, "menu-icon"), el("span", label, "menu-label"));
    btn.addEventListener("click", async (event) => {
      event.stopPropagation();
      showMenu = false;
      await onClick();
    });
    menu.append(btn);
  }

  function addDivider() {
    menu.append(el("div", "", "menu-divider"));
  }

  addMenuItem("✎", "Modifier", () => {
    editMode = true;
    renderPanesOnly();
  });

  addMenuItem(item.favorite ? "★" : "☆", item.favorite ? "Retirer des favoris" : "Ajouter aux favoris", async () => {
    const res = await send({ cmd: "set_favorite", itemId: item.id, favorite: !item.favorite });
    if (res && res.ok !== false) {
      showToast(item.favorite ? "Retiré des favoris" : "Ajouté aux favoris");
      await loadState();
      await selectItem(item.id, false);
      draw();
    } else {
      showToast(res?.error || "Action impossible");
    }
  });

  if (isLogin) {
    const page = !brandIcon.forLogin(item) && iconPage(faviconPages(item));
    if (page && (!pageInfo.url || page.origin !== new URL(pageInfo.url).origin)) {
      addMenuItem("↓", iconText.fetch, async () => {
        const signal = iconController.signal;
        renderPanesOnly();
        const icon = await fallbackIcon(page, true);
        if (signal.aborted || !statusState.unlocked) return;
        if (icon) renderPanesOnly();
        showToast(icon ? iconText.saved : iconText.unavailable);
      });
    }
    addDivider();
    if (pageInfo.url) {
      addMenuItem("⊞", "Scanner le code QR de l'authentification à deux facteurs", async () => {
        const scanRes = await send({ cmd: "scan-qr-tab", tabId: activeTabId });
        if (!scanRes || !scanRes.ok || !scanRes.otp?.uri) {
          showToast(scanRes?.error || "Aucun QR code 2FA détecté");
          renderPanesOnly();
          return;
        }
        if (item.totp) {
          pendingReplaceTotp = scanRes.otp.uri;
          renderPanesOnly();
          return;
        }
        await saveTotpForItem(item, scanRes.otp.uri);
      });
    }

    addMenuItem("🔑", "Saisir une clé 2FA manuellement", () => {
      showTotpSetup = true;
      renderPanesOnly();
    });

    addMenuItem("🛡", pageInfo.url ? "Capturer / ajouter des codes de secours 2FA" : "Ajouter des codes de secours 2FA", async () => {
      if (pageInfo.url) {
        const scanRes = await send({ cmd: "scan-recovery-tab", tabId: activeTabId });
        if (scanRes && scanRes.ok && Array.isArray(scanRes.codes) && scanRes.codes.length) {
          const saveRes = await send({
            cmd: "save",
            itemId: item.id,
            recoveryCodes: scanRes.codes,
          });
          if (saveRes && saveRes.ok !== false) {
            await selectItem(item.id, false);
            showRecoveryCodes = true;
            renderPanesOnly();
            showToast(`${scanRes.codes.length} codes de secours enregistrés`);
            return;
          }
        }
      }
      showRecoverySetup = true;
      renderPanesOnly();
    });

    addMenuItem("↻", "Modifier le mot de passe", async () => {
      const nextPwd = detect.generateSmartPassword({ mode: "random", length: 20, digits: true, symbols: true });
      const res = await send({ cmd: "save", itemId: item.id, password: nextPwd });
      if (res && res.ok !== false) {
        await navigator.clipboard.writeText(nextPwd).catch(() => {});
        await selectItem(item.id, false);
        revealedFields.add("Mot de passe");
        renderPanesOnly();
        showToast("Nouveau mot de passe enregistré et copié");
      } else {
        showToast(res?.error || "Mise à jour impossible");
      }
    });

    if (pageInfo.domain) {
      addDivider();
      addMenuItem(
        "⚙",
        currentAutosubmit ? "Ne pas se connecter automatiquement" : "Se connecter automatiquement",
        async () => {
          currentAutosubmit = !currentAutosubmit;
          await send({ cmd: "set-autosubmit", domain: pageInfo.domain, enabled: currentAutosubmit });
          showToast(currentAutosubmit ? "Connexion auto activée" : "Connexion auto désactivée");
          renderPanesOnly();
        },
      );
    }
  }

  addDivider();
  addMenuItem("▤", "Archiver", async () => {
    const res = await send({ cmd: "archive_item", itemId: item.id, archived: true });
    if (res && res.ok !== false) {
      showToast("Élément archivé");
      selectedId = null;
      selectedDetail = null;
      await loadState();
      draw();
    } else {
      showToast(res?.error || "Archivage impossible");
    }
  });

  addMenuItem(
    "🗑",
    "Supprimer",
    () => {
      confirmDelete = true;
      renderPanesOnly();
    },
    { danger: true },
  );

  return menu;
}

function renderRecoveryCodesCard(right, item, entries) {
  const card = el("div", "", "totp-setup-card");
  const available = entries.filter((e) => !e.used).length;

  const head = el("div", "", "detail-actions");
  const titleText = entries.length
    ? `Codes de secours 2FA (${available}/${entries.length})`
    : "Codes de secours 2FA";
  head.append(el("strong", titleText));

  const headActions = el("div", "", "field-actions");
  headActions.style.marginLeft = "auto";

  if (entries.length > 0 && !showRecoverySetup) {
    const toggleVis = el("button", showRecoveryCodes ? "Masquer" : "Afficher", "btn btn-secondary btn-sm");
    toggleVis.type = "button";
    toggleVis.addEventListener("click", () => {
      showRecoveryCodes = !showRecoveryCodes;
      renderPanesOnly();
    });
    const copyAll = el("button", "Copier", "btn btn-secondary btn-sm");
    copyAll.type = "button";
    copyAll.addEventListener("click", () => {
      const remainingCodes = entries.filter((e) => !e.used).map((e) => e.code);
      copyText((remainingCodes.length ? remainingCodes : entries.map((e) => e.code)).join("\n"), "Codes de secours");
    });
    const editBtn = el("button", "Modifier", "btn btn-secondary btn-sm");
    editBtn.type = "button";
    editBtn.addEventListener("click", () => {
      showRecoverySetup = true;
      renderPanesOnly();
    });
    headActions.append(toggleVis, copyAll, editBtn);
  } else if (showRecoverySetup) {
    const cancelBtn = el("button", "Annuler", "btn btn-secondary btn-sm");
    cancelBtn.type = "button";
    cancelBtn.addEventListener("click", () => {
      showRecoverySetup = false;
      renderPanesOnly();
    });
    headActions.append(cancelBtn);
  }
  head.append(headActions);
  card.append(head);

  if (showRecoverySetup) {
    if (pageInfo.url) {
      const scanBtn = el("button", "Capturer les codes affichés sur cette page", "btn btn-secondary btn-sm");
      scanBtn.type = "button";
      scanBtn.addEventListener("click", async () => {
        const res = await send({ cmd: "scan-recovery-tab", tabId: activeTabId });
        if (res && res.ok && Array.isArray(res.codes) && res.codes.length) {
          area.value = res.codes.map((c) => c.code).join("\n");
          showToast(`${res.codes.length} codes détectés`);
        } else {
          showToast(res?.error || "Aucun code de secours détecté");
        }
      });
      card.append(scanBtn);
    }

    const area = document.createElement("textarea");
    area.className = "text-input recovery-textarea";
    area.rows = 5;
    area.placeholder = "Collez vos codes de secours (un par ligne, ou tout le bloc copié)…";
    area.value = entries.map((e) => e.code).join("\n");

    const saveBtn = el("button", "Enregistrer les codes de secours", "btn btn-sm");
    saveBtn.type = "button";
    saveBtn.addEventListener("click", async () => {
      const parsed = detect.parseRecoveryCodes(area.value);
      const res = await send({
        cmd: "save",
        itemId: item.id,
        recoveryCodes: parsed,
      });
      if (!res || res.ok === false) {
        showToast(res?.error || "Enregistrement impossible");
        return;
      }
      showRecoverySetup = false;
      showRecoveryCodes = true;
      await selectItem(item.id, false);
      renderPanesOnly();
      showToast(parsed.length ? `${parsed.length} codes enregistrés` : "Codes de secours supprimés");
    });
    card.append(area, saveBtn);
    right.append(card);
    return;
  }

  const grid = el("div", "", "recovery-grid");
  for (let i = 0; i < entries.length; i += 1) {
    const entry = entries[i];
    const pill = el("div", "", `recovery-pill${entry.used ? " used" : ""}`);
    const codeBtn = document.createElement("button");
    codeBtn.type = "button";
    codeBtn.className = "recovery-code-btn";
    codeBtn.textContent = showRecoveryCodes ? entry.code : `${entry.code.slice(0, 2)}••••${entry.code.slice(-2)}`;
    codeBtn.title = "Cliquer pour copier";
    codeBtn.addEventListener("click", () => copyText(entry.code, "Code de secours"));

    const toggleUsed = document.createElement("button");
    toggleUsed.type = "button";
    toggleUsed.className = `recovery-used-btn${entry.used ? " is-used" : ""}`;
    toggleUsed.textContent = entry.used ? "✕" : "✓";
    toggleUsed.title = entry.used
      ? "Déjà utilisé · Cliquer pour marquer comme disponible"
      : "Marquer comme utilisé";
    toggleUsed.setAttribute(
      "aria-label",
      entry.used ? "Code déjà utilisé, marquer comme disponible" : "Marquer ce code comme utilisé",
    );
    toggleUsed.addEventListener("click", async () => {
      const next = entries.map((itemEntry, idx) =>
        idx === i ? { ...itemEntry, used: !itemEntry.used } : itemEntry,
      );
      const res = await send({ cmd: "save", itemId: item.id, recoveryCodes: next });
      if (res && res.ok !== false) {
        const wasShown = showRecoveryCodes;
        await selectItem(item.id, false);
        showRecoveryCodes = wasShown;
        renderPanesOnly();
      }
    });

    pill.append(codeBtn, toggleUsed);
    grid.append(pill);
  }
  card.append(grid);
  right.append(card);
}

function isSecretCustomField(field) {
  return ["password", "security", "concealed"].includes(String(field.kind).toLowerCase()) ||
    /cvv|cvc|pin|vérification|secret|password|mot de passe/i.test(field.name);
}

const extraFieldLabels = {
  en: { website: "Website", cancel: "Cancel", add: "Add field", name: "Field name", value: "Value", type: "Field type", email: "Email", text: "Text", security: "Hidden", remove: "Remove field" },
  fr: { website: "Site web", cancel: "Annuler", add: "Ajouter un champ", name: "Nom du champ", value: "Valeur", type: "Type de champ", email: "E-mail", text: "Texte", security: "Masqué", remove: "Retirer le champ" },
  es: { website: "Sitio web", cancel: "Cancelar", add: "Añadir campo", name: "Nombre del campo", value: "Valor", type: "Tipo de campo", email: "Correo electrónico", text: "Texto", security: "Oculto", remove: "Quitar campo" },
  it: { website: "Sito web", cancel: "Annulla", add: "Aggiungi campo", name: "Nome del campo", value: "Valore", type: "Tipo di campo", email: "E-mail", text: "Testo", security: "Nascosto", remove: "Rimuovi campo" },
  de: { website: "Website", cancel: "Abbrechen", add: "Feld hinzufügen", name: "Feldname", value: "Wert", type: "Feldtyp", email: "E-Mail", text: "Text", security: "Verdeckt", remove: "Feld entfernen" },
  pt: { website: "Site web", cancel: "Cancelar", add: "Adicionar campo", name: "Nome do campo", value: "Valor", type: "Tipo de campo", email: "E-mail", text: "Texto", security: "Oculto", remove: "Remover campo" },
};

function passwordLabels() {
  const language = (ext.i18n?.getUILanguage?.() || navigator.language || "en").split("-")[0];
  const labels = {
    en: {usual: "Usual password", show: "Show", hide: "Hide"},
    fr: {usual: "Mot de passe habituel", show: "Afficher", hide: "Masquer"},
    es: {usual: "Contraseña habitual", show: "Mostrar", hide: "Ocultar"},
    it: {usual: "Password abituale", show: "Mostra", hide: "Nascondi"},
    de: {usual: "Gewohntes Passwort", show: "Anzeigen", hide: "Ausblenden"},
    pt: {usual: "Palavra-passe habitual", show: "Mostrar", hide: "Ocultar"},
  };
  return labels[language] || labels.en;
}

function usualPasswordFields(input) {
  return input?.value ? [{name: "Usual password", kind: "password", value: input.value, section: ""}] : [];
}

function editLabels() {
  const language = (ext.i18n?.getUILanguage?.() || navigator.language || "en").split("-")[0];
  return extraFieldLabels[language] || extraFieldLabels.en;
}

function customFieldSlot(field) {
  if (field.section?.trim() || isSecretCustomField(field)) return "other";
  if (field.kind === "email" || field.kind === "url") return field.kind;
  if ((!field.kind || field.kind === "text") && /^e-?mail$/i.test(field.name?.trim())) return "email";
  return "other";
}

function addedFields(drafts) {
  return Array.from(drafts, ({ name, value, kind }) => ({
    name: name.value.trim() || kind.selectedOptions[0].textContent,
    value: value.value,
    kind: kind.selectedOptions[0].dataset.kind || kind.value,
    section: "",
  }));
}

function addCustomFieldEditor(form, emailAnchor) {
  const labels = editLabels();
  const drafts = new Set();
  const add = el("button", "+ " + labels.add, "btn btn-secondary btn-sm add-field");
  add.type = "button";
  add.addEventListener("click", () => {
    const row = el("div", "", "extra-field");
    const kind = el("select", "", "text-input");
    kind.setAttribute("aria-label", labels.type);
    for (const type of ["email", "text", "security"]) {
      kind.append(new Option(labels[type], type));
    }
    const language = (ext.i18n?.getUILanguage?.() || navigator.language || "en").split("-")[0];
    for (const preset of detect.fieldPresets(language)) {
      const option = new Option(preset.label, preset.key);
      option.dataset.kind = preset.kind;
      kind.append(option);
    }
    const name = el("input", "", "text-input");
    const value = el("input", "", "text-input");
    for (const input of [name, value]) {
      input.autocomplete = "off";
      input.placeholder = input === name ? labels.name : labels.value;
      input.setAttribute("aria-label", input.placeholder);
    }
    name.pattern = ".*\\S.*";
    value.required = true;
    value.type = "email";
    const place = () => (kind.value === "email" ? emailAnchor : add).before(row);
    let defaultName = "";
    kind.addEventListener("change", () => {
      const option = kind.selectedOptions[0];
      const type = option.dataset.kind || kind.value;
      const nextName = option.dataset.kind ? option.textContent : "";
      if (!name.value || name.value === defaultName) name.value = nextName;
      defaultName = nextName;
      place();
      name.required = type !== "email";
      // Changing a text input to a native date control silently clears non-ISO values.
      value.type = type === "security" ? "password" : type === "phone" ? "tel" :
        type === "date" && value.value ? "text" : type;
      (name.required && !name.value ? name : value).focus();
    });
    const draft = { name, value, kind };
    drafts.add(draft);
    const remove = el("button", "×", "icon-btn");
    remove.type = "button";
    remove.title = labels.remove;
    remove.setAttribute("aria-label", labels.remove);
    remove.addEventListener("click", () => {
      drafts.delete(draft);
      row.remove();
      add.focus();
    });
    row.append(kind, name, remove, value);
    place();
    value.focus();
  });
  form.append(add);
  return drafts;
}

function renderEditItemPane(right, item) {
  const form = document.createElement("form");
  form.className = "form-stack";
  const inputs = {};

  function addField(key, label, value = "", type = "text", placeholder = "") {
    const wrap = el("div", "", "form-field");
    wrap.append(el("label", label));
    const inp = type === "textarea" ? document.createElement("textarea") : document.createElement("input");
    if (type !== "textarea") inp.type = type;
    else inp.rows = 3;
    inp.className = "text-input";
    inp.value = value;
    inp.placeholder = placeholder;
    inputs[key] = inp;
    wrap.append(type === "password" ? maskedInputRow(inp) : inp);
    form.append(wrap);
  }

  addField("title", "Titre", item.title || "");
  let strictHostCheckbox = null;
  // Move controls only. Submission keeps their original field indices.
  const emailAnchor = document.createComment("end of emails");
  const urlAnchor = document.createComment("end of websites");
  form.append(emailAnchor);
  if (!item.kind || item.kind === "login") {
    addField("username", "Nom d'utilisateur", item.username || "");
    addField("password", "Mot de passe", item.password || "", "password");
    addField("url", editLabels().website, item.urls?.[0] || "", "url");
    form.append(urlAnchor);
    addField("totp", "Clé 2FA (Base32 ou otpauth://)", item.totp_uri || "", "password");
    const strictWrap = el("label", "", "edit-field");
    strictWrap.style.display = "flex";
    strictWrap.style.flexDirection = "row";
    strictWrap.style.alignItems = "center";
    strictWrap.style.gap = "8px";
    strictWrap.style.cursor = "pointer";
    strictHostCheckbox = document.createElement("input");
    strictHostCheckbox.type = "checkbox";
    strictHostCheckbox.checked =
      Array.isArray(item.custom_fields) &&
      item.custom_fields.some(
        (f) =>
          f &&
          f.kind === "strict_host_match" &&
          ["true", "1", "yes", "oui"].includes(String(f.value || "").trim().toLowerCase()),
      );
    strictWrap.append(
      strictHostCheckbox,
      el("span", "Correspondance stricte sur ce sous-domaine uniquement", "note"),
    );
    form.append(strictWrap);
  }
  if (!urlAnchor.parentNode) form.append(urlAnchor);
  const editableCustomFields = Array.isArray(item.custom_fields)
    ? item.custom_fields.filter(
        (f) => f && f.kind !== "recovery_codes" && f.kind !== "strict_host_match",
      )
    : [];
  const preservedRecoveryFields = Array.isArray(item.custom_fields)
    ? item.custom_fields.filter((f) => f && f.kind === "recovery_codes")
    : [];
  const customFieldInputs = editableCustomFields.map((field, index) => {
    const key = `cf_${index}`;
    const isSecret = isSecretCustomField(field);
    const label = item.kind === "identity" && detect.isUsualPasswordField(field) ? passwordLabels().usual : field.name;
    addField(key, label || `Champ ${index + 1}`, field.value || "", isSecret ? "password" : "text");
    const slot = customFieldSlot(field);
    if (slot === "email") emailAnchor.before(inputs[key].parentElement);
    if (slot === "url") urlAnchor.before(inputs[key].parentElement);
    if (item.kind === "identity" && detect.isUsualPasswordField(field)) inputs[key].dataset.usualPassword = "";
    return { field, input: inputs[key], shownValue: inputs[key].value };
  });
  if (item.kind === "identity" && !editableCustomFields.some(detect.isUsualPasswordField)) {
    addField("usualPassword", passwordLabels().usual, "", "password");
    inputs.usualPassword.dataset.usualPassword = "";
  }
  const newFields = addCustomFieldEditor(form, emailAnchor);
  addField("notes", "Notes", item.notes || "", "textarea");

  const saveBtn = el("button", "Enregistrer les modifications", "btn");
  saveBtn.type = "submit";
  form.append(saveBtn);

  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const payload = {
      cmd: "save",
      itemId: item.id,
      title: inputs.title.value.trim() || item.title,
      notes: inputs.notes.value,
    };
    const nextCustomFields = [
      ...usualPasswordFields(inputs.usualPassword),
      ...customFieldInputs.map(({ field, input, shownValue }) => ({
        name: field.name,
        // A one-line input drops line breaks: keep the stored value (an SSH key) unless it was edited.
        value: input.value === shownValue ? field.value || "" : input.value,
        kind: field.kind || "text",
        section: field.section || "",
      })),
      ...addedFields(newFields),
      ...preservedRecoveryFields.map((field) => ({
        name: field.name,
        value: field.value,
        kind: field.kind || "recovery_codes",
        section: field.section || "",
      })),
    ];
    if (strictHostCheckbox && strictHostCheckbox.checked) {
      nextCustomFields.push({
        name: "Correspondance stricte du sous-domaine",
        value: "true",
        kind: "strict_host_match",
        section: "Sécurité",
      });
    }
    if (nextCustomFields.length || strictHostCheckbox !== null) {
      payload.customFields = nextCustomFields;
    }
    if (!item.kind || item.kind === "login") {
      payload.url = inputs.url.value.trim();
      payload.username = inputs.username.value.trim();
      payload.password = inputs.password.value;
      const rawTotp = inputs.totp.value.trim();
      if (rawTotp) {
        const normalized = detect.normalizeTotpInput(rawTotp, {
          issuer: payload.title,
          account: payload.username,
        });
        if (!normalized) {
          showToast("Clé 2FA invalide");
          return;
        }
        payload.totpUri = normalized;
      } else if (item.totp_uri) {
        payload.clearTotp = true;
      }
    }
    const res = await send(payload);
    if (res && res.ok !== false) {
      editMode = false;
      if (payload.totpUri || payload.clearTotp) updateTotpBadge(item.id, !payload.clearTotp);
      showToast("Modifications enregistrées");
      await loadState();
      await selectItem(item.id, false);
      draw();
    } else {
      showToast(res?.error || "Échec de la mise à jour");
    }
  });
  right.append(form);
}

function renderTotpSetupSection(right, item) {
  if (!showTotpSetup) {
    const addTotpBtn = el("button", "+ Ajouter la double authentification (2FA)", "btn btn-secondary");
    addTotpBtn.type = "button";
    addTotpBtn.addEventListener("click", () => {
      showTotpSetup = true;
      renderPanesOnly();
    });
    right.append(addTotpBtn);
    return;
  }

  const box = el("div", "", "totp-setup-card");
  const header = el("div", "", "detail-actions");
  header.append(el("strong", "Configurer la 2FA"));
  const cancelBtn = el("button", "Annuler", "btn btn-secondary btn-sm");
  cancelBtn.type = "button";
  cancelBtn.style.marginLeft = "auto";
  cancelBtn.addEventListener("click", () => {
    showTotpSetup = false;
    renderPanesOnly();
  });
  header.append(cancelBtn);
  box.append(header);

  const secretInput = document.createElement("input");
  secretInput.type = "text";
  secretInput.className = "text-input";
  secretInput.placeholder = "Clé manuelle Base32 ou lien otpauth://…";
  secretInput.autocomplete = "off";
  secretInput.spellcheck = false;

  if (pageInfo.url) {
    const scanBtn = el("button", "Scanner le QR code sur cette page", "btn btn-secondary");
    scanBtn.type = "button";
    scanBtn.addEventListener("click", async () => {
      scanBtn.disabled = true;
      const scanRes = await send({ cmd: "scan-qr-tab", tabId: activeTabId });
      scanBtn.disabled = false;
      if (scanRes && scanRes.ok && scanRes.otp?.uri) {
        secretInput.value = scanRes.otp.uri;
        await saveTotpForItem(item, scanRes.otp.uri);
      } else {
        showToast(scanRes?.error || "Aucun QR code 2FA détecté");
      }
    });
    box.append(scanBtn);
  }

  const form = document.createElement("form");
  form.className = "form-stack";
  const fieldWrap = el("div", "", "form-field");
  fieldWrap.append(el("label", "Ou collez la clé manuelle (Base32)"), secretInput);
  const saveBtn = el("button", "Enregistrer et remplir le code", "btn");
  saveBtn.type = "submit";
  form.append(fieldWrap, saveBtn);
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    await saveTotpForItem(item, secretInput.value);
  });

  box.append(form);
  right.append(box);
}

function renderCreatePane(right) {
  const head = el("div", "", "detail-actions");
  head.append(el("strong", "Nouvel élément"));
  const kindSel = document.createElement("select");
  kindSel.className = "select-pill";
  kindSel.style.marginLeft = "auto";
  for (const [val, label] of [
    ["login", "Identifiant"],
    ["identity", "Identité"],
    ["card", "Carte bancaire"],
  ]) {
    const o = document.createElement("option");
    o.value = val;
    o.textContent = label;
    if (val === createKind) o.selected = true;
    kindSel.append(o);
  }
  kindSel.addEventListener("change", () => {
    createKind = kindSel.value;
    createDraft = null;
    clearCreateDraft();
    renderPanesOnly();
  });

  const cancelBtn = el("button", "Annuler", "btn btn-secondary btn-sm");
  cancelBtn.type = "button";
  cancelBtn.addEventListener("click", () => {
    clearCreateDraft();
    rightMode = "detail";
    const visible = getVisibleList();
    if (visible[0]) {
      selectItem(visible[0].id, true).catch(() => draw());
    } else {
      draw();
    }
  });

  head.append(kindSel, cancelBtn);
  right.append(head);

  const form = document.createElement("form");
  form.className = "form-stack";
  form.noValidate = true;
  const inputs = {};

  if (!createDraft || createDraft.kind !== createKind) {
    const matchingPending =
      pendingSave &&
      pendingSave.url &&
      (!pageInfo.domain || pendingSave.url.toLowerCase().includes(pageInfo.domain.toLowerCase()))
        ? pendingSave
        : null;
    const defaultLoginTitle =
      matchingPending?.title ||
      detect.inferBrandTitleFromUrl(matchingPending?.url || pageInfo.url || pageInfo.domain) ||
      pageInfo.domain ||
      "";
    createDraft = {
      kind: createKind,
      domain: pageInfo.domain || "",
      titleAutoFilled: Boolean(!matchingPending?.title && defaultLoginTitle),
      fields:
        createKind === "login"
          ? {
              title: defaultLoginTitle,
              url: matchingPending?.url || pageInfo.url || "",
              username: matchingPending?.username || "",
              password: matchingPending?.password || generatedPassword,
              totp: "",
            }
          : {},
    };
  }

  function addInput(key, label, fallbackValue = "", type = "text", placeholder = "") {
    const wrap = el("div", "", "form-field");
    wrap.append(el("label", label));
    const inp = document.createElement("input");
    inp.type = type;
    inp.className = "text-input";
    const hasDraftVal =
      createDraft &&
      createDraft.fields &&
      Object.prototype.hasOwnProperty.call(createDraft.fields, key);
    // Keep the identity password in this input only, outside the browser's draft storage.
    if (key === "usualPassword") {
      inp.setAttribute("aria-label", label);
      inputs[key] = inp;
      wrap.append(maskedInputRow(inp));
      form.append(wrap);
      return;
    }
    inp.value = hasDraftVal ? String(createDraft.fields[key] ?? "") : fallbackValue;
    inp.placeholder = placeholder;
    inp.addEventListener("input", () => {
      if (!createDraft) createDraft = { kind: createKind, domain: pageInfo.domain || "", fields: {} };
      createDraft.fields[key] = inp.value;
      if (key === "title") {
        createDraft.titleAutoFilled = !inp.value.trim();
      }
      persistCreateDraftSoon();
    });
    if (key === "url" && createKind === "login") {
      inp.addEventListener("blur", () => {
        const currentTitle = inputs.title ? inputs.title.value.trim() : "";
        if (!currentTitle || createDraft?.titleAutoFilled) {
          const inferred = detect.inferBrandTitleFromUrl(inp.value);
          if (inferred && inputs.title) {
            inputs.title.value = inferred;
            if (!createDraft) createDraft = { kind: createKind, domain: pageInfo.domain || "", fields: {} };
            createDraft.fields.title = inferred;
            createDraft.titleAutoFilled = true;
            persistCreateDraftSoon();
          }
        }
      });
    }
    inputs[key] = inp;
    wrap.append(inp);
    form.append(wrap);
  }

  const errorBox = el("div", "", "form-error");
  errorBox.hidden = true;

  if (createKind === "login") {
    addInput("title", "Titre", pageInfo.domain || "", "text", "Ex. MonSite");
    addInput("username", "Identifiant / e-mail", "", "text", "nom@exemple.fr");
    addInput("password", "Mot de passe", generatedPassword, "text");
    addInput("url", "Adresse du site", pageInfo.url || "", "text", "https://exemple.fr");
    addInput("totp", "Clé 2FA (optionnel : Base32 ou otpauth://)", "", "text", "Ex. JBSW Y3DP EHPK 3PXP");
    if (pageInfo.url) {
      const scanCreateBtn = el("button", "Scanner le QR 2FA de la page", "btn btn-secondary btn-sm");
      scanCreateBtn.type = "button";
      scanCreateBtn.addEventListener("click", async () => {
        scanCreateBtn.disabled = true;
        const scanRes = await send({ cmd: "scan-qr-tab", tabId: activeTabId });
        scanCreateBtn.disabled = false;
        if (scanRes && scanRes.ok && scanRes.otp?.uri) {
          inputs.totp.value = scanRes.otp.uri;
          createDraft.fields.totp = scanRes.otp.uri;
          if (!inputs.username.value.trim() && scanRes.otp.account) {
            inputs.username.value = scanRes.otp.account;
            createDraft.fields.username = scanRes.otp.account;
          }
          if (!inputs.title.value.trim() && scanRes.otp.issuer) {
            inputs.title.value = scanRes.otp.issuer;
            createDraft.fields.title = scanRes.otp.issuer;
          }
          persistCreateDraftSoon();
          errorBox.hidden = true;
          showToast("Clé 2FA détectée");
        } else {
          const msg = scanRes?.error || "Aucun QR code ni clé 2FA détecté sur cette page.";
          errorBox.textContent = msg;
          errorBox.hidden = false;
          showToast(msg);
        }
      });
      form.append(scanCreateBtn);
    }
  } else if (createKind === "identity") {
    addInput("title", "Nom de la fiche", "", "text", "Ex. Identité personnelle");
    addInput("username", "Identifiant / Pseudo", "", "text", "mon-identifiant");
    addInput("usualPassword", passwordLabels().usual, "", "password");
    addInput("firstName", "Prénom");
    addInput("lastName", "Nom");
    addInput("email", "E-mail", "", "email");
    addInput("phone", "Téléphone", "", "tel");
    addInput("address", "Adresse complète", "", "text", "12 rue de la Paix, 75002 Paris, France");
  } else {
    addInput("title", "Nom de la carte", "", "text", "Ex. Carte Visa principale");
    addInput("holder", "Titulaire de la carte");
    addInput("number", "Numéro de carte", "", "text", "0000 0000 0000 0000");
    addInput("expiry", "Date d'expiration", "", "text", "MM / AAAA");
    addInput("cvv", "N° de vérification (CVV)", "", "password", "123");
  }

  const emailAnchor = document.createComment("extra emails");
  form.append(emailAnchor);
  const newFields = addCustomFieldEditor(form, emailAnchor);
  form.append(errorBox);

  const submit = el("button", "Enregistrer dans LocalVault", "btn");
  submit.type = "submit";
  form.append(submit);

  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    errorBox.hidden = true;
    let payload;
    if (createKind === "login") {
      const rawTotp = inputs.totp.value.trim();
      let totpUri;
      if (rawTotp) {
        const normalized = detect.normalizeTotpInput(rawTotp, {
          issuer: inputs.title.value.trim() || pageInfo.domain || "Site",
          account: inputs.username.value.trim(),
        });
        if (!normalized) {
          errorBox.textContent = "Clé 2FA invalide (Base32 ou otpauth://).";
          errorBox.hidden = false;
          showToast("Clé 2FA invalide (Base32 ou otpauth://)");
          return;
        }
        totpUri = normalized;
      }
      let normalizedUrl = inputs.url.value.trim();
      if (normalizedUrl && !/^https?:\/\//i.test(normalizedUrl) && normalizedUrl.includes(".")) {
        normalizedUrl = `https://${normalizedUrl}`;
      }
      payload = {
        cmd: "save",
        kind: "login",
        vaultId: activeVaultScopeId || undefined,
        title: inputs.title.value.trim() || pageInfo.domain || "Site",
        url: normalizedUrl,
        username: inputs.username.value.trim(),
        password: inputs.password.value,
        totpUri,
      };
    } else if (createKind === "identity") {
      payload = {
        cmd: "save",
        kind: "identity",
        vaultId: activeVaultScopeId || undefined,
        title: inputs.title.value.trim() || `${inputs.firstName.value} ${inputs.lastName.value}`.trim() || "Identité",
        customFields: [
          { name: "Identifiant / Pseudo", value: inputs.username.value.trim(), kind: "text", section: "" },
          ...usualPasswordFields(inputs.usualPassword),
          { name: "Prénom", value: inputs.firstName.value.trim(), kind: "text", section: "" },
          { name: "Nom", value: inputs.lastName.value.trim(), kind: "text", section: "" },
          { name: "E-mail", value: inputs.email.value.trim(), kind: "email", section: "Coordonnées" },
          { name: "Téléphone", value: inputs.phone.value.trim(), kind: "phone", section: "Coordonnées" },
          { name: "Adresse", value: inputs.address.value.trim(), kind: "text", section: "Coordonnées" },
        ],
      };
    } else {
      payload = {
        cmd: "save",
        kind: "card",
        vaultId: activeVaultScopeId || undefined,
        title: inputs.title.value.trim() || "Carte bancaire",
        customFields: [
          { name: "Nom du titulaire de la carte", value: inputs.holder.value.trim(), kind: "text", section: "" },
          { name: "Numéro", value: inputs.number.value.trim(), kind: "text", section: "" },
          { name: "Date d'expiration", value: inputs.expiry.value.trim(), kind: "text", section: "" },
          { name: "N° de vérification", value: inputs.cvv.value.trim(), kind: "password", section: "" },
        ],
      };
    }
    if (newFields.size) payload.customFields = [...(payload.customFields || []), ...addedFields(newFields)];
    submit.disabled = true;
    submit.textContent = "Enregistrement…";
    const res = await send(payload);
    submit.disabled = false;
    submit.textContent = "Enregistrer dans LocalVault";
    if (res && res.ok !== false) {
      clearCreateDraft();
      if (res.totp && pageInfo.url) {
        await send({ cmd: "fill-totp-tab", tabId: activeTabId, code: res.totp, itemId: res.item_id });
      }
      showToast("Enregistré dans LocalVault");
      rightMode = "detail";
      await loadState();
      const savedId = res.item_id || (typeof res.id === "string" ? res.id : null);
      if (savedId) await selectItem(savedId, false);
      draw();
    } else {
      const msg = res?.error || "Échec de l'enregistrement dans LocalVault.";
      errorBox.textContent = msg;
      errorBox.hidden = false;
      showToast(msg);
    }
  });

  right.append(form);
}

function stopLiveSyncWatch() {
  if (liveSyncTimer) {
    clearInterval(liveSyncTimer);
    liveSyncTimer = null;
  }
}

function startLiveSyncWatch() {
  if (liveSyncTimer) return;
  liveSyncTimer = setInterval(async () => {
    if (!statusState.unlocked || editMode || rightMode === "create") return;
    try {
      const next = await send({ cmd: "status" });
      if (!next || !next.unlocked) {
        stopLiveSyncWatch();
        await loadState();
        draw();
        return;
      }
      if (typeof next.revision === "number" && lastSyncRevision !== null && next.revision !== lastSyncRevision) {
        lastSyncRevision = next.revision;
        await loadState();
        if (pendingUnlockAccountId) {
          const unlockedAcc = allAccounts.find(
            (acc) => acc.id === pendingUnlockAccountId && acc.unlocked !== false,
          );
          if (unlockedAcc) {
            pendingUnlockAccountId = null;
            showToast(`Compte « ${unlockedAcc.name || "Compte"} » déverrouillé`);
          }
        }
        draw();
      }
    } catch {
      // Ignore transient poll errors
    }
  }, 1000);
}

function stopUnlockWatch() {
  if (unlockWatchTimer) {
    clearInterval(unlockWatchTimer);
    unlockWatchTimer = null;
  }
}

function startUnlockWatch() {
  if (unlockWatchTimer) return;
  let checking = false;
  unlockWatchTimer = setInterval(async () => {
    if (checking) return;
    const generation = loadSeq;
    const waitingForApp = unlockBusy && unlockBusyLabel === "app";
    if (statusState.unlocked || (unlockBusy && !waitingForApp) || statusState.loading) return;
    checking = true;
    try {
      if (waitingForApp && (await readAppUnlockOutcome())) return;
      const next = await send({ cmd: "status" });
      if (!next || generation !== loadSeq || (unlockBusy && !waitingForApp)) return;
      if (next.offline) {
        const reason = next.connection_error || "";
        if (reason === "denied") stopUnlockWatch();
        if (!statusState.offline || statusState.connectionError !== reason) {
          statusState.offline = true;
          statusState.hostMissing = false;
          statusState.connectionError = reason;
          draw();
        }
      } else if (next.unlocked || statusState.offline || statusState.hostMissing) {
        // Use the live reply once. Polling must never launch a new Touch ID prompt.
        await loadState(null, null, next);
        draw();
      }
    } catch {
      // Silent background poll
    } finally {
      checking = false;
    }
  }, 1500);
}

/**
 * Opens LocalVault on the computer on the right account; the person confirms there.
 * @param {string | null} [accountId]
 */
async function startAppUnlock(accountId = null) {
  if (unlockBusy) return;
  unlockBusy = true;
  unlockBusyLabel = "app";
  unlockError = "";
  draw();
  const res = await send({ cmd: "unlock_via_app", accountId: accountId || undefined });
  if (res && res.ok !== false && res.pending && res.request_id) {
    appUnlockRequestId = String(res.request_id);
    startUnlockWatch();
    draw();
    return;
  }
  unlockBusy = false;
  unlockBusyLabel = "";
  unlockError = (res && res.error) || "LocalVault ne répond pas. Ouvrez l'app sur votre ordinateur.";
  draw();
}

/**
 * Asks macOS for Touch ID (or the Mac password) straight away, as 1Password does: the LocalVault
 * app stays in the background and this popup unlocks in place.
 */
async function startTouchUnlock(biometricOnly = false, resumeTouch = false) {
  if (unlockBusy) return;
  unlockBusy = true;
  unlockBusyLabel = biometricOnly ? "biometric" : "touch";
  unlockError = "";
  draw();
  const indicator = document.querySelector('.touch-pending');
  let toolbar;
  if (biometricOnly && !resumeTouch && indicator && statusState.toolbarTouch && navigator.platform.startsWith('Mac')) {
    const rect = indicator.getBoundingClientRect();
    toolbar = [innerWidth, innerHeight, innerHeight - rect.top - rect.height / 2];
  }
  const res = await send({ cmd: "unlock_touch_id", biometricOnly, resumeTouch, toolbar });
  // A result may have arrived between opening a new popup and joining the
  // request. Recheck the live lock state without triggering another prompt.
  if (res?.finished || (res?.ok === true && res.unlocked === true)) {
    stopUnlockWatch();
    unlockBusy = false;
    unlockBusyLabel = "";
    await loadState();
    if (res.finished && !statusState.unlocked) showMasterForm = true;
    draw();
    return;
  }
  unlockBusy = false;
  unlockBusyLabel = "";
  if (res?.offline || res?.hostMissing || res?.transient) {
    statusState.hostMissing = Boolean(res.hostMissing);
    statusState.offline = !res.hostMissing;
    statusState.connectionError = res.connection_error || "unreachable";
    if (statusState.connectionError === "denied") stopUnlockWatch();
    draw();
    return;
  }
  showMasterForm = true;
  unlockShowPassword = false;
  const message = (res && res.error) || "";
  unlockError = message && !/annul/i.test(message) ? message : "";
  draw();
}

async function cancelAppUnlock() {
  const requestId = appUnlockRequestId;
  appUnlockRequestId = null;
  unlockBusy = false;
  unlockBusyLabel = "";
  draw();
  if (requestId) await send({ cmd: "browser_unlock_cancel", requestId });
}

/**
 * Picks up the outcome the background stored for the current app unlock.
 * @returns {Promise<boolean>} true when the request ended without unlocking.
 */
async function readAppUnlockOutcome() {
  const stored = await ext.storage?.session?.get?.(APP_UNLOCK_KEY).catch(() => null);
  const outcome = stored ? stored[APP_UNLOCK_KEY] : null;
  const stillWaiting =
    outcome &&
    outcome.requestId === appUnlockRequestId &&
    outcome.state === "pending" &&
    Date.now() - Number(outcome.startedAt || 0) < 125_000;
  // A missing outcome means it unlocked (the status check that follows picks it up) or
  // the request was cancelled elsewhere: stop waiting either way.
  if (stillWaiting) return false;
  if (outcome && outcome.state === "pending") {
    outcome.error = "La demande a expiré. Réessayez.";
  }
  appUnlockRequestId = null;
  unlockBusy = false;
  unlockBusyLabel = "";
  unlockError = (outcome && outcome.error) || "";
  ext.storage?.session?.remove?.(APP_UNLOCK_KEY)?.catch?.(() => {});
  draw();
  return true;
}

/** Shows the waiting state again when the popup reopens during an app unlock. */
async function restoreAppUnlock() {
  if (unlockBusy) return;
  const stored = await ext.storage?.session?.get?.(APP_UNLOCK_KEY).catch(() => null);
  const outcome = stored ? stored[APP_UNLOCK_KEY] : null;
  if (outcome && outcome.state === "pending" && Date.now() - Number(outcome.startedAt || 0) < 120_000) {
    appUnlockRequestId = outcome.requestId;
    unlockBusy = true;
    unlockBusyLabel = "app";
  }
}

function renderOffline(container) {
  const wrap = el("div", "", "offline-wrap");
  const card = el("div", "", "offline-card");

  const brandIcon = document.createElement("img");
  brandIcon.src = showLockIcon() ? "icons/icon-locked-128.png" : "icons/icon-128.png";
  brandIcon.alt = "LocalVault";
  brandIcon.className = "unlock-logo";
  card.append(brandIcon);

  if (statusState.loading) {
    const checking = {
      en: "Checking vault status…", fr: "Vérification de l’état du coffre…",
      es: "Comprobando el estado de la bóveda…", it: "Verifica dello stato della cassaforte…",
      de: "Tresorstatus wird geprüft…", pt: "A verificar o estado do cofre…",
    };
    const language = (ext.i18n?.getUILanguage?.() || navigator.language || "en").split("-")[0];
    card.append(el("h2", checking[language] || checking.en));
  } else if (statusState.hostMissing) {
    const desktopReleasesUrl = "https://github.com/Soflutionltd/localvault/releases/latest";
    card.append(
      el("h2", "Commencez sur LocalVault Desktop"),
      el(
        "p",
        "Créez d'abord votre compte dans l'application LocalVault sur votre Mac ou PC (où vos coffres restent chiffrés en local), puis l'extension se connectera automatiquement.",
        "note",
      ),
    );
    const downloadBtn = el("button", "Télécharger LocalVault (Mac / PC)", "btn");
    downloadBtn.type = "button";
    downloadBtn.addEventListener("click", () => {
      ext.tabs.create({ url: desktopReleasesUrl });
    });
    card.append(
      downloadBtn,
      el(
        "p",
        "Déjà installé ? Dans LocalVault : Réglages > Navigateur > collez cet identifiant puis cliquez sur Installer l'hôte.",
        "note",
      ),
      el("div", ext.runtime.id, "gen-box"),
    );
    const copyId = el("button", "Copier l'identifiant d'extension", "btn btn-secondary");
    copyId.type = "button";
    copyId.addEventListener("click", () => copyText(ext.runtime.id, "Identifiant"));
    card.append(copyId);
  } else if (statusState.offline && statusState.connectionError !== "missing") {
    const denied = statusState.connectionError === "denied";
    card.append(
      el("h2", denied ? "Connexion refusée" : "Liaison avec LocalVault interrompue"),
      el("p", denied
        ? "Vérifiez les autorisations dans Réglages → Navigateur de LocalVault."
        : "Si LocalVault est déjà ouvert, relancez-le. La connexion reprendra automatiquement.", "note"),
    );
  } else if (statusState.offline) {
    const desktopReleasesUrl = "https://github.com/Soflutionltd/localvault/releases/latest";
    card.append(
      el("h2", "Ouvrez LocalVault sur votre ordinateur"),
      el(
        "p",
        "Créez ou déverrouillez d'abord votre compte dans LocalVault (macOS, Windows ou Linux) : l'extension se connectera automatiquement dès le lancement.",
        "note",
      ),
    );
    const downloadBtn = el("button", "Télécharger LocalVault Desktop", "btn btn-secondary");
    downloadBtn.type = "button";
    downloadBtn.addEventListener("click", () => {
      ext.tabs.create({ url: desktopReleasesUrl });
    });
    card.append(downloadBtn);
  } else {
    card.classList.add("unlock-card");
    const waitingForApp = unlockBusy && unlockBusyLabel === "app";
    const biometricOnly = unlockBusy && unlockBusyLabel === "biometric";
    const waitingForTouch = biometricOnly || (unlockBusy && unlockBusyLabel === "touch");
    const confirmWith = statusState.touchIdAvailable ? "Touch ID ou votre mot de passe" : "votre mot de passe";
    card.append(
      el(
        "h2",
        statusState.browserPendingAuth
          ? "Autoriser ce navigateur"
          : statusState.browserLocked
            ? "Extension verrouillée"
            : "Déverrouiller LocalVault",
      ),
      el(
        "p",
        !statusState.exists
          ? "Aucun compte configuré sur cet ordinateur. Ouvrez d'abord LocalVault sur votre Mac / PC pour créer votre compte."
          : waitingForApp
            ? `Confirmez dans LocalVault sur votre ordinateur, avec ${confirmWith}.`
            : waitingForTouch
              ? (biometricOnly ? "Touch ID" : "Confirmez avec Touch ID ou le mot de passe de votre Mac.")
              : showMasterForm
                ? "Saisissez votre mot de passe."
                : statusState.touchIdAvailable
                  ? "Déverrouillez avec Touch ID ou le mot de passe de votre Mac."
                  : `LocalVault s'ouvre sur votre ordinateur : confirmez avec ${confirmWith}.`,
        "note",
      ),
    );

    if (statusState.exists && waitingForApp) {
      const cancelBtn = el("button", "Annuler", "btn btn-secondary");
      cancelBtn.type = "button";
      cancelBtn.addEventListener("click", () => {
        void cancelAppUnlock();
      });
      card.append(cancelBtn);
    } else if (waitingForTouch) {
      const indicator = el("div", "", "touch-pending");
      indicator.setAttribute("role", "status");
      indicator.setAttribute("aria-label", "Touch ID");
      if (!biometricOnly || !statusState.toolbarTouch) indicator.append(svgIcon("fingerprint", 36));
      card.append(indicator);
    } else if (statusState.exists && !showMasterForm) {
      if (unlockError) {
        card.append(el("p", unlockError, "unlock-error"));
      }
      const unlockBtn = el("button", "Déverrouiller", "btn");
      unlockBtn.type = "button";
      unlockBtn.addEventListener("click", () => {
        void (statusState.touchIdAvailable ? startTouchUnlock() : startAppUnlock());
      });
      const masterLink = el("button", "Utiliser le mot de passe", "unlock-link");
      masterLink.type = "button";
      masterLink.addEventListener("click", () => {
        unlockError = "";
        showMasterForm = true;
        draw();
      });
      card.append(unlockBtn, masterLink);
    } else if (statusState.exists) {
      const form = document.createElement("form");
      form.className = "unlock-form";

      const row = el("div", "", "unlock-input-row");
      const pwInput = document.createElement("input");
      pwInput.type = unlockShowPassword ? "text" : "password";
      pwInput.className = "input text-input";
      pwInput.placeholder = "Mot de passe";
      pwInput.autocomplete = "current-password";
      pwInput.disabled = unlockBusy;

      const eyeBtn = el("button", "", "unlock-eye");
      eyeBtn.type = "button";
      eyeBtn.title = unlockShowPassword ? "Masquer" : "Afficher";
      eyeBtn.setAttribute("aria-label", eyeBtn.title);
      eyeBtn.append(svgIcon(unlockShowPassword ? "eyeOff" : "eye", 16));
      eyeBtn.disabled = unlockBusy;
      eyeBtn.addEventListener("click", () => {
        unlockShowPassword = !unlockShowPassword;
        pwInput.type = unlockShowPassword ? "text" : "password";
        eyeBtn.title = unlockShowPassword ? "Masquer" : "Afficher";
        eyeBtn.setAttribute("aria-label", eyeBtn.title);
        eyeBtn.replaceChildren(svgIcon(unlockShowPassword ? "eyeOff" : "eye", 16));
        pwInput.focus();
      });

      row.append(pwInput, eyeBtn);
      form.append(row);

      if (unlockError) {
        form.append(el("p", unlockError, "unlock-error"));
      }

      const submitBtn = el(
        "button",
        unlockBusy && unlockBusyLabel === "password" ? "Déverrouillage…" : "Déverrouiller",
        "btn",
      );
      submitBtn.type = "submit";
      submitBtn.disabled = unlockBusy;
      form.append(submitBtn);

      form.addEventListener("submit", async (event) => {
        event.preventDefault();
        if (unlockBusy) return;
        const password = pwInput.value;
        if (!password) {
          unlockError = "Saisissez votre mot de passe.";
          draw();
          return;
        }
        unlockBusy = true;
        unlockBusyLabel = "password";
        unlockError = "";
        draw();
        const res = await send({ cmd: "unlock_password", password });
        if (res && res.ok && res.unlocked) {
          stopUnlockWatch();
          await loadState();
          draw();
        } else {
          unlockBusy = false;
          unlockBusyLabel = "";
          unlockError = (res && res.error) || "Mot de passe incorrect.";
          draw();
        }
      });

      const appLink = el("button", "Déverrouiller avec l'app LocalVault", "unlock-link");
      appLink.type = "button";
      appLink.disabled = unlockBusy;
      appLink.addEventListener("click", () => {
        unlockError = "";
        void startAppUnlock();
      });

      card.append(form, appLink);
      if (!unlockBusy) {
        requestAnimationFrame(() => pwInput.focus());
      }
    }
  }

  wrap.append(card);
  container.append(wrap);
}

async function syncSelectionAfterSearch(seq) {
  if (seq !== searchSeq) return;
  if (isUserEditingRightPane()) return refreshLeftPaneOnly();
  if (rightMode !== "detail" || !statusState.unlocked) {
    renderPanesOnly();
    return;
  }
  const visible = getVisibleList();
  if (!visible.length) {
    selectSeq++;
    selectedId = null;
    selectedDetail = null;
    renderPanesOnly();
    return;
  }
  if (!selectedId || !visible.some((item) => item.id === selectedId)) {
    const firstId = visible[0].id;
    selectedId = firstId;
    selectedDetail = null;
    renderPanesOnly();
    await selectItem(firstId, true, { allowInterruptEdit: false });
    return;
  }
  renderPanesOnly();
}

function renderPanesOnly() {
  const left = document.querySelector("#left-pane");
  const right = document.querySelector("#right-pane");
  if (!left || !right) return;
  faviconObserver.disconnect();
  renderLeftPane(left);
  right.replaceChildren();
  if (rightMode === "generator") renderGeneratorPane(right);
  else if (rightMode === "create") renderCreatePane(right);
  else renderDetailPane(right);
}

function openFilterAccountsMode() {
  if (statusState.browserRestricted) {
    showToast("Coffres gérés dans LocalVault Desktop (mode restreint)");
    return;
  }
  const initialIds =
    enabledVaultIds.length > 0 ? enabledVaultIds : allVaults.map((v) => v.id);
  draftEnabledVaultIds = new Set(initialIds);
  editingVaultFilter = true;
  draw();
}

async function saveVaultFilterSelection() {
  if (allVaults.length > 0 && draftEnabledVaultIds.size === 0) {
    showToast("Sélectionnez au moins un coffre");
    return;
  }
  const normalized =
    draftEnabledVaultIds.size === allVaults.length ? [] : [...draftEnabledVaultIds];
  const saved = await send({ cmd: "set-prefs", prefs: { enabledVaultIds: normalized } });
  if (!saved?.ok) {
    showToast("Impossible de mémoriser le coffre.");
    return;
  }
  enabledVaultIds = normalized;
  editingVaultFilter = false;
  resetVaultSelection();
  draw();
  await loadState();
  draw();
  showToast("Filtre des coffres enregistré");
}

async function applyDrawerScopeSelection(accountId, vaultId = null) {
  const scope = accountId ? { accountId, vaultId } : null;
  try {
    await ext.storage.local.set({ lv_suggestion_scope: scope });
  } catch {
    showToast("Impossible de mémoriser le coffre.");
    return;
  }
  activeAccountScopeId = accountId;
  activeVaultScopeId = vaultId;
  resetVaultSelection();
  showAccountsDrawer = false;
  rightMode = "detail";
  draw();
  await loadState();
  draw();
}

function resetVaultSelection() {
  // Old requests and cached site suggestions belong to the previous selection.
  loadSeq++;
  selectSeq++;
  clearSearch();
  selectedId = null;
  selectedDetail = null;
  siteMatches = [];
  siteMatchesByDomain = {};
  allItems = [];
  identities = [];
  cards = [];
  snapshotRevision = null;
  snapshotAllItemsComplete = false;
  hydratedFromSnapshot = false;
  clearPopupSnapshot();
}

function renderAccountsDrawer() {
  const overlay = el("div", "", "accounts-drawer");
  overlay.addEventListener("click", (event) => event.stopPropagation());

  // Left column: Accounts and vaults
  const leftCol = el("div", "", "drawer-left");
  const leftHead = el("div", "", `drawer-left-head${editingVaultFilter ? " editing" : ""}`);

  if (editingVaultFilter) {
    leftHead.append(el("h3", "Comptes et coffres", "drawer-title"));
    const editActions = el("div", "", "drawer-edit-actions");
    const saveBtn = el("button", "Enregistrer", "btn drawer-save-btn");
    saveBtn.type = "button";
    saveBtn.addEventListener("click", () => {
      saveVaultFilterSelection().catch(() => {});
    });
    const cancelBtn = el("button", "Annuler", "btn btn-secondary btn-sm");
    cancelBtn.type = "button";
    cancelBtn.addEventListener("click", () => {
      editingVaultFilter = false;
      draw();
    });
    editActions.append(saveBtn, cancelBtn);
    leftHead.append(editActions);
  } else {
    leftHead.append(el("h3", "Comptes et coffres", "drawer-title"));
    const editBtn = el("button", "", "icon-btn drawer-edit-btn");
    editBtn.type = "button";
    editBtn.title = "Filtrer les comptes";
    editBtn.setAttribute("aria-label", "Filtrer les comptes");
    editBtn.append(svgIcon("pencil", 15));
    editBtn.addEventListener("click", () => openFilterAccountsMode());
    leftHead.append(editBtn);
  }
  leftCol.append(leftHead);

  const scroll = el("div", "", "drawer-scroll");

  // Group unlocked accounts + their vaults, then locked accounts
  const unlockedAccounts = allAccounts.filter((acc) => acc.unlocked !== false);
  const lockedAccounts = allAccounts.filter((acc) => acc.unlocked === false);

  if (!editingVaultFilter) {
    const isAllSelected = !activeVaultScopeId && !activeAccountScopeId;
    const allBtn = el("button", "", `drawer-account-row clickable${isAllSelected ? " selected" : ""}`);
    allBtn.type = "button";
    const allBadge = el("span", "", "drawer-vault-badge all-badge");
    allBadge.append(svgIcon("all-items", 13));
    allBtn.append(allBadge, el("span", "Tous les coffres", "drawer-acc-name"));
    allBtn.addEventListener("click", () => applyDrawerScopeSelection(null));
    scroll.append(allBtn);
  }

  for (const acc of unlockedAccounts) {
    const accVaults = allVaults.filter((v) => (v.account_id || "primary") === acc.id);
    const visibleVaults = editingVaultFilter
      ? accVaults
      : accVaults.filter((v) => isVaultEnabled(v.id));

    if (!editingVaultFilter && visibleVaults.length === 0 && accVaults.length > 0) {
      continue;
    }

    const group = el("div", "", "drawer-account-group");
    const accDisplayName = acc.name || "Compte personnel";
    const accRow = el("div", "", "drawer-account-row");
    const accAvatar = el("span", initials(accDisplayName), "drawer-acc-avatar");
    accAvatar.style.background = colorForAccount(acc.color);
    accRow.append(accAvatar, el("span", accDisplayName, "drawer-acc-name"));
    if (editingVaultFilter && accVaults.length > 1) {
      const allChecked = accVaults.every((v) => draftEnabledVaultIds.has(v.id));
      const accCb = document.createElement("input");
      accCb.type = "checkbox";
      accCb.className = "drawer-checkbox";
      accCb.checked = allChecked;
      accCb.title = allChecked ? "Tout décocher pour ce compte" : "Tout cocher pour ce compte";
      accCb.addEventListener("change", () => {
        for (const v of accVaults) {
          if (accCb.checked) draftEnabledVaultIds.add(v.id);
          else draftEnabledVaultIds.delete(v.id);
        }
        draw();
      });
      accRow.append(accCb);
    }
    group.append(accRow);

    for (const v of visibleVaults) {
      const badge = el("span", "", "drawer-vault-badge");
      badge.append(vaultImage(v, 22));
      if (editingVaultFilter) {
        const row = el("label", "", "drawer-vault-row editing");
        const cb = document.createElement("input");
        cb.type = "checkbox";
        cb.className = "drawer-checkbox";
        cb.checked = draftEnabledVaultIds.has(v.id);
        cb.addEventListener("change", () => {
          if (cb.checked) draftEnabledVaultIds.add(v.id);
          else draftEnabledVaultIds.delete(v.id);
        });
        row.append(badge, el("span", v.name, "drawer-row-label"), cb);
        group.append(row);
      } else {
        const isScoped = activeVaultScopeId === v.id && activeAccountScopeId === acc.id;
        const row = el("button", "", `drawer-vault-row${isScoped ? " selected" : ""}`);
        row.type = "button";
        row.append(badge, el("span", v.name, "drawer-row-label"));
        row.setAttribute("aria-pressed", String(isScoped));
        row.addEventListener("click", () => applyDrawerScopeSelection(acc.id, v.id));
        group.append(row);
      }
    }

    scroll.append(group);
  }

  if (lockedAccounts.length > 0) {
    const lockedWrap = el("div", "", "drawer-locked-section");
    for (const acc of lockedAccounts) {
      const row = el("button", "", "drawer-account-row locked");
      row.type = "button";
      row.title = "Déverrouiller ce compte dans LocalVault sur votre ordinateur";
      const accAvatar = el("span", initials(acc.name || "C"), "drawer-acc-avatar locked");
      const lockSpan = el("span", "", "drawer-lock-icon");
      lockSpan.append(svgIcon("lock", 15));
      row.append(accAvatar, el("span", acc.name || "Compte verrouillé", "drawer-acc-name"), lockSpan);
      row.addEventListener("click", async () => {
        pendingUnlockAccountId = acc.id;
        ext.storage?.session?.set({ pendingUnlockAccountId: acc.id }).catch(() => {});
        const res = await send({ cmd: "unlock_via_app", accountId: acc.id });
        if (!res || res.ok === false) {
          pendingUnlockAccountId = null;
          ext.storage?.session?.remove("pendingUnlockAccountId").catch(() => {});
          showToast((res && res.error) || "Ouvrez LocalVault sur votre ordinateur pour déverrouiller ce compte");
        } else {
          showAccountsDrawer = false;
          draw();
        }
      });
      lockedWrap.append(row);
    }
    scroll.append(lockedWrap);
  }

  const addAccBtn = el("button", "", "drawer-add-account-btn");
  addAccBtn.type = "button";
  const addAccIcon = el("span", "", "drawer-add-icon");
  addAccIcon.append(svgIcon("plus", 14));
  addAccBtn.append(addAccIcon, el("span", "Ajouter un compte", "drawer-row-label"));
  addAccBtn.addEventListener("click", async () => {
    const res = await send({ cmd: "focus_desktop" });
    if (res && res.ok === false) {
      showToast("Ouvrez LocalVault sur votre ordinateur pour ajouter un compte");
    } else {
      showAccountsDrawer = false;
      draw();
    }
  });
  scroll.append(addAccBtn);

  leftCol.append(scroll);

  // Right column: Notifications + bottom quick actions
  const rightCol = el("div", "", "drawer-right");

  const notifPane = el("div", "", "drawer-notif-pane");
  const notifHead = el("div", "", "drawer-notif-head");
  notifHead.append(el("h3", "Notifications", "drawer-title"));
  const closeBtn = el("button", "", "icon-btn");
  closeBtn.type = "button";
  closeBtn.title = "Fermer";
  closeBtn.setAttribute("aria-label", "Fermer");
  closeBtn.append(svgIcon("close", 16));
  closeBtn.addEventListener("click", () => {
    showAccountsDrawer = false;
    editingVaultFilter = false;
    draw();
  });
  notifHead.append(closeBtn);
  notifPane.append(notifHead);

  const notifBody = el("div", "", "drawer-notif-body");
  if (pendingSave && pendingSave.url) {
    const card = el("div", "", "drawer-notif-card");
    card.append(
      el("strong", `Enregistrer ${pendingSave.title || "cet identifiant"} ?`),
      el("span", pendingSave.username || pendingSave.url, "note"),
    );
    const viewBtn = el("button", "Afficher", "btn btn-sm");
    viewBtn.type = "button";
    viewBtn.addEventListener("click", () => {
      showAccountsDrawer = false;
      rightMode = "detail";
      draw();
    });
    card.append(viewBtn);
    notifBody.append(card);
  } else if (statusState.browserRestricted) {
    notifBody.append(
      el("p", "Mode navigateur restreint actif sur ce profil.", "drawer-notif-empty"),
    );
  } else {
    notifBody.append(el("p", "Vous êtes à jour.", "drawer-notif-empty"));
  }
  notifPane.append(notifBody);

  const footerMenu = el("div", "", "drawer-footer-menu");
  function addFooterAction(iconName, label, onClick) {
    const btn = el("button", "", "drawer-footer-item");
    btn.type = "button";
    const ic = el("span", "", "drawer-footer-icon");
    ic.append(svgIcon(iconName, 16));
    btn.append(ic, el("span", label));
    btn.addEventListener("click", onClick);
    footerMenu.append(btn);
  }

  addFooterAction("lock", "Verrouiller LocalVault", () => {
    performLock();
  });
  addFooterAction("settings", "Paramètres", () => {
    ext.runtime.openOptionsPage();
  });
  addFooterAction("shield", "Définir par défaut dans ce navigateur", () => {
    ext.tabs.create({ url: ext.runtime.getURL("options.html#browser") });
  });
  addFooterAction("help", "Besoin d'aide ?", () => {
    ext.tabs.create({ url: ext.runtime.getURL("options.html#about") });
  });
  addFooterAction("alert", "Signaler un problème", () => {
    ext.tabs.create({ url: "https://github.com/Soflutionltd/localvault/issues" });
  });

  rightCol.append(notifPane, footerMenu);
  overlay.append(leftCol, rightCol);
  return overlay;
}

function renderDefaultManagerBanner() {
  const bo = browserOverrideState;
  if (!bo || !bo.supported || bo.dismissedBanner) return null;
  if (bo.controlled || bo.blockedByPolicy) return null;

  const banner = el("div", "", `default-mgr-banner${bo.blockedByOther ? " warn" : ""}`);
  const head = el("div", "", "default-mgr-head");
  const copy = el("div", "", "default-mgr-copy");
  if (bo.blockedByOther) {
    copy.append(
      el("strong", "Autre gestionnaire détecté (1Password, Bitwarden…)"),
      el(
        "span",
        `Désactivez l'ancienne extension dans ${bo.browserName || "votre navigateur"} pour que LocalVault soit par défaut.`,
      ),
    );
  } else {
    copy.append(
      el("strong", `Définir LocalVault par défaut dans ${bo.browserName || "ce navigateur"}`),
      el("span", "Désactive les popups de mots de passe intégrées du navigateur."),
    );
  }

  const dismissBtn = el("button", "×", "default-mgr-dismiss");
  dismissBtn.type = "button";
  dismissBtn.title = "Masquer";
  dismissBtn.setAttribute("aria-label", "Masquer");
  dismissBtn.addEventListener("click", async () => {
    if (browserOverrideState) browserOverrideState.dismissedBanner = true;
    await send({ cmd: "dismiss-default-manager-banner" });
    draw();
  });
  head.append(copy, dismissBtn);

  const actions = el("div", "", "default-mgr-actions");
  if (bo.blockedByOther) {
    const extBtn = el("button", "Ouvrir les extensions", "btn btn-sm");
    extBtn.type = "button";
    extBtn.addEventListener("click", () => {
      send({ cmd: "open-browser-page", target: "extensions" });
    });
    const retryBtn = el("button", "Vérifier", "btn btn-sm btn-ghost");
    retryBtn.type = "button";
    retryBtn.addEventListener("click", async () => {
      const next = await send({ cmd: "enable-default-password-manager" });
      if (next) browserOverrideState = next;
      draw();
    });
    actions.append(extBtn, retryBtn);
  } else {
    const activateBtn = el("button", "Activer par défaut", "btn btn-sm");
    activateBtn.type = "button";
    activateBtn.addEventListener("click", async () => {
      const next = await send({ cmd: "enable-default-password-manager" });
      if (next) browserOverrideState = next;
      draw();
    });
    const pwdBtn = el("button", "Mots de passe", "btn btn-sm btn-ghost");
    pwdBtn.type = "button";
    pwdBtn.addEventListener("click", () => {
      send({ cmd: "open-browser-page", target: "passwords" });
    });
    actions.append(activateBtn, pwdBtn);
  }

  banner.append(head, actions);
  return banner;
}

function draw() {
  if (!root) return;
  faviconObserver.disconnect();
  if (!statusState.unlocked) {
    faviconCache.clear();
    iconController.abort();
    iconController = new AbortController();
    iconDownloads.clear();
  }
  const focusedSearch = root.querySelector(".search-input:focus");
  root.replaceChildren();
  root.append(renderTopbar());
  if (focusedSearch && statusState.unlocked) {
    const next = root.querySelector(".search-input");
    next.focus({preventScroll: true});
    next.setSelectionRange(focusedSearch.selectionStart, focusedSearch.selectionEnd);
  }

  if (!statusState.unlocked) {
    showAccountsDrawer = false;
    editingVaultFilter = false;
    renderOffline(root);
    return;
  }

  const dmBanner = renderDefaultManagerBanner();
  if (dmBanner) {
    root.append(dmBanner);
  }

  const split = el("div", "", "split");
  const left = el("aside", "", "left-pane");
  left.id = "left-pane";
  const right = el("section", "", "right-pane");
  right.id = "right-pane";
  split.append(left, right);
  root.append(split);
  renderPanesOnly();

  if (showAccountsDrawer) {
    root.append(renderAccountsDrawer());
  }
}

// Render before any browser IPC, even on a cold service-worker start.
draw();
const openingStatus = readOpeningStatus();

async function readOpeningStatus() {
  // A stale native port may disconnect on first use after a desktop restart.
  // Retry only that quick status read, never a refusal or an unlock request.
  const deadline = performance.now() + 3_000;
  const read = async message => {
    const response = await sendOnce(message, Math.max(0, deadline - performance.now()));
    if (response && !response.transient && (!response.offline || response.connection_error || response.hostMissing)) {
      return response;
    }
    return { ok: false, offline: true, connection_error: "unreachable" };
  };
  const first = await read({ cmd: "status", opening: true });
  if (!first.offline || first.connection_error !== "unreachable" || first.hostMissing ||
      deadline - performance.now() < 2_000) return first;
  await new Promise(resolve => setTimeout(resolve, 150));
  const next = await read({ cmd: "status" });
  return first.resume_password ? { ...next, resume_password: true } : next;
}

Promise.all([
  resolveActiveTabInfo(),
  ext.storage?.session
    ? ext.storage.session
        .get([POPUP_SNAPSHOT_KEY, POPUP_CREATE_DRAFT_KEY, "pendingSave", "openCreateKind", "openUsualPassword"])
        .catch(() => ({}))
    : Promise.resolve({}),
])
  .then(async ([, initialSession]) => {
    const savedDraft = initialSession?.[POPUP_CREATE_DRAFT_KEY];
    if (
      savedDraft &&
      typeof savedDraft === "object" &&
      savedDraft.fields &&
      (!savedDraft.domain || !pageInfo.domain || savedDraft.domain === pageInfo.domain)
    ) {
      createDraft = savedDraft;
      createKind = savedDraft.kind || "login";
      rightMode = "create";
      selectedId = null;
    }
    const usual = initialSession?.openUsualPassword;
    if (usual) ext.storage.session.remove("openUsualPassword").catch(() => {});
    await loadState(initialSession, openingStatus);
    if (usual?.tabId === activeTabId && usual.expiresAt > Date.now() && statusState.unlocked) {
      await editUsualPassword(usual.itemId);
    }
  })
  .then(() => {
    if (statusState.unlocked && isUserEditingRightPane() && document.getElementById("right-pane")) {
      refreshLeftPaneOnly();
    } else {
      draw();
    }
  })
  .catch((err) => {
    statusState.loading = false;
    statusState.unlocked = false;
    statusState.offline = true;
    statusState.error = String(err && err.message ? err.message : err);
    draw();
  });
document.addEventListener("click", () => {
  if (showMenu || showFilterMenu) {
    showMenu = false;
    showFilterMenu = false;
    if (isUserEditingRightPane()) {
      refreshLeftPaneOnly();
    } else {
      renderPanesOnly();
    }
  }
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") {
    if (editingVaultFilter) {
      editingVaultFilter = false;
      draw();
    } else if (showAccountsDrawer) {
      showAccountsDrawer = false;
      draw();
    } else if (showFilterMenu) {
      showFilterMenu = false;
      renderPanesOnly();
    } else if (showMenu) {
      showMenu = false;
      renderPanesOnly();
    }
  }
});

