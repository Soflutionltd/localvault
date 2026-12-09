const ext = globalThis.browser || globalThis.chrome;
const root = document.querySelector("#app");

function el(tag, text = "", className = "") {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  if (className) node.className = className;
  return node;
}

async function run() {
  root.replaceChildren();
  const head = el("div", "", "head");
  const img = document.createElement("img");
  img.src = "icons/icon-32.png";
  img.alt = "";
  head.append(img, el("h1", "LocalVault"));
  root.append(head);

  const [tab] = await ext.tabs.query({ active: true, currentWindow: true });
  const url = tab?.url || "";
  const [matchRes, profRes] = await Promise.all([
    ext.runtime.sendMessage({ cmd: "matches", url }),
    ext.runtime.sendMessage({ cmd: "autofill_profiles" }),
  ]);

  const matches = matchRes?.matches || [];
  const identities = profRes?.identities || [];
  const cards = profRes?.cards || [];

  if (!matches.length && !identities.length && !cards.length) {
    root.append(
      el(
        "p",
        "Ouvrez LocalVault sur votre iPhone une fois pour synchroniser vos identifiants, identités et cartes.",
        "note",
      ),
    );
    return;
  }

  function addSection(title, list, kind, iconChar) {
    if (!list.length) return;
    root.append(el("div", title, "section-title"));
    for (const item of list) {
      const btn = el("button", "", "row");
      btn.type = "button";
      const meta = el("div", "");
      meta.append(
        el("div", `${iconChar} ${item.title || "Sans titre"}`, "row-title"),
        el("div", item.subtitle || item.username || "", "row-sub"),
      );
      btn.append(meta, el("span", "Remplir", "fill-pill"));
      btn.addEventListener("click", async () => {
        await ext.runtime.sendMessage({ cmd: "fill-tab", itemId: item.id, kind });
        window.close();
      });
      root.append(btn);
    }
  }

  addSection("Connexions pour ce site", matches, "login", "🔑");
  addSection("Identités (nom, prénom, adresse)", identities, "identity", "🪪");
  addSection("Cartes bancaires", cards, "card", "💳");
}

run();
