// @ts-check

const app = document.querySelector("#app");
/** @type {string} */
let selectedVault = "";
/** @type {string} */
let selectedItem = "";
/** @type {"item" | "editor" | "share" | "wifi" | "chrome" | "generator" | "import"} */
let activeView = "item";
/** @type {any} */
let editingItem = null;
/** @type {string} */
let searchQuery = "";
/** @type {boolean} */
let showNewVault = false;
/** @type {number | undefined} */
let totpTimer;
/** @type {number | undefined} */
let toastTimer;

/** @param {Record<string, unknown>} command */
async function api(command) {
  const tauri = /** @type {any} */ (window).__TAURI__;
  if (!tauri?.core?.invoke) {
    throw new Error("Pont Tauri introuvable.");
  }
  return /** @type {any} */ (await tauri.core.invoke("api", { command }));
}

/**
 * @template {keyof HTMLElementTagNameMap} K
 * @param {K} tag
 * @param {string} [text]
 * @param {string} [className]
 * @returns {HTMLElementTagNameMap[K]}
 */
function el(tag, text, className) {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  if (className) node.className = className;
  return node;
}

/** @param {string} pathD @param {number} [size] */
function icon(pathD, size = 16) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.9");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", pathD);
  svg.append(path);
  return svg;
}

const ICONS = {
  lock: "M7 11V7a5 5 0 0 1 10 0v4M5 11h14a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2Z",
  vault: "M3 7a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Zm9 3a2 2 0 1 0 0 4 2 2 0 0 0 0-4Z",
  touch: "M12 11a2 2 0 0 1 2 2c0 2.5-.6 4.8-1.8 6.8M8.5 13a3.5 3.5 0 0 1 7 0c0 1.8-.3 3.4-.9 4.9M6 12a6 6 0 0 1 12 0c0 2.6-.5 5-1.5 7M12 3a9 9 0 0 1 9 9M3 12a9 9 0 0 1 5-8",
  search: "M21 21l-4.3-4.3M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16Z",
  plus: "M12 5v14M5 12h14",
  share: "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M9 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8Zm11 1v6m-3-3h6",
  wifi: "M5 12.6a10 10 0 0 1 14 0M8.5 16.1a5 5 0 0 1 7 0M12 20h.01M2 8.8a15 15 0 0 1 20 0",
  globe: "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20ZM2 12h20M12 2a15 15 0 0 1 4 10 15 15 0 0 1-4 10 15 15 0 0 1-4-10 15 15 0 0 1 4-10Z",
  key: "M21 2l-2 2m-7.6 7.6a5.5 5.5 0 1 1-7.8 7.8 5.5 5.5 0 0 1 7.8-7.8Zm0 0L15.5 7.5m0 0 3 3L22 7l-3-3m-3.5 3.5L19 4",
  upload: "M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M17 8l-5-5-5 5M12 3v12",
  eye: "M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7-10-7-10-7Zm10 3a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z",
  eyeOff: "M17.9 17.9A10.1 10.1 0 0 1 12 19c-6.4 0-10-7-10-7a18.5 18.5 0 0 1 5.1-5.9M9.9 4.2A9.1 9.1 0 0 1 12 5c6.4 0 10 7 10 7a18.5 18.5 0 0 1-2.2 3.2M1 1l22 22",
  copy: "M9 9h10a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H9a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2ZM5 15H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v1",
};

/** @param {string} text */
function showToast(text) {
  const existing = document.querySelector(".toast");
  if (existing) existing.remove();
  if (toastTimer) window.clearTimeout(toastTimer);
  const node = el("div", text, "toast");
  document.body.append(node);
  toastTimer = window.setTimeout(() => node.remove(), 2600);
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
  return code.length === 6 ? `${code.slice(0, 3)} ${code.slice(3)}` : code;
}

/**
 * @param {string} title
 * @param {string} description
 * @param {boolean} checked
 * @param {string} [iconPath]
 */
function createSwitchRow(title, description, checked, iconPath) {
  const label = document.createElement("label");
  label.className = "switch-row";
  const copy = el("div", "", "switch-copy");
  if (iconPath) {
    const iconWrap = el("span", "", "switch-icon");
    iconWrap.append(icon(iconPath, 20));
    copy.append(iconWrap);
  }
  const text = el("div", "", "switch-text");
  text.append(el("span", title, "switch-title"));
  if (description) text.append(el("span", description, "switch-desc"));
  copy.append(text);

  const toggle = el("span", "", "switch");
  const input = document.createElement("input");
  input.type = "checkbox";
  input.checked = checked;
  const track = el("span", "", "switch-track");
  toggle.append(input, track);
  label.append(copy, toggle);
  return { row: label, input };
}

async function draw() {
  if (!app) return;
  if (totpTimer) window.clearInterval(totpTimer);
  const status = await api({ cmd: "status" });
  app.replaceChildren();
  if (!status.unlocked) {
    drawGate(status);
    return;
  }
  await drawShell(status);
}

function drawGate(status) {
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
      status.exists
        ? "Votre coffre reste sur ce Mac."
        : "Choisissez un mot de passe maître. Il reste sur ce Mac.",
      "gate-subtitle",
    ),
  );

  const passField = el("div", "", "field");
  passField.append(el("label", "Mot de passe maître", "field-label"));
  const passBox = el("div", "", "password-box");
  const password = document.createElement("input");
  password.type = "password";
  password.className = "input";
  password.autocomplete = status.exists ? "current-password" : "new-password";
  password.placeholder =
    status.exists && status.touch_id ? "Laissez vide pour Touch ID" : "Votre mot de passe maître";

  const eyeBtn = el("button", "", "password-eye");
  eyeBtn.type = "button";
  eyeBtn.setAttribute("aria-label", "Afficher ou masquer le mot de passe");
  eyeBtn.append(icon(ICONS.eye, 17));
  eyeBtn.addEventListener("click", () => {
    const visible = password.type === "text";
    password.type = visible ? "password" : "text";
    eyeBtn.replaceChildren(icon(visible ? ICONS.eye : ICONS.eyeOff, 17));
  });
  passBox.append(password, eyeBtn);
  passField.append(passBox);

  const touchSwitch = createSwitchRow(
    "Déverrouiller avec Touch ID",
    "Le mot de passe reste toujours utilisable en secours.",
    status.exists ? Boolean(status.touch_id) : true,
    ICONS.touch,
  );

  const submit = el("button", "Continuer", "btn btn-primary btn-lg");
  submit.type = "submit";

  const hint = el("p", "", "gate-hint");
  function updateHint() {
    if (status.exists && status.touch_id && touchSwitch.input.checked && !password.value) {
      hint.textContent = "Continuer ouvrira avec Touch ID. Saisissez le mot de passe sinon.";
      hint.hidden = false;
    } else if (!status.exists) {
      hint.textContent = "8 caractères minimum. La dérivation prend quelques secondes.";
      hint.hidden = false;
    } else {
      hint.hidden = true;
    }
  }
  updateHint();
  password.addEventListener("input", updateHint);
  touchSwitch.input.addEventListener("change", updateHint);

  const errorBox = el("p", "", "gate-error");
  errorBox.hidden = true;

  const details = document.createElement("details");
  details.className = "gate-details";
  const summary = el("summary", "Emplacement du coffre");
  const pathField = el("div", "", "field");
  const pathInput = document.createElement("input");
  pathInput.className = "input input-mono";
  pathInput.value = status.path || "";
  pathField.append(pathInput);
  details.append(summary, pathField);

  let busy = false;
  card.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (busy) return;
    errorBox.hidden = true;

    const useTouchNow =
      status.exists && status.touch_id && touchSwitch.input.checked && !password.value;

    if (!useTouchNow && !password.value) {
      errorBox.textContent = "Saisissez votre mot de passe maître.";
      errorBox.hidden = false;
      password.focus();
      return;
    }

    busy = true;
    submit.disabled = true;
    submit.textContent = useTouchNow ? "Vérification Touch ID…" : "Déverrouillage…";

    try {
      if (useTouchNow) {
        try {
          await api({ cmd: "unlock_touch_id", path: pathInput.value });
          await draw();
          return;
        } catch {
          errorBox.textContent = "Touch ID annulé. Saisissez votre mot de passe maître.";
          errorBox.hidden = false;
          password.focus();
          return;
        }
      }

      await api({
        cmd: "unlock",
        path: pathInput.value,
        password: password.value,
        create: !status.exists,
        remember_touch_id: touchSwitch.input.checked,
      });
      password.value = "";
      await draw();
    } catch (error) {
      errorBox.textContent = errorMessage(error);
      errorBox.hidden = false;
      password.focus();
    } finally {
      busy = false;
      submit.disabled = false;
      submit.textContent = "Continuer";
    }
  });

  card.append(head, passField, touchSwitch.row, submit, hint, errorBox, details);
  screen.append(card);
  app.append(screen);
  if (!status.exists || !status.touch_id) password.focus();
}

async function drawShell(status) {
  const shell = el("div", "", "shell");
  const vaults = await api({ cmd: "list_vaults" });
  if (!selectedVault || !vaults.some((vault) => vault.id === selectedVault)) {
    selectedVault = vaults[0]?.id || "";
  }

  const sidebar = el("aside", "", "sidebar");
  const brandRow = el("div", "", "sidebar-brand");
  const brand = el("div", "", "brand-mark");
  const dot = el("span", "", "brand-dot");
  dot.append(icon(ICONS.lock, 14));
  brand.append(dot, document.createTextNode("LocalVault"));

  const lockBtn = el("button", "", "btn-icon");
  lockBtn.type = "button";
  lockBtn.title = "Verrouiller le coffre";
  lockBtn.setAttribute("aria-label", "Verrouiller le coffre");
  lockBtn.append(icon(ICONS.lock, 16));
  lockBtn.addEventListener("click", async () => {
    await api({ cmd: "lock" });
    selectedItem = "";
    activeView = "item";
    await draw();
  });
  brandRow.append(brand, lockBtn);

  const vaultSection = el("div", "", "nav-section");
  const vaultHead = el("div", "", "nav-heading");
  vaultHead.append(el("span", "Coffres"));
  const addVaultBtn = el("button", "", "btn-icon");
  addVaultBtn.type = "button";
  addVaultBtn.title = "Nouveau coffre partagé";
  addVaultBtn.setAttribute("aria-label", "Nouveau coffre partagé");
  addVaultBtn.append(icon(ICONS.plus, 14));
  addVaultBtn.addEventListener("click", () => {
    showNewVault = !showNewVault;
    draw().catch(() => {});
  });
  vaultHead.append(addVaultBtn);
  vaultSection.append(vaultHead);

  for (const vault of vaults) {
    const btn = el("button", "", "nav-item");
    btn.type = "button";
    if (vault.id === selectedVault && (activeView === "item" || activeView === "editor")) {
      btn.classList.add("active");
    }
    const ic = el("span", "", "nav-item-icon");
    ic.append(icon(ICONS.vault, 15));
    btn.append(
      ic,
      el("span", vault.name, "nav-item-label"),
      el("span", vault.kind === "shared" ? "Partagé" : "Perso", "nav-pill"),
    );
    btn.addEventListener("click", async () => {
      selectedVault = vault.id;
      selectedItem = "";
      activeView = "item";
      editingItem = null;
      await draw();
    });
    vaultSection.append(btn);
  }

  if (showNewVault) {
    const form = document.createElement("form");
    form.className = "vault-create";
    const input = document.createElement("input");
    input.className = "input";
    input.placeholder = "Nom du coffre…";
    const ok = el("button", "Créer", "btn btn-primary btn-sm");
    ok.type = "submit";
    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      if (!input.value.trim()) return;
      const created = await api({ cmd: "create_vault", name: input.value.trim(), kind: "shared" });
      selectedVault = created.id;
      showNewVault = false;
      activeView = "item";
      showToast("Coffre créé.");
      await draw();
    });
    form.append(input, ok);
    vaultSection.append(form);
    window.setTimeout(() => input.focus(), 0);
  }

  const toolsSection = el("div", "", "nav-section");
  toolsSection.append(el("div", "Outils", "nav-heading"));
  /** @type {Array<{id: "share" | "wifi" | "chrome" | "generator" | "import", label: string, icon: string}>} */
  const toolEntries = [
    { id: "share", label: "Partage", icon: ICONS.share },
    { id: "wifi", label: "Synchronisation Wi-Fi", icon: ICONS.wifi },
    { id: "chrome", label: "Extension Chrome", icon: ICONS.globe },
    { id: "generator", label: "Générateur", icon: ICONS.key },
    { id: "import", label: "Import 1Password", icon: ICONS.upload },
  ];
  for (const tool of toolEntries) {
    const btn = el("button", "", "nav-item");
    btn.type = "button";
    if (activeView === tool.id) btn.classList.add("active");
    const ic = el("span", "", "nav-item-icon");
    ic.append(icon(tool.icon, 15));
    btn.append(ic, el("span", tool.label, "nav-item-label"));
    btn.addEventListener("click", async () => {
      activeView = tool.id;
      editingItem = null;
      await draw();
    });
    toolsSection.append(btn);
  }

  const footer = el("div", "Verrouillage auto · 5 min · Presse-papiers 30 s", "sidebar-footer");
  sidebar.append(brandRow, vaultSection, toolsSection, footer);

  const itemsCol = el("section", "", "items-col");
  await drawItemsColumn(itemsCol);

  const detailCol = el("section", "", "detail-col");
  const inner = el("div", "", "detail-inner");
  detailCol.append(inner);
  await drawWorkspace(inner, status, vaults);

  shell.append(sidebar, itemsCol, detailCol);
  app.append(shell);
}

async function drawItemsColumn(container) {
  const header = el("div", "", "items-header");
  const searchWrap = el("div", "", "search-wrap");
  const searchIc = el("span", "", "search-icon");
  searchIc.append(icon(ICONS.search, 14));
  const query = document.createElement("input");
  query.className = "search-input";
  query.placeholder = "Rechercher…";
  query.value = searchQuery;
  searchWrap.append(searchIc, query);

  const addBtn = el("button", "", "btn btn-primary btn-sm");
  addBtn.type = "button";
  addBtn.title = "Nouvelle entrée";
  addBtn.setAttribute("aria-label", "Nouvelle entrée");
  addBtn.append(icon(ICONS.plus, 15));
  addBtn.addEventListener("click", async () => {
    editingItem = null;
    activeView = "editor";
    await draw();
  });
  header.append(searchWrap, addBtn);

  const list = el("div", "", "items-list");

  async function renderList() {
    const q = query.value.trim();
    const items = q
      ? await api({ cmd: "search", query: q })
      : selectedVault
        ? await api({ cmd: "list_items", vault_id: selectedVault })
        : [];
    list.replaceChildren();
    if (!items.length) {
      list.append(
        el(
          "div",
          q ? "Aucun résultat." : "Aucune entrée dans ce coffre.",
          "empty-list",
        ),
      );
      return;
    }
    for (const item of items) {
      const row = el("button", "", "item-row");
      row.type = "button";
      if (item.id === selectedItem && activeView === "item") row.classList.add("active");
      const av = el("span", initials(item.title), "avatar");
      const meta = el("span", "", "item-meta");
      meta.append(
        el("span", item.title || "Sans titre", "item-title"),
        el("span", item.username || item.urls?.[0] || "Sans identifiant", "item-sub"),
      );
      row.append(av, meta);
      if (item.has_totp) row.append(el("span", "2FA", "badge-2fa"));
      row.addEventListener("click", async () => {
        selectedItem = item.id;
        activeView = "item";
        editingItem = null;
        await draw();
      });
      list.append(row);
    }
  }

  query.addEventListener("input", () => {
    searchQuery = query.value;
    renderList().catch(() => {});
  });

  container.append(header, list);
  await renderList();
}

async function drawWorkspace(inner, status, vaults) {
  if (activeView === "editor") {
    drawEditorView(inner);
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
    drawImportView(inner);
    return;
  }
  await drawItemView(inner);
}

async function drawItemView(inner) {
  if (!selectedItem) {
    const empty = el("div", "", "empty-state");
    empty.append(
      icon(ICONS.lock, 34),
      el("h3", "Sélectionnez une entrée"),
      el("p", "Choisissez un identifiant dans la liste ou créez-en un nouveau."),
    );
    const cta = el("button", "Nouvelle entrée", "btn btn-primary");
    cta.type = "button";
    cta.addEventListener("click", async () => {
      editingItem = null;
      activeView = "editor";
      await draw();
    });
    empty.append(cta);
    inner.append(empty);
    return;
  }

  const item = await api({ cmd: "get_item", item_id: selectedItem });
  const head = el("div", "", "detail-head");
  const identity = el("div", "", "detail-identity");
  identity.append(el("div", initials(item.title), "avatar avatar-lg"));
  const titleWrap = el("div");
  titleWrap.append(el("h2", item.title || "Sans titre", "detail-title"));
  if (item.urls?.[0]) titleWrap.append(el("p", item.urls[0], "detail-sub"));
  identity.append(titleWrap);

  const actions = el("div", "", "actions-row");
  const editBtn = el("button", "Modifier", "btn btn-secondary btn-sm");
  editBtn.type = "button";
  editBtn.addEventListener("click", async () => {
    editingItem = item;
    activeView = "editor";
    await draw();
  });
  const deleteBtn = el("button", "Supprimer", "btn btn-danger btn-sm");
  deleteBtn.type = "button";
  deleteBtn.addEventListener("click", async () => {
    await api({ cmd: "delete_item", item_id: item.id });
    selectedItem = "";
    showToast("Entrée supprimée.");
    await draw();
  });
  actions.append(editBtn, deleteBtn);
  head.append(identity, actions);

  const card = el("div", "", "group-card");

  const userRow = el("div", "", "group-row");
  const userCopy = el("div", "", "group-copy");
  userCopy.append(
    el("span", "Identifiant", "group-label"),
    el("span", item.username || "—", "group-value"),
  );
  const copyUser = el("button", "Copier", "btn btn-secondary btn-sm");
  copyUser.type = "button";
  copyUser.disabled = !item.username;
  copyUser.addEventListener("click", async () => {
    await api({ cmd: "copy", text: item.username });
    showToast("Identifiant copié · effacé dans 30 s.");
  });
  userRow.append(userCopy, copyUser);
  card.append(userRow);

  const passRow = el("div", "", "group-row");
  const passCopy = el("div", "", "group-copy");
  let revealed = false;
  const passVal = el("span", "••••••••••••", "group-value group-value-mono");
  passCopy.append(el("span", "Mot de passe", "group-label"), passVal);
  const passBtns = el("div", "", "actions-row");
  const revealBtn = el("button", "", "btn-icon");
  revealBtn.type = "button";
  revealBtn.title = "Afficher ou masquer";
  revealBtn.append(icon(ICONS.eye, 16));
  revealBtn.addEventListener("click", () => {
    revealed = !revealed;
    passVal.textContent = revealed ? item.password : "••••••••••••";
    revealBtn.replaceChildren(icon(revealed ? ICONS.eyeOff : ICONS.eye, 16));
  });
  const copyPass = el("button", "Copier", "btn btn-primary btn-sm");
  copyPass.type = "button";
  copyPass.addEventListener("click", async () => {
    await api({ cmd: "copy", text: item.password });
    showToast("Mot de passe copié · effacé dans 30 s.");
  });
  passBtns.append(revealBtn, copyPass);
  passRow.append(passCopy, passBtns);
  card.append(passRow);

  if (item.totp) {
    const totpRow = el("div", "", "group-row");
    const totpCopy = el("div", "", "group-copy");
    const codeNode = el("span", formatTotp(item.totp), "totp-digits");
    const leftNode = el("span", `${item.totp_seconds} s`, "totp-timer");
    totpCopy.append(el("span", "Code à usage unique (2FA)", "group-label"), codeNode);
    const right = el("div", "", "actions-row");
    const copyCode = el("button", "Copier", "btn btn-secondary btn-sm");
    copyCode.type = "button";
    copyCode.addEventListener("click", async () => {
      const next = await api({ cmd: "totp", item_id: item.id });
      await api({ cmd: "copy", text: next.code });
      showToast("Code 2FA copié · effacé dans 30 s.");
    });
    right.append(leftNode, copyCode);
    totpRow.append(totpCopy, right);
    card.append(totpRow);

    totpTimer = window.setInterval(async () => {
      try {
        const next = await api({ cmd: "totp", item_id: item.id });
        codeNode.textContent = formatTotp(next.code);
        leftNode.textContent = `${next.seconds_remaining} s`;
      } catch {
        // Ignore tick while switching item
      }
    }, 1000);
  }

  if (item.urls?.[0]) {
    const urlRow = el("div", "", "group-row");
    const urlCopy = el("div", "", "group-copy");
    urlCopy.append(el("span", "Site web", "group-label"), el("span", item.urls[0], "group-value"));
    urlRow.append(urlCopy);
    card.append(urlRow);
  }

  if (item.notes) {
    const noteRow = el("div", "", "group-row");
    const noteCopy = el("div", "", "group-copy");
    noteCopy.append(el("span", "Notes", "group-label"), el("span", item.notes, "group-value"));
    noteRow.append(noteCopy);
    card.append(noteRow);
  }

  inner.append(head, card);
}

function drawEditorView(inner) {
  const isEdit = Boolean(editingItem);
  const head = el("div", "", "detail-head");
  head.append(el("h2", isEdit ? "Modifier l'entrée" : "Nouvelle entrée", "detail-title"));
  const cancel = el("button", "Annuler", "btn btn-ghost btn-sm");
  cancel.type = "button";
  cancel.addEventListener("click", async () => {
    editingItem = null;
    activeView = "item";
    await draw();
  });
  head.append(cancel);

  const card = el("form", "", "section-card");
  const title = document.createElement("input");
  title.className = "input";
  title.placeholder = "Ex. Banque, GitHub, Impôts…";
  title.value = editingItem?.title || "";

  const username = document.createElement("input");
  username.className = "input";
  username.placeholder = "Email ou identifiant";
  username.value = editingItem?.username || "";

  const passRow = el("div", "", "inline-field");
  const password = document.createElement("input");
  password.className = "input input-mono";
  password.placeholder = "Mot de passe";
  password.value = editingItem?.password || "";
  const genBtn = el("button", "Générer", "btn btn-secondary");
  genBtn.type = "button";
  genBtn.addEventListener("click", async () => {
    const result = await api({ cmd: "generate", length: 24, digits: true, symbols: true });
    password.value = result.password;
  });
  passRow.append(password, genBtn);

  const url = document.createElement("input");
  url.className = "input";
  url.placeholder = "https://exemple.fr";
  url.value = editingItem?.urls?.[0] || "";

  const totp = document.createElement("input");
  totp.className = "input input-mono";
  totp.placeholder = "otpauth://totp/… (facultatif)";
  totp.value = editingItem?.totp_uri || "";

  const notes = document.createElement("textarea");
  notes.className = "input";
  notes.placeholder = "Notes privées (facultatif)";
  notes.value = editingItem?.notes || "";

  const errorBox = el("p", "", "gate-error");
  errorBox.hidden = true;

  const save = el("button", isEdit ? "Enregistrer les modifications" : "Enregistrer", "btn btn-primary");
  save.type = "submit";

  /** @param {string} labelText @param {HTMLElement} control */
  function field(labelText, control) {
    const wrap = el("div", "", "field");
    wrap.append(el("label", labelText, "field-label"), control);
    return wrap;
  }

  card.append(
    field("Titre", title),
    field("Identifiant", username),
    field("Mot de passe", passRow),
    field("Site web", url),
    field("Code 2FA (TOTP)", totp),
    field("Notes", notes),
    errorBox,
    el("div", "", "actions-row"),
  );
  card.lastElementChild?.append(save);

  card.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (!selectedVault) return;
    errorBox.hidden = true;
    try {
      const saved = await api({
        cmd: "put_item",
        vault_id: selectedVault,
        item: {
          id: editingItem?.id || null,
          kind: "login",
          title: title.value.trim() || "Sans titre",
          urls: url.value.trim() ? [url.value.trim()] : [],
          username: username.value.trim(),
          password: password.value,
          totp_uri: totp.value.trim() || null,
          notes: notes.value,
          custom_fields: [],
        },
      });
      password.value = "";
      editingItem = null;
      selectedItem = saved.id;
      activeView = "item";
      showToast(isEdit ? "Entrée mise à jour." : "Entrée enregistrée.");
      await draw();
    } catch (error) {
      errorBox.textContent = errorMessage(error);
      errorBox.hidden = false;
    }
  });

  inner.append(head, card);
  title.focus();
}

async function drawShareView(inner, vaults) {
  const currentVault = vaults.find((vault) => vault.id === selectedVault);
  const head = el("div", "", "detail-head");
  const titleWrap = el("div");
  titleWrap.append(
    el("h2", "Partage de coffre", "detail-title"),
    el(
      "p",
      currentVault
        ? `Coffre actif : ${currentVault.name}. LocalVault n'envoie aucun email, vous transmettez le fichier vous-même.`
        : "Sélectionnez un coffre à gauche.",
      "detail-sub",
    ),
  );
  head.append(titleWrap);

  const myCard = el("div", "", "section-card");
  myCard.append(
    el("h3", "1. Ma carte d'identité"),
    el("p", "À envoyer à la personne qui vous partage un coffre. Elle ne contient aucun secret.", "section-desc"),
  );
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
    const result = await api({ cmd: "identity_card" });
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
    el("h3", "2. Inviter une personne"),
    el("p", "Collez sa carte, saisissez son email comme repère et choisissez son rôle.", "section-desc"),
  );
  const incoming = document.createElement("textarea");
  incoming.className = "input input-mono";
  incoming.placeholder = "Coller la carte reçue…";
  const email = document.createElement("input");
  email.type = "email";
  email.className = "input";
  email.placeholder = "prenom@exemple.fr";

  let chosenRole = "readonly";
  const roleSeg = el("div", "", "segmented");
  const roBtn = el("button", "Lecture seule");
  roBtn.type = "button";
  roBtn.className = "active";
  const edBtn = el("button", "Édition");
  edBtn.type = "button";
  roBtn.addEventListener("click", () => {
    chosenRole = "readonly";
    roBtn.classList.add("active");
    edBtn.classList.remove("active");
  });
  edBtn.addEventListener("click", () => {
    chosenRole = "editor";
    edBtn.classList.add("active");
    roBtn.classList.remove("active");
  });
  roleSeg.append(roBtn, edBtn);

  const inviteOut = document.createElement("textarea");
  inviteOut.className = "input input-mono";
  inviteOut.readOnly = true;
  inviteOut.hidden = true;
  const inviteErr = el("p", "", "gate-error");
  inviteErr.hidden = true;
  const inviteActions = el("div", "", "actions-row");
  const prepBtn = el("button", "Préparer l'invitation", "btn btn-primary");
  prepBtn.type = "button";
  const copyInviteBtn = el("button", "Copier l'invitation", "btn btn-secondary");
  copyInviteBtn.type = "button";
  copyInviteBtn.hidden = true;
  prepBtn.addEventListener("click", async () => {
    if (!selectedVault) return;
    inviteErr.hidden = true;
    try {
      const result = await api({
        cmd: "share_invite",
        vault_id: selectedVault,
        card: incoming.value.trim(),
        label: email.value.trim(),
        role: chosenRole,
      });
      inviteOut.value = result.payload;
      inviteOut.hidden = false;
      copyInviteBtn.hidden = false;
      await api({ cmd: "copy", text: result.payload });
      showToast("Invitation copiée. Envoyez-la par email ou AirDrop.");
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
  inviteCard.append(incoming, email, roleSeg, inviteActions, inviteErr, inviteOut);

  const acceptCard = el("div", "", "section-card");
  acceptCard.append(
    el("h3", "3. Accepter une invitation reçue"),
    el("p", "Les entrées arriveront dès que les deux appareils seront sur le même Wi-Fi.", "section-desc"),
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
      await api({ cmd: "accept_share", payload: received.value.trim() });
      received.value = "";
      showToast("Invitation acceptée.");
      await draw();
    } catch (error) {
      acceptErr.textContent = errorMessage(error);
      acceptErr.hidden = false;
    }
  });
  const acceptRow = el("div", "", "actions-row");
  acceptRow.append(acceptBtn);
  acceptCard.append(received, acceptErr, acceptRow);

  const membersCard = el("div", "", "section-card");
  membersCard.append(el("h3", "Membres du coffre"));
  const membersList = el("div");
  membersCard.append(membersList);

  async function renderMembers() {
    membersList.replaceChildren();
    if (!selectedVault) return;
    const rows = await api({ cmd: "list_members", vault_id: selectedVault });
    const visible = rows.filter((member) => !member.removed);
    if (!visible.length) {
      membersList.append(el("p", "Aucun membre.", "section-desc"));
      return;
    }
    for (const member of visible) {
      const row = el("div", "", "member-row");
      const info = el("div", "", "member-info");
      const roleName =
        member.role === "owner" ? "Propriétaire" : member.role === "editor" ? "Édition" : "Lecture seule";
      info.append(
        el("span", member.label || "Cet appareil", "member-email"),
        el("span", roleName, "member-role"),
      );
      row.append(info);
      if (member.role !== "owner") {
        const removeBtn = el("button", "Retirer", "btn btn-danger btn-sm");
        removeBtn.type = "button";
        removeBtn.addEventListener("click", async () => {
          await api({ cmd: "revoke_member", vault_id: selectedVault, ed25519: member.ed25519 });
          showToast("Accès retiré. Effectif au prochain contact Wi-Fi.");
          await renderMembers();
        });
        row.append(removeBtn);
      }
      membersList.append(row);
    }
  }

  await renderMembers();
  inner.append(head, myCard, inviteCard, acceptCard, membersCard);
}

function drawWifiView(inner) {
  const head = el("div", "", "detail-head");
  const titleWrap = el("div");
  titleWrap.append(
    el("h2", "Synchronisation Wi-Fi", "detail-title"),
    el("p", "Synchronise directement vos appareils sur le réseau local, sans relais.", "detail-sub"),
  );
  head.append(titleWrap);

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
    const result = await api({ cmd: "pairing_qr" });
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

function drawChromeView(inner, status) {
  const head = el("div", "", "detail-head");
  const titleWrap = el("div");
  titleWrap.append(
    el("h2", "Extension Chrome", "detail-title"),
    el("p", "Remplissage local par messagerie native. Aucun serveur HTTP.", "detail-sub"),
  );
  head.append(titleWrap);

  const card = el("div", "", "section-card");
  card.append(el("h3", "Installer l'hôte natif"));
  const host = document.createElement("input");
  host.className = "input input-mono";
  host.value = status.host_path || "";
  host.placeholder = "Chemin de vault-native-host";
  const ext = document.createElement("input");
  ext.className = "input input-mono";
  ext.placeholder = "Identifiant de l'extension Chrome (32 lettres a–p)";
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
  approval.append(el("h3", "Autorisation de l'hôte"));
  if (status.pending_host) {
    const banner = el("div", "", "banner");
    banner.append(el("span", `Demande en attente : ${status.pending_host}`));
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
    approval.append(el("p", "Aucun hôte en attente d'autorisation.", "section-desc"));
  }

  inner.append(head, card, approval);
}

async function drawGeneratorView(inner) {
  const head = el("div", "", "detail-head");
  head.append(el("h2", "Générateur de mots de passe", "detail-title"));

  const card = el("div", "", "section-card");
  const out = el("div", "…", "generated-box");
  const lengthInput = document.createElement("input");
  lengthInput.type = "range";
  lengthInput.min = "12";
  lengthInput.max = "64";
  lengthInput.value = "24";
  const lenLabel = el("span", "Longueur : 24 caractères", "field-label");

  const digits = createSwitchRow("Chiffres", "Inclure 0–9", true);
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
    showToast("Mot de passe copié · effacé dans 30 s.");
  });
  const nextBtn = el("button", "Nouveau", "btn btn-secondary");
  nextBtn.type = "button";
  nextBtn.addEventListener("click", () => regen().catch(() => {}));
  actions.append(copyBtn, nextBtn);

  card.append(out, lenLabel, lengthInput, digits.row, symbols.row, actions);
  inner.append(head, card);
  await regen();
}

function drawImportView(inner) {
  const head = el("div", "", "detail-head");
  const titleWrap = el("div");
  titleWrap.append(
    el("h2", "Import 1Password", "detail-title"),
    el("p", "Collez votre export CSV. Tout reste chiffré en local.", "detail-sub"),
  );
  head.append(titleWrap);

  const card = el("div", "", "section-card");
  const csv = document.createElement("textarea");
  csv.className = "input input-mono";
  csv.placeholder = "Coller ici le contenu CSV exporté depuis 1Password…";
  const errBox = el("p", "", "gate-error");
  errBox.hidden = true;
  const runBtn = el("button", "Importer dans le coffre actif", "btn btn-primary");
  runBtn.type = "button";
  runBtn.addEventListener("click", async () => {
    if (!selectedVault || !csv.value.trim()) return;
    errBox.hidden = true;
    try {
      const result = await api({ cmd: "import_csv", vault_id: selectedVault, csv: csv.value });
      csv.value = "";
      showToast(`${result.count} entrée(s) importée(s).`);
      activeView = "item";
      await draw();
    } catch (error) {
      errBox.textContent = errorMessage(error);
      errBox.hidden = false;
    }
  });
  const row = el("div", "", "actions-row");
  row.append(runBtn);
  card.append(csv, errBox, row);
  inner.append(head, card);
}

draw().catch((error) => {
  if (!app) return;
  const wrap = el("section", "", "gate-screen");
  const card = el("div", "", "gate-card");
  card.append(el("h1", "LocalVault", "gate-title"), el("p", errorMessage(error), "gate-error"));
  wrap.append(card);
  app.replaceChildren(wrap);
});
