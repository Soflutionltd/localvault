const root = document.querySelector("#app");

let activeTab = "site";
let searchQuery = "";
let statusState = { ok: false, unlocked: false, hostMissing: false, offline: false, error: "" };
let pageInfo = { url: "", domain: "", title: "" };
let siteMatches = [];
let allItems = [];
let searchResults = [];
let pendingSave = null;
let autosubmitEnabled = true;

let genLength = 20;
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
  return chrome.runtime.sendMessage(message);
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

function generatePassword(length, useDigits, useSymbols) {
  const lower = "abcdefghijkmnopqrstuvwxyz";
  const upper = "ABCDEFGHJKLMNPQRSTUVWXYZ";
  const digits = "23456789";
  const symbols = "!@#$%&*+-=?_";

  let alphabet = lower + upper;
  const required = [lower, upper];
  if (useDigits) {
    alphabet += digits;
    required.push(digits);
  }
  if (useSymbols) {
    alphabet += symbols;
    required.push(symbols);
  }

  function pick(chars) {
    const max = Math.floor(256 / chars.length) * chars.length;
    const buf = new Uint8Array(1);
    while (true) {
      crypto.getRandomValues(buf);
      if (buf[0] < max) return chars[buf[0] % chars.length];
    }
  }

  const out = required.map(pick);
  while (out.length < length) out.push(pick(alphabet));
  for (let i = out.length - 1; i > 0; i -= 1) {
    const max = Math.floor(256 / (i + 1)) * (i + 1);
    const buf = new Uint8Array(1);
    let j = 0;
    while (true) {
      crypto.getRandomValues(buf);
      if (buf[0] < max) {
        j = buf[0] % (i + 1);
        break;
      }
    }
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out.join("");
}

async function copyText(value, label) {
  if (!value) return;
  await navigator.clipboard.writeText(value);
  showToast(`${label} copié`);
}

async function loadState() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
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

  const stored = pageInfo.domain
    ? await chrome.storage.local.get(`autosubmit:${pageInfo.domain}`)
    : {};
  autosubmitEnabled = pageInfo.domain ? stored[`autosubmit:${pageInfo.domain}`] !== false : true;
  const session = await chrome.storage.session.get("pendingSave");
  pendingSave = session.pendingSave || null;

  const status = await send({ cmd: "status" });
  statusState = {
    ok: Boolean(status && status.ok !== false && status.unlocked),
    unlocked: Boolean(status && status.unlocked),
    hostMissing: Boolean(status && status.hostMissing),
    offline: Boolean(status && status.offline),
    error: status && status.error ? status.error : "",
  };

  if (statusState.unlocked) {
    if (pageInfo.url) {
      const matchRes = await send({ cmd: "matches", url: pageInfo.url });
      siteMatches = matchRes && Array.isArray(matchRes.matches) ? matchRes.matches : [];
    } else {
      siteMatches = [];
    }
    const itemsRes = await send({ cmd: "list_items" });
    allItems = itemsRes && Array.isArray(itemsRes.items) ? itemsRes.items : [];
  } else {
    siteMatches = [];
    allItems = [];
  }

  if (!generatedPassword) {
    generatedPassword = generatePassword(genLength, genDigits, genSymbols);
  }
}

function renderItemCard(match, allowFill) {
  const card = el("div", "", "card");
  const head = el("div", "", "item-head");
  const meta = el("div", "", "item-meta");
  meta.append(
    el("div", match.title || "Sans titre", "item-title"),
    el("div", match.username || "Sans identifiant", "item-sub"),
  );
  head.append(el("div", initials(match.title), "avatar"), meta);
  card.append(head);

  const actions = el("div", "", "actions");

  if (allowFill && pageInfo.url) {
    const fillBtn = el("button", "Remplir", "btn");
    fillBtn.type = "button";
    fillBtn.addEventListener("click", async () => {
      const res = await send({ cmd: "fill-tab", itemId: match.id });
      if (res && res.ok === false) {
        showToast(res.error || "Remplissage impossible");
      } else {
        window.close();
      }
    });
    actions.append(fillBtn);
  }

  if (match.username) {
    const userBtn = el("button", "Identifiant", "btn btn-secondary");
    userBtn.type = "button";
    userBtn.addEventListener("click", () => copyText(match.username, "Identifiant"));
    actions.append(userBtn);
  }

  const passBtn = el("button", "Mot de passe", "btn btn-secondary");
  passBtn.type = "button";
  passBtn.addEventListener("click", async () => {
    const item = await send({ cmd: "reveal", itemId: match.id });
    if (item && item.password) {
      await copyText(item.password, "Mot de passe");
    } else {
      showToast("Aucun mot de passe");
    }
  });
  actions.append(passBtn);

  if (match.has_totp) {
    const totpBtn = el("button", "Code 2FA", "btn btn-secondary");
    totpBtn.type = "button";
    totpBtn.addEventListener("click", async () => {
      const res = await send({ cmd: "totp", itemId: match.id });
      if (res && res.code) {
        await copyText(res.code, `Code 2FA (${res.seconds_remaining}s)`);
      } else {
        showToast("Code 2FA indisponible");
      }
    });
    actions.append(totpBtn);
  }

  card.append(actions);
  return card;
}

function renderOfflineBody(body) {
  const card = el("div", "", "card");
  if (statusState.hostMissing) {
    card.append(
      el("p", "Hôte natif non configuré", "banner-title"),
      el(
        "p",
        "Dans LocalVault sur votre Mac : menu LocalVault ▾ > Extension Chrome > collez cet identifiant puis cliquez sur Installer l'hôte Chrome.",
        "note",
      ),
      el("div", chrome.runtime.id, "gen-output mono"),
    );
    const copyId = el("button", "Copier l'identifiant d'extension", "btn");
    copyId.type = "button";
    copyId.addEventListener("click", () => copyText(chrome.runtime.id, "Identifiant"));
    card.append(copyId);
  } else {
    card.append(
      el("p", statusState.offline ? "LocalVault n'est pas ouvert" : "Coffre verrouillé", "banner-title"),
      el(
        "p",
        statusState.offline
          ? "Ouvrez LocalVault sur votre Mac pour remplir vos mots de passe automatiquement."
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
  body.append(card);
}

function renderSiteTab(body) {
  if (pendingSave && pendingSave.url) {
    const banner = el("div", "", "card");
    banner.append(
      el("p", `Enregistrer ${pendingSave.title || "ce compte"} ?`, "banner-title"),
      el("p", pendingSave.username || pendingSave.url, "note"),
    );
    const actions = el("div", "", "actions");
    const saveBtn = el("button", "Enregistrer dans LocalVault", "btn");
    saveBtn.type = "button";
    saveBtn.addEventListener("click", async () => {
      await send({ cmd: "save", ...pendingSave });
      await chrome.storage.session.remove("pendingSave");
      pendingSave = null;
      showToast("Enregistré dans Personnel");
      await loadState();
      draw();
    });
    const dismissBtn = el("button", "Ignorer", "btn btn-secondary");
    dismissBtn.type = "button";
    dismissBtn.addEventListener("click", async () => {
      await chrome.storage.session.remove("pendingSave");
      pendingSave = null;
      draw();
    });
    actions.append(saveBtn, dismissBtn);
    banner.append(actions);
    body.append(banner);
  }

  if (siteMatches.length) {
    for (const match of siteMatches) {
      body.append(renderItemCard(match, true));
    }
  } else {
    const empty = el("div", "", "card");
    empty.append(
      el(
        "p",
        pageInfo.domain
          ? `Aucun identifiant enregistré pour ${pageInfo.domain}.`
          : "Ouvrez un site web pour voir les suggestions automatiques.",
        "note",
      ),
    );
    body.append(empty);
  }

  if (pageInfo.domain) {
    const settingsCard = el("div", "", "card");
    const label = el("label", "", "check-row");
    const toggle = document.createElement("input");
    toggle.type = "checkbox";
    toggle.checked = autosubmitEnabled;
    toggle.addEventListener("change", () => {
      autosubmitEnabled = toggle.checked;
      chrome.runtime.sendMessage({
        cmd: "set-autosubmit",
        domain: pageInfo.domain,
        enabled: toggle.checked,
      });
    });
    label.append(el("span", "Valider automatiquement « Suivant »"), toggle);
    settingsCard.append(
      label,
      el("p", "Raccourci rapide sur cette page : ⌘⇧L", "note"),
    );
    body.append(settingsCard);
  }
}

function renderVaultsTab(body) {
  const list = searchQuery.trim() ? searchResults : allItems.slice(0, 40);
  if (!list.length) {
    const empty = el("div", "", "card");
    empty.append(
      el(
        "p",
        searchQuery.trim()
          ? `Aucun résultat pour « ${searchQuery.trim()} ».`
          : "Aucun élément dans vos coffres.",
        "note",
      ),
    );
    body.append(empty);
    return;
  }
  for (const item of list) {
    body.append(renderItemCard(item, true));
  }
}

function renderGeneratorTab(body) {
  const card = el("div", "", "card");
  card.append(el("div", generatedPassword, "gen-output"));

  const lenRow = el("div", "", "range-row");
  const lenText = el("span", `Longueur : ${genLength}`);
  const range = document.createElement("input");
  range.type = "range";
  range.min = "12";
  range.max = "48";
  range.value = String(genLength);
  range.addEventListener("input", () => {
    genLength = Number(range.value);
    lenText.textContent = `Longueur : ${genLength}`;
    generatedPassword = generatePassword(genLength, genDigits, genSymbols);
    draw();
  });
  lenRow.append(lenText, range);

  const digitsRow = el("label", "", "check-row");
  const digitsCheck = document.createElement("input");
  digitsCheck.type = "checkbox";
  digitsCheck.checked = genDigits;
  digitsCheck.addEventListener("change", () => {
    genDigits = digitsCheck.checked;
    generatedPassword = generatePassword(genLength, genDigits, genSymbols);
    draw();
  });
  digitsRow.append(el("span", "Chiffres (0-9)"), digitsCheck);

  const symbolsRow = el("label", "", "check-row");
  const symbolsCheck = document.createElement("input");
  symbolsCheck.type = "checkbox";
  symbolsCheck.checked = genSymbols;
  symbolsCheck.addEventListener("change", () => {
    genSymbols = symbolsCheck.checked;
    generatedPassword = generatePassword(genLength, genDigits, genSymbols);
    draw();
  });
  symbolsRow.append(el("span", "Symboles (!@#…)"), symbolsCheck);

  const actions = el("div", "", "actions");
  const copyBtn = el("button", "Copier", "btn");
  copyBtn.type = "button";
  copyBtn.addEventListener("click", () => copyText(generatedPassword, "Mot de passe"));

  const fillBtn = el("button", "Remplir sur la page", "btn btn-secondary");
  fillBtn.type = "button";
  fillBtn.addEventListener("click", async () => {
    const res = await send({ cmd: "fill-tab", passwordOverride: generatedPassword });
    if (res && res.ok === false) {
      showToast(res.error || "Aucun champ mot de passe");
    } else {
      showToast("Mot de passe inséré");
      window.close();
    }
  });

  const regenBtn = el("button", "Nouveau", "btn btn-secondary");
  regenBtn.type = "button";
  regenBtn.addEventListener("click", () => {
    generatedPassword = generatePassword(genLength, genDigits, genSymbols);
    draw();
  });

  actions.append(copyBtn, fillBtn, regenBtn);
  card.append(lenRow, digitsRow, symbolsRow, actions);
  body.append(card);
}

function draw() {
  if (!root) return;
  root.replaceChildren();

  /* Topbar */
  const topbar = el("header", "", "topbar");
  const brand = el("div", "", "brand");
  const img = document.createElement("img");
  img.src = "icons/icon-32.png";
  img.alt = "";
  brand.append(img, el("span", "LocalVault"));

  const pillText = statusState.unlocked
    ? "Déverrouillé"
    : statusState.hostMissing
      ? "Configuration"
      : statusState.offline
        ? "Hors ligne"
        : "Verrouillé";
  const pill = el("span", pillText, `pill ${statusState.unlocked ? "ok" : "warn"}`);
  topbar.append(brand, pill);
  root.append(topbar);

  if (statusState.unlocked) {
    /* Search bar */
    const searchWrap = el("div", "", "search-wrap");
    const searchInput = document.createElement("input");
    searchInput.type = "search";
    searchInput.className = "search-input";
    searchInput.placeholder = "Rechercher dans tous vos coffres…";
    searchInput.value = searchQuery;
    searchInput.addEventListener("input", async () => {
      searchQuery = searchInput.value;
      if (searchQuery.trim()) {
        activeTab = "vaults";
        const res = await send({ cmd: "search", query: searchQuery.trim() });
        searchResults = res && Array.isArray(res.items) ? res.items : [];
      } else {
        searchResults = [];
      }
      renderBodyOnly();
    });
    searchWrap.append(searchInput);
    root.append(searchWrap);

    /* Tabs */
    const tabs = el("nav", "", "tabs");
    const tabDefs = [
      { id: "site", label: siteMatches.length ? `Ce site (${siteMatches.length})` : "Ce site" },
      { id: "vaults", label: "Coffres" },
      { id: "generator", label: "Générateur" },
    ];
    for (const def of tabDefs) {
      const btn = el("button", def.label, `tab${activeTab === def.id ? " active" : ""}`);
      btn.type = "button";
      btn.addEventListener("click", () => {
        activeTab = def.id;
        draw();
      });
      tabs.append(btn);
    }
    root.append(tabs);
  }

  const body = el("main", "", "body");
  body.id = "popup-body";
  root.append(body);
  renderBodyOnly();
}

function renderBodyOnly() {
  const body = document.querySelector("#popup-body");
  if (!body) return;
  body.replaceChildren();
  if (!statusState.unlocked) {
    renderOfflineBody(body);
    return;
  }
  if (activeTab === "site") {
    renderSiteTab(body);
  } else if (activeTab === "vaults") {
    renderVaultsTab(body);
  } else {
    renderGeneratorTab(body);
  }
}

loadState().then(() => draw());
