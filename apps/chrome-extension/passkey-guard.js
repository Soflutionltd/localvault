(() => {
  if (globalThis.__localvaultPasskeyGuardInstalled) return;
  globalThis.__localvaultPasskeyGuardInstalled = true;

  let blockConditional = true;

  function stripWebauthnToken(input) {
    if (!blockConditional || !(input instanceof HTMLInputElement)) return;
    const raw = input.getAttribute("autocomplete");
    if (!raw || !/\bwebauthn\b/i.test(raw)) return;
    const cleaned = raw
      .split(/\s+/)
      .filter((token) => token && token.toLowerCase() !== "webauthn")
      .join(" ");
    if (cleaned) input.setAttribute("autocomplete", cleaned);
    else input.removeAttribute("autocomplete");
  }

  function sweepInputs(root) {
    if (!blockConditional || !root || typeof root.querySelectorAll !== "function") return;
    const inputs = root.querySelectorAll('input[autocomplete*="webauthn" i]');
    for (const input of inputs) stripWebauthnToken(input);
  }

  // 1. Report conditional mediation unavailable so sites don't trigger Chromium's native passkey dropdown
  if (
    typeof PublicKeyCredential === "function" &&
    typeof PublicKeyCredential.isConditionalMediationAvailable === "function"
  ) {
    const origIsConditional = PublicKeyCredential.isConditionalMediationAvailable.bind(PublicKeyCredential);
    try {
      Object.defineProperty(PublicKeyCredential, "isConditionalMediationAvailable", {
        configurable: true,
        writable: true,
        value: function isConditionalMediationAvailable() {
          if (blockConditional) return Promise.resolve(false);
          return origIsConditional();
        },
      });
    } catch {
      // Ignore non-configurable environments
    }
  }

  // 2. Intercept only mediation: "conditional" on navigator.credentials.get (explicit Passkey buttons stay untouched)
  const creds = navigator && navigator.credentials;
  if (creds && typeof creds.get === "function") {
    const origGet = creds.get.bind(creds);
    try {
      Object.defineProperty(creds, "get", {
        configurable: true,
        writable: true,
        value: function get(options) {
          if (
            blockConditional &&
            options &&
            options.publicKey &&
            options.mediation === "conditional"
          ) {
            return Promise.resolve(null);
          }
          return origGet(options);
        },
      });
    } catch {
      // Ignore non-configurable environments
    }
  }

  // 3. Strip the `webauthn` autocomplete token from inputs so Brave/Chrome never draws its native passkey overlay
  document.addEventListener(
    "focusin",
    (event) => {
      if (event.target instanceof HTMLInputElement) {
        stripWebauthnToken(event.target);
      }
    },
    true,
  );

  const observer = new MutationObserver((mutations) => {
    if (!blockConditional) return;
    for (const mutation of mutations) {
      if (mutation.type === "attributes" && mutation.target instanceof HTMLInputElement) {
        stripWebauthnToken(mutation.target);
      } else if (mutation.type === "childList") {
        for (const node of mutation.addedNodes) {
          if (node instanceof HTMLInputElement) {
            stripWebauthnToken(node);
          } else if (node instanceof Element) {
            sweepInputs(node);
          }
        }
      }
    }
  });

  const startObserver = () => {
    const target = document.documentElement || document;
    if (!target) return;
    sweepInputs(document);
    observer.observe(target, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ["autocomplete"],
    });
  };

  if (document.documentElement) {
    startObserver();
  } else {
    document.addEventListener("DOMContentLoaded", startObserver, { once: true });
  }

  window.addEventListener("lv-passkey-guard-config", (event) => {
    const enabled = Boolean(event && event.detail && event.detail.enabled);
    blockConditional = enabled;
    if (blockConditional) sweepInputs(document);
  });
})();
