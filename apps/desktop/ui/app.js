// @ts-check

const app = document.querySelector("#app");

/** @type {"all" | "favorites" | "developer" | "vault"} */
let navSection = "all";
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
/** @type {"all" | "login" | "securenote" | "card"} */
let categoryFilter = "all";
/** @type {"asc" | "desc"} */
let sortOrder = "asc";
/** @type {boolean} */
let showNewVault = false;
/** @type {boolean} */
let accountMenuOpen = false;
/** @type {boolean} */
let settingsOpen = false;
/** @type {"general" | "appearance" | "security" | "browser" | "shortcuts" | "developer" | "advanced" | "about"} */
let settingsTab = "general";
/** @type {boolean} */
let initialViewApplied = false;
/** @type {any} */
let currentSettings = null;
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
  grid: "M4 4h7v7H4V4Zm9 0h7v7h-7V4ZM4 13h7v7H4v-7Zm9 0h7v7h-7v-7Z",
  star: "M12 2.5 14.9 8.4l6.5.9-4.7 4.6 1.1 6.5L12 17.3 6.2 20.4l1.1-6.5-4.7-4.6 6.5-.9L12 2.5Z",
  code: "M8 9 4 12l4 3M16 9l4 3-4 3M13.5 6 10.5 18",
  shield: "M12 3 5 6v6c0 4.6 3 8.1 7 9.5 4-1.4 7-4.9 7-9.5V6l-7-3Z",
  users: "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M9 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8Zm12 10v-2a4 4 0 0 0-3-3.87M16 3.13a4 4 0 0 1 0 7.75",
  chevronDown: "m6 9 6 6 6-6",
  touch: "M12 11a2 2 0 0 1 2 2c0 2.5-.6 4.8-1.8 6.8M8.5 13a3.5 3.5 0 0 1 7 0c0 1.8-.3 3.4-.9 4.9M6 12a6 6 0 0 1 12 0c0 2.6-.5 5-1.5 7M12 3a9 9 0 0 1 9 9M3 12a9 9 0 0 1 5-8",
  search: "M21 21l-4.3-4.3M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16Z",
  plus: "M12 5v14M5 12h14",
  sort: "M3 6h13M3 12h9M3 18h5M17 8v12m0 0-3-3m3 3 3-3",
  share: "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M9 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8Zm11 1v6m-3-3h6",
  wifi: "M5 12.6a10 10 0 0 1 14 0M8.5 16.1a5 5 0 0 1 7 0M12 20h.01M2 8.8a15 15 0 0 1 20 0",
  globe: "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20ZM2 12h20M12 2a15 15 0 0 1 4 10 15 15 0 0 1-4 10 15 15 0 0 1-4-10 15 15 0 0 1 4-10Z",
  key: "M21 2l-2 2m-7.6 7.6a5.5 5.5 0 1 1-7.8 7.8 5.5 5.5 0 0 1 7.8-7.8Zm0 0L15.5 7.5m0 0 3 3L22 7l-3-3m-3.5 3.5L19 4",
  terminal: "m4 17 6-5-6-5M12 19h8",
  mcp: "M12 4v16M4 12h16M7 7l10 10M17 7 7 17",
  gear: "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Zm7.4-1.5a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z",
  palette: "M12 3a9 9 0 0 0 0 18h1.5a2.5 2.5 0 0 0 0-5H12a2 2 0 0 1 0-4h4a5 5 0 0 0 5-5 4 4 0 0 0-4-4h-5Z",
  keyboard: "M3 7a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Zm4 3h.01M11 10h.01M15 10h.01M7 14h10",
  sliders: "M4 7h16M4 17h16M9 4v6M15 14v6",
  info: "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20Zm0-10v5m0-8h.01",
  eye: "M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7-10-7-10-7Zm10 3a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z",
  eyeOff: "M17.9 17.9A10.1 10.1 0 0 1 12 19c-6.4 0-10-7-10-7a18.5 18.5 0 0 1 5.1-5.9M9.9 4.2A9.1 9.1 0 0 1 12 5c6.4 0 10 7 10 7a18.5 18.5 0 0 1-2.2 3.2M1 1l22 22",
  close: "M18 6 6 18M6 6l12 12",
  trash: "M3 6h18M8 6V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2m2 0-1 14a2 2 0 0 1-2 2H9a2 2 0 0 1-2-2L6 6",
};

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
  const seconds = Number(currentSettings?.clipboard_clear_seconds ?? 90);
  if (seconds > 0) {
    showToast(`${label} copié · effacé dans ${seconds} s.`);
  } else {
    showToast(`${label} copié.`);
  }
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

/** @param {string} kind */
function kindLabel(kind) {
  if (kind === "securenote") return "Note sécurisée";
  if (kind === "card") return "Carte";
  return "Connexion";
}

/**
 * @param {string} title
 * @param {string} description
 * @param {boolean} checked
 * @param {{ iconPath?: string, plain?: boolean }} [options]
 */
function createSwitchRow(title, description, checked, options = {}) {
  const label = document.createElement("label");
  label.className = options.plain ? "switch-row switch-row-plain" : "switch-row";
  const copy = el("div", "", "switch-copy");
  if (options.iconPath) {
    const iconWrap = el("span", "", "switch-icon");
    iconWrap.append(icon(options.iconPath, 20));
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
      command: bin,
      args: [],
    },
    null,
    2,
  );
}

async function lockNow() {
  await api({ cmd: "lock" });
  selectedItem = "";
  activeView = "item";
  accountMenuOpen = false;
  settingsOpen = false;
  initialViewApplied = false;
  await draw();
}

async function draw() {
  if (!app) return;
  if (totpTimer) window.clearInterval(totpTimer);
  const status = await api({ cmd: "status" });
  applyVisualSettings(status.settings);
  app.replaceChildren();
  if (!status.unlocked) {
    drawGate(status);
    return;
  }
  await drawShell(status);
}

/** @param {any} status */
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
    { iconPath: ICONS.touch },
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
  app?.append(screen);
  if (!status.exists || !status.touch_id) password.focus();
}

/** @param {any} status */
async function drawShell(status) {
  const [vaults, allItems] = await Promise.all([
    api({ cmd: "list_vaults" }),
    api({ cmd: "list_all_items" }),
  ]);

  const personalVault = vaults.find((/** @type {any} */ v) => v.kind === "personal") || vaults[0];
  if (!selectedVault || !vaults.some((/** @type {any} */ v) => v.id === selectedVault)) {
    selectedVault = personalVault?.id || "";
  }
  if (!initialViewApplied) {
    initialViewApplied = true;
    if (status.settings?.default_view === "personal" && personalVault) {
      navSection = "vault";
      selectedVault = personalVault.id;
    } else {
      navSection = "all";
    }
  }
  if (navSection === "developer" && !status.settings?.show_developer) {
    navSection = "all";
  }

  const favoriteCount = allItems.filter((/** @type {any} */ item) => item.favorite).length;
  const vaultMap = new Map(vaults.map((/** @type {any} */ v) => [v.id, v]));

  const shell = el("div", "", "app-shell");

  /* Sidebar */
  const sidebar = el("aside", "", "sidebar");

  const accountBtn = el("button", "", "account-trigger");
  accountBtn.type = "button";
  if (accountMenuOpen) accountBtn.classList.add("open");
  const accountLeft = el("span", "", "account-left");
  const dot = el("span", "", "brand-dot");
  dot.append(icon(ICONS.lock, 14));
  accountLeft.append(dot, el("span", "LocalVault"));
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
   * @param {() => void} onClick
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
      navSection === "all" && (activeView === "item" || activeView === "editor"),
      allItems.length,
      () => {
        navSection = "all";
        activeView = "item";
        editingItem = null;
        draw().catch(() => {});
      },
    ),
    makeNavItem(
      "Favoris",
      ICONS.star,
      "tone-amber",
      navSection === "favorites" && (activeView === "item" || activeView === "editor"),
      favoriteCount,
      () => {
        navSection = "favorites";
        activeView = "item";
        editingItem = null;
        draw().catch(() => {});
      },
    ),
  );

  if (status.settings?.show_developer) {
    smartSection.append(
      makeNavItem(
        "Développeur",
        ICONS.code,
        "tone-mint",
        navSection === "developer" && activeView === "item",
        null,
        () => {
          navSection = "developer";
          activeView = "item";
          editingItem = null;
          draw().catch(() => {});
        },
      ),
    );
  }

  /* Vaults section */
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
    const isPersonal = vault.kind === "personal";
    const btn = el("button", "", "nav-item");
    btn.type = "button";
    if (
      navSection === "vault" &&
      vault.id === selectedVault &&
      (activeView === "item" || activeView === "editor")
    ) {
      btn.classList.add("active");
    }
    const ic = el("span", "", `nav-item-icon ${isPersonal ? "tone-slate" : "tone-indigo"}`);
    ic.append(icon(isPersonal ? ICONS.shield : ICONS.vault, 15));
    btn.append(ic, el("span", vault.name, "nav-item-label"));
    if (!isPersonal) {
      const sharedMark = el("span", "", "nav-shared-mark");
      sharedMark.title = "Coffre partagé";
      sharedMark.append(icon(ICONS.users, 13));
      btn.append(sharedMark);
    }
    btn.addEventListener("click", () => {
      navSection = "vault";
      selectedVault = vault.id;
      selectedItem = "";
      activeView = "item";
      editingItem = null;
      draw().catch(() => {});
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
      navSection = "vault";
      showNewVault = false;
      activeView = "item";
      showToast("Coffre partagé créé.");
      await draw();
    });
    form.append(input, ok);
    vaultSection.append(form);
    window.setTimeout(() => input.focus(), 0);
  }

  const sidebarFooter = el("div", "", "sidebar-footer");
  const lockMinutes = Number(status.settings?.auto_lock_minutes ?? 0);
  const lockInfo = lockMinutes > 0 ? `Auto · ${lockMinutes} min` : "Actif jusqu'au verrouillage";
  sidebarFooter.append(el("span", lockInfo, "sidebar-status"));
  const settingsBtn = el("button", "", "btn-icon");
  settingsBtn.type = "button";
  settingsBtn.title = "Réglages (⌘,)";
  settingsBtn.setAttribute("aria-label", "Réglages");
  settingsBtn.append(icon(ICONS.gear, 15));
  settingsBtn.addEventListener("click", () => {
    settingsOpen = true;
    accountMenuOpen = false;
    draw().catch(() => {});
  });
  sidebarFooter.append(settingsBtn);

  sidebar.append(accountBtn, smartSection, vaultSection, sidebarFooter);

  /* Main area */
  const mainArea = el("div", "", "main-area");
  const topbar = el("header", "", "topbar");

  const searchWrap = el("div", "", "topbar-search");
  const searchIc = el("span", "", "search-icon");
  searchIc.append(icon(ICONS.search, 14));
  const queryInput = document.createElement("input");
  queryInput.id = "global-search";
  queryInput.className = "search-input";
  queryInput.placeholder = "Rechercher dans LocalVault";
  queryInput.value = searchQuery;
  searchWrap.append(searchIc, queryInput);

  const newBtn = el("button", "", "btn btn-primary");
  newBtn.type = "button";
  newBtn.append(icon(ICONS.plus, 14), document.createTextNode("Nouvel élément"));
  newBtn.addEventListener("click", () => {
    editingItem = null;
    if (navSection === "developer") navSection = "all";
    activeView = "editor";
    draw().catch(() => {});
  });

  topbar.append(searchWrap, newBtn);
  mainArea.append(topbar);

  const isSinglePane =
    (navSection === "developer" && activeView === "item") ||
    activeView === "share" ||
    activeView === "wifi" ||
    activeView === "chrome" ||
    activeView === "generator" ||
    activeView === "import";

  if (isSinglePane) {
    const single = el("section", "", "content-single");
    const inner = el("div", "", "detail-inner detail-inner-wide");
    single.append(inner);
    if (navSection === "developer" && activeView === "item") {
      drawDeveloperHub(inner, status);
    } else {
      await drawToolWorkspace(inner, status, vaults);
    }
    mainArea.append(single);

    queryInput.addEventListener("input", () => {
      searchQuery = queryInput.value;
      if (searchQuery.trim()) {
        navSection = "all";
        activeView = "item";
        draw().catch(() => {});
      }
    });
  } else {
    const split = el("div", "", "content-split");
    const itemsCol = el("section", "", "items-col");
    const detailCol = el("section", "", "detail-col");
    const detailInner = el("div", "", "detail-inner");
    detailCol.append(detailInner);

    await drawItemsColumn(itemsCol, queryInput, allItems);
    if (activeView === "editor") {
      drawEditorView(detailInner, vaults);
    } else {
      await drawItemView(detailInner, vaults, vaultMap);
    }

    split.append(itemsCol, detailCol);
    mainArea.append(split);
  }

  shell.append(sidebar, mainArea);
  app?.append(shell);

  if (accountMenuOpen) {
    drawAccountMenu();
  }
  if (settingsOpen) {
    drawSettingsModal(status);
  }
}

function drawAccountMenu() {
  const menu = el("div", "", "account-menu");
  menu.addEventListener("click", (event) => event.stopPropagation());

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

  addEntry("Réglages…", "⌘,", () => {
    settingsOpen = true;
    draw().catch(() => {});
  });
  menu.append(el("div", "", "menu-sep"));
  addEntry("Partager un coffre…", "", () => {
    activeView = "share";
    draw().catch(() => {});
  });
  addEntry("Configurer un autre appareil…", "", () => {
    activeView = "wifi";
    draw().catch(() => {});
  });
  addEntry("Importer depuis 1Password…", "", () => {
    activeView = "import";
    draw().catch(() => {});
  });
  menu.append(el("div", "", "menu-sep"));
  addEntry("Verrouiller", "⇧⌘L", () => {
    lockNow().catch(() => {});
  });

  app?.append(menu);
}

/**
 * @param {HTMLElement} container
 * @param {HTMLInputElement} queryInput
 * @param {any[]} allItems
 */
async function drawItemsColumn(container, queryInput, allItems) {
  const bar = el("div", "", "items-bar");
  const catSelect = document.createElement("select");
  catSelect.className = "cat-select";
  catSelect.setAttribute("aria-label", "Filtrer par catégorie");
  const cats = [
    { value: "all", label: "Toutes les catégories" },
    { value: "login", label: "Connexions" },
    { value: "securenote", label: "Notes sécurisées" },
    { value: "card", label: "Cartes" },
  ];
  for (const cat of cats) {
    const opt = document.createElement("option");
    opt.value = cat.value;
    opt.textContent = cat.label;
    opt.selected = categoryFilter === cat.value;
    catSelect.append(opt);
  }
  catSelect.addEventListener("change", () => {
    categoryFilter = /** @type {any} */ (catSelect.value);
    renderList().catch(() => {});
  });

  const sortBtn = el("button", "", "btn-icon");
  sortBtn.type = "button";
  sortBtn.title = sortOrder === "asc" ? "Tri A → Z" : "Tri Z → A";
  sortBtn.append(icon(ICONS.sort, 15));
  sortBtn.addEventListener("click", () => {
    sortOrder = sortOrder === "asc" ? "desc" : "asc";
    sortBtn.title = sortOrder === "asc" ? "Tri A → Z" : "Tri Z → A";
    renderList().catch(() => {});
  });

  bar.append(catSelect, sortBtn);
  const list = el("div", "", "items-list");

  async function renderList() {
    const q = queryInput.value.trim();
    let items;
    if (q) {
      items = await api({ cmd: "search", query: q });
    } else if (navSection === "vault" && selectedVault) {
      items = await api({ cmd: "list_items", vault_id: selectedVault });
    } else if (navSection === "favorites") {
      items = allItems.filter((item) => item.favorite);
    } else {
      items = [...allItems];
    }

    if (categoryFilter !== "all") {
      items = items.filter((/** @type {any} */ item) => item.kind === categoryFilter);
    }

    items.sort((/** @type {any} */ a, /** @type {any} */ b) => {
      const cmp = (a.title || "").localeCompare(b.title || "", "fr", { sensitivity: "base" });
      return sortOrder === "asc" ? cmp : -cmp;
    });

    list.replaceChildren();
    if (!items.length) {
      list.append(
        el(
          "div",
          q
            ? "Aucun résultat."
            : navSection === "favorites"
              ? "Aucun favori pour le moment."
              : "Aucun élément ici.",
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
        el("span", item.username || item.urls?.[0] || kindLabel(item.kind), "item-sub"),
      );
      row.append(av, meta);
      const trailing = el("span", "", "row-trailing");
      if (item.favorite) {
        const star = el("span", "", "star-dot");
        star.append(icon(ICONS.star, 13));
        trailing.append(star);
      }
      if (item.has_totp) trailing.append(el("span", "2FA", "badge-2fa"));
      if (trailing.childElementCount) row.append(trailing);

      row.addEventListener("click", () => {
        selectedItem = item.id;
        activeView = "item";
        editingItem = null;
        draw().catch(() => {});
      });
      list.append(row);
    }
  }

  queryInput.addEventListener("input", () => {
    searchQuery = queryInput.value;
    renderList().catch(() => {});
  });

  container.append(bar, list);
  await renderList();
}

/**
 * @param {HTMLElement} inner
 * @param {any[]} vaults
 * @param {Map<string, any>} vaultMap
 */
async function drawItemView(inner, vaults, vaultMap) {
  if (!selectedItem) {
    const empty = el("div", "", "empty-state");
    const ring = el("div", "", "empty-vault-ring");
    ring.append(icon(ICONS.lock, 40));
    const activeVault = navSection === "vault" ? vaultMap.get(selectedVault) : null;
    empty.append(
      ring,
      el("h3", activeVault ? activeVault.name : "Sélectionnez un élément"),
      el(
        "p",
        activeVault
          ? activeVault.kind === "personal"
            ? "Votre coffre Personnel est toujours disponible sur ce Mac."
            : "Coffre partagé chiffré de bout en bout."
          : "Choisissez un identifiant dans la liste ou créez-en un nouveau.",
      ),
    );
    const actions = el("div", "", "actions-row");
    const cta = el("button", "Nouvel élément", "btn btn-primary");
    cta.type = "button";
    cta.addEventListener("click", () => {
      editingItem = null;
      activeView = "editor";
      draw().catch(() => {});
    });
    actions.append(cta);

    if (activeVault && activeVault.kind === "shared") {
      const shareBtn = el("button", "Partager ce coffre", "btn btn-secondary");
      shareBtn.type = "button";
      shareBtn.addEventListener("click", () => {
        activeView = "share";
        draw().catch(() => {});
      });
      actions.append(shareBtn);

      if (activeVault.role === "owner") {
        const delVault = el("button", "Supprimer ce coffre", "btn btn-danger");
        delVault.type = "button";
        delVault.addEventListener("click", async () => {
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
    }
    empty.append(actions);
    inner.append(empty);
    return;
  }

  const item = await api({ cmd: "get_item", item_id: selectedItem });
  const itemVault = vaultMap.get(item.vault_id);

  const head = el("div", "", "detail-head");
  const identity = el("div", "", "detail-identity");
  identity.append(el("div", initials(item.title), "avatar avatar-lg"));
  const titleWrap = el("div");
  titleWrap.append(el("h2", item.title || "Sans titre", "detail-title"));
  if (item.urls?.[0]) titleWrap.append(el("p", item.urls[0], "detail-sub"));
  if (itemVault) titleWrap.append(el("span", itemVault.name, "vault-pill"));
  identity.append(titleWrap);

  const actions = el("div", "", "actions-row");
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
    editingItem = item;
    activeView = "editor";
    draw().catch(() => {});
  });

  const deleteBtn = el("button", "Supprimer", "btn btn-danger btn-sm");
  deleteBtn.type = "button";
  deleteBtn.addEventListener("click", async () => {
    await api({ cmd: "delete_item", item_id: item.id });
    selectedItem = "";
    showToast("Élément supprimé.");
    await draw();
  });

  actions.append(favBtn, editBtn, deleteBtn);
  head.append(identity, actions);

  const card = el("div", "", "group-card");

  if (item.username || item.kind === "login") {
    const userRow = el("div", "", "group-row");
    const userCopy = el("div", "", "group-copy");
    userCopy.append(
      el("span", "Identifiant", "group-label"),
      el("span", item.username || "-", "group-value"),
    );
    const copyUser = el("button", "Copier", "btn btn-secondary btn-sm");
    copyUser.type = "button";
    copyUser.disabled = !item.username;
    copyUser.addEventListener("click", async () => {
      await api({ cmd: "copy", text: item.username });
      copiedToast("Identifiant");
    });
    userRow.append(userCopy, copyUser);
    card.append(userRow);
  }

  if (item.password || item.kind === "login") {
    const passRow = el("div", "", "group-row");
    const passCopy = el("div", "", "group-copy");
    let revealed = Boolean(currentSettings?.always_reveal_passwords);
    const passVal = el(
      "span",
      revealed ? item.password || "-" : "••••••••••••",
      "group-value group-value-mono",
    );
    passCopy.append(el("span", "Mot de passe", "group-label"), passVal);
    const passBtns = el("div", "", "actions-row");
    const revealBtn = el("button", "", "btn-icon");
    revealBtn.type = "button";
    revealBtn.title = "Afficher ou masquer";
    revealBtn.append(icon(revealed ? ICONS.eyeOff : ICONS.eye, 16));
    revealBtn.addEventListener("click", () => {
      revealed = !revealed;
      passVal.textContent = revealed ? item.password : "••••••••••••";
      revealBtn.replaceChildren(icon(revealed ? ICONS.eyeOff : ICONS.eye, 16));
    });
    const copyPass = el("button", "Copier", "btn btn-primary btn-sm");
    copyPass.type = "button";
    copyPass.disabled = !item.password;
    copyPass.addEventListener("click", async () => {
      await api({ cmd: "copy", text: item.password });
      copiedToast("Mot de passe");
    });
    passBtns.append(revealBtn, copyPass);
    passRow.append(passCopy, passBtns);
    card.append(passRow);
  }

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
      copiedToast("Code 2FA");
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

/**
 * @param {HTMLElement} inner
 * @param {any[]} vaults
 */
function drawEditorView(inner, vaults) {
  const isEdit = Boolean(editingItem);
  const head = el("div", "", "detail-head");
  head.append(el("h2", isEdit ? "Modifier l'élément" : "Nouvel élément", "detail-title"));
  const cancel = el("button", "Annuler", "btn btn-ghost btn-sm");
  cancel.type = "button";
  cancel.addEventListener("click", () => {
    editingItem = null;
    activeView = "item";
    draw().catch(() => {});
  });
  head.append(cancel);

  const card = el("form", "", "section-card");

  const vaultSelect = document.createElement("select");
  vaultSelect.className = "input";
  const targetVaultId = editingItem?.vault_id || selectedVault || vaults[0]?.id || "";
  for (const v of vaults) {
    const opt = document.createElement("option");
    opt.value = v.id;
    opt.textContent = v.name;
    opt.selected = v.id === targetVaultId;
    vaultSelect.append(opt);
  }
  vaultSelect.disabled = isEdit;

  const kindSelect = document.createElement("select");
  kindSelect.className = "input";
  for (const [val, label] of [
    ["login", "Connexion"],
    ["securenote", "Note sécurisée"],
    ["card", "Carte"],
  ]) {
    const opt = document.createElement("option");
    opt.value = val;
    opt.textContent = label;
    opt.selected = (editingItem?.kind || "login") === val;
    kindSelect.append(opt);
  }

  const title = document.createElement("input");
  title.className = "input";
  title.placeholder = "Ex. Banque, GitHub, Mail…";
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

  const favSwitch = createSwitchRow("Favori", "Épingler cet élément dans Favoris", Boolean(editingItem?.favorite));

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
    field("Coffre", vaultSelect),
    field("Catégorie", kindSelect),
    field("Titre", title),
    field("Identifiant", username),
    field("Mot de passe", passRow),
    field("Site web", url),
    field("Code 2FA (TOTP)", totp),
    field("Notes", notes),
    favSwitch.row,
    errorBox,
    el("div", "", "actions-row"),
  );
  card.lastElementChild?.append(save);

  card.addEventListener("submit", async (event) => {
    event.preventDefault();
    const chosenVault = vaultSelect.value || selectedVault;
    if (!chosenVault) return;
    errorBox.hidden = true;
    try {
      const saved = await api({
        cmd: "put_item",
        vault_id: chosenVault,
        item: {
          id: editingItem?.id || null,
          kind: kindSelect.value,
          title: title.value.trim() || "Sans titre",
          urls: url.value.trim() ? [url.value.trim()] : [],
          username: username.value.trim(),
          password: password.value,
          totp_uri: totp.value.trim() || null,
          notes: notes.value,
          custom_fields: [],
          favorite: favSwitch.input.checked,
        },
      });
      password.value = "";
      editingItem = null;
      selectedVault = chosenVault;
      selectedItem = saved.id;
      activeView = "item";
      showToast(isEdit ? "Élément mis à jour." : "Élément enregistré.");
      await draw();
    } catch (error) {
      errorBox.textContent = errorMessage(error);
      errorBox.hidden = false;
    }
  });

  inner.append(head, card);
  title.focus();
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
    el("p", "Outils locaux en Rust pour vos workflows développeur et agents IA.", "detail-sub"),
  );
  identity.append(badge, titleWrap);
  head.append(identity);

  const grid = el("div", "", "dev-grid");

  /* Card 1: MCP Server */
  const mcpCard = el("div", "", "dev-card");
  const mcpHead = el("div", "", "dev-card-head");
  const mcpTitle = el("div", "", "dev-card-title-row");
  const mcpIc = el("span", "", "dev-badge mint");
  mcpIc.append(icon(ICONS.mcp, 17));
  mcpTitle.append(mcpIc, el("h3", "MCP Server"));
  const mcpStatus = el(
    "span",
    status.settings?.mcp_enabled ? "Actif" : "Désactivé",
    `status-pill ${status.settings?.mcp_enabled ? "on" : "off"}`,
  );
  mcpHead.append(mcpTitle, mcpStatus);
  mcpCard.append(
    mcpHead,
    el(
      "p",
      "Serveur MCP local stdio (vault-mcp) branché sur le socket chiffré de LocalVault. Compatible McpHub et assistants IA.",
    ),
  );
  const mcpActions = el("div", "", "actions-row");
  const openMcpSettings = el("button", "Configurer MCP →", "btn btn-secondary btn-sm");
  openMcpSettings.type = "button";
  openMcpSettings.addEventListener("click", () => {
    settingsTab = "developer";
    settingsOpen = true;
    draw().catch(() => {});
  });
  const copyMcpCfg = el("button", "Copier config McpHub", "btn btn-ghost btn-sm");
  copyMcpCfg.type = "button";
  copyMcpCfg.addEventListener("click", async () => {
    await api({ cmd: "copy", text: mcpConfigSnippet(status) });
    showToast("Configuration MCP copiée.");
  });
  mcpActions.append(openMcpSettings, copyMcpCfg);
  mcpCard.append(mcpActions);

  /* Card 2: CLI */
  const cliCard = el("div", "", "dev-card");
  const cliHead = el("div", "", "dev-card-title-row");
  const cliIc = el("span", "", "dev-badge slate");
  cliIc.append(icon(ICONS.terminal, 17));
  cliHead.append(cliIc, el("h3", "CLI"));
  const cliPath = status.cli_path || "vault-cli";
  cliCard.append(
    cliHead,
    el("p", "Accédez à vos coffres LocalVault depuis le terminal en Rust natif sans serveur externe."),
    el("pre", `${cliPath} list --vault Personnel`, "code-block"),
  );
  const cliActions = el("div", "", "actions-row");
  const copyCli = el("button", "Copier la commande", "btn btn-secondary btn-sm");
  copyCli.type = "button";
  copyCli.addEventListener("click", async () => {
    await api({ cmd: "copy", text: `${cliPath} list --vault Personnel` });
    showToast("Commande CLI copiée.");
  });
  cliActions.append(copyCli);
  cliCard.append(cliActions);

  /* Card 3: Extension Chrome */
  const chromeCard = el("div", "", "dev-card");
  const chromeHead = el("div", "", "dev-card-title-row");
  const chromeIc = el("span", "", "dev-badge blue");
  chromeIc.append(icon(ICONS.globe, 17));
  chromeHead.append(chromeIc, el("h3", "Extension Chrome"));
  chromeCard.append(
    chromeHead,
    el("p", "Remplissage local par Native Messaging chiffré. Aucun port HTTP ouvert sur localhost."),
  );
  const chromeBtn = el("button", "Afficher l'hôte Chrome →", "btn btn-secondary btn-sm");
  chromeBtn.type = "button";
  chromeBtn.addEventListener("click", () => {
    activeView = "chrome";
    draw().catch(() => {});
  });
  const chromeActions = el("div", "", "actions-row");
  chromeActions.append(chromeBtn);
  chromeCard.append(chromeActions);

  /* Card 4: Générateur */
  const genCard = el("div", "", "dev-card");
  const genHead = el("div", "", "dev-card-title-row");
  const genIc = el("span", "", "dev-badge amber");
  genIc.append(icon(ICONS.key, 17));
  genHead.append(genIc, el("h3", "Générateur"));
  genCard.append(
    genHead,
    el("p", "Générez des mots de passe cryptographiques forts avec entropie système locale."),
  );
  const genBtn = el("button", "Ouvrir le générateur →", "btn btn-secondary btn-sm");
  genBtn.type = "button";
  genBtn.addEventListener("click", () => {
    activeView = "generator";
    draw().catch(() => {});
  });
  const genActions = el("div", "", "actions-row");
  genActions.append(genBtn);
  genCard.append(genActions);

  grid.append(mcpCard, cliCard, chromeCard, genCard);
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
 * @param {HTMLElement} inner
 * @param {any} status
 * @param {any[]} vaults
 */
async function drawToolWorkspace(inner, status, vaults) {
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
async function drawShareView(inner, vaults) {
  const currentVault = vaults.find((vault) => vault.id === selectedVault) || vaults[0];
  const head = toolHeader(
    "Partage de coffre",
    currentVault
      ? `Coffre actif : ${currentVault.name}. LocalVault n'envoie aucun email, vous transmettez le fichier vous-même.`
      : "Sélectionnez un coffre à gauche.",
  );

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
    if (!currentVault) return;
    inviteErr.hidden = true;
    try {
      const result = await api({
        cmd: "share_invite",
        vault_id: currentVault.id,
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
    el("p", "Les éléments arriveront dès que les deux appareils seront sur le même Wi-Fi.", "section-desc"),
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
    if (!currentVault) return;
    const rows = await api({ cmd: "list_members", vault_id: currentVault.id });
    const visible = rows.filter((/** @type {any} */ member) => !member.removed);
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
          await api({ cmd: "revoke_member", vault_id: currentVault.id, ed25519: member.ed25519 });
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

/**
 * @param {HTMLElement} inner
 * @param {any[]} vaults
 */
function drawImportView(inner, vaults) {
  const head = toolHeader(
    "Import 1Password",
    "Collez votre export CSV. Tout reste chiffré en local sur ce Mac.",
  );

  const card = el("div", "", "section-card");
  const vaultSelect = document.createElement("select");
  vaultSelect.className = "input";
  for (const v of vaults) {
    const opt = document.createElement("option");
    opt.value = v.id;
    opt.textContent = v.name;
    opt.selected = v.id === selectedVault;
    vaultSelect.append(opt);
  }
  const csv = document.createElement("textarea");
  csv.className = "input input-mono";
  csv.placeholder = "Coller ici le contenu CSV exporté depuis 1Password…";
  const errBox = el("p", "", "gate-error");
  errBox.hidden = true;
  const runBtn = el("button", "Importer dans ce coffre", "btn btn-primary");
  runBtn.type = "button";
  runBtn.addEventListener("click", async () => {
    const target = vaultSelect.value || selectedVault;
    if (!target || !csv.value.trim()) return;
    errBox.hidden = true;
    try {
      const result = await api({ cmd: "import_csv", vault_id: target, csv: csv.value });
      csv.value = "";
      showToast(`${result.count} élément(s) importé(s).`);
      activeView = "item";
      await draw();
    } catch (error) {
      errBox.textContent = errorMessage(error);
      errBox.hidden = false;
    }
  });
  const row = el("div", "", "actions-row");
  row.append(runBtn);
  card.append(vaultSelect, csv, errBox, row);
  inner.append(head, card);
}

/** @param {any} status */
function drawSettingsModal(status) {
  const settings = status.settings || currentSettings || {};
  const backdrop = el("div", "", "modal-backdrop");
  backdrop.addEventListener("click", (event) => {
    if (event.target === backdrop) {
      settingsOpen = false;
      draw().catch(() => {});
    }
  });

  const modal = el("div", "", "settings-modal");
  const side = el("nav", "", "settings-sidebar");
  const sideTitle = el("div", "", "settings-sidebar-title");
  sideTitle.append(el("span", "Réglages"));
  side.append(sideTitle);

  /** @type {Array<{id: typeof settingsTab, label: string, ic: string, color: string}>} */
  const tabs = [
    { id: "general", label: "Général", ic: ICONS.gear, color: "c-blue" },
    { id: "appearance", label: "Apparence", ic: ICONS.palette, color: "c-pink" },
    { id: "security", label: "Sécurité", ic: ICONS.lock, color: "c-amber" },
    { id: "browser", label: "Navigateur", ic: ICONS.globe, color: "c-gray" },
    { id: "shortcuts", label: "Raccourcis clavier", ic: ICONS.keyboard, color: "c-slate" },
    { id: "developer", label: "Développeur", ic: ICONS.code, color: "c-green" },
    { id: "advanced", label: "Avancé", ic: ICONS.sliders, color: "c-teal" },
    { id: "about", label: "À propos", ic: ICONS.info, color: "c-indigo" },
  ];

  for (const tab of tabs) {
    const btn = el("button", "", `settings-tab${settingsTab === tab.id ? " active" : ""}`);
    btn.type = "button";
    const ic = el("span", "", `settings-icon ${tab.color}`);
    ic.append(icon(tab.ic, 14));
    btn.append(ic, el("span", tab.label));
    btn.addEventListener("click", () => {
      settingsTab = tab.id;
      draw().catch(() => {});
    });
    side.append(btn);
  }

  const body = el("div", "", "settings-body");
  const currentTabInfo = tabs.find((t) => t.id === settingsTab) || tabs[0];
  const header = el("div", "", "settings-header");
  header.append(el("h2", currentTabInfo.label));
  const closeBtn = el("button", "", "btn-icon");
  closeBtn.type = "button";
  closeBtn.setAttribute("aria-label", "Fermer les réglages");
  closeBtn.append(icon(ICONS.close, 16));
  closeBtn.addEventListener("click", () => {
    settingsOpen = false;
    draw().catch(() => {});
  });
  header.append(closeBtn);

  const pane = el("div", "", "settings-pane");
  renderSettingsPane(pane, status, settings);

  body.append(header, pane);
  modal.append(side, body);
  backdrop.append(modal);
  app?.append(backdrop);
}

/**
 * @param {HTMLElement} pane
 * @param {any} status
 * @param {any} settings
 */
function renderSettingsPane(pane, status, settings) {
  if (settingsTab === "general") {
    const grp = el("div", "", "setting-group");
    const menuBar = createSwitchRow(
      "Conserver LocalVault dans la barre de menus",
      "Fermer la fenêtre garde le coffre déverrouillé en mémoire jusqu'au verrouillage manuel ou au redémarrage du Mac.",
      Boolean(settings.keep_in_menu_bar),
      { plain: true },
    );
    menuBar.input.addEventListener("change", async () => {
      await updateSettings({ keep_in_menu_bar: menuBar.input.checked });
      showToast("Préférence barre de menus enregistrée.");
    });

    const loginStart = createSwitchRow(
      "Démarrer à la connexion",
      "Lance LocalVault automatiquement à l'ouverture de session macOS.",
      Boolean(settings.launch_at_login),
      { plain: true },
    );
    loginStart.input.addEventListener("change", async () => {
      try {
        await updateSettings({ launch_at_login: loginStart.input.checked });
        showToast("Démarrage à la connexion mis à jour.");
      } catch (error) {
        loginStart.input.checked = !loginStart.input.checked;
        showToast(errorMessage(error));
      }
    });
    grp.append(menuBar.row, loginStart.row);

    const defGrp = el("div", "", "setting-group");
    defGrp.append(el("h3", "Par défaut"));
    const openRow = el("div", "", "setting-row");
    openRow.append(el("span", "Ouvrir LocalVault sur"));
    const openSel = document.createElement("select");
    openSel.className = "input input-compact";
    for (const [val, label] of [
      ["all", "Tous les éléments"],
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
    defGrp.append(openRow);

    pane.append(grp, defGrp);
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
    const unlockGrp = el("div", "", "setting-group");
    unlockGrp.append(el("h3", "Déverrouillage"));
    const touchRow = el("div", "", "setting-row");
    const touchCopy = el("div", "", "setting-row-copy");
    touchCopy.append(
      el("span", "Touch ID", "switch-title"),
      el(
        "span",
        status.touch_id
          ? "Activé sur ce Mac (stocké dans le Trousseau local)."
          : "Désactivé. Cochez Touch ID lors du prochain déverrouillage pour l'activer.",
        "switch-desc",
      ),
    );
    touchRow.append(touchCopy);
    if (status.touch_id) {
      const disableBtn = el("button", "Désactiver", "btn btn-secondary btn-sm");
      disableBtn.type = "button";
      disableBtn.addEventListener("click", async () => {
        await api({ cmd: "disable_touch_id" });
        showToast("Touch ID désactivé.");
        await draw();
      });
      touchRow.append(disableBtn);
    }
    unlockGrp.append(touchRow);

    const autoGrp = el("div", "", "setting-group");
    autoGrp.append(el("h3", "Verrouillage automatique"));
    const idleRow = el("div", "", "setting-row");
    const idleCopy = el("div", "", "setting-row-copy");
    idleCopy.append(
      el("span", "Verrouiller après inactivité", "switch-title"),
      el("span", "Choisissez Jamais pour ne redemander Touch ID qu'au redémarrage du Mac ou sur Verrouiller.", "switch-desc"),
    );
    const idleSel = document.createElement("select");
    idleSel.className = "input input-compact";
    for (const [val, label] of [
      ["0", "Jamais"],
      ["1", "1 minute"],
      ["5", "5 minutes"],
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
    idleRow.append(idleCopy, idleSel);
    autoGrp.append(idleRow);

    const clipGrp = el("div", "", "setting-group");
    clipGrp.append(el("h3", "Presse-papiers & champs masqués"));
    const clipRow = el("div", "", "setting-row");
    clipRow.append(el("span", "Effacer les secrets copiés après", "switch-title"));
    const clipSel = document.createElement("select");
    clipSel.className = "input input-compact";
    for (const [val, label] of [
      ["0", "Jamais"],
      ["30", "30 secondes"],
      ["60", "60 secondes"],
      ["90", "90 secondes"],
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
    clipRow.append(clipSel);

    const revealSwitch = createSwitchRow(
      "Toujours afficher les mots de passe",
      "Affiche les mots de passe en clair dans la fiche détail sans cliquer sur l'œil.",
      Boolean(settings.always_reveal_passwords),
      { plain: true },
    );
    revealSwitch.input.addEventListener("change", async () => {
      await updateSettings({ always_reveal_passwords: revealSwitch.input.checked });
      await draw();
    });
    clipGrp.append(clipRow, revealSwitch.row);

    pane.append(unlockGrp, autoGrp, clipGrp);
    return;
  }

  if (settingsTab === "browser") {
    const grp = el("div", "", "setting-group");
    grp.append(
      el("h3", "Extension Chrome"),
      el(
        "p",
        "Connecte l'extension Chrome LocalVault à cette application via la messagerie native chiffrée, sans aucun serveur HTTP.",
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
    const installBtn = el("button", "Installer le manifeste navigateur", "btn btn-primary");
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
    grp.append(host, ext, actions);

    const authGrp = el("div", "", "setting-group");
    authGrp.append(
      el("h3", "Clients autorisés"),
      el(
        "p",
        `${status.trusted_hosts_count || 0} client(s) local(aux) autorisé(s) sur le socket IPC.`,
        "section-desc",
      ),
    );
    pane.append(grp, authGrp);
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

  if (settingsTab === "developer") {
    const devGrp = el("div", "", "setting-group");
    devGrp.append(el("h3", "LocalVault pour les développeurs"));
    const showDev = createSwitchRow(
      "Afficher la section Développeur",
      "Affiche l'entrée Développeur dans la barre latérale (CLI, MCP, Chrome, Générateur).",
      Boolean(settings.show_developer),
      { plain: true },
    );
    showDev.input.addEventListener("change", async () => {
      await updateSettings({ show_developer: showDev.input.checked });
      await draw();
    });
    devGrp.append(showDev.row);

    const mcpGrp = el("div", "", "setting-group");
    mcpGrp.append(el("h3", "Intégration MCP"));
    const mcpToggle = createSwitchRow(
      "Intégrer avec les clients MCP",
      "Autorise vault-mcp (ex. via McpHub) à lire vos coffres quand LocalVault est déverrouillé.",
      Boolean(settings.mcp_enabled),
      { plain: true },
    );
    mcpToggle.input.addEventListener("change", async () => {
      await updateSettings({ mcp_enabled: mcpToggle.input.checked });
      showToast(mcpToggle.input.checked ? "Intégration MCP activée." : "Intégration MCP désactivée.");
      await draw();
    });

    const clearBtn = el("button", "Effacer les autorisations MCP", "btn btn-secondary btn-sm");
    clearBtn.type = "button";
    clearBtn.addEventListener("click", async () => {
      await api({ cmd: "clear_mcp_auth" });
      showToast("Autorisations MCP effacées.");
      await draw();
    });

    const snippet = el("pre", mcpConfigSnippet(status), "code-block");
    const copySnippet = el("button", "Copier la configuration MCP", "btn btn-secondary btn-sm");
    copySnippet.type = "button";
    copySnippet.addEventListener("click", async () => {
      await api({ cmd: "copy", text: mcpConfigSnippet(status) });
      showToast("Configuration MCP copiée.");
    });
    const mcpBtns = el("div", "", "actions-row");
    mcpBtns.append(copySnippet, clearBtn);

    mcpGrp.append(mcpToggle.row, snippet, mcpBtns);
    pane.append(devGrp, mcpGrp);
    return;
  }

  if (settingsTab === "advanced") {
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
    row.append(exportBtn);
    backupGrp.append(pass, err, row);

    const pathGrp = el("div", "", "setting-group");
    pathGrp.append(
      el("h3", "Base locale"),
      el("pre", status.path || "~/.localvault/vault.db", "code-block"),
    );
    pane.append(backupGrp, pathGrp);
    return;
  }

  /* About */
  const about = el("div", "", "about-hero");
  const emblem = el("div", "", "gate-emblem");
  emblem.append(icon(ICONS.lock, 26));
  about.append(
    emblem,
    el("h2", "LocalVault", "gate-title"),
    el("p", `LocalVault pour Mac · version ${status.version || "0.1.0"}`, "detail-sub"),
    el(
      "p",
      "Gestionnaire de mots de passe 100 % local écrit en Rust. Zéro compte, zéro cloud, zéro relais externe. Licence open source Apache-2.0.",
      "section-desc",
    ),
  );
  pane.append(about);
}

/* Global interactions & keyboard shortcuts */
document.addEventListener("click", () => {
  if (accountMenuOpen) {
    accountMenuOpen = false;
    draw().catch(() => {});
  }
});

document.addEventListener("keydown", (event) => {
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
  if (mod && event.key.toLowerCase() === "n" && !settingsOpen) {
    event.preventDefault();
    editingItem = null;
    if (navSection === "developer") navSection = "all";
    activeView = "editor";
    draw().catch(() => {});
    return;
  }
  if (event.key === "Escape") {
    if (settingsOpen) {
      settingsOpen = false;
      draw().catch(() => {});
    } else if (accountMenuOpen) {
      accountMenuOpen = false;
      draw().catch(() => {});
    }
  }
});

/* Sync UI if locked from macOS menu bar or idle timer */
const tauriEvent = /** @type {any} */ (window).__TAURI__?.event;
if (tauriEvent?.listen) {
  tauriEvent.listen("vault-locked", () => {
    selectedItem = "";
    activeView = "item";
    settingsOpen = false;
    accountMenuOpen = false;
    initialViewApplied = false;
    draw().catch(() => {});
  });
}

draw().catch((error) => {
  if (!app) return;
  const wrap = el("section", "", "gate-screen");
  const card = el("div", "", "gate-card");
  card.append(el("h1", "LocalVault", "gate-title"), el("p", errorMessage(error), "gate-error"));
  wrap.append(card);
  app.replaceChildren(wrap);
});
