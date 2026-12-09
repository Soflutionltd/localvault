const ext = globalThis.browser || globalThis.chrome;
const detect = globalThis.LocalVaultDetect;
const root = document.querySelector("#app");

let statusState = {
  ok: false,
  unlocked: false,
  loading: true,
  pendingApproval: false,
  hostMissing: false,
  offline: false,
  exists: true,
  touchIdAvailable: false,
  touchIdReason: "",
  error: "",
  browserRestricted: false,
  browserAutofillOnly: false,
};
let unlockBusy = false;
let unlockBusyLabel = "";
let unlockError = "";
let unlockShowPassword = false;
let autoTouchTriggered = false;
let showMasterForm = false;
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

let searchQuery = "";
let listFilter = "favorites"; // favorites | suggestions | all | identities | cards
let listFilterManuallyChosen = false;
let rightMode = "detail"; // detail | generator | create
let selectedId = null;
let selectedDetail = null;
let revealedFields = new Set();
let showTotpSetup = false;
let showRecoverySetup = false;
let showRecoveryCodes = false;
let showMenu = false;
let confirmDelete = false;
let pendingReplaceTotp = null;
let currentAutosubmit = false;
let editMode = false;
let totpInterval = null;
let createKind = "login";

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

function send(message) {
  return new Promise((resolve) => {
    ext.runtime.sendMessage(message, (res) => resolve(res));
  });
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

async function loadState() {
  const [tab] = await ext.tabs.query({ active: true, currentWindow: true });
  if (tab && tab.url && /^https?:\/\//i.test(tab.url)) {
    const parsed = new URL(tab.url);
    pageInfo = {
      url: tab.url,
      domain: parsed.hostname.replace(/^www\./, ""),
      title: tab.title || parsed.hostname,
    };
  } else {
    pageInfo = { url: "", domain: "", title: "" };
  }

  const session = ext.storage.session ? await ext.storage.session.get(["pendingSave", "openCreateKind"]) : {};
  pendingSave = session.pendingSave || null;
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

  statusState.loading = true;
  statusState.pendingApproval = false;
  const approvalHintTimer = setTimeout(() => {
    if (statusState.loading) {
      statusState.pendingApproval = true;
      draw();
    }
  }, 900);

  let status = null;
  try {
    status = await send({ cmd: "status" });
  } catch (err) {
    status = { ok: false, offline: true, error: String(err && err.message ? err.message : err) };
  } finally {
    clearTimeout(approvalHintTimer);
  }
  statusState = {
    ok: Boolean(status && status.ok !== false && status.unlocked),
    unlocked: Boolean(status && status.unlocked),
    loading: false,
    pendingApproval: false,
    hostMissing: Boolean(status && status.hostMissing),
    offline: Boolean(status && status.offline),
    exists: status && typeof status.exists === "boolean" ? status.exists : true,
    touchIdAvailable: Boolean(status && status.touch_id_available),
    touchIdReason: status && status.touch_id_reason ? status.touch_id_reason : "",
    error: status && status.error ? status.error : "",
    browserRestricted: Boolean(status && status.browser_restricted),
    browserAutofillOnly: Boolean(status && status.browser_autofill_only),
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
    startUnlockWatch();
  }

  if (statusState.browserAutofillOnly) {
    listFilter = "suggestions";
    if (rightMode === "create" || rightMode === "generator") {
      rightMode = "detail";
    }
    pendingSave = null;
  }

  if (statusState.unlocked) {
    const [matchRes, itemsRes, profilesRes] = await Promise.all([
      pageInfo.url ? send({ cmd: "matches", url: pageInfo.url }) : Promise.resolve({ matches: [] }),
      statusState.browserAutofillOnly ? Promise.resolve({ items: [] }) : send({ cmd: "list_items" }),
      statusState.browserAutofillOnly
        ? Promise.resolve({ identities: [], cards: [] })
        : send({ cmd: "autofill_profiles" }),
    ]);
    siteMatches = matchRes && Array.isArray(matchRes.matches) ? matchRes.matches : [];
    allItems = itemsRes && Array.isArray(itemsRes.items) ? itemsRes.items : [];
    identities = profilesRes && Array.isArray(profilesRes.identities) ? profilesRes.identities : [];
    cards = profilesRes && Array.isArray(profilesRes.cards) ? profilesRes.cards : [];
  } else {
    siteMatches = [];
    allItems = [];
    identities = [];
    cards = [];
  }

  if (!generatedPassword) regenPassword();

  if (statusState.unlocked && !statusState.browserAutofillOnly && !listFilterManuallyChosen) {
    const hasFavorites = allItems.some((item) => item.favorite);
    if (siteMatches.length > 0) {
      listFilter = "suggestions";
    } else if (hasFavorites) {
      listFilter = "favorites";
    } else if (allItems.length > 0) {
      listFilter = "all";
    } else {
      listFilter = "favorites";
    }
  }

  if (rightMode === "detail" && statusState.unlocked) {
    const visible = getVisibleList();
    const keepSelected = selectedId && visible.some((item) => item.id === selectedId);
    const first = keepSelected ? { id: selectedId } : visible[0];
    if (first) {
      await selectItem(first.id, false);
    } else {
      selectedId = null;
      selectedDetail = null;
    }
  }
}

async function selectItem(itemId, redraw = true) {
  selectedId = itemId;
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
  const detail = await send({ cmd: "reveal", itemId });
  selectedDetail =
    detail && detail.ok !== false
      ? {
          ...detail,
          id: detail.item_id || itemId,
          _totpExpiresAt: detail.totp
            ? Date.now() + Math.max(1, Number(detail.totp_seconds || 30)) * 1000
            : 0,
        }
      : null;
  if (pageInfo.domain) {
    currentAutosubmit = Boolean(await send({ cmd: "autosubmit", domain: pageInfo.domain }));
  }
  if (redraw) renderPanesOnly();
}

function getVisibleList() {
  if (searchQuery.trim()) {
    return searchResults.map((item) => ({
      id: item.id,
      kind: item.kind || "login",
      title: item.title,
      subtitle: item.username || item.kind || "",
    }));
  }
  if (listFilter === "identities") return identities;
  if (listFilter === "cards") return cards;
  if (listFilter === "favorites") {
    return allItems
      .filter((item) => item.favorite)
      .map((item) => ({
        id: item.id,
        kind: item.kind || "login",
        title: item.title,
        subtitle: item.username || "",
      }));
  }
  if (listFilter === "all") {
    return allItems.slice(0, 80).map((item) => ({
      id: item.id,
      kind: item.kind || "login",
      title: item.title,
      subtitle: item.username || "",
    }));
  }

  // "suggestions": site matches first, then favorite items (1Password-style)
  const out = [];
  const seen = new Set();
  for (const m of siteMatches) {
    if (seen.has(m.id)) continue;
    seen.add(m.id);
    out.push({ id: m.id, kind: "login", title: m.title, subtitle: m.username || pageInfo.domain });
  }
  for (const fav of allItems.filter((item) => item.favorite)) {
    if (seen.has(fav.id)) continue;
    seen.add(fav.id);
    out.push({
      id: fav.id,
      kind: fav.kind || "login",
      title: fav.title,
      subtitle: fav.username || (fav.kind === "identity" ? "Identité" : fav.kind === "card" ? "Carte" : ""),
    });
  }
  for (const id of identities.slice(0, 6)) {
    if (seen.has(id.id)) continue;
    seen.add(id.id);
    out.push({ id: id.id, kind: "identity", title: id.title, subtitle: id.subtitle || "Identité" });
  }
  for (const c of cards.slice(0, 6)) {
    if (seen.has(c.id)) continue;
    seen.add(c.id);
    out.push({ id: c.id, kind: "card", title: c.title, subtitle: c.subtitle || c.brand || "Carte" });
  }
  return out;
}

function renderTopbar() {
  const bar = el("header", "", "topbar");

  const brandBtn = el("button", "", "brand-btn");
  brandBtn.type = "button";
  brandBtn.title = "Paramètres LocalVault";
  const img = document.createElement("img");
  img.src = "icons/icon-32.png";
  img.alt = "LocalVault";
  brandBtn.append(img);
  if (siteMatches.length > 0) {
    brandBtn.append(el("span", siteMatches.length > 9 ? "9+" : String(siteMatches.length), "brand-badge"));
  }
  brandBtn.addEventListener("click", () => ext.runtime.openOptionsPage());

  if (statusState.browserAutofillOnly) {
    const searchBox = el("div", "", "search-box");
    searchBox.append(el("span", "🔍", "search-icon"));
    const input = document.createElement("input");
    input.type = "search";
    input.className = "search-input";
    input.placeholder = "Filtrer les identifiants de ce site…";
    input.value = searchQuery;
    input.disabled = !statusState.unlocked;
    input.addEventListener("input", () => {
      searchQuery = input.value;
      const needle = searchQuery.trim().toLowerCase();
      searchResults = needle
        ? siteMatches.filter(
            (m) =>
              (m.title || "").toLowerCase().includes(needle) ||
              (m.username || "").toLowerCase().includes(needle),
          )
        : [];
      renderPanesOnly();
    });
    searchBox.append(input);

    const lockBtn = el("button", "🔒", "icon-btn");
    lockBtn.type = "button";
    lockBtn.title = "Verrouiller LocalVault";
    lockBtn.disabled = !statusState.unlocked;
    lockBtn.addEventListener("click", async () => {
      await send({ cmd: "lock" });
      await loadState();
      draw();
    });

    bar.append(brandBtn, searchBox, lockBtn);
    return bar;
  }

  const searchBox = el("div", "", "search-box");
  searchBox.append(el("span", "🔍", "search-icon"));
  const input = document.createElement("input");
  input.type = "search";
  input.className = "search-input";
  input.placeholder = "Rechercher dans LocalVault";
  input.value = searchQuery;
  input.disabled = !statusState.unlocked;
  input.addEventListener("input", async () => {
    searchQuery = input.value;
    if (searchQuery.trim()) {
      const res = await send({ cmd: "search", query: searchQuery.trim() });
      searchResults = res && Array.isArray(res.items) ? res.items : [];
    } else {
      searchResults = [];
    }
    renderPanesOnly();
  });
  searchBox.append(input);

  const genBtn = el("button", "🔑", `icon-btn${rightMode === "generator" ? " active" : ""}`);
  genBtn.type = "button";
  genBtn.title = "Générateur de mot de passe";
  genBtn.addEventListener("click", () => {
    rightMode = "generator";
    selectedId = null;
    draw();
  });

  const lockBtn = el("button", "🔒", "icon-btn");
  lockBtn.type = "button";
  lockBtn.title = "Verrouiller LocalVault";
  lockBtn.disabled = !statusState.unlocked;
  lockBtn.addEventListener("click", async () => {
    await send({ cmd: "lock" });
    await loadState();
    draw();
  });

  const addBtn = el("button", "+", "add-btn");
  addBtn.type = "button";
  addBtn.title = "Nouvel élément";
  addBtn.disabled = !statusState.unlocked;
  addBtn.addEventListener("click", () => {
    rightMode = "create";
    selectedId = null;
    draw();
  });

  bar.append(brandBtn, searchBox, genBtn, lockBtn, addBtn);
  return bar;
}

function renderLeftPane(left) {
  left.replaceChildren();

  const filterBar = el("div", "", "filter-bar");
  if (statusState.browserAutofillOnly) {
    filterBar.append(
      el(
        "div",
        `Ce site · ${siteMatches.length} identifiant${siteMatches.length > 1 ? "s" : ""} (Remplissage seul)`,
        "note",
      ),
    );
  } else {
    const select = document.createElement("select");
    select.className = "filter-select";
    const favCount = allItems.filter((item) => item.favorite).length;
    const opts = [
      ["favorites", `★ Favoris (${favCount})`],
      ["suggestions", `Pour ce site (${siteMatches.length})`],
      ["all", `Tous les éléments (${allItems.length})`],
      ["identities", `Identités (${identities.length})`],
      ["cards", `Cartes bancaires (${cards.length})`],
    ];
    for (const [val, label] of opts) {
      const o = document.createElement("option");
      o.value = val;
      o.textContent = label;
      if (val === listFilter) o.selected = true;
      select.append(o);
    }
    select.addEventListener("change", () => {
      listFilter = select.value;
      listFilterManuallyChosen = true;
      searchQuery = "";
      rightMode = "detail";
      const nextList = getVisibleList();
      if (nextList[0]) {
        selectItem(nextList[0].id, true).catch(() => {});
      } else {
        selectedId = null;
        selectedDetail = null;
        renderPanesOnly();
      }
    });
    filterBar.append(select);
  }
  left.append(filterBar);

  const scroll = el("div", "", "list-scroll");

  const items = getVisibleList();
  if (!items.length) {
    const emptyMsg =
      listFilter === "favorites"
        ? "Aucun favori pour le moment."
        : "Aucun élément correspondant.";
    scroll.append(el("p", emptyMsg, "note"));
  } else {
    for (const item of items) {
      const isSelected = rightMode === "detail" && selectedId === item.id;
      const row = el("button", "", `list-row${isSelected ? " selected" : ""}`);
      row.type = "button";
      const avatarText = item.kind === "card" ? "💳" : item.kind === "identity" ? "🪪" : initials(item.title);
      row.append(el("div", avatarText, `row-avatar ${item.kind || ""}`));
      const meta = el("div", "", "row-meta");
      meta.append(
        el("div", item.title || "Sans titre", "row-title"),
        el("div", item.subtitle || "LocalVault", "row-sub"),
      );
      row.append(meta);
      row.addEventListener("click", () => selectItem(item.id));
      scroll.append(row);
    }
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
    const res = await send({ cmd: "fill-tab", passwordOverride: generatedPassword });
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
    eye.title = shown ? "Masquer" : "Afficher";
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
      await send({ cmd: "save", kind: "login", ...pendingSave });
      await ext.storage.session.remove("pendingSave");
      pendingSave = null;
      showToast("Enregistré dans LocalVault");
      await loadState();
      draw();
    });
    const skipBtn = el("button", "Ignorer", "btn btn-secondary btn-sm");
    skipBtn.type = "button";
    skipBtn.addEventListener("click", async () => {
      await ext.storage.session.remove("pendingSave");
      pendingSave = null;
      renderPanesOnly();
    });
    bar.append(saveBtn, skipBtn);
    banner.append(bar);
    right.append(banner);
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
      createKind = "identity";
      rightMode = "create";
      selectedId = null;
      renderPanesOnly();
    });
    const newLoginBtn = el("button", "+ Nouvel identifiant", "btn btn-secondary btn-sm");
    newLoginBtn.type = "button";
    newLoginBtn.addEventListener("click", () => {
      createKind = "login";
      rightMode = "create";
      selectedId = null;
      renderPanesOnly();
    });
    actions.append(newIdentityBtn, newLoginBtn);
    box.append(actions);
    right.append(box);
    return;
  }

  const item = selectedDetail;
  const isAutofillOnly = Boolean(item.autofill_only || statusState.browserAutofillOnly);

  if (editMode) {
    renderEditItemPane(right, item);
    return;
  }

  const head = el("div", "", "detail-head");
  const avatarText = item.kind === "card" ? "💳" : item.kind === "identity" ? "🪪" : initials(item.title);
  head.append(el("div", avatarText, `row-avatar ${item.kind || ""}`));
  const meta = el("div", "", "detail-meta");
  meta.append(
    el("h2", `${item.favorite ? "★ " : ""}${item.title || "Sans titre"}`, "detail-title"),
    el(
      "p",
      item.kind === "card" ? "Carte bancaire" : item.kind === "identity" ? "Identité" : item.urls?.[0] || "Connexion",
      "detail-sub",
    ),
  );
  head.append(meta);

  // Action bar with "Remplir automatiquement" + ⋮ menu (1Password style)
  const actionsBar = el("div", "", "detail-actions detail-topbar");
  if (pageInfo.url && (!item.kind || item.kind === "login" || item.kind === "card" || item.kind === "identity")) {
    const fillBtn = el("button", "Remplir automatiquement", "btn btn-outline-accent");
    fillBtn.type = "button";
    fillBtn.style.flex = "1";
    fillBtn.addEventListener("click", async () => {
      const res = await send({ cmd: "fill-tab", itemId: item.id, kind: item.kind || "login" });
      if (res && res.ok === false) showToast(res.error || "Remplissage impossible");
      else window.close();
    });
    actionsBar.append(fillBtn);
  }

  if (!isAutofillOnly) {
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
    actionsBar.append(menuWrap);
  }
  right.append(actionsBar, head);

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

  const card = el("div", "", "field-card");
  if (item.username) appendFieldRow(card, "Nom d'utilisateur", item.username);
  if (isAutofillOnly && (item.has_password || item.kind === "login")) {
    const row = el("div", "", "field-row");
    const info = el("div", "", "field-info");
    info.append(
      el("span", "Mot de passe", "field-label"),
      el("div", "•••••••••••• (Remplissage seul)", "field-value mono"),
    );
    row.append(info);
    card.append(row);
  } else if (item.password) {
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
        const res = await send({ cmd: "fill-totp-tab", code: item.totp });
        if (res && res.filled) {
          window.close();
        } else {
          await copyText(item.totp, "Code 2FA");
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
  if (Array.isArray(item.custom_fields)) {
    for (const field of item.custom_fields) {
      if (!field.value) continue;
      if (field.kind === "recovery_codes") {
        recoveryEntries = detect.parseRecoveryCodes(field.value);
        continue;
      }
      const isSecret = field.kind === "password" || /cvv|cvc|pin|vérification|secret/i.test(field.name);
      appendFieldRow(card, field.name, field.value, {
        secret: isSecret,
        mono: isSecret || /numéro|numero|number/i.test(field.name),
        fieldKey: `${field.section}:${field.name}`,
      });
    }
  }
  if (card.childElementCount > 0) right.append(card);

  if (Array.isArray(item.urls) && item.urls.length > 0) {
    const urlCard = el("div", "", "field-card");
    for (const url of item.urls) {
      const row = el("div", "", "field-row");
      const info = el("div", "", "field-info");
      info.append(el("div", "Site web", "field-label"));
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
      urlCard.append(row);
    }
    right.append(urlCard);
  }

  if (recoveryEntries.length > 0 || showRecoverySetup) {
    renderRecoveryCodesCard(right, item, recoveryEntries);
  }

  if ((!item.kind || item.kind === "login") && (!item.totp || showTotpSetup)) {
    renderTotpSetupSection(right, item);
  }

  if (item.notes) {
    const notesCard = el("div", "", "field-card");
    appendFieldRow(notesCard, "Notes", item.notes);
    right.append(notesCard);
  }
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
  let filled = false;
  if (res.totp && pageInfo.url) {
    const fillRes = await send({ cmd: "fill-totp-tab", code: res.totp });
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
    addDivider();
    if (pageInfo.url) {
      addMenuItem("⊞", "Scanner le code QR de l'authentification à deux facteurs", async () => {
        const scanRes = await send({ cmd: "scan-qr-tab" });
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
        const scanRes = await send({ cmd: "scan-recovery-tab" });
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
        const res = await send({ cmd: "scan-recovery-tab" });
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
    toggleUsed.className = "recovery-used-btn";
    toggleUsed.textContent = entry.used ? "↺" : "✓";
    toggleUsed.title = entry.used ? "Marquer comme disponible" : "Marquer comme utilisé";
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

function renderEditItemPane(right, item) {
  const head = el("div", "", "detail-actions");
  head.append(el("strong", "Modifier l'élément"));
  const cancelBtn = el("button", "Annuler", "btn btn-secondary btn-sm");
  cancelBtn.type = "button";
  cancelBtn.style.marginLeft = "auto";
  cancelBtn.addEventListener("click", () => {
    editMode = false;
    renderPanesOnly();
  });
  head.append(cancelBtn);
  right.append(head);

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
    wrap.append(inp);
    form.append(wrap);
  }

  addField("title", "Titre", item.title || "");
  if (!item.kind || item.kind === "login") {
    addField("url", "Site web", item.urls?.[0] || "", "url");
    addField("username", "Nom d'utilisateur", item.username || "");
    addField("password", "Mot de passe", item.password || "");
    addField("totp", "Clé 2FA (Base32 ou otpauth://)", item.totp_uri || "");
  }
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
      const scanRes = await send({ cmd: "scan-qr-tab" });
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
    renderPanesOnly();
  });
  head.append(kindSel);
  right.append(head);

  const form = document.createElement("form");
  form.className = "form-stack";
  const inputs = {};

  function addInput(key, label, value = "", type = "text", placeholder = "") {
    const wrap = el("div", "", "form-field");
    wrap.append(el("label", label));
    const inp = document.createElement("input");
    inp.type = type;
    inp.className = "text-input";
    inp.value = value;
    inp.placeholder = placeholder;
    inputs[key] = inp;
    wrap.append(inp);
    form.append(wrap);
  }

  if (createKind === "login") {
    addInput("title", "Titre", pageInfo.domain || "", "text", "Ex. MonSite");
    addInput("url", "Adresse du site", pageInfo.url || "", "url", "https://exemple.fr");
    addInput("username", "Identifiant / e-mail", "", "text", "nom@exemple.fr");
    addInput("password", "Mot de passe", generatedPassword, "text");
    addInput("totp", "Clé 2FA (optionnel : Base32 ou otpauth://)", "", "text", "Ex. JBSW Y3DP EHPK 3PXP");
    if (pageInfo.url) {
      const scanCreateBtn = el("button", "Scanner le QR 2FA de la page", "btn btn-secondary btn-sm");
      scanCreateBtn.type = "button";
      scanCreateBtn.addEventListener("click", async () => {
        const scanRes = await send({ cmd: "scan-qr-tab" });
        if (scanRes && scanRes.ok && scanRes.otp?.uri) {
          inputs.totp.value = scanRes.otp.uri;
          if (!inputs.username.value.trim() && scanRes.otp.account) {
            inputs.username.value = scanRes.otp.account;
          }
          if (!inputs.title.value.trim() && scanRes.otp.issuer) {
            inputs.title.value = scanRes.otp.issuer;
          }
          showToast("QR code 2FA détecté");
        } else {
          showToast(scanRes?.error || "Aucun QR code 2FA détecté");
        }
      });
      form.append(scanCreateBtn);
    }
  } else if (createKind === "identity") {
    addInput("title", "Nom de la fiche", "", "text", "Ex. Identité personnelle");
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

  const submit = el("button", "Enregistrer dans LocalVault", "btn");
  submit.type = "submit";
  form.append(submit);

  form.addEventListener("submit", async (event) => {
    event.preventDefault();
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
          showToast("Clé 2FA invalide (Base32 ou otpauth://)");
          return;
        }
        totpUri = normalized;
      }
      payload = {
        cmd: "save",
        kind: "login",
        title: inputs.title.value.trim() || pageInfo.domain || "Site",
        url: inputs.url.value.trim(),
        username: inputs.username.value.trim(),
        password: inputs.password.value,
        totpUri,
      };
    } else if (createKind === "identity") {
      payload = {
        cmd: "save",
        kind: "identity",
        title: inputs.title.value.trim() || `${inputs.firstName.value} ${inputs.lastName.value}`.trim() || "Identité",
        customFields: [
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
        title: inputs.title.value.trim() || "Carte bancaire",
        customFields: [
          { name: "Nom du titulaire de la carte", value: inputs.holder.value.trim(), kind: "text", section: "" },
          { name: "Numéro", value: inputs.number.value.trim(), kind: "text", section: "" },
          { name: "Date d'expiration", value: inputs.expiry.value.trim(), kind: "text", section: "" },
          { name: "N° de vérification", value: inputs.cvv.value.trim(), kind: "password", section: "" },
        ],
      };
    }
    const res = await send(payload);
    if (res && res.ok !== false) {
      if (res.totp && pageInfo.url) {
        await send({ cmd: "fill-totp-tab", code: res.totp });
      }
      showToast("Enregistré dans LocalVault");
      rightMode = "detail";
      await loadState();
      const savedId = res.item_id || (typeof res.id === "string" ? res.id : null);
      if (savedId) await selectItem(savedId, false);
      draw();
    } else {
      showToast(res?.error || "Échec de l'enregistrement");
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
  unlockWatchTimer = setInterval(async () => {
    if (statusState.unlocked || unlockBusy || statusState.loading) return;
    try {
      const next = await send({ cmd: "status" });
      if (next && next.unlocked) {
        stopUnlockWatch();
        await loadState();
        draw();
      } else if (next && statusState.offline && !next.offline) {
        await loadState();
        draw();
        maybeAutoTriggerTouchId();
      }
    } catch {
      // Silent background poll
    }
  }, 1500);
}

async function triggerTouchIdUnlock() {
  if (unlockBusy || statusState.unlocked) return;
  unlockBusy = true;
  unlockBusyLabel = "touch";
  unlockError = "";
  draw();
  const res = await send({ cmd: "unlock_touch_id" });
  if (res && res.ok && res.unlocked) {
    stopUnlockWatch();
    await loadState();
    draw();
  } else {
    unlockBusy = false;
    unlockBusyLabel = "";
    showMasterForm = true;
    const msg = (res && res.error) || "";
    unlockError = msg && !/annul/i.test(msg) ? msg : "";
    draw();
  }
}

function maybeAutoTriggerTouchId() {
  if (
    autoTouchTriggered ||
    statusState.unlocked ||
    statusState.offline ||
    statusState.hostMissing ||
    statusState.loading ||
    !statusState.exists ||
    !statusState.touchIdAvailable
  ) {
    return;
  }
  autoTouchTriggered = true;
  triggerTouchIdUnlock();
}

function renderOffline(container) {
  const wrap = el("div", "", "offline-wrap");
  const card = el("div", "", "offline-card");

  const brandIcon = document.createElement("img");
  brandIcon.src = "icons/icon-128.png";
  brandIcon.alt = "LocalVault";
  brandIcon.className = "unlock-logo";
  card.append(brandIcon);

  if (statusState.loading) {
    card.append(
      el("h2", "Connexion à LocalVault…"),
      el(
        "p",
        statusState.pendingApproval
          ? "Si LocalVault demande une autorisation en haut de la fenêtre sur votre Mac, cliquez sur « Autoriser ». La connexion se fera automatiquement."
          : "Liaison avec LocalVault sur votre Mac…",
        "note",
      ),
    );
  } else if (statusState.hostMissing) {
    card.append(
      el("h2", "Hôte natif non configuré"),
      el(
        "p",
        "Dans LocalVault sur votre Mac : Réglages > Navigateur > collez cet identifiant puis cliquez sur Installer l'hôte Chrome.",
        "note",
      ),
      el("div", ext.runtime.id, "gen-box"),
    );
    const copyId = el("button", "Copier l'identifiant d'extension", "btn");
    copyId.type = "button";
    copyId.addEventListener("click", () => copyText(ext.runtime.id, "Identifiant"));
    card.append(copyId);
  } else if (statusState.offline) {
    card.append(
      el("h2", "LocalVault n'est pas ouvert"),
      el(
        "p",
        "Ouvrez LocalVault sur votre Mac : l'extension se connectera automatiquement dès le lancement.",
        "note",
      ),
    );
  } else {
    card.append(
      el("h2", "Déverrouiller LocalVault"),
      el(
        "p",
        statusState.exists
          ? unlockBusy && unlockBusyLabel === "touch"
            ? "Utilisez Touch ID ou le mot de passe de votre Mac…"
            : statusState.touchIdAvailable
              ? "Utilisez Touch ID, le mot de passe Mac ou votre mot de passe maître."
              : statusState.touchIdReason || "Saisissez votre mot de passe maître."
          : "Aucun coffre configuré sur ce Mac. Ouvrez LocalVault pour créer votre coffre.",
        "note",
      ),
    );

    if (statusState.exists && statusState.touchIdAvailable) {
      const touchBtn = el(
        "button",
        unlockBusy && unlockBusyLabel === "touch"
          ? "En attente de Touch ID…"
          : "Déverrouiller avec Touch ID",
        "btn",
      );
      touchBtn.type = "button";
      touchBtn.disabled = unlockBusy;
      touchBtn.addEventListener("click", () => {
        triggerTouchIdUnlock();
      });
      card.append(touchBtn);
    }

    if (statusState.exists && (!statusState.touchIdAvailable || showMasterForm)) {
      if (statusState.touchIdAvailable) {
        card.append(el("div", "ou mot de passe maître", "unlock-divider"));
      }
      const form = document.createElement("form");
      form.className = "unlock-form";

      const row = el("div", "", "unlock-input-row");
      const pwInput = document.createElement("input");
      pwInput.type = unlockShowPassword ? "text" : "password";
      pwInput.className = "input";
      pwInput.placeholder = "Mot de passe maître";
      pwInput.autocomplete = "current-password";
      pwInput.disabled = unlockBusy;

      const eyeBtn = el("button", unlockShowPassword ? "Masquer" : "Voir", "btn btn-secondary");
      eyeBtn.type = "button";
      eyeBtn.disabled = unlockBusy;
      eyeBtn.addEventListener("click", () => {
        unlockShowPassword = !unlockShowPassword;
        pwInput.type = unlockShowPassword ? "text" : "password";
        eyeBtn.textContent = unlockShowPassword ? "Masquer" : "Voir";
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
        statusState.touchIdAvailable ? "btn btn-secondary" : "btn",
      );
      submitBtn.type = "submit";
      submitBtn.disabled = unlockBusy;
      form.append(submitBtn);

      form.addEventListener("submit", async (event) => {
        event.preventDefault();
        const password = pwInput.value;
        if (!password) {
          unlockError = "Saisissez votre mot de passe maître.";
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
          unlockError = (res && res.error) || "Mot de passe maître incorrect.";
          draw();
        }
      });

      card.append(form);
      if (!unlockBusy) {
        requestAnimationFrame(() => pwInput.focus());
      }
    } else if (statusState.exists && statusState.touchIdAvailable) {
      if (unlockError) {
        card.append(el("p", unlockError, "unlock-error"));
      }
      const toggleMaster = el("button", "Utiliser le mot de passe maître", "btn btn-secondary");
      toggleMaster.type = "button";
      toggleMaster.disabled = unlockBusy;
      toggleMaster.addEventListener("click", () => {
        showMasterForm = true;
        draw();
      });
      card.append(toggleMaster);
    }

    const openAppBtn = el("button", "Ouvrir LocalVault", "unlock-link");
    openAppBtn.type = "button";
    openAppBtn.addEventListener("click", async () => {
      await send({ cmd: "focus_desktop" });
    });
    card.append(openAppBtn);
  }

  wrap.append(card);
  container.append(wrap);
}

function renderPanesOnly() {
  const left = document.querySelector("#left-pane");
  const right = document.querySelector("#right-pane");
  if (!left || !right) return;
  renderLeftPane(left);
  right.replaceChildren();
  if (rightMode === "generator") renderGeneratorPane(right);
  else if (rightMode === "create") renderCreatePane(right);
  else renderDetailPane(right);
}

function draw() {
  if (!root) return;
  root.replaceChildren();
  root.append(renderTopbar());

  if (!statusState.unlocked) {
    renderOffline(root);
    return;
  }

  const split = el("div", "", "split");
  const left = el("aside", "", "left-pane");
  left.id = "left-pane";
  const right = el("section", "", "right-pane");
  right.id = "right-pane";
  split.append(left, right);
  root.append(split);
  renderPanesOnly();
}

draw();
loadState()
  .then(() => {
    draw();
    maybeAutoTriggerTouchId();
  })
  .catch((err) => {
    statusState.loading = false;
    statusState.offline = true;
    statusState.error = String(err && err.message ? err.message : err);
    draw();
  });
document.addEventListener("click", () => {
  if (showMenu) {
    showMenu = false;
    renderPanesOnly();
  }
});
