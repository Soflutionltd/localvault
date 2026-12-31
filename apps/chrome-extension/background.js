importScripts("detect.js");

const HOST = "com.localvault.host";
const ACCENT_BLUE = "#1A6DFF";
const LOCK_SYNC_ALARM = "lv-lock-sync";
const BROWSER_LOCK_KEY = "lv_browser_locked";
const BROWSER_ENROLLED_KEY = "lv_browser_enrolled";
const BROWSER_ACTIVITY_KEY = "lv_browser_last_activity";
/** Outcome of an unlock confirmed in the desktop app, read by the popup. */
const APP_UNLOCK_KEY = "lv_app_unlock";

const ICON_UNLOCKED = {
  16: "icons/icon-16.png",
  32: "icons/icon-32.png",
  48: "icons/icon-48.png",
};
const ICON_LOCKED = {
  16: "icons/icon-locked-16.png",
  32: "icons/icon-locked-32.png",
  48: "icons/icon-locked-48.png",
};

/** @type {"unknown" | "unlocked" | "locked" | "browser_locked" | "offline"} */
let lastActionLockState = "unknown";

const DEFAULT_PREFS = {
  desktopIntegration: true,
  defaultPasswordManager: true,
  showBadgeCount: true,
  suppressBrowserPasskeyAutofill: true,
  showInlineIcons: true,
  showQuickSignInBanner: true,
  showSaveBanner: true,
  allowPaymentIframes: true,
  defaultAutosubmit: true,
  defaultAutosubmitExplicit: false,
  browserAutoLockMinutes: 0,
  defaultManagerBannerDismissed: false,
  enabledVaultIds: [],
  excludedDomains: [],
};

function setActionLockIcon(state) {
  if (!chrome.action) return;
  const normalized =
    state === "unlocked"
      ? "unlocked"
      : state === "browser_locked"
        ? "browser_locked"
        : state === "offline"
          ? "offline"
          : "locked";
  const changed = lastActionLockState !== normalized;
  if (changed) {
    lastActionLockState = normalized;
    chrome.action
      .setIcon({ path: normalized === "locked" || normalized === "browser_locked" ? ICON_LOCKED : ICON_UNLOCKED })
      .catch(() => {});
    const title =
      normalized === "unlocked"
        ? "LocalVault"
        : normalized === "browser_locked"
          ? "LocalVault (extension verrouillée)"
          : normalized === "offline"
            ? "LocalVault (hors ligne)"
            : "LocalVault (verrouillé)";
    chrome.action.setTitle({ title }).catch(() => {});
  }
  if (normalized !== "unlocked") {
    // A locked page can report its state once per field and frame.
    if (changed) clearAllTabBadges();
    queuePending(() => chrome.storage.session.remove("pendingSave"));
    if (typeof tabDraftUsernames !== "undefined") tabDraftUsernames.clear();
    if (typeof loginFlows !== "undefined") loginFlows.clear();
    chrome.storage?.session?.remove?.(["lv_popup_snapshot"])?.catch?.(() => {});
  }
}

async function browserAuthState() {
  try {
    const stored = await chrome.storage.local.get([BROWSER_LOCK_KEY, BROWSER_ENROLLED_KEY]);
    const enrolled = Boolean(stored && stored[BROWSER_ENROLLED_KEY]);
    const explicitLock = Boolean(stored && stored[BROWSER_LOCK_KEY]);
    return { enrolled, locked: explicitLock || !enrolled };
  } catch {
    return { enrolled: false, locked: true };
  }
}

async function isBrowserLocked() {
  const auth = await browserAuthState();
  return auth.locked;
}

async function markBrowserEnrolled() {
  await chrome.storage.local
    .set({
      [BROWSER_ENROLLED_KEY]: true,
      [BROWSER_LOCK_KEY]: false,
      [BROWSER_ACTIVITY_KEY]: Date.now(),
    })
    .catch(() => {});
}

async function finishBrowserUnlock(generation) {
  await markBrowserEnrolled();
  if (generation !== lockGeneration) return false;
  setActionLockIcon("unlocked");
  resolveTargetTab().then((tab) => {
    if (tab?.id && tab.url) return updateBadgeForTab(tab.id, tab.url);
  }).catch(() => {});
  return true;
}

async function setBrowserLocked(locked) {
  // A later explicit lock supersedes an outstanding biometric confirmation.
  lockGeneration++;
  const flag = Boolean(locked);
  const payload = { [BROWSER_LOCK_KEY]: flag };
  if (!flag) {
    payload[BROWSER_ACTIVITY_KEY] = Date.now();
  }
  await chrome.storage.local.set(payload).catch(() => {});
  if (flag) {
    setActionLockIcon("browser_locked");
  }
}

async function touchBrowserActivity() {
  await chrome.storage.local.set({ [BROWSER_ACTIVITY_KEY]: Date.now() }).catch(() => {});
}

/**
 * Follows an unlock the person confirms in the desktop app. Polls instead of holding one long
 * native call, so the native queue keeps serving the popup meanwhile.
 * @param {string} requestId
 * @param {boolean} openPopupWhenDone false when a page asked: the page carries on by itself.
 */
async function watchAppUnlock(requestId, openPopupWhenDone = true) {
  const session = chrome.storage.session;
  await session.set({ [APP_UNLOCK_KEY]: { requestId, state: "pending", startedAt: Date.now() } });
  const deadline = Date.now() + 125_000;
  while (Date.now() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, 1000));
    const stored = await session.get(APP_UNLOCK_KEY);
    if (stored?.[APP_UNLOCK_KEY]?.requestId !== requestId) return;
    const res = await sendNative({ cmd: "browser_unlock_poll", request_id: requestId });
    if (res && res.ok !== false && res.unlocked) {
      await markBrowserEnrolled();
      setActionLockIcon("unlocked");
      await session.remove(APP_UNLOCK_KEY);
      if (openPopupWhenDone) openActionPopup().catch(() => {});
      return;
    }
    if (res && (res.denied || res.expired)) {
      await session.set({
        [APP_UNLOCK_KEY]: { requestId, state: res.denied ? "denied" : "expired", error: res.error || "" },
      });
      return;
    }
  }
  await session.set({
    [APP_UNLOCK_KEY]: { requestId, state: "expired", error: "La demande a expiré. Réessayez." },
  });
}

async function evaluateBrowserAutoLock() {
  const lockedNow = await isBrowserLocked();
  if (lockedNow) return true;
  const prefs = await getPrefs();
  const minutes = Number(prefs.browserAutoLockMinutes || 0);
  if (!Number.isFinite(minutes) || minutes <= 0) return false;
  try {
    const stored = await chrome.storage.local.get([BROWSER_ACTIVITY_KEY]);
    const last = Number(stored?.[BROWSER_ACTIVITY_KEY] || 0);
    if (!last) {
      await touchBrowserActivity();
      return false;
    }
    if (Date.now() - last >= minutes * 60_000) {
      await setBrowserLocked(true);
      return true;
    }
  } catch {
    return false;
  }
  return false;
}

function ensureLockSyncAlarm() {
  if (!chrome.alarms) return;
  chrome.alarms.create(LOCK_SYNC_ALARM, { periodInMinutes: 1 });
}

async function syncLockIconWithDesktop() {
  const browserLocked = await evaluateBrowserAutoLock();
  if (browserLocked) {
    setActionLockIcon("browser_locked");
    return { unlocked: false, browser_locked: true };
  }
  const prefs = await getPrefs();
  if (!prefs.desktopIntegration) {
    setActionLockIcon("offline");
    return { unlocked: false, offline: true };
  }
  const res = await sendNative({ id: Date.now(), cmd: "status" });
  if (!res || res.offline || res.hostMissing) {
    setActionLockIcon("offline");
    return res;
  }
  if (res.unlocked) {
    setActionLockIcon("unlocked");
  } else {
    setActionLockIcon("locked");
  }
  return res;
}

function privacySettingGet(setting) {
  return new Promise((resolve) => {
    if (!setting || typeof setting.get !== "function") {
      resolve(null);
      return;
    }
    setting.get({}, (details) => {
      if (chrome.runtime.lastError) {
        resolve(null);
        return;
      }
      resolve(details || null);
    });
  });
}

function privacySettingSet(setting, value) {
  return new Promise((resolve) => {
    if (!setting || typeof setting.set !== "function") {
      resolve(false);
      return;
    }
    setting.set({ value }, () => {
      resolve(!chrome.runtime.lastError);
    });
  });
}

function privacySettingClear(setting) {
  return new Promise((resolve) => {
    if (!setting || typeof setting.clear !== "function") {
      resolve(false);
      return;
    }
    setting.clear({}, () => {
      resolve(!chrome.runtime.lastError);
    });
  });
}

async function applyBrowserPasswordManagerOverride(enabled) {
  const services = chrome.privacy?.services;
  if (!services) {
    return { supported: false, controlled: false, blockedByOther: false, blockedByPolicy: false };
  }
  const targets = [
    services.passwordSavingEnabled,
    services.autofillAddressEnabled,
    services.autofillCreditCardEnabled,
  ].filter(Boolean);

  if (!targets.length) {
    return { supported: false, controlled: false, blockedByOther: false, blockedByPolicy: false };
  }

  let controlledCount = 0;
  let blockedByOther = false;
  let blockedByPolicy = false;

  for (const setting of targets) {
    const info = await privacySettingGet(setting);
    if (!info) continue;
    const level = info.levelOfControl;
    if (level === "not_controllable") {
      blockedByPolicy = true;
      continue;
    }
    if (level === "controlled_by_other_extensions") {
      blockedByOther = true;
      continue;
    }
    if (enabled) {
      if (await privacySettingSet(setting, false)) {
        controlledCount += 1;
      }
    } else {
      await privacySettingClear(setting);
    }
  }

  return {
    supported: true,
    controlled: enabled && controlledCount > 0,
    blockedByOther,
    blockedByPolicy,
  };
}

function getBrowserManagementInfo() {
  const ua = typeof navigator !== "undefined" && navigator.userAgent ? navigator.userAgent : "";
  if (typeof navigator !== "undefined" && navigator.brave) {
    return {
      browserName: "Brave",
      extensionsUrl: "brave://extensions",
      passwordsUrl: "brave://password-manager/settings",
    };
  }
  if (/\bEdg\//.test(ua)) {
    return {
      browserName: "Microsoft Edge",
      extensionsUrl: "edge://extensions",
      passwordsUrl: "edge://wallet/passwords",
    };
  }
  if (/\bOPR\//.test(ua)) {
    return {
      browserName: "Opera",
      extensionsUrl: "opera://extensions",
      passwordsUrl: "opera://password-manager/settings",
    };
  }
  if (/\bVivaldi\//.test(ua)) {
    return {
      browserName: "Vivaldi",
      extensionsUrl: "vivaldi://extensions",
      passwordsUrl: "vivaldi://settings/privacy",
    };
  }
  return {
    browserName: "Chrome",
    extensionsUrl: "chrome://extensions",
    passwordsUrl: "chrome://password-manager/settings",
  };
}

async function syncBrowserDefaultManager() {
  const prefs = await getPrefs();
  const state = await applyBrowserPasswordManagerOverride(prefs.defaultPasswordManager !== false);
  return {
    ...state,
    enabled: prefs.defaultPasswordManager !== false,
    dismissedBanner: Boolean(prefs.defaultManagerBannerDismissed),
    ...getBrowserManagementInfo(),
  };
}

const LOGIN_FLOW_TTL_MS = 90_000;
const DRAFT_USERNAME_TTL_MS = 5 * 60_000;
const PENDING_SAVE_TTL_MS = 3 * 60_000;
const TAB_RECENT_TTL_MS = 30 * 60_000;
const RECENT_BY_DOMAIN_KEY = "lv_recent_by_domain";
const MAX_RECENT_PER_DOMAIN = 5;
const MAX_RECENT_DOMAINS = 200;
/**
 * A sign-in that spans several pages, per tab: which item, for which account, and the steps
 * already filled. A step is filled once: when the site asks for it again, the password or code
 * was refused, or the site switched to another account, and the flow stops.
 * @type {Map<number, { itemId: string, host: string, origin: string, completed?: boolean, username: string, autoSubmit: boolean, autoSubmitTotp: boolean, passwordDone: boolean, totpDone: boolean, expiresAt: number }>}
 */
const loginFlows = new Map();
/** @type {Map<number, { username: string, host: string, expiresAt: number }>} */
const tabDraftUsernames = new Map();
/** @type {Map<number, { itemId: string, host: string, at: number }>} */
const tabRecentItems = new Map();

chrome.tabs.onRemoved?.addListener((tabId) => {
  loginFlows.delete(tabId);
  tabDraftUsernames.delete(tabId);
  queuePending(() => forgetPending(tabId));
  tabRecentItems.delete(tabId);
});

async function recordItemUsage(itemId, url, tabId) {
  const id = String(itemId || "").trim();
  const host = baseHost(url || "");
  if (!id || !host) return;
  const now = Date.now();
  if (tabId) {
    tabRecentItems.set(tabId, { itemId: id, host, at: now });
  }
  try {
    const stored = await chrome.storage.local.get(RECENT_BY_DOMAIN_KEY);
    const map =
      stored && stored[RECENT_BY_DOMAIN_KEY] && typeof stored[RECENT_BY_DOMAIN_KEY] === "object"
        ? { ...stored[RECENT_BY_DOMAIN_KEY] }
        : {};
    const prev = Array.isArray(map[host]) ? map[host] : [];
    const next = [{ id, at: now }, ...prev.filter((e) => e && e.id !== id)].slice(
      0,
      MAX_RECENT_PER_DOMAIN,
    );
    map[host] = next;
    const keys = Object.keys(map);
    if (keys.length > MAX_RECENT_DOMAINS) {
      keys
        .sort((a, b) => ((map[b]?.[0]?.at || 0) - (map[a]?.[0]?.at || 0)))
        .slice(MAX_RECENT_DOMAINS)
        .forEach((k) => delete map[k]);
    }
    await chrome.storage.local.set({ [RECENT_BY_DOMAIN_KEY]: map });
  } catch {
    // Non-fatal: recency tracking is best-effort
  }
}

async function annotateAndSortMatches(matches, url, tabId) {
  if (!Array.isArray(matches) || matches.length <= 1) return matches;
  const host = baseHost(url || "");
  if (!host) return matches;
  const now = Date.now();
  const tabEntry = tabId ? tabRecentItems.get(tabId) : null;
  const activeTabItemId =
    tabEntry && tabEntry.host === host && now - tabEntry.at < TAB_RECENT_TTL_MS
      ? tabEntry.itemId
      : null;
  const activeTabAt = activeTabItemId ? tabEntry.at : 0;

  let domainEntries = [];
  try {
    const stored = await chrome.storage.local.get(RECENT_BY_DOMAIN_KEY);
    const map = stored && stored[RECENT_BY_DOMAIN_KEY];
    if (map && Array.isArray(map[host])) {
      domainEntries = map[host];
    }
  } catch {
    // ignore storage read error
  }
  const domainAtById = new Map();
  for (const entry of domainEntries) {
    if (entry && entry.id && !domainAtById.has(entry.id)) {
      domainAtById.set(entry.id, Number(entry.at || 0));
    }
  }
  if (!activeTabItemId && domainAtById.size === 0) return matches;

  return matches
    .map((item, idx) => {
      const id = item && item.id;
      let score = 0;
      let at = 0;
      if (id && id === activeTabItemId) {
        score = 2;
        at = activeTabAt;
      } else if (id && domainAtById.has(id)) {
        score = 1;
        at = domainAtById.get(id) || 0;
      }
      return {
        item: { ...item, _recentScore: score, _recentAt: at },
        score,
        at,
        idx,
      };
    })
    .sort((a, b) => b.score - a.score || b.at - a.at || a.idx - b.idx)
    .map((entry) => entry.item);
}

function baseHost(urlStr) {
  const project = LocalVaultDetect.localProject(urlStr);
  if (project) return project;
  try {
    const h = new URL(urlStr).hostname.toLowerCase().replace(/^www\./, "");
    const parts = h.split(".");
    return parts.length >= 2 ? parts.slice(-2).join(".") : h;
  } catch {
    return "";
  }
}

/**
 * Adds the page's site to the excluded sites: no LocalVault icon or menu there any more.
 * The person brings it back in the settings, under the excluded sites.
 * @param {string} pageUrl
 */
async function hideOnSite(pageUrl) {
  let host = "";
  try {
    host = new URL(pageUrl).hostname.replace(/^www\./, "").toLowerCase();
  } catch {
    return;
  }
  if (!host) return;
  const stored = await chrome.storage.local.get("lv_prefs");
  const raw = stored.lv_prefs || {};
  const excluded = new Set(Array.isArray(raw.excludedDomains) ? raw.excludedDomains : []);
  excluded.add(host);
  await chrome.storage.local.set({ lv_prefs: { ...raw, excludedDomains: [...excluded] } });
}

async function getPrefs() {
  const stored = await chrome.storage.local.get("lv_prefs");
  const raw = stored.lv_prefs || {};
  const merged = { ...DEFAULT_PREFS, ...raw };
  // One-time migration: previous versions persisted defaultAutosubmit=false whenever any
  // unrelated option was saved. Enable auto-submit by default until the user explicitly toggles it.
  if (!raw.defaultAutosubmitExplicit) {
    merged.defaultAutosubmit = true;
  }
  return merged;
}

let nativePort = null;
let nextNativeReqId = 1;
/** @type {Array<{ id: number, command: any, followers: Array<(val: any) => void>, resolve: (val: any) => void, timeoutMs: number, timer: any }>} */
const nativeQueue = [];
let nativeInFlight = null;

function nativeErrorFromMessage(msg) {
  const text = String(msg || "");
  if (text.includes("not found") || text.includes("forbidden")) {
    return {
      ok: false,
      hostMissing: true,
      error: "Hôte natif non installé ou non autorisé dans LocalVault.",
    };
  }
  return {
    ok: false,
    offline: true,
    connection_error: "unreachable",
    error: "La liaison avec LocalVault a été interrompue.",
  };
}

function failNativeQueue(errPayload) {
  if (nativeInFlight) {
    clearTimeout(nativeInFlight.timer);
    nativeInFlight.resolve(errPayload);
    nativeInFlight = null;
  }
  while (nativeQueue.length > 0) {
    const item = nativeQueue.shift();
    clearTimeout(item.timer);
    item.resolve(errPayload);
  }
}

function ensureNativePort() {
  if (nativePort) return nativePort;
  let port;
  try {
    port = chrome.runtime.connectNative(HOST);
  } catch (err) {
    return { error: nativeErrorFromMessage(err && err.message ? err.message : err) };
  }
  nativePort = port;
  port.onMessage.addListener((response) => {
    if (nativePort !== port) return;
    const current = nativeInFlight;
    if (
      current &&
      response &&
      response.id !== undefined &&
      response.id !== null &&
      current.id !== undefined &&
      Number(response.id) !== Number(current.id)
    ) {
      return;
    }
    nativeInFlight = null;
    if (current) {
      clearTimeout(current.timer);
      current.resolve(response || { ok: false, error: "Réponse vide de LocalVault." });
    }
    pumpNativeQueue();
  });
  port.onDisconnect.addListener(() => {
    const errMsg = chrome.runtime.lastError?.message || "";
    if (nativePort !== port) return;
    nativePort = null;
    failNativeQueue(nativeErrorFromMessage(errMsg));
  });
  return port;
}

function pumpNativeQueue() {
  if (nativeInFlight || nativeQueue.length === 0) return;
  const next = nativeQueue.shift();
  const portOrErr = ensureNativePort();
  if (!portOrErr || portOrErr.error) {
    clearTimeout(next.timer);
    next.resolve(portOrErr?.error || nativeErrorFromMessage("offline"));
    failNativeQueue(portOrErr?.error || nativeErrorFromMessage("offline"));
    return;
  }
  nativeInFlight = next;
  armNativeAnswerTimer(next);
  try {
    portOrErr.postMessage(next.command);
  } catch (err) {
    nativeInFlight = null;
    clearTimeout(next.timer);
    const payload = nativeErrorFromMessage(err && err.message ? err.message : err);
    next.resolve(payload);
    try {
      portOrErr.disconnect();
    } catch {
      // Ignore disconnect error
    }
    if (nativePort === portOrErr) nativePort = null;
    pumpNativeQueue();
  }
}

/** How long a request may wait for its turn behind others before giving up. */
const NATIVE_QUEUE_WAIT_MS = 30_000;

function nativeTimeoutAnswer() {
  return {
    ok: false,
    offline: true,
    connection_error: "unreachable",
    error: "LocalVault ne répond pas à temps.",
  };
}

/** The answer timer starts when the request is sent, never while it waits in the queue. */
function armNativeAnswerTimer(entry) {
  clearTimeout(entry.timer);
  entry.timer = setTimeout(() => {
    if (nativeInFlight !== entry) return;
    nativeInFlight = null;
    if (nativePort) {
      try {
        nativePort.disconnect();
      } catch {
        // Ignore disconnect error
      }
      nativePort = null;
    }
    entry.resolve(nativeTimeoutAnswer());
    pumpNativeQueue();
  }, entry.timeoutMs);
}

// The drawer selection belongs to this browser profile, not to the popup session.
// Both field suggestions and toolbar requests go through this boundary.
const SCOPE_KEY = "lv_suggestion_scope";
const scopedCommands = new Set([
  "matches", "list_items", "search", "autofill_profiles", "autofill_fill", "reveal", "totp",
  "passkey_list", "passkey_sign", "passkey_register", "passkey_vaults", "recovery_vaults",
]);
let scopeGeneration = 0;
chrome.storage.onChanged?.addListener((changes, area) => {
  if (area !== "local" || (!changes[SCOPE_KEY] &&
      JSON.stringify(changes.lv_prefs?.oldValue?.enabledVaultIds) ===
      JSON.stringify(changes.lv_prefs?.newValue?.enabledVaultIds))) return;
  scopeGeneration++;
  loginFlows.clear();
  chrome.storage.session?.remove("lv_popup_snapshot").catch(() => {});
  clearAllTabBadges();
  resolveTargetTab().then((tab) => {
    if (tab?.id && tab.url) return updateBadgeForTab(tab.id, tab.url);
  }).catch(() => {});
});

// An identity belongs to one account, even if a vault is shared. Resolve the
// scope again on click so a change of account cannot redirect the reveal.
async function usualPasswordScope(selection, enabledIds) {
  const catalog = await queueNative({cmd: "vaults", vault_ids: enabledIds});
  if (catalog?.locked || catalog?.unlocked === false) return {locked:true};
  if (!catalog?.ok || !Array.isArray(catalog.accounts) || !Array.isArray(catalog.vaults)) return null;
  const open = catalog.accounts.filter(account => account.unlocked && typeof account.id === "string" && account.id);
  let accountId = selection?.accountId;
  if (!accountId && open.length === 1) accountId = open[0].id;
  if (!accountId && open.length > 1) {
    const status = await queueNative({cmd: "status"});
    if (status?.locked || status?.unlocked === false) return {locked:true};
    if (!status?.unlocked || status.browser_autofill_only) return null;
    accountId = status.active_account_id;
  }
  if (!open.some(account => account.id === accountId)) return null;
  const vaultIds = catalog.vaults.filter(vault => vault.account_id === accountId && !vault.autofill_only &&
    vault.id && (!enabledIds.length || enabledIds.includes(vault.id))).map(vault => vault.id);
  return vaultIds.length ? {accountId, vaultIds} : null;
}

async function sendNative(command, backgroundMatch = false, usualPassword = false, signup = false) {
  const recoverySave = command.cmd === "save" && Array.isArray(command.recovery_codes) && command.account_id;
  if (!scopedCommands.has(command.cmd) && !recoverySave) return queueNative(command);
  const generation = scopeGeneration;
  const lock = lockGeneration;
  const empty = { ok: false, matches: [], items: [], identities: [], cards: [], error: "Coffre indisponible." };
  try {
    const stored = await chrome.storage.local.get([SCOPE_KEY, "lv_prefs"]);
    const selection = stored[SCOPE_KEY];
    const enabled = stored.lv_prefs?.enabledVaultIds || [];
    if (!Array.isArray(enabled)) return empty;
    let ids = enabled;
    if (selection != null) {
      const { accountId, vaultId } = selection;
      if (typeof accountId !== "string" || !accountId) return empty;
      if (typeof vaultId !== "string" ||
          !/^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i.test(vaultId) ||
          (enabled.length && !enabled.includes(vaultId))) return empty;
      ids = [vaultId];
    }
    const passkey = command.cmd.startsWith("passkey_");
    if (passkey && selection && command.account_id && command.account_id !== selection.accountId) return empty;
    if (command.cmd === "passkey_register" && ids.length && !ids.includes(command.vault_id)) return empty;
    const stale = () => generation !== scopeGeneration || ((passkey || command.cmd === "matches" || command.cmd === "recovery_vaults" || recoverySave || usualPassword) && lock !== lockGeneration);
    if (stale()) return empty;
    let accountId = selection?.accountId;
    if (recoverySave) {
      if ((accountId && accountId !== command.account_id) || !command.vault_id ||
          (ids.length && !ids.includes(command.vault_id))) return empty;
      accountId = command.account_id;
      ids = [command.vault_id];
    }
    if (usualPassword) {
      const scope = await usualPasswordScope(selection, ids);
      if (!scope || stale()) return empty;
      if (scope.locked) return {ok:false, locked:true};
      accountId = scope.accountId;
      ids = scope.vaultIds;
      if (command.cmd === "reveal") {
        if (command.account_id !== accountId || !ids.includes(command.vault_id)) return empty;
        ids = [command.vault_id];
      }
    }
    const scopedVaults = command.cmd === "passkey_vaults" || command.cmd === "recovery_vaults";
    const cmd = scopedVaults ? "vaults" : command.cmd;
    const scoped = { ...command, cmd, vault_ids: ids, scope_account_id: accountId };
    // Share one domain lookup across the toolbar badge, banner and field.
    // Each caller gets its own reply; only email prompts and save checks need the address.
    if (cmd === "matches") scoped.include_login_email = true;
    let answer = await queueNative(scoped, backgroundMatch);
    if (stale()) return empty;
    // A disconnected desktop port is replaced by the queue. Retry only a
    // foreground metadata lookup, never an unlock, reveal, mutation or refusal.
    if (cmd === "matches" && !backgroundMatch && answer?.offline &&
        answer.connection_error === "unreachable" && !answer.hostMissing) {
      await new Promise(resolve => setTimeout(resolve, 150));
      if (stale()) return empty;
      answer = await queueNative(scoped, false);
      if (stale()) return empty;
    }
    // Older desktop versions included security answers in autofill-only previews.
    if (cmd === "reveal" && answer?.autofill_only && Array.isArray(answer.custom_fields)) {
      answer.custom_fields = answer.custom_fields.filter(field =>
        !["security", "password", "concealed", "recovery_codes"].includes(String(field.kind).toLowerCase()));
    }
    if (usualPassword && command.cmd === "reveal" &&
        (answer?.account_id !== accountId || answer.vault_id !== command.vault_id ||
         answer.item_id !== command.item_id || answer.kind !== "identity")) return empty;
    if (usualPassword && Array.isArray(answer?.identities)) {
      answer.usual_account_id = accountId;
    }
    // Keep contact-only identities from other accounts available. Only the active
    // account can offer a combined signup, and reveal checks that scope again.
    if (signup && Array.isArray(answer?.identities) && answer.identities.some(row => row.has_usual_password)) {
      const scope = await usualPasswordScope(selection, ids);
      if (stale() || lock !== lockGeneration) return empty;
      for (const row of answer.identities) {
        if (row.has_usual_password === true && scope?.vaultIds?.includes(row.vault_id) &&
            (!row.account_id || row.account_id === scope.accountId)) row.signupAccountId = scope.accountId;
      }
    }
    if (command.cmd === "matches" && Array.isArray(answer?.matches)) {
      if (!command.include_login_email) {
        for (const row of answer.matches) delete row.login_email;
      }
      const project = LocalVaultDetect.localProject(command.url);
      if (project) answer.matches = answer.matches.filter(item => LocalVaultDetect.matchesProject(item, project));
    }
    if (ids.length && answer) {
      if (scopedVaults && Array.isArray(answer.vaults)) {
        answer.vaults = answer.vaults.filter(vault => ids.includes(vault.id) &&
          (!selection || vault.account_id === selection.accountId));
      }
      for (const key of ["matches", "items", "identities", "cards", "passkeys"]) {
        if (Array.isArray(answer[key])) {
          answer[key] = answer[key].filter((item) => ids.includes(item?.vault_id) &&
            (!accountId || !item.account_id || item.account_id === accountId));
        }
      }
      if (answer.vault_id && !ids.includes(answer.vault_id)) return empty;
      if (selection && Array.isArray(answer.locked_accounts)) answer.locked_accounts = [];
    }
    return answer;
  } catch {
    return empty;
  }
}

// Touch ID waits for a human. Keep its native port alive until macOS answers
// or the host actually disconnects. Routine requests retain their own deadlines
// and must not queue behind a fingerprint prompt.
function requestTouch(command) {
  return new Promise((resolve) => {
    let port;
    try {
      port = chrome.runtime.connectNative(HOST);
      port.onDisconnect.addListener(() => {
        resolve(nativeErrorFromMessage(chrome.runtime.lastError?.message));
      });
      port.onMessage.addListener((reply) => {
        if (reply?.id !== command.id) resolve(nativeErrorFromMessage("unexpected reply"));
        else resolve(reply);
        port.disconnect();
      });
      port.postMessage(command);
    } catch (error) {
      resolve(nativeErrorFromMessage(error?.message));
      port?.disconnect();
    }
  });
}

function queueNative(command, backgroundMatch = false) {
  // Only live, identical lookups may join across a pending read-only status.
  // Never cross writes or locks, cache replies or share per-tab ranking mutations.
  let matchKey;
  let index = nativeQueue.length;
  if (command.cmd === "matches") {
    const fields = Object.keys(command).filter(key => key !== "id" && command[key] !== undefined).sort();
    matchKey = JSON.stringify([scopeGeneration, lockGeneration, fields.map(key => [key, command[key]])]);
    let first = index;
    while (first && nativeQueue[first - 1].command.cmd === "matches") first--;
    if (!backgroundMatch) {
      while (index > first && nativeQueue[index - 1].backgroundMatch) index--;
    }
    const waiting = nativeQueue.find((entry, pos) => pos >= first && entry.matchKey === matchKey);
    const canJoin = nativeInFlight?.matchKey === matchKey && nativeQueue.slice(0, first).every(({ command }) =>
      command.cmd === "status" && !command.account_id && !command.scope_account_id);
    const shared = waiting || (canJoin ? nativeInFlight : null);
    if (shared) {
      if (waiting?.backgroundMatch && !backgroundMatch) {
        waiting.backgroundMatch = false;
        nativeQueue.splice(nativeQueue.indexOf(waiting), 1);
        nativeQueue.splice(index, 0, waiting);
      }
      return new Promise(resolve => shared.followers.push(answer => resolve(structuredClone(answer))));
    }
  }
  // Many tabs can ask for the same status on startup. Only join requests which
  // have not yet been sent, so a later check never reuses a stale lock state.
  if (command.cmd === "status" && !command.account_id && !command.scope_account_id) {
    for (let index = nativeQueue.length - 1; index >= 0; index--) {
      const waiting = nativeQueue[index];
      if (waiting.command.cmd === "matches") continue;
      if (waiting.command.cmd === "status" && !waiting.command.account_id && !waiting.command.scope_account_id) {
        return new Promise(resolve => waiting.followers.push(resolve));
      }
      break;
    }
  }
  const id = nextNativeReqId++;
  const payload = { ...command, id };
  if (command.cmd === "unlock_touch_id") return requestTouch(payload);
  return new Promise((resolve) => {
    const entry = {
      id,
      command: payload,
      matchKey,
      backgroundMatch: Boolean(matchKey && backgroundMatch),
      followers: [],
      resolve(answer) {
        resolve(answer);
        for (const notify of entry.followers) notify(answer);
      },
      timeoutMs: 7_000,
      timer: null,
    };
    entry.timer = setTimeout(() => {
      const idx = nativeQueue.indexOf(entry);
      if (idx < 0) return;
      nativeQueue.splice(idx, 1);
      entry.resolve(nativeTimeoutAnswer());
    }, NATIVE_QUEUE_WAIT_MS);
    // A user waiting for a card should not wait for badge searches in other tabs.
    // Keep the relative order of writes, locks and all other privileged requests.
    if (["status", "autofill_profiles", "reveal", "autofill_fill", "totp"].includes(command.cmd)) {
      while (index && nativeQueue[index - 1].command.cmd === "matches") index--;
    }
    nativeQueue.splice(index, 0, entry);
    pumpNativeQueue();
  });
}

// Shown on the toolbar icon and on any right click in a page, grouped under « LocalVault » as 1Password does.
const MENU_CONTEXTS = ["action", "all"];

function setupContextMenus() {
  if (!chrome.contextMenus) return;
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: "lv-settings",
      title: "Paramètres",
      contexts: MENU_CONTEXTS,
    });
    chrome.contextMenus.create({
      id: "lv-lock",
      title: "Verrouiller LocalVault",
      contexts: MENU_CONTEXTS,
    });
    chrome.contextMenus.create({
      id: "lv-save-parent",
      title: "Enregistrer",
      contexts: MENU_CONTEXTS,
    });
    chrome.contextMenus.create({
      id: "lv-save-login",
      parentId: "lv-save-parent",
      title: "Identifiant pour ce site…",
      contexts: MENU_CONTEXTS,
    });
    chrome.contextMenus.create({
      id: "lv-save-identity",
      parentId: "lv-save-parent",
      title: "Nouvelle identité…",
      contexts: MENU_CONTEXTS,
    });
    chrome.contextMenus.create({
      id: "lv-save-card",
      parentId: "lv-save-parent",
      title: "Nouvelle carte bancaire…",
      contexts: MENU_CONTEXTS,
    });
    chrome.contextMenus.create({
      id: "lv-help",
      title: "Aide",
      contexts: MENU_CONTEXTS,
    });
    chrome.contextMenus.create({
      id: "lv-hide-separator",
      type: "separator",
      contexts: ["all"],
      documentUrlPatterns: ["http://*/*", "https://*/*"],
    });
    chrome.contextMenus.create({
      id: "lv-hide-site",
      title: "Masquer sur cette page",
      contexts: ["all"],
      documentUrlPatterns: ["http://*/*", "https://*/*"],
    });
  });
}

let lastNormalWindowId = null;
let lastNormalTabId = null;

function isExtensionPopupTab(tab) {
  if (!tab || typeof tab.url !== "string") return false;
  return tab.url.startsWith(chrome.runtime.getURL("popup.html"));
}

async function resolveTargetTab(explicitTabId = null) {
  const wantedId = Number(explicitTabId);
  if (Number.isInteger(wantedId) && wantedId > 0) {
    try {
      const tab = await chrome.tabs.get(wantedId);
      if (tab && !isExtensionPopupTab(tab)) return tab;
    } catch {
      // Tab closed or invalid
    }
  }
  if (lastNormalTabId) {
    try {
      const tab = await chrome.tabs.get(lastNormalTabId);
      if (tab && tab.active && !isExtensionPopupTab(tab)) return tab;
    } catch {
      lastNormalTabId = null;
    }
  }
  if (lastNormalWindowId) {
    try {
      const [tab] = await chrome.tabs.query({ active: true, windowId: lastNormalWindowId });
      if (tab && !isExtensionPopupTab(tab)) return tab;
    } catch {
      lastNormalWindowId = null;
    }
  }
  const [focusedTab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
  if (focusedTab && !isExtensionPopupTab(focusedTab)) return focusedTab;
  const normalTabs = await chrome.tabs.query({ active: true, windowType: "normal" });
  return normalTabs.find((tab) => tab && !isExtensionPopupTab(tab)) || null;
}

// A toolbar popup can disappear while macOS owns focus. Its replacement
// can join the same attempt, but cannot replay the native request.
let touchAttempt = null;
let lockGeneration = 0;
let resumePasswordUntil = 0;

async function reopenPopupIfClosed(failed) {
  const popups = await chrome.runtime.getContexts({ contextTypes: ["POPUP"] });
  if (popups.length) return;
  if (failed) resumePasswordUntil = Date.now() + 15_000;
  await openActionPopup();
}

/**
 * Opens the extension popup hanging from its toolbar icon, in the window of the given tab.
 * @param {chrome.tabs.Tab | null} sourceTab
 */
async function openActionPopup(sourceTab = null) {
  const targetTab =
    sourceTab && !isExtensionPopupTab(sourceTab) ? sourceTab : await resolveTargetTab();
  if (targetTab?.id) lastNormalTabId = targetTab.id;
  if (targetTab?.windowId) lastNormalWindowId = targetTab.windowId;
  const windowId = targetTab?.windowId || lastNormalWindowId;
  if (windowId) {
    await chrome.windows.update(windowId, { focused: true }).catch(() => {});
    await chrome.action.openPopup({ windowId });
    return;
  }
  await chrome.action.openPopup();
}

chrome.windows?.onRemoved?.addListener((windowId) => {
  if (windowId === lastNormalWindowId) lastNormalWindowId = null;
});

chrome.runtime.onInstalled.addListener(() => {
  setupContextMenus();
  ensureLockSyncAlarm();
  syncBrowserDefaultManager().catch(() => {});
  syncLockIconWithDesktop().catch(() => {});
});
chrome.runtime.onStartup.addListener(() => {
  setupContextMenus();
  ensureLockSyncAlarm();
  syncBrowserDefaultManager().catch(() => {});
  syncLockIconWithDesktop()
    .then((res) => {
      if (res && res.unlocked) {
        return resolveTargetTab().then((tab) => {
          if (tab?.id && tab?.url) updateBadgeForTab(tab.id, tab.url).catch(() => {});
        });
      }
      return undefined;
    })
    .catch(() => {});
});

chrome.alarms?.onAlarm?.addListener((alarm) => {
  if (alarm?.name === LOCK_SYNC_ALARM) {
    syncLockIconWithDesktop().catch(() => {});
  }
});

chrome.windows?.onFocusChanged?.addListener((windowId) => {
  if (windowId && windowId !== chrome.windows.WINDOW_ID_NONE) {
    syncLockIconWithDesktop().catch(() => {});
  }
});

chrome.contextMenus?.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId === "lv-settings") {
    chrome.runtime.openOptionsPage();
    return;
  }
  if (info.menuItemId === "lv-hide-site") {
    const pageUrl = tab?.url || info.pageUrl || "";
    await hideOnSite(pageUrl);
    if (tab?.id && pageUrl) updateBadgeForTab(tab.id, pageUrl).catch(() => {});
    return;
  }
  if (info.menuItemId === "lv-lock") {
    await setBrowserLocked(false);
    await sendNative({ id: Date.now(), cmd: "lock" });
    setActionLockIcon("locked");
    return;
  }
  if (
    info.menuItemId === "lv-save-login" ||
    info.menuItemId === "lv-save-identity" ||
    info.menuItemId === "lv-save-card"
  ) {
    const kind =
      info.menuItemId === "lv-save-card"
        ? "card"
        : info.menuItemId === "lv-save-identity"
          ? "identity"
          : "login";
    await chrome.storage.session.set({ openCreateKind: kind });
    await openActionPopup(tab || null).catch(() => {
      chrome.tabs.create({ url: chrome.runtime.getURL(`popup.html?create=${kind}`) });
    });
    return;
  }
  if (info.menuItemId === "lv-help") {
    chrome.tabs.create({ url: chrome.runtime.getURL("options.html#about") });
  }
});

function clearAllTabBadges() {
  chrome.tabs.query({}, (tabs) => {
    for (const tab of tabs || []) {
      if (tab.id) chrome.action.setBadgeText({ tabId: tab.id, text: "" }).catch(() => {});
    }
  });
}

const cachedFaviconHosts = new Set();

async function cacheTabFaviconLocally(tabId, url) {
  if (!tabId || !url || !/^https?:\/\//i.test(url)) return;
  let host = "";
  try {
    host = new URL(url).hostname.toLowerCase().replace(/^www\./, "");
  } catch {
    return;
  }
  if (!host || cachedFaviconHosts.has(host)) return;
  try {
    const tab = await chrome.tabs.get(tabId).catch(() => null);
    // Only cache when the page actually provided a favicon (skip Chrome's generic grey globe)
    if (!tab || !tab.favIconUrl || tab.favIconUrl.startsWith("chrome://")) return;
    // Chrome serves page icons from its own cache (the "favicon" permission); Firefox has no such cache but
    // hands the icon itself (usually a data: URL) in tab.favIconUrl.
    let faviconSource = tab.favIconUrl;
    if (chrome.runtime.getManifest().permissions?.includes("favicon")) {
      const localFaviconUrl = new URL(chrome.runtime.getURL("/_favicon/"));
      localFaviconUrl.searchParams.set("pageUrl", url);
      localFaviconUrl.searchParams.set("size", "64");
      faviconSource = localFaviconUrl.toString();
    } else if (!/^(data:image\/|https:)/.test(faviconSource)) {
      return;
    }
    const res = await fetch(faviconSource);
    if (!res.ok) return;
    const blob = await res.blob();
    if (!blob || blob.size === 0 || blob.size > 64 * 1024) return;
    const mime = blob.type && blob.type.startsWith("image/") ? blob.type : "image/png";
    if (mime.includes("svg")) return;
    const buf = new Uint8Array(await blob.arrayBuffer());
    let binary = "";
    for (let i = 0; i < buf.length; i += 1) {
      binary += String.fromCharCode(buf[i]);
    }
    const dataUrl = `data:${mime};base64,${btoa(binary)}`;
    const cachedRes = await sendNative({
      id: Date.now(),
      cmd: "cache_favicon",
      url,
      host,
      data_url: dataUrl,
    });
    if (cachedRes && cachedRes.ok !== false && cachedRes.cached) {
      if (cachedFaviconHosts.size >= 400) cachedFaviconHosts.clear();
      cachedFaviconHosts.add(host);
    }
  } catch {
    // Best-effort offline favicon caching
  }
}

// Return matching summaries only. Passwords and codes stay with the native
// domain-checked fill, including when a legacy host returns extra fields.
async function searchQuickLogins(query, current) {
  const terms = String(query || "").trim().toLowerCase().split(/\s+/);
  if (!terms[0]) return {ok: true, items: []};
  const catalog = await sendNative({cmd: "list_items", id: Date.now()});
  if (!current() || !Array.isArray(catalog?.items) || catalog.ok === false ||
      catalog.locked || catalog.offline) return {ok: false};
  const items = [];
  for (const row of catalog.items) {
    if (!LocalVaultDetect.isLoginSuggestion(row) || !row.username?.trim() || row.autofill_only ||
        row.archived || row.deleted || !row.id) continue;
    const hosts = [];
    for (const url of row.urls || []) {
      try {
        const site = new URL(url.includes("://") ? url : "https://" + url);
        if (/^https?:$/.test(site.protocol)) hosts.push(site.host);
      } catch { /* Ignore malformed imported URLs. */ }
    }
    const text = [row.title, row.username, ...hosts].join(" ").toLowerCase();
    if (terms.every(term => text.includes(term))) {
      items.push({id: row.id, username: row.username.trim(), title: row.title, host: hosts[0] || ""});
    }
  }
  return {ok: true, items};
}

// Only send addresses to the field menu. Item titles, URLs, cards and secrets
// must stay out of this cross-site picker, including when a legacy host replies.
async function savedEmailAddresses(current) {
  const [profiles, catalog] = await Promise.all([
    sendNative({cmd: "autofill_profiles", id: Date.now()}),
    sendNative({cmd: "list_items", id: Date.now() + 1}),
  ]);
  if (!current() || !Array.isArray(profiles?.identities) || !Array.isArray(catalog?.items) ||
      [profiles, catalog].some(reply => reply.ok === false || reply.locked || reply.offline)) {
    return {ok: false};
  }
  const unique = new Map();
  function add(row, value) {
    if (row.archived || row.deleted || row.autofill_only || typeof value !== "string") return;
    const address = value.trim();
    const key = address.toLowerCase();
    if (address.length <= 254 && /^[^\s@<>·]+@[^\s@<>·]+\.[^\s@<>·]+$/u.test(address) && !unique.has(key)) {
      unique.set(key, address);
    }
  }
  for (const profile of profiles.identities) {
    if (profile.kind !== "identity") continue;
    // Desktop renders the contact as either "Name · address" or "address".
    add(profile, profile.subtitle?.split(" · ").at(-1));
  }
  for (const item of catalog.items) {
    if (item.kind === "identity" || LocalVaultDetect.isLoginSuggestion(item)) add(item, item.username);
  }
  return {ok: true, addresses: [...unique.values()]};
}

async function projectAllowsLogin(tabUrl, itemId, current) {
  if (!itemId || !current()) return false;
  const site = await sendNative({cmd: "matches", url: tabUrl, id: Date.now()});
  return current() && site?.ok !== false && !site?.locked &&
    site?.matches?.some(item => item.id === itemId && LocalVaultDetect.isLoginSuggestion(item));
}

// Keep the comparison aligned with the desktop's effective_login_password for
// imported logins. A populated primary password always supersedes older fields.
function savedLoginPassword(item) {
  if (item.password) return item.password;
  const fields = Array.isArray(item.custom_fields) ? item.custom_fields.filter(field =>
    field?.kind === "password" && typeof field.value === "string" && field.value &&
    !/cl[ée] api|api key|jeton|token/i.test(field.name)) : [];
  const web = fields.find(field => /^formulaire web$/i.test(field.section));
  const named = fields.find(field => /^pass$|password|mot de passe/i.test(field.name) &&
    !/cvv|cvc|pin|secours|recovery|backup|wi-fi|wifi/i.test(field.name));
  return web?.value || named?.value || "";
}

// Only return a comparison outcome to the tab, never other saved secrets.
// A failed read is not evidence that the submitted password has changed.
async function compareSavedLogin(matches, username, password, current) {
  let complete = true;
  let reads = 0;
  for (const match of matches) {
    if (!current()) return {complete:false};
    if (match.autofill_only || match.has_password === false) continue;
    const savedUsername = String(match.username || "").trim().toLowerCase();
    if (username && username !== savedUsername && username !== match.login_email?.trim().toLowerCase()) continue;
    // Bound the number of reads even on sites with many matching logins.
    if (++reads > 12) return {complete:false};
    const item = await sendNative({cmd:"reveal", item_id:match.id});
    if (!current() || item?.locked || item?.browser_locked) return {complete:false};
    if (!item || item.ok === false || item.kind !== "login" || item.autofill_only ||
        item.item_id !== match.id || item.vault_id !== match.vault_id ||
        (match.account_id && item.account_id !== match.account_id) ||
        String(item.username || "").trim().toLowerCase() !== savedUsername) {
      complete = false;
      continue;
    }
    const savedPassword = savedLoginPassword(item);
    if (savedPassword === password) return {complete:true, matchedId:match.id};
    if (!savedPassword && match.has_password) complete = false;
  }
  return {complete};
}

// The initial access decision must still apply after every asynchronous step.
function watchMatchAccess() {
  const lock = lockGeneration;
  const scope = scopeGeneration;
  return () => lock === lockGeneration && scope === scopeGeneration;
}

async function updateBadgeForTab(tabId, url) {
  const current = watchMatchAccess();
  const browserLocked = await evaluateBrowserAutoLock();
  if (!current()) return;
  if (browserLocked) {
    setActionLockIcon("browser_locked");
    return;
  }
  if (!tabId || !url || !/^https?:\/\//i.test(url)) {
    chrome.action.setBadgeText({ tabId, text: "" }).catch(() => {});
    syncLockIconWithDesktop().catch(() => {});
    return;
  }
  const prefs = await getPrefs();
  if (!current()) return;
  if (!prefs.desktopIntegration) {
    setActionLockIcon("offline");
    return;
  }
  if (prefs.showBadgeCount === false) {
    chrome.action.setBadgeText({ tabId, text: "" }).catch(() => {});
    syncLockIconWithDesktop().catch(() => {});
    return;
  }
  const host = new URL(url).hostname.replace(/^www\./, "").toLowerCase();
  if (prefs.excludedDomains.includes(host)) {
    chrome.action.setBadgeText({ tabId, text: "" }).catch(() => {});
    return;
  }
  const response = await sendNative({
    id: Date.now(),
    cmd: "matches",
    url,
    vault_ids: prefs.enabledVaultIds,
  }, true);
  if (!current()) return;
  if (!response || response.offline || response.hostMissing) {
    setActionLockIcon("offline");
    return;
  }
  if (response.locked || (response.ok === false && /verrouill/i.test(String(response.error || "")))) {
    setActionLockIcon("locked");
    return;
  }
  if (response.ok !== false) {
    setActionLockIcon("unlocked");
    cacheTabFaviconLocally(tabId, url).catch(() => {});
  }
  if (response && response.browser_show_badge === false) {
    clearAllTabBadges();
    return;
  }
  if (
    !response ||
    response.ok === false ||
    !Array.isArray(response.matches) ||
    !response.matches.length
  ) {
    chrome.action.setBadgeText({ tabId, text: "" }).catch(() => {});
    return;
  }
  const count = response.matches.filter(LocalVaultDetect.isLoginSuggestion).length;
  if (!count) {
    chrome.action.setBadgeText({ tabId, text: "" }).catch(() => {});
    return;
  }
  chrome.action.setBadgeBackgroundColor({ tabId, color: ACCENT_BLUE }).catch(() => {});
  chrome.action.setBadgeTextColor?.({ tabId, color: "#ffffff" }).catch?.(() => {});
  chrome.action.setBadgeText({ tabId, text: count > 9 ? "9+" : String(count) }).catch(() => {});
}

chrome.tabs.onActivated.addListener(async ({ tabId, windowId }) => {
  try {
    const tab = await chrome.tabs.get(tabId);
    if (tab && !isExtensionPopupTab(tab)) {
      lastNormalTabId = tabId;
      if (windowId) lastNormalWindowId = windowId;
    }
    await updateBadgeForTab(tabId, tab.url);
  } catch {
    /* Tab closed */
  }
});

chrome.tabs.onUpdated.addListener((tabId, changeInfo, tab) => {
  if (tab.active && changeInfo.status === "complete" && tab.url && !isExtensionPopupTab(tab)) {
    updateBadgeForTab(tabId, tab.url).catch(() => {});
  }
});

chrome.windows?.onFocusChanged?.addListener((windowId) => {
  if (windowId === chrome.windows.WINDOW_ID_NONE) return;
  chrome.windows.get(windowId, (win) => {
    if (chrome.runtime.lastError || !win || win.type !== "normal") return;
    lastNormalWindowId = windowId;
    chrome.tabs.query({ active: true, windowId }, ([tab]) => {
      if (tab?.id && !isExtensionPopupTab(tab)) {
        lastNormalTabId = tab.id;
        if (tab.url) updateBadgeForTab(tab.id, tab.url).catch(() => {});
      }
    });
  });
});

chrome.commands.onCommand.addListener(async (command) => {
  if (command !== "autofill-current") return;
  const tab = await resolveTargetTab();
  if (!tab || !tab.id) return;
  if (await evaluateBrowserAutoLock()) {
    setActionLockIcon("browser_locked");
    await openActionPopup(tab).catch(() => {});
    return;
  }
  chrome.tabs.sendMessage(tab.id, { cmd: "shortcut-autofill" }).catch(() => {});
});

let pendingQueue = Promise.resolve();
function queuePending(operation) {
  const request = pendingQueue.then(operation);
  pendingQueue = request.catch(() => {});
  return request;
}

// A submission survives a document replacement and a worker restart, never a tab close or lock.
// Session storage is extension-only. Never relax the origin check to a whole registrable domain.
async function pendingByTab() {
  const {pendingSave} = await chrome.storage.session.get("pendingSave");
  if (pendingSave?.tabId) return {[pendingSave.tabId]:pendingSave};
  return pendingSave || {};
}

async function storePending(entries) {
  if (Object.keys(entries).length) await chrome.storage.session.set({pendingSave:entries});
  else await chrome.storage.session.remove("pendingSave");
}

async function forgetPending(tabId, pendingId) {
  const entries = await pendingByTab();
  if (!entries[tabId] || (pendingId && entries[tabId].pendingId !== pendingId)) return;
  delete entries[tabId];
  tabDraftUsernames.delete(tabId);
  await storePending(entries);
}

function googlePasswordContinuation(source, destination) {
  return source === "https://accounts.google.com" &&
    ((destination.origin === "https://myaccount.google.com" &&
      /^\/(?:u\/\d+\/)?(?:security-checkup|security)(?:\/|$)/.test(destination.pathname)) ||
     (destination.origin === "https://mail.google.com" && destination.pathname.startsWith("/mail/")));
}

async function pendingForTab(message, sender, resolveInWorker = false) {
  const popup = !sender.tab && sender.url === chrome.runtime.getURL("popup.html");
  if (popup && message.cmd === "clear-pending-save" && message.pendingId) {
    await forgetPending(message.tabId, message.pendingId);
    return {ok:true};
  }
  const tabId = sender.tab?.id;
  if (!tabId || sender.frameId !== 0 || !sender.origin || sender.origin === "null") return {pending:null};
  const page = new URL(sender.url);
  if (!/^https?:$/.test(page.protocol) || page.origin !== sender.origin) return {pending:null};
  if (await evaluateBrowserAutoLock()) return {locked:true, pending:null};
  const entries = await pendingByTab();
  const pending = entries[tabId];
  if (message.cmd === "save-candidate") {
    const url = new URL(message.url || page.href);
    if (url.origin !== page.origin || !message.password) return {ok:false};
    const host = baseHost(url.href);
    const draft = tabDraftUsernames.get(tabId);
    const username = String(message.username || "").trim() ||
      (draft?.expiresAt > Date.now() && draft.host === host ? draft.username : "");
    const now = Date.now();
    const candidate = {
      tabId, host, url:url.origin, username, title:String(message.title || "").trim(),
      password:String(message.password), submitted:!!message.submitted,
      pendingId:message.pendingId || crypto.randomUUID(),
      vaultId:message.vaultId || "", vaultAccountId:message.vaultAccountId, createdAt:now,
      // Only a confirmed submission in the Google account flow waits for an explicit decision.
      expiresAt:message.submitted && !message.inferred && url.origin === "https://accounts.google.com"
        ? null : now + PENDING_SAVE_TTL_MS,
    };
    entries[tabId] = candidate;
    await storePending(entries);
    return {ok:true, candidate};
  }
  if (!pending || pending.tabId !== tabId || (message.pendingId && message.pendingId !== pending.pendingId)) {
    return {pending:null};
  }
  if (pending.expiresAt !== null && !(pending.expiresAt > Date.now())) {
    await forgetPending(tabId, pending.pendingId);
    return {pending:null};
  }
  const origin = new URL(pending.url).origin;
  const redirected = origin !== page.origin;
  if (redirected && (!pending.submitted || !googlePasswordContinuation(origin, page))) return {pending:null};
  if (message.cmd === "clear-pending-save") {
    if (message.pendingId || !pending.pendingId) await forgetPending(tabId, message.pendingId);
    return {ok:true};
  }
  if (page.origin !== new URL(sender.tab.url).origin) return {pending:null};
  if (message.cmd === "choose-save-vault") {
    if (pending.pendingId !== message.pendingId) return {ok:false};
    pending.vaultId = message.vaultId;
    pending.vaultAccountId = message.vaultAccountId;
    await storePending(entries);
    return {ok:true};
  }
  if (redirected && !resolveInWorker) {
    if (!message.forPrompt) return {pending:null};
    const {pendingId, title, submitted, username, vaultId, vaultAccountId, expiresAt} = pending;
    return {pending:{pendingId, title, submitted, username, vaultId, vaultAccountId, expiresAt, url:origin, redirected:true}};
  }
  return {pending};
}

// Card values never travel in a tab-wide message. Discover the visible fields first,
// then address the exact document that reported each one, even across navigations.
const paymentProbes = new Map();
const paymentProviders = new Set([
  "https://js.stripe.com", "https://checkout.stripe.com", "https://hooks.stripe.com",
  "https://assets.braintreegateway.com", "https://checkoutshopper-live.adyen.com",
  "https://checkoutshopper-test.adyen.com",
]);

function paymentOrigin(url) {
  try {
    const parsed = new URL(url);
    return parsed.protocol === "https:" ? parsed.origin : "";
  } catch { return ""; }
}

function registerPaymentFrame(message, sender) {
  const probe = paymentProbes.get(message.requestId);
  if (!probe || !sender.documentId || sender.tab?.id !== probe.tabId ||
      sender.tab.url !== probe.url || !Array.isArray(message.kinds)) return;
  const same = sender.origin === probe.origin;
  if (sender.frameId === 0 && same) probe.origins = new Set(message.origins);
  if (sender.frameId !== 0 && !probe.allowFrames) return;
  if (!same && !paymentProviders.has(sender.origin)) return;
  const kinds = message.kinds.filter(kind => LocalVaultDetect.isPaymentFieldKind(kind));
  const billing = same && !!message.billing;
  if (kinds.length || billing) probe.frames.set(sender.documentId, { kinds, billing, origin: sender.origin, embedded: sender.frameId !== 0 });
}

// The editors store editable labels in the language used at creation time.
const billingLabels = new Map();
for (const [key, labels] of Object.entries({
  "address": ["Street address","Adresse","Dirección","Indirizzo","Straße und Hausnummer","Endereço","address","address line 1","address1","street","rue","adresse de facturation","adresse postale","adresse 1"],
  "address line 2": ["Address line 2","Complément d’adresse","Complemento de dirección","Indirizzo aggiuntivo","Adresszusatz","Complemento de endereço","address2","adresse 2","complément","complément d'adresse"],
  "postal code": ["Postal code","Code postal","Código postal","Codice postale","Postleitzahl","zip","postcode","cp"],
  "city": ["City","Ville","Ciudad","Città","Stadt","Cidade","commune","town"],
  "state": ["State or province","Région ou province","Estado o provincia","Regione o provincia","Bundesland oder Provinz","Estado ou província","region","région","state","province"],
  "country": ["Country","Pays","País","Paese","Land"],
})) {
  for (const label of labels) billingLabels.set(normalizeBillingLabel(label), key);
}

function normalizeBillingLabel(value) {
  return String(value).normalize("NFD").replace(/[\u0300-\u036f]/g, "").trim().toLowerCase().replace(/^billing /, "");
}

function billingData(item) {
  const fields = [];
  for (const field of item.custom_fields || []) {
    if (field.kind !== "text" || !field.value?.trim() || /shipping|livraison|delivery|versand|liefer|env[ií]o|spedizione|entrega/i.test(field.section)) continue;
    const name = billingLabels.get(normalizeBillingLabel(field.name));
    if (name) fields.push({ name, value: field.value, kind: "text" });
  }
  const identity = LocalVaultDetect.parseIdentityRecord({ custom_fields: fields });
  const result = {};
  for (const key of ["street-address", "address-line2", "postal-code", "city", "state", "country"]) {
    if (identity[key]) result[key] = identity[key];
  }
  return result;
}

async function paymentBilling(item, card, active) {
  const data = billingData(item);
  const hasAddress = Object.keys(data).length > 0;
  if (card.holder) {
    const names = LocalVaultDetect.parseIdentityRecord({
      custom_fields: [{ name: "Full name", value: card.holder, kind: "text" }],
    });
    for (const key of ["full-name", "given-name", "family-name"]) {
      if (names[key]) data[key] = names[key];
    }
  }
  // Never combine a partial card address with another address from the holder's identity.
  if (hasAddress || !card.holder || !item.vault_id) return data;
  const normalize = value => String(value || "").normalize("NFC").trim().toLowerCase().replace(/\s+/g, " ");
  const holder = normalize(card.holder);
  const profiles = await sendNative({ cmd: "autofill_profiles" });
  const matches = (profiles?.identities || []).filter(candidate => candidate.vault_id === item.vault_id &&
    [candidate.title, candidate.subtitle?.split(" · ")[0]].some(label => normalize(label) === holder));
  if (matches.length !== 1 || !active()) return data;
  const identity = await sendNative({ cmd: "reveal", item_id: matches[0].id });
  if (identity?.kind !== "identity" || identity.ok === false || identity.vault_id !== item.vault_id ||
      normalize(LocalVaultDetect.parseIdentityRecord({ custom_fields: (identity.custom_fields || []).filter(f => f.kind === "text") })["full-name"]) !== holder) return data;
  return { ...billingData(identity), ...data };
}

function cardParts(card, kinds) {
  const result = {};
  if (kinds.includes("cc-number")) Object.assign(result, { digits: card.digits, formattedNumber: card.formattedNumber });
  if (kinds.includes("cc-name")) result.holder = card.holder;
  if (kinds.includes("cc-type")) result.brand = LocalVaultDetect.cardNetwork(card.brand);
  if (kinds.includes("cc-csc")) result.cvv = card.cvv;
  if (kinds.includes("cc-exp") || kinds.includes("cc-exp-month")) result.expMonth = card.expMonth;
  if (kinds.includes("cc-exp") || kinds.includes("cc-exp-year")) {
    result.expYear4 = card.expYear4;
    result.expYear2 = card.expYear2;
  }
  return result;
}

async function fillPayment(tab, itemId) {
  const generation = scopeGeneration;
  const lock = lockGeneration;
  const prefs = await getPrefs();
  const origin = paymentOrigin(tab.url);
  const fail = { ok: false, error: "Aucun champ compatible détecté sur cette page." };
  if (!origin || !prefs.desktopIntegration || prefs.excludedDomains.includes(new URL(tab.url).hostname.replace(/^www\./, ""))) return fail;
  const requestId = crypto.randomUUID();
  const frames = new Map();
  // The frame bindings expire five seconds after probing. Never release a late
  // response into a new form, or start a second lookup after a lock or timeout.
  const deadline = Date.now() + 4800;
  const active = () => generation === scopeGeneration && lock === lockGeneration && Date.now() < deadline;
  const probe = { tabId: tab.id, url: tab.url, origin, allowFrames: prefs.allowPaymentIframes, frames };
  paymentProbes.set(requestId, probe);
  try {
    chrome.tabs.sendMessage(tab.id, { cmd: "probe-payment", requestId }).catch(() => {});
    await new Promise(resolve => setTimeout(resolve, 180));
  } finally {
    paymentProbes.delete(requestId);
  }
  if (!probe.origins) return fail;
  const targets = [...frames.entries()].filter(([, frame]) => !frame.embedded || probe.origins.has(frame.origin));
  const cardFrames = targets.filter(([, frame]) => frame.kinds.some(kind => kind !== "cc-name" && kind !== "cc-type"));
  const kinds = targets.flatMap(([, frame]) => frame.kinds);
  // Two matching inputs in separate hosted frames can mean two unrelated checkout forms.
  if (!cardFrames.length || new Set(cardFrames.map(([, frame]) => frame.origin)).size > 1 ||
      new Set(kinds).size !== kinds.length ||
      (kinds.includes("cc-exp") && (kinds.includes("cc-exp-month") || kinds.includes("cc-exp-year")))) return fail;
  if (!active()) return fail;
  const item = await sendNative({ id: Date.now(), cmd: "reveal", item_id: itemId });
  if (!active()) return nativeTimeoutAnswer();
  if (item?.kind !== "card" || item.ok === false) return {
    ok: false, offline: !!(item?.offline || item?.hostMissing), locked: !!item?.locked,
    error: item?.error || "Carte indisponible.",
  };
  const card = LocalVaultDetect.parseCardRecord(item);
  // A protected custom field must not become a name or an identity lookup key.
  card.holder = LocalVaultDetect.parseCardRecord({
    custom_fields: (item.custom_fields || []).filter(field => field.kind === "text"),
  }).holder;
  const billing = targets.some(([, frame]) => frame.billing) ? await paymentBilling(item, card, active).catch(() => ({})) : {};
  if ((await chrome.tabs.get(tab.id)).url !== tab.url || await evaluateBrowserAutoLock() ||
      !active()) return fail;
  const responses = await Promise.all(targets.map(([documentId, frame]) =>
    chrome.tabs.sendMessage(tab.id, {
      cmd: "apply-card-frame", requestId, card: cardParts(card, frame.kinds),
      billing: frame.billing ? billing : {},
    }, { documentId }).catch(() => null)));
  return targets.every(([, frame], index) => !frame.kinds.length || responses[index]?.cardFilled)
    ? { ok: true } : fail;
}

chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (message.cmd === "payment-frame") {
    registerPaymentFrame(message, sender);
    sendResponse({ ok: true });
    return false;
  }
  if (message.cmd === "payment-menu" && sender.frameId > 0 && sender.tab?.id) {
    const origin = paymentOrigin(sender.tab.url);
    if (!origin || (sender.origin !== origin && !paymentProviders.has(sender.origin))) return false;
    chrome.tabs.sendMessage(sender.tab.id, { ...message, source: sender.documentId }, { frameId: 0 }).catch(() => {});
    return false;
  }
  if (message.cmd === "payment-menu-state" && sender.frameId === 0 && sender.tab?.id && message.source) {
    chrome.tabs.sendMessage(sender.tab.id, message, { documentId: message.source }).catch(() => {});
    return false;
  }
  if (message.cmd === "get-prefs") {
    getPrefs().then(sendResponse);
    return true;
  }

  if (message.cmd === "get-browser-override-status") {
    syncBrowserDefaultManager().then(sendResponse);
    return true;
  }

  if (message.cmd === "enable-default-password-manager") {
    getPrefs().then(async (current) => {
      const next = {
        ...current,
        defaultPasswordManager: true,
        defaultManagerBannerDismissed: false,
      };
      await chrome.storage.local.set({ lv_prefs: next });
      const res = await syncBrowserDefaultManager();
      sendResponse(res);
    });
    return true;
  }

  if (message.cmd === "dismiss-default-manager-banner") {
    getPrefs().then(async (current) => {
      await chrome.storage.local.set({
        lv_prefs: { ...current, defaultManagerBannerDismissed: true },
      });
      sendResponse({ ok: true });
    });
    return true;
  }

  if (message.cmd === "open-browser-page") {
    const info = getBrowserManagementInfo();
    const url =
      message.target === "passwords"
        ? info.passwordsUrl
        : message.target === "extensions"
          ? info.extensionsUrl
          : "";
    if (!url) {
      sendResponse({ ok: false, error: "unsupported_target" });
      return false;
    }
    chrome.tabs.create({ url }, () => {
      sendResponse({ ok: !chrome.runtime.lastError, url });
    });
    return true;
  }

  if (message.cmd === "set-prefs") {
    getPrefs().then(async (current) => {
      const next = { ...current, ...(message.prefs || {}) };
      await chrome.storage.local.set({ lv_prefs: next });
      const browserOverride = await applyBrowserPasswordManagerOverride(
        next.defaultPasswordManager !== false,
      );
      if (next.showBadgeCount === false || !next.desktopIntegration) {
        clearAllTabBadges();
      } else {
        const tab = await resolveTargetTab();
        if (tab?.id && tab?.url) updateBadgeForTab(tab.id, tab.url).catch(() => {});
      }
      sendResponse({ ok: true, prefs: next, browserOverride });
    });
    return true;
  }

  if (message.cmd === "remember-typed-username") {
    const tabId = sender.tab?.id;
    const username = String(message.username || "").trim();
    if (tabId && username) {
      tabDraftUsernames.set(tabId, {
        username,
        host: baseHost(message.url || sender.tab?.url || ""),
        expiresAt: Date.now() + DRAFT_USERNAME_TTL_MS,
      });
    }
    sendResponse({ ok: true });
    return false;
  }

  if (message.cmd === "open-popup") {
    // Stay in the window where the person clicked, even if a field lookup was slow.
    const tab = sender.tab;
    if (!tab?.active || !tab.id || !chrome.action.openPopup) {
      sendResponse({ ok: false });
      return false;
    }
    (async () => {
      const current = await chrome.tabs.get(tab.id);
      if (!current.active || current.windowId !== tab.windowId || current.url !== tab.url ||
          (current.pendingUrl && current.pendingUrl !== tab.url)) return false;
      // The menu can ask for the identity whose usual password is still empty, or for a new one.
      const identity = message.usualPasswordFor;
      const intent = typeof identity !== "string" ? null : identity
        ? { openUsualPassword: { itemId: identity, tabId: tab.id, expiresAt: Date.now() + 10_000 } }
        : { openCreateKind: "identity" };
      if (intent) await chrome.storage.session.set(intent);
      try {
        await chrome.action.openPopup({ windowId: tab.windowId });
      } catch (error) {
        if (intent) await chrome.storage.session.remove(Object.keys(intent));
        throw error;
      }
      return true;
    })().then(ok => sendResponse({ ok }), () => sendResponse({ ok: false }));
    return true;
  }

  if (message.cmd === "open-save-popup") {
    (async () => {
      const tab = sender.tab;
      if (!tab?.active || sender.frameId !== 0 || !chrome.action.openPopup) return false;
      const window = await chrome.windows.get(tab.windowId);
      const [current] = await chrome.tabs.query({active:true, windowId:tab.windowId});
      if (!window.focused || current?.id !== tab.id || current.url !== sender.url ||
          (current.pendingUrl && current.pendingUrl !== sender.url) || await evaluateBrowserAutoLock()) return false;
      // Do not focus another window or create a detached popup.
      await chrome.action.openPopup({windowId:tab.windowId});
      return true;
    })().then(ok => sendResponse({ok}), () => sendResponse({ok:false}));
    return true;
  }

  if (["save-candidate", "get-pending-save", "clear-pending-save", "choose-save-vault"].includes(message.cmd)) {
    // Preserve click -> submit -> pagehide order even if the lock check is asynchronous.
    queuePending(() => pendingForTab(message, sender)).then(
      sendResponse, () => sendResponse({ok:false}),
    ).catch(() => {});
    return true;
  }

  if (message.cmd === "autosubmit") {
    getPrefs().then((prefs) => {
      const key = `autosubmit:${message.domain}`;
      chrome.storage.local.get(key, (stored) => {
        if (key in stored) sendResponse(stored[key] !== false);
        else sendResponse(Boolean(prefs.defaultAutosubmit));
      });
    });
    return true;
  }

  if (message.cmd === "set-autosubmit") {
    chrome.storage.local.set({ [`autosubmit:${message.domain}`]: message.enabled });
    sendResponse({ ok: true });
    return false;
  }

  // Coordinated multi-iframe card fill (Stripe Elements, Adyen, Braintree):
  // Triggered ONLY on explicit user click inside a payment field or popup.
  if (message.cmd === "fill-card-all-frames") {
    (async () => {
      if (await evaluateBrowserAutoLock()) {
        setActionLockIcon("browser_locked");
        sendResponse({ ok: false, locked: true, browser_locked: true, error: "Extension verrouillée." });
        return;
      }
      const prefs = await getPrefs();
      if (!prefs.allowPaymentIframes && sender.frameId && sender.frameId !== 0) {
        sendResponse({ ok: false, error: "Remplissage dans les iframes de paiement désactivé." });
        return;
      }
      const targetTab = sender.tab && !isExtensionPopupTab(sender.tab)
        ? sender.tab
        : await resolveTargetTab(message.tabId);
      const tabId = targetTab?.id || null;
      if (!tabId) {
        sendResponse({ ok: false, error: "Aucun onglet actif." });
        return;
      }
      sendResponse(await fillPayment(targetTab, message.itemId));
    })().catch(() => sendResponse({ ok: false, error: "Carte indisponible." }));
    return true;
  }

  if (message.cmd === "capture-tab-qr") {
    (async () => {
      if (await evaluateBrowserAutoLock()) {
        setActionLockIcon("browser_locked");
        sendResponse({ ok: false, locked: true, browser_locked: true, error: "Extension verrouillée." });
        return;
      }
      const winId = sender.tab?.windowId ?? null;
      chrome.tabs.captureVisibleTab(winId, { format: "png" }, (dataUrl) => {
        if (chrome.runtime.lastError || !dataUrl) {
          sendResponse({ ok: false, error: chrome.runtime.lastError?.message || "Capture impossible." });
          return;
        }
        sendResponse({ ok: true, dataUrl });
      });
    })();
    return true;
  }

  if (message.cmd === "scan-qr-tab") {
    (async () => {
      if (await evaluateBrowserAutoLock()) {
        setActionLockIcon("browser_locked");
        sendResponse({ ok: false, locked: true, browser_locked: true, error: "Extension verrouillée." });
        return;
      }
      const tab = await resolveTargetTab(message.tabId);
      if (!tab || !tab.id) {
        sendResponse({ ok: false, error: "Aucun onglet actif." });
        return;
      }
      chrome.tabs.sendMessage(tab.id, { cmd: "scan-qr-on-page" }, { frameId: 0 }, (reply) => {
        if (chrome.runtime.lastError) {
          sendResponse({ ok: false, error: "Rechargez cette page pour scanner le QR code." });
          return;
        }
        sendResponse(reply || { ok: false, error: "Aucun QR code 2FA détecté sur cette page." });
      });
    })();
    return true;
  }

  if (message.cmd === "scan-recovery-tab") {
    (async () => {
      if (await evaluateBrowserAutoLock()) {
        setActionLockIcon("browser_locked");
        sendResponse({ ok: false, locked: true, browser_locked: true, error: "Extension verrouillée." });
        return;
      }
      const tab = await resolveTargetTab(message.tabId);
      if (!tab || !tab.id) {
        sendResponse({ ok: false, error: "Aucun onglet actif." });
        return;
      }
      chrome.tabs.sendMessage(tab.id, { cmd: "scan-recovery-on-page" }, { frameId: 0 }, (reply) => {
        if (chrome.runtime.lastError) {
          sendResponse({ ok: false, error: "Rechargez cette page pour capturer les codes." });
          return;
        }
        sendResponse(reply || { ok: false, error: "Aucun code de secours détecté sur cette page." });
      });
    })();
    return true;
  }

  if (message.cmd === "set-login-flow") {
    const tabId = sender.tab?.id;
    const host = baseHost(sender.tab?.url || message.url || "");
    if (tabId && message.itemId && host && sender.origin && sender.origin !== "null") {
      loginFlows.set(tabId, {
        itemId: message.itemId,
        host,
        origin: sender.origin,
        username: String(message.username || ""),
        autoSubmit: Boolean(message.autoSubmit),
        autoSubmitTotp: Boolean(message.autoSubmitTotp),
        passwordDone: Boolean(message.passwordDone),
        totpDone: false,
        expiresAt: Date.now() + LOGIN_FLOW_TTL_MS,
      });
    }
    sendResponse({ ok: true });
    return false;
  }

  if (message.cmd === "login-flow-step") {
    const flow = sender.tab?.id ? loginFlows.get(sender.tab.id) : null;
    if (flow && flow.origin === sender.origin && flow.itemId === message.itemId) {
      if (message.step === "password") flow.passwordDone = true;
      if (message.step === "totp") flow.totpDone = true;
    }
    sendResponse({ ok: true });
    return false;
  }

  if (message.cmd === "get-login-flow") {
    const tabId = sender.tab?.id;
    const flow = tabId ? loginFlows.get(tabId) : null;
    const host = baseHost(sender.tab?.url || message.url || "");
    if (flow && flow.expiresAt > Date.now() && flow.host === host && flow.origin === sender.origin) {
      // A completed step can guide the picker but must never trigger another fill.
      sendResponse({ ok: true, flow: flow.completed ? null : flow });
    } else {
      if (tabId && sender.frameId === 0) loginFlows.delete(tabId);
      sendResponse({ ok: true, flow: null });
    }
    return false;
  }

  if (message.cmd === "clear-login-flow") {
    const tabId = sender.tab?.id;
    const flow = loginFlows.get(tabId);
    if (flow && message.completedItemId === flow.itemId && flow.origin === sender.origin) {
      flow.completed = true;
    } else if (flow && flow.origin === sender.origin) {
      loginFlows.delete(tabId);
    }
    sendResponse({ ok: true });
    return false;
  }

  if (message.cmd === "open-options") {
    chrome.runtime.openOptionsPage();
    sendResponse({ ok: true });
    return false;
  }

  if (message.cmd === "open-report-issue") {
    const safeHost = String(message.host || "")
      .replace(/[^a-z0-9.-]/gi, "")
      .slice(0, 120);
    const title = encodeURIComponent(
      safeHost ? `[Extension] Problème de remplissage sur ${safeHost}` : "[Extension] Problème de remplissage",
    );
    chrome.tabs.create({
      url: `https://github.com/Soflutionltd/localvault/issues/new?title=${title}`,
    });
    sendResponse({ ok: true });
    return false;
  }

  if (message.cmd === "record-item-usage") {
    const tabId = sender.tab?.id || message.tabId || null;
    const url = message.url || sender.tab?.url || "";
    recordItemUsage(message.itemId, url, tabId).then(() => sendResponse({ ok: true }));
    return true;
  }

  if (message.cmd === "autofill_fill") {
    const current = watchMatchAccess();
    (async () => {
      if (await evaluateBrowserAutoLock()) {
        setActionLockIcon("browser_locked");
        sendResponse({ ok: false, locked: true, browser_locked: true, error: "Extension verrouillée." });
        return;
      }
      const prefs = await getPrefs();
      if (!prefs.desktopIntegration) {
        sendResponse({ ok: false, offline: true, error: "Intégration desktop désactivée." });
        return;
      }
      let tabId = (sender.tab && !isExtensionPopupTab(sender.tab) ? sender.tab.id : null) || message.tabId || null;
      let tabUrl = (sender.tab && !isExtensionPopupTab(sender.tab) ? sender.tab.url : "") || "";
      if (!tabUrl || !tabId) {
        const activeTab = await resolveTargetTab(tabId);
        if (!tabUrl) tabUrl = activeTab?.url || "";
        if (!tabId) tabId = activeTab?.id || null;
      }
      // Recheck even for manual picks, cached suggestions and multi-step fills.
      const project = LocalVaultDetect.localProject(tabUrl);
      if (project) {
        if ((sender.tab && sender.origin !== project) ||
            !(await projectAllowsLogin(tabUrl, message.itemId, current))) {
          sendResponse({ok: false});
          return;
        }
      }
      const response = await sendNative({
        id: Date.now(),
        cmd: "autofill_fill",
        include_login_email: message.includeLoginEmail === true,
        item_id: message.itemId,
        tab_url: tabUrl,
        vault_ids: prefs.enabledVaultIds,
      });
      if (!current()) return sendResponse({ok: false});
      if (response && response.ok !== false && message.itemId) {
        recordItemUsage(message.itemId, tabUrl, tabId).catch(() => {});
      }
      sendResponse(response);
    })();
    return true;
  }

  if (message.cmd === "fill-totp-tab") {
    const current = watchMatchAccess();
    (async () => {
      if (await evaluateBrowserAutoLock()) {
        setActionLockIcon("browser_locked");
        sendResponse({ ok: false, locked: true, browser_locked: true, error: "Extension verrouillée." });
        return;
      }
      const tab = await resolveTargetTab(message.tabId);
      if (!tab || !tab.id) {
        sendResponse({ ok: false, error: "Aucun onglet actif." });
        return;
      }
      const project = LocalVaultDetect.localProject(tab.url);
      if (!current() || !tab.url || (project && !(await projectAllowsLogin(tab.url, message.itemId, current)))) {
        sendResponse({ok: false, filled: false});
        return;
      }
      if (message.itemId) recordItemUsage(message.itemId, tab.url, tab.id).catch(() => {});
      chrome.tabs.sendMessage(
        tab.id,
        { cmd: "fill-totp-code", code: message.code, origin: new URL(tab.url).origin },
        { frameId: 0 },
        (reply) => {
          if (!chrome.runtime.lastError && reply && reply.filled) {
            sendResponse(reply);
            return;
          }
          if (project || !current()) {
            sendResponse({ok: false, filled: false});
            return;
          }
          chrome.tabs.sendMessage(
            tab.id,
            { cmd: "fill-totp-code", code: message.code, subFrameOnly: true },
            (subReply) => {
              if (!chrome.runtime.lastError && subReply && subReply.filled) {
                sendResponse(subReply);
                return;
              }
              sendResponse(reply || { ok: true, filled: false });
            },
          );
        },
      );
    })();
    return true;
  }

  if (message.cmd === "fill-tab") {
    resolveTargetTab(message.tabId).then(async (tab) => {
      if (await evaluateBrowserAutoLock()) {
        setActionLockIcon("browser_locked");
        sendResponse({ ok: false, locked: true, browser_locked: true, error: "Extension verrouillée." });
        return;
      }
      if (!tab || !tab.id) {
        sendResponse({ ok: false, error: "Aucun onglet actif." });
        return;
      }
      if (message.kind === "card" && message.itemId) {
        sendResponse(await fillPayment(tab, message.itemId).catch(() => ({ ok: false, error: "Carte indisponible." })));
        return;
      }
      if (message.itemId && tab.url) {
        recordItemUsage(message.itemId, tab.url, tab.id).catch(() => {});
      }
      const fillPayload = {
        cmd: "fill-item",
        itemId: message.itemId,
        kind: message.kind || "login",
        passwordOverride: message.passwordOverride,
      };
      chrome.tabs.sendMessage(tab.id, fillPayload, { frameId: 0 }, (reply) => {
        if (!chrome.runtime.lastError && reply && reply.ok !== false) {
          sendResponse(reply);
          return;
        }
        chrome.tabs.sendMessage(
          tab.id,
          { ...fillPayload, subFrameOnly: true },
          (subReply) => {
            if (!chrome.runtime.lastError && subReply && subReply.ok !== false) {
              sendResponse(subReply);
              return;
            }
            if (chrome.runtime.lastError && !reply) {
              sendResponse({
                ok: false,
                error: "Rechargez cette page pour activer le remplissage.",
              });
              return;
            }
            sendResponse(reply || { ok: false, error: "Aucun champ compatible détecté sur cette page." });
          },
        );
      });
    });
    return true;
  }

  if (
    message.cmd === "passkey_verify" ||
    message.cmd === "passkey_vaults" ||
    message.cmd === "passkey_list" ||
    message.cmd === "passkey_create" ||
    message.cmd === "passkey_assert"
  ) {
    (async () => {
      if (await evaluateBrowserAutoLock()) {
        setActionLockIcon("browser_locked");
        sendResponse({ ok: false, locked: true, browser_locked: true, error: "Extension verrouillée." });
        return;
      }
      const prefs = await getPrefs();
      if (!prefs.desktopIntegration) {
        sendResponse({ ok: false, error: "Intégration desktop désactivée." });
        return;
      }
      const trustedOrigin = sender.origin;
      if (sender.frameId !== 0 || !sender.tab?.url || !trustedOrigin || trustedOrigin === "null" ||
          trustedOrigin !== new URL(sender.tab.url).origin || trustedOrigin !== new URL(sender.url).origin) {
        sendResponse({ok:false});
        return;
      }
      const page = new URL(trustedOrigin);
      const rp = String(message.rpId || "").toLowerCase();
      if (!rp || (page.protocol !== "https:" && page.hostname !== "localhost") ||
          prefs.excludedDomains?.includes(page.hostname.replace(/^www\./, "")) ||
          (page.hostname !== rp && !page.hostname.endsWith("." + rp))) {
        sendResponse({ok:false});
        return;
      }
      if (page.hostname !== rp) {
        const suffixes = await fetch(chrome.runtime.getURL("public_suffix_list.dat")).then(res => res.text());
        if (!suffixes || LocalVaultDetect.registrableDomain(page.hostname, suffixes) !==
            LocalVaultDetect.registrableDomain(rp, suffixes)) {
          sendResponse({ok:false});
          return;
        }
      }
      if (message.cmd === "passkey_verify") {
        if (!message.accountId) return sendResponse({ok:false});
        const approval = await sendNative({cmd:"unlock_via_app", account_id:message.accountId, system_prompt:true});
        sendResponse(approval);
        return;
      }
      const create = message.cmd === "passkey_create";
      if (create && (!message.vaultId || Boolean(message.newItem) === Boolean(message.itemId))) {
        sendResponse({ok:false});
        return;
      }
      const command = {
        id: Date.now(),
        // An older host must reject registration instead of silently merging by username.
        cmd: create ? "passkey_register" : message.cmd === "passkey_assert" ? "passkey_sign" : message.cmd,
        verification_required: message.verificationRequired === true,
        verification_id: message.verificationId,
        new_item: create && message.newItem === true,
        vault_ids: prefs.enabledVaultIds,
        origin: trustedOrigin,
        rp_id: message.rpId || "",
        rp_name: message.rpName || "",
        user_name: message.userName || "",
        user_display_name: message.userDisplayName || "",
        email: create && message.newItem ? message.email || undefined : undefined,
        user_handle_b64: message.userHandleB64 || "",
        challenge_b64: message.challengeB64 || "",
        exclude_credential_ids: Array.isArray(message.excludeCredentialIds)
          ? message.excludeCredentialIds
          : [],
        allow_credential_ids: Array.isArray(message.allowCredentialIds)
          ? message.allowCredentialIds
          : [],
        item_id: message.itemId,
        vault_id: message.vaultId,
        account_id: message.accountId,
        credential_id: message.credentialId || "",
      };
      const response = await sendNative(command);
      if (message.cmd === "passkey_create" && response && response.ok !== false) {
        if (sender.tab?.id && sender.tab?.url) {
          updateBadgeForTab(sender.tab.id, sender.tab.url).catch(() => {});
        }
      }
      sendResponse(response);
    })().catch(() => sendResponse({ok:false}));
    return true;
  }

  (async () => {
    const current = ["matches", "email-choices", "quick-logins", "search", "list_items"].includes(message.cmd)
      ? watchMatchAccess() : null;
    const prefs = await getPrefs();
    if (message.cmd === "lock_browser") {
      await setBrowserLocked(true);
      sendResponse({ ok: true, unlocked: false, browser_locked: true });
      return;
    }
    if (message.cmd === "lock") {
      await setBrowserLocked(false);
      const lockRes = await sendNative({ id: Date.now(), cmd: "lock" });
      setActionLockIcon("locked");
      sendResponse(lockRes || { ok: true, unlocked: false });
      return;
    }

    if (message.cmd === "app_unlock_state") {
      // Read by pages, which cannot see session storage: where an unlock confirmed in the app stands.
      const stored = await chrome.storage.session.get(APP_UNLOCK_KEY).catch(() => null);
      const outcome = stored?.[APP_UNLOCK_KEY];
      if (!outcome || outcome.requestId !== message.requestId) {
        sendResponse({ ok: true, state: "ended" });
        return;
      }
      sendResponse({ ok: true, state: outcome.state, error: outcome.error || "" });
      return;
    }

    const discardStaleMatches = () => {
      if (!current || current()) return false;
      sendResponse({ok: false, matches: []});
      return true;
    };
    const browserLocked = await evaluateBrowserAutoLock();
    if (discardStaleMatches()) return;

    if (
      browserLocked &&
      message.cmd !== "status" &&
      message.cmd !== "unlock_touch_id" &&
      message.cmd !== "unlock_password" &&
      message.cmd !== "unlock_via_app" &&
      message.cmd !== "browser_unlock_cancel" &&
      message.cmd !== "focus_desktop" &&
      message.cmd !== "open_app"
    ) {
      setActionLockIcon("browser_locked");
      sendResponse({
        ok: false,
        locked: true,
        browser_locked: true,
        error: "Extension verrouillée.",
      });
      return;
    }

    if (!prefs.desktopIntegration && message.cmd !== "status") {
      setActionLockIcon("offline");
      sendResponse({ ok: false, offline: true, error: "Intégration desktop désactivée dans les paramètres." });
      return;
    }

    if (message.cmd === "quick-logins") {
      if (sender.frameId !== 0 || !sender.tab?.active || !/^https?:\/\//i.test(sender.tab.url || "") ||
          sender.origin !== new URL(sender.tab.url).origin || message.url !== sender.url ||
          prefs.excludedDomains.includes(new URL(sender.tab.url).hostname.replace(/^www\./, ""))) {
        sendResponse({ok: false});
        return;
      }
      const result = await searchQuickLogins(message.query, current);
      if (!discardStaleMatches()) sendResponse(result);
      return;
    }

    if (message.cmd === "email-choices") {
      if (!sender.tab?.active || !sender.origin || sender.origin === "null" ||
          !/^https?:\/\//i.test(sender.tab.url || "") || sender.origin !== new URL(sender.tab.url).origin) {
        sendResponse({ok: false});
        return;
      }
      const choices = await savedEmailAddresses(current);
      if (!discardStaleMatches()) sendResponse(choices);
      return;
    }

    const popup = sender.url === chrome.runtime.getURL("popup.html") && !sender.tab;
    if (message.cmd === "create_save_vault" &&
        (sender.id !== chrome.runtime.id || !sender.tab?.id || sender.frameId !== 0 ||
         !/^https?:/.test(sender.url || "") || message.ignoreVaultFilter || prefs.enabledVaultIds?.length ||
         typeof message.title !== "string" || !message.title.trim() || message.title.length > 100 ||
         !message.accountId || !message.vaultId)) {
      sendResponse({ok:false});
      return;
    }
    const touch = message.cmd === "unlock_touch_id";
    if (touch && !popup) {
      sendResponse({ ok: false, unlocked: false });
      return;
    }
    if (touchAttempt && popup && message.cmd === "status") {
      sendResponse({ ok: true, unlocked: false, browser_locked: browserLocked,
        touch_id_available: true, touch_pending: true });
      return;
    }
    if (touch && (touchAttempt || message.resumeTouch)) {
      sendResponse(touchAttempt ? await touchAttempt : { ok: false, finished: true });
      return;
    }
    const resumePassword = popup && message.cmd === "status" && message.opening &&
      Date.now() < resumePasswordUntil;
    if (resumePassword) resumePasswordUntil = 0;

    // A redirected page only receives a reference. Resolve its secret here, even for
    // duplicate detection. No password is sent to the security check or inbox document.
    let continuation;
    if (message.continuationId && ["matches", "save"].includes(message.cmd)) {
      const resolved = await queuePending(() => pendingForTab({
        cmd:"get-pending-save", pendingId:message.continuationId,
      }, sender, true));
      continuation = resolved.pending;
      if (!continuation?.submitted || new URL(continuation.url).origin !== message.url ||
          !googlePasswordContinuation(message.url, new URL(sender.url))) {
        sendResponse({ok:false});
        return;
      }
    }
    const command = {
      id: Date.now(),
      cmd: message.cmd,
      include_login_email: message.cmd === "matches" ? message.includeLoginEmail === true : undefined,
      biometric_only: touch && message.biometricOnly ? true : undefined,
      toolbar: touch && popup && message.biometricOnly && Array.isArray(message.toolbar) &&
        message.toolbar.length === 3 && message.toolbar.every(Number.isFinite) ? message.toolbar : undefined,
      // A page's own dialog waits for the answer: no need to bring the app in front.
      system_prompt: message.cmd === "unlock_via_app" && message.fromPage ? true : undefined,
      account_id: message.accountId || message.account_id,
      scope_account_id: message.cmd === "save" && message.kind === "login" && message.vaultId
        ? message.vaultAccountId : undefined,
      url: message.url,
      query: message.query,
      item_id: message.itemId,
      vault_id: message.vaultId,
      vault_ids: message.ignoreVaultFilter ? undefined : prefs.enabledVaultIds,
      kind: message.kind,
      title: message.title,
      username: message.username,
      password: message.cmd === "save" && continuation ? continuation.password : message.password,
      totp_uri: message.totpUri,
      clear_totp: message.clearTotp,
      recovery_codes: message.recoveryCodes,
      favorite: message.favorite,
      archived: message.archived,
      notes: message.notes,
      custom_fields: message.customFields,
      force_biometric: message.cmd === "unlock_touch_id" && browserLocked ? true : undefined,
      force_verify: message.cmd === "unlock_password" && browserLocked ? true : undefined,
      request_id: message.requestId,
    };
    if (message.cmd === "browser_unlock_cancel" && message.requestId) {
      const stored = await chrome.storage.session.get(APP_UNLOCK_KEY);
      if (stored[APP_UNLOCK_KEY]?.requestId === message.requestId) {
        await chrome.storage.session.remove(APP_UNLOCK_KEY);
      }
    }
    if (touch) {
      const generation = lockGeneration;
      touchAttempt = sendNative(command).then(async (reply) => {
        if (generation !== lockGeneration) return { ok: false, unlocked: false };
        if (reply?.ok === true && reply.unlocked === true) {
          if (!await finishBrowserUnlock(generation)) return { ok: false, unlocked: false };
        } else if (reply?.offline || reply?.hostMissing) {
          setActionLockIcon("offline");
        }
        return reply;
      }).catch(() => nativeErrorFromMessage("offline"));
      const reply = await touchAttempt;
      touchAttempt = null;
      sendResponse(reply);
      // Only a system dialog can dismiss the popup as a side effect. A
      // non-activating panel must respect a deliberate close by the user.
      if (generation === lockGeneration && !command.toolbar) {
        reopenPopupIfClosed(!reply?.unlocked || reply.ok !== true).catch(() => {});
      }
      return;
    }
    const backgroundMatch = message.cmd === "matches" && !popup && sender.tab?.active === false;
    const usualPassword = message.usualPassword === true && ["autofill_profiles", "reveal"].includes(command.cmd);
    const signup = command.cmd === "autofill_profiles" && message.signup === true;
    const response = await sendNative(command, backgroundMatch, usualPassword, signup);
    if (discardStaleMatches()) return;
    if (message.cmd === "unlock_via_app" && response && response.ok !== false && response.pending && response.request_id) {
      watchAppUnlock(String(response.request_id), !message.fromPage).catch(() => {});
    }

    if (message.cmd === "status") {
      if (resumePassword && response) response.resume_password = true;
      if (!response || response.offline || response.hostMissing) {
        setActionLockIcon("offline");
      } else if (browserLocked) {
        const auth = await browserAuthState();
        setActionLockIcon("browser_locked");
        sendResponse({
          ok: response.ok !== false,
          unlocked: false,
          exists: response.exists !== false,
          touch_id_available: Boolean(response.touch_id_available),
          toolbar_touch: response.toolbar_touch === true,
          touch_id_reason: response.touch_id_reason || "",
          browser_locked: true,
          browser_pending_auth: !auth.enrolled,
          resume_password: Boolean(resumePassword),
          desktop_unlocked: Boolean(response.unlocked),
          offline: false,
          hostMissing: false,
        });
        return;
      } else if (response.unlocked) {
        setActionLockIcon("unlocked");
      } else {
        setActionLockIcon("locked");
      }
      sendResponse(response);
      return;
    }

    if (
      message.cmd === "unlock_password" &&
      response &&
      response.ok !== false &&
      response.unlocked
    ) {
      await finishBrowserUnlock(lockGeneration);
    } else if (response && (response.offline || response.hostMissing)) {
      setActionLockIcon("offline");
    } else if (response && response.locked) {
      setActionLockIcon("locked");
    } else if (response && response.ok !== false && message.cmd !== "save_vaults") {
      touchBrowserActivity().catch(() => {});
    }
    if (message.cmd === "matches" && response && Array.isArray(response.matches)) {
      let merged = response.matches;
      const frameUrl = message.url || "";
      const tabUrl = sender.tab?.url || "";
      if (!continuation && tabUrl && frameUrl && !LocalVaultDetect.localProject(tabUrl) && !LocalVaultDetect.localProject(frameUrl) &&
          baseHost(tabUrl) && baseHost(frameUrl) && baseHost(tabUrl) !== baseHost(frameUrl)) {
        const tabRes = await sendNative({ ...command, id: Date.now() + 1, url: tabUrl }, backgroundMatch);
        if (discardStaleMatches()) return;
        if (tabRes && Array.isArray(tabRes.matches) && tabRes.matches.length > 0) {
          const seenIds = new Set(merged.map((m) => m && m.id).filter(Boolean));
          merged = [
            ...merged,
            ...tabRes.matches.filter((m) => m && m.id && !seenIds.has(m.id)),
          ];
        }
      }
      let tabId = (sender.tab && !isExtensionPopupTab(sender.tab) ? sender.tab.id : null) || message.tabId || null;
      if (!tabId) {
        const activeTab = await resolveTargetTab();
        tabId = activeTab?.id || null;
      }
      const matches = await annotateAndSortMatches(
        merged.filter(LocalVaultDetect.isLoginSuggestion),
        tabUrl || frameUrl,
        tabId,
      );
      // Do not offer to save an existing service login or expose it as an update target.
      const candidate = String(message.saveCheckUsername || "").trim().toLowerCase();
      const excludedLoginExists = Boolean(candidate) && merged.some(item =>
        item?.kind === "login" && String(item.username || "").trim().toLowerCase() === candidate &&
        !LocalVaultDetect.isLoginSuggestion(item));
      let saveCheck;
      const checkPassword = continuation?.password || message.saveCheckPassword;
      if (checkPassword && !excludedLoginExists && !response.accounts_opening &&
          !response.locked && !response.browser_locked && response.ok !== false &&
          /^https?:\/\//i.test(frameUrl) && sender.tab?.url && sender.origin && sender.origin !== "null" &&
          sender.origin === new URL(sender.tab.url).origin && (continuation || sender.origin === new URL(frameUrl).origin)) {
        saveCheck = await compareSavedLogin(matches, candidate, checkPassword, current);
      }
      // Never use a domain-wide recent item as proof of which account signed
      // in. Only return the ID if this tab and origin can already see that login.
      const flow = loginFlows.get(tabId);
      const codeAccountId = flow && flow.expiresAt > Date.now() && flow.origin === sender.origin &&
        matches.some(item => item.id === flow.itemId && item.has_totp) ? flow.itemId : null;
      if (!discardStaleMatches()) sendResponse({ ...response, matches, codeAccountId, excludedLoginExists, saveCheck });
      return;
    }
    if (
      message.cmd === "save" &&
      response &&
      response.ok !== false &&
      (response.item_id || message.itemId)
    ) {
      if (sender.tab?.id && message.savePendingId) {
        await queuePending(() => forgetPending(sender.tab.id, message.savePendingId));
      }
      const savedId = response.item_id || message.itemId;
      const savedUrl = message.url || (sender.tab && !isExtensionPopupTab(sender.tab) ? sender.tab.url : "") || "";
      const savedTabId = (sender.tab && !isExtensionPopupTab(sender.tab) ? sender.tab.id : null) || message.tabId || null;
      recordItemUsage(savedId, savedUrl, savedTabId).catch(() => {});
    }
    if (
      (message.cmd === "save" || message.cmd === "unlock_password") &&
      response &&
      response.ok !== false
    ) {
      if (sender.tab?.id && sender.tab?.url && !isExtensionPopupTab(sender.tab)) {
        updateBadgeForTab(sender.tab.id, sender.tab.url).catch(() => {});
      } else {
        const tab = await resolveTargetTab(message.tabId);
        if (tab?.id && tab?.url) updateBadgeForTab(tab.id, tab.url).catch(() => {});
      }
    }
    if (!discardStaleMatches()) sendResponse(response);
  })();
  return true;
});
