const HOST = "com.localvault.host";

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
  const command = {
    id: Date.now(),
    cmd: message.cmd === "reveal" ? "reveal" : message.cmd,
    url: message.url,
    item_id: message.itemId,
    vault_id: message.vaultId,
    title: message.title,
    username: message.username,
    password: message.password,
  };
  chrome.runtime.sendNativeMessage(HOST, command, (response) => {
    if (chrome.runtime.lastError) {
      sendResponse({ ok: false, error: "LocalVault n'est pas ouvert" });
      return;
    }
    sendResponse(response);
  });
  return true;
});
