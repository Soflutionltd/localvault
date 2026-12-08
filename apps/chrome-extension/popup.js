const root = document.querySelector("#popup");

function text(tag, value) {
  const node = document.createElement(tag);
  node.textContent = value;
  return node;
}

function send(message) {
  return chrome.runtime.sendMessage(message);
}

async function domainOfActiveTab() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!tab || !tab.url) return { url: "", domain: "" };
  const url = new URL(tab.url);
  return { url: tab.url, domain: url.hostname.replace(/^www\./, "") };
}

async function draw() {
  root.replaceChildren();
  const page = await domainOfActiveTab();
  const stored = await chrome.storage.local.get(`autosubmit:${page.domain}`);
  const pending = await chrome.storage.session.get("pendingSave");
  if (pending.pendingSave && pending.pendingSave.url) {
    const banner = document.createElement("div");
    banner.className = "banner";
    banner.append(text("p", `Enregistrer ${pending.pendingSave.title || "ce site"} ?`));
    const save = document.createElement("button");
    save.textContent = "Enregistrer dans le coffre";
    save.addEventListener("click", async () => {
      await send({ cmd: "save", ...pending.pendingSave });
      await chrome.storage.session.remove("pendingSave");
      await draw();
    });
    banner.append(save);
    root.append(banner);
  }
  const matches = await send({ cmd: "matches", url: page.url });
  const list = matches && matches.matches ? matches.matches : [];
  if (!list.length) root.append(text("p", matches && matches.error ? matches.error : "Aucune entrée pour ce site."));
  for (const match of list) {
    const row = document.createElement("div");
    row.append(text("strong", match.title));
    row.append(text("div", match.username || ""));
    const copyPassword = document.createElement("button");
    copyPassword.textContent = "Copier le mot de passe";
    copyPassword.addEventListener("click", async () => {
      const item = await send({ cmd: "reveal", itemId: match.id });
      if (item && item.password) await navigator.clipboard.writeText(item.password);
    });
    const copyTotp = document.createElement("button");
    copyTotp.className = "quiet";
    copyTotp.textContent = "Copier le code 2FA";
    copyTotp.addEventListener("click", async () => {
      const item = await send({ cmd: "totp", itemId: match.id });
      if (item && item.code) await navigator.clipboard.writeText(item.code);
    });
    row.append(copyPassword, copyTotp);
    root.append(row);
  }
  const label = document.createElement("label");
  const toggle = document.createElement("input");
  toggle.type = "checkbox";
  toggle.checked = stored[`autosubmit:${page.domain}`] !== false;
  toggle.addEventListener("change", () => {
    chrome.runtime.sendMessage({ cmd: "set-autosubmit", domain: page.domain, enabled: toggle.checked });
  });
  label.append(toggle, document.createTextNode(" Appuyer sur Suivant automatiquement"));
  root.append(label);
}

draw();
