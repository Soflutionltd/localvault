(() => {
  if (globalThis.__localvaultPasskeyGuardInstalled) return;
  globalThis.__localvaultPasskeyGuardInstalled = true;

  let blockConditional = true;
  let passkeyInterceptionEnabled = true;
  let configured = false;

  function toUint8Array(input) {
    if (!input) return new Uint8Array(0);
    if (input instanceof Uint8Array) return input;
    if (input instanceof ArrayBuffer) return new Uint8Array(input);
    if (ArrayBuffer.isView(input)) {
      return new Uint8Array(input.buffer, input.byteOffset, input.byteLength);
    }
    return new Uint8Array(0);
  }

  function bytesToBase64Url(input) {
    const bytes = toUint8Array(input);
    let binary = "";
    for (let i = 0; i < bytes.length; i += 1) {
      binary += String.fromCharCode(bytes[i]);
    }
    return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
  }

  function base64UrlToArrayBuffer(str) {
    if (!str || typeof str !== "string") return new ArrayBuffer(0);
    const normalized = str.replace(/-/g, "+").replace(/_/g, "/");
    const pad = normalized.length % 4 === 0 ? "" : "=".repeat(4 - (normalized.length % 4));
    const binary = atob(normalized + pad);
    const out = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) {
      out[i] = binary.charCodeAt(i);
    }
    return out.buffer;
  }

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

  // Bridge MAIN world <-> ISOLATED content.js via CustomEvent with per-request ID
  let nextReqSeq = 1;
  const pendingRequests = new Map();

  window.addEventListener("lv-passkey-response", (event) => {
    const detail = event && event.detail;
    if (!detail || !detail.reqId) return;
    const entry = pendingRequests.get(detail.reqId);
    if (!entry || detail.action === "empty") return;
    pendingRequests.delete(detail.reqId);
    clearTimeout(entry.timer);
    entry.resolve(detail);
  });

  function sendPasskeyBridge(payload, signal) {
    return new Promise((resolve) => {
      if (signal && signal.aborted) {
        resolve({ action: "aborted" });
        return;
      }
      const reqId = `lvpk-${Date.now()}-${nextReqSeq++}-${Math.random().toString(36).slice(2, 8)}`;
      const onAbort = () => {
        if (!pendingRequests.has(reqId)) return;
        pendingRequests.delete(reqId);
        clearTimeout(timer);
        window.dispatchEvent(new CustomEvent("lv-passkey-cancel", { detail: { reqId } }));
        resolve({ action: "aborted" });
      };
      const timer = setTimeout(() => {
        if (!pendingRequests.has(reqId)) return;
        pendingRequests.delete(reqId);
        if (signal) signal.removeEventListener("abort", onAbort);
        window.dispatchEvent(new CustomEvent("lv-passkey-cancel", { detail: { reqId } }));
        resolve({ action: "cancel" });
      }, 180_000);

      const dispatch = () => {
        if (!passkeyInterceptionEnabled || (payload.conditional && !blockConditional)) {
          pendingRequests.delete(reqId);
          clearTimeout(timer);
          signal?.removeEventListener("abort", onAbort);
          resolve({ action: "fallback" });
          return;
        }
        window.dispatchEvent(new CustomEvent("lv-passkey-request", { detail: { ...payload, reqId } }));
      };
      pendingRequests.set(reqId, {
        timer, dispatch,
        resolve: (res) => {
          if (signal) signal.removeEventListener("abort", onAbort);
          resolve(res);
        },
      });
      if (signal) {
        signal.addEventListener("abort", onAbort, { once: true });
      }
      // MAIN starts before the isolated script. Do not lose early registrations.
      if (configured) dispatch();
    });
  }

  function buildAttestationCredential(data) {
    const id = data.credential_id_b64;
    const rawId = base64UrlToArrayBuffer(id);
    const clientDataJSON = base64UrlToArrayBuffer(data.client_data_json_b64);
    const attestationObject = base64UrlToArrayBuffer(data.attestation_object_b64);
    const authenticatorData = base64UrlToArrayBuffer(data.authenticator_data_b64);
    const publicKeySpki = base64UrlToArrayBuffer(data.public_key_spki_b64);
    const publicKeyAlgorithm =
      typeof data.public_key_algorithm === "number" ? data.public_key_algorithm : -7;
    const transports = ["internal", "hybrid"];

    const responseProto =
      typeof AuthenticatorAttestationResponse === "function"
        ? AuthenticatorAttestationResponse.prototype
        : Object.prototype;
    const response = Object.create(responseProto);
    Object.defineProperties(response, {
      clientDataJSON: { value: clientDataJSON, enumerable: true },
      attestationObject: { value: attestationObject, enumerable: true },
      getTransports: { value: () => transports.slice(), enumerable: true },
      getAuthenticatorData: { value: () => authenticatorData.slice(0), enumerable: true },
      getPublicKey: { value: () => publicKeySpki.slice(0), enumerable: true },
      getPublicKeyAlgorithm: { value: () => publicKeyAlgorithm, enumerable: true },
    });

    const credProto =
      typeof PublicKeyCredential === "function" ? PublicKeyCredential.prototype : Object.prototype;
    const credential = Object.create(credProto);
    Object.defineProperties(credential, {
      id: { value: id, enumerable: true },
      rawId: { value: rawId, enumerable: true },
      type: { value: "public-key", enumerable: true },
      authenticatorAttachment: { value: "platform", enumerable: true },
      response: { value: response, enumerable: true },
      getClientExtensionResults: { value: () => ({}), enumerable: true },
      toJSON: {
        value: () => ({
          id,
          rawId: id,
          type: "public-key",
          authenticatorAttachment: "platform",
          response: {
            clientDataJSON: data.client_data_json_b64,
            attestationObject: data.attestation_object_b64,
            authenticatorData: data.authenticator_data_b64,
            publicKey: data.public_key_spki_b64,
            publicKeyAlgorithm,
            transports: transports.slice(),
          },
          clientExtensionResults: {},
        }),
        enumerable: true,
      },
    });
    return credential;
  }

  function buildAssertionCredential(data) {
    const id = data.credential_id_b64;
    const rawId = base64UrlToArrayBuffer(id);
    const clientDataJSON = base64UrlToArrayBuffer(data.client_data_json_b64);
    const authenticatorData = base64UrlToArrayBuffer(data.authenticator_data_b64);
    const signature = base64UrlToArrayBuffer(data.signature_b64);
    const userHandle = data.user_handle_b64 ? base64UrlToArrayBuffer(data.user_handle_b64) : null;

    const responseProto =
      typeof AuthenticatorAssertionResponse === "function"
        ? AuthenticatorAssertionResponse.prototype
        : Object.prototype;
    const response = Object.create(responseProto);
    Object.defineProperties(response, {
      clientDataJSON: { value: clientDataJSON, enumerable: true },
      authenticatorData: { value: authenticatorData, enumerable: true },
      signature: { value: signature, enumerable: true },
      userHandle: { value: userHandle, enumerable: true },
    });

    const credProto =
      typeof PublicKeyCredential === "function" ? PublicKeyCredential.prototype : Object.prototype;
    const credential = Object.create(credProto);
    Object.defineProperties(credential, {
      id: { value: id, enumerable: true },
      rawId: { value: rawId, enumerable: true },
      type: { value: "public-key", enumerable: true },
      authenticatorAttachment: { value: "platform", enumerable: true },
      response: { value: response, enumerable: true },
      getClientExtensionResults: { value: () => ({}), enumerable: true },
      toJSON: {
        value: () => ({
          id,
          rawId: id,
          type: "public-key",
          authenticatorAttachment: "platform",
          response: {
            clientDataJSON: data.client_data_json_b64,
            authenticatorData: data.authenticator_data_b64,
            signature: data.signature_b64,
            userHandle: data.user_handle_b64 || undefined,
          },
          clientExtensionResults: {},
        }),
        enumerable: true,
      },
    });
    return credential;
  }

  // Offer LocalVault's non-modal picker when a site requests conditional sign-in.
  if (
    typeof PublicKeyCredential === "function" &&
    typeof PublicKeyCredential.isConditionalMediationAvailable === "function"
  ) {
    const origIsConditional =
      PublicKeyCredential.isConditionalMediationAvailable.bind(PublicKeyCredential);
    try {
      Object.defineProperty(PublicKeyCredential, "isConditionalMediationAvailable", {
        configurable: true,
        writable: true,
        value: function isConditionalMediationAvailable() {
          if (blockConditional && passkeyInterceptionEnabled && window === window.top) return Promise.resolve(true);
          return origIsConditional();
        },
      });
    } catch {
      // Ignore non-configurable environments
    }
  }

  // 2. Intercept navigator.credentials.create & navigator.credentials.get for WebAuthn passkeys
  const creds = navigator && navigator.credentials;
  if (creds && typeof creds.create === "function") {
    const origCreate = creds.create.bind(creds);
    try {
      Object.defineProperty(creds, "create", {
        configurable: true,
        writable: true,
        value: async function create(options) {
          const pk = options && options.publicKey;
          if (!passkeyInterceptionEnabled || !pk || window !== window.top) {
            return origCreate(options);
          }
          if (!pk.challenge || !pk.user?.id || !pk.rp) throw new TypeError("Invalid passkey request");
          // Check ES256 (-7) algorithm support
          const params = Array.isArray(pk.pubKeyCredParams) ? pk.pubKeyCredParams : [];
          const acceptsEs256 =
            params.length === 0 || params.some((p) => p && Number(p.alg) === -7);

          const rpId = (pk.rp && pk.rp.id) || location.hostname;
          const rpName = (pk.rp && pk.rp.name) || document.title || rpId;
          const userName = (pk.user && pk.user.name) || "";
          const userDisplayName = (pk.user && pk.user.displayName) || userName;
          const userHandleB64 = bytesToBase64Url(pk.user.id);
          const challengeB64 = bytesToBase64Url(pk.challenge);
          const excludeCredentialIds = Array.isArray(pk.excludeCredentials)
            ? pk.excludeCredentials.map((c) => bytesToBase64Url(c && c.id)).filter(Boolean)
            : [];

          const reply = await sendPasskeyBridge(
            {
              kind: "create",
              verificationRequired: pk.authenticatorSelection?.userVerification === "required",
              unsupported: !acceptsEs256 || pk.authenticatorSelection?.authenticatorAttachment === "cross-platform",
              rpId,
              rpName,
              userName,
              userDisplayName,
              userHandleB64,
              challengeB64,
              excludeCredentialIds,
            },
            options.signal,
          );

          if (reply?.action === "fallback") {
            return origCreate(options);
          }
          if (reply.action === "aborted") {
            throw new DOMException("The operation was aborted.", "AbortError");
          }
          if (reply.action === "cancel") {
            throw new DOMException(
              "The operation either timed out or was not allowed.",
              "NotAllowedError",
            );
          }
          if (reply.action === "duplicate") {
            throw new DOMException(
              reply.error || "A passkey already exists for this account.",
              "InvalidStateError",
            );
          }
          if (reply.action === "error") {
            throw new DOMException(
              reply.error || "LocalVault passkey registration failed.",
              "NotAllowedError",
            );
          }
          if (reply.action === "ok" && reply.data) {
            return buildAttestationCredential(reply.data);
          }
          throw new DOMException("LocalVault could not complete the request.", "NotAllowedError");
        },
      });
    } catch {
      // Ignore non-configurable environments
    }
  }

  if (creds && typeof creds.get === "function") {
    const origGet = creds.get.bind(creds);
    try {
      Object.defineProperty(creds, "get", {
        configurable: true,
        writable: true,
        value: async function get(options) {
          const pk = options && options.publicKey;
          if (!pk) {
            return origGet(options);
          }
          const conditional = options.mediation === "conditional";
          if (!passkeyInterceptionEnabled || window !== window.top || (conditional && !blockConditional)) {
            return origGet(options);
          }

          const rpId = pk.rpId || location.hostname;
          const challengeB64 = bytesToBase64Url(pk.challenge);
          const allowCredentialIds = Array.isArray(pk.allowCredentials)
            ? pk.allowCredentials.map((c) => bytesToBase64Url(c && c.id)).filter(Boolean)
            : [];

          const reply = await sendPasskeyBridge(
            {
              kind: "get",
              verificationRequired: pk.userVerification === "required",
              conditional,
              rpId,
              challengeB64,
              allowCredentialIds,
            },
            options.signal,
          );

          if (reply?.action === "fallback") {
            return origGet(options);
          }
          if (reply.action === "aborted") {
            throw new DOMException("The operation was aborted.", "AbortError");
          }
          if (reply.action === "cancel") {
            throw new DOMException(
              "The operation either timed out or was not allowed.",
              "NotAllowedError",
            );
          }
          if (reply.action === "error") {
            throw new DOMException(
              reply.error || "LocalVault passkey authentication failed.",
              "NotAllowedError",
            );
          }
          if (reply.action === "ok" && reply.data) {
            return buildAssertionCredential(reply.data);
          }
          throw new DOMException("LocalVault could not complete the request.", "NotAllowedError");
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
    const detail = event && event.detail;
    if (!detail) return;
    blockConditional = Boolean(detail.enabled);
    if (typeof detail.intercept === "boolean") {
      passkeyInterceptionEnabled = detail.intercept;
    }
    if (!configured) {
      configured = true;
      for (const entry of [...pendingRequests.values()]) entry.dispatch();
    }
    if (blockConditional) sweepInputs(document);
  });
})();
