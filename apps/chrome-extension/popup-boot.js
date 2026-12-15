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
  window.addEventListener("load", () => setTimeout(loadPopupAssets, 0), { once: true });
})();
