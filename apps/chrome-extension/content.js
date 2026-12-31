const detect = globalThis.LocalVaultDetect;
const ext = globalThis.browser || globalThis.chrome;

function isForeignFrame(rulesText = "") {
  if (window.top === window) return false;
  const ancestors =
    window.location && window.location.ancestorOrigins
      ? Array.from(window.location.ancestorOrigins)
      : [];
  try {
    return detect.isForeignLoginFrame(
      false,
      window.location.origin,
      window.parent.location.origin,
      ancestors,
      rulesText,
    );
  } catch {
    return detect.isForeignLoginFrame(true, window.location.origin, "", ancestors, rulesText);
  }
}

(function initLocalVaultContent() {
  if (!ext || !ext.runtime || !ext.runtime.id) return;
  // XML and SVG documents (an image or a feed opened in a frame) have no HTML elements: their
  // elements carry no style, and nothing there is a form to fill.
  if (!(document.documentElement instanceof HTMLElement)) return;
  let foreign = isForeignFrame("");
  const ACCENT = "#1A6DFF";

  let extensionContextAlive = true;
  /** @type {MutationObserver | null} */
  let domObserver = null;

  function teardownInvalidatedContext() {
    if (!extensionContextAlive) return;
    extensionContextAlive = false;
    if (domObserver) {
      try {
        domObserver.disconnect();
      } catch {}
      domObserver = null;
    }
    try {
      clearTimeout(quickCheckTimer);
      clearTimeout(flowCheckTimer);
    } catch {}
    try {
      popupHost.remove();
      badgesHost.remove();
      dialogObserver.disconnect();
      dialogLayer.remove();
      bannerHost.remove();
      noticeHost.remove();
      quickVisibilityObserver.disconnect();
      quickIntersectionObserver?.disconnect();
      quickAccountObserver.disconnect();
      saveErrorObserver.disconnect();
      quickHost.remove();
    } catch {}
  }

  function isRuntimeAlive() {
    if (!extensionContextAlive) return false;
    try {
      if (ext && ext.runtime && ext.runtime.id && typeof ext.runtime.sendMessage === "function") {
        return true;
      }
    } catch {}
    teardownInvalidatedContext();
    return false;
  }

  let suggestionGeneration = 0;
  function sendRuntimeMessage(message, callback) {
    const generation = suggestionGeneration;
    if (!isRuntimeAlive()) {
      if (typeof callback === "function") callback(null);
      return false;
    }
    try {
      if (typeof callback === "function") {
        ext.runtime.sendMessage(message, (res) => {
          try {
            const err = ext?.runtime?.lastError;
            if (err && /invalidated/i.test(String(err.message || ""))) {
              teardownInvalidatedContext();
              callback(null);
              return;
            }
          } catch {
            teardownInvalidatedContext();
            callback(null);
            return;
          }
          callback(generation !== suggestionGeneration &&
            ["matches", "quick-logins", "autofill_profiles", "search", "autofill_fill", "reveal"].includes(message.cmd) ? null : res);
        });
      } else {
        ext.runtime.sendMessage(message, () => {
          try {
            void ext?.runtime?.lastError;
          } catch {
            teardownInvalidatedContext();
          }
        });
      }
      return true;
    } catch {
      teardownInvalidatedContext();
      if (typeof callback === "function") callback(null);
      return false;
    }
  }

  let prefs = {
    desktopIntegration: true,
    suppressBrowserPasskeyAutofill: true,
    showInlineIcons: true,
    showSaveBanner: true,
    showQuickSignInBanner: true,
    allowPaymentIframes: true,
    defaultAutosubmit: true,
    excludedDomains: [],
  };
  let rules = "";
  let remembered = null;
  let filledAt = 0;
  let loginAutofilledAt = 0;
  let isProgrammaticFill = false;
  let hostStatus = { browser_autofill_only: false, browser_hide_page_eye: false };

  // Popup state
  const popupHost = document.createElement("div");
  popupHost.style.cssText = "all: initial; position: fixed; z-index: 2147483647;";
  const popupShadow = popupHost.attachShadow({ mode: "closed" });

  // Inline field badges layer (closed Shadow DOM)
  const badgesHost = document.createElement("div");
  badgesHost.style.cssText =
    "all: initial; position: fixed; inset: 0; pointer-events: none; z-index: 2147483646;";
  const badgesShadow = badgesHost.attachShadow({ mode: "closed" });

  // A native modal makes everything outside it inert. A manual popover
  // inside it stays interactive and escapes clipping and transformed ancestors.
  // Keep the two closed shadows together so badges never cover the menu.
  const dialogLayer = document.createElement("div");
  dialogLayer.style.cssText = "all: initial; position: fixed; inset: 0; pointer-events: none; z-index: 2147483647;";
  const dialogObserver = new MutationObserver(() => refreshDialogFields());
  const canPopover = typeof dialogLayer.showPopover === "function";
  const layerSelector = 'dialog[open], [role="dialog"], [aria-modal="true"]' +
    (canPopover ? ', [popover]:popover-open' : '');
  function fieldLayer(panel) {
    if (!panel) return document.documentElement;
    if (panel === dialogLayer) return dialogLayer;
    if (dialogLayer.parentNode !== panel) {
      dialogObserver.disconnect();
      dialogLayer.remove();
      panel.append(dialogLayer);
      dialogObserver.observe(panel, {
        attributeFilter: ["open", "hidden", "aria-hidden", "inert", "style", "class"],
      });
    }
    if (canPopover && !dialogLayer.matches(":popover-open")) {
      dialogLayer.popover = "manual";
      try {
        dialogLayer.showPopover();
      } catch (error) {
        if (error.name !== "InvalidStateError") throw error;
      }
      // A page can cancel beforetoggle or remove the panel during that event.
      if (!dialogLayer.matches(":popover-open")) dialogLayer.removeAttribute("popover");
    }
    return dialogLayer;
  }

  function releaseDialogLayer() {
    if (dialogLayer.childElementCount) return;
    dialogObserver.disconnect();
    dialogLayer.remove();
  }

  // A dialog can treat the extension hosts as outside clicks and unmount
  // the field before the asynchronous vault reply arrives.
  for (const root of [badgesShadow, popupShadow]) {
    for (const type of ["pointerdown", "mousedown", "click"]) {
      root.addEventListener(type, event => event.stopPropagation());
    }
  }

  // Save/update floating banner (top frame only)
  const bannerHost = document.createElement("div");
  bannerHost.style.cssText =
    "all: initial; position: fixed; top: 14px; right: 14px; z-index: 2147483647;";
  const bannerShadow = bannerHost.attachShadow({ mode: "closed" });
  let lastTypedSaveCandidate = null;
  let samePagePromptTimer = null;
  let otpQrBannerActive = false;
  let recoveryCard = null;
  let recoveryBatch = null;
  let recoveryBusy = false;

  // Quick Sign-In floating pill & "Autres identifiants" panel (top frame only)
  const quickHost = document.createElement("div");
  quickHost.style.cssText =
    "all: initial; position: fixed; top: 14px; left: 50%; transform: translateX(-50%); z-index: 2147483647;";
  const quickShadow = quickHost.attachShadow({ mode: "closed" });

  /** @type {HTMLInputElement | HTMLSelectElement | null} */
  let currentField = null;
  const manuallyEdited = new WeakSet();
  const autofilledLoginFields = new WeakSet();
  let fieldEdited = false;
  let inputRevision = 0;
  let codeRequest = 0;
  let advanceRevision = 0;
  // A page may submit synchronously from an input handler, before the
  // preference lookup or our first timer. Never follow it with another click.
  const cancelAdvance = () => { advanceRevision++; };
  window.addEventListener("submit", cancelAdvance, true);
  window.addEventListener("pagehide", cancelAdvance, true);
  window.addEventListener("keydown", event => {
    if (event.key === "Enter") cancelAdvance();
  }, true);
  window.addEventListener("click", event => {
    const target = event.composedPath()[0];
    if (target instanceof Element && target.closest('button, input[type="submit"], input[type="button"], [role="button"]')) {
      cancelAdvance();
    }
  }, true);
  let currentGroup = "login";
  let currentDetailedKind = "ignore";
  let activeIndex = 0;
  let suggestions = [];
  /** Why the list is empty when LocalVault answered with an error, shown instead of "no item". */
  let suggestionsError = "";
  /**
   * A sign-up filled from an identity on a form without password: what to offer for saving once
   * that form is sent.
   * @type {{ username: string, url: string, at: number, form: HTMLFormElement | null, field: Element } | null}
   */
  let passwordlessSignup = null;
  let popupSearchQuery = "";
  let expandedHandle = "";
  let fieldTypedQuery = "";
  let popupViewMode = "list";
  let emailPicker = null;
  let popupGeneratedPassword = "";
  let newPasswordMenu = false;
  let popupPreferIdentitiesFirst = false;
  let pageExcluded = false;

  // Quick Sign-In banner state
  let quickMatches = [];
  let quickExpanded = false;
  let quickSearchQuery = "";
  let quickTypedQuery = "";
  let quickPreferredUsername = "";
  let quickActiveIndex = 0;
  let quickDismissedKey = "";
  let suggestionDismissedKey = "";
  let quickCheckTimer = null;
  let quickRequest = 0;
  let quickOpeningRetries = 0;
  let flowCheckTimer = null;
  const completedFlowSteps = new Set();
  const pendingPasswordFields = new WeakSet();

  /** @type {Map<HTMLElement, { kind: string, group: string, btn: HTMLElement }>} */
  const trackedFields = new Map();
  let scanScheduled = false;
  let tokenScanTimer = 0;
  const offeredApiTokens = new Set();
  const dismissedApiTokens = new Set();

  // Bootstrap preferences & PSL rules
  sendRuntimeMessage({ cmd: "get-prefs" }, (res) => {
    if (res && typeof res === "object") {
      prefs = { ...prefs, ...res };
      const host = location.hostname.replace(/^www\./, "").toLowerCase();
      pageExcluded = Array.isArray(prefs.excludedDomains) && prefs.excludedDomains.includes(host);
      scheduleTokenScan();
    }
    window.dispatchEvent(
      new CustomEvent("lv-passkey-guard-config", {
        detail: {
          enabled: Boolean(
            !pageExcluded &&
              prefs.desktopIntegration &&
              prefs.suppressBrowserPasskeyAutofill !== false,
          ),
          intercept: Boolean(!pageExcluded && prefs.desktopIntegration),
        },
      }),
    );
    if (!pageExcluded && prefs.desktopIntegration) {
      syncHostStatusAndPendingSave();
      scheduleScan();
      scheduleQrScan();
      scheduleRecoveryScan();
      scheduleQuickSignInCheck();
      scheduleLoginFlowCheck();
    }
  });

  function syncHostStatusAndPendingSave() {
    if (foreign || pageExcluded || !prefs.desktopIntegration) return;
    sendRuntimeMessage({ cmd: "status" }, (st) => {
      if (st && typeof st === "object") {
        hostStatus = {
          browser_autofill_only: Boolean(st.browser_autofill_only),
          browser_hide_page_eye: Boolean(st.browser_hide_page_eye),
        };
        if (st.unlocked && prefs.showSaveBanner && !hostStatus.browser_autofill_only) {
          checkPendingSaveForTab();
        }
      }
    });
  }

  if (ext?.storage?.onChanged) {
    ext.storage.onChanged.addListener((changes, areaName) => {
      if (areaName !== "local") return;
      if (changes.lv_browser_locked?.newValue === false && popupViewMode === "locked") closePopup();
      if (changes.lv_browser_locked?.newValue && (saveOffer || activeSaveCandidate)) dismissSaveFloatingBanner();
      if (changes.lv_browser_locked?.newValue || changes.lv_suggestion_scope ||
          JSON.stringify(changes.lv_prefs?.oldValue?.enabledVaultIds) !==
          JSON.stringify(changes.lv_prefs?.newValue?.enabledVaultIds)) {
        if (activePasskeyReqId) replyPasskey(activePasskeyReqId, {action:"cancel"});
        suggestionGeneration++;
        codeRequest++;
        cancelAdvance();
        remembered = null;
        lastLinkedItemId = null;
        pendingOtpConfirmation = null;
        closeRecoveryOffer();
        recoveryBatch = null;
        pendingPayment = null;
        paymentGeneration++;
        suggestions = [];
        quickMatches = [];
        const showLock = changes.lv_browser_locked?.newValue && currentGroup === "login" &&
          !newPasswordMenu && currentField?.isConnected && currentField.getRootNode().activeElement === currentField &&
          (popupHost.isConnected || pendingLoginLookup === loginRequest);
        closePopup();
        closeQuickSignIn(false);
        if (showLock && !pageExcluded && prefs.desktopIntegration) showFieldLock(currentField, true);
        if (!changes.lv_browser_locked?.newValue) {
          scheduleQuickSignInCheck();
          scheduleRecoveryScan();
        }
      }
      if (changes.lv_prefs || changes["autosubmit:" + autoSubmitDomain()]) cancelAdvance();
      if (!changes.lv_prefs?.newValue) return;
      const next = changes.lv_prefs.newValue;
      prefs = {
        ...prefs,
        ...next,
        defaultAutosubmit: next.defaultAutosubmitExplicit ? Boolean(next.defaultAutosubmit) : true,
      };
      // « Masquer sur cette page » or the excluded sites in the settings apply at once.
      const host = location.hostname.replace(/^www\./, "").toLowerCase();
      const nextExcluded = Array.isArray(prefs.excludedDomains) && prefs.excludedDomains.includes(host);
      if (nextExcluded !== pageExcluded || changes.lv_prefs.oldValue?.desktopIntegration !== prefs.desktopIntegration) {
        pageExcluded = nextExcluded;
        if (pageExcluded || !prefs.desktopIntegration) {
          closePopup();
          clearBadges();
        } else if (!foreign && prefs.desktopIntegration) {
          scheduleScan();
        }
      }
      if (pageExcluded || !prefs.showSaveBanner || !prefs.desktopIntegration) {
        closeRecoveryOffer();
        recoveryBatch = null;
        if (saveOffer || activeSaveCandidate) dismissSaveFloatingBanner();
      }
      // The quick sign-in bar follows its setting at once.
      if (pageExcluded || !prefs.desktopIntegration || prefs.showQuickSignInBanner === false) {
        closeQuickSignIn(false);
      } else {
        scheduleQuickSignInCheck();
      }
    });
  }

  if (typeof ext.runtime?.getURL === "function") {
    fetch(ext.runtime.getURL("public_suffix_list.dat"))
      .then((response) => response.text())
      .then((text) => {
        rules = text;
        const nextForeign = isForeignFrame(rules);
        if (nextForeign !== foreign) {
          foreign = nextForeign;
          if (!foreign && !pageExcluded && prefs.desktopIntegration) {
            syncHostStatusAndPendingSave();
            scheduleScan();
            scheduleQrScan();
            scheduleRecoveryScan();
            scheduleLoginFlowCheck();
          } else if (foreign) {
            clearBadges();
            closePopup();
          }
        }
      })
      .catch(() => {
        rules = "";
      });
  }

  const {
    isElementVisible,
    isFieldVisible,
    isAriaCombobox,
    describeElement,
    composedParent,
    composedClosest,
    composedContains,
    queryOpen,
    collectFormControls,
    findModalContainer,
  } = globalThis.LocalVaultFields;

  /** Builds a fixed SVG icon from markup without innerHTML (parsed as an SVG document, never as page HTML). */
  function svgIcon(markup) {
    const svgDocument = new DOMParser().parseFromString(
      markup.replace("<svg ", '<svg xmlns="http://www.w3.org/2000/svg" '),
      "image/svg+xml",
    );
    return document.importNode(svgDocument.documentElement, true);
  }

  function hasLoginUserAndPassword(controls) {
    let hasUser = false;
    let hasPass = false;
    for (const c of controls) {
      const k = detect.classifyDetailedField(c);
      if (k === "username" || k === "email") hasUser = true;
      else if (k === "password" || k === "new-password") hasPass = true;
      if (hasUser && hasPass) return true;
    }
    return false;
  }


  function credentialForm(field) {
    return field?.form || composedClosest(field, 'form, [role="form"], faceplate-form');
  }

  function resolveLoginContext(targetField) {
    const modalRoot = findModalContainer(targetField);
    const stopRoot = modalRoot || document.body || document.documentElement;

    let container = null;
    let controls = [];

    // 1. Prefer the field's native <form> when it already contains both username and password,
    //    OR when it is a standalone password confirmation form (has its own submit button).
    const form = credentialForm(targetField);
    if (form) {
      const formControls = collectFormControls(form);
      if (
        hasLoginUserAndPassword(formControls) ||
        (targetField instanceof HTMLInputElement &&
          targetField.type === "password" &&
          Boolean(findLoginAdvanceButton(form, true, { allowDisabled: true })))
      ) {
        container = form;
        controls = formControls;
      }
    }

    // 2. Otherwise walk up ancestors (never escaping a modal) to find the tightest container
    //    holding both username and password (handles React modals without <form> or split <form>s).
    if (!container && targetField instanceof Element) {
      let cur = composedParent(targetField);
      let depth = 0;
      while (cur && depth < 14) {
        const candidateControls = collectFormControls(cur);
        if (hasLoginUserAndPassword(candidateControls)) {
          container = cur;
          controls = candidateControls;
          break;
        }
        if (cur === stopRoot) break;
        cur = composedParent(cur);
        depth += 1;
      }
    }

    // 3. Fallback (e.g. multi-step login with only username or only password visible)
    if (!container) {
      container = form || modalRoot || document;
      controls = collectFormControls(container);
    }

    const login = detect.pickLoginPairForField(controls, targetField);

    return { container, controls, login };
  }

  // Some sites keep autocomplete="one-time-code" when switching to a
  // printed recovery code. A link offering recovery is not the field label.
  function isRecoveryField(element) {
    const label = [element.labels?.[0]?.textContent, element.getAttribute("aria-label"), element.name, element.id]
      .join(" ").replace(/[_-]/g, " ");
    return /(?:backup|recovery) *code|code de (?:secours|récupération)|código de (?:respaldo|recuperación|recuperação)|codice di (?:backup|recupero)|wiederherstellungscode/i.test(label);
  }

  function fieldKindForSuggestions(field) {
    const kind = detect.classifyDetailedField(field);
    return (kind === "totp" || kind === "totp-digit") && isRecoveryField(field.element) ? "ignore" : kind;
  }

  function getFieldContext(target) {
    const scope = credentialForm(target) || document;
    const controls = collectFormControls(scope);
    const detailedKinds = controls.map(fieldKindForSuggestions);
    const index = controls.findIndex(control => control.element === target);
    const detailedKind = index >= 0 ? detailedKinds[index] :
      fieldKindForSuggestions({ ...describeElement(target), element: target });
    const group = detect.detectFieldGroup(detailedKind, detailedKinds);
    return { detailedKind, group, controls };
  }

  function hasLoginButton(root, visibleOnly = false) {
    const buttons = root.querySelectorAll('button, input[type="submit"]');
    return Array.from(buttons).some(button =>
      (!visibleOnly || isElementVisible(button)) &&
      /^(sign in|log in|login|connexion|se connecter)$/i.test((button.value || button.textContent || "").trim()));
  }

  // Context can scroll above the viewport. It is never a fill target.
  function renderedContext(element) {
    if (element.closest('[aria-hidden="true"], [hidden], [inert]')) return false;
    const rect = element.getBoundingClientRect();
    const style = getComputedStyle(element);
    return rect.width >= 4 && rect.height >= 4 && style.visibility === "visible" && Number(style.opacity) > 0.05;
  }

  // Registration headings are often outside the form. Require a separate email, handle
  // and password owned by this form before using a nearby heading or a public handle hint.
  function isRegistrationWithHandle(target, controls) {
    const form = credentialForm(target);
    if (!form) return false;
    const owned = (controls || collectFormControls(form)).filter(c => credentialForm(c.element) === form);
    // Scrolling can hide the email and username above the password field.
    for (const input of form.querySelectorAll("input")) {
      if (input.getBoundingClientRect().bottom > 0 || !renderedContext(input) ||
          input.matches(":disabled, [readonly]") || credentialForm(input) !== form) continue;
      owned.push(describeElement(input));
    }
    const { identity, login } = detect.pickStructuredFields(owned);
    if (!identity.email || !identity.username || !login.password) return false;
    if (owned.some(c => c.autocomplete?.split(/\s+/).includes("current-password"))) return false;
    if (detect.isPublicHandle(identity.username) || login.newPasswords.length) return true;
    if (hasLoginButton(form)) return false;
    return hasSignupHeading(form);
  }

  function hasSignupHeading(form, strict = false) {
    const signup = text => strict
      ? /^(?:sign[ -]?up|register|create (?:an? |your )?account|cr[ée]er (?:un|mon|votre) compte|inscription|s'inscrire)\b/i.test(
          text.trim().replace(/’/g, "'").replace(/\s+/g, " "))
      : detect.isSignup(text.replace(/’/g, "'"));
    if (!strict && signup(form.innerText)) return true;
    if (strict && Array.from(form.querySelectorAll('h1,h2,legend,[role="heading"],button[type="submit"],input[type="submit"]'))
        .some(node => !node.closest("a,nav,aside,footer") && renderedContext(node) &&
          signup(node.innerText || node.value || ""))) return true;
    // The title can live in a sibling of the form's wrapper. Stop at the nearest
    // heading, and never borrow a title from a different form or navigation bar.
    for (let node = form, depth = 0; node && depth < 3; node = node.parentElement, depth++) {
      for (let prev = node.previousElementSibling; prev; prev = prev.previousElementSibling) {
        if (prev.matches("form, [role=form]") || prev.querySelector("form, [role=form]")) return false;
        const selector = "h1, h2, [role=heading]";
        const headings = prev.matches(selector) ? [prev] : prev.querySelectorAll(selector);
        for (const heading of Array.from(headings).reverse()) {
          if (!heading.closest("a, nav, aside, footer") && renderedContext(heading)) return signup(heading.innerText);
        }
      }
      if (node.matches("main, [role=main], dialog, [role=dialog]")) break;
    }
    return false;
  }

  // A contact selection can include a password only on an unambiguous signup.
  // Never infer permission from a password count or a link to a signup page.
  function signupTargets(field, controls) {
    const form = credentialForm(field);
    if (!form || foreign || window !== window.top || !window.isSecureContext ||
        hostStatus.browser_autofill_only || hasLoginButton(form)) return null;
    if (form instanceof HTMLFormElement && (!URL.canParse(form.action) ||
        new URL(form.action).origin !== location.origin)) return null;
    const owned = controls.filter(control => credentialForm(control.element) === form);
    const emails = owned.filter(control => detect.classifyDetailedField(control) === "email");
    if (!emails.length || emails.length > 2 || (emails.length === 2 && !isRepeatedField(emails[1]))) return null;
    const passwords = owned.filter(control => ["password", "new-password"].includes(detect.classifyDetailedField(control)));
    if (!passwords.length || passwords.length > 2 || passwords.some(control =>
        control.type !== "password" || control.element.value ||
        control.element.autocomplete.split(/\s+/).includes("current-password") ||
        /\b(current|old|existing|actuel|ancien|existant)\b/.test(fieldHints(control)))) return null;
    if (passwords.length === 2 && !isRepeatedField(passwords[1]) &&
        !passwords.every(control => control.element.autocomplete === "new-password")) return null;
    if (!hasSignupHeading(form, true) && !(emails.length === 2 && passwords.length === 2 &&
        passwords.every(control => control.element.autocomplete === "new-password"))) return null;
    return { form, email: emails[0].element, passwords: passwords.map(control => control.element), url: location.href };
  }

  function isNewPasswordContext(target, detailedKind, controls) {
    if (detailedKind === "new-password") return true;
    if (!(target instanceof HTMLInputElement) || target.type !== "password") return false;
    if (target.autocomplete.split(/\s+/).includes("current-password")) return false;
    const root = credentialForm(target) || document.body;
    // A login often links to registration in the same form.
    if (signupTargets(target, controls || collectFormControls(root))?.passwords.includes(target)) return true;
    if (root.querySelector('input[autocomplete="new-password"]')) return false;
    return detect.isSignupContext({ text: root.innerText || "", hasLoginSubmit: hasLoginButton(root) }) ||
      isRegistrationWithHandle(target, controls);
  }

  function scheduleScan() {
    if (scanScheduled || pageExcluded || !prefs.desktopIntegration || !prefs.showInlineIcons) return;
    scanScheduled = true;
    requestAnimationFrame(() => {
      scanScheduled = false;
      scanAndPlaceIcons();
    });
  }

  /** What LocalVault makes of every visible field of the page: its kind and the menu it opens. */
  function analyzePageFields() {
    const controls = collectFormControls(document, domObserver);
    const allKinds = controls.map(fieldKindForSuggestions);
    return controls.map((desc, i) => ({
      element: desc.element,
      kind: allKinds[i],
      group: detect.detectFieldGroup(allKinds[i], allKinds),
    }));
  }

  // Read by the page corpus test through the DevTools protocol. This lives in the extension's
  // isolated world: the page's own scripts cannot see it.
  globalThis.__localVaultAnalyzePageFields = analyzePageFields;

  function scanAndPlaceIcons() {
    if (pageExcluded || !prefs.desktopIntegration || !prefs.showInlineIcons) {
      clearBadges();
      return;
    }
    const seen = new Set();
    let focused = document.activeElement;
    while (focused?.shadowRoot?.activeElement) focused = focused.shadowRoot.activeElement;
    const anchor = popupHost.isConnected || focused === badgesHost ? currentField : focused;
    const panel = composedClosest(anchor, layerSelector);

    for (const { element: el, kind, group } of analyzePageFields()) {
      if (!(el instanceof HTMLInputElement)) continue;
      if (panel && !composedContains(panel, el)) continue;
      if (kind === "ignore" || kind === "totp-digit") continue;
      // Strict cross-origin policy: only payment card fields get icons in foreign frames
      if (foreign && (!prefs.allowPaymentIframes || !detect.isPaymentFieldKind(kind))) continue;
      if (group === "ignore") continue;

      seen.add(el);
      let entry = trackedFields.get(el);
      if (!entry) {
        const btn = createInlineBadgeButton(el, kind, group);
        badgesShadow.append(btn);
        entry = { kind, group, btn };
        trackedFields.set(el, entry);
      } else {
        entry.kind = kind;
        entry.group = group;
      }
      positionInlineBadge(el, entry.btn);
    }

    for (const [el, entry] of trackedFields.entries()) {
      if (!seen.has(el) || !el.isConnected) {
        entry.btn.remove();
        trackedFields.delete(el);
      }
    }

    if (trackedFields.size > 0) {
      const layer = fieldLayer(panel);
      if (badgesHost.parentNode !== layer) layer.append(badgesHost);
    } else {
      badgesHost.remove();
    }
    releaseDialogLayer();
  }

  function clearBadges() {
    for (const entry of trackedFields.values()) entry.btn.remove();
    trackedFields.clear();
    badgesHost.remove();
    releaseDialogLayer();
  }

  // Keep the mark self-contained even when extension images can't load.
  function vaultMark(size, label = "") {
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("viewBox", "0 0 128 128");
    svg.style.cssText = `display:block;width:${size}px;height:${size}px;flex:none;pointer-events:none;`;
    if (label) {
      svg.setAttribute("role", "img");
      svg.setAttribute("aria-label", label);
    } else {
      svg.setAttribute("aria-hidden", "true");
    }
    svg.innerHTML = '<rect x="10" y="10" width="108" height="108" rx="26" fill="#1c1917"/>' +
      '<g fill="none" stroke="#e8d5ab"><rect x="31.5" y="29" width="65" height="70" rx="9" stroke-width="3.5"/>' +
      '<circle cx="64" cy="59" r="8.5" stroke-width="5.5"/></g>' +
      '<rect x="59.5" y="66" width="9" height="20" rx="2" fill="#e8d5ab"/>';
    return svg;
  }

  function createInlineBadgeButton(inputEl, kind, group) {
    const dark = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
    const pill = document.createElement("div");
    pill.dataset.lvPill = "1";
    pill.style.cssText = [
      "position: fixed",
      "pointer-events: auto",
      "height: 24px",
      "width: 42px",
      "padding: 0",
      `border: 1px solid ${dark ? "rgba(255,255,255,0.16)" : "rgba(0,0,0,0.12)"}`,
      "border-radius: 7px",
      `background: ${dark ? "rgba(36,36,40,0.92)" : "rgba(255,255,255,0.94)"}`,
      "box-shadow: 0 1px 3px rgba(0,0,0,0.12)",
      "display: flex",
      "align-items: center",
      "overflow: hidden",
      "opacity: 0.92",
      "transition: opacity 0.14s ease, box-shadow 0.14s ease, border-color 0.14s ease",
      "box-sizing: border-box",
    ].join(";");

    const logoBtn = document.createElement("button");
    logoBtn.type = "button";
    logoBtn.title =
      group === "card"
        ? "Remplir avec une carte LocalVault"
        : group === "identity"
          ? "Remplir avec une identité LocalVault"
          : group === "totp"
            ? "Remplir le code 2FA LocalVault"
            : "Remplir rapidement avec LocalVault";
    logoBtn.style.cssText = [
      "flex: 1 1 auto",
      "height: 100%",
      "padding: 0 3px",
      "border: 0",
      "background: transparent",
      "cursor: pointer",
      "display: flex",
      "align-items: center",
      "justify-content: center",
    ].join(";");

    logoBtn.append(vaultMark(16, "LocalVault"));

    const divider = document.createElement("span");
    divider.dataset.lvPillPart = "caret";
    divider.style.cssText = `width:1px;height:14px;background:${dark ? "rgba(255,255,255,0.14)" : "rgba(0,0,0,0.1)"};flex:0 0 auto;`;

    const caretBtn = document.createElement("button");
    caretBtn.type = "button";
    caretBtn.dataset.lvPillPart = "caret";
    caretBtn.title = "Afficher tous les comptes et outils LocalVault";
    caretBtn.style.cssText = [
      "width: 16px",
      "height: 100%",
      "padding: 0",
      "border: 0",
      "background: transparent",
      `color: ${dark ? "#d1d1d6" : "#48484a"}`,
      "cursor: pointer",
      "display: flex",
      "align-items: center",
      "justify-content: center",
      "flex: 0 0 auto",
      "font-size: 9px",
      "line-height: 1",
    ].join(";");
    caretBtn.innerHTML =
      '<svg width="9" height="9" viewBox="0 0 12 12" fill="none" aria-hidden="true" style="transition:transform 0.15s ease;display:block;"><path d="M2.5 4.25L6 7.75L9.5 4.25" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>';

    pill.append(logoBtn, divider, caretBtn);

    pill.addEventListener("mouseenter", () => {
      pill.style.opacity = "1";
      pill.style.borderColor = ACCENT;
      pill.style.boxShadow = "0 2px 8px rgba(26,109,255,0.18)";
    });
    pill.addEventListener("mouseleave", () => {
      pill.style.opacity = "0.92";
      pill.style.borderColor = dark ? "rgba(255,255,255,0.16)" : "rgba(0,0,0,0.12)";
      pill.style.boxShadow = "0 1px 3px rgba(0,0,0,0.12)";
    });

    logoBtn.addEventListener("mousedown", (event) => {
      if (!event.isTrusted || event.button !== 0) return;
      event.preventDefault();
      event.stopPropagation();
      if (isPopupOpenFor(inputEl)) {
        if (popupViewMode === "locked") return openFieldUnlock();
        closePopup();
        return;
      }
      inputEl.focus();
      // The icon always shows something: the one entry is filled at once, anything else opens the list.
      openSuggestionsForField(inputEl, { quickFillIfSingle: true, forceOpen: true, userAsked: true });
    });

    caretBtn.addEventListener("mousedown", (event) => {
      if (!event.isTrusted || event.button !== 0) return;
      event.preventDefault();
      event.stopPropagation();
      if (isPopupOpenFor(inputEl)) {
        if (popupViewMode === "locked") return openFieldUnlock();
        closePopup();
        return;
      }
      inputEl.focus();
      openSuggestionsForField(inputEl, { quickFillIfSingle: false, forceOpen: true, userAsked: true });
    });

    return pill;
  }

  function isPopupOpenFor(inputEl) {
    return Boolean(
      currentField === inputEl &&
        popupHost.isConnected &&
        popupShadow.querySelector("[data-popup]"),
    );
  }

  function updateBadgeCaretStates() {
    for (const [el, entry] of trackedFields.entries()) {
      const open = isPopupOpenFor(el);
      const caret = entry.btn.querySelector("button[data-lv-pill-part='caret']");
      if (caret instanceof HTMLElement) {
        caret.setAttribute("aria-expanded", open ? "true" : "false");
        const svg = caret.querySelector("svg");
        if (svg instanceof SVGElement) {
          svg.style.transform = open ? "rotate(180deg)" : "rotate(0deg)";
        }
      }
    }
  }

  function isLocalVaultOverlay(node) {
    return (
      node === popupHost ||
      node === badgesHost ||
      node === bannerHost ||
      node === quickHost
    );
  }

  function isBadgeOccluded(inputEl, left, top, pillWidth, pillHeight = 24) {
    if (typeof document.elementsFromPoint !== "function") return false;
    const cy = top + pillHeight / 2;
    const samplePoints = [
      [left + 4, cy],
      [left + pillWidth - 4, cy],
    ];
    for (const [x, y] of samplePoints) {
      if (x < 0 || y < 0 || x >= window.innerWidth || y >= window.innerHeight) {
        return true;
      }
      const stack = document.elementsFromPoint(x, y);
      const topEl = stack.find((node) => !isLocalVaultOverlay(node));
      if (!topEl) continue;
      if (topEl === inputEl || inputEl.contains(topEl) || composedContains(topEl, inputEl)) {
        continue;
      }
      if (topEl instanceof HTMLLabelElement && (topEl.control === inputEl || topEl.parentElement === inputEl.parentElement)) {
        continue;
      }
      const labelledBy = (inputEl.getAttribute("aria-labelledby") || "").trim();
      if (
        labelledBy &&
        labelledBy.split(/\s+/).some((id) => {
          const refEl = document.getElementById(id);
          return refEl && (refEl === topEl || refEl.contains(topEl) || topEl.contains(refEl));
        })
      ) {
        continue;
      }
      // Floating-label / border overlays inside the same tight input widget box are part of the input, not an occlusion.
      // Anything the person can click there (an eye drawn without a real button) is a control, never covered.
      const clickable =
        topEl instanceof HTMLElement &&
        (topEl.closest("button, a[href], [role='button'], [onclick]") !== null ||
          getComputedStyle(topEl).cursor === "pointer");
      if (topEl instanceof HTMLElement && !(topEl instanceof HTMLButtonElement) && !clickable) {
        const inputRect = inputEl.getBoundingClientRect();
        const topRect = topEl.getBoundingClientRect();
        const sameWidgetBox =
          topRect.left >= inputRect.left - 14 &&
          topRect.right <= inputRect.right + 14 &&
          topRect.top >= inputRect.top - 14 &&
          topRect.bottom <= inputRect.bottom + 14;
        if (sameWidgetBox) {
          let ancestor = inputEl.parentElement;
          let shared = false;
          for (let d = 0; ancestor && d < 4; d += 1) {
            if (ancestor.contains(topEl)) {
              shared = true;
              break;
            }
            ancestor = ancestor.parentElement;
          }
          if (shared) continue;
        }
      }
      return true;
    }
    return false;
  }

  // Room taken at the right end of a card number field by the network logos the site draws there,
  // 0 when it draws none. These are often decorative overlays that a click goes through.
  function cardLogoSpace(inputEl, rect) {
    const middle = rect.left + rect.width / 2;
    let start = rect.right;
    const style = getComputedStyle(inputEl);
    if (style.backgroundImage.includes("url(")) {
      const x = style.backgroundPositionX.split(",")[0];
      const share = /(-?[\d.]+)%/.exec(x);
      const pixels = /^(-?[\d.]+)px$/.exec(x);
      if (share ? Number(share[1]) > 50 : pixels && Number(pixels[1]) > rect.width / 2) start = rect.right - 62;
    }
    for (let box = composedParent(inputEl), depth = 0; box && depth < 4; box = composedParent(box), depth += 1) {
      // Beyond the field's own wrapper, pictures belong to the rest of the page.
      if (box === document.body || box.getBoundingClientRect().height > rect.height * 2.5) break;
      for (const node of queryOpen(box, "img, svg, canvas, i, span, div")) {
        if (isLocalVaultOverlay(node)) continue;
        const r = node.getBoundingClientRect();
        const cy = (r.top + r.bottom) / 2;
        if (r.width < 8 || r.height < 8 || r.height > rect.height || r.left < middle || r.left >= start ||
            r.right > rect.right + 2 || cy < rect.top || cy > rect.bottom) continue;
        if (!node.matches("img, svg, canvas") && !getComputedStyle(node).backgroundImage.includes("url(")) continue;
        if (!node.checkVisibility({ opacityProperty: true, visibilityProperty: true })) continue;
        start = r.left;
      }
    }
    return Math.max(0, rect.right - start);
  }

  function positionInlineBadge(inputEl, btn) {
    if (!isFieldVisible(inputEl)) {
      btn.style.display = "none";
      return;
    }
    const rect = inputEl.getBoundingClientRect();
    const inView =
      rect.width >= 56 &&
      rect.height >= 15 &&
      rect.top >= -4 &&
      rect.bottom <= window.innerHeight + 4 &&
      rect.right >= 24 &&
      rect.right <= window.innerWidth + 4;
    if (!inView) {
      btn.style.display = "none";
      return;
    }
    // A filled expiry or CVV may occupy the entire input in a single card row.
    const kind = trackedFields.get(inputEl)?.kind;
    if (rect.width < 100 && inputEl.value && detect.isPaymentFieldKind(kind)) {
      btn.style.display = "none";
      return;
    }
    const pillHeight = Math.min(24, Math.max(16, Math.round(rect.height - 2)));
    const compact = rect.width < 136 || rect.height < 22;
    const pillWidth = compact ? pillHeight : 42;
    // A site's "show password" eye turns the field into a text field: it stays a password field
    // here, so the badge keeps leaving room for the eye instead of covering it.
    if (inputEl.type === "password") inputEl.dataset.lvWasPassword = "1";
    const isPasswordField = inputEl.type === "password" || inputEl.dataset.lvWasPassword === "1";
    const logoSpace = kind === "cc-number" && rect.width > 200 ? cardLogoSpace(inputEl, rect) : 0;
    const baseRightOffset = logoSpace ? logoSpace + 6 : isPasswordField ? (rect.width < 170 || rect.height < 24 ? 4 : 32) : 6;
    const candidateOffsets = [baseRightOffset];
    if (rect.width >= 160) {
      for (const extra of [32, 44, 68]) {
        if (extra > baseRightOffset && rect.right - pillWidth - extra >= rect.left + 36) {
          candidateOffsets.push(extra);
        }
      }
    }
    const top = rect.top + (rect.height - pillHeight) / 2;
    let left = null;
    for (const offset of candidateOffsets) {
      const candidateLeft = Math.max(rect.left + 4, rect.right - pillWidth - offset);
      if (!isBadgeOccluded(inputEl, candidateLeft, top, pillWidth, pillHeight)) {
        left = candidateLeft;
        break;
      }
    }
    if (left === null) {
      btn.style.display = "none";
      return;
    }
    btn.style.width = `${pillWidth}px`;
    btn.style.height = `${pillHeight}px`;
    btn.querySelectorAll("[data-lv-pill-part='caret']").forEach((node) => {
      if (node instanceof HTMLElement) node.style.display = compact ? "none" : "flex";
    });
    btn.style.display = "flex";
    btn.style.left = `${left}px`;
    btn.style.top = `${top}px`;
  }

  let repositionScheduled = false;
  function scheduleRepositionBadges() {
    if (repositionScheduled || (!paymentAnchor && trackedFields.size === 0)) return;
    repositionScheduled = true;
    requestAnimationFrame(() => {
      repositionScheduled = false;
      repositionAllBadges();
    });
  }

  function repositionAllBadges() {
    for (const [el, entry] of trackedFields.entries()) {
      if (!el.isConnected) {
        entry.btn.remove();
        trackedFields.delete(el);
        continue;
      }
      positionInlineBadge(el, entry.btn);
    }
    if (currentField && popupShadow.querySelector("[data-popup]")) {
      placePopup(currentField);
    }
  }

  // A hosted payment input can be just 40 px high. The extension service worker
  // forwards menu events to the outer document without exposing them to the site.
  let childMenu = null;
  let paymentAnchor = null;
  let paymentSource = null;
  let cardRequest = 0;
  let identityRequest = 0;
  let loginRequest = 0;
  let pendingLoginLookup = null;
  const cardLocale = ["en", "fr", "es", "it", "de", "pt"].indexOf((ext.i18n?.getUILanguage?.() || navigator.language || "en").split("-")[0]);
  const emailText = {
    more: ["More email addresses", "Autres adresses e-mail", "Más direcciones de correo", "Altri indirizzi e-mail", "Weitere E-Mail-Adressen", "Outros endereços de e-mail"],
    search: ["Search email addresses", "Rechercher une adresse e-mail", "Buscar una dirección de correo", "Cerca un indirizzo e-mail", "E-Mail-Adresse suchen", "Pesquisar um endereço de e-mail"],
    empty: ["No matching email addresses.", "Aucune adresse correspondante.", "No hay direcciones coincidentes.", "Nessun indirizzo corrispondente.", "Keine passende E-Mail-Adresse.", "Nenhum endereço correspondente."],
    back: ["Back", "Retour", "Volver", "Indietro", "Zurück", "Voltar"],
  };
  const emailLabel = key => emailText[key][Math.max(0, cardLocale)];
  const quickText = {
    chooseCodeAccount: ["Choose an account", "Choisir un compte", "Elegir una cuenta", "Scegli un account", "Konto auswählen", "Escolher uma conta"],
    fillCode: ["Fill code", "Remplir le code", "Rellenar código", "Inserisci codice", "Code einfügen", "Preencher código"],
    signIn: ["Sign in", "Connexion", "Iniciar sesión", "Accedi", "Anmelden", "Iniciar sessão"],
    showAll: ["Show all", "Voir tout", "Ver todo", "Mostra tutto", "Alle anzeigen", "Ver tudo"],
    alternative: ["Other login", "Autre identifiant", "Otro inicio de sesión", "Altro accesso",
      "Anderer Zugang", "Outro acesso"],
    alternatives: ["Other logins", "Autres identifiants", "Otros inicios de sesión", "Altri accessi",
      "Andere Zugänge", "Outros acessos"],
    search: ["Search all logins", "Rechercher dans tous les identifiants", "Buscar en todos los inicios de sesión",
      "Cerca in tutti gli accessi", "Alle Anmeldedaten durchsuchen", "Pesquisar em todos os acessos"],
    other: ["Username only", "Identifiant seul", "Solo usuario", "Solo nome utente", "Nur Benutzername", "Só utilizador"],
    confirm: ["Fill only the username on {site}?", "Remplir uniquement l’identifiant sur {site} ?",
      "¿Rellenar solo el usuario en {site}?", "Inserire solo il nome utente su {site}?",
      "Auf {site} nur den Benutzernamen eintragen?", "Preencher apenas o utilizador em {site}?"],
    collapse: ["Hide other logins", "Masquer les autres identifiants", "Ocultar otros inicios de sesión",
      "Nascondi gli altri accessi", "Andere Anmeldedaten ausblenden", "Ocultar os outros acessos"],
    local: ["Search logins", "Rechercher un identifiant", "Buscar inicios de sesión",
      "Cerca accessi", "Anmeldedaten suchen", "Pesquisar acessos"],
    empty: ["No matching logins.", "Aucun identifiant correspondant.", "No hay coincidencias.",
      "Nessun accesso corrispondente.", "Keine passenden Anmeldedaten.", "Nenhum acesso correspondente."],
    hint: ["Type a name, email or site.", "Saisissez un nom, une adresse e-mail ou un site.",
      "Escribe un nombre, correo o sitio.", "Digita un nome, un indirizzo e-mail o un sito.",
      "Name, E-Mail oder Website eingeben.", "Escreva um nome, e-mail ou site."],
    keys: ["↑ ↓ Navigate  ·  ↵ Select  ·  Esc Collapse", "↑ ↓ Parcourir  ·  ↵ Sélectionner  ·  Échap Réduire",
      "↑ ↓ Navegar  ·  ↵ Seleccionar  ·  Esc Contraer", "↑ ↓ Scorri  ·  ↵ Seleziona  ·  Esc Riduci",
      "↑ ↓ Navigieren  ·  ↵ Auswählen  ·  Esc Zuklappen", "↑ ↓ Navegar  ·  ↵ Selecionar  ·  Esc Recolher"],
  };
  const quickLabel = key => quickText[key][Math.max(0, cardLocale)];
  const usualPasswordText = {
    included: [
      "With usual password",
      "Avec le mot de passe habituel",
      "Con la contraseña habitual",
      "Con la password abituale",
      "Mit gewohntem Passwort",
      "Com a palavra-passe habitual",
    ][Math.max(0, cardLocale)],
    check: [
      "Check for a usual password",
      "Rechercher le mot de passe habituel",
      "Buscar la contraseña habitual",
      "Cerca la password abituale",
      "Nach gewohntem Passwort suchen",
      "Procurar a palavra-passe habitual",
    ][Math.max(0, cardLocale)],
    define: [
      "Set the usual password",
      "Définir le mot de passe habituel",
      "Definir la contraseña habitual",
      "Imposta la password abituale",
      "Gewohntes Passwort festlegen",
      "Definir a palavra-passe habitual",
    ][Math.max(0, cardLocale)],
    setup: [
      "Set a usual password in a LocalVault identity to use it here.",
      "Renseignez « Mot de passe habituel » dans une identité LocalVault pour l’utiliser ici.",
      "Añade una contraseña habitual a una identidad de LocalVault para usarla aquí.",
      "Imposta una password abituale in un’identità LocalVault per usarla qui.",
      "Lege in einer LocalVault-Identität ein gewohntes Passwort fest, um es hier zu verwenden.",
      "Defina uma palavra-passe habitual numa identidade do LocalVault para a usar aqui.",
    ][Math.max(0, cardLocale)],
    unavailable: [
      "Couldn’t check for usual passwords. Try again shortly.",
      "Impossible de vérifier les mots de passe habituels. Réessayez dans un instant.",
      "No se pudieron consultar las contraseñas habituales. Inténtalo de nuevo en un momento.",
      "Impossibile verificare le password abituali. Riprova tra poco.",
      "Gewohnte Passwörter konnten nicht abgerufen werden. Versuche es gleich noch einmal.",
      "Não foi possível consultar as palavras-passe habituais. Tente novamente dentro de instantes.",
    ][Math.max(0, cardLocale)],
  };
  const accountText = {
    close: ["Close", "Fermer", "Cerrar", "Chiudi", "Schließen", "Fechar"][Math.max(0, cardLocale)],
    dismiss: [
      "Close and hide on this page", "Fermer et ne plus afficher sur cette page",
      "Cerrar y ocultar en esta página", "Chiudi e nascondi su questa pagina",
      "Schließen und auf dieser Seite ausblenden", "Fechar e ocultar nesta página",
    ][Math.max(0, cardLocale)],
    browserLocked: [
      "The LocalVault extension is locked.", "L’extension LocalVault est verrouillée.",
      "La extensión de LocalVault está bloqueada.", "L’estensione LocalVault è bloccata.",
      "Die LocalVault-Erweiterung ist gesperrt.", "A extensão do LocalVault está bloqueada.",
    ][Math.max(0, cardLocale)],
    desktopLocked: [
      "LocalVault is locked on this computer.", "LocalVault est verrouillé sur cet ordinateur.",
      "LocalVault está bloqueado en este equipo.", "LocalVault è bloccato su questo computer.",
      "LocalVault ist auf diesem Computer gesperrt.", "O LocalVault está bloqueado neste computador.",
    ][Math.max(0, cardLocale)],
    openManually: [
      "Couldn’t open LocalVault. Click its icon in the browser toolbar.",
      "Impossible d’ouvrir LocalVault. Cliquez sur son icône dans la barre d’outils du navigateur.",
      "No se pudo abrir LocalVault. Haga clic en su icono en la barra de herramientas del navegador.",
      "Impossibile aprire LocalVault. Fai clic sulla sua icona nella barra degli strumenti del browser.",
      "LocalVault konnte nicht geöffnet werden. Klicke auf das Symbol in der Symbolleiste des Browsers.",
      "Não foi possível abrir o LocalVault. Clique no respetivo ícone na barra de ferramentas do navegador.",
    ][Math.max(0, cardLocale)],
    loading: [
      "Looking for accounts…", "Recherche de comptes…", "Buscando cuentas…",
      "Ricerca di account…", "Konten werden gesucht…", "A procurar contas…",
    ][Math.max(0, cardLocale)],
    opening: [
      "Opening your accounts…", "Ouverture de vos comptes…", "Abriendo sus cuentas…",
      "Apertura degli account…", "Konten werden geöffnet…", "A abrir as suas contas…",
    ][Math.max(0, cardLocale)],
    unavailable: [
      "LocalVault did not respond. Try again shortly.",
      "LocalVault n'a pas répondu. Réessayez dans un instant.",
      "LocalVault no ha respondido. Vuelva a intentarlo en unos instantes.",
      "LocalVault non ha risposto. Riprovi tra poco.",
      "LocalVault hat nicht geantwortet. Versuchen Sie es gleich noch einmal.",
      "O LocalVault não respondeu. Tente novamente dentro de instantes.",
    ][Math.max(0, cardLocale)],
  };
  const cardText = {
    incomplete: ["Could not fill the card. Check the form and try again.", "Remplissage impossible. Vérifiez le formulaire et réessayez.", "No se pudo rellenar la tarjeta. Revise el formulario e inténtelo de nuevo.", "Impossibile compilare i dati della carta. Verifichi il modulo e riprovi.", "Kartendaten konnten nicht ausgefüllt werden. Prüfen Sie das Formular und versuchen Sie es erneut.", "Não foi possível preencher o cartão. Verifique o formulário e tente novamente."][Math.max(0, cardLocale)],
    loading: ["Loading cards…","Chargement des cartes…","Cargando tarjetas…","Caricamento carte…","Karten werden geladen…","A carregar cartões…"][Math.max(0, cardLocale)],
    empty: ["No cards in the selected vaults.","Aucune carte dans les coffres sélectionnés.","No hay tarjetas en las bóvedas seleccionadas.","Nessuna carta nelle casseforti selezionate.","Keine Karten in den ausgewählten Tresoren.","Sem cartões nos cofres selecionados."][Math.max(0, cardLocale)],
    unavailable: ["Cards unavailable. Open LocalVault and try again.","Cartes indisponibles. Ouvrez LocalVault et réessayez.","Tarjetas no disponibles. Abra LocalVault e inténtelo de nuevo.","Carte non disponibili. Apra LocalVault e riprovi.","Karten nicht verfügbar. Öffnen Sie LocalVault und versuchen Sie es erneut.","Cartões indisponíveis. Abra o LocalVault e tente novamente."][Math.max(0, cardLocale)],
    locked: ["No cards in the unlocked accounts.","Aucune carte dans les comptes déverrouillés.","No hay tarjetas en las cuentas desbloqueadas.","Nessuna carta negli account sbloccati.","Keine Karten in den entsperrten Konten.","Sem cartões nas contas desbloqueadas."][Math.max(0, cardLocale)],
    restricted: ["Card suggestions are disabled in autofill-only mode.","Les suggestions de cartes sont désactivées en mode remplissage seul.","Las sugerencias de tarjetas están desactivadas en el modo de solo autorrelleno.","I suggerimenti delle carte sono disattivati nella modalità di sola compilazione automatica.","Im reinen Ausfüllmodus sind Kartenvorschläge deaktiviert.","As sugestões de cartões estão desativadas no modo de preenchimento automático exclusivo."][Math.max(0, cardLocale)],
  };
  function notifyPaymentMenu(open) {
    if (paymentAnchor && paymentSource) {
      sendRuntimeMessage({ cmd: "payment-menu-state", source: paymentSource, token: paymentAnchor, open });
    }
  }
  function showPaymentMenu(message) {
    let frame = document.activeElement;
    while (frame?.shadowRoot?.activeElement) frame = frame.shadowRoot.activeElement;
    if (!(frame instanceof HTMLIFrameElement) || !frame.isConnected || pageExcluded ||
        !prefs.desktopIntegration || !prefs.allowPaymentIframes) return;
    if (message.key) {
      if (paymentAnchor !== message.token || currentField !== frame || paymentSource !== message.source) return;
      if (message.key === "Escape") closePopup();
      else if (popupHost.isConnected) handlePopupKey(message.key, () => {});
      return;
    }
    paymentSource = message.source;
    openSuggestionsForField(frame, {
      paymentAnchor: message.token, forceOpen: !!message.forceOpen, userAsked: !!message.userAsked,
      quickFillIfSingle: !!message.quickFillIfSingle,
    });
  }

  function dismissChildMenu() {
    if (!childMenu) return;
    sendRuntimeMessage({ cmd: "payment-menu", token: childMenu.token, key: "Escape" });
    childMenu = null;
  }

  document.addEventListener("focusout", event => {
    const menu = childMenu;
    if (!menu || !event.isTrusted || event.composedPath()[0] !== menu.field) return;
    // A browser window losing focus also fires focusout in the active frame.
    // Only dismiss when focus actually moved away from this field.
    const moved = !!event.relatedTarget;
    setTimeout(() => {
      if (menu !== childMenu) return;
      if (!menu.field.isConnected || moved ||
          (document.hasFocus() && menu.field.getRootNode().activeElement !== menu.field)) dismissChildMenu();
    }, 0);
  }, true);

  function isPasswordInput(target, kind) {
    return kind === "password" || kind === "new-password" ||
      target.type === "password" || target.dataset.lvWasPassword === "1";
  }

  function showFieldLock(target, browserLocked) {
    suggestions = [];
    activeIndex = 0;
    emailPicker = null;
    popupViewMode = "locked";
    suggestionsError = browserLocked ? accountText.browserLocked : accountText.desktopLocked;
    closeQuickSignIn(false);
    placePopup(target);
    if (popupHost.isConnected) paintPopup();
  }

  let openingFieldUnlock = null;
  function openFieldUnlock() {
    if (openingFieldUnlock || popupViewMode !== "locked") return;
    const request = loginRequest;
    openingFieldUnlock = finish;
    const timeout = setTimeout(() => finish(null), 3000);
    function finish(reply) {
      if (openingFieldUnlock !== finish) return;
      clearTimeout(timeout);
      openingFieldUnlock = null;
      if (request !== loginRequest || popupViewMode !== "locked") return;
      if (reply?.ok) return closePopup();
      suggestionsError = accountText.openManually;
      paintPopup();
    }
    sendRuntimeMessage({ cmd: "open-popup" }, finish);
  }

  // A city, or a place asked for on its own, is usually a search with the site's own list below:
  // the icon stays, the menu only opens when asked. In an address form the other fields offer it.
  function isPlaceSearch(kind, controls) {
    if (kind === "city") return true;
    const places = ["postal-code", "state", "country", "street-address", "address-line2"];
    return places.includes(kind) && !controls.some(control => {
      const other = detect.classifyDetailedField(control);
      return other !== kind && (detect.isIdentityFieldKind(other) || ["email", "username", "password", "new-password"].includes(other));
    });
  }

  function openSuggestionsForField(target, options = {}) {
    if (pageExcluded || !prefs.desktopIntegration) return;
    const { detailedKind, group: detectedGroup, controls } = options.paymentAnchor
      ? { detailedKind: "cc-number", group: "card", controls: [] }
      : getFieldContext(target);
    if (detailedKind === "ignore" || detectedGroup === "ignore") return;
    const registration = !foreign && (detectedGroup === "identity" || detailedKind === "email" || detailedKind === "username") &&
      isRegistrationWithHandle(target, controls);
    const group = registration ? "identity" : detectedGroup;

    // Cross-origin frame policy: strictly payment fields only!
    if (foreign && (!prefs.allowPaymentIframes || !detect.isPaymentFieldKind(detailedKind))) return;

    const quickFillIfSingle = Boolean(options.quickFillIfSingle);
    const forceOpen = Boolean(options.forceOpen);
    const userAsked = Boolean(options.userAsked);
    // Someone typing their own value does not want the list back until they click the icon.
    const typedOver = ["identity", "card"].includes(group) && target.value && manuallyEdited.has(target);
    if (!userAsked && (typedOver || (group === "identity" && isPlaceSearch(detailedKind, controls)))) {
      closePopup();
      return;
    }
    // Refocus (including a site's reveal button) must not undo manual entry.
    if (group === "login" && !target.value) autofilledLoginFields.delete(target);
    if (group === "login" && !userAsked && target.value &&
        (autofilledLoginFields.has(target) || isPasswordInput(target, detailedKind))) {
      closePopup();
      return;
    }
    if (group === "totp" && !userAsked && controls.some(control =>
      control.value && ["totp", "totp-digit"].includes(detect.classifyDetailedField(control)))) {
      closePopup();
      return;
    }

    if (group === "card" && window !== window.top) {
      if (!prefs.allowPaymentIframes) return;
      const token = crypto.randomUUID();
      childMenu = { token, field: target };
      sendRuntimeMessage({ cmd: "payment-menu", token, quickFillIfSingle, forceOpen, userAsked });
      return;
    }
    emailPicker = null;
    const lookup = ++loginRequest;
    paymentAnchor = options.paymentAnchor || null;
    currentField = target;
    expandedHandle = "";
    fieldEdited = manuallyEdited.has(target) || (group === "totp" && Boolean(target.value));
    currentDetailedKind = detailedKind;
    currentGroup = group;
    popupSearchQuery = "";
    popupViewMode = "list";
    popupGeneratedPassword = "";
    popupPreferIdentitiesFirst = false;
    newPasswordMenu = !foreign && isNewPasswordContext(target, detailedKind, controls);

    if (!foreign && group === "totp" && !forceOpen && !hasCodeError(target)) {
      const hasPendingConfirm = Boolean(
        pendingOtpConfirmation &&
          !pendingOtpConfirmation.inFlight &&
          Date.now() - pendingOtpConfirmation.at <= 2 * 60 * 1000 &&
          target instanceof HTMLInputElement &&
          !target.value,
      );
      if (hasPendingConfirm && pendingOtpConfirmation) {
        const confirmItemId = pendingOtpConfirmation.itemId;
        pendingOtpConfirmation = null;
        sendRuntimeMessage({ cmd: "clear-login-flow" });
        revealAndFillLogin(confirmItemId, target, true, { autoAdvanceTotp: true });
        return;
      }
      const recentLinked =
        lastLinkedItemId && Date.now() - lastLinkedAt < 5 * 60 * 1000 ? lastLinkedItemId : null;
      const onSetupPage = hasOtpSetupOnPage();
      // On a 2FA setup page (QR / manual key visible), never auto-fill an older remembered
      // account's TOTP code — only allow a secret just linked on this page.
      if (onSetupPage && recentLinked) {
        revealAndFillLogin(recentLinked, target, true, { automaticCode: true });
        return;
      }
      // Focus and navigation must consult the same tab-bound login. A prior
      // QR setup or an old page-local selection cannot override it.
      if (!onSetupPage && detect.readRemembered(remembered, Date.now())) scheduleLoginFlowCheck();
    }

    if (!userAsked && suggestionDismissedKey === `${location.origin}${location.pathname}`) {
      closePopup();
      return;
    }

    const isLockedResponse = (res) =>
      Boolean(
        res &&
          (res.locked ||
            res.browser_locked ||
            (res.ok === false && /verrouill/i.test(String(res.error || "")))),
      );

    // Never initiate authentication from field focus alone.
    const handleLockedFieldResponse = response => {
      if (!userAsked && (newPasswordMenu || !["login", "totp"].includes(group) ||
          target.getRootNode().activeElement !== target)) return closePopup();
      showFieldLock(target, response.browser_locked);
      if (userAsked) openFieldUnlock();
    };

    // Retry a waking worker once. A missing reply is not an empty vault.
    const askExtension = (message, onAnswer) => {
      const generation = suggestionGeneration;
      const request = loginRequest;
      const stale = () => generation !== suggestionGeneration || request !== loginRequest;
      sendRuntimeMessage(message, (first) => {
        if (stale()) return;
        if (first) {
          onAnswer(first);
          return;
        }
        setTimeout(() => {
          if (stale()) return;
          sendRuntimeMessage(message, (second) => {
            if (stale()) return;
            if (isRuntimeAlive()) onAnswer(second || { ok: false, offline: true });
          });
        }, 400);
      });
    };

    if (newPasswordMenu) {
      // Checking again keeps the open menu in place instead of making it flash.
      if (!options.recheck || !popupHost.isConnected) {
        suggestions = [];
        closePopup();
      }
      // Only request profile metadata. Do not fetch a secret, or fall back to existing logins.
      if (hostStatus.browser_autofill_only) return closePopup();
      const request = loginRequest;
      const generation = suggestionGeneration;
      const url = location.href;
      const active = () => request === loginRequest && generation === suggestionGeneration &&
        currentField === target && newPasswordMenu && target.isConnected && isFieldVisible(target) &&
        location.href === url && !pageExcluded && prefs.desktopIntegration;
      const loadPasswords = (attempt) => {
        if (!active()) return;
        askExtension({ cmd: "autofill_profiles", usualPassword: true }, response => {
          if (!active()) return;
          if (isLockedResponse(response)) return handleLockedFieldResponse(response);
          if (hostStatus.browser_autofill_only) return closePopup();
          const failed = !Array.isArray(response.identities) || response.ok === false || response.offline;
          const profiles = failed ? [] : response.identities.filter(profile => profile?.kind === "identity");
          const usual = profiles
            .filter(profile => profile.has_usual_password === true)
            .sort(detect.compareFavoritesFirstAlphabetically)
            .map(profile => ({
              _type: "usual-password", id: profile.id, vault_id: profile.vault_id,
              account_id: response.usual_account_id,
              title: "Utiliser le mot de passe habituel",
              subtitle: [profile.title, profile.subtitle].filter(Boolean).join(" · ") || "Identité",
            }));
          const opening = !failed && response.accounts_opening && attempt < 10;
          const unavailable = failed || response.profiles_unavailable || response.accounts_opening ||
            profiles.some(profile => typeof profile.has_usual_password !== "boolean");
          const selected = suggestions[activeIndex];
          // An account can become available after an initially empty metadata response.
          const waiting = !profiles.length && attempt < 3;
          const reason = opening ? accountText.opening : unavailable ? usualPasswordText.unavailable
            : waiting && !response.has_locked_accounts ? accountText.loading : usualPasswordText.setup;
          const shown = JSON.stringify([suggestions, suggestionsError]);
          suggestions = [
            { _type: "generate", title: "Générer un mot de passe fort", subtitle: "20 caractères" },
            ...usual,
          ];
          if (!usual.length && (unavailable || waiting || (!profiles.length && response.has_locked_accounts))) {
            suggestions.push({ _type: "check-usual", title: usualPasswordText.check, subtitle: reason });
          } else if (!usual.length && !profiles.length) {
            suggestions.push({ _type: "define-usual", title: usualPasswordText.define, subtitle: reason });
          } else if (!usual.length) {
            // Nothing to fill yet: each identity leads to the place where the password is entered.
            suggestions.push(...profiles.sort(detect.compareFavoritesFirstAlphabetically).map(profile => ({
              _type: "define-usual", id: profile.id, vault_id: profile.vault_id,
              title: usualPasswordText.define, subtitle: profile.title || profile.subtitle || "Identité",
            })));
          }
          activeIndex = Math.max(0, suggestions.findIndex(entry => entry._type === selected?._type &&
            entry.id === selected.id && entry.vault_id === selected.vault_id));
          suggestionsError = opening && usual.length ? accountText.opening : "";
          if (popupViewMode === "list" &&
              (!popupHost.isConnected || shown !== JSON.stringify([suggestions, suggestionsError]))) {
            placePopup(target);
            paintPopup();
          }
          if (opening || (!usual.length && attempt < 3)) {
            setTimeout(() => loadPasswords(attempt + 1), opening ? 500 : 600 * (attempt + 1));
          }
        });
      };
      loadPasswords(0);
      return;
    }

    if (group === "card") {
      const request = ++cardRequest;
      const generation = suggestionGeneration;
      const active = () => request === cardRequest && generation === suggestionGeneration &&
        currentField === target && currentGroup === "card" && target.isConnected;
      const show = (message) => {
        suggestionsError = message;
        activeIndex = 0;
        placePopup(target);
        paintPopup();
        notifyPaymentMenu(true);
      };
      fieldTypedQuery = "";
      suggestions = [];
      show(cardText.loading);
      const loadCards = (attempt) => {
        if (!active()) return;
        sendRuntimeMessage({ cmd: "autofill_profiles" }, response => {
          if (!active()) return;
          if (isLockedResponse(response)) return handleLockedFieldResponse(response);
          const failed = !Array.isArray(response?.cards) || response.ok === false || response.offline;
          const opening = !response?.cards?.length && response?.accounts_opening;
          if ((opening && attempt < 10) || (failed && !attempt && !response?.hostMissing &&
              (!response || (response.offline && !["denied", "missing"].includes(response.connection_error))))) {
            window.setTimeout(() => loadCards(attempt + 1), opening ? 500 : 250);
            return;
          }
          if (failed || opening) return show(cardText.unavailable);
          suggestions = response.cards.map(card => ({ ...card, _type: "card" }));
          if (quickFillIfSingle && suggestions.length === 1) return chooseSuggestion(suggestions[0]);
          if (suggestions.length) return show("");
          if (response.profiles_unavailable) return show(cardText.unavailable);
          if (hostStatus.browser_autofill_only) return show(cardText.restricted);
          if (response.has_locked_accounts) return show(cardText.locked);
          if (!forceOpen) return closePopup();
          show(cardText.empty);
        });
      };
      loadCards(0);
      return;
    }

    const signup = group === "identity" || detailedKind === "email" || detailedKind === "username"
      ? signupTargets(target, controls) : null;
    const identitySuggestion = profile => ({
      ...profile, _type: "identity", signup: profile.signupAccountId ? signup : null,
    });
    if (group === "identity") {
      // Do not let Enter select a previous field's login while the profiles load.
      closePopup();
      suggestions = [];
      const request = ++identityRequest;
      const active = () => !emailPicker && request === identityRequest && currentField === target &&
        target.isConnected && currentGroup === group;
      const loadIdentities = (attempt) => {
        if (!active()) return;
        askExtension({ cmd: "autofill_profiles", signup: !!signup }, response => {
          if (!active()) return;
          if (isLockedResponse(response)) return handleLockedFieldResponse(response);
          const failed = !Array.isArray(response.identities) || response.ok === false || response.offline;
          const ids = failed ? [] : response.identities;
          const opening = !ids.length && !failed && response.accounts_opening && attempt < 10;
          suggestions = ids.map(identitySuggestion);
          suggestionsError = opening ? accountText.opening
            : !ids.length && (failed || response.profiles_unavailable || response.accounts_opening)
              ? accountText.unavailable : "";
          activeIndex = 0;
          if (opening) window.setTimeout(() => loadIdentities(attempt + 1), 500);
          if (!signup && !registration && !attempt && quickFillIfSingle && suggestions.length === 1) {
            return chooseSuggestion(suggestions[0]);
          }
          if (!suggestions.length && !suggestionsError && !forceOpen) return closePopup();
          placePopup(target);
          paintPopup();
        });
      };
      loadIdentities(0);
      return;
    }

    // Login / TOTP group (same-origin only)
    fieldTypedQuery =
      (detailedKind === "username" || detailedKind === "email") && target instanceof HTMLInputElement
        ? target.value.trim()
        : "";
    if ((detailedKind === "username" || detailedKind === "email") && target instanceof HTMLInputElement) {
      quickTypedQuery = fieldTypedQuery;
    }
    const hasIdentitySiblings =
      (detailedKind === "email" || detailedKind === "username") &&
      controls.some((c) => detect.isIdentityFieldKind(detect.classifyDetailedField(c)));
    const inSignupForm = !!signup || detect.isSignup((target.form || document.body)?.innerText || "");

    const lookupUrl = location.href;
    const active = () => !emailPicker && lookup === loginRequest && currentField === target && target.isConnected &&
      currentGroup === group && location.href === lookupUrl && !pageExcluded && prefs.desktopIntegration;
    pendingLoginLookup = lookup;
    const loading = window.setTimeout(() => {
      if (!active() || popupHost.isConnected || (!userAsked && target.getRootNode().activeElement !== target)) return;
      suggestions = [];
      suggestionsError = accountText.loading;
      placePopup(target);
      paintPopup();
    }, 140);
    const emailOnly = loginNeedsEmail(resolveLoginContext(target).login.username?.element);
    askExtension({ cmd: "matches", url: lookupUrl, includeLoginEmail: emailOnly }, (response) => {
      window.clearTimeout(loading);
      if (!active()) return;
      pendingLoginLookup = null;
      if (isLockedResponse(response)) {
        handleLockedFieldResponse(response);
        return;
      }
      const list = response && Array.isArray(response.matches) ? response.matches : [];
      const lockedAccounts = Array.isArray(response?.locked_accounts) ? response.locked_accounts : [];
      // The other accounts of this device are still opening after an unlock: ask again shortly
      // instead of saying they are locked.
      const openingRetries = Number(options.openingRetries || 0);
      if (list.length === 0 && response?.accounts_opening === true && openingRetries < 20) {
        suggestions = [];
        suggestionsError = accountText.opening;
        placePopup(target);
        paintPopup();
        window.setTimeout(() => {
          if (!active()) return;
          openSuggestionsForField(target, { ...options, forceOpen: true, openingRetries: openingRetries + 1 });
        }, 500);
        return;
      }
      suggestionsError = !Array.isArray(response?.matches)
        ? response?.offline && response.connection_error === "unreachable"
          ? accountText.unavailable
          : String(response?.error || "").trim() || accountText.unavailable
        : list.length === 0 && lockedAccounts.length > 0
          ? `${lockedAccounts.length > 1 ? "Les comptes" : "Le compte"} ${lockedAccounts.map((name) => `« ${name} »`).join(", ")} ${lockedAccounts.length > 1 ? "sont verrouillés : déverrouillez-les dans LocalVault pour voir leurs identifiants." : "est verrouillé : déverrouillez-le dans LocalVault pour voir ses identifiants."}`
          : "";
      // LocalVault was unlocked after the page loaded: the quick sign-in bar shows up now.
      if (list.length > 0 && !quickHost.isConnected) scheduleQuickSignInCheck(response, emailOnly);
      const loginSuggestions = loginsForField(list, emailOnly)
        .filter((item) => group !== "totp" || item.has_totp)
        .map((item) => ({ ...item, _type: "login", codeAccount: group === "totp" && item.id === response.codeAccountId }));

      const finalizeLoginPopup = (combinedSuggestions, mayQuickFill = true, preserveSelection = false) => {
        if (!active()) return;
        const selected = preserveSelection && getFilteredPopupSuggestions()[activeIndex];
        suggestions = combinedSuggestions;
        let visible = getFilteredPopupSuggestions();
        if (!visible.length && fieldTypedQuery && !popupSearchQuery) {
          if (!userAsked && !suggestionsError) return closePopup();
          // The icon was clicked over a value that matches nothing: show everything, fill nothing yet.
          fieldTypedQuery = "";
          visible = getFilteredPopupSuggestions();
          mayQuickFill = false;
        }
        activeIndex = selected ? Math.max(0, visible.indexOf(selected)) : initialSuggestionIndex(visible);
        if (mayQuickFill && quickFillIfSingle && visible.length === 1 && !displayedHandle()) {
          chooseSuggestion(visible[0]);
          return;
        }
        if (!visible.length && !forceOpen && !suggestionsError) {
          closePopup();
          return;
        }
        placePopup(target);
        if (popupHost.isConnected) paintPopup();
      };

      // A site with no saved login is one to sign up to: the identities are offered there too,
      // even next to a lone e-mail field.
      const signupIdentities =
        !hasIdentitySiblings &&
        loginSuggestions.length === 0 &&
        (detailedKind === "email" || detailedKind === "username");
      if (!suggestionsError && (signup || hasIdentitySiblings || signupIdentities)) {
        // An empty preview would close the request and discard a matching identity.
        const showLoginsFirst = loginSuggestions.length > 0 && !quickFillIfSingle && !inSignupForm &&
          !fieldTypedQuery && !popupSearchQuery;
        if (showLoginsFirst) finalizeLoginPopup(loginSuggestions, false);
        askExtension({ cmd: "autofill_profiles", signup: !!signup }, (profileResponse) => {
          if (!active()) return;
          if (isLockedResponse(profileResponse)) return handleLockedFieldResponse(profileResponse);
          if (!loginSuggestions.length && (profileResponse.offline || profileResponse.ok === false)) {
            suggestionsError = accountText.unavailable;
          }
          const ids =
            profileResponse && Array.isArray(profileResponse.identities)
              ? profileResponse.identities
              : [];
          const identitySuggestions = ids
            .map(identitySuggestion)
            .sort(detect.compareFavoritesFirstAlphabetically);
          if (showLoginsFirst && !identitySuggestions.length) return;
          popupPreferIdentitiesFirst = Boolean(
            identitySuggestions.length && (inSignupForm || loginSuggestions.length === 0),
          );
          finalizeLoginPopup(
            popupPreferIdentitiesFirst
              ? [...identitySuggestions, ...loginSuggestions]
              : [...loginSuggestions, ...identitySuggestions],
            // An identity offered to sign up is always shown before it fills anything.
            !signup && !signupIdentities,
            showLoginsFirst,
          );
        });
        return;
      }

      finalizeLoginPopup(loginSuggestions);
    });
  }

  function dismissSuggestionPopup() {
    suggestionDismissedKey = `${location.origin}${location.pathname}`;
    closePopup();
  }

  function buildPopupDismissButton(color) {
    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.textContent = "×";
    closeBtn.title = accountText.dismiss;
    closeBtn.setAttribute("aria-label", accountText.close);
    closeBtn.style.cssText = [
      "border:0",
      "background:transparent",
      `color:${color}`,
      "font-size:16px",
      "line-height:1",
      "width:20px",
      "height:20px",
      "margin:0",
      "padding:0",
      "border-radius:999px",
      "cursor:pointer",
      "display:flex",
      "align-items:center",
      "justify-content:center",
      "flex:0 0 auto",
    ].join(";");
    closeBtn.addEventListener("mousedown", (event) => {
      event.preventDefault();
      event.stopPropagation();
      dismissSuggestionPopup();
    });
    return closeBtn;
  }

  function closePopup() {
    emailPicker = null;
    loginRequest++;
    identityRequest++;
    cardRequest++;
    notifyPaymentMenu(false);
    paymentAnchor = null;
    paymentSource = null;
    accountObserver.disconnect();
    popupSearchQuery = "";
    fieldTypedQuery = "";
    popupViewMode = "list";
    popupGeneratedPassword = "";
    popupPreferIdentitiesFirst = false;
    popupShadow.replaceChildren();
    popupHost.remove();
    releaseDialogLayer();
    quickHost.style.removeProperty("visibility");
    quickHost.inert = false;
    updateBadgeCaretStates();
  }

  function accountPanel(field) {
    return composedClosest(field, 'dialog, [role="dialog"], [aria-modal="true"], #lightbox, main, [role="main"]')
      || field.closest("form")?.parentElement || document.body;
  }

  // Some providers replace just the label, leaving the same code field focused.
  let popupAccountEmail = "";
  let popupHandle = "";
  function displayedHandle() {
    if (currentDetailedKind !== "password" || !currentField?.isConnected || newPasswordMenu) return "";
    const accounts = suggestions.filter(entry => entry._type === "login");
    if (accounts.length < 2) return "";
    const texts = new Set();
    const panel = currentField.form || accountPanel(currentField);
    const top = currentField.getBoundingClientRect().top;
    for (const node of panel.querySelectorAll('input[readonly],p,div,span,strong,b,label,h1,h2,h3')) {
      if (node.closest('button,a,nav,footer,[role=button]') || node.closest('form') !== currentField.closest('form')) continue;
      const bottom = node.getBoundingClientRect().bottom;
      if (bottom > top + 8 || bottom < top - 320 || !isElementVisible(node)) continue;
      if (node.matches('input[readonly]:is([type=text],[type=email],[autocomplete=username],:not([type]))')) {
        texts.add(node.value.trim().toLowerCase());
      } else if (!node.children.length || node.querySelector(':scope > :is(button,a)')) {
        for (const child of node.childNodes) {
          if (child.nodeType === Node.TEXT_NODE) texts.add(child.textContent.trim().toLowerCase());
        }
      }
    }
    const exact = accounts.filter(entry => entry.username && !entry.username.includes("@") && texts.has(entry.username.trim().toLowerCase()));
    return exact.length === 1 ? exact[0].username : "";
  }
  const accountObserver = new MutationObserver(() => {
    if (!currentField?.isConnected || !popupHost.isConnected) {
      accountObserver.disconnect();
      return;
    }
    if (popupAccountEmail !== detectDisplayedAccountEmail(currentField) || popupHandle !== displayedHandle()) {
      expandedHandle = "";
      activeIndex = initialSuggestionIndex(getFilteredPopupSuggestions());
      paintPopup();
    }
  });

  const accountChanges = {
    subtree: true, childList: true, characterData: true,
    attributeFilter: ["hidden", "aria-hidden", "aria-label", "data-email", "data-identifier", "value"],
  };

  // "" means no account is shown. null means conflicting identities: never guess.
  function detectDisplayedAccountEmail(field, editableUsername = null) {
    if (!(field instanceof HTMLElement)) return "";
    const form = credentialForm(field);
    const scope = accountPanel(field);
    const emails = new Set();
    const extract = (value) => {
      const text = String(value || "").replace(/[\u200b-\u200f\u202a-\u202e\u2066-\u2069]/g, "").trim();
      if (text.length > 254) return;
      const matches = text.match(/[^\s@<>()[\],;:"']+@[^\s@<>()[\],;:"']+\.[a-z]{2,}\b/gi);
      for (const match of matches || []) emails.add(match.toLowerCase());
    };
    const result = () => emails.size > 1 ? null : emails.values().next().value || "";
    const belongsToStep = (node) => {
      const owner = node.closest("form");
      return node !== field && (!owner || owner === form) && isElementVisible(node);
    };
    // The account header often sits above the form. Hidden inputs can still
    // contain the previous account after switching on the same page.
    for (const node of scope.querySelectorAll(
      '#displayName, #userDisplayName, #profileIdentifier, #identifierDisplay, [data-identifier], [data-email], [data-testid="username"]',
    )) {
      if (!belongsToStep(node)) continue;
      extract(node.innerText);
      extract(node.dataset.identifier);
      extract(node.dataset.email);
    }
    // Google's selected account is a change-account link in the other
    // column, outside the password form. Its accessible label can be the
    // only place where the complete address is available.
    for (const link of scope.querySelectorAll(
      'a[aria-label*="@"], [role="link"][aria-label*="@"], [role="button"][aria-label*="@"], button[aria-label*="@"]',
    )) {
      if (!belongsToStep(link) || link.closest('footer, nav, aside, [role="navigation"], [role="contentinfo"]') ||
          link.matches('a[href^="mailto:" i]')) continue;
      const label = link.getAttribute("aria-label");
      if (link.innerText.includes("@") || /account|compte|identifier|identifiant/i.test(label)) {
        extract(link.innerText);
        extract(label);
      }
    }
    for (const node of (form || scope).querySelectorAll(
      'input[name="loginfmt"], input[name="login"], input[name="username"], input[name="email"], input[type="email"], input[autocomplete~="username" i]',
    )) {
      if (node !== editableUsername && belongsToStep(node)) extract(node.value);
    }
    if (emails.size) return result();

    // Plain account label immediately preceding the challenge, without a
    // provider-specific selector. Ignore help links, footers and other forms.
    for (let child = field, depth = 0; child && child !== scope && depth < 6; depth++, child = child.parentElement) {
      for (let prev = child.previousElementSibling, i = 0; prev && i < 5; i++, prev = prev.previousElementSibling) {
        if (!belongsToStep(prev) || prev.matches("footer, nav, a, aside, form") || prev.querySelector("form, footer, nav")) continue;
        const text = (prev.innerText || "").trim();
        if (/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(text)) extract(text);
      }
      if (emails.size) return result();
    }
    for (const node of form?.querySelectorAll(
      'input[name="loginfmt"], input[autocomplete="username"], input[name="username"], input[name="email"]',
    ) || []) {
      if (node !== field && !isElementVisible(node)) extract(node.value);
    }
    return result();
  }

  function loginNeedsEmail(element) {
    if (!(element instanceof HTMLInputElement)) return false;
    const field = describeElement(element);
    return detect.classifyDetailedField(field) === "email" &&
      (element.type === "email" || element.autocomplete.split(/\s+/).includes("email") || detect.asksForEmail(field));
  }

  // Keep the original handle in the vault and in non-email fields. A host
  // without the email slot can still supply an email as the primary login.
  function loginForField(item, emailOnly) {
    if (!emailOnly) return item;
    const address = (item.login_email || item.username || "").trim();
    if (!/^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/u.test(address)) return null;
    return { ...item, username: address };
  }

  function loginsForField(items, emailOnly) {
    return emailOnly ? items.map(item => loginForField(item, true)).filter(Boolean) : items;
  }

  function accountMatches(email, username) {
    return email === "" || (email !== null && email === String(username || "").trim().toLowerCase());
  }

  function findActivePasswordModal(field) {
    const enclosing = findModalContainer(field);
    if (enclosing) return enclosing;
    const dialogs = [...document.querySelectorAll('dialog, [role="dialog"], [aria-modal="true"]')].filter(
      isElementVisible,
    );
    for (let i = dialogs.length - 1; i >= 0; i -= 1) {
      const dlg = dialogs[i];
      const hasVisiblePw = [...dlg.querySelectorAll('input[type="password"]')].some(isFieldVisible);
      if (hasVisiblePw) return dlg;
    }
    // Check visible password inputs inside fixed/overlay modals lacking role="dialog"
    const visiblePws = [...document.querySelectorAll('input[type="password"]')].filter(isFieldVisible);
    for (let i = visiblePws.length - 1; i >= 0; i -= 1) {
      const overlay = findModalContainer(visiblePws[i]);
      if (overlay) return overlay;
    }
    return null;
  }

  function collectDisplayedIdentityTexts(field) {
    const activeModal = findActivePasswordModal(field);
    const refPw =
      field instanceof HTMLInputElement && field.type === "password" && isFieldVisible(field)
        ? field
        : [...(activeModal || document).querySelectorAll('input[type="password"]')].find(
            isFieldVisible,
          ) || null;
    const scope =
      activeModal ||
      (refPw && (refPw.closest("form") || refPw.parentElement?.parentElement)) ||
      (field instanceof HTMLElement && field.closest("form")) ||
      document;

    const results = [];
    const seen = new Set();
    const pushText = (raw) => {
      const clean = String(raw || "")
        .replace(/\s+/g, " ")
        .trim();
      if (!clean || clean.length < 3 || clean.length > 80) return;
      const key = clean.toLowerCase();
      if (seen.has(key)) return;
      seen.add(key);
      results.push(clean);
    };

    const email = detectDisplayedAccountEmail(refPw || field);
    if (email) pushText(email);

    const pwRect = refPw ? refPw.getBoundingClientRect() : null;

    // 1. Visible headings inside the modal/form
    const headings = [...scope.querySelectorAll('h1, h2, h3, h4, [role="heading"]')].filter(
      isElementVisible,
    );
    for (const h of headings) {
      pushText(h.textContent);
    }

    // 2. Visible short prominent text directly above the password field (e.g. Facebook/Google profile name in React <span>/<div>)
    if (pwRect && scope !== document) {
      const aboveCandidates = [];
      const nodes = scope.querySelectorAll("span, div, p, strong, b, label");
      for (const node of nodes) {
        if (!(node instanceof HTMLElement) || !isElementVisible(node)) continue;
        if (node.closest('button, a, input, select, textarea, [role="button"]')) continue;
        if (node.querySelector("input, textarea, select, button")) continue;
        // Prefer leaf/near-leaf text nodes so large wrapper divs are ignored
        if (node.children.length > 2) continue;
        const txt = String(node.textContent || "")
          .replace(/\s+/g, " ")
          .trim();
        if (txt.length < 3 || txt.length > 60) continue;
        const wordCount = txt.split(/\s+/).length;
        if (wordCount > 5) continue;
        const rect = node.getBoundingClientRect();
        if (rect.width < 10 || rect.height < 10) continue;
        if (rect.bottom > pwRect.top + 12) continue;
        const dist = Math.max(0, pwRect.top - rect.bottom);
        if (dist > 320) continue;
        aboveCandidates.push({ txt, dist });
      }
      aboveCandidates.sort((a, b) => a.dist - b.dist);
      for (const item of aboveCandidates) {
        pushText(item.txt);
      }
    }

    // 3. Avatar image alt / aria-label inside the modal/form
    if (scope !== document) {
      for (const img of scope.querySelectorAll("img[alt], [aria-label]")) {
        if (!(img instanceof HTMLElement) || !isElementVisible(img)) continue;
        if (img.closest('button, [role="button"], input')) continue;
        pushText(img.getAttribute("alt"));
        pushText(img.getAttribute("aria-label"));
      }
    }

    return results;
  }

  function detectDisplayedPreferredUsername(field, matches) {
    const email = detectDisplayedAccountEmail(field);
    if (email) return email;
    if (!Array.isArray(matches) || matches.length < 2) return "";
    const candidates = collectDisplayedIdentityTexts(field);
    const matched = detect.matchDisplayedIdentityToEntry(matches, candidates);
    return matched?.username ? String(matched.username) : "";
  }

  function canOfferEmails(field) {
    return !foreign && !pageExcluded && prefs.desktopIntegration && !hostStatus.browser_autofill_only &&
      !newPasswordMenu && field instanceof HTMLInputElement && field.isConnected &&
      !field.disabled && !field.readOnly && ["email", "text"].includes(field.type) &&
      (field.type === "email" || detect.classifyDetailedField(describeElement(field)) === "email");
  }

  function showEmailPicker() {
    if (!canOfferEmails(currentField)) return;
    const picker = {field: currentField, url: location.href, addresses: [], note: accountText.loading,
      previousQuery: popupSearchQuery, previousIndex: activeIndex};
    emailPicker = picker;
    activeIndex = 0;
    popupSearchQuery = "";
    paintPopup();
    popupShadow.querySelector("[data-lv-popup-search]")?.focus({preventScroll: true});
    sendRuntimeMessage({cmd: "email-choices"}, reply => {
      if (picker !== emailPicker) return;
      if (!emailPickerActive(picker) || reply?.locked) return closePopup();
      picker.note = reply?.ok ? "" : accountText.unavailable;
      picker.addresses = reply?.addresses || [];
      paintPopup();
    });
  }

  function emailPickerActive(picker) {
    return picker === emailPicker && popupHost.isConnected && picker.url === location.href &&
      currentField === picker.field && canOfferEmails(picker.field) && picker.field.getClientRects().length > 0;
  }

  function chooseEmail(address) {
    const picker = emailPicker;
    if (!picker || picker.busy || !emailPickerActive(picker) || !picker.addresses.includes(address)) return;
    const previousValue = picker.field.value;
    picker.busy = true;
    // The vault may have locked or the address may have been removed since the menu opened.
    sendRuntimeMessage({cmd: "email-choices"}, reply => {
      if (picker !== emailPicker) return;
      if (!emailPickerActive(picker) || picker.field.value !== previousValue || reply?.locked) return closePopup();
      if (!reply?.ok || !reply.addresses?.includes(address)) {
        picker.busy = false;
        picker.addresses = reply?.addresses || [];
        picker.note = reply?.ok ? "" : accountText.unavailable;
        paintPopup();
        return;
      }
      closePopup();
      filledAt = Date.now();
      setControlValue(picker.field, address, "email");
      highlightFilledControl(picker.field);
    });
  }

  function initialSuggestionIndex(items) {
    return currentGroup === "totp" && items.length > 1 && !items[0].codeAccount ? -1 : 0;
  }

  function getFilteredPopupSuggestions() {
    if (emailPicker) {
      const term = popupSearchQuery.trim().toLowerCase();
      return emailPicker.addresses.filter(address => address.toLowerCase().includes(term))
        .map(address => ({_type: "email", title: address}));
    }
    const activeQuery = popupSearchQuery.trim()
      ? popupSearchQuery
      : currentDetailedKind === "username" || currentDetailedKind === "email"
        ? fieldTypedQuery
        : "";
    if (newPasswordMenu) return suggestions;
    if (currentGroup !== "login" && currentGroup !== "totp") {
      return suggestions.slice().sort(detect.compareFavoritesFirstAlphabetically);
    }
    const accountStep = currentDetailedKind === "password" || currentGroup === "totp";
    const email = accountStep ? detectDisplayedAccountEmail(currentField) : "";
    const handle = !email && !activeQuery ? displayedHandle() : "";
    if (handle && expandedHandle !== handle) {
      return suggestions.filter(entry => entry._type === "login" && entry.username === handle);
    }
    const loginEntries = suggestions.filter(
      (item) => item._type === "login" && accountMatches(email, item.username),
    );
    const extraEntries = suggestions.filter((item) => item._type !== "login");
    const preferredUsername =
      !activeQuery && accountStep && email === ""
        ? detectDisplayedPreferredUsername(currentField, loginEntries)
        : "";
    let rankedLogins = detect.rankLoginMatchesForQuery(
      loginEntries,
      activeQuery,
      preferredUsername,
      location.href,
      currentGroup === "login" ? (accountStep ? detectLoginPageContext()?.usernameField : currentField)?.placeholder : "",
    );
    if (currentGroup === "totp") {
      rankedLogins.sort((a, b) => Number(b.codeAccount) - Number(a.codeAccount));
    }
    if (currentDetailedKind === "password") {
      const withPassword = rankedLogins.filter((item) => item.has_password !== false);
      const withoutPassword = rankedLogins.filter((item) => item.has_password === false);
      if (withPassword.length && withoutPassword.length) {
        rankedLogins = [...withPassword, ...withoutPassword];
      }
    }
    if (!extraEntries.length) return rankedLogins;
    const needle = activeQuery.trim().toLowerCase();
    const filteredExtras = extraEntries
      .filter((item) => {
        if (!needle) return true;
        const hay = `${item.title || ""} ${item.subtitle || ""}`.toLowerCase();
        return hay.includes(needle);
      })
      .sort(detect.compareFavoritesFirstAlphabetically);
    return popupPreferIdentitiesFirst
      ? [...filteredExtras, ...rankedLogins]
      : [...rankedLogins, ...filteredExtras];
  }

  // A payment widget can put its logo and label outside the actual input.
  // Stop before a row containing another field or the whole payment form.
  function cardFieldRect(field, input) {
    let rect = input;
    let parent = field.parentElement;
    for (let depth = 0; parent && depth < 4 && parent !== document.body; depth++, parent = parent.parentElement) {
      if (parent.matches("form,fieldset,[role=form]")) break;
      const box = parent.getBoundingClientRect();
      // Hosted fields often share a single clipped, bordered row. Use its
      // outside edges, including when the active frame is the narrow CVV.
      const fields = [...parent.querySelectorAll("input:not([type=hidden]),select,textarea,iframe")]
        .filter(el => el.getClientRects().length);
      const row = fields.length > 1 && fields.length <= 4 && fields.every(el => {
        const part = el.getBoundingClientRect();
        return part.top < input.bottom && part.bottom > input.top &&
          (field instanceof HTMLIFrameElement
            ? el instanceof HTMLIFrameElement && el.src && URL.canParse(el.src) && URL.canParse(field.src) &&
              new URL(el.src).origin === new URL(field.src).origin
            : el instanceof HTMLInputElement && detect.isPaymentFieldKind(detect.classifyDetailedField(describeElement(el))));
      });
      if ((fields.length !== 1 && !row) || box.height > Math.max(86, input.height + 36) ||
          box.width > (row ? 680 : input.width + 150) || box.width < input.width ||
          box.left > input.left || box.right < input.right || box.top > input.top || box.bottom < input.bottom) break;
      const style = getComputedStyle(parent);
      if (row || parseFloat(style.borderLeftWidth) || style.boxShadow !== "none" || parseFloat(style.outlineWidth)) rect = box;
    }
    return rect;
  }

  function placePopup(field) {
    const input = field.getBoundingClientRect();
    const rect = currentGroup === "card" && input.width && input.height ? cardFieldRect(field, input) : input;
    // A page that draws its form again (sign-out, account switch) leaves the old field detached
    // or hidden: its box is then empty and the menu would sit in the page's top-left corner.
    if (!field.isConnected || (rect.width === 0 && rect.height === 0) ||
        composedClosest(field, '[aria-hidden="true"], [hidden], [inert]')) {
      closePopup();
      return;
    }
    if (quickExpanded && quickHost.isConnected) return;
    const viewport = window.visualViewport;
    const x = viewport?.offsetLeft || 0;
    const y = viewport?.offsetTop || 0;
    const right = x + (viewport?.width || window.innerWidth);
    const bottom = y + (viewport?.height || window.innerHeight);
    const width = Math.min(Math.max(1, right - x - 16), Math.max(380, Math.min(currentGroup === "card" ? 540 : 440, rect.width)));
    const left = Math.max(x + 8, Math.min(rect.left, right - width - 8));
    const below = bottom - rect.bottom - 14;
    const above = rect.top - y - 14;
    if (Math.max(above, below) <= 0 || rect.bottom < y || rect.top > bottom) return closePopup();
    popupHost.style.left = left + "px";
    popupHost.style.width = width + "px";
    // A delayed quick lookup can attach its host after the field has already opened.
    quickHost.style.setProperty("visibility", "hidden", "important");
    quickHost.inert = true;
    const layer = fieldLayer(composedClosest(field, layerSelector));
    if (popupHost.parentNode !== layer) {
      layer.append(popupHost);
      releaseDialogLayer();
      if (layer === dialogLayer || badgesHost.parentNode === dialogLayer) scheduleScan();
    }
    // Measure the actual header, filter, capped list and footer at their final width.
    popupHost.style.removeProperty("--lv-popup-height");
    const height = popupHost.getBoundingClientRect().height;
    const openAbove = height > below && above > below;
    popupHost.style.setProperty("--lv-popup-height", (openAbove ? above : below) + "px");
    popupHost.style.top = openAbove ? "auto" : (rect.bottom + 6) + "px";
    popupHost.style.bottom = openAbove ? (window.innerHeight - rect.top + 6) + "px" : "auto";
    updateBadgeCaretStates();
  }

  function paintPopup() {
    // A delayed field lookup must not open a second list behind the banner.
    if (quickExpanded && quickHost.isConnected) return;
    const dark = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
    const bg = dark ? "#1c1c1e" : "#ffffff";
    const fg = dark ? "#f5f5f7" : "#1d1d1f";
    const sub = dark ? "#a1a1a6" : "#6e6e73";
    const border = dark ? "rgba(255,255,255,0.14)" : "rgba(0,0,0,0.12)";
    const subtleBg = dark ? "rgba(255,255,255,0.06)" : "rgba(0,0,0,0.035)";

    const popup = document.createElement("div");
    popup.dataset.popup = "1";
    popup.style.cssText = [
      "max-height:var(--lv-popup-height,none)",
      "box-sizing:border-box",
      `background:${bg}`,
      `color:${fg}`,
      `border:1px solid ${border}`,
      "border-radius:13px",
      "font:13px/1.35 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif",
      "box-shadow:0 18px 42px rgba(0,0,0,0.26)",
      "display:flex",
      "flex-direction:column",
      "overflow-x:hidden",
      "overflow-y:auto",
      "overscroll-behavior:contain",
    ].join(";");

    const header = document.createElement("div");
    header.style.cssText = `display:flex;align-items:center;justify-content:space-between;font-size:11.5px;font-weight:600;color:${sub};padding:8px 11px 6px;letter-spacing:0.01em;border-bottom:1px solid ${border};flex:0 0 auto;`;
    const labelMap = {
      card: "LocalVault · Cartes bancaires",
      identity: "LocalVault · Identités",
      totp: "LocalVault · Code 2FA",
      login: "LocalVault · Comptes",
    };

    if (popupViewMode === "tools") {
      const backBtn = document.createElement("button");
      backBtn.type = "button";
      backBtn.textContent = "← Retour";
      backBtn.style.cssText = `border:0;background:transparent;color:${ACCENT};font:600 12px/1 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;cursor:pointer;padding:2px 0;`;
      backBtn.addEventListener("mousedown", (event) => {
        event.preventDefault();
        popupViewMode = "list";
        paintPopup();
      });
      const titleSpan = document.createElement("span");
      titleSpan.textContent = "Outils LocalVault";
      const toolsLeft = document.createElement("span");
      toolsLeft.style.cssText = "display:inline-flex;align-items:center;gap:8px;min-width:0;";
      toolsLeft.append(backBtn, titleSpan);
      header.append(toolsLeft, buildPopupDismissButton(sub));
      popup.append(header);

      const toolsBody = document.createElement("div");
      toolsBody.style.cssText = "padding:10px;display:flex;flex-direction:column;gap:8px;";

      if (!popupGeneratedPassword) {
        popupGeneratedPassword = detect.generateSmartPassword({
          mode: "random",
          length: 20,
          digits: true,
          symbols: true,
        });
      }

      if (!hostStatus.browser_autofill_only) {
        const genCard = document.createElement("div");
        genCard.style.cssText = `border:1px solid ${border};border-radius:10px;padding:9px 10px;background:${subtleBg};display:flex;flex-direction:column;gap:7px;`;
        const genHead = document.createElement("div");
        genHead.style.cssText = "display:flex;align-items:center;justify-content:space-between;";
        const genTitle = document.createElement("span");
        genTitle.textContent = "Générateur de mot de passe";
        genTitle.style.cssText = `font-size:12px;font-weight:600;color:${fg};`;
        const regenBtn = document.createElement("button");
        regenBtn.type = "button";
        regenBtn.textContent = "↻ Nouveau";
        regenBtn.style.cssText = `border:0;background:transparent;color:${ACCENT};font:600 11.5px/1 -apple-system,sans-serif;cursor:pointer;padding:2px 4px;`;
        regenBtn.addEventListener("mousedown", (event) => {
          event.preventDefault();
          popupGeneratedPassword = detect.generateSmartPassword({
            mode: "random",
            length: 20,
            digits: true,
            symbols: true,
          });
          paintPopup();
        });
        genHead.append(genTitle, regenBtn);

        const pwdPreview = document.createElement("div");
        pwdPreview.textContent = popupGeneratedPassword;
        pwdPreview.style.cssText = `font:600 12.5px/1.35 ui-monospace,SFMono-Regular,Menlo,monospace;padding:6px 8px;border-radius:7px;background:${bg};border:1px solid ${border};color:${fg};word-break:break-all;`;

        const genBtns = document.createElement("div");
        genBtns.style.cssText = "display:flex;gap:6px;";

        const useBtn = document.createElement("button");
        useBtn.type = "button";
        useBtn.textContent = "Remplir le champ";
        useBtn.style.cssText = `flex:1;border:0;border-radius:8px;padding:6px 9px;background:${ACCENT};color:#fff;font:600 12px/1.2 -apple-system,sans-serif;cursor:pointer;`;
        useBtn.addEventListener("mousedown", (event) => {
          event.preventDefault();
          if (currentField) {
            fillPasswordValue(currentField, popupGeneratedPassword);
          }
          closePopup();
        });

        const copyBtn = document.createElement("button");
        copyBtn.type = "button";
        copyBtn.textContent = "Copier";
        copyBtn.style.cssText = `border:1px solid ${border};border-radius:8px;padding:6px 10px;background:${bg};color:${fg};font:600 12px/1.2 -apple-system,sans-serif;cursor:pointer;`;
        copyBtn.addEventListener("mousedown", (event) => {
          event.preventDefault();
          navigator.clipboard?.writeText(popupGeneratedPassword).catch(() => {});
          copyBtn.textContent = "Copié ✓";
          setTimeout(() => closePopup(), 450);
        });

        genBtns.append(useBtn, copyBtn);
        genCard.append(genHead, pwdPreview, genBtns);
        toolsBody.append(genCard);
      }

      const makeToolRow = (label, subtitle, onClick) => {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.style.cssText = `display:flex;flex-direction:column;align-items:flex-start;gap:1px;width:100%;text-align:left;border:1px solid ${border};border-radius:9px;padding:8px 10px;background:${bg};color:${fg};cursor:pointer;`;
        const t = document.createElement("span");
        t.textContent = label;
        t.style.cssText = "font-weight:600;font-size:12.5px;";
        const s = document.createElement("span");
        s.textContent = subtitle;
        s.style.cssText = `font-size:11px;color:${sub};`;
        btn.append(t, s);
        btn.addEventListener("mouseenter", () => {
          btn.style.background = subtleBg;
        });
        btn.addEventListener("mouseleave", () => {
          btn.style.background = bg;
        });
        btn.addEventListener("mousedown", (event) => {
          event.preventDefault();
          onClick();
        });
        return btn;
      };

      const autoSubmitOn = prefs.defaultAutosubmit !== false;
      toolsBody.append(
        makeToolRow(
          `Connexion automatique : ${autoSubmitOn ? "Activée" : "Désactivée"}`,
          autoSubmitOn
            ? "Clique automatiquement sur « Se connecter » (cliquer pour désactiver)"
            : "Remplit uniquement les champs sans cliquer sur « Se connecter »",
          () => {
            const nextVal = !autoSubmitOn;
            prefs = { ...prefs, defaultAutosubmit: nextVal, defaultAutosubmitExplicit: true };
            sendRuntimeMessage({
              cmd: "set-prefs",
              prefs: { defaultAutosubmit: nextVal, defaultAutosubmitExplicit: true },
            });
            paintPopup();
          },
        ),
        makeToolRow(
          "Paramètres de l'extension",
          "Coffres actifs, domaines exclus et remplissage automatique",
          () => {
            sendRuntimeMessage({ cmd: "open-options" });
            closePopup();
          },
        ),
        makeToolRow(
          "Signaler un problème sur cette page",
          `Ouvrir un ticket pour ${location.hostname || "ce site"}`,
          () => {
            sendRuntimeMessage({ cmd: "open-report-issue", host: location.hostname });
            closePopup();
          },
        ),
      );

      popup.append(toolsBody);
      popupShadow.replaceChildren(popup);
      if (currentField && popupHost.isConnected) placePopup(currentField);
      return;
    }

    const headLeft = document.createElement("span");
    headLeft.style.cssText = "display:inline-flex;align-items:center;gap:6px;min-width:0;";
    headLeft.append(vaultMark(16, "LocalVault"));
    const headTitle = document.createElement("span");
    headTitle.textContent = popupViewMode === "locked" ? "LocalVault" : emailPicker ? "LocalVault · " + emailLabel("more") : newPasswordMenu
      ? "LocalVault · Nouveau mot de passe"
      : popupPreferIdentitiesFirst ? labelMap.identity : labelMap[currentGroup] || "LocalVault";
    headTitle.style.cssText = `color:${fg};font-weight:700;font-size:12px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;`;
    headLeft.append(headTitle);
    const headCount = document.createElement("span");
    headCount.style.cssText = `font-size:11px;font-weight:500;color:${sub};`;
    accountObserver.disconnect();
    if (currentField?.isConnected && (currentDetailedKind === "password" || currentGroup === "totp")) {
      popupAccountEmail = detectDisplayedAccountEmail(currentField);
      popupHandle = displayedHandle();
      accountObserver.observe(accountPanel(currentField), accountChanges);
    }
    const visibleSuggestions = getFilteredPopupSuggestions();
    headCount.textContent = !newPasswordMenu && visibleSuggestions.length ? String(visibleSuggestions.length) : "";
    const headRight = document.createElement("span");
    headRight.style.cssText = "display:inline-flex;align-items:center;gap:4px;flex:0 0 auto;";
    headRight.append(headCount, buildPopupDismissButton(sub));
    header.append(headLeft, headRight);
    popup.append(header);

    if (popupViewMode === "locked") {
      const note = document.createElement("div");
      note.setAttribute("role", "status");
      note.style.cssText = "padding:12px 12px 8px";
      note.textContent = suggestionsError;
      const unlock = document.createElement("button");
      unlock.type = "button";
      unlock.textContent = passkeyText.unlock;
      unlock.style.cssText = "align-self:flex-start;margin:0 12px 12px;border:0;border-radius:8px;" +
        "padding:7px 12px;background:" + ACCENT + ";color:white;font:inherit;font-weight:600;cursor:pointer";
      unlock.addEventListener("click", event => {
        if (event.isTrusted) openFieldUnlock();
      });
      popup.append(note, unlock);
      popupShadow.replaceChildren(popup);
      placePopup(currentField);
      updateBadgeCaretStates();
      return;
    }

    const prevSearch = popupShadow.querySelector("input[data-lv-popup-search]");
    const keepSearchFocus = Boolean(prevSearch && popupShadow.activeElement === prevSearch);
    const prevList = popupShadow.querySelector("[data-lv-popup-list]");
    const prevScrollTop = prevList instanceof HTMLElement ? prevList.scrollTop : 0;

    /** @type {Array<{ row: HTMLElement, detail?: HTMLElement, otpTag?: HTMLElement, statusTag?: HTMLElement, statusTone?: string, iconInner?: HTMLElement, star?: HTMLElement }>} */
    const rowRefs = [];

    const applyPopupSelectionInPlace = (scrollIntoView) => {
      rowRefs.forEach((ref, idx) => {
        const selected = idx === activeIndex;
        ref.row.style.background = selected ? ACCENT : "transparent";
        ref.row.style.color = selected ? "#ffffff" : fg;
        if (ref.detail) {
          ref.detail.style.color = selected ? "rgba(255,255,255,0.88)" : sub;
        }
        if (ref.otpTag) {
          ref.otpTag.style.background = selected
            ? "rgba(255,255,255,0.22)"
            : "rgba(26,109,255,0.12)";
          ref.otpTag.style.color = selected ? "#ffffff" : ACCENT;
        }
        if (ref.statusTag) {
          if (selected) {
            ref.statusTag.style.background = "rgba(255,255,255,0.22)";
            ref.statusTag.style.color = "#ffffff";
          } else if (ref.statusTone === "passkey") {
            ref.statusTag.style.background = "rgba(124,58,237,0.14)";
            ref.statusTag.style.color = dark ? "#c4b5fd" : "#6d28d9";
          } else {
            ref.statusTag.style.background = "rgba(245,158,11,0.16)";
            ref.statusTag.style.color = dark ? "#fbbf24" : "#b45309";
          }
        }
        if (ref.star) {
          ref.star.style.background = selected ? ACCENT : bg;
        }
        if (selected && scrollIntoView) {
          ref.row.scrollIntoView({ block: "nearest" });
        }
      });
    };

    if (emailPicker || (!newPasswordMenu && currentGroup === "login" && suggestions.length >= 3)) {
      const searchWrap = document.createElement("div");
      searchWrap.style.cssText = "padding:7px 8px 4px;flex:0 0 auto;";
      const searchInput = document.createElement("input");
      searchInput.type = "search";
      searchInput.dataset.lvPopupSearch = "1";
      searchInput.placeholder = emailPicker ? emailLabel("search") : "Filtrer les comptes…";
      searchInput.setAttribute("aria-label", searchInput.placeholder);
      searchInput.value = popupSearchQuery;
      searchInput.style.cssText = [
        "width:100%",
        "box-sizing:border-box",
        `background:${dark ? "rgba(255,255,255,0.08)" : "rgba(0,0,0,0.04)"}`,
        `color:${fg}`,
        `border:1px solid ${border}`,
        "border-radius:8px",
        "padding:6px 10px",
        "font:12.5px/1.3 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif",
        "outline:none",
      ].join(";");
      searchInput.addEventListener("input", () => {
        popupSearchQuery = searchInput.value;
        activeIndex = initialSuggestionIndex(getFilteredPopupSuggestions());
        listBody.scrollTop = 0;
        paintPopup();
      });
      searchInput.addEventListener("keydown", (event) => {
        if ((emailPicker || currentGroup === "card" || suggestions.some(row => row.signup)) && !event.isTrusted) return;
        const visible = getFilteredPopupSuggestions();
        if (event.key === "ArrowDown") {
          event.preventDefault();
          activeIndex = Math.min(Math.max(0, visible.length - 1), activeIndex + 1);
          applyPopupSelectionInPlace(true);
        } else if (event.key === "ArrowUp") {
          event.preventDefault();
          activeIndex = Math.max(0, activeIndex - 1);
          applyPopupSelectionInPlace(true);
        } else if (event.key === "Enter" && visible[activeIndex]) {
          event.preventDefault();
          chooseSuggestion(visible[activeIndex]);
        } else if (event.key === "Escape") {
          event.preventDefault();
          closePopup();
        }
      });
      searchWrap.append(searchInput);
      popup.append(searchWrap);
    }

    const listBody = document.createElement("div");
    listBody.dataset.lvPopupList = "1";
    listBody.style.cssText = [
      "padding:6px",
      "display:flex",
      "flex-direction:column",
      "gap:2px",
      "max-height:360px",
      "min-height:60px",
      "overflow-y:auto",
      "overscroll-behavior:contain",
      "flex:1 1 auto",
    ].join(";");

    if (activeIndex >= visibleSuggestions.length) {
      activeIndex = 0;
    }

    if (!visibleSuggestions.length) {
      const empty = document.createElement("div");
      empty.textContent = emailPicker ? emailPicker.note || emailLabel("empty") : suggestionsError
        ? suggestionsError
        : popupSearchQuery.trim() || fieldTypedQuery.trim()
          ? "Aucun identifiant correspondant."
          : "Aucun élément trouvé pour ce site.";
      empty.style.cssText = `font-size:12px;color:${sub};padding:10px 9px;`;
      listBody.append(empty);
    }

    function buildRichEntryIcon(entry, isSelected) {
      const holder = document.createElement("div");
      holder.style.cssText =
        "position:relative;width:32px;height:32px;flex:0 0 auto;display:flex;align-items:center;justify-content:center;";

      let inner;
      if (entry._type === "generate" || ["usual-password", "check-usual", "define-usual"].includes(entry._type)) {
        const generate = entry._type === "generate";
        inner = document.createElement("div");
        inner.style.cssText = "width:32px;height:32px;border-radius:9px;display:grid;place-items:center;color:#fff";
        inner.style.background = generate ? "#165edb" : "#6752c6";
        inner.append(svgIcon('<svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" aria-hidden="true">' +
          (generate ? '<path d="m10 3 2.5 7L20 12.5 12.5 15 10 22 7.5 15 1 12.5 7.5 10Z M19 2v6 M16 5h6"/>' :
            '<circle cx="8" cy="16" r="5"/><path d="m11.5 12.5 10-10m-3 3 3 3m-6 0 3 3"/>') + '</svg>'));
      } else if (entry._type === "login") {
        inner = buildQuickSiteIcon(dark, 32);
        if (isSelected) {
          inner.style.background = "rgba(255,255,255,0.22)";
          inner.style.borderColor = "rgba(255,255,255,0.25)";
        }
      } else if (entry._type === "card" && (inner = globalThis.LocalVaultBrandIcon.forCard(entry))) {
        holder.append(inner);
        return holder;
      } else if (entry._type === "identity") {
        inner = document.createElement("div");
        inner.style.cssText = [
          "width:32px",
          "height:32px",
          "border-radius:9px",
          "display:flex",
          "align-items:center",
          "justify-content:center",
          `background:${isSelected ? "rgba(255,255,255,0.24)" : "linear-gradient(155deg,#34c759 0%,#24a148 100%)"}`,
          "box-shadow:0 1px 3px rgba(0,0,0,0.12)",
        ].join(";");
        inner.innerHTML =
          '<svg width="19" height="19" viewBox="0 0 24 24" fill="none" aria-hidden="true"><rect x="2.5" y="4.5" width="19" height="15" rx="2.6" stroke="#ffffff" stroke-width="1.8"/><circle cx="8.5" cy="10.5" r="2.1" fill="#ffffff"/><path d="M5.4 16c.6-1.8 1.9-2.6 3.1-2.6s2.5.8 3.1 2.6" stroke="#ffffff" stroke-width="1.6" stroke-linecap="round"/><path d="M14 9.5h4.5M14 13h4.5M14 16h3" stroke="#ffffff" stroke-width="1.6" stroke-linecap="round"/></svg>';
      } else {
        inner = document.createElement("div");
        inner.style.cssText = [
          "width:32px",
          "height:32px",
          "border-radius:9px",
          "display:flex",
          "align-items:center",
          "justify-content:center",
          `background:${isSelected ? "rgba(255,255,255,0.24)" : "linear-gradient(155deg,#2b8cff 0%,#0062d6 100%)"}`,
          "box-shadow:0 1px 3px rgba(0,0,0,0.12)",
        ].join(";");
        inner.innerHTML =
          '<svg width="19" height="19" viewBox="0 0 24 24" fill="none" aria-hidden="true"><rect x="2.5" y="5" width="19" height="14" rx="2.6" stroke="#ffffff" stroke-width="1.8"/><path d="M2.5 9.5h19" stroke="#ffffff" stroke-width="1.8"/><rect x="5.5" y="13.2" width="4.5" height="2.4" rx="0.7" fill="#ffffff"/></svg>';
      }
      holder.append(inner);

      if (entry.favorite) {
        const star = document.createElement("span");
        star.title = "Favori";
        star.style.cssText = [
          "position:absolute",
          "right:-3px",
          "bottom:-3px",
          "width:15px",
          "height:15px",
          "border-radius:999px",
          `background:${isSelected ? ACCENT : bg}`,
          "display:flex",
          "align-items:center",
          "justify-content:center",
          "box-shadow:0 1px 2px rgba(0,0,0,0.18)",
        ].join(";");
        star.innerHTML =
          '<svg width="11" height="11" viewBox="0 0 24 24" fill="#f59e0b" aria-hidden="true"><path d="M12 2.4l2.9 5.9 6.5.9-4.7 4.6 1.1 6.5L12 17.2l-5.8 3.1 1.1-6.5-4.7-4.6 6.5-.9L12 2.4z"/></svg>';
        holder.append(star);
      }
      return holder;
    }

    visibleSuggestions.forEach((entry, index) => {
      const prev = index > 0 ? visibleSuggestions[index - 1] : null;
      const groupSwitched = Boolean(prev && prev._type !== entry._type);
      const favBoundary = Boolean(
        prev && prev._type === entry._type && prev.favorite && !entry.favorite,
      );
      if (groupSwitched || favBoundary) {
        const sep = document.createElement("div");
        sep.style.cssText = `height:1px;background:${border};margin:4px 8px;flex:0 0 auto;`;
        listBody.append(sep);
      }

      const isSelected = index === activeIndex;
      const row = document.createElement("button");
      row.type = "button";
      row.style.cssText = [
        "display:flex",
        "align-items:center",
        "gap:11px",
        "width:100%",
        "text-align:left",
        "border:0",
        "border-radius:9px",
        "padding:8px 10px",
        "cursor:pointer",
        "flex:0 0 auto",
        `background:${isSelected ? ACCENT : "transparent"}`,
        `color:${isSelected ? "#ffffff" : fg}`,
      ].join(";");

      const badge = entry._type === "email" ? null : buildRichEntryIcon(entry, isSelected);

      const meta = document.createElement("div");
      meta.style.cssText = "min-width:0;flex:1;display:flex;flex-direction:column;gap:2px;";

      const title = document.createElement("span");
      title.textContent = entry.title || "Sans titre";
      title.style.cssText =
        "font-weight:600;font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;";

      const detail = document.createElement("span");
      detail.textContent =
        entry._type === "login"
          ? entry.username || "Sans identifiant"
          : entry.subtitle || (entry._type === "card" ? entry.brand || "Carte" : "Identité");
      detail.style.cssText = `font-size:11.5px;color:${isSelected ? "rgba(255,255,255,0.88)" : sub};overflow:hidden;text-overflow:ellipsis;white-space:nowrap;`;

      meta.append(title);
      if (entry.signup) {
        const notice = document.createElement("span");
        notice.textContent = usualPasswordText.included;
        notice.style.cssText = "font-size:11.5px;font-weight:600;white-space:normal;";
        meta.append(notice);
      }
      if (entry._type === "check-usual") detail.style.whiteSpace = "normal";
      if (badge) {
        meta.append(detail);
        row.append(badge);
      } else {
        row.title = entry.title;
      }
      row.append(meta);

      let statusTag = null;
      let statusTone = "";
      if (entry._type === "login" && entry.has_password === false) {
        statusTag = document.createElement("span");
        if (entry.has_passkey) {
          statusTone = "passkey";
          statusTag.textContent = "Clé d'accès";
          statusTag.style.cssText = `font-size:10px;font-weight:700;padding:2px 6px;border-radius:5px;flex:0 0 auto;background:${isSelected ? "rgba(255,255,255,0.22)" : "rgba(124,58,237,0.14)"};color:${isSelected ? "#fff" : dark ? "#c4b5fd" : "#6d28d9"};`;
        } else {
          statusTone = "nopass";
          statusTag.textContent = "Sans mdp";
          statusTag.style.cssText = `font-size:10px;font-weight:700;padding:2px 6px;border-radius:5px;flex:0 0 auto;background:${isSelected ? "rgba(255,255,255,0.22)" : "rgba(245,158,11,0.16)"};color:${isSelected ? "#fff" : dark ? "#fbbf24" : "#b45309"};`;
        }
        row.append(statusTag);
      }

      let otpTag = null;
      if (entry.has_totp) {
        otpTag = document.createElement("span");
        otpTag.textContent = "2FA";
        otpTag.style.cssText = `font-size:10px;font-weight:700;padding:2px 6px;border-radius:5px;flex:0 0 auto;background:${isSelected ? "rgba(255,255,255,0.22)" : "rgba(26,109,255,0.12)"};color:${isSelected ? "#fff" : ACCENT};`;
        row.append(otpTag);
      }

      const starEl = badge?.querySelector("span[title='Favori']");
      rowRefs.push({
        row,
        detail,
        otpTag: otpTag || undefined,
        statusTag: statusTag || undefined,
        statusTone,
        star: starEl instanceof HTMLElement ? starEl : undefined,
      });

      row.addEventListener("mouseenter", () => {
        if (activeIndex !== index) {
          activeIndex = index;
          applyPopupSelectionInPlace(false);
        }
      });
      row.addEventListener("mousedown", (event) => {
        if (event.button !== 0 || ((newPasswordMenu || entry.signup || entry._type === "card" || entry._type === "email") && !event.isTrusted)) return;
        event.preventDefault();
        chooseSuggestion(entry);
      });
      listBody.append(row);
    });

    if (currentDetailedKind === "password" && !popupAccountEmail && popupHandle &&
        expandedHandle !== popupHandle && !popupSearchQuery.trim() && !emailPicker) {
      const more = document.createElement("button");
      more.type = "button";
      more.textContent = quickLabel("showAll");
      more.style.cssText = `background:none;border:0;color:${fg};padding:8px;cursor:pointer;font:inherit`;
      more.addEventListener("mousedown", event => event.preventDefault());
      more.addEventListener("click", () => {
        expandedHandle = popupHandle;
        activeIndex = 0;
        paintPopup();
      });
      listBody.append(more);
    }

    // A locked account hides its logins, not the suggestions of the open ones: say so under them.
    if (!emailPicker && visibleSuggestions.length && suggestionsError) {
      const note = document.createElement("div");
      note.textContent = suggestionsError;
      note.style.cssText = `font-size:11.5px;line-height:1.35;color:${sub};padding:8px 9px 4px;`;
      listBody.append(note);
    }

    popup.append(listBody);
    popup._applySelectionInPlace = applyPopupSelectionInPlace;

    // Fixed footer bar (never overlaps last list item)
    const footer = document.createElement("div");
    footer.style.cssText = [
      "display:flex",
      "align-items:center",
      "justify-content:flex-end",
      "padding:6px 10px",
      `border-top:1px solid ${border}`,
      `background:${subtleBg}`,
      "flex:0 0 auto",
    ].join(";");

    const toolsBtn = document.createElement("button");
    toolsBtn.type = "button";
    toolsBtn.title = "Générateur, paramètres et outils LocalVault";
    toolsBtn.style.cssText = [
      "display:inline-flex",
      "align-items:center",
      "gap:5px",
      `border:1px solid ${border}`,
      "border-radius:7px",
      "padding:4px 8px",
      `background:${bg}`,
      `color:${fg}`,
      "font:600 11px/1 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif",
      "cursor:pointer",
    ].join(";");
    toolsBtn.innerHTML =
      '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="4" y1="21" x2="4" y2="14"/><line x1="4" y1="10" x2="4" y2="3"/><line x1="12" y1="21" x2="12" y2="12"/><line x1="12" y1="8" x2="12" y2="3"/><line x1="20" y1="21" x2="20" y2="16"/><line x1="20" y1="12" x2="20" y2="3"/><line x1="2" y1="14" x2="6" y2="14"/><line x1="10" y1="8" x2="14" y2="8"/><line x1="18" y1="16" x2="22" y2="16"/></svg><span>Outils</span>';
    toolsBtn.addEventListener("mousedown", (event) => {
      event.preventDefault();
      if (emailPicker) {
        popupSearchQuery = emailPicker.previousQuery;
        emailPicker = null;
      }
      popupViewMode = "tools";
      paintPopup();
    });

    if (emailPicker || canOfferEmails(currentField)) {
      const more = toolsBtn.cloneNode(false);
      more.style.marginRight = "auto";
      more.style.minWidth = "24px";
      more.style.justifyContent = "center";
      more.title = emailLabel(emailPicker ? "back" : "more");
      more.setAttribute("aria-label", more.title);
      more.textContent = emailPicker ? "‹ " + more.title : "+";
      if (!emailPicker) more.style.fontSize = "15px";
      more.dataset.lvEmails = "1";
      more.addEventListener("mousedown", event => event.preventDefault());
      more.addEventListener("click", event => {
        if (!event.isTrusted) return;
        if (!emailPicker) return showEmailPicker();
        popupSearchQuery = emailPicker.previousQuery;
        activeIndex = emailPicker.previousIndex;
        emailPicker = null;
        paintPopup();
      });
      footer.append(more);
    }
    footer.append(toolsBtn);
    popup.append(footer);

    popupShadow.replaceChildren(popup);
    if (currentField && popupHost.isConnected) placePopup(currentField);
    if (prevScrollTop > 0) {
      listBody.scrollTop = prevScrollTop;
    }
    updateBadgeCaretStates();
    if (keepSearchFocus) {
      const nextSearch = popupShadow.querySelector("input[data-lv-popup-search]");
      if (nextSearch instanceof HTMLInputElement) {
        nextSearch.focus();
        nextSearch.setSelectionRange(nextSearch.value.length, nextSearch.value.length);
      }
    }
  }

  function chooseSuggestion(entry) {
    if (!currentField) return;
    if (entry._type === "email") return chooseEmail(entry.title);
    if (emailPicker) return;
    if (entry._type === "generate") return fillGeneratedPassword();
    if (entry._type === "check-usual") {
      if (!foreign && newPasswordMenu && !hostStatus.browser_autofill_only) {
        entry.subtitle = accountText.loading;
        paintPopup();
        openSuggestionsForField(currentField, {forceOpen:true, userAsked:true, recheck:true});
      }
      return;
    }
    if (entry._type === "define-usual") {
      if (foreign || !newPasswordMenu || hostStatus.browser_autofill_only) return;
      const request = loginRequest;
      sendRuntimeMessage({ cmd: "open-popup", usualPasswordFor: entry.id || "" }, reply => {
        if (request !== loginRequest) return;
        if (reply?.ok) return closePopup();
        suggestionsError = accountText.openManually;
        paintPopup();
      });
      return;
    }
    if (entry._type === "usual-password") {
      const field = currentField;
      const previousValue = field.value;
      const url = location.href;
      if (foreign || hostStatus.browser_autofill_only || !newPasswordMenu) return;
      closePopup();
      const generation = suggestionGeneration;
      sendRuntimeMessage({cmd: "reveal", usualPassword: true, itemId: entry.id,
        accountId: entry.account_id, vaultId: entry.vault_id}, item => {
        if (generation !== suggestionGeneration || field.value !== previousValue || location.href !== url ||
            !prefs.desktopIntegration || !item || item.ok === false || item.kind !== "identity" || item.vault_id !== entry.vault_id ||
            currentField !== field || !field.isConnected || !isFieldVisible(field) || pageExcluded ||
            hostStatus.browser_autofill_only || !isNewPasswordContext(field, getFieldContext(field).detailedKind)) return;
        const {password} = detect.parseIdentityRecord(item);
        if (password) fillPasswordValue(field, password, { offerSave: "once-sent" });
      });
      return;
    }
    if (entry._type === "card") {
      const target = currentField;
      const request = ++cardRequest;
      suggestions = [];
      suggestionsError = cardText.loading;
      paintPopup();
      sendRuntimeMessage({ cmd: "fill-card-all-frames", itemId: entry.id }, response => {
        if (request !== cardRequest || target !== currentField || currentGroup !== "card") return;
        if (response?.ok || !target.isConnected) return closePopup();
        if (response?.locked) {
          closePopup();
          sendRuntimeMessage({ cmd: "open-popup" });
          return;
        }
        // Never repeat a reveal automatically, even after the host reconnects.
        suggestionsError = !response || response.offline ? cardText.unavailable : cardText.incomplete;
        placePopup(target);
        paintPopup();
      });
      return;
    }
    if (entry._type === "identity") {
      const field = currentField;
      closePopup();
      revealAndFillIdentity(entry.id, field, entry.signup ? entry : null);
      return;
    }
    revealAndFillLogin(entry.id, currentField, currentGroup === "totp", {
      startFlow: currentGroup !== "totp",
      respectAutosubmitOnTotp: currentGroup === "totp",
    });
  }

  function fillGeneratedPassword() {
    if (!currentField) return;
    const rulesText = credentialForm(currentField)?.innerText || "";
    const allowedSymbols = rulesText.match(/(?:caractère spécial|special character)\s*:?\s*\(([!@#$%&*+=?_-]{2,20})\)/i)?.[1];
    const generated = detect.generateSmartPassword({ mode: "random", length: 20, digits: true, symbols: true, allowedSymbols });
    const signup = isRegistrationWithHandle(currentField) ||
      signupTargets(currentField, collectFormControls(credentialForm(currentField)));
    fillPasswordValue(currentField, generated, { offerSave: signup ? "once-sent" : "now" });
    closePopup();
  }

  function isPlausibleCapturedUsername(rawValue, isHidden = false) {
    const val = String(rawValue || "").trim();
    if (val.length < 2 || val.length > 160 || /[\r\n]/.test(val)) return false;
    if (isHidden) {
      // Hidden inputs frequently carry internal session/mode flags (e.g. *_active_session);
      // only accept them when they clearly look like an email address.
      return val.includes("@") && !/\s/.test(val);
    }
    if (
      !val.includes("@") &&
      (/^(true|false|on|off|yes|no|null|undefined|active|session|default)$/i.test(val) ||
        /^[a-z0-9]+_[a-z0-9]+_[a-z0-9_]+$/i.test(val))
    ) {
      return false;
    }
    return true;
  }

  function extractUsernameFromScope(scope) {
    const root = scope || document;
    const candidateInputs = [
      ...queryOpen(root,
        'input[type="email"], input[type="text"], input[type="tel"], input:not([type])',
      ),
    ];
    for (const el of candidateInputs) {
      if (!(el instanceof HTMLInputElement) || !isFieldVisible(el)) continue;
      const val = el.value.trim();
      if (!isPlausibleCapturedUsername(val, false)) continue;
      const { detailedKind } = getFieldContext(el);
      if (el.type === "email" || detailedKind === "username" || detailedKind === "email") {
        return val;
      }
    }
    // Check hidden username inputs used in multi-step flows (e.g. Microsoft loginfmt) only for emails
    const hiddenLogin = root.querySelector(
      'input[type="hidden"][name*="login" i], input[type="hidden"][name*="user" i], input[type="hidden"][name*="email" i]',
    );
    if (
      hiddenLogin instanceof HTMLInputElement &&
      isPlausibleCapturedUsername(hiddenLogin.value, true)
    ) {
      return hiddenLogin.value.trim();
    }
    // Fallback: displayed email badge on step 2 (e.g. Microsoft #displayName)
    const displayEmail = root.querySelector(
      "#displayName, [data-testid='displayName'], [id*='displayName' i]",
    );
    const displayText = (displayEmail?.textContent || "").trim();
    if (isPlausibleCapturedUsername(displayText, true)) {
      return displayText;
    }
    // Fallback: an account picker that shows the email as a button or a menu (1Password's
    // « Se connecter à … » page), never free text, which can be any address on the page.
    const emailOnly = /^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/;
    const pickers = root.querySelectorAll(
      'button, [role="button"], [role="combobox"], [aria-haspopup="listbox"], [aria-haspopup="menu"]',
    );
    for (const el of pickers) {
      if (!(el instanceof HTMLElement) || el.getClientRects().length === 0) continue;
      const text = (el.textContent || "").trim();
      if (emailOnly.test(text)) return text;
    }
    return "";
  }

  function isApiInput(element) {
    return element instanceof HTMLInputElement && detect.isApiCredentialField(describeElement(element));
  }

  function collectPasswordInputsInScope(scope, controls) {
    const seen = new Set();
    const out = [];
    const pushIfValid = (el) => {
      if (!(el instanceof HTMLInputElement) || !isFieldVisible(el) || seen.has(el)) return;
      seen.add(el);
      out.push(el);
    };
    for (const input of scope.querySelectorAll('input[type="password"]')) {
      if (!isApiInput(input)) pushIfValid(input);
    }
    const list = Array.isArray(controls) ? controls : collectFormControls(scope);
    for (const desc of list) {
      const kind = detect.classifyDetailedField(desc);
      if (kind === "password" || kind === "new-password") {
        pushIfValid(desc.element);
      }
    }
    return out;
  }

  /**
   * @param {HTMLInputElement} targetField
   * @param {string} passwordValue
   * @param {{ offerSave?: "now" | "once-sent" | "never" }} [options]
   */
  function fillPasswordValue(targetField, passwordValue, { offerSave = "now" } = {}) {
    if (isApiInput(targetField)) return;
    const form = credentialForm(targetField);
    const scope = form || targetField.getRootNode();
    const passwords = form
      ? collectPasswordInputsInScope(form).filter(input => credentialForm(input) === form)
      : [targetField];
    const newFields = passwords.filter(input =>
      detect.classifyDetailedField(describeElement(input)) === "new-password");
    // Never propagate a secret from a form-less input to another widget on the page.
    const primary = passwords.includes(targetField) ? targetField : passwords[0];
    const signup = form && signupTargets(targetField, collectFormControls(form));
    const passwordInputs = signup?.passwords.includes(targetField) ? signup.passwords
      : newFields.length ? newFields : [primary];
    if (!passwordInputs[0] || !isFieldVisible(passwordInputs[0])) return;
    if (!form && !["password", "new-password"].includes(detect.classifyDetailedField(describeElement(targetField)))) return;
    for (const input of passwordInputs) {
      setControlValue(input, passwordValue);
      highlightFilledControl(input);
    }
    const candidate = {
      title: document.title || location.hostname,
      username: extractUsernameFromScope(scope) || detectDisplayedAccountEmail(targetField),
      password: passwordValue,
      url: location.href,
    };
    if (offerSave === "never" || foreign) return;
    sourceFields.set(candidate, passwordInputs[0]);
    candidate.capturedAt = Date.now();
    candidate.vaultId = selectedDestination(candidate);
    lastTypedSaveCandidate = candidate;
    if (offerSave === "once-sent") {
      // Kept in the page only: leaving it without sending the form offers nothing.
      candidate.awaitsSubmit = true;
      return;
    }
    candidate.pendingId = newPendingId();
    sendRuntimeMessage({ cmd: "save-candidate", ...candidate });
    if (!foreign && prefs.showSaveBanner) {
      maybePromptSaveOrUpdate(candidate);
    }
  }

  function protectAutofillPasswordField(passwordEl) {
    if (!(passwordEl instanceof HTMLInputElement)) return;
    if (passwordEl.dataset.lvProtected === "1") return;
    passwordEl.dataset.lvProtected = "1";
    const blockClipboard = (event) => {
      event.preventDefault();
    };
    passwordEl.addEventListener("copy", blockClipboard);
    passwordEl.addEventListener("cut", blockClipboard);
  }

  function hideAdjacentPasswordToggle(passwordEl) {
    if (!(passwordEl instanceof HTMLInputElement)) return;
    const container = passwordEl.parentElement;
    if (!container) return;
    const togglePattern =
      /\b(show|hide|reveal|toggle|afficher|masquer|voir|cacher|mot de passe|password|eye|oeil)\b/i;
    const candidates = container.querySelectorAll("button, [role='button'], a[role='button']");
    for (const candidate of candidates) {
      if (!(candidate instanceof HTMLElement)) continue;
      if (candidate instanceof HTMLButtonElement && candidate.type === "submit") continue;
      const hint = [
        candidate.getAttribute("aria-label") || "",
        candidate.getAttribute("title") || "",
        candidate.getAttribute("data-testid") || "",
        candidate.className && typeof candidate.className === "string" ? candidate.className : "",
        (candidate.textContent || "").trim().slice(0, 40),
      ].join(" ");
      if (togglePattern.test(hint)) {
        candidate.style.setProperty("display", "none", "important");
      }
    }
  }

  function revealAndFillLogin(itemId, field, totpStep, options = {}) {
    if (foreign || isApiInput(field)) return;
    if (!options.fromFlow) closePopup();
    const requestedAt = inputRevision;
    const request = ++codeRequest;
    const advance = ++advanceRevision;
    // Cancel automatic continuation before waiting for a manual selection.
    if (totpStep && !options.fromFlow && !options.automaticCode) {
      pendingOtpConfirmation = null;
      sendRuntimeMessage({ cmd: "clear-login-flow", completedItemId: itemId });
    }
    if (options.startFlow) {
      pendingOtpConfirmation = null;
      lastLinkedItemId = null;
      completedFlowSteps.clear();
      sendRuntimeMessage({ cmd: "clear-login-flow" });
    }
    // Some forms remove their error as soon as an input event fires.
    let rejectedCode = totpStep && (options.rejectedCode || hasCodeError(field));
    const url = location.href;
    const started = Date.now();
    const codeTargetActive = (target) => {
      if (request !== codeRequest || requestedAt !== inputRevision || location.href !== url ||
          pageExcluded || !prefs.desktopIntegration || !field.isConnected || !target.isConnected ||
          !isFieldVisible(target)) return false;
      return ["totp", "totp-digit"].includes(detect.classifyDetailedField(describeElement(target))) && !isRecoveryField(target);
    };
    if (options.fromFlow && !totpStep) pendingPasswordFields.add(field);
    const emailStep = options.fromFlow && options.flowUsername?.includes("@");
    const includeLoginEmail = emailStep || loginNeedsEmail(resolveLoginContext(field).login.username?.element);
    sendRuntimeMessage({ cmd: "autofill_fill", itemId, includeLoginEmail }, (reply) => {
      if (options.fromFlow && !totpStep) pendingPasswordFields.delete(field);
      if (request !== codeRequest || requestedAt !== inputRevision || advance !== advanceRevision ||
          location.href !== url || !field?.isConnected) return;
      if (totpStep && !codeTargetActive(field)) return;
      const loginCtx = resolveLoginContext(field);
      const emailOnly = loginNeedsEmail(loginCtx.login.username?.element);
      const item = reply?.ok === false || !reply ? reply : loginForField(reply, emailOnly || emailStep);
      if (reply && reply.ok !== false && (!item ||
          (emailStep && !accountMatches(options.flowUsername.trim().toLowerCase(), item.username)))) {
        sendRuntimeMessage({ cmd: "clear-login-flow" });
        return;
      }
      if (options.fromFlow && !totpStep && (field.type !== "password" || field.value ||
          !isFieldVisible(field) || !canContinuePasswordStep(field, item?.username))) {
        sendRuntimeMessage({ cmd: "clear-login-flow" });
        return;
      }
      if (!item || item.ok === false) {
        closePopup();
        showSaveToast(
          (item && item.error) || "Impossible de récupérer cet identifiant depuis LocalVault.",
        );
        return;
      }
      // Recheck after the asynchronous host call, including remembered OTPs.
      if (!field?.isConnected || isApiInput(field)) return;
      const switchField = options.switchField;
      if (switchField) {
        const live = detectLoginPageContext();
        if (!item.username?.trim() || live?.passwordField !== field || quickSwitchField(live) !== switchField) return;
      }
      if (
        (totpStep || field.type === "password") &&
        !accountMatches(detectDisplayedAccountEmail(field, switchField), item.username)
      ) {
        sendRuntimeMessage({ cmd: "clear-login-flow" });
        if (currentField === field) openSuggestionsForField(field, { forceOpen: true });
        return;
      }
      const structured = { login: loginCtx.login };
      const isAutofillOnly = Boolean(item.autofill_only || hostStatus.browser_autofill_only);
      const shouldHideEye = Boolean(item.hide_page_eye || hostStatus.browser_hide_page_eye);
      let loginTarget = null;
      let filledPassword = false;
      let filledTotp = false;

      const codeField = totpStep ? field : structured.login.totp?.element || structured.login.totpDigits[0]?.element;
      if (codeField && (totpStep || item.totp)) {
        rejectedCode ||= hasCodeError(codeField);
        if (totpStep && (options.fromFlow || options.automaticCode) &&
            (hasEnteredCode(structured.login) || rejectedCode)) return;
        // A native lookup can outlast the remaining validity window. Fetch once
        // after rollover, rechecking the target and account before writing.
        const ttl = item.totp_seconds;
        if (!item.totp || (Number.isFinite(ttl) && ttl * 1000 <= Date.now() - started + 3000)) {
          if (item.totp && !options.refreshedCode) {
            setTimeout(() => {
              if (advance === advanceRevision && codeTargetActive(codeField)) {
                revealAndFillLogin(itemId, field, totpStep, { ...options, rejectedCode, refreshedCode: true });
              }
            }, Math.max(0, ttl * 1000) + 100);
          } else {
            sendRuntimeMessage({ cmd: "clear-login-flow" });
            openSuggestionsForField(field, { forceOpen: true, userAsked: true });
          }
          return;
        }
      }

      if (totpStep) {
        filledTotp = fillTotpIntoStructured(structured, item.totp);
      } else {
        const directPasswordField =
          field instanceof HTMLInputElement &&
          field.type === "password" &&
          field.isConnected &&
          !field.disabled &&
          !field.readOnly
            ? field
            : null;
        const passwordTarget = directPasswordField || structured.login.password?.element || null;

        if (
          structured.login.username &&
          item.username &&
          (!options.fromFlow || !structured.login.username.element.value) &&
          (!directPasswordField ||
            !directPasswordField.form ||
            structured.login.username.element.form === directPasswordField.form)
        ) {
          fillEmailOrUsername(structured.login.username.element, item.username, loginCtx.controls);
          autofilledLoginFields.add(structured.login.username.element);
          loginTarget = structured.login.username.element;
          if (!loginTarget.isConnected || loginTarget.value.trim().toLowerCase() !== item.username.trim().toLowerCase()) {
            sendRuntimeMessage({ cmd: "clear-login-flow" });
            closeQuickSignIn(false);
            scheduleQuickSignInCheck();
            return;
          }
        }
        // The site's input handlers may restore the previous address synchronously.
        if (switchField && (!field.isConnected || !switchField.isConnected ||
            switchField.value.trim().toLowerCase() !== item.username.trim().toLowerCase() ||
            !accountMatches(detectDisplayedAccountEmail(field), item.username))) {
          closeQuickSignIn(false);
          scheduleQuickSignInCheck();
          return;
        }
        lastFilledLogin = {
          itemId,
          host: location.hostname.toLowerCase().replace(/^www\./, ""),
          at: Date.now(),
        };
        if (passwordTarget && item.password) {
          setControlValue(passwordTarget, item.password, "current-password");
          autofilledLoginFields.add(passwordTarget);
          highlightFilledControl(passwordTarget);
          filledPassword = true;
          loginTarget = passwordTarget;
          if (isAutofillOnly) {
            protectAutofillPasswordField(passwordTarget);
            if (shouldHideEye) hideAdjacentPasswordToggle(passwordTarget);
          }
        } else if (passwordTarget) {
          // A login may intentionally contain only an address or a passkey.
          // Leave manual entry available and never submit a pre-existing password.
          closePopup();
          closeQuickSignIn(true);
          return;
        }
        if (loginTarget && structured.login.username?.element.value && item.username &&
            structured.login.username.element.value.trim().toLowerCase() !== item.username.trim().toLowerCase()) {
          sendRuntimeMessage({ cmd: "clear-login-flow" });
          return;
        }
        if (item.totp && requestedAt === inputRevision && !hasEnteredCode(structured.login)) {
          filledTotp = fillTotpIntoStructured(structured, item.totp);
        }
      }

      if (!totpStep && (options.startFlow || options.fromFlow)) {
        const needsNextStep = loginTarget && (!filledPassword || Boolean(item.totp && !filledTotp));
        if (needsNextStep) {
          sendRuntimeMessage({
            cmd: "set-login-flow",
            itemId,
            url: location.href,
            username: item.username || "",
            passwordDone: filledPassword,
            autoSubmit: Boolean(options.forceSubmit || isAutofillOnly),
          });
        } else {
          sendRuntimeMessage({ cmd: "clear-login-flow" });
        }
      } else if (filledTotp) {
        sendRuntimeMessage({ cmd: "clear-login-flow", completedItemId: itemId });
      }

      filledAt = Date.now();
      loginAutofilledAt = filledAt;
      remembered = filledTotp ? null : detect.remember(itemId, Date.now());
      closePopup();
      closeQuickSignIn(false);
      if (advance !== advanceRevision || requestedAt !== inputRevision || location.href !== url) return;
      if (!totpStep) {
        if (loginTarget && !rejectedCode && loginTarget.value === (filledPassword ? item.password : item.username)) {
          maybeSubmit(
            loginTarget,
            Boolean(options.forceSubmit || isAutofillOnly),
            loginCtx.container,
            structured.login.username?.element,
            item.username,
          );
        }
      } else if (filledTotp && !rejectedCode && !hasCodeError(field) && (options.autoAdvanceTotp || options.respectAutosubmitOnTotp)) {
        const totpTarget =
          structured.login.totp?.element ||
          structured.login.totpDigits[0]?.element ||
          field;
        scanAndPlaceIcons();
        if (totpTarget) {
          if (options.autoAdvanceTotp) {
            autoAdvanceTotpConfirmation(totpTarget);
          } else {
            maybeAutoAdvanceTotp(totpTarget);
          }
        }
      }
    });
  }

  function hasEnteredCode(login) {
    return Boolean(login.totp?.element.value || login.totpDigits.some(control => control.element.value));
  }

  function fillTotpIntoStructured(structured, code) {
    const digits = String(code || "").replace(/\D/g, "");
    if (!digits) return false;
    if (structured.login.totp) {
      if (isRecoveryField(structured.login.totp.element)) return false;
      setControlValue(structured.login.totp.element, digits);
      highlightFilledControl(structured.login.totp.element);
      return true;
    }
    if (structured.login.totpDigits.length >= digits.length &&
        !structured.login.totpDigits.some(control => isRecoveryField(control.element))) {
      for (let i = 0; i < digits.length; i += 1) {
        setControlValue(structured.login.totpDigits[i].element, digits[i]);
        highlightFilledControl(structured.login.totpDigits[i].element);
      }
      return true;
    }
    return false;
  }

  function getActiveVisibleModal() {
    const modals = [
      ...queryOpen(document, 'dialog[open], [role="dialog"], [aria-modal="true"]'),
    ].filter((node) => {
      if (!(node instanceof HTMLElement)) return false;
      if (node.closest('[aria-hidden="true"], [hidden], [inert]')) return false;
      const style = window.getComputedStyle(node);
      if (
        style.display === "none" ||
        style.visibility === "hidden" ||
        parseFloat(style.opacity || "1") <= 0.05
      ) {
        return false;
      }
      const r = node.getBoundingClientRect();
      return r.width >= 120 && r.height >= 80;
    });
    return modals.length ? modals[modals.length - 1] : null;
  }

  function fillTotpOnPageAndGetTarget(code) {
    const activeModal = getActiveVisibleModal();
    if (activeModal) {
      const modalControls = collectFormControls(activeModal);
      const modalStructured = detect.pickStructuredFields(modalControls);
      if (fillTotpIntoStructured(modalStructured, code)) {
        filledAt = Date.now();
        return (
          modalStructured.login.totp?.element ||
          modalStructured.login.totpDigits[0]?.element ||
          null
        );
      }
    }
    const controls = collectFormControls(document);
    const structured = detect.pickStructuredFields(controls);
    const filled = fillTotpIntoStructured(structured, code);
    if (!filled) return null;
    filledAt = Date.now();
    return structured.login.totp?.element || structured.login.totpDigits[0]?.element || null;
  }

  function fillTotpOnPage(code) {
    return Boolean(fillTotpOnPageAndGetTarget(code));
  }

  function highlightFilledControl(element) {
    if (!(element instanceof HTMLElement)) return;
    const prevBg = element.style.backgroundColor;
    const prevTransition = element.style.transition;
    element.style.transition = "background-color 0.25s ease";
    element.style.backgroundColor = "rgba(26, 109, 255, 0.13)";
    setTimeout(() => {
      element.style.backgroundColor = prevBg;
      setTimeout(() => {
        element.style.transition = prevTransition;
      }, 280);
    }, 1400);
  }

  // Keep custom dropdowns out of credential and card-number detection.
  function addressControls(scope) {
    const controls = collectFormControls(scope);
    if (window !== window.top && foreign) return controls;
    for (const element of queryOpen(scope, '[role="combobox"],[aria-haspopup="listbox"]')) {
      if (!isAriaCombobox(element) || !canChooseOption(element)) continue;
      const desc = describeElement(element);
      const labelledBy = element.getAttribute("aria-labelledby");
      if (!desc.label && labelledBy) {
        desc.label = labelledBy.split(/\s+/).map(id => element.getRootNode().getElementById?.(id)?.textContent || "").join(" ");
      }
      if (["country", "state"].includes(detect.classifyDetailedField(desc))) controls.push({ ...desc, element });
    }
    return controls;
  }

  function canChooseOption(element) {
    return element instanceof HTMLElement && element.isConnected && isElementVisible(element) &&
      !element.closest('a[href],:disabled,[aria-disabled="true"],input[type=submit],input[type=image]') &&
      !element.closest('button:not([type=button])');
  }

  async function fillAriaCombobox(element, value, fieldKind, active = () => true) {
    if (!isAriaCombobox(element) || !value || !canChooseOption(element) || !active()) return false;
    const root = element.getRootNode();
    const owner = credentialForm(element);
    const widget = element.parentElement;
    const belongs = node => {
      const form = credentialForm(node);
      return (!form || form === owner) && (!node.hasAttribute("form") || (owner && node.form === owner));
    };
    // A portal outside the form must be explicitly linked. Without an ID,
    // only consider a list opened beside this trigger in its own wrapper.
    const visibleLists = () => !widget || widget.matches("body,html,form,[role=form]") ? []
      : [...widget.querySelectorAll('[role="listbox"]')].filter(isElementVisible);
    const previous = new Set(visibleLists());
    let search = null;
    const openedHere = element.getAttribute("aria-expanded") !== "true";
    if (openedHere) element.click();
    for (let attempt = 0; attempt < 12; attempt++) {
      await new Promise(resolve => setTimeout(resolve, 50));
      if (!active() || !canChooseOption(element)) return false;
      const id = element.getAttribute("aria-controls") || element.getAttribute("aria-owns");
      const lists = id ? [root.getElementById(id)].filter(isElementVisible)
        : visibleLists().filter(list => !previous.has(list));
      if (lists.length !== 1 || !belongs(lists[0]) || credentialForm(element) !== owner) continue;
      const list = lists[0];
      const options = [...list.querySelectorAll('[role="option"]')].filter(option =>
        canChooseOption(option) && belongs(option) && option.closest('[role="listbox"]') === list);
      const matches = options.filter(option => {
        const text = option.getAttribute("aria-label") || option.textContent || "";
        const code = option.getAttribute("data-value") || option.getAttribute("value") || "";
        // Match a whole label or country alias, never a partial name.
        return [text, code].some(label => label &&
          detect.matchSelectOption([{ value: "", text: label.trim() }], value, fieldKind) !== null);
      });
      if (matches.length > 1) break;
      if (!matches.length) {
        // Some lists render countries only after the user filters them.
        if (openedHere && !search && attempt >= 3 && fieldKind === "country") {
          const inputs = [...list.querySelectorAll('input[type="search"],input[role="searchbox"]')].filter(input =>
            ["text", "search"].includes(input.type) && !input.value && isFieldVisible(input) && belongs(input));
          if (inputs.length === 1) {
            search = inputs[0];
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(search, value);
            search.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
          }
        }
        continue;
      }
      matches[0].click();
      highlightFilledControl(element);
      return true;
    }
    if (search?.isConnected && search.value === value && active() && belongs(search)) {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(search, "");
      search.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
    }
    if (openedHere && active()) element.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    return false;
  }

  function fieldHints(control) {
    return [control.label, control.ariaLabel, control.placeholder, control.name, control.id]
      .join(" ").replace(/([a-z])([A-Z])/g, "$1 $2").toLowerCase().replace(/[_-]/g, " ");
  }

  function isRepeatedField(control) {
    return /\b(?:confirm(?:er|ez|ation|ar|a)?|retype|reenter|re enter|repeat|again|repetez|répétez|saisissez à nouveau|bestätigen|wiederholen|conferma|repetir)\b/u.test(fieldHints(control));
  }

  // Pair adjacent fields only when the second one explicitly repeats the address.
  // A contact, billing or recovery email is a separate recipient.
  function fillEmailOrUsername(target, value, controls) {
    const email = /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(String(value).trim());
    const index = controls.findIndex((control) => control.element === target);
    const isEmail = (control) => {
      if (!control || !["email", "text"].includes(control.type)) return false;
      if (detect.classifyDetailedField(control) === "email") return true;
      return /e[-_ ]?mail|courriel/i.test(control.name + " " + control.id);
    };
    const isConfirmation = control => isRepeatedField(control) &&
      !/\b(?:code|otp|token|password)\b/.test(fieldHints(control));
    let fields = [target];
    if (email && index >= 0 && isEmail(controls[index])) {
      const first = isConfirmation(controls[index]) ? index - 1 : index;
      const primary = controls[first];
      const repeat = controls[first + 1];
      if (isEmail(primary) && isEmail(repeat) && !isConfirmation(primary) && isConfirmation(repeat)
          && primary.element.form === repeat.element.form
          && primary.element.closest("fieldset, [role=form], dialog") === repeat.element.closest("fieldset, [role=form], dialog")) {
        fields = [primary.element, repeat.element];
      }
    }
    for (const element of fields) {
      if (!element.isConnected || !isFieldVisible(element) || element.matches(":disabled")) continue;
      setControlValue(element, value);
      highlightFilledControl(element);
    }
  }

  function acceptsEmailOrPhone(control) {
    if (!control || !["tel", "text", "email"].includes(control.type)) return false;
    return [control.label, control.ariaLabel, control.placeholder].some(prompt => {
      const text = String(prompt || "").normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();
      return /\b(?:telephone|phone|mobile|portable)\b/.test(text) &&
        /\b(?:e[\s\u2010\u2011-]?mail|courriel)\b/.test(text) && /\b(?:ou|or)\b|\//.test(text);
    });
  }

  function revealAndFillIdentity(itemId, field, entry = null) {
    if (foreign) return;
    const signup = entry?.signup;
    const request = loginRequest;
    const access = suggestionGeneration;
    const page = location.href;
    const current = () => field.isConnected && access === suggestionGeneration && page === location.href &&
      !pageExcluded && prefs.desktopIntegration && (!signup || (request === loginRequest &&
        currentField === field && signup.url === page && signup.form === credentialForm(field) &&
        !hostStatus.browser_autofill_only && isFieldVisible(field)));
    if (!current()) return;
    const command = { cmd: "reveal", itemId };
    if (signup) Object.assign(command, {usualPassword:true, accountId:entry.signupAccountId, vaultId:entry.vault_id});
    sendRuntimeMessage(command, async (item) => {
      if (!current() || !item || item.ok === false) return;
      if (signup && (item.kind !== "identity" || item.item_id !== itemId || item.autofill_only ||
          item.account_id !== entry.signupAccountId || item.vault_id !== entry.vault_id)) return;
      const record = detect.parseIdentityRecord(item);
      const form = credentialForm(field);
      const groupSelector = 'fieldset, [role="group"]';
      const group = !form && composedClosest(field, groupSelector);
      const scope = form || group || field.getRootNode();
      // Unrelated controls can all have a null form owner.
      const belongs = input => {
        if (form) return credentialForm(input) === form;
        if (!group) return input === field;
        return !credentialForm(input) && composedClosest(input, groupSelector) === group;
      };
      const controls = addressControls(scope).filter(control => belongs(control.element));
      const structured = detect.pickStructuredFields(controls);
      const comboboxQueue = [];
      const registration = isRegistrationWithHandle(field, controls);
      if (registration || detect.isPublicHandle(structured.identity.username)) {
        // Only use a deliberately saved alias, never the account identifier or email.
        const fields = Array.isArray(item.custom_fields) ? item.custom_fields : [];
        const alias = fields.find(c => c?.kind === "text" &&
          /^(pseudo|identifiant \/ pseudo|alias|handle|nickname|username|nom d['’]utilisateur)$/i.test(String(c.name || "").trim()));
        const handle = String(alias?.value || "").trim();
        const privateNames = [record["full-name"], record["given-name"], record["family-name"]];
        record.username = handle.includes("@") || privateNames.some(name => name?.toLowerCase() === handle.toLowerCase())
          ? "" : handle;
      }
      const selected = controls.find(control => control.element === field);
      // Some login fields advertise both identifiers but start in telephone mode.
      // Remove competing assignments without dropping the rest of the profile.
      if (record.email && acceptsEmailOrPhone(selected)) {
        for (const [kind, control] of Object.entries(structured.identity)) {
          if (control === selected || kind === "tel" || (kind === "country" &&
              /indicatif|dial(?:ing)? code|calling code|phone country/i.test(fieldHints(control)))) {
            delete structured.identity[kind];
          }
        }
        structured.identity.email = selected;
      } else if (selected && detect.classifyDetailedField(selected) === "email") {
        structured.identity.email = selected;
      }

      for (const [kind, desc] of Object.entries(structured.identity)) {
        if (!desc || !desc.element) continue;
        const val = record[kind];
        if (!val) continue;
        if (desc.isCombobox) {
          comboboxQueue.push({ element: desc.element, value: val, kind });
          continue;
        }
        if (kind === "email") {
          fillEmailOrUsername(desc.element, val, controls);
          continue;
        }
        setControlValue(desc.element, val, kind);
        highlightFilledControl(desc.element);
      }
      for (const task of comboboxQueue) {
        await fillAriaCombobox(task.element, task.value, task.kind, () =>
          access === suggestionGeneration && page === location.href && !pageExcluded &&
          prefs.desktopIntegration && belongs(task.element));
      }

      if (!current()) return;
      {
        const passwordInputs = collectPasswordInputsInScope(scope).filter(belongs);
        // A form made of an identifier alone (a link or a code comes by e-mail), filled from its
        // identifier field: a sign-up to offer for saving once sent. An address or a profile is not.
        const identifierOnly = Object.entries(structured.identity).every(
          ([kind, desc]) => !desc || !desc.element || kind === "email" || kind === "username",
        );
        const filledName = String(field.value || "").trim();
        passwordlessSignup =
          !hostStatus.browser_autofill_only &&
          !passwordInputs.length &&
          identifierOnly &&
          isPlausibleCapturedUsername(filledName, false) &&
          getFieldContext(field).group === "login"
            ? { username: filledName, url: location.href, at: Date.now(), form: field.form || null, field }
            : null;
        if (signup && record.password && record.email && signup.email.value === record.email) {
          const live = signupTargets(field, collectFormControls(form));
          if (live && live.email === signup.email && live.passwords.length === signup.passwords.length &&
              live.passwords.every((input, index) => input === signup.passwords[index])) {
            fillPasswordValue(live.passwords[0], record.password, { offerSave: "once-sent" });
          }
        }
      }
      filledAt = Date.now();
    });
  }

  // Resolve only the billing section beside the selected payment form.
  function belongsToPaymentScope(element, scope) {
    // An explicit form attribute overrides ancestry, including after a dynamic re-render.
    if (element.hasAttribute("form")) return !!element.form && element.form === scope;
    return (credentialForm(element) || document) === scope;
  }

  function paymentFrameOrigins(scope) {
    // Sender origins alone cannot separate two checkouts using the same payment service.
    const inside = new Set();
    const outside = new Set();
    for (const frame of queryOpen(document, "iframe[src]")) {
      try {
        const origin = new URL(frame.src).origin;
        if (belongsToPaymentScope(frame, scope)) inside.add(origin);
        else outside.add(origin);
      } catch { /* No usable frame origin. */ }
    }
    return [...inside].filter(origin => !outside.has(origin));
  }

  const deliveryLabel = /shipping|delivery|livraison|recipient|destinataire|versand|liefer|env[ií]o|spedizione|entrega|destinat[aá]rio/i;
  const billingLabel = /billing|facturation|rechnung|facturaci[oó]n|fatturazione|fatura[cç][aã]o/i;
  function paymentControls(scope = null, hostedField = null) {
    const descriptors = addressControls(scope || document).filter(({ element }) =>
      (!scope || belongsToPaymentScope(element, scope)) &&
      !element.readOnly && !element.matches(":disabled"));
    // A compact card form often labels only the country and postal code. Never
    // infer a whole address from an arbitrary form or an unrelated frame.
    const kinds = descriptors.map(desc => detect.classifyDetailedField(desc));
    const numberIndex = kinds.indexOf("cc-number");
    const hosted = hostedField instanceof HTMLIFrameElement && hostedField.isConnected &&
      belongsToPaymentScope(hostedField, scope);
    const anchor = hosted ? hostedField : descriptors[numberIndex]?.element;
    // Some checkouts use a labelled section instead of a form. Never infer
    // billing details across the entire page or from another payment section.
    const section = scope === document ? anchor?.closest('section,fieldset,[role="group"]') : scope;
    const checkout = section && window === window.top &&
      (hosted || (numberIndex >= 0 && kinds.some(kind => ["cc-exp", "cc-exp-month", "cc-csc"].includes(kind))));
    const compactBilling = checkout &&
      !kinds.some(kind => ["street-address", "address-line2", "city", "state"].includes(kind));
    const format = checkout ? [...section.querySelectorAll('legend,h2,h3,h4,[role=heading],label')].find(node =>
      /^format de l['’]adresse\s*[:*]?$/i.test(node.textContent.trim()) && isElementVisible(node) &&
      (anchor.compareDocumentPosition(node) & Node.DOCUMENT_POSITION_FOLLOWING)) : null;
    const formatGroup = format?.closest('fieldset,section,[role=group]');
    const billingKinds = new Set(["given-name", "family-name", "full-name", "street-address", "address-line2", "postal-code", "city", "state", "country"]);
    const result = [];
    for (const [index, desc] of descriptors.entries()) {
      const el = desc.element;
      const hint = [desc.autocomplete, desc.name, desc.id, desc.label, desc.placeholder, desc.ariaLabel].join(" ");
      if (deliveryLabel.test(hint) ||
          el.closest('[id*="shipping" i],[class*="shipping" i],[data-testid*="shipping" i]')) continue;
      const kind = kinds[index];
      if (detect.isPaymentFieldKind(kind)) {
        if (desc.isCombobox) continue;
        result.push({ desc, kind, payment: true });
        continue;
      }
      if (window !== window.top || desc.type === "password" || desc.type === "email" ||
          /email|e-mail|courriel|username/i.test(hint)) continue;
      let shipping = false;
      let billing = billingLabel.test(hint) || Boolean(formatGroup && el.closest('fieldset,section,[role=group]') === formatGroup &&
        (format.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING));
      for (let parent = el.parentElement; parent && parent !== document.body; parent = parent.parentElement) {
        const label = parent.querySelector(":scope > :is(legend,h2,h3,h4,[role=heading])")?.textContent || "";
        const section = [parent.id, parent.className, parent.getAttribute("aria-label"), parent.getAttribute("data-testid"), label].join(" ");
        if (deliveryLabel.test(section)) {
          shipping = true;
          break;
        }
        if (billingLabel.test(section)) billing = true;
        if (parent.tagName === "FORM") break;
      }
      if (shipping || (scope === document && !section?.contains(el))) continue;
      if (!billing && (!compactBilling || !section.contains(el) ||
          !(anchor.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING))) continue;
      const token = desc.autocomplete.split(/\s+/).pop();
      let key = token ? detect.classifyDetailedField({ ...desc, autocomplete: token }) : kind;
      if (!billingKinds.has(key)) {
        if (/address.?line.?2|address2|ligne d.adresse 2/i.test(hint)) key = "address-line2";
        else if (/postal|postcode|zip/i.test(hint)) key = "postal-code";
        else if (/city|ville/i.test(hint)) key = "city";
        else if (/country|pays/i.test(hint)) key = "country";
        else if (/billing.?name|nom complet|full name/i.test(hint)) key = "full-name";
        else if (/address|adresse|street/i.test(hint) && !/mail/i.test(hint)) key = "street-address";
      }
      if (!billing && !["given-name", "family-name", "postal-code", "country"].includes(key)) continue;
      if (billingKinds.has(key)) result.push({ desc, kind: key, payment: false, inferred: !billing });
    }
    return result.filter(entry => !entry.inferred || !result.some(other => other !== entry && other.kind === entry.kind));
  }

  let pendingPayment = null;
  let paymentGeneration = 0;
  function applyPayment({ requestId, card, billing }) {
    if (!pendingPayment || pendingPayment.id !== requestId || pendingPayment.url !== location.href ||
        Date.now() - pendingPayment.time > 5000) return false;
    const { scope, controls: original, hostedField } = pendingPayment;
    pendingPayment = null;
    const generation = ++paymentGeneration;
    const page = location.href;
    const written = new WeakSet();
    let cardFilled = false;
    const selectedKinds = new Set();
    let selecting = false;
    const access = suggestionGeneration;
    const active = () => scope.isConnected && generation === paymentGeneration && page === location.href &&
      access === suggestionGeneration && !pageExcluded && prefs.desktopIntegration &&
      (!(foreign || hostedField) || prefs.allowPaymentIframes);
    function fill(initial) {
      if (!active()) return;
      const controls = initial ? original : paymentControls(scope, hostedField).filter(control => !control.payment);
      // Country selection can replace all of the address controls.
      const priority = kind => kind === "cc-type" ? 2 : Number(kind === "country");
      controls.sort((a, b) => priority(b.kind) - priority(a.kind));
      for (const { desc, kind, payment } of controls) {
        const el = desc.element;
        if (!el.isConnected || written.has(el) || !(desc.isCombobox ? canChooseOption(el) : isFieldVisible(el)) || !belongsToPaymentScope(el, scope) ||
            !scope.contains(el.getRootNode().host || el)) continue;
        if (payment && detect.classifyDetailedField(describeElement(el)) !== kind) continue;
        if (!payment && el instanceof HTMLInputElement && el.value.trim()) continue;
        const value = payment ? detect.formatCardValueForField(desc, card, kind) : billing[kind];
        if (!value) continue;
        if (desc.isCombobox) {
          if (selecting || selectedKinds.has(kind)) continue;
          selecting = true;
          selectedKinds.add(kind);
          const attached = () => active() && belongsToPaymentScope(el, scope) && scope.contains(el);
          void fillAriaCombobox(el, value, kind, attached).then(chosen => {
            selecting = false;
            if (chosen) fill(false);
          });
          continue;
        }
        written.add(el);
        filledAt = Date.now();
        setControlValue(el, value, kind);
        if (!el.value) continue;
        highlightFilledControl(el);
        if (payment) cardFilled = true;
      }
    }
    fill(true);
    // Only re-scan for billing fields revealed by the country or street, never new card fields.
    if (Object.keys(billing).length && (scope !== document || hostedField)) {
      for (const delay of [100, 400, 850]) setTimeout(() => fill(false), delay);
    }
    return cardFilled;
  }

  function setControlValue(element, value, fieldKind = "") {
    if (!element) return;
    isProgrammaticFill = true;
    try {
      if (element instanceof HTMLSelectElement) {
        const options = [...element.options].filter(o => !o.matches(":disabled")).map((o) => ({ value: o.value, text: o.textContent || "" }));
        const matched = detect.matchSelectOption(options, value, fieldKind);
        if (matched !== null) {
          const proto = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value");
          if (proto && proto.set) proto.set.call(element, matched);
          else element.value = matched;
          element.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
          element.dispatchEvent(new Event("change", { bubbles: true, composed: true }));
          element.dispatchEvent(new Event("blur", { bubbles: true }));
        }
        return;
      }

      const strValue = String(value);
      const prevValue = element.value;
      // Login validators may read the previous model on blur, before the
      // framework has committed the input event. Leave focus to the browser.
      const simulateFocus = fieldKind !== "current-password";
      if (simulateFocus) {
        element.dispatchEvent(new FocusEvent("focus", { bubbles: false }));
        element.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
      }

      const proto = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value");
      if (proto && proto.set) proto.set.call(element, strValue);
      else element.value = strValue;

      // Ensure React's internal value tracker observes the change even on controlled inputs.
      const tracker = element._valueTracker;
      if (tracker && typeof tracker.setValue === "function") {
        tracker.setValue(prevValue === strValue ? "" : prevValue);
      }

      try {
        element.dispatchEvent(
          new InputEvent("input", {
            bubbles: true,
            composed: true,
            cancelable: false,
            inputType: "insertText",
            data: element.type === "password" ? null : strValue,
          }),
        );
      } catch {
        element.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
      }
      element.dispatchEvent(new Event("change", { bubbles: true, composed: true }));
      if (simulateFocus) {
        element.dispatchEvent(new FocusEvent("blur", { bubbles: false }));
        element.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
      }
    } finally {
      isProgrammaticFill = false;
    }
  }

  let activeSaveCandidate = null;
  /** @type {{ itemId: string, host: string, at: number } | null} */
  let lastFilledLogin = null;

  function cleanLoginUrl(rawUrl) {
    try {
      const parsed = new URL(rawUrl || location.href);
      return parsed.origin;
    } catch {
      return String(rawUrl || location.href || "");
    }
  }

  const loginErrorSelector = '[role="alert"], [aria-live="assertive"], [aria-invalid="true"], [data-testid*="error" i], .error, [class*="error" i]';

  function hasCodeError(field) {
    if (field.getAttribute("aria-invalid") === "true") return true;
    // The rejection may be a sibling of the form. Keep it separate from
    // password failures so we don't discard a successful first step.
    const rejected = /(?:code|otp|código|codice|pin).{0,40}(?:invalide?|incorrect|erron|expir|wrong|ungültig|abgelaufen|falsch|inválido|incorrecto|incorreto|scaduto|non valido)|(?:invalid|incorrect|wrong|expired|ungültiger|falscher).{0,30}(?:code|otp|pin)/i;
    return [...document.querySelectorAll(loginErrorSelector)].some(el =>
      isElementVisible(el) && rejected.test((el.textContent || "").slice(0, 320)));
  }

  function hasVisibleLoginError(submittedUrl = "") {
    const errorPattern =
      /(mot de passe.*(incorrect|erron[eé]|invalide|faux)|pas le bon mot de passe|mot de passe (?:que vous avez saisi )?n['’]est pas (?:correct|valide)|incorrect password|wrong password|invalid password|password (?:is incorrect|isn['’]t correct)|invalid credentials|identifiant.*incorrect|couldn['’]t sign you in|[eé]chec de connexion|password you['’]?ve entered is incorrect|bad credentials|authentication failed)/i;
    const alerts = document.querySelectorAll(loginErrorSelector);
    for (const el of alerts) {
      if (!(el instanceof HTMLElement) || !isElementVisible(el)) continue;
      if (el.getAttribute("aria-invalid") === "true" && el instanceof HTMLInputElement) {
        if (el.type === "password") return true;
      }
      const txt = (el.textContent || "").trim();
      if (txt && txt.length <= 320 && errorPattern.test(txt)) return true;
    }
    const pwInputs = [...document.querySelectorAll('input[type="password"]')].filter(isFieldVisible);
    for (const pw of pwInputs) {
      const box = pw.closest('form, [role="dialog"]') || pw.parentElement?.parentElement;
      if (box instanceof HTMLElement) {
        const txt = (box.innerText || "").slice(0, 1200);
        if (errorPattern.test(txt)) return true;
      }
    }
    // If we stayed on the exact same login URL and the site wiped the visible password field,
    // treat it as a rejected login attempt rather than prompting to save.
    if (
      submittedUrl &&
      location.href === submittedUrl &&
      pwInputs.length === 1 &&
      pwInputs[0].value.length === 0
    ) {
      return true;
    }
    return false;
  }

  function matchProfileHeadingToEntry(matches) {
    if (!Array.isArray(matches) || !matches.length) return null;
    return detect.matchDisplayedIdentityToEntry(matches, collectDisplayedIdentityTexts(currentField));
  }

  // A redirect or a slow response can report rejection after the submit timer.
  let saveErrorFrame = 0;
  const saveErrorObserver = new MutationObserver(records => {
    if (saveErrorFrame || !activeSaveCandidate?.submitted || saveOffer?.saving) return;
    // Ignore unrelated animations on the signed-in page.
    const relevant = records.some(record => {
      const node = record.target instanceof Element ? record.target : record.target.parentElement;
      return node?.closest(loginErrorSelector + ', form, [role="dialog"]') ||
        (record.type === "attributes" && node?.querySelector(loginErrorSelector + ', input[type="password"]')) ||
        [...record.addedNodes].some(child => child instanceof Element &&
          (child.matches(loginErrorSelector) || child.querySelector(loginErrorSelector + ', input[type="password"]')));
    });
    if (!relevant) return;
    saveErrorFrame = requestAnimationFrame(() => {
      saveErrorFrame = 0;
      if (activeSaveCandidate?.submitted && !saveOffer?.saving && hasVisibleLoginError()) {
        dismissSaveFloatingBanner();
      }
    });
  });

  function newPendingId() {
    return Array.from(crypto.getRandomValues(new Uint32Array(4)), word => word.toString(16)).join("-");
  }

  function dismissSaveFloatingBanner(clearPending = true) {
    const pendingId = lastTypedSaveCandidate?.pendingId || activeSaveCandidate?.pendingId;
    saveErrorObserver.disconnect();
    cancelAnimationFrame(saveErrorFrame);
    saveErrorFrame = 0;
    clearTimeout(saveExpiryTimer);
    if (savePort) {
      try { savePort.postMessage({type:"close"}); } catch {}
    }
    saveOffer = null;
    activeSaveCandidate = null;
    bannerHost.style.top = "14px";
    if (clearPending) {
      submitSequence++;
      clearTimeout(samePagePromptTimer);
      destination = null;
      lastTypedSaveCandidate = null;
    }
    if (!otpQrBannerActive && !recoveryCard) {
      bannerShadow.replaceChildren();
      if (bannerHost.isConnected) bannerHost.remove();
    }
    if (clearPending) {
      sendRuntimeMessage({ cmd: "clear-pending-save", pendingId });
    }
  }

  // Status messages must not replace a pending save or OTP confirmation.
  const noticeHost = document.createElement("div");
  noticeHost.style.cssText =
    "all:initial;position:fixed;bottom:22px;left:50%;transform:translateX(-50%);z-index:2147483647;pointer-events:none;";
  const noticeShadow = noticeHost.attachShadow({ mode: "closed" });

  function showSaveToast(message) {
    const dark = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
    const toast = document.createElement("div");
    toast.setAttribute("role", "status");
    toast.style.cssText = [
      "display:flex;align-items:center;gap:10px",
      "box-sizing:border-box;max-width:min(386px, calc(100vw - 24px));overflow-wrap:anywhere",
      `background:${dark ? "#253550" : "#ffffff"}`,
      `color:${dark ? "#f5f5f7" : "#1d1d1f"}`,
      "border:1px solid rgba(26,109,255,0.45);border-radius:16px",
      "padding:13px 16px",
      "font:500 13px/1.4 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif",
      "box-shadow:0 10px 28px rgba(0,0,0,0.14)",
    ].join(";");
    toast.append(vaultMark(22, "LocalVault"), document.createTextNode(message));
    noticeShadow.replaceChildren(toast);
    if (!noticeHost.isConnected) document.documentElement.append(noticeHost);
    setTimeout(() => {
      if (noticeShadow.firstChild === toast) {
        noticeShadow.replaceChildren();
        noticeHost.remove();
      }
    }, 2400);
  }

  function checkPendingSaveForTab(attempt = 0) {
    if (foreign || !prefs.showSaveBanner || hostStatus.browser_autofill_only) return;
    // A late startup status must not replay this document's own submission before navigation.
    if (!attempt && lastTypedSaveCandidate?.submitted) return;
    const sequence = submitSequence;
    sendRuntimeMessage({ cmd: "get-pending-save", forPrompt:true }, (res) => {
      if (sequence !== submitSequence || activeSaveCandidate) return;
      const pending = res && res.pending;
      if (pending?.password || pending?.redirected) return maybePromptSaveOrUpdate(pending, attempt);
      // A very fast navigation may run before the previous document's pagehide message.
      if (!attempt && !res?.locked && ["myaccount.google.com", "mail.google.com"].includes(location.hostname)) {
        setTimeout(() => {
          if (sequence === submitSequence && !activeSaveCandidate) checkPendingSaveForTab(1);
        }, 500);
      }
    });
  }

  function maybePromptSaveOrUpdate(candidate, attempt = 0) {
    if (foreign || !candidate || hostStatus.browser_autofill_only) return;
    if (!candidate.password && !candidate.redirected && !(candidate.passwordless && candidate.username)) return;
    if (setupInProgress()) return;
    const targetUrl = candidate.url || location.href;
    if (pageExcluded || !prefs.showSaveBanner || !prefs.desktopIntegration) return;
    if (saveOffer?.saving) return;
    if (saveOffer && (savePort || bannerHost.isConnected) &&
        activeSaveCandidate?.url === targetUrl && activeSaveCandidate.username === candidate.username &&
        activeSaveCandidate.password === candidate.password && !candidate.submitted) return;
    if (saveOffer?.inline && !otpQrBannerActive) bannerHost.remove();
    saveOffer = null;
    activeSaveCandidate = candidate;
    saveErrorObserver.disconnect();
    if (candidate.submitted) {
      if (hasVisibleLoginError()) return dismissSaveFloatingBanner();
      if (document.body) {
        saveErrorObserver.observe(document.body, {
          subtree: true, childList: true, characterData: true,
          attributeFilter: ["aria-invalid", "hidden", "class", "style"],
        });
      }
    }
    clearTimeout(saveExpiryTimer);
    if (!candidate.submitted || candidate.expiresAt) {
      const expiresAt = candidate.expiresAt || Date.now() + 180_000;
      saveExpiryTimer = setTimeout(() => {
        if (candidate === activeSaveCandidate && (!candidate.submitted || candidate.expiresAt)) dismissSaveFloatingBanner();
      }, Math.max(0, expiresAt - Date.now()));
    }

    sendRuntimeMessage({
      cmd: "matches", url: targetUrl, continuationId: candidate.redirected ? candidate.pendingId : undefined,
      includeLoginEmail: Boolean(candidate.username?.includes("@")),
      saveCheckUsername: candidate.username, saveCheckPassword: candidate.password,
    }, (matchRes) => {
      if (candidate !== activeSaveCandidate) return;
      // Locked (the extension or LocalVault), not connected, or accounts still opening: what is
      // saved cannot be seen, so nothing is offered rather than a login that may already exist.
      // One locked account among others is different: the open ones are read, the offer is made
      // and says which account could not be checked.
      const lockedAccounts = Array.isArray(matchRes?.locked_accounts) ? matchRes.locked_accounts : [];
      if (
        !matchRes || matchRes.ok === false ||
        matchRes.excludedLoginExists ||
        !Array.isArray(matchRes.matches) ||
        matchRes.locked ||
        matchRes.browser_locked ||
        matchRes.accounts_opening === true
      ) {
        dismissSaveFloatingBanner(false);
        if (candidate.submitted && matchRes?.accounts_opening && attempt < 10) {
          const sequence = submitSequence;
          setTimeout(() => {
            if (sequence === submitSequence && !activeSaveCandidate) checkPendingSaveForTab(attempt + 1);
          }, 500);
        }
        return;
      }
      const currentHost = location.hostname.toLowerCase().replace(/^www\./, "");
      if (candidate.password || candidate.redirected) {
        const matchedId = matchRes.saveCheck?.matchedId;
        if (matchedId) {
          lastFilledLogin = {itemId:matchedId, host:currentHost, at:Date.now()};
          sendRuntimeMessage({cmd:"record-item-usage", itemId:matchedId, url:location.href});
        }
        if (matchedId || !matchRes.saveCheck?.complete) return dismissSaveFloatingBanner();
      }
      const lockedNote = lockedAccounts.length
        ? `${lockedAccounts.length > 1 ? "Les comptes" : "Le compte"} ${lockedAccounts.map((name) => `« ${name} »`).join(", ")} ${lockedAccounts.length > 1 ? "sont verrouillés" : "est verrouillé"} : LocalVault ne peut pas vérifier si cet identifiant y existe déjà.`
        : "";
      const allMatches = matchRes.matches;

      sendRuntimeMessage({ cmd: "vaults" }, (vaultRes) => {
        if (candidate !== activeSaveCandidate) return;
        const rawVaults = vaultRes && Array.isArray(vaultRes.vaults) ? vaultRes.vaults : [];
        const hasVaultMetadata = rawVaults.length > 0;
        const vaults = rawVaults.filter(writableSaveVault);
        const writableVaultIds = new Set(vaults.map((v) => v.id));
        if (hasVaultMetadata && writableVaultIds.size === 0) {
          dismissSaveFloatingBanner(true);
          return;
        }
        const writableMatches = allMatches.filter(
          (m) =>
            !m.autofill_only &&
            (!hasVaultMetadata || !m.vault_id || writableVaultIds.has(m.vault_id)),
        );

        const username = (candidate.username || "").trim().toLowerCase();
        const exactMatch = username && writableMatches.find(
          m => m.username && m.username.trim().toLowerCase() === username,
        );
        const emailMatches = username ? writableMatches.filter(m => m.login_email?.trim().toLowerCase() === username) : [];

        const recentFilled =
          !candidate.username &&
          lastFilledLogin &&
          Date.now() - lastFilledLogin.at < 10 * 60_000 &&
          (!lastFilledLogin.host || lastFilledLogin.host === currentHost)
            ? writableMatches.find((m) => m.id === lastFilledLogin.itemId) || null
            : null;

        const inferredMatch =
          exactMatch ||
          (emailMatches.length === 1 ? emailMatches[0] : null) ||
          recentFilled ||
          (!candidate.username && !candidate.redirected ? matchProfileHeadingToEntry(writableMatches) : null) ||
          (!candidate.username && writableMatches.length === 1 ? writableMatches[0] : null);

        // A sign-up without password: new unless this site already has that identifier.
        if (candidate.passwordless) {
          if (exactMatch || emailMatches.length) dismissSaveFloatingBanner(true);
          // Never an update: it would write an empty password over the one of an existing entry.
          else showSaveFloatingBanner(candidate, null, vaults, [], lockedNote, vaultRes?.can_create_vault);
          return;
        }

        showSaveFloatingBanner(candidate, inferredMatch, vaults, writableMatches, lockedNote, vaultRes?.can_create_vault);
      });
    });
  }

  // A port exists only while Chrome's real toolbar popup is attached to this tab.
  // Never publish the model via window.postMessage or the page DOM.
  let savePort = null;
  let saveOffer = null;
  let saveExpiryTimer;
  let destination = null;
  let saveSequence = 0;
  let submitSequence = 0;
  const sourceFields = new WeakMap();

  function selectedDestination(candidate) {
    if (!destination || destination.origin !== cleanLoginUrl(candidate.url)) return "";
    const field = sourceFields.get(candidate);
    if (destination.field && field && destination.field !== field &&
        (!field.form || field.form !== destination.field.form)) return "";
    if (destination.username && candidate.username && destination.username !== candidate.username) return "";
    candidate.vaultAccountId = destination.accountId;
    return destination.vaultId;
  }

  // A single-page app can repurpose the same masked input for a service key.
  // In that case the draft still belongs to the original password.
  function draftPassword(offer) {
    const { candidate } = offer.model;
    const field = sourceFields.get(candidate);
    return !offer.submitted && field?.isConnected && !isApiInput(field) ? field.value : candidate.password;
  }

  function postOffer() {
    if (!savePort || !saveOffer || saveOffer.saving || setupInProgress()) return false;
    try {
      saveOffer.model.candidate.password = draftPassword(saveOffer);
      savePort.postMessage({type:"offer", id:saveOffer.id, model:saveOffer.model});
      saveOffer.presented = true;
      if (bannerShadow.firstChild === saveOffer.inline) bannerHost.remove();
      return true;
    } catch {
      savePort = null;
      return false;
    }
  }

  if (window === window.top) ext.runtime.onConnect?.addListener((port) => {
    if (port.name !== "lv-save-view" || port.sender?.id !== ext.runtime.id ||
        port.sender.url !== ext.runtime.getURL("popup.html")) return;
    savePort = port;
    port.onDisconnect.addListener(() => {
      if (port !== savePort) return;
      savePort = null;
      if (saveOffer?.presented && !saveOffer.saving) showInlineSave(saveOffer);
    });
    port.onMessage.addListener((event) => {
      if (port === savePort && saveOffer && event.id === saveOffer.id) handleSaveEvent(saveOffer, event);
    });
    if (!postOffer()) port.postMessage({type:"ready", suppressDraft: setupInProgress()});
  });

  const writableSaveVault = vault => vault?.id && !vault.autofill_only && vault.role !== "readonly";

  // Only metadata crosses this channel. Keep the editor mounted while the list changes.
  async function refreshSaveVaults(offer, create) {
    if (offer.saving || offer.creating || (!create && offer.refreshing)) return;
    const {model} = offer;
    const revision = offer.catalogRevision = (offer.catalogRevision || 0) + 1;
    offer.refreshing = true;
    let created;
    if (create) {
      offer.creating = model.creating = true;
      const anchor = model.vaults.find(v => v.id === create.vaultId && v.account_id === create.accountId);
      if (model.canCreateVault && anchor) {
        created = await sendRuntimeMessageAsync({cmd:"create_save_vault", title:create.name,
          accountId:anchor.account_id, vaultId:anchor.id});
      }
    }
    if (offer !== saveOffer) return;
    const catalog = await sendRuntimeMessageAsync({cmd:"save_vaults"});
    if (offer !== saveOffer || revision !== offer.catalogRevision) return;
    offer.refreshing = offer.creating = model.creating = false;
    if (offer.saving) return;
    const available = catalog?.ok && !catalog.locked && !catalog.browser_locked && Array.isArray(catalog.vaults);
    model.vaults = available ? catalog.vaults.filter(writableSaveVault) : [];
    model.canCreateVault = Boolean(available && catalog.can_create_vault);
    const selected = create && created?.ok && created.account_id === create.accountId &&
      model.vaults.find(v => v.id === created.vault_id && v.account_id === create.accountId);
    if (selected) handleSaveEvent(offer, {type:"choose", vaultId:selected.id, accountId:selected.account_id});
    const update = {type:"destinations", id:offer.id, vaults:model.vaults, canCreateVault:model.canCreateVault,
      createdId:selected?.id, createFailed:Boolean(create && !selected)};
    if (savePort) {
      try { savePort.postMessage(update); } catch { /* Disconnect restores the updated inline offer. */ }
    } else {
      offer.inline?.updateVaults(update);
    }
  }

  function handleSaveEvent(offer, event) {
    if (offer !== saveOffer || offer.saving) return;
    const { candidate, vaults } = offer.model;
    if (event.type === "dismiss") return dismissSaveFloatingBanner();
    if (event.type === "refresh-vaults") return refreshSaveVaults(offer);
    if (event.type === "create-vault") return refreshSaveVaults(offer, event);
    if (offer.creating) return;
    if (event.type === "choose") {
      const vault = vaults.find(v => v.id === event.vaultId && (!event.accountId || v.account_id === event.accountId));
      if (!vault) return;
      destination = { vaultId:vault.id, accountId:vault.account_id, username:candidate.username, origin:cleanLoginUrl(candidate.url),
        field:sourceFields.get(candidate) };
      candidate.vaultId = vault.id;
      candidate.vaultAccountId = vault.account_id;
      sendRuntimeMessage({cmd:"choose-save-vault", vaultId:vault.id, vaultAccountId:vault.account_id, pendingId:candidate.pendingId});
      return;
    }
    if (event.type !== "save") return;
    if (offer.submitted && hasVisibleLoginError()) return dismissSaveFloatingBanner();
    const payload = event.payload;
    if (payload.vaultId && !vaults.some(v => v.id === payload.vaultId &&
        (!payload.vaultAccountId || v.account_id === payload.vaultAccountId))) return;
    if (!payload.itemId && !payload.vaultId && offer.model.canCreateVault !== undefined) return;
    const password = payload.password ?? draftPassword(offer);
    if (!password && !candidate.passwordless && !candidate.redirected) return;
    offer.saving = true;
    const continuationId = candidate.redirected ? candidate.pendingId : undefined;
    sendRuntimeMessage({...payload, cmd:"save", url:cleanLoginUrl(candidate.url), password, continuationId, savePendingId:candidate.pendingId}, (res) => {
      if (saveOffer !== offer) return;
      if (!res || res.ok === false) {
        offer.saving = false;
        if (!savePort && offer.presented) showInlineSave(offer);
        showSaveToast(res?.error || "Impossible d'enregistrer dans LocalVault.");
        return;
      }
      dismissSaveFloatingBanner();
      showSaveToast(event.success);
    });
  }

  function showInlineSave(offer) {
    if (offer !== saveOffer || offer.saving || setupInProgress() || savePort || pageExcluded) return;
    const card = LocalVaultSavePrompt(offer.model, event => handleSaveEvent(offer, event));
    offer.inline = card;
    bannerShadow.replaceChildren(card);
    bannerHost.style.top = "0";
    if (!bannerHost.isConnected) document.documentElement.append(bannerHost);
    if (!matchMedia("(prefers-reduced-motion: reduce)").matches) {
      card.animate([{transform:"translateY(-100%)"}, {transform:"translateY(0)"}], {duration:185,easing:"ease-out"});
    }
  }

  function showSaveFloatingBanner(candidate, existingItem, vaults = [], domainMatches = [], note = "", canCreateVault) {
    if (setupInProgress()) return;
    const vaultId = selectedDestination(candidate) || candidate.vaultId;
    if (vaultId && !vaults.some(v => v.id === vaultId &&
        (!candidate.vaultAccountId || v.account_id === candidate.vaultAccountId))) {
      // A locked or removed destination must never turn into a save to a different vault.
      dismissSaveFloatingBanner(false);
      return;
    }
    candidate.vaultId = vaultId;
    const hostname = new URL(candidate.url).hostname;
    const offer = saveOffer = {
      id: ++saveSequence,
      submitted: Boolean(candidate.submitted),
      model: {
        candidate, existingItem, vaults, note, canCreateVault,
        domainMatches: domainMatches.slice().sort(detect.compareFavoritesFirstAlphabetically),
        title: detect.inferBrandTitleFromUrl(candidate.url) || candidate.title || "Connexion",
        brand: globalThis.LocalVaultBrandIcon.forHost(hostname),
        siteIcon: document.querySelector('link[rel~="icon"]')?.href,
      },
    };
    closePopup();
    closeQuickSignIn(false);
    if (postOffer()) return;
    const fallback = () => {
      if (!offer.presented) showInlineSave(offer);
    };
    sendRuntimeMessage({cmd:"open-save-popup"}, res => {
      if (res?.ok) setTimeout(fallback, 800);
      else fallback();
    });
  }


  // --- 2FA QR Code automatic detection & linking (top frame only) ---
  const scannedQrNodes = new WeakMap();
  const handledOtpSecrets = new Set();
  let lastLinkedItemId = null;
  let lastLinkedAt = 0;
  let linkedDestination = null;
  /** @type {{ itemId: string, at: number, inFlight: boolean, fallbackCode: string } | null} */
  let pendingOtpConfirmation = null;
  let otpConfirmTimer = null;
  let qrScanTimer = null;
  let recoveryScanTimer = null;
  let qrScanBusy = false;
  let qrDetectorPromise = null;

  function getQrDetector() {
    if (qrDetectorPromise) return qrDetectorPromise;
    if (typeof globalThis.BarcodeDetector !== "function") {
      qrDetectorPromise = Promise.resolve(null);
      return qrDetectorPromise;
    }
    qrDetectorPromise = (async () => {
      try {
        if (typeof globalThis.BarcodeDetector.getSupportedFormats === "function") {
          const formats = await globalThis.BarcodeDetector.getSupportedFormats();
          if (!formats.includes("qr_code")) return null;
        }
        return new globalThis.BarcodeDetector({ formats: ["qr_code"] });
      } catch {
        return null;
      }
    })();
    return qrDetectorPromise;
  }

  function decodeQrWithCanvas(source, srcWidth, srcHeight, cropRect = null) {
    if (typeof globalThis.jsQR !== "function") return null;
    try {
      const sx = cropRect ? Math.max(0, Math.floor(cropRect.x)) : 0;
      const sy = cropRect ? Math.max(0, Math.floor(cropRect.y)) : 0;
      const sw = cropRect ? Math.max(1, Math.min(srcWidth - sx, Math.ceil(cropRect.width))) : srcWidth;
      const sh = cropRect ? Math.max(1, Math.min(srcHeight - sy, Math.ceil(cropRect.height))) : srcHeight;
      if (sw < 32 || sh < 32) return null;
      const maxSide = 640;
      const scale = Math.min(1, maxSide / Math.max(sw, sh));
      const w = Math.max(1, Math.round(sw * scale));
      const h = Math.max(1, Math.round(sh * scale));
      const canvas = document.createElement("canvas");
      canvas.width = w;
      canvas.height = h;
      const ctx = canvas.getContext("2d", { willReadFrequently: true });
      if (!ctx) return null;
      ctx.fillStyle = "#ffffff";
      ctx.fillRect(0, 0, w, h);
      ctx.drawImage(source, sx, sy, sw, sh, 0, 0, w, h);
      const imageData = ctx.getImageData(0, 0, w, h);
      const decoded = globalThis.jsQR(imageData.data, w, h, { inversionAttempts: "attemptBoth" });
      if (!decoded || !decoded.data) return null;
      return detect.parseOtpAuthUri(decoded.data);
    } catch {
      return null;
    }
  }

  function loadImageUrl(url) {
    return new Promise((resolve) => {
      const img = new Image();
      img.onload = () => resolve(img);
      img.onerror = () => resolve(null);
      img.src = url;
    });
  }

  async function rasterizeSvgElement(svgEl, rect) {
    try {
      const cloned = svgEl.cloneNode(true);
      if (!(cloned instanceof SVGElement)) return null;
      if (!cloned.getAttribute("xmlns")) cloned.setAttribute("xmlns", "http://www.w3.org/2000/svg");
      const width = Math.max(220, Math.round(rect.width || 240));
      const height = Math.max(220, Math.round(rect.height || 240));
      cloned.setAttribute("width", String(width));
      cloned.setAttribute("height", String(height));
      const computedColor = window.getComputedStyle(svgEl).color || "#000000";
      cloned.style.color = computedColor === "rgba(0, 0, 0, 0)" ? "#000000" : computedColor;
      cloned.style.background = "#ffffff";
      const bgRect = document.createElementNS("http://www.w3.org/2000/svg", "rect");
      bgRect.setAttribute("x", "0");
      bgRect.setAttribute("y", "0");
      bgRect.setAttribute("width", "100%");
      bgRect.setAttribute("height", "100%");
      bgRect.setAttribute("fill", "#ffffff");
      cloned.insertBefore(bgRect, cloned.firstChild);
      const xml = new XMLSerializer().serializeToString(cloned);
      const dataUrl = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(xml)}`;
      const loaded = await loadImageUrl(dataUrl);
      if (loaded) return loaded;
      const blob = new Blob([xml], { type: "image/svg+xml;charset=utf-8" });
      const blobUrl = URL.createObjectURL(blob);
      const fallbackImg = await loadImageUrl(blobUrl);
      URL.revokeObjectURL(blobUrl);
      return fallbackImg;
    } catch {
      return null;
    }
  }

  async function decodeQrFromImageSource(source, width, height, cropRect = null) {
    const detector = await getQrDetector();
    if (detector && !cropRect) {
      try {
        const codes = await detector.detect(source);
        for (const item of codes) {
          const parsed = detect.parseOtpAuthUri(item?.rawValue || "");
          if (parsed) return parsed;
        }
      } catch {
        /* Fallback to jsQR */
      }
    }
    return decodeQrWithCanvas(source, width, height, cropRect);
  }

  async function decodeQrFromElement(el, rect) {
    if (el instanceof HTMLImageElement) {
      if (!el.complete || el.naturalWidth < 60 || el.naturalHeight < 60) return null;
      return decodeQrFromImageSource(el, el.naturalWidth, el.naturalHeight);
    }
    if (el instanceof HTMLCanvasElement) {
      if (el.width < 60 || el.height < 60) return null;
      return decodeQrFromImageSource(el, el.width, el.height);
    }
    if (el instanceof SVGElement) {
      const img = await rasterizeSvgElement(el, rect);
      if (!img) return null;
      return decodeQrFromImageSource(img, img.naturalWidth || rect.width, img.naturalHeight || rect.height);
    }
    return null;
  }

  async function decodeQrFromTabCapture(candidateRects) {
    const capture = await new Promise((resolve) => {
      sendRuntimeMessage({ cmd: "capture-tab-qr" }, (res) => resolve(res));
    });
    if (!capture || !capture.ok || !capture.dataUrl) return null;
    const img = await loadImageUrl(capture.dataUrl);
    if (!img || !img.naturalWidth || !img.naturalHeight) return null;

    const scaleX = img.naturalWidth / Math.max(1, window.innerWidth);
    const scaleY = img.naturalHeight / Math.max(1, window.innerHeight);

    for (const rect of candidateRects) {
      const pad = 16;
      const crop = {
        x: Math.max(0, (rect.left - pad) * scaleX),
        y: Math.max(0, (rect.top - pad) * scaleY),
        width: (rect.width + pad * 2) * scaleX,
        height: (rect.height + pad * 2) * scaleY,
      };
      const parsed = await decodeQrFromImageSource(img, img.naturalWidth, img.naturalHeight, crop);
      if (parsed) return parsed;
    }
    return decodeQrFromImageSource(img, img.naturalWidth, img.naturalHeight);
  }

  function qrElementSignature(el, rect) {
    if (el instanceof HTMLImageElement) return `img:${el.currentSrc || el.src}:${el.naturalWidth}x${el.naturalHeight}`;
    if (el instanceof HTMLCanvasElement) return `canvas:${el.width}x${el.height}`;
    return `svg:${Math.round(rect.width)}x${Math.round(rect.height)}:${el.childElementCount}`;
  }

  function hasOtpSetupOnPage() {
    const pageText = (document.body?.innerText || "").slice(0, 6000);
    let hasQrCandidate = false;
    for (const el of document.querySelectorAll("img, canvas, svg")) {
      const rect = el.getBoundingClientRect();
      if (detect.isQrCandidateRect(rect.width, rect.height) && rect.bottom > 0 && rect.top < window.innerHeight * 2) {
        hasQrCandidate = true;
        break;
      }
    }
    return detect.isOtpSetupContext(pageText, hasQrCandidate);
  }

  function scanManualTotpFromPage() {
    if (foreign || pageExcluded || !prefs.desktopIntegration) return null;
    const pageText = (document.body?.innerText || "").slice(0, 8000);
    if (!detect.isOtpSetupContext(pageText, false)) return null;
    const candidates = [];
    for (const link of document.querySelectorAll('a[href^="otpauth://"]')) {
      const href = link.getAttribute("href");
      if (href) candidates.push(href);
    }
    for (const node of document.querySelectorAll("code, pre, samp, kbd, input[readonly], textarea[readonly], [data-secret], [class*='mono' i], [class*='secret' i], [class*='key' i]")) {
      const raw =
        node instanceof HTMLInputElement || node instanceof HTMLTextAreaElement
          ? node.value
          : node.textContent || "";
      const cleaned = raw.trim();
      if (cleaned.length >= 16 && cleaned.length <= 260) {
        candidates.push(cleaned);
      }
    }
    // Also inspect short visible text blocks immediately following a "Clé manuelle" / "Setup key" hint
    const lines = pageText.split(/\n+/).map((l) => l.trim()).filter(Boolean);
    for (let i = 0; i < lines.length; i += 1) {
      if (/(cl[ée] manuelle|manual key|setup key|secret key|cl[ée] secr[èe]te)/i.test(lines[i])) {
        if (lines[i + 1]) candidates.push(lines[i + 1]);
        if (lines[i + 1] && lines[i + 2]) candidates.push(`${lines[i + 1]}${lines[i + 2]}`);
      }
    }
    return detect.extractManualTotpFromCandidates(candidates, {
      pageText,
      issuer: location.hostname.replace(/^www\./, ""),
      account: "",
    });
  }

  async function scanPageForOtpQr({ force = false, allowCapture = false } = {}) {
    if (foreign || pageExcluded || !prefs.desktopIntegration) return null;
    if (qrScanBusy && !force) return null;
    qrScanBusy = true;
    try {
      const nodes = document.querySelectorAll("img, canvas, svg");
      const captureRects = [];
      let checked = 0;

      for (const el of nodes) {
        if (checked >= 24) break;
        const rect = el.getBoundingClientRect();
        if (!detect.isQrCandidateRect(rect.width, rect.height)) continue;
        if (rect.bottom <= 0 || rect.top >= window.innerHeight || rect.right <= 0 || rect.left >= window.innerWidth) continue;
        if (el.checkVisibility && !el.checkVisibility({ opacityProperty: true, visibilityProperty: true })) continue;

        const sig = qrElementSignature(el, rect);
        if (!force && scannedQrNodes.get(el) === sig) continue;
        scannedQrNodes.set(el, sig);
        checked += 1;

        const otp = await decodeQrFromElement(el, rect);
        if (otp) return otp;

        captureRects.push(rect);
      }

      if (allowCapture && (captureRects.length > 0 || force)) {
        const capturedOtp = await decodeQrFromTabCapture(captureRects);
        if (capturedOtp) return capturedOtp;
      }

      // Only a decoded QR may trigger the automatic banner. Text belongs to the explicit scan.
      return null;
    } finally {
      qrScanBusy = false;
    }
  }

  function scheduleQrScan() {
    if (foreign || pageExcluded || !prefs.desktopIntegration || prefs.showSaveBanner === false) return;
    if (qrScanTimer) clearTimeout(qrScanTimer);
    qrScanTimer = setTimeout(async () => {
      qrScanTimer = null;
      const controls = collectFormControls(document);
      const hasTotpField = controls.some((c) => {
        const k = detect.classifyDetailedField(c);
        return k === "totp" || k === "totp-digit";
      });
      const otp = await scanPageForOtpQr({ force: false, allowCapture: hasTotpField });
      if (!otp || handledOtpSecrets.has(otp.secret)) return;
      await presentOtpQrBanner(otp);
    }, 450);
  }

  async function presentOtpQrBanner(otp) {
    const [matchRes, vaultRes, pendingRes] = await Promise.all([
      new Promise((resolve) => {
        sendRuntimeMessage({ cmd: "matches", url: location.href }, (res) => resolve(res));
      }),
      new Promise((resolve) => {
        sendRuntimeMessage({ cmd: "vaults" }, (res) => resolve(res));
      }),
      new Promise((resolve) => {
        sendRuntimeMessage({ cmd: "get-pending-save" }, (res) => resolve(res));
      }),
    ]);
    if (!matchRes || matchRes.ok === false || matchRes.offline || matchRes.locked) return;

    const rawVaults = vaultRes && Array.isArray(vaultRes.vaults) ? vaultRes.vaults : [];
    const writableVaults = rawVaults.filter((v) => !v.autofill_only && v.role !== "readonly");

    const currentHost = location.hostname.toLowerCase().replace(/^www\./, "");
    let pendingSave = pendingRes && pendingRes.pending && pendingRes.pending.password ? pendingRes.pending : null;
    if (
      !pendingSave &&
      lastTypedSaveCandidate &&
      lastTypedSaveCandidate.password &&
      Date.now() - lastTypedSaveCandidate.capturedAt < 10 * 60_000
    ) {
      let candHost = "";
      try {
        candHost = new URL(lastTypedSaveCandidate.url || location.href).hostname.toLowerCase().replace(/^www\./, "");
      } catch {
        candHost = currentHost;
      }
      if (!candHost || candHost === currentHost) {
        pendingSave = lastTypedSaveCandidate;
      }
    }

    const seen = new Set();
    const accounts = [];
    const pushItem = (item, fromDomainMatch) => {
      if (!item || !item.id || seen.has(item.id)) return;
      if (item.kind && item.kind !== "login") return;
      seen.add(item.id);
      accounts.push({ ...item, _fromDomainMatch: fromDomainMatch });
    };

    if (Array.isArray(matchRes.matches)) {
      for (const item of matchRes.matches) pushItem(item, true);
    }
    const hasDomainMatch = accounts.length > 0;

    // Also search issuer-related accounts (e.g. Meta Accounts Center configuring Instagram/Threads)
    const issuerQuery = (otp.issuer || "").trim();
    const accountQuery = (otp.account || "").trim();
    if (issuerQuery) {
      const issuerRes = await new Promise((resolve) => {
        sendRuntimeMessage({ cmd: "search", query: issuerQuery }, (res) => resolve(res));
      });
      if (issuerRes && Array.isArray(issuerRes.items)) {
        for (const item of issuerRes.items.slice(0, 8)) pushItem(item, false);
      }
    }
    if (!accounts.length && accountQuery) {
      const accRes = await new Promise((resolve) => {
        sendRuntimeMessage({ cmd: "search", query: accountQuery }, (res) => resolve(res));
      });
      if (accRes && Array.isArray(accRes.items)) {
        for (const item of accRes.items.slice(0, 6)) pushItem(item, false);
      }
    }

    if (recoveryCard) return;
    handledOtpSecrets.add(otp.secret);
    showOtpQrBanner(otp, accounts, {
      vaults: writableVaults,
      pendingSave,
      hasDomainMatch,
    });
  }

  function showOtpQrBanner(otp, accounts, options = {}) {
    const writableVaults = Array.isArray(options.vaults) ? options.vaults : [];
    const pendingSave = options.pendingSave || null;
    const hasDomainMatch = Boolean(options.hasDomainMatch);
    if (samePagePromptTimer) {
      clearTimeout(samePagePromptTimer);
      samePagePromptTimer = null;
    }
    if (saveOffer || activeSaveCandidate) dismissSaveFloatingBanner(false);
    otpQrBannerActive = true;

    const dark = window.matchMedia("(prefers-color-scheme: dark)").matches;
    const bg = dark ? "#1c1c1e" : "#ffffff";
    const surface = dark ? "#2c2c2e" : "#f4f6fa";
    const fg = dark ? "#f5f5f7" : "#111827";
    const sub = dark ? "#a1a1aa" : "#6b7280";
    const border = dark ? "rgba(255,255,255,0.14)" : "rgba(0,0,0,0.12)";
    const warnBg = dark ? "rgba(245,158,11,0.16)" : "#fffbeb";
    const warnBorder = dark ? "rgba(245,158,11,0.45)" : "#fcd34d";
    const warnFg = dark ? "#fde68a" : "#92400e";

    const card = document.createElement("div");
    card.style.cssText = [
      `background:${bg}`,
      `color:${fg}`,
      `border:1px solid ${border}`,
      "border-radius:16px",
      "padding:16px",
      "box-sizing:border-box",
      "width:min(360px, calc(100vw - 28px))",
      "max-height:calc(100dvh - 28px)",
      "overflow:auto",
      "overscroll-behavior:contain",
      "overflow-wrap:anywhere",
      "box-shadow:0 8px 30px rgba(15,23,42,0.14),0 2px 6px rgba(15,23,42,0.06)",
      'font:13px/1.4 -apple-system,BlinkMacSystemFont,"SF Pro Text",sans-serif',
      "display:flex",
      "flex-direction:column",
      "gap:10px",
    ].join(";");

    const head = document.createElement("div");
    head.style.cssText = "display:flex;align-items:center;gap:10px;";
    const icon = vaultMark(28);
    const titleWrap = document.createElement("div");
    titleWrap.style.cssText = "min-width:0;flex:1;";
    const heading = document.createElement("div");
    heading.textContent = "QR code 2FA détecté";
    heading.style.cssText = "font-weight:650;font-size:15px;";
    const subline = document.createElement("div");
    const subtitleParts = [otp.issuer || location.hostname, pendingSave?.username || otp.account].filter(Boolean);
    subline.textContent = subtitleParts.join(" · ");
    subline.style.cssText = `font-size:12px;color:${sub};overflow:hidden;text-overflow:ellipsis;white-space:nowrap;`;
    titleWrap.append(heading, subline);
    head.append(icon, titleWrap);

    let allAccounts = Array.isArray(accounts) ? [...accounts] : [];
    let partitioned = detect.partitionOtpAccounts(allAccounts, otp);
    let replaceMode = false;
    let searchOpen = false;
    let searchActive = false;
    let searchTimer = null;

    // Search is offered in the picker; keep a way to close it beside the field label.
    const labelRow = document.createElement("div");
    labelRow.style.cssText = "display:flex;align-items:center;justify-content:space-between;gap:8px;";
    const selectTitle = document.createElement("span");
    selectTitle.style.cssText = `font-size:11.5px;font-weight:600;color:${sub};`;
    const searchToggleBtn = document.createElement("button");
    searchToggleBtn.type = "button";
    searchToggleBtn.textContent = "Fermer la recherche";
    searchToggleBtn.hidden = true;
    searchToggleBtn.style.cssText = `border:0;background:transparent;color:${ACCENT};font-size:11.5px;font-weight:600;cursor:pointer;padding:0;`;
    labelRow.append(selectTitle, searchToggleBtn);

    const searchInput = document.createElement("input");
    searchInput.type = "search";
    searchInput.placeholder = "Rechercher un compte dans LocalVault…";
    searchInput.style.cssText = [
      `background:${surface}`,
      `color:${fg}`,
      `border:1px solid ${border}`,
      "border-radius:8px",
      "padding:6px 9px",
      "font-size:12.5px",
      "width:100%",
      "display:none",
    ].join(";");

    const warnBanner = document.createElement("div");
    warnBanner.style.cssText = [
      `background:${warnBg}`,
      `border:1px solid ${warnBorder}`,
      `color:${warnFg}`,
      "border-radius:9px",
      "padding:8px 10px",
      "font-size:11.5px",
      "line-height:1.4",
      "display:none",
    ].join(";");
    warnBanner.textContent =
      "Mode remplacement : cette action remplacera définitivement la clé 2FA actuelle du compte sélectionné.";

    // Keep option selection semantics without letting the OS position a popup over the heading.
    const select = document.createElement("select");
    const picker = document.createElement("div");
    const trigger = document.createElement("button");
    trigger.type = "button";
    trigger.setAttribute("aria-controls", "otp-accounts");
    trigger.setAttribute("aria-expanded", "false");
    const current = document.createElement("span");
    const chevron = document.createElement("span");
    chevron.setAttribute("aria-hidden", "true");
    trigger.append(current, chevron);
    const choices = document.createElement("div");
    choices.id = "otp-accounts";
    choices.hidden = true;
    choices.setAttribute("role", "group");
    const pickerStyle = document.createElement("style");
    pickerStyle.textContent = `
      .otp-card > * { flex-shrink:0; min-width:0 }
      .otp-card button, .otp-card input { font-family:inherit; box-sizing:border-box }
      .otp-picker { border:1px solid ${border}; border-radius:11px; overflow:hidden }
      .otp-picker button { display:flex; align-items:center; gap:8px; width:100%; padding:10px 12px;
        font:inherit; text-align:left; color:inherit; border:0; background:transparent; cursor:pointer }
      .otp-picker button:hover, .otp-picker button:focus-visible { background:${surface} }
      .otp-picker button:focus-visible { outline:2px solid ${ACCENT}; outline-offset:-2px }
      .otp-picker button > span:first-child { flex:1; overflow:hidden; text-overflow:ellipsis; white-space:nowrap }
      #otp-accounts button:not(.action) > span { font-weight:600 }
      .otp-picker > button { font-weight:600; background:${surface} }
      .otp-picker > button > span:last-child { width:6px; height:6px; border:solid ${sub};
        border-width:0 1.5px 1.5px 0; transform:rotate(45deg); margin:0 3px 3px }
      .otp-picker > button[aria-expanded=true] > span:last-child { transform:rotate(225deg); margin:3px 3px 0 }
      #otp-accounts { max-height:min(224px,40dvh); overflow:auto; border-top:1px solid ${border} }
      #otp-accounts small { display:block; color:${sub}; font-size:12px; font-weight:400; overflow:hidden; text-overflow:ellipsis }
      #otp-accounts button[aria-current=true], #otp-accounts .action { color:${dark ? "#91bdff" : "#125bce"} }
      #otp-accounts .action { border-top:1px solid ${border}; font-weight:500 }
    `;
    card.className = "otp-card";
    picker.className = "otp-picker";
    picker.append(trigger, choices);

    function toggleChoices(open) {
      choices.hidden = !open;
      trigger.setAttribute("aria-expanded", String(open));
    }

    function refreshPicker() {
      toggleChoices(false);
      current.textContent = select.selectedOptions[0]?.textContent || "Choisir un compte";
      trigger.setAttribute("aria-label", `${selectTitle.textContent} : ${current.textContent}`);
      choices.setAttribute("aria-label", selectTitle.textContent);
      choices.replaceChildren();
      for (const option of select.options) {
        if (option.disabled || (!option.value && !select.value) || (searchOpen && option.value === "__search__")) continue;
        const row = document.createElement("button");
        row.type = "button";
        const label = document.createElement("span");
        const account = allAccounts.find((item) => item.id === option.value);
        if (account) {
          label.textContent = account.title || account.username;
          const detail = document.createElement("small");
          detail.textContent = [account.username, account.has_totp && "2FA active", !searchActive && !account._fromDomainMatch && "Autre site"].filter(Boolean).join(" · ");
          label.append(detail);
          row.title = option.textContent;
        } else {
          row.className = "action";
          label.textContent = option.value ? option.textContent : "Effacer la sélection";
        }
        row.append(label);
        if (option.selected) {
          row.setAttribute("aria-current", "true");
          row.append("✓");
        }
        row.addEventListener("click", () => {
          select.value = option.value;
          syncCreateVisibility();
          trigger.focus();
        });
        choices.append(row);
      }
      trigger.disabled = !choices.childElementCount;
      chevron.hidden = trigger.disabled;
    }

    trigger.addEventListener("click", () => toggleChoices(choices.hidden));
    picker.addEventListener("focusout", (event) => {
      if (!picker.contains(event.relatedTarget)) toggleChoices(false);
    });
    picker.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && !choices.hidden) {
        toggleChoices(false);
        trigger.focus();
      } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        toggleChoices(true);
        const next = event.key === "ArrowDown"
          ? event.target.nextElementSibling
          : event.target.previousElementSibling;
        if (event.target === trigger) {
          (event.key === "ArrowDown" ? choices.firstElementChild : choices.lastElementChild)?.focus();
        } else {
          (next || trigger).focus();
        }
      } else {
        return;
      }
      event.preventDefault();
      event.stopPropagation();
    });

    const emptyHint = document.createElement("div");
    emptyHint.style.cssText = `font-size:11.5px;color:${sub};line-height:1.35;display:none;`;

    const fieldInputCss = `background:${surface};color:${fg};border:1px solid ${border};border-radius:8px;padding:6px 9px;font-size:12.5px;width:100%;box-sizing:border-box;`;
    const newFieldsWrap = document.createElement("div");
    newFieldsWrap.style.cssText = "display:flex;flex-direction:column;gap:6px;";
    const titleInput = document.createElement("input");
    titleInput.type = "text";
    titleInput.value = otp.issuer || location.hostname.replace(/^www\./, "");
    titleInput.placeholder = "Nom du site";
    titleInput.style.cssText = fieldInputCss;

    const userInput = document.createElement("input");
    userInput.type = "text";
    userInput.value = (pendingSave && pendingSave.username) || otp.account || "";
    userInput.placeholder = "Adresse e-mail ou identifiant";
    userInput.style.cssText = fieldInputCss;

    const pwRow = document.createElement("div");
    pwRow.style.cssText = `display:flex;align-items:center;gap:4px;background:${surface};border:1px solid ${border};border-radius:8px;padding:0 6px 0 9px;`;
    const passwordInput = document.createElement("input");
    passwordInput.type = "password";
    passwordInput.value = (pendingSave && pendingSave.password) || "";
    passwordInput.placeholder = "Mot de passe (facultatif)";
    passwordInput.autocomplete = "new-password";
    passwordInput.style.cssText = `flex:1;min-width:0;border:0;background:transparent;color:${fg};padding:6px 0;font-size:12.5px;outline:none;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;`;

    const togglePwBtn = document.createElement("button");
    togglePwBtn.type = "button";
    togglePwBtn.title = "Afficher ou masquer le mot de passe";
    togglePwBtn.textContent = "Voir";
    togglePwBtn.style.cssText = `border:0;background:transparent;color:${sub};font-size:11px;font-weight:600;cursor:pointer;padding:4px 5px;`;
    togglePwBtn.addEventListener("click", () => {
      const shown = passwordInput.type === "text";
      passwordInput.type = shown ? "password" : "text";
      togglePwBtn.textContent = shown ? "Voir" : "Masquer";
    });

    const genPwBtn = document.createElement("button");
    genPwBtn.type = "button";
    genPwBtn.title = "Générer un mot de passe fort";
    genPwBtn.textContent = "Générer";
    genPwBtn.style.cssText = `border:0;background:transparent;color:${ACCENT};font-size:11px;font-weight:600;cursor:pointer;padding:4px 5px;`;
    genPwBtn.addEventListener("click", () => {
      const generated = detect.generateSmartPassword({
        mode: "random",
        length: 20,
        digits: true,
        symbols: true,
      });
      if (generated) {
        passwordInput.value = generated;
        passwordInput.type = "text";
        togglePwBtn.textContent = "Masquer";
      }
    });
    pwRow.append(passwordInput, genPwBtn, togglePwBtn);

    let vaultSelect = null;
    if (writableVaults.length > 0) {
      vaultSelect = document.createElement("select");
      vaultSelect.setAttribute("aria-label", "Coffre LocalVault");
      vaultSelect.style.cssText = fieldInputCss;
      for (const v of writableVaults) {
        const opt = document.createElement("option");
        opt.value = v.id;
        opt.textContent = `Coffre : ${v.name}`;
        vaultSelect.append(opt);
      }
      newFieldsWrap.append(titleInput, userInput, pwRow, LocalVaultVaults.withVaultImage(vaultSelect, writableVaults));
    } else {
      newFieldsWrap.append(titleInput, userInput, pwRow);
    }

    // Subtle secondary drawer toggle for accounts that ALREADY have 2FA
    const replaceToggleBtn = document.createElement("button");
    replaceToggleBtn.type = "button";
    replaceToggleBtn.style.cssText = [
      "border:0",
      "background:transparent",
      `color:${sub}`,
      "font-size:11.5px",
      "font-weight:600",
      "cursor:pointer",
      "padding:2px 0",
      "text-align:left",
      "display:none",
    ].join(";");

    const statusLine = document.createElement("div");
    statusLine.style.cssText = `font-size:12px;color:${sub};display:none;`;

    const actions = document.createElement("div");
    actions.style.cssText = "display:flex;gap:8px;";

    const confirmBtn = document.createElement("button");
    confirmBtn.type = "button";
    confirmBtn.style.cssText = `flex:1;border:0;border-radius:9px;padding:8px 12px;background:${ACCENT};color:#fff;font-weight:600;font-size:12.5px;cursor:pointer;`;

    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.textContent = "Ignorer";
    closeBtn.style.cssText = `border:1px solid ${border};border-radius:9px;padding:8px 12px;background:transparent;color:${fg};font-weight:600;font-size:12.5px;cursor:pointer;`;

    function formatAccOption(acc, showActiveTag) {
      const base = acc.username ? `${acc.title} (${acc.username})` : acc.title;
      return showActiveTag ? `${base} · 2FA active` : base;
    }

    function updateReplaceToggleVisibility() {
      const relevantWithTotp = searchActive
        ? partitioned.withTotp
        : partitioned.withTotp.filter((acc) => acc._fromDomainMatch);
      if (replaceMode) {
        replaceToggleBtn.style.display = "block";
        replaceToggleBtn.textContent = "← Revenir aux comptes sans 2FA";
      } else if (relevantWithTotp.length > 0) {
        replaceToggleBtn.style.display = "block";
        const exactDomainWithTotp =
          partitioned.exactWithTotp && (searchActive || partitioned.exactWithTotp._fromDomainMatch)
            ? partitioned.exactWithTotp
            : null;
        replaceToggleBtn.textContent = exactDomainWithTotp
          ? `Remplacer la 2FA existante de ${exactDomainWithTotp.username || exactDomainWithTotp.title} (${relevantWithTotp.length}) ▾`
          : `Remplacer une 2FA existante (${relevantWithTotp.length}) ▾`;
      } else {
        replaceToggleBtn.style.display = "none";
      }
    }

    function syncCreateVisibility() {
      const val = select.value;
      if (val === "__search__") {
        searchOpen = true;
        searchInput.style.display = "block";
        searchToggleBtn.hidden = false;
        select.value = "";
        newFieldsWrap.style.display = "none";
        confirmBtn.disabled = true;
        confirmBtn.style.opacity = "0.5";
        confirmBtn.textContent = "Lier et remplir le code 2FA";
        refreshPicker();
        updateReplaceToggleVisibility();
        requestAnimationFrame(() => searchInput.focus());
        return;
      }
      const isNew = !replaceMode && val === "__new__";
      const hasChoice = Boolean(val);
      newFieldsWrap.style.display = isNew ? "flex" : "none";
      if (isNew) {
        emptyHint.style.display = "block";
        if (!hasDomainMatch) {
          emptyHint.textContent = pendingSave?.password
            ? "Nouveau site détecté : mot de passe saisi récupéré automatiquement. Choisissez le coffre pour enregistrer l'identifiant et sa 2FA."
            : "Nouveau site détecté : créez cet identifiant avec son mot de passe et sa 2FA dans le coffre de votre choix.";
        } else {
          emptyHint.textContent = pendingSave?.password
            ? "Mot de passe saisi récupéré automatiquement. Choisissez le coffre pour créer ce nouvel identifiant et sa 2FA."
            : "Créez un nouvel identifiant pour ce site avec son mot de passe et sa 2FA dans le coffre de votre choix.";
        }
      } else if (!replaceMode) {
        emptyHint.style.display = "none";
      }
      refreshPicker();
      updateReplaceToggleVisibility();
      if (replaceMode) {
        confirmBtn.textContent = "Remplacer la 2FA et remplir";
        confirmBtn.style.background = "#d97706";
        confirmBtn.disabled = !hasChoice;
        confirmBtn.style.opacity = confirmBtn.disabled ? "0.5" : "1";
      } else {
        confirmBtn.textContent = isNew ? "Enregistrer et remplir le code" : "Lier et remplir le code 2FA";
        confirmBtn.style.background = ACCENT;
        confirmBtn.disabled = !hasChoice;
        confirmBtn.style.opacity = confirmBtn.disabled ? "0.5" : "1";
      }
    }

    function rebuildSelector(preferredId = null) {
      partitioned = detect.partitionOtpAccounts(allAccounts, otp);
      const { withoutTotp, withTotp, confidentWithoutTotp, exactWithTotp } = partitioned;
      const domainWithoutTotp = withoutTotp.filter((acc) => acc._fromDomainMatch);
      const domainWithTotp = withTotp.filter((acc) => acc._fromDomainMatch);
      const shouldDefaultCreate = !searchActive && !hasDomainMatch && !preferredId;
      select.textContent = "";

      if (replaceMode) {
        selectTitle.textContent = "Compte dont la 2FA sera remplacée";
        warnBanner.style.display = "block";
        emptyHint.style.display = "none";
        const replaceCandidates = searchActive ? withTotp : domainWithTotp;
        if (!replaceCandidates.length) {
          const emptyOpt = document.createElement("option");
          emptyOpt.value = "";
          emptyOpt.textContent = "Aucun compte avec 2FA trouvé";
          emptyOpt.disabled = true;
          emptyOpt.selected = true;
          select.append(emptyOpt);
        } else {
          const hasConfidentReplace = Boolean(
            preferredId || (exactWithTotp && replaceCandidates.some((c) => c.id === exactWithTotp.id)),
          );
          if (!hasConfidentReplace) {
            const pickOpt = document.createElement("option");
            pickOpt.value = "";
            pickOpt.textContent = "Choisir le compte à remplacer";
            pickOpt.selected = true;
            select.append(pickOpt);
          }
          for (const acc of replaceCandidates) {
            const opt = document.createElement("option");
            opt.value = acc.id;
            opt.textContent = formatAccOption(acc, true);
            if (
              (preferredId && preferredId === acc.id) ||
              (!preferredId && exactWithTotp && exactWithTotp.id === acc.id)
            ) {
              opt.selected = true;
            }
            select.append(opt);
          }
        }
        const searchOpt = document.createElement("option");
        searchOpt.value = "__search__";
        searchOpt.textContent = "Rechercher un autre compte dans LocalVault…";
        select.append(searchOpt);
      } else {
        selectTitle.textContent = shouldDefaultCreate
          ? "Nouveau compte LocalVault (site non enregistré)"
          : "Lier à un compte LocalVault";
        warnBanner.style.display = "none";

        const createOpt = document.createElement("option");
        createOpt.value = "__new__";
        createOpt.textContent = "+ Créer un nouvel identifiant pour ce site";

        if (shouldDefaultCreate) {
          createOpt.selected = true;
          select.append(createOpt);
          for (const acc of withoutTotp) {
            const opt = document.createElement("option");
            opt.value = acc.id;
            opt.textContent = `${formatAccOption(acc, false)} (autre site)`;
            select.append(opt);
          }
          const searchOpt = document.createElement("option");
          searchOpt.value = "__search__";
          searchOpt.textContent = "Rechercher un autre compte dans LocalVault…";
          select.append(searchOpt);
        } else {
          const visibleWithout = searchActive ? withoutTotp : domainWithoutTotp;
          const autoSelectedId =
            preferredId ||
            (confidentWithoutTotp && visibleWithout.some((a) => a.id === confidentWithoutTotp.id)
              ? confidentWithoutTotp.id
              : "");
          if (visibleWithout.length > 0 && !autoSelectedId) {
            const pickOpt = document.createElement("option");
            pickOpt.value = "";
            pickOpt.textContent = "Choisir un compte";
            pickOpt.selected = true;
            select.append(pickOpt);
          }
          for (const acc of visibleWithout) {
            const opt = document.createElement("option");
            opt.value = acc.id;
            opt.textContent = formatAccOption(acc, false);
            if (autoSelectedId && autoSelectedId === acc.id) {
              opt.selected = true;
            }
            select.append(opt);
          }
          const searchOpt = document.createElement("option");
          searchOpt.value = "__search__";
          searchOpt.textContent = "Rechercher un autre compte dans LocalVault…";
          select.append(searchOpt);

          if (!visibleWithout.length && !preferredId) createOpt.selected = true;
          select.append(createOpt);

          if (!visibleWithout.length && domainWithTotp.length > 0 && !searchActive) {
            emptyHint.style.display = "block";
            emptyHint.textContent = exactWithTotp
              ? `${exactWithTotp.username || exactWithTotp.title} a déjà une 2FA active. Choisissez un autre compte, créez une fiche ou remplacez-la ci-dessous.`
              : "Tous les comptes trouvés pour ce site ont déjà une 2FA active. Choisissez un autre compte ou créez une fiche.";
          }
        }
      }

      syncCreateVisibility();
    }

    searchToggleBtn.addEventListener("click", () => {
      clearTimeout(searchTimer);
      searchOpen = false;
      searchActive = false;
      searchToggleBtn.hidden = true;
      searchInput.style.display = "none";
      searchInput.value = "";
      allAccounts = Array.isArray(accounts) ? [...accounts] : [];
      rebuildSelector();
      trigger.focus();
    });

    searchInput.addEventListener("input", () => {
      clearTimeout(searchTimer);
      const query = searchInput.value.trim();
      if (!query) {
        searchActive = false;
        allAccounts = Array.isArray(accounts) ? [...accounts] : [];
        rebuildSelector();
        return;
      }
      searchTimer = setTimeout(() => {
        sendRuntimeMessage({ cmd: "search", query }, (res) => {
          if (!searchOpen || searchInput.value.trim() !== query) return;
          searchActive = true;
          const hits = Array.isArray(res?.items)
            ? res.items.filter((item) => !item.kind || item.kind === "login").slice(0, 15)
            : [];
          allAccounts = hits;
          const nextPart = detect.partitionOtpAccounts(allAccounts, otp);
          const list = replaceMode ? nextPart.withTotp : nextPart.withoutTotp;
          rebuildSelector(list.length === 1 ? list[0].id : null);
        });
      }, 180);
    });

    replaceToggleBtn.addEventListener("click", () => {
      replaceMode = !replaceMode;
      rebuildSelector();
    });

    rebuildSelector();

    closeBtn.addEventListener("click", () => {
      otpQrBannerActive = false;
      bannerShadow.replaceChildren();
      if (bannerHost.isConnected) bannerHost.remove();
    });

    confirmBtn.addEventListener("click", () => {
      if (!select.value || select.value === "__search__") return;
      confirmBtn.disabled = true;
      const isNew = !replaceMode && select.value === "__new__";
      const payload = isNew
        ? {
            cmd: "save",
            kind: "login",
            title: titleInput.value.trim() || otp.issuer || location.hostname,
            username: userInput.value.trim(),
            password: passwordInput.value,
            vaultId: vaultSelect?.value || undefined,
            url: location.href,
            totpUri: otp.uri,
          }
        : {
            cmd: "save",
            itemId: select.value,
            totpUri: otp.uri,
          };

      sendRuntimeMessage(payload, (res) => {
        if (!res || res.ok === false) {
          confirmBtn.disabled = false;
          statusLine.style.display = "block";
          statusLine.style.color = "#ef4444";
          statusLine.textContent = res?.error || "Impossible d'enregistrer dans LocalVault.";
          const copyKeyBtn = document.createElement("button");
          copyKeyBtn.type = "button";
          copyKeyBtn.textContent = "Copier la clé 2FA";
          copyKeyBtn.style.cssText = `margin-top:6px;border:1px solid ${border};border-radius:8px;padding:6px 10px;background:${surface};color:${fg};font-size:12px;font-weight:600;cursor:pointer;`;
          copyKeyBtn.addEventListener("click", () => {
            navigator.clipboard?.writeText(otp.secret).catch(() => {});
            copyKeyBtn.textContent = "Clé copiée";
          });
          statusLine.append(document.createElement("br"), copyKeyBtn);
          return;
        }

        if (isNew) {
          lastTypedSaveCandidate = null;
          sendRuntimeMessage({ cmd: "clear-pending-save", pendingId:pendingSave?.pendingId });
        }
        const code = res.totp || "";
        const savedItemId = res.item_id || payload.itemId || null;
        lastLinkedItemId = savedItemId;
        lastLinkedAt = Date.now();
        linkedDestination = {accountId:res.account_id, vaultId:res.vault_id};
        if (savedItemId) {
          remembered = detect.remember(savedItemId, Date.now());
        }
        scanAndPlaceIcons();
        const advance = ++advanceRevision;
        const filledTarget = code ? fillTotpOnPageAndGetTarget(code) : null;
        statusLine.style.display = "block";
        statusLine.style.color = "#16a34a";
        const verb = replaceMode ? "2FA remplacée" : isNew ? "Identifiant + 2FA enregistrés" : "2FA liée";
        if (filledTarget) {
          pendingOtpConfirmation = null;
          if (advance === advanceRevision) autoAdvanceTotpConfirmation(filledTarget);
          statusLine.textContent = `${verb} · Code ${code.slice(0, 3)} ${code.slice(3)} rempli et validé.`;
        } else if (savedItemId) {
          pendingOtpConfirmation = {
            itemId: savedItemId,
            at: Date.now(),
            inFlight: false,
            fallbackCode: code,
          };
          sendRuntimeMessage({
            cmd: "set-login-flow",
            itemId: savedItemId,
            url: location.href,
            autoSubmit: false,
            autoSubmitTotp: true,
          });
          if (code) navigator.clipboard?.writeText(code).catch(() => {});
          statusLine.textContent = code
            ? `${verb} · Remplissage auto au champ suivant (code ${code.slice(0, 3)} ${code.slice(3)} copié).`
            : `${verb} · Remplissage automatique dès l'apparition du champ de code.`;
        } else if (code) {
          navigator.clipboard?.writeText(code).catch(() => {});
          statusLine.textContent = `${verb} · Code ${code.slice(0, 3)} ${code.slice(3)} copié.`;
        } else {
          statusLine.textContent = `${verb} au compte LocalVault.`;
        }
        actions.remove();
        otpQrBannerActive = false;
        scheduleRecoveryScan();
        setTimeout(() => {
          if (card.parentNode !== bannerShadow) return;
          bannerShadow.replaceChildren();
          if (bannerHost.isConnected) bannerHost.remove();
        }, 2400);
      });
    });

    actions.append(confirmBtn, closeBtn);
    card.append(
      head,
      labelRow,
      searchInput,
      warnBanner,
      picker,
      emptyHint,
      newFieldsWrap,
      replaceToggleBtn,
      statusLine,
      actions,
    );
    bannerShadow.replaceChildren(pickerStyle, card);
    if (!bannerHost.isConnected) document.documentElement.append(bannerHost);
  }

  // --- 2FA Recovery Codes automatic detection & saving (top frame only) ---
  function hasNearbyRecoveryContext(container) {
    let cur = container;
    for (let depth = 0; cur && depth <= 4; depth += 1) {
      if (cur === document.body || cur === document.documentElement) break;
      const text = cur.innerText || "";
      if (text.length <= 6000 && detect.hasRecoveryContext(text)) {
        return true;
      }
      const prev = cur.previousElementSibling;
      if (prev && (prev.innerText || "").length <= 1000 && detect.hasRecoveryContext(prev.innerText || "")) {
        return true;
      }
      cur = cur.parentElement;
    }
    return false;
  }

  function collectRecoveryCodesOnPage({ requireContext = true } = {}) {
    if (foreign || window !== window.top || !document.body) return [];
    const pageText = document.body.innerText || "";
    if (requireContext && !detect.hasRecoveryContext(pageText)) return [];

    // Group candidate code elements by compact ancestor container so unrelated tokens
    // scattered across a documentation page or GitHub repo can never form a batch.
    const containerCandidates = new Map();
    const addCandidate = (container, text) => {
      if (!container || container === document.body || container === document.documentElement) return;
      const containerTextLen = (container.textContent || "").length;
      if (containerTextLen > 3000) return;
      if (!containerCandidates.has(container)) containerCandidates.set(container, []);
      containerCandidates.get(container).push(text);
    };

    const nodes = document.body.querySelectorAll("code, pre, li, span, div, p, td, kbd");
    for (const node of nodes) {
      if (node.children.length > 0 && node.tagName !== "PRE") continue;
      if (node.closest("script, style, noscript, nav, footer, header")) continue;
      if (
        requireContext &&
        node.closest(
          'article, .markdown-body, #readme, [data-testid="readme"], .blob-wrapper, .react-code-lines, .highlight',
        )
      ) {
        continue;
      }
      const text = (node.textContent || "").trim();
      if (text.length < 6 || text.length > 600) continue;
      if (node.tagName !== "PRE" && text.length > 60) continue;
      const rect = node.getBoundingClientRect();
      if (rect.width < 20 || rect.height < 10 ||
          (node.checkVisibility && !node.checkVisibility({opacityProperty:true, visibilityProperty:true}))) continue;

      if (node.tagName === "PRE" && /[\r\n]/.test(text)) {
        addCandidate(node, text);
        continue;
      }

      // Register under up to 3 compact parent containers (e.g., <li> -> <ul>, <td> -> <tbody>, <span> -> grid <div>)
      let anc = node.parentElement;
      for (let depth = 0; anc && depth < 3; depth += 1) {
        if (anc === document.body || anc === document.documentElement) break;
        addCandidate(anc, text);
        anc = anc.parentElement;
      }
    }

    let best = [];
    for (const [container, candidates] of containerCandidates.entries()) {
      if (requireContext && !hasNearbyRecoveryContext(container)) continue;
      const extracted = detect.extractRecoveryCodesFromCandidates(pageText, candidates, {
        requireContext: false,
      });
      if (extracted.length > best.length) {
        best = extracted;
      }
    }
    return best;
  }

  function setupInProgress() {
    return otpQrBannerActive || recoveryBusy || !!recoveryCard || detect.isRecoveryCodesPage(location.href);
  }

  function closeRecoveryOffer() {
    if (recoveryCard?.parentNode === bannerShadow) {
      bannerShadow.replaceChildren();
      bannerHost.remove();
    }
    recoveryCard = null;
  }

  function canOfferRecovery() {
    return window === window.top && !pageExcluded && prefs.desktopIntegration &&
      prefs.showSaveBanner !== false && !hostStatus.browser_autofill_only && !otpQrBannerActive;
  }

  async function recoveryTargets(url) {
    const [site, scope] = await Promise.all([
      sendRuntimeMessageAsync({cmd:"matches", url}),
      sendRuntimeMessageAsync({cmd:"recovery_vaults"}),
    ]);
    if (!site?.ok || site.locked || !Array.isArray(site.matches) ||
        !scope?.ok || !Array.isArray(scope.vaults)) return null;
    // Older hosts resolve a shared vault to the first open account. Only a
    // personal vault with a single open account is unambiguous on those hosts.
    const open = scope.accounts?.filter(account => account.unlocked);
    const vaults = scope.vaults.filter(v => v.id && v.account_id && !v.autofill_only &&
      (scope.scoped_recovery_save === true ||
        (v.kind === "personal" && open?.length === 1 && open[0].id === v.account_id)) &&
      ["owner", "editor", "admin", "manager", "coowner"].includes(v.role));
    const accounts = site.matches.filter(item => item.id && !item.autofill_only &&
      vaults.some(v => v.id === item.vault_id && v.account_id === item.account_id));
    return {accounts, vaults};
  }

  function scheduleRecoveryScan() {
    // A continuously changing dashboard must not postpone detection indefinitely.
    if (!canOfferRecovery() || recoveryScanTimer || recoveryBusy) return;
    recoveryScanTimer = setTimeout(async () => {
      recoveryScanTimer = null;
      if (!canOfferRecovery()) return;
      const codes = collectRecoveryCodesOnPage();
      if (!codes.length) {
        closeRecoveryOffer();
        recoveryBatch = null;
        return;
      }
      const url = location.href;
      const generation = suggestionGeneration;
      const stillCurrent = () => generation === suggestionGeneration && url === location.href &&
        canOfferRecovery() && sameBatch(collectRecoveryCodesOnPage());
      const sameBatch = entries => entries.length === codes.length &&
        entries.every((entry, index) => entry.code === codes[index].code);
      // Keep only a digest after the offer is closed, never a copy of the codes.
      const bytes = new TextEncoder().encode(codes.map(entry => entry.code).join("\n"));
      const fingerprint = crypto.subtle
        ? new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)).join(",")
        : null;
      if (generation !== suggestionGeneration || url !== location.href || !canOfferRecovery()) return;
      if (fingerprint ? recoveryBatch === fingerprint : recoveryCard?.isCurrent()) return;
      closeRecoveryOffer();
      if (saveOffer?.saving) return;
      if (saveOffer || activeSaveCandidate) dismissSaveFloatingBanner(false);
      recoveryBusy = true;
      const targets = await recoveryTargets(url);
      recoveryBusy = false;
      if (!stillCurrent()) return scheduleRecoveryScan();
      if (!targets || !targets.vaults.length) return;
      recoveryBatch = fingerprint;
      showRecoveryCodesBanner(codes, targets, stillCurrent);
    }, 350);
  }

  function showRecoveryCodesBanner(codes, {accounts, vaults}, stillCurrent) {
    const recoveryText = {
      choose: ["Choose a login", "Choisir un identifiant", "Elegir una cuenta", "Scegli un account", "Zugang wählen", "Escolher uma conta"],
      create: ["+ New login", "+ Nouvel identifiant", "+ Nueva cuenta", "+ Nuovo account", "+ Neuer Zugang", "+ Nova conta"],
      title: ["2FA recovery codes detected", "Codes de secours 2FA détectés", "Códigos de recuperación 2FA detectados", "Codici di recupero 2FA rilevati", "2FA-Wiederherstellungscodes erkannt", "Códigos de recuperação 2FA detetados"],
      link: ["Save to", "Enregistrer dans", "Guardar en", "Salva in", "Speichern in", "Guardar em"],
      save: ["Save codes", "Enregistrer les codes", "Guardar códigos", "Salva codici", "Codes speichern", "Guardar códigos"],
      cancel: ["Dismiss", "Ignorer", "Descartar", "Ignora", "Schließen", "Ignorar"],
      error: ["Could not save codes.", "Impossible d’enregistrer les codes.", "No se pudieron guardar los códigos.", "Impossibile salvare i codici.", "Codes konnten nicht gespeichert werden.", "Não foi possível guardar os códigos."],
      saved: ["Codes saved in LocalVault.", "Codes enregistrés dans LocalVault.", "Códigos guardados en LocalVault.", "Codici salvati in LocalVault.", "Codes in LocalVault gespeichert.", "Códigos guardados no LocalVault."],
    };
    const label = key => recoveryText[key][Math.max(0, cardLocale)];
    const dark = window.matchMedia("(prefers-color-scheme: dark)").matches;
    const bg = dark ? "#1c1c1e" : "#ffffff";
    const surface = dark ? "#2c2c2e" : "#f4f6fa";
    const fg = dark ? "#f5f5f7" : "#111827";
    const sub = dark ? "#a1a1aa" : "#6b7280";
    const border = dark ? "rgba(255,255,255,0.14)" : "rgba(0,0,0,0.12)";

    const card = document.createElement("div");
    card.style.cssText = [
      `background:${bg}`,
      `color:${fg}`,
      `border:1px solid ${border}`,
      "border-radius:14px",
      "padding:14px 16px",
      "width:min(356px, calc(100vw - 28px))", "box-sizing:border-box", "max-height:calc(100dvh - 28px)", "overflow:auto",
      "box-shadow:0 16px 42px rgba(0,0,0,0.24)",
      'font:13px/1.4 -apple-system,BlinkMacSystemFont,"SF Pro Text",sans-serif',
      "display:flex",
      "flex-direction:column",
      "gap:10px",
    ].join(";");

    const head = document.createElement("div");
    head.style.cssText = "display:flex;align-items:center;gap:10px;";
    const icon = vaultMark(28);
    const titleWrap = document.createElement("div");
    titleWrap.style.cssText = "min-width:0;flex:1;";
    const heading = document.createElement("div");
    heading.textContent = `${label("title")} (${codes.length})`;
    heading.style.cssText = "font-weight:700;font-size:13.5px;";
    const subline = document.createElement("div");
    subline.textContent = location.hostname.replace(/^www\./, "");
    subline.style.cssText = `font-size:12px;color:${sub};`;
    titleWrap.append(heading, subline);
    head.append(icon, titleWrap);

    const preview = document.createElement("div");
    preview.style.cssText = "display:grid;grid-template-columns:1fr 1fr;gap:5px;";
    for (const entry of codes) {
      const pill = document.createElement("div");
      pill.textContent = "•".repeat(Math.min(10, entry.code.length));
      pill.style.cssText = `background:${surface};border:1px solid ${border};border-radius:7px;padding:4px 7px;text-align:center;font:600 11.5px ui-monospace,Menlo,monospace;color:${fg};`;
      preview.append(pill);
    }
    const selectLabel = document.createElement("label");
    selectLabel.textContent = label("link");
    selectLabel.style.cssText = `font-size:11.5px;font-weight:600;color:${sub};display:flex;flex-direction:column;gap:4px;`;
    const select = document.createElement("select");
    select.style.cssText = `background:${surface};color:${fg};border:1px solid ${border};border-radius:9px;padding:7px 9px;font-size:12.5px;width:100%;`;

    const preferredId = Date.now() - lastLinkedAt < 5 * 60_000 ? lastLinkedItemId : null;
    const choose = document.createElement("option");
    choose.value = "";
    choose.textContent = label("choose");
    select.append(choose);
    const destinations = new Map();
    const linked = accounts.filter(item => item.id === preferredId &&
      item.account_id === linkedDestination?.accountId && item.vault_id === linkedDestination?.vaultId);
    for (const acc of accounts) {
      const opt = document.createElement("option");
      opt.value = JSON.stringify([acc.account_id, acc.vault_id, acc.id]);
      opt.textContent = acc.username ? `${acc.title} (${acc.username})` : acc.title;
      const vault = vaults.find(v => v.id === acc.vault_id && v.account_id === acc.account_id);
      destinations.set(opt.value, {vault, target:acc});
      opt.textContent = [opt.textContent, acc.account_name, vault?.name].filter(Boolean).join(" · ");
      if (linked.length === 1 && acc === linked[0] && acc.has_totp) opt.selected = true;
      select.append(opt);
    }
    for (const vault of vaults) {
      const newOpt = document.createElement("option");
      newOpt.value = JSON.stringify([vault.account_id, vault.id]);
      destinations.set(newOpt.value, {vault});
      newOpt.textContent = [label("create"), vault.account_name, vault.name].filter(Boolean).join(" · ");
      select.append(newOpt);
    }
    selectLabel.append(select);

    const statusLine = document.createElement("div");
    statusLine.style.cssText = `font-size:12px;color:${sub};display:none;`;

    const actions = document.createElement("div");
    actions.style.cssText = "display:flex;gap:8px;";
    const saveBtn = document.createElement("button");
    saveBtn.type = "button";
    saveBtn.textContent = label("save");
    saveBtn.style.cssText = `flex:1;border:0;border-radius:9px;padding:8px 12px;background:${ACCENT};color:#fff;font-weight:600;font-size:12.5px;cursor:pointer;`;

    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.textContent = label("cancel");
    closeBtn.style.cssText = `border:1px solid ${border};border-radius:9px;padding:8px 12px;background:transparent;color:${fg};font-weight:600;font-size:12.5px;cursor:pointer;`;

    closeBtn.addEventListener("click", closeRecoveryOffer);
    saveBtn.disabled = !select.value;
    select.addEventListener("change", () => { saveBtn.disabled = !select.value; });
    saveBtn.addEventListener("click", async () => {
      if (!select.value || saveBtn.disabled || recoveryCard !== card) return;
      saveBtn.disabled = select.disabled = true;
      const {vault, target} = destinations.get(select.value);
      const live = await recoveryTargets(location.href);
      if (recoveryCard !== card) return;
      if (!stillCurrent() || !live?.vaults.some(v => v.id === vault.id && v.account_id === vault.account_id) ||
          (target && !live.accounts.some(item => item.id === target.id && item.vault_id === vault.id &&
            item.account_id === vault.account_id && item.username === target.username))) {
        closeRecoveryOffer();
        recoveryBatch = null;
        scheduleRecoveryScan();
        return;
      }
      const payload = {
        cmd:"save", accountId:vault.account_id, vaultId:vault.id, recoveryCodes:codes,
        ...(target ? {itemId:target.id} : {
          kind:"login", title:document.title || location.hostname, url:location.origin,
        }),
      };
      sendRuntimeMessage(payload, (res) => {
        if (recoveryCard !== card) return;
        select.disabled = false;
        if (res?.ok !== true) {
          saveBtn.disabled = false;
          statusLine.style.display = "block";
          statusLine.style.color = "#ef4444";
          statusLine.textContent = label("error");
          return;
        }
        statusLine.style.display = "block";
        statusLine.style.color = "#16a34a";
        statusLine.textContent = label("saved");
        actions.remove();
        select.disabled = true;
        setTimeout(() => {
          if (recoveryCard === card) closeRecoveryOffer();
        }, 2200);
      });
    });

    actions.append(saveBtn, closeBtn);
    card.append(head, preview, selectLabel, statusLine, actions);
    card.isCurrent = stillCurrent;
    recoveryCard = card;
    bannerShadow.replaceChildren(card);
    if (!bannerHost.isConnected) document.documentElement.append(bannerHost);
  }

  function advanceControls(root) {
    const selector = "button, input[type='submit'], input[type='button'], [role='button']";
    const controls = [...queryOpen(root, selector)];
    if (root instanceof HTMLFormElement) {
      for (const control of root.elements) {
        if (!root.contains(control) && control.matches(selector)) controls.push(control);
      }
    }
    return controls.filter(control => control.type !== "reset" && !control.closest("a[href]"));
  }

  function findTotpConfirmButton(root, { allowDisabled = false } = {}) {
    if (!root || typeof root.querySelectorAll !== "function") return null;
    const candidates = advanceControls(root);
    for (const candidate of candidates) {
      if (!(candidate instanceof HTMLElement)) continue;
      if (candidate.closest('[aria-hidden="true"], [hidden], [inert]')) continue;
      const style = window.getComputedStyle(candidate);
      if (
        style.display === "none" ||
        style.visibility === "hidden" ||
        parseFloat(style.opacity || "1") <= 0.05
      ) {
        continue;
      }
      if (!allowDisabled) {
        if (candidate instanceof HTMLButtonElement && candidate.disabled) continue;
        if (candidate instanceof HTMLInputElement && candidate.disabled) continue;
        if (candidate.getAttribute("aria-disabled") === "true") continue;
        if (style.pointerEvents === "none") continue;
      }
      const rect = candidate.getBoundingClientRect();
      if (rect.width < 20 || rect.height < 16) continue;
      const label = (
        candidate.innerText ||
        (candidate instanceof HTMLInputElement ? candidate.value : "") ||
        candidate.getAttribute("aria-label") ||
        ""
      ).trim();
      if (!label) continue;
      if (detect.isTotpConfirmLabel(label)) return candidate;
    }
    return null;
  }

  // Never search the entire page or leave an unowned group to find a
  // generic "Next" button. A native form may own an external submitter.
  function advanceRoot(field, pairContainer) {
    const owner = credentialForm(field) || findModalContainer(field);
    if (owner) return owner;
    const group = composedClosest(field, 'fieldset, [role="group"]');
    const root = group || (pairContainer instanceof Element ? pairContainer : composedParent(field));
    if (!root || root === document.body || root === document.documentElement) return null;
    return root;
  }

  // Use the same host key as the site switch in the action popup.
  function autoSubmitDomain() {
    return detect.localProject(location.href) || location.hostname.toLowerCase().replace(/^www\./, "");
  }

  function maybeAutoAdvanceTotp(totpEl) {
    if (foreign || !(totpEl instanceof Element)) return;
    const advance = advanceRevision;
    const url = location.href;
    const value = totpEl.value;
    const domain = autoSubmitDomain();
    sendRuntimeMessage({ cmd: "autosubmit", domain }, (enabled) => {
      if (enabled === true && advance === advanceRevision && url === location.href && value === totpEl.value) {
        autoAdvanceTotpConfirmation(totpEl);
      }
    });
  }

  function autoAdvanceTotpConfirmation(totpEl) {
    if (foreign || !(totpEl instanceof Element)) return;
    const root = advanceRoot(totpEl);
    if (!root || advanceBlocked(root)) return;

    waitForAdvance(totpEl, root, advanceRevision, () => {
      if (hasCodeError(totpEl)) return null;
      return findTotpConfirmButton(root) || undefined;
    });
  }

  function scheduleOtpConfirmationCheck() {
    if (foreign || pageExcluded || !prefs.desktopIntegration) return;
    if (!pendingOtpConfirmation || pendingOtpConfirmation.inFlight) return;
    if (Date.now() - pendingOtpConfirmation.at > 2 * 60 * 1000) {
      pendingOtpConfirmation = null;
      return;
    }
    if (otpConfirmTimer) clearTimeout(otpConfirmTimer);
    otpConfirmTimer = setTimeout(() => {
      otpConfirmTimer = null;
      const pending = pendingOtpConfirmation;
      if (!pending || pending.inFlight) return;
      if (Date.now() - pending.at > 2 * 60 * 1000) {
        pendingOtpConfirmation = null;
        return;
      }
      const controls = collectFormControls(document);
      const structured = detect.pickStructuredFields(controls);
      const totpEl =
        structured.login.totp?.element || structured.login.totpDigits[0]?.element || null;
      if (!totpEl || hasEnteredCode(structured.login)) return;

      const requestedAt = inputRevision;
      pending.inFlight = true;
      scanAndPlaceIcons();
      sendRuntimeMessage({ cmd: "autofill_fill", itemId: pending.itemId }, (item) => {
        if (pending !== pendingOtpConfirmation) return;
        const freshCode = (item && item.ok !== false && item.totp) || pending.fallbackCode || "";
        pendingOtpConfirmation = null;
        sendRuntimeMessage({ cmd: "clear-login-flow" });
        if (!freshCode || requestedAt !== inputRevision) return;

        const latestControls = collectFormControls(document);
        const latestStructured = detect.pickStructuredFields(latestControls);
        const targetEl =
          latestStructured.login.totp?.element ||
          latestStructured.login.totpDigits[0]?.element ||
          null;
        if (!targetEl || hasEnteredCode(latestStructured.login)) return;

        const advance = ++advanceRevision;
        if (fillTotpIntoStructured(latestStructured, freshCode)) {
          filledAt = Date.now();
          scanAndPlaceIcons();
          repositionAllBadges();
          if (advance === advanceRevision) autoAdvanceTotpConfirmation(targetEl);
        }
      });
    }, 80);
  }

  function findLoginAdvanceButton(root, allowNext, { allowDisabled = false } = {}) {
    const candidates = advanceControls(root);
    const nextPattern = /^(suivant|next|continuer|continue|poursuivre|valider)$/i;
    for (const candidate of candidates) {
      if (!(candidate instanceof HTMLElement)) continue;
      if (candidate.closest('[aria-hidden="true"], [hidden], [inert]')) continue;
      if (!allowDisabled) {
        if (candidate instanceof HTMLButtonElement && candidate.disabled) continue;
        if (candidate instanceof HTMLInputElement && candidate.disabled) continue;
        if (candidate.getAttribute("aria-disabled") === "true") continue;
      }
      const style = window.getComputedStyle(candidate);
      if (
        style.display === "none" ||
        style.visibility === "hidden" ||
        parseFloat(style.opacity || "1") <= 0.05
      ) {
        continue;
      }
      const rect = candidate.getBoundingClientRect();
      if (rect.width < 20 || rect.height < 16) continue;
      const label = (
        candidate.innerText ||
        (candidate instanceof HTMLInputElement ? candidate.value : "") ||
        candidate.getAttribute("aria-label") ||
        ""
      ).trim();
      if (!label) continue;
      const action = label.replace(/[’‘]/g, "'").replace(/\s+/g, " ").replace(/\s*[→›»]+$/, "").trim();
      if (detect.isThirdPartySignInLabel(action)) continue;
      if (detect.isSubmitLabel(action)) return candidate;
      if (allowNext && nextPattern.test(action)) return candidate;
    }
    return null;
  }

  // Google places the password action in a sibling of the password form.
  function googlePasswordNext(field, form, username) {
    if (location.origin !== "https://accounts.google.com" || !form || field.type !== "password" ||
        field.name !== "Passwd" || !username || detectDisplayedAccountEmail(field) !== username.trim().toLowerCase()) return null;
    const panel = composedClosest(field, 'main, [role="main"]');
    if (!panel || panel.querySelectorAll('#passwordNext').length !== 1 ||
        queryOpen(panel, 'input[type="password"]').filter(isFieldVisible).length !== 1 || advanceBlocked(panel)) return null;
    const action = panel.querySelector('#passwordNext');
    const buttons = action.matches('button') ? [action] : action.querySelectorAll('button');
    const button = buttons.length === 1 && buttons[0];
    if (!button || credentialForm(button) || button.hasAttribute('form') || button.hasAttribute('formaction') ||
        button.closest('a, [hidden], [inert], [aria-hidden=true], [aria-disabled=true]') ||
        !isElementVisible(button) || !/^(?:suivant|next)$/i.test(button.innerText.trim())) return null;
    return button;
  }

  function advanceBlocked(root, turnstileCompleted = false) {
    const scope = root instanceof HTMLElement ? root : document.body;
    const required = queryOpen(scope, "input[required], select[required], textarea[required]");
    return detect.hasCaptcha(scope.innerHTML, { turnstileCompleted }) || required.some(input =>
      input.willValidate && isElementVisible(input) && (!input.validity.valid || !input.value.trim()));
  }

  function sameLoginDestination(form, button) {
    if (button.hasAttribute("formaction") && !button.formAction) return false;
    const action = button.hasAttribute("formaction") ? button.formAction : form?.action;
    if (!action) return true;
    try {
      const destination = new URL(action, location.href);
      if (destination.protocol !== location.protocol) return false;
      if (/^[\d.]+$/.test(location.hostname) || detect.localProject(location.href)) {
        return destination.origin === location.origin;
      }
      const host = location.hostname.toLowerCase();
      return destination.hostname === host || (rules.length >= 1000 &&
        detect.registrableDomain(destination.hostname, rules) === detect.registrableDomain(host, rules));
    } catch {
      return false;
    }
  }

  // Wait only for readiness. undefined means not ready, null stops the
  // attempt. Consume the attempt before dispatching any page events.
  function waitForAdvance(field, root, advance, findButton, { login = false, account = "" } = {}) {
    const value = field.value;
    const url = location.href;
    const form = field.form;
    const started = performance.now();
    let deadline = started + 1500;
    let hasTurnstile = false;
    const check = () => {
      if (advance !== advanceRevision || performance.now() > deadline || foreign || pageExcluded ||
          !prefs.desktopIntegration || url !== location.href || !root.isConnected ||
          !field.isConnected || field.form !== form || !value || field.value !== value ||
          !isFieldVisible(field) || (root !== form && root instanceof Element && !composedContains(root, field))) return;
      // Only the site's own form can signal completion. Never interact with the
      // challenge or retain its response. A removed widget is not a success.
      let turnstileCompleted = false;
      if (login && form && root === form) {
        const responses = form.querySelectorAll('input[name="cf-turnstile-response"]');
        if (responses.length || form.querySelector('.cf-turnstile, iframe[src^="https://challenges.cloudflare.com/"]')) {
          if (document.hidden || responses.length > 1) return;
          const response = responses[0];
          if (response && (response.form !== form || response.type !== "hidden" || response.matches(":disabled"))) return;
          hasTurnstile = true;
          deadline = started + 15000;
          turnstileCompleted = Boolean(response?.value.trim());
        } else if (hasTurnstile) return;
      }
      const button = findButton();
      if (button === undefined || (button && hasTurnstile && !turnstileCompleted)) {
        setTimeout(check, hasTurnstile ? 200 : 75);
        return;
      }
      if (!button?.isConnected || (credentialForm(button) !== credentialForm(field) &&
          (!login || button !== googlePasswordNext(field, form, account))) ||
          findModalContainer(button) !== findModalContainer(field) || advanceBlocked(root, turnstileCompleted) ||
          (button.hasAttribute("form") && button.form !== form) ||
          !sameLoginDestination(form, button) || button.matches(":disabled, [aria-disabled=true]") ||
          getComputedStyle(button).pointerEvents === "none") return;
      cancelAdvance();
      button.click();
    };
    setTimeout(check, 90);
  }

  function maybeSubmit(field, forceSubmit, submitRoot, username, account) {
    if (foreign) return;
    const advance = advanceRevision;
    const root = advanceRoot(field, submitRoot);
    if (!root) return;
    const originalValue = field.value;
    const originalUsername = username?.value;
    const originalUrl = location.href;
    const executeSubmit = (enabled) => {
      if (enabled !== true || advance !== advanceRevision || location.href !== originalUrl ||
          field.value !== originalValue) return;
      waitForAdvance(field, root, advance, () => {
        if (username && (!username.isConnected || username.value !== originalUsername)) return null;
        if (hasVisibleLoginError() || field.getAttribute("aria-invalid") === "true") return null;
        const button = findLoginAdvanceButton(root, true, { allowDisabled: true }) ||
          googlePasswordNext(field, field.form, account);
        if (!button || button.matches(":disabled, [aria-disabled=true]") ||
            getComputedStyle(button).pointerEvents === "none") return undefined;
        const container = root instanceof HTMLElement ? root : document.body;
        const passwords = queryOpen(root, 'input[type="password"]').filter(isFieldVisible);
        const signup = hasSignupHeading(container, true) || detect.isSignupContext({
          text: container.innerText || "",
          hasLoginSubmit: true,
          passwordCount: passwords.length,
          hasNewPassword: passwords.some(pw => detect.classifyDetailedField(describeElement(pw)) === "new-password"),
        });
        if (signup || passwords.some(pw => !pw.value)) return null;
        return button;
      }, { login: true, account });
    };
    if (forceSubmit) {
      executeSubmit(true);
      return;
    }
    const domain = autoSubmitDomain();
    sendRuntimeMessage({ cmd: "autosubmit", domain }, executeSubmit);
  }

  function hasVisibleSignOut() {
    const signOut = /^(?:se déconnecter|déconnexion|log ?out|sign ?out)$/i;
    for (const control of document.querySelectorAll('button, a[href], [role="button"], [role="menuitem"], input[type="submit"]')) {
      const label = control.getAttribute("aria-label") || (control instanceof HTMLInputElement ? control.value : control.textContent);
      if (signOut.test((label || "").trim()) && isElementVisible(control)) return true;
    }
    return false;
  }

  // The floating shortcut must have an editable target in the viewport.
  // Inline suggestions can still be used elsewhere on a long page.
  function inQuickViewport(rect) {
    return Math.min(rect.right, innerWidth) - Math.max(rect.left, 0) >= 24 &&
      Math.min(rect.bottom, innerHeight) - Math.max(rect.top, 0) >= 14;
  }

  function detectLoginPageContext() {
    if (foreign) return null;
    const activeModal = findActivePasswordModal(currentField);
    const inputs = collectFormControls(activeModal || document)
      .filter(control => control.element instanceof HTMLInputElement);
    const controls = inputs.filter(control => inQuickViewport(control.rect));
    // A login may start below the fold. Observe it without fetching accounts.
    if (!quickTarget && controls.length !== inputs.length) {
      const { login } = detect.pickStructuredFields(inputs);
      const candidate = login.password || login.username || login.totp || login.totpDigits[0];
      if (candidate && !inQuickViewport(candidate.rect)) watchQuickTarget(candidate.element, false);
    }
    if (!controls.length) return null;
    const structured = detect.pickStructuredFields(controls);
    const pw = structured.login.password?.element || null;
    const user = structured.login.username?.element || null;
    const code = pw || user ? null : structured.login.totp || structured.login.totpDigits[0];
    const totpField = code?.element || null;
    const primaryField = pw || user || totpField;
    if (!primaryField) return null;
    if (code && (pendingOtpConfirmation || isRecoveryField(totpField) || hasOtpSetupOnPage())) return null;
    // A generic "Code" input alone is not enough for a page-wide suggestion.
    if (code && !code.totpModalContext && !code.autocomplete.includes("one-time-code") &&
        !/(?:^|[^a-z])(?:totp|otp|2fa|mfa)/i.test(code.name + " " + code.id) &&
        !detect.hasTotpModalContext(credentialForm(primaryField)?.innerText)) return null;

    // Avoid triggering on signup / registration / reset password pages
    const form = credentialForm(primaryField);
    const root = activeModal || form || document.body;
    // Keep an explicit sign-in challenge available inside an account area.
    if (!activeModal && !(form && hasLoginButton(form, true)) && hasVisibleSignOut()) return null;
    const rootText = (root?.innerText || "").slice(0, 2000);
    if (pw && isNewPasswordContext(pw, detect.classifyDetailedField(describeElement(pw)), controls)) return null;
    if (!pw && detect.isSignup(rootText)) return null;

    // If only username/email is visible (multi-step login), require a login/next submit control
    if (!pw && !totpField) {
      const hasAdvance = Boolean(findLoginAdvanceButton(primaryField.form || document, true, { allowDisabled: true }));
      if (!hasAdvance) return null;
    }
    return { primaryField, usernameField: user, passwordField: pw, totpField };
  }

  // A provider can switch accounts without navigating, even while the
  // expanded banner is open. Invalidate the old choices immediately.
  let quickAccountField = null;
  let quickAccountEmail = "";
  const quickAccountObserver = new MutationObserver((changes) => {
    const changedAccess = changes.some(({ attributeName, target }) =>
      (attributeName === "readonly" || attributeName === "disabled") &&
      target.matches("input, fieldset") && credentialForm(target) === credentialForm(quickAccountField));
    if (changedAccess || !quickAccountField?.isConnected || quickAccountEmail !== detectDisplayedAccountEmail(quickAccountField)) {
      closeQuickSignIn(false);
      // A changed identity needs its own lookup immediately. Further DOM
      // mutations must not keep postponing it behind the normal debounce.
      scheduleQuickSignInCheck(null, false, true);
    }
  });

  // Tab panels often stay mounted. Watch only the current field and its
  // ancestors, not every class or animation on a busy dashboard.
  let quickTarget = null;
  let quickTargetVisible = false;
  function checkQuickTarget() {
    if (!quickTarget || !isRuntimeAlive()) return;
    if (!quickTarget.isConnected) {
      closeQuickSignIn(false);
      scheduleQuickSignInCheck();
      return;
    }
    const visible = isFieldVisible(quickTarget) &&
      inQuickViewport(quickTarget.getBoundingClientRect()) && !isApiInput(quickTarget);
    if (visible === quickTargetVisible) return;
    quickTargetVisible = visible;
    // Keep observing a mounted field so scrolling back or reopening the tab
    // can trigger a fresh lookup without retaining the old suggestions.
    if (!visible) {
      quickMatches = [];
      closeQuickSignIn(false, true);
    }
    scheduleQuickSignInCheck();
  }
  const quickVisibilityObserver = new MutationObserver(checkQuickTarget);
  const quickIntersectionObserver = typeof IntersectionObserver === "function"
    ? new IntersectionObserver(checkQuickTarget, { threshold: [0, 0.5, 1] }) : null;

  // A class mutation happens at the start of a fade, before opacity changes.
  function onFieldAnimationEnd(event) {
    // A dialog can mount at opacity zero. Its final frame need not mutate the DOM.
    const panel = event.target;
    if (!(panel instanceof Element) || isLocalVaultOverlay(panel) || !isRuntimeAlive()) return;
    if (quickTarget && panel.contains(quickTarget)) checkQuickTarget();
    if (event.type === "transitionend" &&
        !["opacity", "visibility", "transform", "translate", "scale", "height", "max-height"].includes(event.propertyName)) return;
    if (panel.matches("input") || panel.querySelector("input")) {
      scheduleScan();
      if (currentField && popupHost.isConnected && composedContains(panel, currentField)) {
        placePopup(currentField);
      }
    }
  }

  function watchQuickTarget(field, visible = true) {
    // A lookup can rediscover the same field mid-fade, before transitionend.
    quickTargetVisible = Boolean(field) && visible;
    if (quickTarget === field) return;
    quickVisibilityObserver.disconnect();
    quickIntersectionObserver?.disconnect();
    quickTarget = field;
    if (!field) return;
    quickIntersectionObserver?.observe(field);
    for (let node = field; node; node = composedParent(node)) {
      quickVisibilityObserver.observe(node, {
        attributeFilter: ["class", "style", "hidden", "aria-hidden", "inert", "disabled", "readonly", "type"],
      });
    }
  }

  function closeQuickSignIn(rememberDismiss, keepTarget = false) {
    quickRequest++;
    clearTimeout(quickCheckTimer);
    quickCheckTimer = null;
    quickAccountObserver.disconnect();
    quickAccountField = null;
    if (!keepTarget) watchQuickTarget(null);
    if (rememberDismiss) {
      quickDismissedKey = `${location.origin}${location.pathname}`;
      sendRuntimeMessage({ cmd: "clear-login-flow" });
    }
    quickExpanded = false;
    quickSearchQuery = "";
    quickPreferredUsername = "";
    quickActiveIndex = 0;
    quickShadow.replaceChildren();
    if (quickHost.isConnected) quickHost.remove();
  }

  // An editable address ranks the banner, but it does not bind the site to
  // that account. Only the username paired with this password may be changed.
  function quickSwitchField(ctx) {
    const { usernameField, passwordField } = ctx;
    if (!usernameField || !passwordField || !isFieldVisible(usernameField) ||
        credentialForm(usernameField) !== credentialForm(passwordField)) return null;
    return resolveLoginContext(passwordField).login.username?.element === usernameField ? usernameField : null;
  }

  function triggerQuickSignIn(item) {
    const ctx = detectLoginPageContext();
    const target = ctx?.primaryField;
    const switchField = ctx && item.username?.trim() ? quickSwitchField(ctx) : null;
    if (!target || target !== quickTarget || (ctx.totpField && !item.has_totp) ||
        ((ctx.passwordField || ctx.totpField) && !accountMatches(detectDisplayedAccountEmail(target, switchField), item.username))) {
      closeQuickSignIn(false);
      return;
    }
    if (ctx.totpField) {
      revealAndFillLogin(item.id, target, true);
      return;
    }
    revealAndFillLogin(item.id, target, false, {
      switchField,
      forceSubmit: false,
      startFlow: true,
    });
  }

  function buildQuickSiteIcon(dark, size = 28) {
    const wrap = document.createElement("div");
    wrap.style.cssText = [
      `width:${size}px`,
      `height:${size}px`,
      "border-radius:8px",
      "display:flex",
      "align-items:center",
      "justify-content:center",
      "flex:0 0 auto",
      "overflow:hidden",
      `background:${dark ? "rgba(255,255,255,0.1)" : "rgba(26,109,255,0.08)"}`,
    ].join(";");
    const logoPath = globalThis.LocalVaultBrandIcon.forHost(location.hostname);
    const link = document.querySelector('link[rel~="icon"]');
    const iconSize = logoPath ? size : Math.round(size * 0.72);
    if (!logoPath && !(link instanceof HTMLLinkElement && link.href)) {
      wrap.append(vaultMark(iconSize));
      return wrap;
    }
    if (logoPath) wrap.style.background = "#fff";
    const img = document.createElement("img");
    img.alt = "";
    img.style.cssText = `width:${iconSize}px;height:${iconSize}px;object-fit:contain;`;
    img.addEventListener("error", () => img.replaceWith(vaultMark(iconSize)), { once: true });
    img.src = logoPath ? ext.runtime.getURL(logoPath) : link.href;
    wrap.append(img);
    return wrap;
  }

  function paintQuickSignIn(ctx = detectLoginPageContext()) {
    if (activePasskeyOverlay || !quickMatches.length || !ctx || ctx.primaryField !== quickTarget) {
      closeQuickSignIn(false);
      return;
    }
    const dark = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
    const bg = dark ? "#1c1c1e" : "#ffffff";
    const fg = dark ? "#f5f5f7" : "#1d1d1f";
    const sub = dark ? "#a1a1a6" : "#6e6e73";
    const border = dark ? "rgba(255,255,255,0.16)" : "rgba(0,0,0,0.12)";
    const accentBorder = dark ? "rgba(26,109,255,0.65)" : "rgba(26,109,255,0.45)";

    const wrap = document.createElement("div");
    wrap.dataset.quickWrap = "1";
    wrap.style.cssText = [
      "display:flex",
      "flex-direction:column",
      "width:min(386px, calc(100vw - 24px))",
      "box-sizing:border-box",
      "overflow:hidden",
      `background:${bg}`,
      `color:${fg}`,
      `border:1.5px solid ${accentBorder}`,
      "border-radius:18px",
      "box-shadow:0 12px 32px rgba(0,0,0,0.18)",
      "font:13px/1.35 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif",
      "user-select:none",
    ].join(";");

    const typed = quickTypedQuery.trim();
    const refField = ctx.totpField || currentField || ctx.primaryField;
    const preferredUsername = !typed
      ? detectDisplayedPreferredUsername(refField, quickMatches)
      : "";
    quickPreferredUsername = preferredUsername;
    const ranked = detect.rankLoginMatchesForQuery(quickMatches, typed, preferredUsername, location.href, ctx.usernameField?.placeholder);
    const top = ctx.totpField && ranked.length > 1 ? ranked.find(item => item.codeAccount) : ranked[0];
    const alternatives = quickMatches.filter((item) => item.id !== top?.id);
    const globalSearch = !hostStatus.browser_autofill_only && ctx?.usernameField && quickAccountEmail === "";
    const siteIds = new Set(quickMatches.map(item => item.id));
    let extraLogins = [];
    let searchNote = "";
    const getFilteredQuickMatches = () => {
      // Keep the primary account pinned. A fixed-account step can only search
      // the logins permitted for that account, even with a single suggestion.
      const candidates = !globalSearch && !alternatives.length ? quickMatches : alternatives;
      const local = detect.rankLoginMatchesForQuery(candidates, quickSearchQuery, preferredUsername, location.href, ctx.usernameField?.placeholder);
      const shown = new Set(local.map(item => item.id));
      for (const item of extraLogins) {
        if (item.id !== top?.id && !shown.has(item.id)) {
          local.push(item);
          shown.add(item.id);
        }
      }
      return local;
    };
    const pill = document.createElement("div");
    pill.style.cssText = [
      "display:flex",
      "align-items:center",
      "gap:10px",
      "padding:9px 10px 9px 12px",
    ].join(";");

    const meta = document.createElement("div");
    meta.style.cssText =
      "min-width:0;flex:1;display:flex;flex-direction:column;gap:1px;";
    const title = document.createElement("span");
    const user = document.createElement("span");
    if (top) {
      title.textContent = top.title || location.hostname;
      user.textContent = top.username || "Identifiant enregistré";
    } else if (ctx.totpField) {
      title.textContent = quickLabel("chooseCodeAccount");
      user.textContent = location.hostname;
    } else {
      title.textContent = `Aucun compte pour « ${typed} »`;
      user.textContent = `${quickMatches.length} identifiant${quickMatches.length > 1 ? "s" : ""} sur ce site`;
    }
    title.style.cssText =
      "font-weight:600;font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;";
    user.style.cssText = `font-size:11.5px;color:${sub};overflow:hidden;text-overflow:ellipsis;white-space:nowrap;`;
    meta.append(title, user);

    const actionBtn = document.createElement("button");
    actionBtn.type = "button";
    actionBtn.textContent = quickLabel(top ? (ctx.totpField ? "fillCode" : "signIn") : "showAll");
    actionBtn.style.cssText = [
      "border:0",
      "border-radius:999px",
      "padding:6px 13px",
      `background:${dark ? "rgba(26,109,255,0.22)" : "rgba(26,109,255,0.1)"}`,
      `color:${dark ? "#6ea8ff" : "#0b57d0"}`,
      "font-weight:700",
      "font-size:12.5px",
      "cursor:pointer",
      "white-space:nowrap",
    ].join(";");
    actionBtn.addEventListener("click", (event) => {
      event.stopPropagation();
      if (top) {
        triggerQuickSignIn(top);
      } else {
        quickExpanded = true;
        quickSearchQuery = "";
        quickActiveIndex = ctx.totpField ? -1 : 0;
        paintQuickSignIn();
      }
    });

    const dismissBtn = document.createElement("button");
    dismissBtn.type = "button";
    dismissBtn.textContent = "×";
    dismissBtn.title = "Fermer";
    dismissBtn.style.cssText = [
      "border:0",
      "background:transparent",
      `color:${sub}`,
      "font-size:18px",
      "line-height:1",
      "width:26px",
      "height:26px",
      "border-radius:999px",
      "cursor:pointer",
      "display:flex",
      "align-items:center",
      "justify-content:center",
    ].join(";");
    dismissBtn.addEventListener("click", (event) => {
      event.stopPropagation();
      closeQuickSignIn(true);
    });

    const brandMark = vaultMark(18, "LocalVault");
    const brandTitle = document.createElementNS(brandMark.namespaceURI, "title");
    brandTitle.textContent = "LocalVault";
    brandMark.prepend(brandTitle);
    brandMark.style.pointerEvents = "auto";
    brandMark.style.opacity = "0.92";

    const sep = document.createElement("span");
    sep.style.cssText = `width:1px;height:16px;background:${border};flex:0 0 auto;`;

    pill.append(buildQuickSiteIcon(dark, 30), meta, actionBtn, sep, brandMark, dismissBtn);
    wrap.append(pill);

    if (quickMatches.length) {
      const moreTab = document.createElement("button");
      moreTab.type = "button";
      moreTab.setAttribute("aria-expanded", String(quickExpanded));
      moreTab.textContent = quickExpanded
        ? quickLabel("collapse") + " ▴"
        : !alternatives.length ? quickLabel(globalSearch ? "search" : "local") + " ▾"
        : `${quickLabel(alternatives.length === 1 ? "alternative" : "alternatives")} (${alternatives.length}) ▾`;
      moreTab.style.cssText = [
        `background:${bg}`,
        `color:${sub}`,
        "border:0",
        `border-top:1px solid ${border}`,
        "padding:6px 12px",
        "font-size:11.5px",
        "font-weight:600",
        "cursor:pointer",
      ].join(";");
      moreTab.addEventListener("click", (event) => {
        event.stopPropagation();
        quickExpanded = !quickExpanded;
        quickSearchQuery = "";
        quickActiveIndex = ctx.totpField && !top ? -1 : 0;
        paintQuickSignIn();
      });
      wrap.append(moreTab);
    }

    if (!quickExpanded) {
      quickShadow.replaceChildren(wrap);
      if (!quickHost.isConnected) document.documentElement.append(quickHost);
      return;
    }

    closePopup();
    const panel = document.createElement("div");
    panel.style.cssText = "display:flex;flex-direction:column;min-height:0;";
    const searchBar = document.createElement("div");
    searchBar.style.cssText = `display:flex;padding:9px 14px;border-block:1px solid ${border};`;

    const searchInput = document.createElement("input");
    searchInput.type = "text";
    searchInput.dataset.lvQuickSearch = "1";
    const searchLabel = quickLabel(globalSearch ? "search" : "local");
    searchInput.placeholder = searchLabel + "…";
    searchInput.setAttribute("aria-label", searchLabel);
    searchInput.value = quickSearchQuery;
    searchInput.style.cssText = [
      "flex:1",
      "min-width:0",
      "border:0",
      "outline:none",
      "background:transparent",
      `color:${fg}`,
      "font:13.5px/1.35 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif",
    ].join(";");

    searchBar.append(searchInput);
    panel.append(searchBar);

    const listEl = document.createElement("div");
    listEl.style.cssText =
      "max-height:min(340px, max(52px, calc(100vh - 190px)));overflow-y:auto;overscroll-behavior:contain;padding:6px;display:flex;flex-direction:column;gap:2px;";

    /** @type {Array<{ row: HTMLElement, subline: HTMLElement }>} */
    let quickRowRefs = [];

    const applyQuickSelectionInPlace = (scrollIntoView) => {
      quickRowRefs.forEach((ref, idx) => {
        const selected = idx === quickActiveIndex;
        ref.row.style.background = selected ? ACCENT : "transparent";
        ref.row.style.color = selected ? "#ffffff" : fg;
        ref.subline.style.color = selected ? "rgba(255,255,255,0.88)" : sub;
        if (selected && scrollIntoView) {
          ref.row.scrollIntoView({ block: "nearest" });
        }
      });
    };

    const pageUrl = location.href;
    const generation = suggestionGeneration;
    let lookup = 0;
    let searchTimer;
    const active = () => quickExpanded && searchInput.isConnected && generation === suggestionGeneration &&
      pageUrl === location.href && !pageExcluded && prefs.desktopIntegration;
    const search = () => sendRuntimeMessageAsync({cmd: "quick-logins", query: quickSearchQuery, url: pageUrl});

    const chooseLogin = async (item, event) => {
      if (!event.isTrusted || !active()) return;
      if (siteIds.has(item.id)) return triggerQuickSignIn(item);
      if (!extraLogins.includes(item) || !document.hasFocus()) return;
      const field = ctx.usernameField;
      const request = ++lookup;
      if (!window.confirm(quickLabel("confirm").replace("{site}", location.origin) + "\n" + item.username)) return;
      const reply = await search();
      if (!active() || lookup !== request || !document.hasFocus()) return;
      const target = detectLoginPageContext();
      if (!reply.ok || !reply.items?.some(row => row.id === item.id && row.username === item.username) ||
          target?.usernameField !== field || !isFieldVisible(field) || field.readOnly || field.disabled ||
          (target.passwordField && !accountMatches(detectDisplayedAccountEmail(target.passwordField), item.username))) {
        closeQuickSignIn(false);
        return;
      }
      lastFilledLogin = null;
      remembered = null;
      closeQuickSignIn(true);
      setControlValue(field, item.username);
      highlightFilledControl(field);
    };

    const renderListRows = () => {
      const prevQuickScroll = listEl.scrollTop;
      const filtered = getFilteredQuickMatches();
      if (quickActiveIndex >= filtered.length) quickActiveIndex = 0;
      quickRowRefs = [];
      listEl.replaceChildren();

      if (!filtered.length) {
        const empty = document.createElement("div");
        empty.textContent = searchNote || (!quickSearchQuery.trim() && globalSearch
          ? quickLabel("hint") : quickLabel("empty"));
        empty.style.cssText = `padding:14px 10px;text-align:center;color:${sub};font-size:12.5px;`;
        listEl.append(empty);
        return;
      }

      filtered.forEach((item, index) => {
        const isSelected = index === quickActiveIndex;
        const row = document.createElement("button");
        row.type = "button";
        row.style.cssText = [
          "display:flex",
          "align-items:center",
          "gap:10px",
          "width:100%",
          "flex:none",
          "text-align:left",
          "border:0",
          "border-radius:10px",
          "padding:8px 10px",
          "cursor:pointer",
          `background:${isSelected ? ACCENT : "transparent"}`,
          `color:${isSelected ? "#ffffff" : fg}`,
        ].join(";");

        const meta = document.createElement("div");
        meta.style.cssText = "min-width:0;flex:1;display:flex;flex-direction:column;gap:1px;";
        const title = document.createElement("span");
        const otherSite = !siteIds.has(item.id);
        title.textContent = otherSite ? [item.title, item.host].filter(Boolean).join(" · ") : item.title || location.hostname;
        title.style.cssText =
          "font-weight:600;font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;";
        const subline = document.createElement("span");
        subline.textContent = item.username || "Sans identifiant";
        subline.style.cssText = `font-size:11.5px;color:${isSelected ? "rgba(255,255,255,0.88)" : sub};overflow:hidden;text-overflow:ellipsis;white-space:nowrap;`;
        meta.append(title, subline);

        if (otherSite) {
          const label = document.createElement("span");
          label.textContent = quickLabel("other");
          label.style.cssText = "font-size:11px;white-space:nowrap;font-weight:600;";
          row.append(meta, label);
        } else {
          row.append(buildQuickSiteIcon(dark, 28), meta);
        }

        if (item.has_totp) {
          const otpBadge = document.createElement("span");
          otpBadge.textContent = "2FA";
          otpBadge.style.cssText = `font-size:10px;font-weight:700;padding:2px 6px;border-radius:6px;background:#dcfce7;color:#166534;`;
          row.append(otpBadge);
        }

        quickRowRefs.push({ row, subline });
        row.addEventListener("mouseenter", () => {
          if (quickActiveIndex !== index) {
            quickActiveIndex = index;
            applyQuickSelectionInPlace(false);
          }
        });
        row.addEventListener("click", (event) => {
          event.stopPropagation();
          chooseLogin(item, event);
        });
        listEl.append(row);
      });
      if (prevQuickScroll > 0) {
        listEl.scrollTop = prevQuickScroll;
      }
    };

    const onQuickInput = () => {
      quickSearchQuery = searchInput.value;
      quickActiveIndex = ctx.totpField && !top && getFilteredQuickMatches().length > 1 ? -1 : 0;
      listEl.scrollTop = 0;
      clearTimeout(searchTimer);
      const request = ++lookup;
      extraLogins = [];
      searchNote = "";
      renderListRows();
      if (!globalSearch || !quickSearchQuery.trim()) return;
      searchTimer = setTimeout(async () => {
        if (!active() || request !== lookup) return;
        searchNote = accountText.loading;
        renderListRows();
        const reply = await search();
        if (!active() || request !== lookup) return;
        if (reply.locked) return closeQuickSignIn(false);
        searchNote = reply.ok ? "" : accountText.unavailable;
        extraLogins = reply.ok ? loginsForField(reply.items || [], loginNeedsEmail(ctx.usernameField)) : [];
        renderListRows();
      }, 100);
    };
    const onQuickKey = (event) => {
      event.stopPropagation();
      if (event.isComposing) return;
      const filtered = getFilteredQuickMatches();
      if (event.key === "ArrowDown") {
        event.preventDefault();
        quickActiveIndex = Math.min(Math.max(0, filtered.length - 1), quickActiveIndex + 1);
        applyQuickSelectionInPlace(true);
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        quickActiveIndex = Math.max(0, quickActiveIndex - 1);
        applyQuickSelectionInPlace(true);
      } else if (event.key === "Enter" && filtered[quickActiveIndex]) {
        event.preventDefault();
        chooseLogin(filtered[quickActiveIndex], event);
      } else if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        quickExpanded = false;
        paintQuickSignIn();
        quickShadow.querySelector("[aria-expanded]")?.focus();
      }
    };

    searchInput.addEventListener("input", onQuickInput);
    searchInput.addEventListener("keydown", onQuickKey);
    renderListRows();
    panel.append(listEl);

    const footer = document.createElement("div");
    footer.textContent = quickLabel("keys");
    footer.style.cssText = [
      `border-top:1px solid ${border}`,
      "padding:7px 12px",
      `font-size:11px;color:${sub}`,
      "text-align:center",
    ].join(";");
    panel.append(footer);

    wrap.append(panel);
    quickShadow.replaceChildren(wrap);
    globalThis.localVaultQuickGuard(quickHost, searchInput, onQuickInput, onQuickKey);
    if (!quickHost.isConnected) document.documentElement.append(quickHost);
    requestAnimationFrame(() => searchInput.focus());
  }

  function scheduleQuickSignInCheck(fieldResult = null, emailRequested = false, immediate = false) {
    if (
      foreign ||
      window !== window.top ||
      pageExcluded ||
      !prefs.desktopIntegration ||
      prefs.showQuickSignInBanner === false
    ) {
      return;
    }
    if (quickCheckTimer) clearTimeout(quickCheckTimer);
    const check = () => {
      const request = ++quickRequest;
      quickCheckTimer = null;
      const pageKey = `${location.origin}${location.pathname}`;
      const ctx = detectLoginPageContext();
      if (!ctx || quickDismissedKey === pageKey) {
        if (quickHost.isConnected) closeQuickSignIn(false, !ctx && quickTarget?.isConnected);
        quickMatches = [];
        return;
      }
      if (quickExpanded && quickHost.isConnected) return;
      if (quickTarget !== ctx.primaryField) quickMatches = [];
      watchQuickTarget(ctx.primaryField);
      const lookupUrl = location.href;
      const emailOnly = loginNeedsEmail(ctx.usernameField);
      const reusable = fieldResult && (!emailOnly || emailRequested ||
        fieldResult.matches?.every(item => loginForField(item, true)));
      const render = (response) => {
        if (request !== quickRequest || pageExcluded || !prefs.desktopIntegration || prefs.showQuickSignInBanner === false) return;
        if (quickDismissedKey === pageKey || (quickExpanded && quickHost.isConnected)) return;
        // A lookup can finish after the site has hidden its form without
        // replacing any nodes. Never attach a result to the next screen.
        const live = reusable ? ctx : detectLoginPageContext();
        if (lookupUrl !== location.href || live?.primaryField !== ctx.primaryField) {
          closeQuickSignIn(false, !live && ctx.primaryField.isConnected);
          if (live) scheduleQuickSignInCheck();
          return;
        }
        if (isApiInput(live.primaryField)) return closeQuickSignIn(false);
        const nextTyped = live.usernameField?.value.trim() || "";
        quickAccountObserver.disconnect();
        quickAccountField = live.passwordField || live.totpField;
        const email = quickAccountField ? detectDisplayedAccountEmail(quickAccountField) : "";
        quickAccountEmail = email;
        if (quickAccountField) quickAccountObserver.observe(accountPanel(quickAccountField), {
          ...accountChanges, attributeFilter: [...accountChanges.attributeFilter, "readonly", "disabled"],
        });
        const switchField = email && quickSwitchField(live);
        const fixedAccount = switchField ? detectDisplayedAccountEmail(live.passwordField, switchField) : email;
        const list = Array.isArray(response?.matches)
          ? loginsForField(response.matches, loginNeedsEmail(live.usernameField))
              .filter((item) => (!live.totpField || item.has_totp) && accountMatches(fixedAccount, item.username))
              .map(item => live.totpField ? { ...item, codeAccount: item.id === response.codeAccountId } : item)
          : [];
        if (!list.length) {
          if (quickHost.isConnected) closeQuickSignIn(false);
          quickMatches = [];
          // The other accounts are still opening after an unlock: look again once they are open.
          if (response?.accounts_opening === true && quickOpeningRetries < 20) {
            quickOpeningRetries += 1;
            setTimeout(scheduleQuickSignInCheck, 500);
          }
          return;
        }
        quickOpeningRetries = 0;
        const refField = live.totpField || currentField || live.primaryField;
        const nextPreferred = !nextTyped
          ? detectDisplayedPreferredUsername(refField, list)
          : "";
        const same =
          quickHost.isConnected &&
          quickTypedQuery === nextTyped &&
          quickPreferredUsername === nextPreferred &&
          quickMatches.length === list.length &&
          quickMatches.every((previous, i) => previous.id === list[i].id && previous.username === list[i].username &&
            previous.codeAccount === list[i].codeAccount);
        quickMatches = list;
        quickTypedQuery = nextTyped;
        quickPreferredUsername = nextPreferred;
        if (!same) paintQuickSignIn(live);
      };
      if (reusable) render(fieldResult);
      else sendRuntimeMessage({ cmd: "matches", url: lookupUrl, includeLoginEmail: emailOnly }, render);
    };
    if (fieldResult || immediate) check();
    else quickCheckTimer = setTimeout(check, 260);
  }

  /** Ends a multi-page sign-in without filling anything, and says why. @param {string} reason */
  function stopLoginFlow(reason) {
    sendRuntimeMessage({ cmd: "clear-login-flow" });
    showSaveToast(reason);
  }

  // A password continuation belongs to the account already chosen on the site.
  // Only an untouched empty identifier can be populated during continuation.
  function canContinuePasswordStep(field, username) {
    const { login, controls } = resolveLoginContext(field);
    if (isNewPasswordContext(field, detect.classifyDetailedField(describeElement(field)), controls)) return false;
    const identifier = login.username?.element;
    if (identifier && manuallyEdited.has(identifier)) return false;
    const expected = String(username || "").trim().toLowerCase();
    if (identifier?.value.trim() && identifier.value.trim().toLowerCase() !== expected) return false;
    const form = credentialForm(field);
    const scope = accountPanel(field);
    for (const change of scope.querySelectorAll('a, button, [role=button]')) {
      const owner = credentialForm(change);
      if ((owner && owner !== form) || change.closest("nav, footer, aside") ||
          !(change.compareDocumentPosition(field) & Node.DOCUMENT_POSITION_FOLLOWING)) continue;
      if (!renderedContext(change) || !/^(?:modifier|change|edit)$/i.test(change.innerText.trim())) continue;
      const label = change.parentElement;
      if (!label || label.contains(field) || label.querySelector("input")) continue;
      const account = label.innerText.trim().replace(/(?:modifier|change|edit)$/i, "").trim();
      if (/^[^\s]{2,160}$/.test(account) && account.toLowerCase() !== expected) return false;
    }
    for (const input of (form || scope).querySelectorAll('input')) {
      if (credentialForm(input) !== form || !input.value.trim() || !renderedContext(input)) continue;
      if (["username", "email"].includes(detect.classifyDetailedField(describeElement(input))) &&
          input.value.trim().toLowerCase() !== expected) return false;
    }
    return true;
  }

  function scheduleLoginFlowCheck() {
    if (foreign || pageExcluded || !prefs.desktopIntegration) return;
    if (flowCheckTimer) clearTimeout(flowCheckTimer);
    flowCheckTimer = setTimeout(() => {
      flowCheckTimer = null;
      const requestedAt = inputRevision;
      const request = codeRequest;
      sendRuntimeMessage({ cmd: "get-login-flow", url: location.href }, (res) => {
        if (request !== codeRequest || requestedAt !== inputRevision) return;
        const flow = res && res.flow ? res.flow : null;
        if (!flow || !flow.itemId) return;

        const controls = collectFormControls(document);
        const structured = detect.pickStructuredFields(controls);
        const pwEl = structured.login.password?.element || null;
        const totpEl =
          structured.login.totp?.element || structured.login.totpDigits[0]?.element || null;

        if (pwEl && !pwEl.value) {
          // A native lookup may still be filling this field when the page changes.
          if (pendingPasswordFields.has(pwEl)) return;
          // A reset or remounted field is not evidence that the site rejected
          // this account. End the attempt without retrying or covering its own error.
          if (flow.passwordDone || hasVisibleLoginError() || !canContinuePasswordStep(pwEl, flow.username)) {
            sendRuntimeMessage({ cmd: "clear-login-flow" });
            return;
          }
          const stepKey = `${flow.itemId}:password:${location.pathname}`;
          if (completedFlowSteps.has(stepKey)) return;
          completedFlowSteps.add(stepKey);
          // The site may switch to another of the person's accounts between two pages.
          const shownEmail = detectDisplayedAccountEmail(pwEl);
          const flowUser = String(flow.username || "").trim().toLowerCase();
          if (shownEmail === null) {
            sendRuntimeMessage({ cmd: "clear-login-flow" });
            return;
          }
          if (!accountMatches(shownEmail, flowUser)) {
            stopLoginFlow(`LocalVault n'a rien rempli : cette page est pour ${shownEmail}, pas pour ${flowUser}.`);
            return;
          }
          sendRuntimeMessage({ cmd: "login-flow-step", itemId: flow.itemId, step: "password" });
          revealAndFillLogin(flow.itemId, pwEl, false, {
            forceSubmit: Boolean(flow.autoSubmit),
            fromFlow: true,
            flowUsername: flow.username,
          });
          return;
        }
        if (totpEl && !hasEnteredCode(structured.login)) {
          if (pendingOtpConfirmation || hasOtpSetupOnPage()) return;
          if (flow.origin !== location.origin) return;
          if (hasCodeError(totpEl)) {
            sendRuntimeMessage({ cmd: "clear-login-flow", completedItemId: flow.itemId });
            return;
          }
          if (isRecoveryField(totpEl) ||
              !accountMatches(detectDisplayedAccountEmail(totpEl), flow.username)) {
            sendRuntimeMessage({ cmd: "clear-login-flow" });
            return;
          }
          const stepKey = `${flow.itemId}:totp:${location.pathname}`;
          if (!completedFlowSteps.has(stepKey)) {
            completedFlowSteps.add(stepKey);
            if (flow.totpDone) {
              stopLoginFlow("LocalVault s'est arrêté : le site redemande le code 2FA. Saisissez-le ou choisissez-le dans la liste.");
              return;
            }
            sendRuntimeMessage({ cmd: "login-flow-step", itemId: flow.itemId, step: "totp" });
            revealAndFillLogin(flow.itemId, totpEl, true, {
              forceSubmit: false,
              fromFlow: true,
              flowUsername: flow.username,
              autoAdvanceTotp: Boolean(flow.autoSubmitTotp || flow.autoSubmit),
              respectAutosubmitOnTotp: true,
            });
          }
        }
      });
    }, 140);
  }

  // Listen during capture so validation widgets cannot swallow the field focus.
  document.addEventListener("focusin", (event) => {
    if (isProgrammaticFill) return;
    const target = event.composedPath()[0] || event.target;
    if (target !== event.target || (target instanceof HTMLInputElement && !trackedFields.has(target))) scheduleScan();
    if (!(target instanceof HTMLInputElement)) return;
    openSuggestionsForField(target);
    if (quickHost.isConnected && !quickExpanded && quickMatches.length && !quickTypedQuery.trim()) {
      const nextPreferred = detectDisplayedPreferredUsername(target, quickMatches);
      if (nextPreferred !== quickPreferredUsername) {
        quickPreferredUsername = nextPreferred;
        paintQuickSignIn();
      }
    }
  }, true);

  document.addEventListener(
    "input",
    (event) => {
      const typedInto = event.composedPath()[0];
      if (foreign && event.isTrusted && !isProgrammaticFill && typedInto instanceof HTMLInputElement) {
        manuallyEdited.add(typedInto);
      }
      if (foreign || pageExcluded || !prefs.desktopIntegration) return;
      const target = event.composedPath()[0] || event.target;
      if (!(target instanceof HTMLInputElement) || event.target === popupHost || event.target === quickHost) return;
      // Manual input takes precedence over pending lookups and confirmations.
      const kind = detect.classifyDetailedField(describeElement(target));
      const password = isPasswordInput(target, kind);
      if (!isProgrammaticFill) {
        inputRevision++;
        cancelAdvance();
        manuallyEdited.add(target);
        autofilledLoginFields.delete(target);
        if (!password && ["username", "email"].includes(kind)) {
          remembered = null;
          lastLinkedItemId = null;
          pendingOtpConfirmation = null;
          lastFilledLogin = null;
          sendRuntimeMessage({ cmd: "clear-login-flow" });
        }
        if (target === currentField) {
          fieldEdited = true;
          if (popupViewMode === "locked" || currentGroup === "totp" ||
              (["identity", "card"].includes(currentGroup) && target.value) || (currentGroup === "login" && password)) {
            closePopup();
            return;
          }
        }
      }
      if (Date.now() - filledAt < 1200) return;
      // A site's reveal control may have changed the input to text.
      if (password) return;

      const detailedKind = detect.classifyDetailedField(target);
      const isActiveUsername =
        target === currentField && currentGroup === "login" &&
        (currentDetailedKind === "username" || currentDetailedKind === "email");
      let isLoginUsername = detailedKind === "username" || isActiveUsername;
      if (!isLoginUsername && quickMatches.length > 0) {
        const ctx = detectLoginPageContext();
        if (ctx && ctx.usernameField === target) isLoginUsername = true;
      }
      if (!isLoginUsername) return;

      const typed = target.value.trim();

      if (quickTypedQuery !== typed) {
        quickTypedQuery = typed;
        if (quickMatches.length > 0 && quickHost.isConnected && !quickExpanded) {
          paintQuickSignIn();
        }
      }

      if (target === currentField && currentGroup === "login") {
        fieldTypedQuery = typed;
        if (popupHost.isConnected) {
          activeIndex = 0;
          // Nothing matches what is typed: leave the field alone, the icon opens the list again.
          if (typed && !popupSearchQuery && !emailPicker && !suggestionsError &&
              !getFilteredPopupSuggestions().length) closePopup();
          else paintPopup();
        }
      }
    },
    true,
  );

  document.addEventListener("mousedown", (event) => {
    const target = event.composedPath()[0] || event.target;
    if (quickExpanded && quickHost.isConnected && target !== quickHost) {
      quickExpanded = false;
      paintQuickSignIn();
    }
    if (
      target instanceof HTMLInputElement &&
      target === target.getRootNode().activeElement &&
      !popupShadow.querySelector("[data-popup]") &&
      Date.now() - filledAt > 350
    ) {
      openSuggestionsForField(target, { forceOpen: true });
      return;
    }
    if (!popupShadow.querySelector("[data-popup]")) return;
    if (event.composedPath().includes(popupHost) || event.composedPath().includes(badgesHost) || target === currentField) return;
    closePopup();
  });

  window.addEventListener("scroll", scheduleRepositionBadges, true);
  window.addEventListener("resize", scheduleRepositionBadges);
  window.visualViewport?.addEventListener("resize", scheduleRepositionBadges);
  window.visualViewport?.addEventListener("scroll", scheduleRepositionBadges);
  function refreshDialogFields(event) {
    if (!extensionContextAlive || event?.target === dialogLayer ||
        (event?.type === "toggle" && !event.target.hasAttribute?.("popover") && event.target.localName !== "dialog")) return;
    if (currentField && popupHost.parentNode === dialogLayer) placePopup(currentField);
    scheduleScan();
  }
  document.addEventListener("close", refreshDialogFields, true);
  document.addEventListener("toggle", refreshDialogFields, true);
  document.addEventListener("click", scheduleRepositionBadges, true);
  document.addEventListener("focusin", event => {
    if (paymentAnchor && event.composedPath()[0] !== currentField && event.target !== popupHost) closePopup();
    scheduleRepositionBadges();
  }, true);
  document.addEventListener("focusout", scheduleRepositionBadges, true);
  document.addEventListener("keydown", scheduleRepositionBadges, true);
  // A card network logo can appear with the first digits.
  document.addEventListener("input", scheduleRepositionBadges, true);

  {
    function captureCurrentCredentials(scope) {
      if (foreign) return null;
      const root = scope || document;
      const passwords = queryOpen(root, 'input[type="password"]').filter(
        el => el instanceof HTMLInputElement && el.value.length > 0 && isFieldVisible(el) && !isApiInput(el) &&
          (root === document || credentialForm(el) === root),
      );
      if (!passwords.length) return null;
      // Prefer the new password over a confirmation that still contains an earlier value.
      const newPwEl = passwords.find(
        (el) => (el.getAttribute("autocomplete") || "").toLowerCase().includes("new-password"),
      );
      const original = sourceFields.get(activeSaveCandidate) || sourceFields.get(lastTypedSaveCandidate);
      const confirmation = passwords.find(el => el !== passwords[0] &&
        /confirm|repeat|again|retype/i.test(el.name + " " + el.id));
      const pwEl = newPwEl || (confirmation && passwords[passwords.indexOf(confirmation) - 1]) ||
        (passwords.includes(original) && original) || passwords[passwords.length - 1];
      if (!(pwEl instanceof HTMLInputElement) || !pwEl.value) return null;
      const username = extractUsernameFromScope(pwEl.form || root) || detectDisplayedAccountEmail(pwEl);
      const candidate = {
        title: document.title || location.hostname,
        username,
        password: pwEl.value,
        url: location.href,
        capturedAt: Date.now(),
      };
      sourceFields.set(candidate, pwEl);
      return candidate;
    }

    function submittedCredentials(scope) {
      const current = captureCurrentCredentials(scope);
      if (current) return current;
      // Preserve a value if the page already removed the field, never borrow one from another form.
      const last = lastTypedSaveCandidate;
      const field = sourceFields.get(last);
      if (!field || !last || Date.now() - last.capturedAt > 60_000 || last.submitted) return null;
      if (scope !== document && field.form !== scope) return null;
      if (field.isConnected && (isApiInput(field) || !field.value)) return null;
      if (field.isConnected) last.password = field.value;
      return last;
    }

    /** A button that sends a form, by its type or by what it says. */
    function isSubmitLike(btn) {
      const btnText = ((btn.textContent || btn.getAttribute("value") || "").trim()).toLowerCase();
      return (
        btn.getAttribute("type") === "submit" ||
        /(sign in|sign up|signup|log in|se connecter|connexion|suivant|next|continue|continuer|poursuivre|valider|envoyer|submit|register|inscrire|créer|create|démarrer|commencer|enregistrer|confirmer|terminer|activer|save|confirm|finish|start|setup)/.test(
          btnText,
        )
      );
    }

    /**
     * The form just sent held an identifier filled from an identity and no password (a link or a
     * code comes by e-mail): once the page has answered, and unless it now asks for a password,
     * saving the new login is offered.
     */
    function commitPasswordlessSignup(sentForm, sentFrom) {
      const signup = passwordlessSignup;
      if (foreign || !signup || !prefs.showSaveBanner || hostStatus.browser_autofill_only) return;
      if (Date.now() - signup.at > 10 * 60_000) {
        passwordlessSignup = null;
        return;
      }
      // Only the form that was filled: its own submit, or without a form the field itself.
      if (signup.form ? sentForm !== signup.form : sentFrom !== signup.field && sentForm !== null) return;
      passwordlessSignup = null;
      const submittedUrl = location.href;
      setTimeout(() => {
        // The page now asks for a password (a sign-in in two steps) or refused the form.
        if (collectPasswordInputsInScope(document).length || hasVisibleLoginError(submittedUrl)) return;
        maybePromptSaveOrUpdate({
          title: document.title || location.hostname,
          username: signup.username,
          password: "",
          passwordless: true,
          url: signup.url,
        });
      }, 2000);
    }

    function commitSaveCandidate(candidate, promptIfNoRedirect) {
      if (foreign || pageExcluded || !prefs.desktopIntegration || !prefs.showSaveBanner ||
          !candidate?.password || hostStatus.browser_autofill_only) return;
      if (Date.now() - loginAutofilledAt < 1800) return;
      const sequence = ++submitSequence;
      clearTimeout(samePagePromptTimer);
      candidate.vaultId = selectedDestination(candidate) || candidate.vaultId;
      candidate.submitted = true;
      candidate.inferred = !promptIfNoRedirect;
      candidate.pendingId = newPendingId();
      lastTypedSaveCandidate = candidate;
      const field = sourceFields.get(candidate);
      if (saveOffer && activeSaveCandidate && (field === sourceFields.get(activeSaveCandidate) ||
          (field?.form && field.form === sourceFields.get(activeSaveCandidate)?.form))) {
        // A click can be followed immediately by submit, before the delayed duplicate check.
        saveOffer.submitted = true;
        activeSaveCandidate.password = candidate.password;
        activeSaveCandidate.pendingId = candidate.pendingId;
        activeSaveCandidate.submitted = true;
        activeSaveCandidate.expiresAt = null;
      }
      sendRuntimeMessage({ cmd: "save-candidate", ...candidate }, (res) => {
        if (sequence !== submitSequence || res?.locked) return;
        const finalCandidate = (res && res.candidate) || candidate;
        if (field) sourceFields.set(finalCandidate, field);
        if (promptIfNoRedirect && prefs.showSaveBanner) {
          if (samePagePromptTimer) clearTimeout(samePagePromptTimer);
          const submittedUrl = location.href;
          samePagePromptTimer = setTimeout(() => {
            samePagePromptTimer = null;
            if (hasVisibleLoginError(submittedUrl)) {
              dismissSaveFloatingBanner(true);
              return;
            }
            maybePromptSaveOrUpdate(finalCandidate);
          }, 1100);
        }
      });
    }

    document.addEventListener(
      "input",
      (event) => {
        if (foreign) return;
        const target = event.composedPath()[0] || event.target;
        if (!(target instanceof HTMLInputElement)) return;
        const { detailedKind } = getFieldContext(target);
        if (detailedKind === "username" || detailedKind === "email") {
          const val = target.value.trim();
          if (isPlausibleCapturedUsername(val, false)) {
            sendRuntimeMessage({
              cmd: "remember-typed-username",
              username: val,
              url: location.href,
            });
          }
        } else if (target.type === "password" && detailedKind !== "ignore") {
          if (!isProgrammaticFill) loginAutofilledAt = 0;
          lastTypedSaveCandidate = captureCurrentCredentials(credentialForm(target) || document);
          if (target === sourceFields.get(activeSaveCandidate) && saveOffer) {
            saveOffer.submitted = false;
            submitSequence++;
            clearTimeout(samePagePromptTimer);
          }
        }
      },
      true,
    );

    document.addEventListener(
      "submit",
      (event) => {
        if (foreign) return;
        const form = event.target;
        if (!(form instanceof HTMLFormElement)) return;
        const usernameOnly = extractUsernameFromScope(form);
        if (usernameOnly) {
          sendRuntimeMessage({
            cmd: "remember-typed-username",
            username: usernameOnly,
            url: location.href,
          });
        }
        const candidate = submittedCredentials(form);
        if (candidate) {
          commitSaveCandidate(candidate, true);
        } else {
          commitPasswordlessSignup(form, null);
        }
      },
      true,
    );

    document.addEventListener(
      "click",
      (event) => {
        if (foreign) return;
        const target = event.composedPath()[0] || event.target;
        if (!(target instanceof HTMLElement)) return;
        const btn = target.closest('button, input[type="submit"], [role="button"]');
        if (!btn) return;
        const scope = credentialForm(btn) || document;
        const usernameOnly = extractUsernameFromScope(scope);
        if (usernameOnly) {
          sendRuntimeMessage({
            cmd: "remember-typed-username",
            username: usernameOnly,
            url: location.href,
          });
        }
        const candidate = submittedCredentials(scope);
        if (candidate && candidate.password) {
          lastTypedSaveCandidate = candidate;
          if (isSubmitLike(btn)) {
            commitSaveCandidate(candidate, true);
          }
        } else if (isSubmitLike(btn)) {
          const form = btn.closest("form");
          commitPasswordlessSignup(form instanceof HTMLFormElement ? form : null, null);
        }
      },
      true,
    );

    document.addEventListener(
      "keydown",
      (event) => {
        if (foreign) return;
        if (event.key !== "Enter") return;
        const target = event.composedPath()[0] || event.target;
        if (!(target instanceof HTMLInputElement)) return;
        if (target.type === "password" && target.value && !isApiInput(target)) {
          const candidate = captureCurrentCredentials(credentialForm(target) || document);
          if (candidate) {
            lastTypedSaveCandidate = candidate;
            commitSaveCandidate(candidate, true);
          }
        } else if (target.type !== "password") {
          commitPasswordlessSignup(target.form, target);
        }
      },
      true,
    );

    window.addEventListener("pageshow", (event) => {
      if (!event.persisted || foreign) return;
      // A cached document can still hold an offer resolved on a later page.
      submitSequence++;
      clearTimeout(samePagePromptTimer);
      lastTypedSaveCandidate = null;
      destination = null;
      if (activeSaveCandidate || saveOffer) dismissSaveFloatingBanner(false);
      syncHostStatusAndPendingSave();
    });

    window.addEventListener("pagehide", () => {
      if (foreign) return;
      if (
        lastTypedSaveCandidate &&
        !lastTypedSaveCandidate.awaitsSubmit &&
        !lastTypedSaveCandidate.submitted &&
        Date.now() - lastTypedSaveCandidate.capturedAt < 60_000
      ) {
        const field = sourceFields.get(lastTypedSaveCandidate);
        if (field?.isConnected && isApiInput(field)) return;
        if (field?.isConnected) lastTypedSaveCandidate.password = field.value;
        commitSaveCandidate(lastTypedSaveCandidate, false);
      }
    });
  }

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && quickExpanded && quickHost.isConnected) {
      quickExpanded = false;
      paintQuickSignIn();
      return;
    }
    if (childMenu && event.isTrusted && event.composedPath()[0] === childMenu.field) {
      if (childMenu.open && ["ArrowDown", "ArrowUp", "Escape", "Enter"].includes(event.key)) {
        event.preventDefault();
        sendRuntimeMessage({ cmd: "payment-menu", token: childMenu.token, key: event.key });
      } else dismissChildMenu();
      return;
    }
    if (event.target === popupHost || ((emailPicker || currentGroup === "card" || suggestions.some(row => row.signup)) && !event.isTrusted)) return;
    if (newPasswordMenu && (!event.isTrusted || event.composedPath()[0] !== currentField)) return;
    if (event.isComposing || (event.key !== "Escape" && event.composedPath()[0] !== currentField)) return;
    if (event.key === "Enter" && fieldEdited) {
      closePopup();
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") fieldEdited = false;
    handlePopupKey(event.key, () => event.preventDefault());
  });

  function handlePopupKey(key, preventDefault) {
    if (!popupHost.isConnected) return;
    const popupNode = popupShadow.querySelector("[data-popup]");
    if (!popupNode) return;
    // The form may have moved before the next positioning callback.
    if (key === "Enter" || key === "ArrowUp" || key === "ArrowDown") {
      const rect = currentField?.isConnected && currentField.getBoundingClientRect();
      const viewport = window.visualViewport;
      const left = viewport?.offsetLeft || 0;
      const top = viewport?.offsetTop || 0;
      if (!rect || !rect.width || !rect.height || rect.bottom <= top || rect.right <= left ||
          rect.top >= top + (viewport?.height || innerHeight) ||
          rect.left >= left + (viewport?.width || innerWidth)) {
        closePopup();
        return;
      }
    }
    const visible = getFilteredPopupSuggestions();
    const total = visible.length;
    if (key === "ArrowDown") {
      preventDefault();
      activeIndex = Math.min(Math.max(0, total - 1), activeIndex + 1);
      if (typeof popupNode._applySelectionInPlace === "function") {
        popupNode._applySelectionInPlace(true);
      } else {
        paintPopup();
      }
    } else if (key === "ArrowUp") {
      preventDefault();
      activeIndex = Math.max(0, activeIndex - 1);
      if (typeof popupNode._applySelectionInPlace === "function") {
        popupNode._applySelectionInPlace(true);
      } else {
        paintPopup();
      }
    } else if (key === "Enter") {
      if (visible[activeIndex]) {
        preventDefault();
        chooseSuggestion(visible[activeIndex]);
      }
    } else if (key === "Escape") {
      if (popupHost.parentNode === dialogLayer) preventDefault();
      closePopup();
    }
  }

  if (ext.runtime?.onMessage?.addListener) {
    ext.runtime.onMessage.addListener((message, _sender, sendResponse) => {
      if (!isRuntimeAlive()) return false;
    if (message.cmd === "payment-menu-state" && message.token === childMenu?.token) {
      if (message.open) childMenu.open = true;
      else childMenu = null;
      return false;
    }
    if (message.cmd === "payment-menu" && window === window.top) {
      showPaymentMenu(message);
      return false;
    }
    if (message.cmd === "probe-payment") {
      if (pageExcluded || !prefs.desktopIntegration || (window !== window.top && !prefs.allowPaymentIframes)) return false;
      const active = document.activeElement;
      const anchor = currentGroup === "card" && currentField?.isConnected ? currentField : active;
      let scope = anchor && credentialForm(anchor);
      if (!scope && anchor instanceof HTMLIFrameElement) scope = document;
      if (!scope) {
        const forms = new Set(paymentControls().map(c => credentialForm(c.desc.element) || document));
        if (!forms.size && window === window.top) {
          for (const frame of queryOpen(document, "iframe[src]")) forms.add(credentialForm(frame) || document);
        }
        if (forms.size !== 1) return false;
        scope = [...forms][0];
      }
      const hostedField = paymentAnchor && anchor instanceof HTMLIFrameElement ? anchor : null;
      const controls = paymentControls(scope, hostedField);
      if (controls.length || window === window.top) {
        // Keep links to the original controls, not their previously entered values.
        for (const { desc } of controls) delete desc.value;
        setTimeout(() => {
          if (pendingPayment?.id === message.requestId) pendingPayment = null;
        }, 5000);
        pendingPayment = { id: message.requestId, time: Date.now(), url: location.href, scope, controls, hostedField };
        sendRuntimeMessage({ cmd: "payment-frame", requestId: message.requestId,
          origins: window === window.top ? paymentFrameOrigins(scope) : [],
          kinds: controls.filter(c => c.payment).map(c => c.kind), billing: controls.some(c => !c.payment) });
      }
      return false;
    }
    if (message.cmd === "apply-card-frame") {
      if (window !== window.top && !prefs.allowPaymentIframes) return false;
      sendResponse({ cardFilled: applyPayment(message) });
      return false;
    }

    if (foreign) return false;

    if (message.cmd === "fill-item") {
      if (message.subFrameOnly && window === window.top) return false;
      const target = findPreferredField(message.kind);
      if (!target) {
        if (message.subFrameOnly) return false;
        sendResponse({ ok: false, error: "Aucun champ compatible détecté sur cette page." });
        return false;
      }
      if (message.passwordOverride) {
        fillPasswordValue(target, message.passwordOverride);
        sendResponse({ ok: true });
        return false;
      }
      if (message.kind === "identity") {
        revealAndFillIdentity(message.itemId, target);
        sendResponse({ ok: true });
        return false;
      }
      const detailed = detect.classifyDetailedField(describeElement(target));
      const isTotp = detailed === "totp" || detailed === "totp-digit";
      revealAndFillLogin(message.itemId, target, isTotp, {
        startFlow: !isTotp,
        respectAutosubmitOnTotp: isTotp,
      });
      sendResponse({ ok: true });
      return false;
    }

    if (message.cmd === "fill-totp-code") {
      if ((message.origin && message.origin !== location.origin) ||
          (detect.localProject(location.href) && message.origin !== location.origin)) return false;
      if (message.subFrameOnly && window === window.top) return false;
      const digits = String(message.code || "").replace(/\D/g, "");
      let targetEl = digits ? fillTotpOnPageAndGetTarget(digits) : null;

      // With a CAPTCHA or recovery field present, only an identified OTP
      // field is safe. Filtering these out could leave a lone username.
      if (!targetEl && digits && !collectFormControls(document).some(field =>
        detect.isCaptchaField(field) || isRecoveryField(field.element))) {
        const isPlainCodeInput = (el) => {
          if (!(el instanceof HTMLInputElement) || !isFieldVisible(el)) return false;
          const field = describeElement(el);
          if (field.deliveredCodeContext || detect.isCaptchaField(field)) return false;
          const t = (el.type || "text").toLowerCase();
          if (t !== "text" && t !== "tel" && t !== "number") return false;
          if ((el.getAttribute("role") || "").toLowerCase() === "searchbox") return false;
          const hint = `${el.name || ""} ${el.id || ""} ${el.placeholder || ""} ${el.getAttribute("aria-label") || ""}`.toLowerCase();
          return !/(search|recherch|filtr|filter)/.test(hint);
        };

        // Fallback 1: focused visible text/tel/number input
        if (isPlainCodeInput(document.activeElement)) {
          setControlValue(document.activeElement, digits);
          highlightFilledControl(document.activeElement);
          filledAt = Date.now();
          targetEl = document.activeElement;
        }

        // Fallback 2: sole visible text/tel/number input (or 6-8 digit boxes) inside the active modal
        if (!targetEl) {
          const activeModal = getActiveVisibleModal();
          if (activeModal) {
            const modalInputs = [...activeModal.querySelectorAll("input")].filter(isPlainCodeInput);
            if (modalInputs.length === 1) {
              setControlValue(modalInputs[0], digits);
              highlightFilledControl(modalInputs[0]);
              filledAt = Date.now();
              targetEl = modalInputs[0];
            } else if (
              modalInputs.length >= digits.length &&
              modalInputs.length <= 8 &&
              modalInputs.every((inp) => inp.maxLength === 1)
            ) {
              for (let i = 0; i < digits.length; i += 1) {
                setControlValue(modalInputs[i], digits[i]);
                highlightFilledControl(modalInputs[i]);
              }
              filledAt = Date.now();
              targetEl = modalInputs[0];
            }
          }
        }

        // Fallback 3: sole visible empty non-search text/tel/number input on the page
        if (!targetEl) {
          const pageInputs = [...document.querySelectorAll("input")].filter(
            (inp) => isPlainCodeInput(inp) && !inp.value,
          );
          if (pageInputs.length === 1) {
            setControlValue(pageInputs[0], digits);
            highlightFilledControl(pageInputs[0]);
            filledAt = Date.now();
            targetEl = pageInputs[0];
          }
        }
      }

      if (targetEl) {
        scanAndPlaceIcons();
        maybeAutoAdvanceTotp(targetEl);
        sendResponse({ ok: true, filled: true });
        return false;
      }
      if (message.subFrameOnly) return false;
      sendResponse({ ok: true, filled: false });
      return false;
    }

    if (message.cmd === "scan-qr-on-page") {
      scanPageForOtpQr({ force: true, allowCapture: true })
        .then((otp) => otp || scanManualTotpFromPage())
        .then((otp) => {
          if (otp) sendResponse({ ok: true, otp });
          else sendResponse({ ok: false, error: "Aucun QR code 2FA détecté sur cette page." });
        })
        .catch(() => sendResponse({ ok: false, error: "Erreur lors du scan du QR code." }));
      return true;
    }

    if (message.cmd === "scan-recovery-on-page") {
      const codes = collectRecoveryCodesOnPage({ requireContext: false });
      if (codes.length) sendResponse({ ok: true, codes });
      else sendResponse({ ok: false, error: "Aucun code de secours détecté sur cette page." });
      return false;
    }

    if (message.cmd === "shortcut-autofill") {
      const target = findPreferredField("login");
      if (!target) return false;
      openSuggestionsForField(target, { quickFillIfSingle: true, forceOpen: true, userAsked: true });
      return false;
    }

    return false;
    });
  }

  function findPreferredField(kind) {
    const activeModal = getActiveVisibleModal();
    if (
      currentField &&
      currentField.isConnected &&
      isFieldVisible(currentField) && !isApiInput(currentField) &&
      (!activeModal || composedContains(activeModal, currentField))
    ) {
      return currentField;
    }

    const pickFromScope = (scope) => {
      const controls = collectFormControls(scope);
      const structured = detect.pickStructuredFields(controls);
      if (kind === "identity") {
        const firstIdentity = Object.values(structured.identity).find(Boolean);
        return firstIdentity?.element || null;
      }
      if (kind === "card") {
        const firstCard = Object.values(structured.card).find(Boolean);
        return firstCard?.element || null;
      }
      return (
        structured.login.password?.element ||
        structured.login.username?.element ||
        structured.login.totp?.element ||
        structured.login.totpDigits[0]?.element ||
        null
      );
    };

    if (activeModal) {
      const modalTarget = pickFromScope(activeModal);
      if (modalTarget) return modalTarget;
    }
    return pickFromScope(document);
  }

  // Watch dynamic SPA DOM updates
  function scheduleTokenScan() {
    if (tokenScanTimer) return;
    tokenScanTimer = window.setTimeout(() => {
      tokenScanTimer = 0;
      scanApiTokens();
    }, 400);
  }

  function apiTokenContext(el) {
    const bits = [];
    if (el instanceof Element) {
      bits.push(
        el.getAttribute("aria-label") || "",
        el.getAttribute("placeholder") || "",
        el.getAttribute("name") || "",
        el.getAttribute("id") || "",
        el.getAttribute("title") || "",
      );
      const label = el.closest("label");
      if (label) bits.push((label.innerText || "").slice(0, 180));
      const parent = el.parentElement;
      if (parent) bits.push((parent.innerText || "").slice(0, 280));
    }
    const heading = document.querySelector("h1, h2");
    if (heading) bits.push((heading.innerText || "").slice(0, 120));
    return bits.join(" ");
  }

  function offerAnchor(el) {
    const parent = el.parentElement;
    if (!parent || parent === document.body || parent === document.documentElement) return el;
    const kids = [...parent.children].filter((child) => child.dataset.lvTokenOffer !== "1");
    const box = parent.getBoundingClientRect();
    if (kids.length <= 4 && box.height > 0 && box.height < 140) return parent;
    return el;
  }

  function placeApiTokenOffer(el, token) {
    if (offeredApiTokens.has(token) || dismissedApiTokens.has(token)) return;
    const anchor = offerAnchor(el);
    if (anchor.nextElementSibling?.dataset.lvTokenOffer === "1") {
      offeredApiTokens.add(token);
      return;
    }
    offeredApiTokens.add(token);
    const dark = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
    const row = document.createElement("div");
    row.dataset.lvTokenOffer = "1";
    row.style.cssText = "display:flex;align-items:center;gap:8px;margin:8px 0;font:600 13px/1.2 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;";
    const saveBtn = document.createElement("button");
    saveBtn.type = "button";
    saveBtn.textContent = "Enregistrer dans LocalVault";
    saveBtn.style.cssText = `border:0;border-radius:8px;background:${ACCENT};color:#fff;padding:8px 12px;cursor:pointer;font:inherit;`;
    const dismissBtn = document.createElement("button");
    dismissBtn.type = "button";
    dismissBtn.textContent = "×";
    dismissBtn.title = "Ne pas enregistrer";
    dismissBtn.setAttribute("aria-label", "Ne pas enregistrer cette clé");
    dismissBtn.style.cssText = `border:0;background:transparent;color:${dark ? "#a1a1a6" : "#6e6e73"};font-size:18px;width:28px;height:28px;border-radius:999px;cursor:pointer;`;
    const stop = (event) => {
      event.preventDefault();
      event.stopPropagation();
    };
    saveBtn.addEventListener("click", (event) => {
      stop(event);
      const title = detect.inferBrandTitleFromUrl(location.href) || location.hostname.replace(/^www\./, "") || "Clé API";
      saveBtn.disabled = true;
      sendRuntimeMessage(
        {
          cmd: "save",
          kind: "api",
          title,
          password: token,
          url: location.href,
        },
        (res) => {
          if (res && res.ok !== false) {
            row.replaceChildren();
            const done = document.createElement("span");
            done.textContent = "Enregistré dans LocalVault";
            done.style.cssText = `color:${dark ? "#8ee0b0" : "#137333"};font:600 13px/1.2 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;`;
            row.append(done);
            return;
          }
          saveBtn.disabled = false;
          showSaveToast(res?.error || "Déverrouillez LocalVault pour enregistrer cette clé.");
        },
      );
    });
    dismissBtn.addEventListener("click", (event) => {
      stop(event);
      dismissedApiTokens.add(token);
      row.remove();
    });
    row.append(saveBtn, dismissBtn);
    anchor.insertAdjacentElement("afterend", row);
  }

  function scanApiTokens() {
    if (
      foreign ||
      pageExcluded ||
      !prefs.desktopIntegration ||
      !prefs.showSaveBanner ||
      hostStatus.browser_autofill_only ||
      !document.body
    ) {
      return;
    }
    const seen = new Set();
    /** @type {Element[]} */
    const candidates = [];
    const push = (el) => {
      if (!(el instanceof Element) || seen.has(el) || candidates.length >= 40) return;
      if (el.closest("[data-lv-token-offer]")) return;
      if (popupHost.contains(el) || bannerHost.contains(el) || badgesHost.contains(el) || quickHost.contains(el)) return;
      seen.add(el);
      candidates.push(el);
    };
    for (const el of document.querySelectorAll("input, textarea, code, pre, kbd, samp")) {
      push(el);
    }
    let placed = document.querySelectorAll("[data-lv-token-offer]").length;
    for (const el of candidates) {
      if (placed >= 3) break;
      let value = "";
      if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
        if (el.type === "password" || el.type === "hidden" || el.type === "file") continue;
        value = el.value || "";
      } else {
        value = (el.textContent || "").trim();
        if (value.length > 500) continue;
      }
      const token = detect.findApiToken(value, apiTokenContext(el));
      if (!token || dismissedApiTokens.has(token) || offeredApiTokens.has(token)) continue;
      placeApiTokenOffer(el, token);
      placed += 1;
    }
  }

  document.addEventListener("transitionend", onFieldAnimationEnd, true);
  document.addEventListener("animationend", onFieldAnimationEnd, true);
  window.addEventListener("scrollend", checkQuickTarget, true);
  window.addEventListener("resize", checkQuickTarget);

  // Client-side routing can change just the query string without a DOM edit.
  window.navigation?.addEventListener("currententrychange", (event) => {
    if (!isRuntimeAlive() || event.from?.url === location.href) return;
    closeQuickSignIn(false, quickTarget?.isConnected);
    closeRecoveryOffer();
    recoveryBatch = null;
    if (detect.isRecoveryCodesPage(location.href) && (saveOffer || activeSaveCandidate)) {
      dismissSaveFloatingBanner(false);
    }
    scheduleRecoveryScan();
    scheduleQuickSignInCheck();
  });

  // Back on the page after unlocking LocalVault in the toolbar popup or the app.
  window.addEventListener("focus", () => {
    if (!isRuntimeAlive()) return;
    checkQuickTarget();
    scheduleRecoveryScan();
    if (quickHost.isConnected) return;
    quickOpeningRetries = 0;
    scheduleQuickSignInCheck();
  });

  domObserver = new MutationObserver((records) => {
    if (!isRuntimeAlive()) return;
    if (quickTarget && !quickTarget.isConnected) closeQuickSignIn(false);
    if (popupHost.parentNode === dialogLayer && !currentField?.isConnected) closePopup();
    scheduleScan();
    scheduleQrScan();
    scheduleRecoveryScan();
    scheduleQuickSignInCheck();
    scheduleOtpConfirmationCheck();
    scheduleLoginFlowCheck();
    const ownChange = records.every((record) => {
      const target = record.target;
      return target instanceof Element && Boolean(target.closest("[data-lv-token-offer]"));
    });
    if (!ownChange) scheduleTokenScan();
  });
  if (document.body) {
    domObserver.observe(document.body, { childList: true, subtree: true });
  }
  scheduleTokenScan();

  // --- WebAuthn Passkey Modal & Bridge (create + get) ---
  let activePasskeyOverlay = null;
  let activePasskeyReqId = null;
  let cleanupPasskeyKey = null;

  /**
   * Asks LocalVault on the computer. A locked account opens the app on its unlock screen; an
   * open one only needs Touch ID, over the browser.
   * @returns {Promise<boolean>}
   */
  async function unlockViaApp(active) {
    const started = await sendRuntimeMessageAsync({ cmd: "unlock_via_app", fromPage: true });
    if (!started?.pending || !started.request_id) return false;
    const requestId = String(started.request_id);
    const deadline = Date.now() + 130_000;
    while (active() && Date.now() < deadline) {
      await new Promise(resolve => setTimeout(resolve, 1000));
      if (!active() || !isRuntimeAlive()) return false;
      const response = await sendRuntimeMessageAsync({cmd:"app_unlock_state", requestId});
      if (response?.state === "pending") continue;
      if (response?.state !== "ended") return false;
      const status = await sendRuntimeMessageAsync({cmd:"status"});
      return Boolean(status?.unlocked);
    }
    return false;
  }

  function sendRuntimeMessageAsync(payload) {
    return new Promise((resolve) => {
      if (!isRuntimeAlive()) {
        resolve({ ok: false, offline: true });
        return;
      }
      sendRuntimeMessage(payload, (res) => resolve(res || { ok: false }));
    });
  }

  function closePasskeyOverlay() {
    cleanupPasskeyKey?.();
    cleanupPasskeyKey = null;
    if (activePasskeyOverlay) {
      activePasskeyOverlay.remove();
      activePasskeyOverlay = null;
    }
    activePasskeyReqId = null;
  }

  function replyPasskey(reqId, detail) {
    if (activePasskeyReqId === reqId) {
      closePasskeyOverlay();
    }
    window.dispatchEvent(
      new CustomEvent("lv-passkey-response", {
        detail: { ...detail, reqId },
      }),
    );
  }

  window.addEventListener("lv-passkey-cancel", (event) => {
    const reqId = event?.detail?.reqId;
    if (reqId && reqId === activePasskeyReqId) {
      closePasskeyOverlay();
    }
  });

  function mountPasskeyModal(reqId, onCancel, conditional) {
    closePasskeyOverlay();
    activePasskeyReqId = reqId;
    if (!conditional) closeQuickSignIn(false);
    const host = document.createElement("div");
    host.setAttribute("data-lv-passkey-modal", "1");
    host.style.cssText =
      "position:fixed;inset:0;z-index:2147483647;display:flex;align-items:flex-start;justify-content:flex-end;padding:18px;pointer-events:auto;background:rgba(15,23,42,0.18);backdrop-filter:blur(2px);";
    if (conditional) {
      host.style.cssText = "position:fixed;top:14px;left:50%;transform:translateX(-50%);z-index:2147483647;";
    }
    const shadow = host.attachShadow({ mode: "closed" });
    const style = document.createElement("style");
    style.textContent = `
      :host { all: initial; font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", Roboto, sans-serif; }
      * { box-sizing: border-box; }
      .card {
        width: 386px; max-width: calc(100vw - 36px);
        background: #ffffff; color: #0f172a;
        border: 1px solid rgba(15, 23, 42, 0.12);
        border-radius: 16px;
        box-shadow: 0 22px 54px rgba(15, 23, 42, 0.24), 0 4px 14px rgba(15, 23, 42, 0.1);
        max-height: calc(100dvh - 36px); overflow-y: auto;
        animation: lvPkIn 140ms ease-out;
      }
      .use-passkey, .more-passkeys { border:0; cursor:pointer; font-family:inherit; font-size:12px; }
      .use-passkey { display:flex; align-items:center; gap:5px; background:#edf3ff; color:#064db8; padding:7px 10px; border-radius:20px; font-weight:600; }
      .more-passkeys { width:100%; background:#fff; color:#475569; padding:6px; }
      @keyframes lvPkIn {
        from { opacity: 0; transform: translateY(-8px) scale(0.985); }
        to { opacity: 1; transform: translateY(0) scale(1); }
      }
      .head {
        display: flex; align-items: center; gap: 10px;
        padding: 14px 16px 12px;
        border-bottom: 1px solid rgba(15, 23, 42, 0.08);
      }
      .head-text { flex: 1; min-width: 0; }
      .title { font-size: 14px; font-weight: 700; line-height: 1.25; margin: 0; color: #0f172a; }
      .sub { font-size: 12px; color: #64748b; margin: 2px 0 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
      .close-btn {
        width: 28px; height: 28px; border-radius: 8px; border: 0; background: transparent;
        color: #64748b; cursor: pointer; font-size: 18px; line-height: 1; display: grid; place-items: center;
      }
      .close-btn:hover { background: rgba(15, 23, 42, 0.06); color: #0f172a; }
      .body { padding: 14px 16px; display: flex; flex-direction: column; gap: 10px; }
      .info-meta { min-width: 0; flex: 1; }
      .info-primary { font-size: 13.5px; font-weight: 600; color: #0f172a; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
      .info-secondary { font-size: 12px; color: #64748b; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; margin-top: 2px; }
      .pk-list { display: flex; flex-direction: column; gap: 6px; max-height: 210px; overflow-y: auto; }
      .pk-item {
        width: 100%; text-align: left; cursor: pointer;
        display: flex; align-items: center; gap: 10px;
        padding: 10px 12px; border-radius: 11px;
        border: 1px solid rgba(15, 23, 42, 0.12); background: #ffffff; color: #0f172a;
        transition: background 120ms, border-color 120ms;
      }
      .pk-item:hover { background: #eff6ff; border-color: #2563eb; }
      .pk-item:disabled { opacity: 0.6; cursor: wait; }
      .dot { width: 8px; height: 8px; border-radius: 999px; flex: 0 0 auto; }
      .err { font-size: 12px; color: #b91c1c; background: #fef2f2; border: 1px solid #fecaca; border-radius: 9px; padding: 8px 10px; }
      .actions { display: flex; flex-direction: column; gap: 8px; padding: 0 16px 16px; }
      .btn {
        width: 100%; height: 38px; border-radius: 10px; border: 0;
        font-size: 13.5px; font-weight: 600; cursor: pointer;
        display: inline-flex; align-items: center; justify-content: center; gap: 8px;
      }
      .btn:disabled { opacity: 0.6; cursor: wait; }
      .btn-primary { background: #2563eb; color: #ffffff; }
      .btn-primary:hover:not(:disabled) { background: #1d4ed8; }
      .note { font-size: 11.5px; color: #64748b; text-align: center; line-height: 1.4; }
    `;
    const card = document.createElement("div");
    card.className = "card";
    card.hidden = conditional;
    card.setAttribute("role", "dialog");
    card.setAttribute("aria-label", "LocalVault");
    // Closed shadow trees retarget even clicks inside the dialog to the host.
    card.addEventListener("click", event => event.stopPropagation());
    shadow.append(style, card);

    const onKeyDown = (e) => {
      if (e.key === "Escape") {
        document.removeEventListener("keydown", onKeyDown, true);
        onCancel();
      }
    };
    document.addEventListener("keydown", onKeyDown, true);
    host.addEventListener("click", (e) => {
      if (e.target === host) {
        document.removeEventListener("keydown", onKeyDown, true);
        onCancel();
      }
    });

    (document.documentElement || document.body).appendChild(host);
    activePasskeyOverlay = host;
    cleanupPasskeyKey = () => document.removeEventListener("keydown", onKeyDown, true);
    return {card};
  }

  function createPasskeyIconSvg(size = 16) {
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns, "svg");
    svg.setAttribute("width", String(size));
    svg.setAttribute("height", String(size));
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("fill", "none");
    svg.setAttribute("stroke", "currentColor");
    svg.setAttribute("stroke-width", "2");
    svg.setAttribute("stroke-linecap", "round");
    svg.setAttribute("stroke-linejoin", "round");
    const circle = document.createElementNS(ns, "circle");
    circle.setAttribute("cx", "7.5");
    circle.setAttribute("cy", "15.5");
    circle.setAttribute("r", "5.5");
    const p1 = document.createElementNS(ns, "path");
    p1.setAttribute("d", "m21 2-9.6 9.6");
    const p2 = document.createElementNS(ns, "path");
    p2.setAttribute("d", "m15.5 7.5 3 3L22 7l-3-3");
    svg.append(circle, p1, p2);
    return svg;
  }

  const passkeyText = Object.fromEntries(Object.entries({
    loading: ["Loading LocalVault…", "Chargement de LocalVault…", "Cargando LocalVault…", "Caricamento di LocalVault…", "LocalVault wird geladen…", "A carregar LocalVault…"],
    options: ["Other options", "Autres options", "Otras opciones", "Altre opzioni", "Weitere Optionen", "Outras opções"],
    verificationFailed: ["Verification in LocalVault did not complete.", "La vérification dans LocalVault n’a pas abouti.", "No se completó la verificación en LocalVault.", "Verifica in LocalVault non completata.", "Überprüfung in LocalVault nicht abgeschlossen.", "A verificação no LocalVault não foi concluída."],
    update: ["Update the LocalVault desktop app to use passkeys.", "Mettez à jour l’application LocalVault sur votre ordinateur pour utiliser les clés d’accès.", "Actualiza la aplicación de escritorio LocalVault para usar llaves de acceso.", "Aggiorna l’app desktop LocalVault per usare le passkey.", "Aktualisiere die LocalVault-Desktop-App, um Passkeys zu verwenden.", "Atualize a aplicação LocalVault no computador para usar chaves de acesso."],
    destination: ["Destination vault", "Coffre de destination", "Bóveda de destino", "Cassaforte di destinazione", "Zieltresor", "Cofre de destino"],
    noUsername: ["No username", "Sans identifiant", "Sin usuario", "Senza nome utente", "Kein Benutzername", "Sem nome de utilizador"],
    personal: ["Personal", "Personnel", "Personal", "Personale", "Privat", "Pessoal"],
    saveTitle: ["Save a passkey?", "Enregistrer la clé d’accès ?", "¿Guardar la llave de acceso?", "Salvare la passkey?", "Passkey speichern?", "Guardar a chave de acesso?"],
    save: ["Save", "Enregistrer", "Guardar", "Salva", "Speichern", "Guardar"],
    newItem: ["New item", "Nouvel élément", "Nuevo elemento", "Nuovo elemento", "Neues Objekt", "Novo elemento"],
    updateItem: ["Update existing item", "Mettre à jour l’élément existant", "Actualizar elemento existente", "Aggiorna elemento esistente", "Vorhandenes Objekt aktualisieren", "Atualizar elemento existente"],
    cancel: ["Cancel", "Annuler", "Cancelar", "Annulla", "Abbrechen", "Cancelar"],
    signIn: ["Use a passkey", "Utiliser une clé d’accès", "Usar una llave de acceso", "Usa una passkey", "Passkey verwenden", "Usar uma chave de acesso"],
    unlock: ["Unlock LocalVault", "Déverrouiller LocalVault", "Desbloquear LocalVault", "Sblocca LocalVault", "LocalVault entsperren", "Desbloquear o LocalVault"],
    retry: ["Try again", "Réessayer", "Reintentar", "Riprova", "Erneut versuchen", "Tentar novamente"],
    unavailable: ["LocalVault is unavailable.", "LocalVault est indisponible.", "LocalVault no está disponible.", "LocalVault non è disponibile.", "LocalVault ist nicht verfügbar.", "O LocalVault está indisponível."],
    empty: ["No matching passkey in LocalVault.", "Aucune clé d’accès correspondante dans LocalVault.", "No hay una llave de acceso compatible en LocalVault.", "Nessuna passkey corrispondente in LocalVault.", "Kein passender Passkey in LocalVault.", "Não há uma chave de acesso correspondente no LocalVault."],
    readOnly: ["No writable vault is available.", "Aucun coffre accessible en écriture.", "No hay una bóveda con permiso de escritura.", "Nessuna cassaforte disponibile in scrittura.", "Kein Tresor mit Schreibzugriff verfügbar.", "Nenhum cofre disponível para escrita."],
    unsupported: ["LocalVault doesn’t support this request.", "LocalVault ne prend pas en charge cette demande.", "LocalVault no admite esta solicitud.", "LocalVault non supporta questa richiesta.", "LocalVault unterstützt diese Anfrage nicht.", "O LocalVault não oferece suporte a esta solicitação."],
  }).map(([key, translations]) => [key, translations[Math.max(0, cardLocale)]]));

  // The address typed at sign-up: many sites give the passkey an opaque user name instead.
  // Sites freeze the form meanwhile, so read-only fields count. Two addresses are ambiguous.
  function signupEmail(detail) {
    const plausible = value => /^[^\s@<>,;]+@[^\s@<>,;]+\.[^\s@<>,;]+$/.test(value) && value.length <= 254;
    if (plausible(detail.userName.trim())) return "";
    const typed = new Set();
    for (const input of queryOpen(document, "input")) {
      const value = input.value.trim();
      if (!["email", "text"].includes(input.type) || !plausible(value) || !isElementVisible(input) ||
          detect.classifyDetailedField(describeElement(input)) !== "email") continue;
      typed.add(value.toLowerCase());
    }
    if (typed.size) return typed.size === 1 ? [...typed][0] : "";
    const display = String(detail.userDisplayName || "").trim();
    return plausible(display) ? display : "";
  }

  function passkeyButton(label, action, style) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = style;
    button.textContent = label;
    button.addEventListener("click", action);
    return button;
  }

  async function handlePasskeyRequest(detail) {
    const {reqId, rpId} = detail;
    const creating = detail.kind === "create";
    const email = creating ? signupEmail(detail) : "";
    const finish = (action, data) => {
      if (activePasskeyReqId !== reqId) return;
      replyPasskey(reqId, {action, data});
    };
    const conditional = !creating && detail.conditional === true;
    const {card} = mountPasskeyModal(reqId, () => finish("cancel"), conditional);
    const active = () => activePasskeyReqId === reqId && card.isConnected;
    const error = document.createElement("div");
    error.className = "err";
    error.setAttribute("role", "alert");
    error.hidden = true;

    function sign(key) {
      return perform({
        cmd:"passkey_assert", accountId:key.account_id, itemId:key.item_id, credentialId:key.credential_id,
        rpId, challengeB64:detail.challengeB64,
      });
    }

    function suggest(keys) {
      closeQuickSignIn(false);
      const first = keys[0];
      const pill = document.createElement("div");
      pill.className = "head";
      const account = document.createElement("div");
      account.className = "info-meta";
      const title = document.createElement("div");
      title.className = "info-primary";
      title.textContent = first.title || rpId;
      const user = document.createElement("div");
      user.className = "info-secondary";
      user.textContent = first.user_name || first.user_display_name;
      user.title = user.textContent;
      account.append(title, user);
      const use = passkeyButton(passkeyText.signIn, () => sign(first), "use-passkey");
      use.prepend(createPasskeyIconSvg());
      const cancel = passkeyButton("×", () => finish("cancel"), "close-btn");
      cancel.setAttribute("aria-label", passkeyText.cancel);
      pill.append(vaultMark(22, "LocalVault"), account, use, cancel);
      const more = passkeyButton(passkeyText.options, () => frame("", null, keys), "more-passkeys");
      card.replaceChildren(pill, more, error);
      card.hidden = false;
    }

    function frame(message, retry, keys = []) {
      if (conditional && card.hidden) return finish("empty");
      const header = document.createElement("div");
      header.className = "head";
      const title = document.createElement("div");
      title.className = "head-text title";
      title.textContent = creating ? passkeyText.saveTitle : passkeyText.signIn;
      const cancel = passkeyButton("×", () => finish("cancel"), "close-btn");
      cancel.setAttribute("aria-label", passkeyText.cancel);
      header.append(vaultMark(22, "LocalVault"), title, cancel);
      const body = document.createElement("div");
      body.className = "body";
      const site = document.createElement("div");
      site.className = "sub";
      site.textContent = "LocalVault · " + rpId;
      body.append(site);
      if (message) body.append(document.createTextNode(message));
      if (keys.length) {
        const list = document.createElement("div");
        list.className = "pk-list";
        for (const key of keys) {
          const row = passkeyButton("", () => sign(key), "pk-item");
          const account = document.createElement("div");
          account.className = "info-meta";
          const user = document.createElement("div");
          user.className = "info-primary";
          user.textContent = key.user_name || key.user_display_name || key.title;
          const source = document.createElement("div");
          source.className = "info-secondary";
          source.textContent = [key.title, key.account_name].filter(Boolean).join(" · ");
          account.append(user, source);
          row.append(createPasskeyIconSvg(18), account);
          list.append(row);
        }
        body.append(list);
      }
      card.replaceChildren(header, body, error);
      if (retry) {
        const actions = document.createElement("div");
        actions.className = "actions";
        actions.append(passkeyButton(retry, () => refresh(retry === passkeyText.unlock), "btn btn-primary"));
        card.append(actions);
      }
    }

    async function submit(command) {
      if (!detail.verificationRequired) return sendRuntimeMessageAsync(command);
      const approval = await sendRuntimeMessageAsync({cmd:"passkey_verify", rpId, accountId:command.accountId});
      if (!approval?.pending || !approval.request_id) return {ok:false, verification_failed:true};
      const verificationId = approval.request_id;
      while (active()) {
        const response = await sendRuntimeMessageAsync({...command, verificationRequired:true, verificationId});
        if (!response?.pending) return response;
        await new Promise(resolve => setTimeout(resolve, 600));
      }
      await sendRuntimeMessageAsync({cmd:"browser_unlock_cancel", requestId:verificationId});
      return {ok:false};
    }

    async function perform(command) {
      if (!active() || card.inert) return;
      card.inert = true;
      error.hidden = true;
      const response = await submit(command);
      if (!active()) return;
      card.inert = false;
      if (response?.locked || response?.browser_locked) return frame("", passkeyText.unlock);
      const valid = response?.ok !== false && response?.credential_id_b64 &&
        response.client_data_json_b64 && response.authenticator_data_b64 &&
        (creating ? response.attestation_object_b64 && response.public_key_spki_b64 &&
          response.account_id === command.accountId && response.vault_id === command.vaultId && response.item_id &&
          (!command.itemId || command.itemId === response.item_id)
          : response.signature_b64 && response.credential_id_b64 === command.credentialId);
      if (!valid) {
        if (/existe déjà/i.test(response?.error || "")) return finish("duplicate");
        error.textContent = response?.verification_failed ? passkeyText.verificationFailed
          : /commande inconnue|unknown command/i.test(response?.error || "") ? passkeyText.update
          : passkeyText.unavailable;
        error.hidden = false;
        return;
      }
      // Only public WebAuthn fields may cross into the page.
      const fields = ["credential_id_b64", "client_data_json_b64", "authenticator_data_b64",
        "attestation_object_b64", "public_key_spki_b64", "public_key_algorithm", "signature_b64", "user_handle_b64"];
      finish("ok", Object.fromEntries(fields.map(key => [key, response[key]])));
    }

    function chooseDestination(vaults, matches) {
      // The same shared vault may appear in several accounts. Keep both identities
      // in the picker and resolve the native UUIDs only after the user chooses.
      const writable = vaults.filter(v => v?.id && v.account_id && !v.autofill_only &&
        ["owner", "coowner", "admin", "manager", "editor"].includes(v.role))
        .map(v => ({...v, nativeId:v.id, id:JSON.stringify([v.account_id, v.id])}));
      if (!writable.length) return frame(passkeyText.readOnly, passkeyText.retry);
      const eligible = matches.filter(item => item?.id && item.kind === "login" &&
        !item.archived && !item.autofill_only && writable.some(v =>
          v.nativeId === item.vault_id && item.account_id === v.account_id))
        .map(item => ({...item, nativeId:item.id, id:JSON.stringify([item.account_id, item.id]),
          vault_id:JSON.stringify([item.account_id, item.vault_id])}));
      const username = detail.userName.trim().toLowerCase();
      const exact = eligible.filter(item => username && item.username?.trim().toLowerCase() === username);
      const existingItem = exact.length === 1 ? exact[0] : null;
      const prompt = LocalVaultSavePrompt({
        passkey:passkeyText,
        candidate:{url:location.origin, username:detail.userName},
        existingItem, vaults:writable, domainMatches:eligible,
        title:detail.rpName || rpId, brand:globalThis.LocalVaultBrandIcon.forHost(location.hostname),
        note:[rpId, email || detail.userName].filter(Boolean).join(" · "),
      }, event => {
        if (!active() || card.inert) return;
        if (event.type === "dismiss") return finish("cancel");
        if (event.type !== "register") return;
        const vault = writable.find(v => v.id === event.vaultId);
        if (!vault) return;
        const target = eligible.find(item => item.id === event.itemId && item.vault_id === vault.id);
        if (event.itemId && !target) return;
        perform({
          cmd:"passkey_create", rpId, rpName:detail.rpName, userName:detail.userName,
          userDisplayName:detail.userDisplayName, email, userHandleB64:detail.userHandleB64,
          challengeB64:detail.challengeB64, excludeCredentialIds:detail.excludeCredentialIds,
          vaultId:vault.nativeId, accountId:vault.account_id, itemId:target?.nativeId, newItem:!target,
        });
      }, true);
      card.replaceChildren(prompt, error);
    }

    async function refresh(unlock = false) {
      if (!active() || card.inert) return;
      card.inert = true;
      error.hidden = true;
      try {
        if (detail.unsupported) return frame(passkeyText.unsupported);
        if (unlock) {
          const unlocked = await unlockViaApp(active);
          if (!active()) return;
          if (!unlocked) return frame(passkeyText.verificationFailed, passkeyText.unlock);
        }
        const status = await sendRuntimeMessageAsync({cmd:"status"});
        if (!active()) return;
        if (status?.offline || status?.hostMissing || status?.exists === false) {
          return frame(passkeyText.unavailable, passkeyText.retry);
        }
        if (!status?.unlocked) return frame("", passkeyText.unlock);
        if (!creating) {
          const list = await sendRuntimeMessageAsync({
            cmd:"passkey_list", rpId, allowCredentialIds:detail.allowCredentialIds,
          });
          if (!active()) return;
          if (!Array.isArray(list?.passkeys) || list.ok === false) return frame(passkeyText.unavailable, passkeyText.retry);
          if (!list.passkeys.length) return frame(passkeyText.empty, passkeyText.retry);
          if (conditional) return suggest(list.passkeys);
          return frame("", null, list.passkeys);
        }
        if (status.browser_autofill_only) return frame(passkeyText.readOnly, passkeyText.retry);
        const [vaults, logins] = await Promise.all([
          sendRuntimeMessageAsync({cmd:"passkey_vaults", rpId}),
          sendRuntimeMessageAsync({cmd:"matches", url:location.href}),
        ]);
        if (!active()) return;
        if (!Array.isArray(vaults?.vaults) || vaults.ok === false || !Array.isArray(logins?.matches) ||
            logins.ok === false || logins.accounts_opening) return frame(passkeyText.unavailable, passkeyText.retry);
        chooseDestination(vaults.vaults, logins.matches);
      } catch {
        if (active()) frame(passkeyText.unavailable, passkeyText.retry);
      } finally {
        if (active()) card.inert = false;
      }
    }
    if (!conditional) frame(passkeyText.loading);
    await refresh();
  }

  window.addEventListener("pagehide", () => {
    if (activePasskeyReqId) replyPasskey(activePasskeyReqId, {action:"cancel"});
  });

  window.addEventListener("lv-passkey-request", event => {
    const detail = structuredClone(event.detail);
    if (window !== window.top || !detail?.reqId || !["create", "get"].includes(detail.kind)) return;
    if (typeof detail.rpId !== "string" || (detail.kind === "create" && typeof detail.userName !== "string")) {
      return replyPasskey(detail.reqId, {action:"error"});
    }
    if (pageExcluded || !prefs.desktopIntegration) return replyPasskey(detail.reqId, {action:"fallback"});
    if (detail.conditional && (activePasskeyReqId || prefs.showQuickSignInBanner === false)) {
      return replyPasskey(detail.reqId, {action:"empty"});
    }
    if (activePasskeyReqId) replyPasskey(activePasskeyReqId, {action:"cancel"});
    handlePasskeyRequest(detail).catch(() => {
      if (activePasskeyReqId === detail.reqId) replyPasskey(detail.reqId, {action:"error"});
    });
  });
})();
