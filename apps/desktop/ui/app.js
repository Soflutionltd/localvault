// @ts-check

const app = document.querySelector("#app");
/** @type {string} */
let selectedVault = "";
/** @type {string} */
let selectedItem = "";
/** @type {number | undefined} */
let totpTimer;

/** @param {Record<string, unknown>} command */
async function api(command) {
  const tauri = /** @type {any} */ (window).__TAURI__;
  if (!tauri?.core?.invoke) {
    throw new Error("Pont Tauri introuvable.");
  }
  return /** @type {any} */ (await tauri.core.invoke("api", { command }));
}

function el(tag, text) {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  return node;
}

function showError(parent, error) {
  const node = el("p", error instanceof Error ? error.message : String(error));
  node.className = "error";
  parent.append(node);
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
  const wrap = el("section");
  wrap.className = "gate";
  const card = el("form");
  card.className = "card";
  card.append(el("h1", "LocalVault"));
  card.append(el("p", "Le mot de passe maître reste sur cet appareil. La dérivation prend quelques secondes."));
  const path = document.createElement("input");
  path.value = status.path || "";
  const password = document.createElement("input");
  password.type = "password";
  password.autocomplete = "current-password";
  const remember = document.createElement("input");
  remember.type = "checkbox";
  card.append(el("label", "Fichier du coffre"), path, el("label", "Mot de passe maître"), password);
  const rememberRow = el("label");
  rememberRow.append(remember, document.createTextNode(" Déverrouiller ensuite avec Touch ID"));
  card.append(rememberRow);
  const actions = el("div");
  actions.className = "row";
  const open = el("button", status.exists ? "Déverrouiller" : "Créer le coffre");
  open.type = "submit";
  const touch = el("button", "Touch ID");
  touch.type = "button";
  touch.className = "quiet";
  actions.append(open, touch);
  card.append(actions);
  card.addEventListener("submit", async (event) => {
    event.preventDefault();
    try {
      await api({
        cmd: "unlock",
        path: path.value,
        password: password.value,
        create: !status.exists,
        remember_touch_id: remember.checked,
      });
      password.value = "";
      await draw();
    } catch (error) {
      showError(card, error);
    }
  });
  touch.addEventListener("click", async () => {
    try {
      await api({ cmd: "unlock_touch_id", path: path.value });
      await draw();
    } catch (error) {
      showError(card, error);
    }
  });
  wrap.append(card);
  app.append(wrap);
}

async function drawShell(status) {
  const shell = el("div");
  shell.className = "shell";
  const side = el("section");
  side.className = "panel";
  const vaults = await api({ cmd: "list_vaults" });
  if (!selectedVault && vaults[0]) selectedVault = vaults[0].id;
  side.append(el("h2", "Coffres"));
  const list = el("div");
  list.className = "list";
  for (const vault of vaults) {
    const button = el("button", `${vault.name} · ${vault.kind === "shared" ? "partagé" : "personnel"}`);
    if (vault.id === selectedVault) button.className = "active";
    button.addEventListener("click", async () => {
      selectedVault = vault.id;
      selectedItem = "";
      await draw();
    });
    list.append(button);
  }
  const name = document.createElement("input");
  name.placeholder = "Nouveau coffre";
  const create = el("button", "Créer");
  create.type = "button";
  create.addEventListener("click", async () => {
    if (!name.value.trim()) return;
    await api({ cmd: "create_vault", name: name.value.trim(), kind: "shared" });
    name.value = "";
    await draw();
  });
  side.append(list, name, create);
  const center = el("section");
  center.className = "panel";
  await drawItems(center);
  const detail = el("section");
  detail.className = "panel";
  await drawDetail(detail, status);
  shell.append(side, center, detail);
  app.append(shell);
}

async function drawItems(center) {
  center.append(el("h2", "Entrées"));
  const query = document.createElement("input");
  query.placeholder = "Rechercher un titre, un identifiant ou un site";
  const results = el("div");
  results.className = "list";
  async function refresh() {
    const items = query.value.trim()
      ? await api({ cmd: "search", query: query.value.trim() })
      : selectedVault
        ? await api({ cmd: "list_items", vault_id: selectedVault })
        : [];
    results.replaceChildren();
    for (const item of items) {
      const button = el("button", `${item.title} — ${item.username || "sans identifiant"}`);
      if (item.id === selectedItem) button.className = "active";
      button.addEventListener("click", async () => {
        selectedItem = item.id;
        await draw();
      });
      results.append(button);
    }
  }
  query.addEventListener("input", () => {
    refresh().catch((error) => showError(center, error));
  });
  center.append(query, results);
  await refresh();
}

async function drawDetail(detail, status) {
  const lock = el("button", "Verrouiller");
  lock.className = "quiet";
  lock.type = "button";
  lock.addEventListener("click", async () => {
    await api({ cmd: "lock" });
    selectedItem = "";
    await draw();
  });
  detail.append(el("h2", "Détail"), lock);
  detail.append(el("p", "Verrouillage automatique après 5 minutes sans action. Le presse-papiers est effacé au bout de 30 secondes."));
  if (selectedItem) {
    const item = await api({ cmd: "get_item", item_id: selectedItem });
    detail.append(el("h3", item.title));
    detail.append(el("p", item.username));
    const secret = el("p", item.password);
    detail.append(secret);
    if (item.totp) {
      const code = el("p", item.totp);
      code.className = "totp";
      const left = el("p", `${item.totp_seconds}s`);
      left.className = "muted";
      detail.append(code, left);
      totpTimer = window.setInterval(async () => {
        const next = await api({ cmd: "totp", item_id: selectedItem });
        code.textContent = next.code;
        left.textContent = `${next.seconds_remaining}s`;
      }, 1000);
    }
    const copyPassword = el("button", "Copier le mot de passe");
    copyPassword.type = "button";
    copyPassword.addEventListener("click", () => api({ cmd: "copy", text: item.password }));
    const copyTotp = el("button", "Copier le code");
    copyTotp.type = "button";
    copyTotp.className = "quiet";
    copyTotp.addEventListener("click", async () => {
      const next = await api({ cmd: "totp", item_id: selectedItem });
      await api({ cmd: "copy", text: next.code });
    });
    detail.append(el("div", ""), copyPassword);
    if (item.has_totp || item.totp) detail.append(copyTotp);
  }
  drawEditor(detail);
  drawTools(detail, status);
}

function drawEditor(detail) {
  const form = document.createElement("form");
  const title = document.createElement("input");
  const username = document.createElement("input");
  const password = document.createElement("input");
  const url = document.createElement("input");
  const totp = document.createElement("input");
  title.placeholder = "Titre";
  username.placeholder = "Identifiant";
  password.placeholder = "Mot de passe";
  url.placeholder = "https://exemple.fr";
  totp.placeholder = "otpauth://…";
  const save = el("button", "Enregistrer");
  save.type = "submit";
  form.append(el("h3", "Nouvelle entrée"), title, username, password, url, totp, save);
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (!selectedVault) return;
    const saved = await api({
      cmd: "put_item",
      vault_id: selectedVault,
      item: {
        id: null,
        kind: "login",
        title: title.value,
        urls: url.value ? [url.value] : [],
        username: username.value,
        password: password.value,
        totp_uri: totp.value || null,
        notes: "",
        custom_fields: [],
      },
    });
    password.value = "";
    selectedItem = saved.id;
    await draw();
  });
  detail.append(form);
}

function shareNodes() {
  const cardQr = el("div");
  cardQr.className = "qr";
  const cardText = document.createElement("textarea");
  cardText.readOnly = true;
  const showCard = el("button", "Ma carte");
  showCard.type = "button";
  showCard.addEventListener("click", async () => {
    const result = await api({ cmd: "identity_card" });
    cardText.value = result.payload;
    cardQr.innerHTML = result.svg;
  });
  const incoming = document.createElement("textarea");
  incoming.placeholder = "Coller la carte reçue";
  const email = document.createElement("input");
  email.type = "email";
  email.placeholder = "email de la personne";
  const role = document.createElement("select");
  for (const [value, text] of [
    ["readonly", "Lecture seule"],
    ["editor", "Édition"],
  ]) {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = text;
    role.append(option);
  }
  const inviteText = document.createElement("textarea");
  inviteText.readOnly = true;
  const inviteButton = el("button", "Préparer l'invitation");
  inviteButton.type = "button";
  inviteButton.addEventListener("click", async () => {
    if (!selectedVault) return;
    const result = await api({
      cmd: "share_invite",
      vault_id: selectedVault,
      card: incoming.value.trim(),
      label: email.value.trim(),
      role: role.value,
    });
    inviteText.value = result.payload;
    await api({ cmd: "copy", text: result.payload });
    await drawMembers(members);
  });
  const received = document.createElement("textarea");
  received.placeholder = "Coller une invitation reçue";
  const accept = el("button", "Accepter l'invitation");
  accept.type = "button";
  accept.addEventListener("click", async () => {
    await api({ cmd: "accept_share", payload: received.value.trim() });
    received.value = "";
    await draw();
  });
  const members = el("div");
  members.className = "list";
  const copy = el("button", "Copier l'invitation");
  copy.type = "button";
  copy.className = "quiet";
  copy.addEventListener("click", () => api({ cmd: "copy", text: inviteText.value }));
  drawMembers(members).catch(() => {});
  return [
    el("p", "La carte ne contient aucun secret. L'invitation se copie, puis s'envoie avec votre propre email. Lecture seule par défaut."),
    showCard,
    cardQr,
    cardText,
    incoming,
    email,
    role,
    inviteButton,
    inviteText,
    copy,
    received,
    accept,
    el("h3", "Membres"),
    members,
  ];
}

async function drawMembers(members) {
  members.replaceChildren();
  if (!selectedVault) return;
  const rows = await api({ cmd: "list_members", vault_id: selectedVault });
  for (const member of rows) {
    if (member.removed) continue;
    const row = el("div");
    row.className = "row";
    const roleName = member.role === "owner" ? "propriétaire" : member.role === "editor" ? "édition" : "lecture seule";
    row.append(el("span", `${member.label || "sans email"} · ${roleName}`));
    if (member.role !== "owner") {
      const remove = el("button", "Retirer");
      remove.type = "button";
      remove.className = "quiet";
      remove.addEventListener("click", async () => {
        await api({ cmd: "revoke_member", vault_id: selectedVault, ed25519: member.ed25519 });
        await draw();
      });
      row.append(remove);
    }
    members.append(row);
  }
}

function drawTools(detail, status) {
  const length = document.createElement("input");
  length.type = "number";
  length.value = "20";
  const generate = el("button", "Générer");
  generate.type = "button";
  const generated = document.createElement("input");
  generated.readOnly = true;
  generate.addEventListener("click", async () => {
    const result = await api({ cmd: "generate", length: Number(length.value), digits: true, symbols: true });
    generated.value = result.password;
  });
  const csv = document.createElement("textarea");
  csv.placeholder = "Coller un CSV 1Password";
  const importCsv = el("button", "Importer");
  importCsv.type = "button";
  importCsv.addEventListener("click", async () => {
    if (!selectedVault) return;
    const result = await api({ cmd: "import_csv", vault_id: selectedVault, csv: csv.value });
    csv.value = "";
    detail.append(el("p", `${result.count} entrée(s) importée(s).`));
    await draw();
  });
  const qr = el("div");
  qr.className = "qr";
  const showQr = el("button", "Afficher le QR Wi-Fi");
  showQr.type = "button";
  showQr.addEventListener("click", async () => {
    const result = await api({ cmd: "pairing_qr" });
    qr.innerHTML = result.svg;
  });
  const payload = document.createElement("textarea");
  payload.placeholder = "Coller le QR de l'autre appareil";
  const pair = el("button", "Appairer");
  pair.type = "button";
  pair.addEventListener("click", async () => {
    await api({ cmd: "accept_pairing", payload: payload.value.trim() });
    payload.value = "";
    await draw();
  });
  const sync = el("button", "Synchroniser maintenant");
  sync.type = "button";
  sync.addEventListener("click", async () => {
    const result = await api({ cmd: "sync_now" });
    detail.append(el("p", `${result.peers} pair(s) joint(s).`));
  });
  const host = document.createElement("input");
  host.value = status.host_path || "";
  host.placeholder = "Chemin de vault-native-host";
  const extension = document.createElement("input");
  extension.placeholder = "Identifiant de l'extension Chrome (32 lettres a-p)";
  const install = el("button", "Installer l'hôte Chrome");
  install.type = "button";
  install.addEventListener("click", async () => {
    await api({ cmd: "install_host", host_path: host.value, extension_id: extension.value.trim() });
    detail.append(el("p", "Manifeste installé. Rechargez l'extension dans Chrome."));
  });
  const pending = el("p", status.pending_host ? `Hôte en attente : ${status.pending_host}` : "Aucun hôte en attente.");
  pending.className = "muted";
  const approve = el("button", "Autoriser cet hôte");
  approve.type = "button";
  approve.addEventListener("click", async () => {
    await api({ cmd: "approve_host", accept: true });
    await draw();
  });
  const deny = el("button", "Refuser");
  deny.type = "button";
  deny.className = "quiet";
  deny.addEventListener("click", async () => {
    await api({ cmd: "approve_host", accept: false });
    await draw();
  });
  detail.append(
    el("h3", "Générateur"),
    length,
    generate,
    generated,
    el("h3", "Import 1Password"),
    csv,
    importCsv,
    el("h3", "Partage"),
    ...shareNodes(),
    el("h3", "Wi-Fi"),
    showQr,
    qr,
    payload,
    pair,
    sync,
    el("h3", "Chrome"),
    host,
    extension,
    install,
    pending,
    approve,
    deny,
  );
}

draw().catch((error) => {
  if (app) showError(app, error);
});
