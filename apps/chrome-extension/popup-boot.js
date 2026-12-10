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

  function loadPopupAssets() {
    if (started) return;
    started = true;

    const styleLink = document.createElement("link");
    styleLink.rel = "stylesheet";
    styleLink.href = "popup.css";
    document.head.appendChild(styleLink);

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
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", loadPopupAssets, { once: true });
  } else {
    loadPopupAssets();
  }
})();
