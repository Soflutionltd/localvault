const detect = globalThis.LocalVaultDetect;

function foreignFrame() {
  if (window.top === window) return false;
  try {
    return detect.inCrossOriginFrame(false, window.location.origin, window.parent.location.origin);
  } catch {
    return detect.inCrossOriginFrame(true, window.location.origin, "");
  }
}

function generateStrongPassword(length = 20) {
  const lower = "abcdefghijkmnopqrstuvwxyz";
  const upper = "ABCDEFGHJKLMNPQRSTUVWXYZ";
  const digits = "23456789";
  const symbols = "!@#$%&*+-=?_";
  const all = lower + upper + digits + symbols;

  function pick(alphabet) {
    const max = Math.floor(256 / alphabet.length) * alphabet.length;
    const buf = new Uint8Array(1);
    while (true) {
      crypto.getRandomValues(buf);
      if (buf[0] < max) return alphabet[buf[0] % alphabet.length];
    }
  }

  const chars = [pick(lower), pick(upper), pick(digits), pick(symbols)];
  while (chars.length < length) chars.push(pick(all));
  for (let i = chars.length - 1; i > 0; i -= 1) {
    const buf = new Uint8Array(1);
    const max = Math.floor(256 / (i + 1)) * (i + 1);
    let rand = 0;
    while (true) {
      crypto.getRandomValues(buf);
      if (buf[0] < max) {
        rand = buf[0] % (i + 1);
        break;
      }
    }
    [chars[i], chars[rand]] = [chars[rand], chars[i]];
  }
  return chars.join("");
}

if (!foreignFrame()) {
  const host = document.createElement("div");
  host.style.cssText = "all: initial; position: fixed; z-index: 2147483647;";
  const shadow = host.attachShadow({ mode: "closed" });
  let remembered = null;
  let filledAt = 0;
  let rules = "";
  let activeIndex = 0;
  /** @type {Array<{id: string, title: string, username: string, has_totp?: boolean}>} */
  let matches = [];
  let currentField = null;
  let showGenerateOption = false;

  fetch(chrome.runtime.getURL("public_suffix_list.dat"))
    .then((response) => response.text())
    .then((text) => {
      rules = text;
    })
    .catch(() => {
      rules = "";
    });

  function isNewPasswordContext(field) {
    const auto = (field.autocomplete || "").toLowerCase();
    if (auto === "new-password") return true;
    const root = field.form || document.body;
    return field.type === "password" && detect.isSignup(root?.innerText || "");
  }

  document.addEventListener("focusin", (event) => {
    const target = event.target;
    if (!(target instanceof HTMLInputElement)) return;
    const field = describe(target);
    const kind = detect.classifyField(field);
    if (kind === "ignore") return;
    currentField = target;
    showGenerateOption = isNewPasswordContext(target);
    const pending = detect.readRemembered(remembered, Date.now());
    if (kind === "totp" && pending) {
      revealAndFill(pending, target, true);
      return;
    }
    askMatches(target);
  });

  document.addEventListener("mousedown", (event) => {
    if (!shadow.querySelector("[data-popup]")) return;
    const target = event.target;
    if (target === host || target === currentField) return;
    closePopup();
  });

  window.addEventListener("scroll", () => {
    if (currentField && shadow.querySelector("[data-popup]")) place(currentField);
  }, true);

  window.addEventListener("resize", () => {
    if (currentField && shadow.querySelector("[data-popup]")) place(currentField);
  });

  document.addEventListener("submit", (event) => {
    if (Date.now() - filledAt < 2000) return;
    const form = event.target;
    if (!(form instanceof HTMLFormElement)) return;
    const password = form.querySelector('input[type="password"]');
    if (!(password instanceof HTMLInputElement) || !password.value) return;
    const username = form.querySelector('input[type="email"], input[type="text"]');
    chrome.runtime.sendMessage({
      cmd: "save-candidate",
      title: document.title,
      username: username instanceof HTMLInputElement ? username.value : "",
      password: password.value,
      url: location.href,
    });
  }, true);

  document.addEventListener("keydown", (event) => {
    if (!shadow.querySelector("[data-popup]")) return;
    const total = matches.length + (showGenerateOption ? 1 : 0);
    if (event.key === "ArrowDown") {
      event.preventDefault();
      activeIndex = Math.min(Math.max(0, total - 1), activeIndex + 1);
      paint();
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      activeIndex = Math.max(0, activeIndex - 1);
      paint();
    } else if (event.key === "Enter") {
      if (matches[activeIndex]) {
        event.preventDefault();
        choose(matches[activeIndex]);
      } else if (showGenerateOption && activeIndex === matches.length) {
        event.preventDefault();
        fillGeneratedPassword();
      }
    } else if (event.key === "Escape") {
      closePopup();
    }
  });

  chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
    if (message.cmd === "fill-item") {
      const target = findTargetField();
      if (!target) {
        sendResponse({ ok: false, error: "Aucun champ de connexion détecté sur cette page." });
        return false;
      }
      if (message.passwordOverride) {
        fillPasswordValue(target, message.passwordOverride);
        sendResponse({ ok: true });
        return false;
      }
      const isTotp = detect.classifyField(describe(target)) === "totp";
      revealAndFill(message.itemId, target, isTotp);
      sendResponse({ ok: true });
      return false;
    }

    if (message.cmd === "shortcut-autofill") {
      const target = findTargetField();
      if (!target) return false;
      currentField = target;
      chrome.runtime.sendMessage({ cmd: "matches", url: location.href }, (response) => {
        const list = response && Array.isArray(response.matches) ? response.matches : [];
        if (list.length === 1) {
          const isTotp = detect.classifyField(describe(target)) === "totp";
          revealAndFill(list[0].id, target, isTotp);
        } else if (list.length > 1) {
          matches = list;
          activeIndex = 0;
          place(target);
          paint();
        }
      });
      return false;
    }
    return false;
  });

  function findTargetField() {
    if (currentField && currentField.isConnected) return currentField;
    const allInputs = [...document.querySelectorAll("input")].filter(
      (input) => input instanceof HTMLInputElement && input.offsetParent !== null,
    );
    const described = allInputs.map((input) => ({ ...describe(input), element: input }));
    const picked = detect.pickFields(described);
    return (picked.password || picked.username || picked.totp)?.element || null;
  }

  function closePopup() {
    shadow.replaceChildren();
  }

  function askMatches(field) {
    chrome.runtime.sendMessage({ cmd: "matches", url: location.href }, (response) => {
      matches = response && Array.isArray(response.matches) ? response.matches : [];
      activeIndex = 0;
      if (!matches.length && !showGenerateOption) {
        closePopup();
        return;
      }
      place(field);
      paint();
    });
  }

  function place(field) {
    const rect = field.getBoundingClientRect();
    const width = Math.max(260, Math.min(340, rect.width));
    const left = Math.max(8, Math.min(rect.left, window.innerWidth - width - 8));
    host.style.left = `${left}px`;
    host.style.top = `${rect.bottom + 6}px`;
    host.style.width = `${width}px`;
    if (!host.isConnected) document.documentElement.append(host);
  }

  function paint() {
    const dark = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
    const bg = dark ? "#1c1c1e" : "#ffffff";
    const fg = dark ? "#f5f5f7" : "#1d1d1f";
    const sub = dark ? "#a1a1a6" : "#6e6e73";
    const border = dark ? "rgba(255,255,255,0.14)" : "rgba(0,0,0,0.12)";
    const activeBg = "#0f6e56";

    const popup = document.createElement("div");
    popup.dataset.popup = "1";
    popup.style.cssText = [
      `background:${bg}`,
      `color:${fg}`,
      `border:1px solid ${border}`,
      "border-radius:12px",
      "padding:6px",
      "font:13px/1.35 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif",
      "box-shadow:0 14px 34px rgba(0,0,0,0.22)",
      "display:flex",
      "flex-direction:column",
      "gap:2px",
    ].join(";");

    const header = document.createElement("div");
    header.textContent = "LocalVault";
    header.style.cssText = `font-size:11px;font-weight:600;color:${sub};padding:3px 8px 5px;letter-spacing:0.02em;`;
    popup.append(header);

    matches.forEach((match, index) => {
      const isSelected = index === activeIndex;
      const row = document.createElement("button");
      row.type = "button";
      row.style.cssText = [
        "display:flex",
        "flex-direction:column",
        "gap:1px",
        "width:100%",
        "text-align:left",
        "border:0",
        "border-radius:8px",
        "padding:7px 9px",
        "cursor:pointer",
        `background:${isSelected ? activeBg : "transparent"}`,
        `color:${isSelected ? "#ffffff" : fg}`,
      ].join(";");

      const title = document.createElement("span");
      title.textContent = match.title || "Sans titre";
      title.style.cssText = "font-weight:600;font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;";

      const detail = document.createElement("span");
      detail.textContent = match.username || "Sans identifiant";
      detail.style.cssText = `font-size:11.5px;color:${isSelected ? "rgba(255,255,255,0.85)" : sub};overflow:hidden;text-overflow:ellipsis;white-space:nowrap;`;

      row.append(title, detail);
      row.addEventListener("mouseenter", () => {
        activeIndex = index;
        paint();
      });
      row.addEventListener("mousedown", (event) => {
        event.preventDefault();
        choose(match);
      });
      popup.append(row);
    });

    if (showGenerateOption) {
      const isSelected = activeIndex === matches.length;
      const genBtn = document.createElement("button");
      genBtn.type = "button";
      genBtn.textContent = "Générer un mot de passe fort";
      genBtn.style.cssText = [
        "display:block",
        "width:100%",
        "text-align:left",
        "border:0",
        `border-top:${matches.length ? `1px solid ${border}` : "0"}`,
        "border-radius:8px",
        "padding:8px 9px",
        "margin-top:2px",
        "cursor:pointer",
        "font-weight:600",
        `background:${isSelected ? activeBg : "transparent"}`,
        `color:${isSelected ? "#ffffff" : "#0f6e56"}`,
      ].join(";");
      genBtn.addEventListener("mousedown", (event) => {
        event.preventDefault();
        fillGeneratedPassword();
      });
      popup.append(genBtn);
    }

    shadow.replaceChildren(popup);
  }

  function choose(match) {
    if (!currentField) return;
    revealAndFill(match.id, currentField, false);
  }

  function fillGeneratedPassword() {
    if (!currentField) return;
    const generated = generateStrongPassword(20);
    fillPasswordValue(currentField, generated);
    closePopup();
  }

  function fillPasswordValue(targetField, passwordValue) {
    const form = targetField.form || document;
    const passwordInputs = [...form.querySelectorAll('input[type="password"]')].filter(
      (input) => input instanceof HTMLInputElement && input.offsetParent !== null,
    );
    if (passwordInputs.length) {
      for (const input of passwordInputs) setNativeValue(input, passwordValue);
    } else {
      setNativeValue(targetField, passwordValue);
    }
    const usernameInput = form.querySelector('input[type="email"], input[type="text"]');
    chrome.runtime.sendMessage({
      cmd: "save-candidate",
      title: document.title,
      username: usernameInput instanceof HTMLInputElement ? usernameInput.value : "",
      password: passwordValue,
      url: location.href,
    });
  }

  function revealAndFill(itemId, field, totpStep) {
    chrome.runtime.sendMessage({ cmd: "reveal", itemId }, (item) => {
      if (!item || item.ok === false) return;
      const picked = detect.pickFields(fieldsAround(field));
      if (totpStep && picked.totp) setNativeValue(picked.totp.element, item.totp || "");
      if (!totpStep && picked.username) setNativeValue(picked.username.element, item.username || "");
      if (!totpStep && picked.password) setNativeValue(picked.password.element, item.password || "");
      filledAt = Date.now();
      remembered = detect.remember(itemId, Date.now());
      closePopup();
      maybeSubmit(field);
    });
  }

  function fieldsAround(field) {
    const form = field.form || document;
    return [...form.querySelectorAll("input")]
      .filter((input) => input instanceof HTMLInputElement)
      .map((input) => ({
        ...describe(input),
        element: input,
      }));
  }

  function describe(input) {
    const label = input.labels && input.labels[0] ? input.labels[0].textContent : "";
    return {
      type: input.type,
      name: input.name,
      id: input.id,
      autocomplete: input.autocomplete,
      placeholder: input.placeholder,
      label: label || "",
      maxLength: input.maxLength > 0 ? input.maxLength : undefined,
      required: input.required,
      value: input.value,
    };
  }

  function setNativeValue(element, value) {
    if (!element) return;
    const proto = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value");
    if (proto && proto.set) proto.set.call(element, value);
    else element.value = value;
    element.dispatchEvent(new Event("input", { bubbles: true }));
    element.dispatchEvent(new Event("change", { bubbles: true }));
    element.dispatchEvent(new Event("blur", { bubbles: true }));
  }

  function maybeSubmit(field) {
    const domain = detect.registrableDomain(location.hostname, rules);
    if (rules.length < 1000) return;
    const form = field.form;
    if (form && form.action) {
      try {
        const actionHost = new URL(form.action, location.href).hostname;
        if (detect.registrableDomain(actionHost, rules) !== domain) return;
      } catch {
        return;
      }
    }
    chrome.runtime.sendMessage({ cmd: "autosubmit", domain }, (enabled) => {
      const root = form || document;
      const text = root.innerText || "";
      const html = root instanceof HTMLElement ? root.innerHTML : "";
      const emptyRequired = [...root.querySelectorAll("input[required]")].some(
        (input) => input instanceof HTMLInputElement && !input.value,
      );
      if (
        !detect.shouldAutoSubmit({
          enabled: enabled !== false,
          signup: detect.isSignup(text),
          captcha: detect.hasCaptcha(html),
          emptyRequired,
        })
      ) {
        return;
      }
      const button = [...root.querySelectorAll("button, input[type=submit], [role=button]")].find(
        (candidate) => {
          const label =
            candidate.innerText || candidate.value || candidate.getAttribute("aria-label") || "";
          return detect.isSubmitLabel(label);
        },
      );
      if (button instanceof HTMLElement) button.click();
    });
  }
}
