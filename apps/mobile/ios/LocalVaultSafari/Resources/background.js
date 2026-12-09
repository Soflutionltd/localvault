const ext = globalThis.browser || globalThis.chrome;
const NATIVE_APP = "com.soflution.localvault";

const DEFAULT_PREFS = {
  desktopIntegration: true,
  showInlineIcons: true,
  showSaveBanner: false,
  allowPaymentIframes: true,
  defaultAutosubmit: false,
  excludedDomains: [],
};

async function sendNative(command) {
  try {
    const res = await ext.runtime.sendNativeMessage(NATIVE_APP, command);
    return res || { ok: false, error: "Réponse vide de LocalVault." };
  } catch {
    return {
      ok: false,
      offline: true,
      error: "Ouvrez LocalVault une fois pour préparer le remplissage Safari.",
    };
  }
}

ext.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (message.cmd === "get-prefs") {
    sendResponse(DEFAULT_PREFS);
    return false;
  }

  if (message.cmd === "autosubmit") {
    sendResponse(false);
    return false;
  }

  if (message.cmd === "fill-card-all-frames") {
    (async () => {
      const tabId =
        sender.tab?.id || (await ext.tabs.query({ active: true, currentWindow: true }))[0]?.id;
      if (!tabId) {
        sendResponse({ ok: false, error: "Aucun onglet actif." });
        return;
      }
      const revealed = await sendNative({ cmd: "reveal", item_id: message.itemId });
      if (!revealed || revealed.ok === false || revealed.kind !== "card") {
        sendResponse({ ok: false, error: revealed?.error || "Carte introuvable." });
        return;
      }
      ext.tabs
        .sendMessage(tabId, {
          cmd: "apply-card-frame",
          item: {
            id: revealed.id,
            title: revealed.title,
            kind: revealed.kind,
            custom_fields: revealed.custom_fields || [],
          },
        })
        .catch(() => {});
      sendResponse({ ok: true });
    })();
    return true;
  }

  if (message.cmd === "save") {
    sendResponse({
      ok: false,
      error: "L'extension Safari est en lecture seule : ajoutez la clé dans l'app LocalVault.",
    });
    return false;
  }

  if (message.cmd === "scan-qr-tab") {
    (async () => {
      const [tab] = await ext.tabs.query({ active: true, currentWindow: true });
      if (!tab || !tab.id) {
        sendResponse({ ok: false, error: "Aucun onglet actif." });
        return;
      }
      try {
        const reply = await ext.tabs.sendMessage(tab.id, { cmd: "scan-qr-on-page" });
        sendResponse(reply || { ok: false, error: "Aucun QR code 2FA détecté sur cette page." });
      } catch {
        sendResponse({ ok: false, error: "Rechargez cette page pour scanner le QR code." });
      }
    })();
    return true;
  }

  if (message.cmd === "fill-totp-tab") {
    (async () => {
      const [tab] = await ext.tabs.query({ active: true, currentWindow: true });
      if (!tab || !tab.id) {
        sendResponse({ ok: false, filled: false });
        return;
      }
      try {
        const reply = await ext.tabs.sendMessage(tab.id, {
          cmd: "fill-totp-code",
          code: message.code,
        });
        sendResponse(reply || { ok: true, filled: false });
      } catch {
        sendResponse({ ok: false, filled: false });
      }
    })();
    return true;
  }

  if (message.cmd === "fill-tab") {
    (async () => {
      const [tab] = await ext.tabs.query({ active: true, currentWindow: true });
      if (!tab || !tab.id) {
        sendResponse({ ok: false, error: "Aucun onglet actif." });
        return;
      }
      if (message.kind === "card" && message.itemId) {
        const revealed = await sendNative({ cmd: "reveal", item_id: message.itemId });
        if (!revealed || revealed.ok === false) {
          sendResponse({ ok: false, error: revealed?.error || "Carte indisponible." });
          return;
        }
        await ext.tabs
          .sendMessage(tab.id, {
            cmd: "apply-card-frame",
            item: {
              id: revealed.id,
              title: revealed.title,
              kind: revealed.kind,
              custom_fields: revealed.custom_fields || [],
            },
          })
          .catch(() => {});
        sendResponse({ ok: true });
        return;
      }
      try {
        const reply = await ext.tabs.sendMessage(tab.id, {
          cmd: "fill-item",
          itemId: message.itemId,
          kind: message.kind || "login",
          passwordOverride: message.passwordOverride,
        });
        sendResponse(reply || { ok: true });
      } catch {
        sendResponse({ ok: false, error: "Rechargez cette page pour activer le remplissage." });
      }
    })();
    return true;
  }

  sendNative({
    cmd: message.cmd,
    url: message.url || sender.tab?.url || "",
    query: message.query,
    item_id: message.itemId,
  }).then(sendResponse);
  return true;
});
