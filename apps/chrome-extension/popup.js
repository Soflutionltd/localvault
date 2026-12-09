const ext = globalThis.browser || globalThis.chrome;
const detect = globalThis.LocalVaultDetect;
const root = document.querySelector("#app");

let statusState = { ok: false, unlocked: false, hostMissing: false, offline: false, error: "" };
let pageInfo = { url: "", domain: "", title: "" };
let siteMatches = [];
let allItems = [];
let identities = [];
let cards = [];
let searchResults = [];
let pendingSave = null;

let searchQuery = "";
let listFilter = "suggestions"; // suggestions | all | favorites | identities | cards
let rightMode = "detail"; // detail | generator | create
let selectedId = null;
let selectedDetail = null;
let revealedFields = new Set();
let showTotpSetup = false;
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

  const status = await send({ cmd: "status" });
  statusState = {
    ok: Boolean(status && status.ok !== false && status.unlocked),
    unlocked: Boolean(status && status.unlocked),
    hostMissing: Boolean(status && status.hostMissing),
    offline: Boolean(status && status.offline),
    error: status && status.error ? status.error : "",
  };

  if (statusState.unlocked) {
    const [matchRes, itemsRes, profilesRes] = await Promise.all([
      pageInfo.url ? send({ cmd: "matches", url: pageInfo.url }) : Promise.resolve({ matches: [] }),
      send({ cmd: "list_items" }),
      send({ cmd: "autofill_profiles" }),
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

  if (rightMode === "detail" && statusState.unlocked) {
    const first = siteMatches[0] || identities[0] || cards[0] || allItems[0];
    if (first) {
      await selectItem(first.id, false);
    } else {
      rightMode = "generator";
    }
  }
}

async function selectItem(itemId, redraw = true) {
  selectedId = itemId;
  rightMode = "detail";
  revealedFields = new Set();
  showTotpSetup = false;
  const detail = await send({ cmd: "reveal", itemId });
  selectedDetail =
    detail && detail.ok !== false
      ? { ...detail, id: detail.item_id || itemId }
      : null;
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

  // Default "suggestions": site matches + identities + cards
  const out = [];
  for (const m of siteMatches) {
    out.push({ id: m.id, kind: "login", title: m.title, subtitle: m.username || pageInfo.domain });
  }
  for (const id of identities.slice(0, 6)) {
    out.push({ id: id.id, kind: "identity", title: id.title, subtitle: id.subtitle || "Identité" });
  }
  for (const c of cards.slice(0, 6)) {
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
  const select = document.createElement("select");
  select.className = "filter-select";
  const opts = [
    ["suggestions", `Suggestions (${siteMatches.length + identities.length + cards.length})`],
    ["all", `Tous les éléments (${allItems.length})`],
    ["favorites", "Favoris"],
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
    searchQuery = "";
    renderPanesOnly();
  });
  filterBar.append(select);
  left.append(filterBar);

  const scroll = el("div", "", "list-scroll");

  // Pinned smart generator action row (1Password style)
  const genRow = el("button", "", `list-row${rightMode === "generator" ? " selected" : ""}`);
  genRow.type = "button";
  genRow.append(el("div", "🔑", "row-avatar gen"));
  const genMeta = el("div", "", "row-meta");
  genMeta.append(
    el("div", "Générer un mot de passe", "row-title"),
    el("div", pageInfo.domain || "Mot de passe fort local", "row-sub"),
  );
  genRow.append(genMeta);
  genRow.addEventListener("click", () => {
    rightMode = "generator";
    selectedId = null;
    renderPanesOnly();
  });
  scroll.append(genRow);

  const items = getVisibleList();
  if (!items.length) {
    scroll.append(el("p", "Aucun élément correspondant.", "note"));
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
    renderGeneratorPane(right);
    return;
  }

  const item = selectedDetail;
  const head = el("div", "", "detail-head");
  const avatarText = item.kind === "card" ? "💳" : item.kind === "identity" ? "🪪" : initials(item.title);
  head.append(el("div", avatarText, `row-avatar ${item.kind || ""}`));
  const meta = el("div", "");
  meta.append(
    el("h2", item.title || "Sans titre", "detail-title"),
    el(
      "p",
      item.kind === "card" ? "Carte bancaire" : item.kind === "identity" ? "Identité" : item.urls?.[0] || "Connexion",
      "detail-sub",
    ),
  );
  head.append(meta);
  right.append(head);

  if (pageInfo.url && (item.kind === "login" || item.kind === "card" || item.kind === "identity")) {
    const actions = el("div", "", "detail-actions");
    const fillBtn = el("button", "Remplir sur cette page", "btn");
    fillBtn.type = "button";
    fillBtn.style.flex = "1";
    fillBtn.addEventListener("click", async () => {
      const res = await send({ cmd: "fill-tab", itemId: item.id, kind: item.kind });
      if (res && res.ok === false) showToast(res.error || "Remplissage impossible");
      else window.close();
    });
    actions.append(fillBtn);
    right.append(actions);
  }

  const card = el("div", "", "field-card");
  if (item.username) appendFieldRow(card, "Identifiant", item.username);
  if (item.password) appendFieldRow(card, "Mot de passe", item.password, { secret: true, mono: true });
  if (item.totp) {
    const row = el("div", "", "field-row");
    const info = el("div", "", "field-info");
    info.append(
      el("div", `Code 2FA (${item.totp_seconds || 30}s)`, "field-label"),
      el("div", item.totp, "totp-code"),
    );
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
  if (Array.isArray(item.custom_fields)) {
    for (const field of item.custom_fields) {
      if (!field.value) continue;
      const isSecret = field.kind === "password" || /cvv|cvc|pin|vérification|secret/i.test(field.name);
      appendFieldRow(card, field.name, field.value, {
        secret: isSecret,
        mono: isSecret || /numéro|numero|number/i.test(field.name),
        fieldKey: `${field.section}:${field.name}`,
      });
    }
  }
  if (card.childElementCount > 0) right.append(card);

  if ((!item.kind || item.kind === "login") && !item.totp) {
    renderTotpSetupSection(right, item);
  }

  if (item.notes) {
    const notesCard = el("div", "", "field-card");
    appendFieldRow(notesCard, "Notes", item.notes);
    right.append(notesCard);
  }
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

  async function saveTotpUri(rawValue) {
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
      totpUri: normalized.uri,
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

  if (pageInfo.url) {
    const scanBtn = el("button", "Scanner le QR code sur cette page", "btn btn-secondary");
    scanBtn.type = "button";
    scanBtn.addEventListener("click", async () => {
      scanBtn.disabled = true;
      const scanRes = await send({ cmd: "scan-qr-tab" });
      scanBtn.disabled = false;
      if (scanRes && scanRes.ok && scanRes.otp?.uri) {
        secretInput.value = scanRes.otp.uri;
        await saveTotpUri(scanRes.otp.uri);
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
    await saveTotpUri(secretInput.value);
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
        totpUri = normalized.uri;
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

function renderOffline(container) {
  const wrap = el("div", "", "offline-wrap");
  const card = el("div", "", "offline-card");
  if (statusState.hostMissing) {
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
  } else {
    card.append(
      el("h2", statusState.offline ? "LocalVault n'est pas ouvert" : "LocalVault est verrouillé"),
      el(
        "p",
        statusState.offline
          ? "Ouvrez LocalVault sur votre Mac pour connecter automatiquement cette extension."
          : "Déverrouillez LocalVault avec Touch ID ou votre mot de passe maître sur votre Mac.",
        "note",
      ),
    );
  }
  const retry = el("button", "Actualiser", "btn btn-secondary");
  retry.type = "button";
  retry.addEventListener("click", async () => {
    await loadState();
    draw();
  });
  card.append(retry);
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

loadState().then(() => draw());
