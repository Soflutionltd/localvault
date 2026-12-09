const HOST = "com.localvault.host";

function sendNative(command) {
  return new Promise((resolve) => {
    chrome.runtime.sendNativeMessage(HOST, command, (response) => {
      if (chrome.runtime.lastError) {
        const msg = chrome.runtime.lastError.message || "";
        if (msg.includes("not found") || msg.includes("forbidden")) {
          resolve({
            ok: false,
            hostMissing: true,
            error: "Hôte natif non installé ou non autorisé dans LocalVault.",
          });
          return;
        }
        resolve({
          ok: false,
          offline: true,
          error: "LocalVault n'est pas ouvert sur votre Mac.",
        });
        return;
      }
      resolve(response || { ok: false, error: "Réponse vide de LocalVault." });
    });
  });
}

async function updateBadgeForTab(tabId, url) {
  if (!tabId || !url || !/^https?:\/\//i.test(url)) {
    chrome.action.setBadgeText({ tabId, text: "" }).catch(() => {});
    return;
  }
  const response = await sendNative({ id: Date.now(), cmd: "matches", url });
  if (!response || response.ok === false || !Array.isArray(response.matches) || !response.matches.length) {
    chrome.action.setBadgeText({ tabId, text: "" }).catch(() => {});
    return;
  }
  const count = response.matches.length;
  chrome.action.setBadgeBackgroundColor({ tabId, color: "#0f6e56" }).catch(() => {});
  chrome.action.setBadgeTextColor?.({ tabId, color: "#ffffff" }).catch?.(() => {});
  chrome.action.setBadgeText({ tabId, text: count > 9 ? "9+" : String(count) }).catch(() => {});
}

chrome.tabs.onActivated.addListener(async ({ tabId }) => {
  try {
    const tab = await chrome.tabs.get(tabId);
    await updateBadgeForTab(tabId, tab.url);
  } catch {
    /* Tab closed */
  }
});

chrome.tabs.onUpdated.addListener((tabId, changeInfo, tab) => {
  if (changeInfo.status === "complete" && tab.url) {
    updateBadgeForTab(tabId, tab.url).catch(() => {});
  }
});

chrome.commands.onCommand.addListener(async (command) => {
  if (command !== "autofill-current") return;
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!tab || !tab.id) return;
  chrome.tabs.sendMessage(tab.id, { cmd: "shortcut-autofill" }).catch(() => {});
});

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (message.cmd === "save-candidate") {
    chrome.storage.session.set({ pendingSave: message });
    sendResponse({ ok: true });
    return false;
  }
  if (message.cmd === "autosubmit") {
    const key = `autosubmit:${message.domain}`;
    chrome.storage.local.get(key, (stored) => {
      sendResponse(stored[key] !== false);
    });
    return true;
  }
  if (message.cmd === "set-autosubmit") {
    chrome.storage.local.set({ [`autosubmit:${message.domain}`]: message.enabled });
    sendResponse({ ok: true });
    return false;
  }
  if (message.cmd === "fill-tab") {
    chrome.tabs.query({ active: true, currentWindow: true }, ([tab]) => {
      if (!tab || !tab.id) {
        sendResponse({ ok: false, error: "Aucun onglet actif." });
        return;
      }
      chrome.tabs.sendMessage(
        tab.id,
        { cmd: "fill-item", itemId: message.itemId, passwordOverride: message.passwordOverride },
        (reply) => {
          if (chrome.runtime.lastError) {
            sendResponse({ ok: false, error: "Rechargez cette page pour activer le remplissage." });
            return;
          }
          sendResponse(reply || { ok: true });
        },
      );
    });
    return true;
  }

  const command = {
    id: Date.now(),
    cmd: message.cmd,
    url: message.url,
    query: message.query,
    item_id: message.itemId,
    vault_id: message.vaultId,
    title: message.title,
    username: message.username,
    password: message.password,
  };
  sendNative(command).then((response) => sendResponse(response));
  return true;
});
