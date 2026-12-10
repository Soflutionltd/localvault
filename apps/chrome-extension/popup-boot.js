(function bootLocalVaultPopup() {
  let started = false;

  function showBootError(message) {
    const app = document.querySelector("#app");
    if (!app) return;
    const note = document.createElement("p");
    note.className = "note";
    note.style.padding = "16px";
    note.textContent = message;
    app.append(note);
  }

  function loadPopupScripts() {
    if (started) return;
    started = true;
    // Defer heavy script parsing until after window "load" so Chromium shows the
    // popup bubble and promotes the renderer out of macOS background QoS first.
    setTimeout(() => {
      const detectScript = document.createElement("script");
      detectScript.src = "detect.js";
      detectScript.onerror = () => {
        showBootError("Impossible de charger LocalVault. Rechargez l'extension.");
      };
      detectScript.onload = () => {
        const appScript = document.createElement("script");
        appScript.src = "popup.js";
        appScript.onerror = () => {
          showBootError("Impossible d'initialiser l'interface LocalVault.");
        };
        document.body.appendChild(appScript);
      };
      document.body.appendChild(detectScript);
    }, 0);
  }

  if (document.readyState === "complete") {
    loadPopupScripts();
  } else {
    window.addEventListener("load", loadPopupScripts, { once: true });
  }
})();
