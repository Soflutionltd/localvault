const ext = globalThis.browser || globalThis.chrome;
const root = document.querySelector("#options-root");

let activeSection = location.hash.replace("#", "") || "general";
let prefs = {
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
  enabledVaultIds: [],
  excludedDomains: [],
};
let browserOverride = {
  supported: false,
  controlled: false,
  blockedByOther: false,
  blockedByPolicy: false,
};
let status = {
  unlocked: false,
  browserLocked: false,
  hostMissing: false,
  offline: false,
  browserRestricted: false,
  browserAutofillOnly: false,
  browserShowBadge: true,
};
let vaults = [];

function el(tag, text = "", className = "") {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function send(message) {
  return new Promise((resolve) => {
    if (!ext || !ext.runtime || !ext.runtime.id || typeof ext.runtime.sendMessage !== "function") {
      resolve(null);
      return;
    }
    try {
      ext.runtime.sendMessage(message, (res) => {
        try {
          void ext?.runtime?.lastError;
        } catch {}
        resolve(res ?? null);
      });
    } catch {
      resolve(null);
    }
  });
}

async function savePrefs(patch) {
  if (loading) return;
  const res = await send({ cmd: "set-prefs", prefs: patch });
  if (res?.ok) prefs = { ...prefs, ...res.prefs };
  if (res && res.browserOverride) {
    browserOverride = res.browserOverride;
  }
  draw();
}

function makeToggleRow(title, desc, checked, onChange, disabled = false) {
  const row = el("div", "", "row");
  const text = el("div", "");
  text.append(el("div", title, "row-title"));
  if (desc) text.append(el("p", desc, "row-desc"));

  const sw = el("label", "", "switch");
  const input = document.createElement("input");
  input.type = "checkbox";
  input.checked = Boolean(checked);
  input.disabled = Boolean(disabled);
  input.addEventListener("change", () => onChange(input.checked));
  sw.append(input, el("span", "", "slider"));

  row.append(text, sw);
  return row;
}

async function load() {
  const [p, s, bo] = await Promise.all([
    send({ cmd: "get-prefs" }),
    send({ cmd: "status" }),
    send({ cmd: "get-browser-override-status" }),
  ]);
  if (p) prefs = { ...prefs, ...p };
  if (bo) browserOverride = bo;
  status = {
    unlocked: Boolean(s && s.unlocked),
    browserLocked: Boolean(s && s.browser_locked),
    hostMissing: Boolean(s && s.hostMissing),
    offline: Boolean(s && s.offline),
    browserRestricted: Boolean(s && s.browser_restricted),
    browserAutofillOnly: Boolean(s && s.browser_autofill_only),
    browserShowBadge: !s || s.browser_show_badge !== false,
  };
  if (status.unlocked) {
    const vRes = await send({ cmd: "vaults", ignoreVaultFilter: true });
    vaults = vRes && Array.isArray(vRes.vaults) ? vRes.vaults : [];
  } else {
    vaults = [];
  }
}

const desktopPage = "https://lobby.antoinep-templates.workers.dev/apps/localvault";
const iphonePage = "https://apps.apple.com/app/id6846352307";

function renderDownloads() {
  const language = (ext.i18n?.getUILanguage?.() || navigator.language || "en").split("-")[0];
  const labels = {
    en: ["LocalVault on your computer", "Install the desktop app to use autofill in this browser.", "Download from Lobby Suite", "Scan to install on iPhone", "Open in the App Store"],
    fr: ["LocalVault sur ordinateur", "Installez l’application de bureau pour utiliser le remplissage automatique dans ce navigateur.", "Télécharger sur Lobby Suite", "Scannez pour installer sur iPhone", "Ouvrir dans l’App Store"],
    es: ["LocalVault en tu ordenador", "Instala la aplicación de escritorio para usar el autorrelleno en este navegador.", "Descargar desde Lobby Suite", "Escanea para instalar en el iPhone", "Abrir en el App Store"],
    it: ["LocalVault sul computer", "Installa l’app desktop per usare la compilazione automatica in questo browser.", "Scarica da Lobby Suite", "Scansiona per installare su iPhone", "Apri nell’App Store"],
    de: ["LocalVault auf dem Computer", "Installiere die Desktop-App, um das automatische Ausfüllen in diesem Browser zu nutzen.", "Von Lobby Suite herunterladen", "Zum Installieren auf dem iPhone scannen", "Im App Store öffnen"],
    pt: ["LocalVault no computador", "Instale a aplicação de computador para usar o preenchimento automático neste navegador.", "Descarregar na Lobby Suite", "Leia o código para instalar no iPhone", "Abrir na App Store"],
  };
  const [title, help, download, scan, store] = labels[language] || labels.en;
  const link = (url, label, style) => {
    const anchor = el("a", label, style);
    anchor.href = url;
    anchor.target = "_blank";
    anchor.rel = "noopener noreferrer";
    return anchor;
  };
  const section = el("section", "", "downloads");
  section.lang = labels[language] ? language : "en";
  const desktop = el("div", "", "desktop-download");
  desktop.append(el("div", title, "row-title"), el("p", help, "row-desc"),
    link(desktopPage, download, "btn"), el("div", "Mac · Windows · Linux", "row-desc"));
  const mobile = link(iphonePage, "", "mobile-download");
  mobile.title = store;
  const qr = el("img");
  qr.src = "icons/localvault-iphone.png";
  qr.width = qr.height = 111;
  qr.alt = store;
  mobile.append(qr, el("span", scan));
  section.append(desktop, mobile);
  return section;
}

let loading = true;

function renderGeneral(main) {
  main.append(el("h2", "Général"), renderDownloads());
  if (loading) return;

  main.append(
    makeToggleRow(
      "Intégrer cette extension à l'application de bureau LocalVault",
      "Lorsque l'extension et l'application de bureau sont connectées, elles se verrouillent et se déverrouillent ensemble via la messagerie native chiffrée (aucun serveur HTTP).",
      prefs.desktopIntegration,
      (val) => savePrefs({ desktopIntegration: val }),
    ),
  );

  const statusLine = el("div", "", "status-line");
  const label = status.unlocked
    ? "État de l'intégration : Connecté à LocalVault"
    : status.hostMissing
      ? "État de l'intégration : Hôte natif non installé"
      : status.offline
        ? "État de l'intégration : LocalVault non ouvert sur cet ordinateur"
        : status.browserLocked
          ? "État de l'intégration : Extension verrouillée dans ce navigateur"
          : "État de l'intégration : Coffre verrouillé";
  statusLine.append(el("span", label), el("span", "", `dot${status.unlocked ? "" : " warn"}`));
  main.append(statusLine);

  main.append(el("h3", "Verrouillage dans ce navigateur"));

  const autoLockRow = el("div", "", "row");
  const autoLockText = el("div", "");
  autoLockText.append(
    el("div", "Verrouillage automatique de l'extension", "row-title"),
    el(
      "p",
      "L'extension suit automatiquement le verrouillage de LocalVault Desktop (veille, écran verrouillé ou délai d'inactivité). Vous pouvez aussi choisir un délai plus court propre à ce navigateur.",
      "row-desc",
    ),
  );
  const autoLockSelect = document.createElement("select");
  autoLockSelect.className = "select-input";
  autoLockSelect.setAttribute("aria-label", "Verrouillage automatique de l'extension");
  for (const [val, text] of [
    [0, "Suivre LocalVault Desktop"],
    [5, "Après 5 minutes"],
    [15, "Après 15 minutes"],
    [30, "Après 30 minutes"],
    [60, "Après 1 heure"],
  ]) {
    const opt = document.createElement("option");
    opt.value = String(val);
    opt.textContent = text;
    if (Number(prefs.browserAutoLockMinutes || 0) === val) opt.selected = true;
    autoLockSelect.append(opt);
  }
  autoLockSelect.addEventListener("change", () => {
    savePrefs({ browserAutoLockMinutes: Number(autoLockSelect.value) || 0 });
  });
  autoLockRow.append(autoLockText, autoLockSelect);
  main.append(autoLockRow);

  const lockActions = el("div", "", "lock-actions-row");
  const lockAllBtn = el("button", "Verrouiller LocalVault", "btn btn-secondary");
  lockAllBtn.type = "button";
  lockAllBtn.disabled = !status.unlocked && !status.browserLocked;
  lockAllBtn.addEventListener("click", async () => {
    await send({ cmd: "lock" });
    await load();
    draw();
  });

  lockActions.append(lockAllBtn);
  main.append(lockActions);

  main.append(
    el("h3", "Coffres actifs dans ce navigateur"),
    el(
      "p",
      status.browserRestricted
        ? "Mode restreint actif : la liste des coffres autorisés et le masquage des mots de passe sont verrouillés depuis LocalVault Desktop (Réglages > Navigateur)."
        : "Choisissez les coffres utilisés pour l'auto-remplissage et la recherche dans ce profil de navigateur. Si aucun coffre n'est coché spécifiquement, tous vos coffres sont actifs.",
      "row-desc",
    ),
  );

  const list = el("div", "", "card-list");
  if (!vaults.length) {
    const empty = el("div", "", "vault-row");
    empty.append(
      el(
        "span",
        status.unlocked
          ? "Aucun coffre trouvé."
          : "Déverrouillez LocalVault sur votre ordinateur pour sélectionner vos coffres.",
        "vault-kind",
      ),
    );
    list.append(empty);
  } else {
    const enabledSet = new Set(prefs.enabledVaultIds || []);
    const allActive = enabledSet.size === 0;
    for (const v of vaults) {
      const row = el("label", "", "vault-row");
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.checked = status.browserRestricted ? true : allActive || enabledSet.has(v.id);
      cb.disabled = Boolean(status.browserRestricted);
      cb.addEventListener("change", () => {
        if (status.browserRestricted) return;
        const next = new Set(allActive ? vaults.map((item) => item.id) : enabledSet);
        if (cb.checked) next.add(v.id);
        else next.delete(v.id);
        // If all vaults are checked, store [] (= all vaults automatically)
        const normalized = next.size === vaults.length || next.size === 0 ? [] : [...next];
        savePrefs({ enabledVaultIds: normalized });
      });
      const badgeLabel = v.autofill_only
        ? "Remplissage seul"
        : v.kind === "shared"
          ? "Partagé"
          : "Personnel";
      row.append(
        cb,
        LocalVaultVaults.vaultImage(v),
        el("span", v.name, "vault-name"),
        el("span", badgeLabel, "vault-kind"),
      );
      list.append(row);
    }
  }
  main.append(list);
}

function renderAutofill(main) {
  main.append(el("h2", "Remplir automatiquement et enregistrer"));
  main.append(
    makeToggleRow(
      "Afficher la pastille de connexion en haut des pages de connexion",
      "Propose l'identifiant du site en haut de la page, avec un bouton Connexion en un clic, « Autres identifiants » et une recherche.",
      prefs.showQuickSignInBanner !== false,
      (val) => savePrefs({ showQuickSignInBanner: val }),
    ),
    makeToggleRow(
      "Afficher l'icône LocalVault dans les champs détectés",
      "Ajoute une icône discrète dans les champs de connexion, d'identité (prénom, nom, adresse) et de carte bancaire.",
      prefs.showInlineIcons,
      (val) => savePrefs({ showInlineIcons: val }),
    ),
    makeToggleRow(
      "Proposer d'enregistrer ou de mettre à jour un identifiant",
      "Affiche une bannière flottante en haut à droite après la soumission d'un nouveau compte ou d'un nouveau mot de passe.",
      prefs.showSaveBanner,
      (val) => savePrefs({ showSaveBanner: val }),
    ),
    makeToggleRow(
      "Autoriser le remplissage des cartes dans les iframes de paiement",
      "Permet de remplir Stripe Elements, Adyen, Braintree ou PayPal en un clic (strictement sur clic explicite, jamais pour les mots de passe).",
      prefs.allowPaymentIframes,
      (val) => savePrefs({ allowPaymentIframes: val }),
    ),
    makeToggleRow(
      "Cliquer automatiquement sur « Se connecter » après le remplissage",
      "Valide automatiquement le formulaire de connexion après le remplissage des champs (désactivable ici ou par site ; jamais sur une inscription ou un CAPTCHA).",
      prefs.defaultAutosubmit !== false,
      (val) => savePrefs({ defaultAutosubmit: val, defaultAutosubmitExplicit: true }),
    ),
  );

  main.append(
    el("h3", "Sites exclus de l'auto-remplissage"),
    el("p", "LocalVault n'affichera aucune icône ni suggestion sur ces domaines.", "row-desc"),
  );

  const form = document.createElement("form");
  form.className = "inline-form";
  const inp = document.createElement("input");
  inp.className = "input";
  inp.placeholder = "ex. interne.exemple.fr";
  const addBtn = el("button", "Ajouter", "btn");
  addBtn.type = "submit";
  form.append(inp, addBtn);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const clean = inp.value.trim().toLowerCase().replace(/^https?:\/\//, "").replace(/^www\./, "").split("/")[0];
    if (!clean) return;
    const set = new Set(prefs.excludedDomains || []);
    set.add(clean);
    inp.value = "";
    savePrefs({ excludedDomains: [...set] });
  });
  main.append(form);

  const pills = el("div", "", "pill-list");
  for (const domain of prefs.excludedDomains || []) {
    const chip = el("span", "", "domain-chip");
    chip.append(el("span", domain));
    const rm = el("button", "×");
    rm.type = "button";
    rm.addEventListener("click", () => {
      savePrefs({ excludedDomains: (prefs.excludedDomains || []).filter((d) => d !== domain) });
    });
    chip.append(rm);
    pills.append(chip);
  }
  main.append(pills);
}

function renderBrowser(main) {
  main.append(el("h2", "Navigateur"));

  const badgeDesc = status.browserShowBadge
    ? "Affiche le badge bleu avec le nombre d'identifiants disponibles sur l'icône LocalVault de la barre d'outils. Désactivez pour masquer le compteur."
    : "Actuellement masqué globalement depuis LocalVault Desktop (Réglages > Navigateur).";

  main.append(
    makeToggleRow(
      "Afficher le compteur d'éléments sur l'icône du navigateur",
      badgeDesc,
      status.browserShowBadge && prefs.showBadgeCount !== false,
      (val) => savePrefs({ showBadgeCount: val }),
      !status.browserShowBadge,
    ),
    makeToggleRow(
      "Définir LocalVault comme gestionnaire de mots de passe par défaut dans ce navigateur",
      "Désactive l'enregistrement et les suggestions intégrés (mots de passe, adresses et cartes) dans Brave, Chrome, Edge, Arc et les autres navigateurs Chromium.",
      prefs.defaultPasswordManager !== false,
      (val) => savePrefs({ defaultPasswordManager: val }),
    ),
    makeToggleRow(
      "Masquer le menu Passkeys natif du navigateur sur les champs de connexion",
      "Empêche Chrome et Brave d'afficher leur menu « Clé d'accès » par-dessus LocalVault (les boutons explicites « Clé d'accès » des sites restent fonctionnels).",
      prefs.suppressBrowserPasskeyAutofill !== false,
      (val) => savePrefs({ suppressBrowserPasskeyAutofill: val }),
    ),
  );

  if (browserOverride.supported) {
    const card = el("div", "", "dm-browser-card");
    const overrideLine = el("div", "", "status-line");
    const overrideLabel =
      prefs.defaultPasswordManager === false
        ? "Gestionnaire intégré du navigateur : Réactivé"
        : browserOverride.controlled
          ? "Gestionnaire intégré du navigateur : Contrôlé par LocalVault"
          : browserOverride.blockedByOther
            ? "Conflit détecté : une autre extension (ex. 1Password, Bitwarden…) contrôle encore le remplissage"
            : browserOverride.blockedByPolicy
              ? "Gestionnaire intégré du navigateur : Verrouillé par stratégie système"
              : "Gestionnaire intégré du navigateur : Non contrôlé";
    overrideLine.append(
      el("span", overrideLabel),
      el("span", "", `dot${browserOverride.controlled ? "" : " warn"}`),
    );
    card.append(overrideLine);

    if (browserOverride.blockedByOther) {
      card.append(
        el(
          "p",
          "Ouvrez la page des extensions de votre navigateur pour désactiver ou supprimer votre ancien gestionnaire (1Password, Bitwarden, Dashlane…), puis cliquez sur « Vérifier ».",
          "row-desc",
        ),
      );
    }

    const actions = el("div", "", "lock-actions-row");
    if (!browserOverride.controlled && !browserOverride.blockedByPolicy) {
      const applyBtn = el(
        "button",
        browserOverride.blockedByOther ? "Vérifier à nouveau" : "Définir par défaut maintenant",
        "btn",
      );
      applyBtn.type = "button";
      applyBtn.addEventListener("click", async () => {
        const res = await send({ cmd: "enable-default-password-manager" });
        if (res) browserOverride = res;
        prefs.defaultPasswordManager = true;
        draw();
      });
      actions.append(applyBtn);
    }

    const extBtn = el(
      "button",
      "Désactiver 1Password / autres extensions",
      "btn btn-secondary",
    );
    extBtn.type = "button";
    extBtn.addEventListener("click", () => {
      send({ cmd: "open-browser-page", target: "extensions" });
    });

    const pwdBtn = el(
      "button",
      `Mots de passe intégrés (${browserOverride.browserName || "navigateur"})`,
      "btn btn-secondary",
    );
    pwdBtn.type = "button";
    pwdBtn.addEventListener("click", () => {
      send({ cmd: "open-browser-page", target: "passwords" });
    });

    actions.append(extBtn, pwdBtn);
    card.append(actions);
    main.append(card);
  }
}

function renderSecurity(main) {
  main.append(el("h2", "Sécurité et confidentialité"));
  const row = el("div", "", "row");
  const text = el("div", "");
  text.append(
    el("div", "Verrouiller immédiatement LocalVault", "row-title"),
    el("p", "Verrouille le coffre sur votre ordinateur et efface immédiatement l'état actif dans tous les onglets.", "row-desc"),
  );
  const lockBtn = el("button", "Verrouiller", "btn btn-secondary");
  lockBtn.type = "button";
  lockBtn.addEventListener("click", async () => {
    await send({ cmd: "lock" });
    await load();
    draw();
  });
  row.append(text, lockBtn);
  main.append(row);

  main.append(
    el("h3", "Architecture zéro-serveur"),
    el(
      "p",
      "L'extension communique uniquement avec l'application LocalVault via un canal IPC local authentifié (Native Messaging). Aucun port HTTP n'est ouvert et aucune donnée ne quitte votre machine.",
      "row-desc",
    ),
  );
}

function renderShortcuts(main) {
  main.append(el("h2", "Apparence et raccourcis"));
  const row = el("div", "", "row");
  const text = el("div", "");
  text.append(
    el("div", "Remplir le formulaire courant", "row-title"),
    el("p", "Déclenche l'auto-remplissage immédiat ou ouvre le sélecteur LocalVault sur la page active.", "row-desc"),
  );
  row.append(text, el("span", "⌘ ⇧ L", "kbd"));
  main.append(row);

  const hint = el("p", "Vous pouvez personnaliser ce raccourci dans les réglages de raccourcis d'extensions de votre navigateur.", "row-desc");
  hint.style.marginTop = "14px";
  main.append(hint);
}

function renderAbout(main) {
  const manifest = ext.runtime.getManifest();
  const brandCard = el("div", "", "soflution-card");
  const brandHead = el("div", "", "soflution-head");
  const brandLogo = document.createElement("img");
  brandLogo.src = "icons/soflution-logo.png";
  brandLogo.alt = "Soflution";
  brandLogo.className = "soflution-logo";
  const brandMeta = el("div", "", "soflution-meta");
  brandMeta.append(
    el("div", "Conçu par Soflution", "soflution-title"),
    el("div", "Structure. Products. Execution.", "soflution-sub"),
  );
  brandHead.append(brandLogo, brandMeta);

  const linksRow = el("div", "", "soflution-links");
  const links = [
    ["soflution.com", "https://soflution.com"],
    ["X · @Soflutionltd", "https://x.com/Soflutionltd"],
    ["GitHub", "https://github.com/Soflutionltd"],
  ];
  for (const [label, url] of links) {
    const a = document.createElement("a");
    a.href = url;
    a.target = "_blank";
    a.rel = "noopener noreferrer";
    a.className = "soflution-link";
    a.textContent = label;
    linksRow.append(a);
  }
  brandCard.append(brandHead, linksRow);

  main.append(
    el("h2", "À propos de LocalVault"),
    el("p", `Version de l'extension : ${manifest.version}`, "row-title"),
    el("p", `Identifiant de l'extension : ${ext.runtime.id}`, "row-desc"),
    el(
      "p",
      "LocalVault est un gestionnaire de mots de passe, d'identités et de cartes bancaires 100 % local, chiffré de bout en bout, sans cloud ni abonnement.",
      "row-desc",
    ),
    brandCard,
  );
}

function draw() {
  if (!root) return;
  root.replaceChildren();

  const header = el("header", "", "header");
  const logo = document.createElement("img");
  logo.src = "icons/icon-128.png";
  logo.alt = "LocalVault";
  const titleWrap = el("div", "");
  titleWrap.append(
    el("h1", "Paramètres de l'extension LocalVault"),
    el("p", "Personnalisez le fonctionnement de LocalVault dans ce profil de navigateur."),
  );
  header.append(logo, titleWrap);
  root.append(header);

  const layout = el("div", "", "layout");
  const nav = el("nav", "", "sidebar");
  const sections = [
    ["general", "Général", "⚙️", "ic-blue"],
    ["browser", "Navigateur", "🌐", "ic-cyan"],
    ["security", "Sécurité et confidentialité", "🔒", "ic-amber"],
    ["autofill", "Remplir automatiquement et enregistrer", "✨", "ic-green"],
    ["shortcuts", "Apparence et raccourcis", "⌨️", "ic-purple"],
    ["about", "À propos", "ℹ️", "ic-cyan"],
  ];

  for (const [id, label, iconChar, colorClass] of sections) {
    const btn = el("button", "", `nav-item${activeSection === id ? " active" : ""}`);
    btn.type = "button";
    btn.disabled = loading;
    btn.append(el("span", iconChar, `nav-icon ${colorClass}`), el("span", label));
    btn.addEventListener("click", () => {
      activeSection = id;
      location.hash = id;
      draw();
    });
    nav.append(btn);
  }

  const main = el("main", "", "content");
  if (activeSection === "browser") renderBrowser(main);
  else if (activeSection === "autofill") renderAutofill(main);
  else if (activeSection === "security") renderSecurity(main);
  else if (activeSection === "shortcuts") renderShortcuts(main);
  else if (activeSection === "about") renderAbout(main);
  else renderGeneral(main);

  layout.append(nav, main);
  root.append(layout);
}

// Installation links must work even before the native app answers.
if (activeSection === "general") draw();
load().then(() => {
  loading = false;
  draw();
});

// A site hidden from the page right-click menu shows up here at once.
ext.storage?.onChanged?.addListener((changes, areaName) => {
  const next = changes.lv_prefs?.newValue;
  if (areaName !== "local" || !next || !Array.isArray(next.excludedDomains)) return;
  const current = prefs.excludedDomains || [];
  const same =
    current.length === next.excludedDomains.length &&
    current.every((domain) => next.excludedDomains.includes(domain));
  if (same) return;
  prefs = { ...prefs, excludedDomains: next.excludedDomains };
  draw();
});
