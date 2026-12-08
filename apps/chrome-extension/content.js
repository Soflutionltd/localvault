const detect = globalThis.LocalVaultDetect;

function foreignFrame() {
  if (window.top === window) return false;
  try {
    return detect.inCrossOriginFrame(false, window.location.origin, window.parent.location.origin);
  } catch {
    return detect.inCrossOriginFrame(true, window.location.origin, "");
  }
}

if (!foreignFrame()) {
  const host = document.createElement("div");
  host.style.cssText = "all: initial; position: fixed; z-index: 2147483647;";
  const shadow = host.attachShadow({ mode: "closed" });
  let remembered = null;
  let filledAt = 0;
  let rules = "";
  let activeIndex = 0;
  /** @type {Array<{id: string, title: string, username: string}>} */
  let matches = [];
  let currentField = null;

  fetch(chrome.runtime.getURL("public_suffix_list.dat"))
    .then((response) => response.text())
    .then((text) => {
      rules = text;
    })
    .catch(() => {
      rules = "";
    });

  document.addEventListener("focusin", (event) => {
    const target = event.target;
    if (!(target instanceof HTMLInputElement)) return;
    const field = describe(target);
    const kind = detect.classifyField(field);
    if (kind === "ignore") return;
    currentField = target;
    const pending = detect.readRemembered(remembered, Date.now());
    if (kind === "totp" && pending) {
      revealAndFill(pending, target, true);
      return;
    }
    askMatches(target);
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
    if (event.key === "ArrowDown") {
      event.preventDefault();
      activeIndex = Math.min(matches.length - 1, activeIndex + 1);
      paint();
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      activeIndex = Math.max(0, activeIndex - 1);
      paint();
    } else if (event.key === "Enter" && matches[activeIndex]) {
      event.preventDefault();
      choose(matches[activeIndex]);
    } else if (event.key === "Escape") {
      shadow.replaceChildren();
    }
  });

  function askMatches(field) {
    chrome.runtime.sendMessage({ cmd: "matches", url: location.href }, (response) => {
      matches = response && response.matches ? response.matches : [];
      activeIndex = 0;
      if (!matches.length) {
        shadow.replaceChildren();
        return;
      }
      place(field);
      paint();
    });
  }

  function place(field) {
    const rect = field.getBoundingClientRect();
    host.style.left = `${Math.max(8, rect.left)}px`;
    host.style.top = `${rect.bottom + 6}px`;
    if (!host.isConnected) document.documentElement.append(host);
  }

  function paint() {
    const popup = document.createElement("div");
    popup.dataset.popup = "1";
    popup.style.cssText = "background:#fffdf8;color:#1c1915;border:1px solid #d9d2c5;border-radius:12px;min-width:240px;padding:6px;font:13px/1.3 sans-serif;box-shadow:0 12px 30px rgb(0 0 0 / 16%);";
    matches.forEach((match, index) => {
      const row = document.createElement("button");
      row.type = "button";
      row.textContent = `${match.title} — ${match.username || "sans identifiant"}`;
      row.style.cssText = `display:block;width:100%;text-align:left;border:0;border-radius:8px;padding:8px;background:${index === activeIndex ? "#0f6e56" : "transparent"};color:${index === activeIndex ? "white" : "#1c1915"};`;
      row.addEventListener("mousedown", (event) => {
        event.preventDefault();
        choose(match);
      });
      popup.append(row);
    });
    shadow.replaceChildren(popup);
  }

  function choose(match) {
    if (!currentField) return;
    revealAndFill(match.id, currentField, false);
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
      shadow.replaceChildren();
      maybeSubmit(field);
    });
  }

  function fieldsAround(field) {
    const form = field.form || document;
    return [...form.querySelectorAll("input")].filter((input) => input instanceof HTMLInputElement).map((input) => ({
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
      const emptyRequired = [...root.querySelectorAll("input[required]")].some((input) => input instanceof HTMLInputElement && !input.value);
      if (!detect.shouldAutoSubmit({
        enabled: enabled !== false,
        signup: detect.isSignup(text),
        captcha: detect.hasCaptcha(html),
        emptyRequired,
      })) return;
      const button = [...root.querySelectorAll("button, input[type=submit], [role=button]")].find((candidate) => {
        const label = candidate.innerText || candidate.value || candidate.getAttribute("aria-label") || "";
        return detect.isSubmitLabel(label);
      });
      if (button instanceof HTMLElement) button.click();
    });
  }
}
