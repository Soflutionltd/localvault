(function bootLocalVaultPopup() {
  function showBootError(message) {
    const app = document.querySelector("#app");
    if (!app) return;
    const note = document.createElement("p");
    note.className = "note";
    note.style.padding = "16px";
    note.textContent = message;
    app.append(note);
  }

  function loadPopupAssets() {
    const styleLink = document.createElement("link");
    styleLink.rel = "stylesheet";
    styleLink.href = "popup.css";
    document.head.appendChild(styleLink);

    const detectScript = document.createElement("script");
    detectScript.src = "detect.js";
    detectScript.onerror = () => {
      showBootError("Impossible de charger LocalVault. Rechargez l'extension.");
    };
    detectScript.async = false;
    document.body.appendChild(detectScript);

    const brandScript = document.createElement("script");
    brandScript.async = false;
    brandScript.src = "site-brands.js";
    document.body.appendChild(brandScript);

    const appScript = document.createElement("script");
    appScript.async = false;
    appScript.src = "popup.js";
    appScript.onerror = () => {
      showBootError("Impossible d'initialiser l'interface LocalVault.");
    };
    document.body.appendChild(appScript);
  }

  // Chromium waits for window.load to present the toolbar popup. Assets
  // appended during DOMContentLoaded still delay that event.
  // A single action popup serves the active tab. The page owns its draft across
  // focus changes; switching from browsing to saving never creates another window.
  async function connectSaveView() {
    const [tab] = await chrome.tabs.query({active:true, currentWindow:true});
    if (!tab?.id || !/^https?:/.test(tab.url || "")) return false;
    const port = chrome.tabs.connect(tab.id, {name:"lv-save-view", frameId:0});
    return new Promise(resolve => {
      let showing = false;
      let currentOffer;
      const timer = setTimeout(() => resolve(false), 180);
      port.onDisconnect.addListener(() => {
        void chrome.runtime.lastError;
        clearTimeout(timer);
        if (showing) window.close();
        resolve(false);
      });
      port.onMessage.addListener(message => {
        const {type, id, model, suppressDraft} = message;
        if (type === "destinations") {
          if (currentOffer?.id === id) currentOffer.card.updateVaults(message);
          return;
        }
        clearTimeout(timer);
        if (type === "ready") {
          if (suppressDraft) globalThis.localVaultSetupTab = tab.id;
          return resolve(false);
        }
        if (type === "close") {
          if (showing) window.close();
          return;
        }
        if (type !== "offer") return;
        const card = LocalVaultSavePrompt(model, event => port.postMessage({...event, id}), true);
        currentOffer = {id, card};
        let host = document.getElementById("save-view");
        if (!host) {
          host = document.createElement("div");
          host.id = "save-view";
          host.addEventListener("keydown", event => event.stopPropagation());
          host.attachShadow({mode:"open"});
          document.body.append(host);
        }
        showing = true;
        document.getElementById("app").inert = true;
        document.documentElement.classList.add("saving");
        host.shadowRoot.replaceChildren(card);
        resolve(true);
      });
    });
  }

  window.addEventListener("load", () => setTimeout(async () => {
    if (!await connectSaveView().catch(() => false)) loadPopupAssets();
  }, 0), { once:true });
})();
