// How LocalVault reads a page's fields: which are visible, what their labels and the text around them say, and
// the description the detection rules (detect.js) classify. Shared by every browser's extension: edited in
// packages/autofill-engine only, copied into each extension by scripts/sync-autofill-engine.mjs.
(function (root) {
  const detect = root.LocalVaultDetect;

  // A web component can own one input while the two login fields share an outer
  // form. Traverse public roots and assigned slots only, never another document.
  function composedParent(node) {
    return node?.assignedSlot || node?.parentElement || node?.parentNode?.host || null;
  }

  function composedClosest(node, selector) {
    for (let current = node; current; current = composedParent(current)) {
      if (current.matches?.(selector)) return current;
    }
    return null;
  }

  function composedContains(container, node) {
    for (let current = node; current; current = composedParent(current)) {
      if (current === container) return true;
    }
    return false;
  }

  // Several detectors inspect the same form synchronously. Discover its roots once
  // per pass, without keeping detached hosts alive or caching form values.
  const nestedScopes = new WeakMap();
  function openScopes(scope) {
    if (nestedScopes.has(scope)) return nestedScopes.get(scope);
    const nested = [];
    const inspect = el => {
      if (el.shadowRoot) nested.push(el.shadowRoot);
      if (el instanceof HTMLSlotElement) nested.push(...el.assignedElements({flatten:true}));
    };
    if (scope instanceof Element) inspect(scope);
    for (const el of scope.querySelectorAll("*")) inspect(el);
    nestedScopes.set(scope, nested);
    queueMicrotask(() => nestedScopes.delete(scope));
    return nested;
  }

  function queryOpen(scope, selector, observer) {
    const matches = new Set();
    const seen = new Set();
    function visit(node) {
      if (seen.has(node)) return;
      seen.add(node);
      if (node instanceof ShadowRoot) observer?.observe(node, {childList:true, subtree:true});
      if (node !== scope && node.matches?.(selector)) matches.add(node);
      for (const match of node.querySelectorAll(selector)) matches.add(match);
      for (const nested of openScopes(node)) visit(nested);
    }
    visit(scope);
    return [...matches];
  }

  function isClippedByOverflowAncestor(el, rect) {
    let parent = composedParent(el);
    let depth = 0;
    while (parent && parent !== document.documentElement && depth < 16) {
      const style = window.getComputedStyle(parent);
      if (
        style.display === "none" ||
        style.visibility === "hidden" ||
        style.visibility === "collapse" ||
        parseFloat(style.opacity || "1") <= 0.05
      ) {
        return true;
      }
      const ox = style.overflowX;
      const oy = style.overflowY;
      const clipsX = ox === "hidden" || ox === "clip" || ox === "scroll" || ox === "auto";
      const clipsY = oy === "hidden" || oy === "clip" || oy === "scroll" || oy === "auto";
      if (clipsX || clipsY) {
        const pRect = parent.getBoundingClientRect();
        if (clipsX) {
          const visW = Math.min(rect.right, pRect.right) - Math.max(rect.left, pRect.left);
          if (visW < 24) return true;
        }
        if (clipsY) {
          const visH = Math.min(rect.bottom, pRect.bottom) - Math.max(rect.top, pRect.top);
          if (visH < 14) return true;
        }
      }
      parent = composedParent(parent);
      depth += 1;
    }
    return false;
  }

  function isElementVisible(el) {
    if (!(el instanceof HTMLElement)) return false;
    if (composedClosest(el, '[aria-hidden="true"], [hidden], [inert]')) return false;
    const style = window.getComputedStyle(el);
    if (
      style.display === "none" ||
      style.visibility === "hidden" ||
      style.visibility === "collapse" ||
      parseFloat(style.opacity || "1") <= 0.05
    ) {
      return false;
    }
    const rect = el.getBoundingClientRect();
    return rect.width >= 4 && rect.height >= 4 && rect.bottom > 0 && rect.right > 0;
  }

  function isFieldVisible(el) {
    if (!(el instanceof HTMLInputElement || el instanceof HTMLSelectElement)) return false;
    if (el.disabled || el.matches(":disabled") || (el instanceof HTMLInputElement && el.readOnly)) return false;
    if (composedClosest(el, '[aria-hidden="true"], [hidden], [inert]')) return false;
    const style = window.getComputedStyle(el);
    if (
      style.display === "none" ||
      style.visibility === "hidden" ||
      style.visibility === "collapse" ||
      parseFloat(style.opacity || "1") <= 0.05
    ) {
      return false;
    }
    const rect = el.getBoundingClientRect();
    if (rect.width < 24 || rect.height < 14 || rect.bottom <= 0 || rect.right <= 0) {
      return false;
    }
    if (isClippedByOverflowAncestor(el, rect)) return false;
    return true;
  }

  function isAriaCombobox(el) {
    if (!(el instanceof HTMLElement)) return false;
    if (el instanceof HTMLInputElement || el instanceof HTMLSelectElement) return false;
    const role = (el.getAttribute("role") || "").toLowerCase();
    const hasPopup = (el.getAttribute("aria-haspopup") || "").toLowerCase();
    return role === "combobox" || hasPopup === "listbox";
  }

  function labelCaption(labelEl) {
    if (!(labelEl instanceof HTMLElement)) return String(labelEl?.textContent || "").trim();
    const clone = labelEl.cloneNode(true);
    clone.querySelectorAll("input, textarea, select, button, a, small").forEach((node) => node.remove());
    clone
      .querySelectorAll("[class*='hint'], [class*='help'], [class*='note'], [class*='error']")
      .forEach((node) => node.remove());
    return (clone.textContent || "").replace(/\s+/g, " ").trim();
  }

  function describeElement(el) {
    const combobox = isAriaCombobox(el);
    let labelText = "";
    if ("labels" in el && el.labels && el.labels[0]) {
      labelText = labelCaption(el.labels[0]);
    } else if (el.id) {
      const explicit = el.getRootNode().querySelector(`label[for="${CSS.escape(el.id)}"]`);
      if (explicit) labelText = labelCaption(explicit);
    }
    if (!labelText && el.parentElement) {
      const nearestLabel = el.parentElement.closest("label");
      if (nearestLabel) labelText = labelCaption(nearestLabel);
    }
    if (!labelText) {
      const labelledBy = (el.getAttribute("aria-labelledby") || "").trim();
      if (labelledBy) {
        labelText = labelledBy
          .split(/\s+/)
          .map((id) => {
            const node = el.getRootNode().getElementById?.(id);
            return node ? labelCaption(node) : "";
          })
          .join(" ")
          .trim();
      }
    }
    if (!labelText && combobox) {
      const ownText = (el.textContent || "").trim();
      if (ownText && ownText.length <= 40) labelText = ownText;
    }
    if (!labelText) {
      const siblingCandidates = [];
      let cur = el;
      for (let depth = 0; cur && depth < 3; depth += 1) {
        if (cur.previousElementSibling) siblingCandidates.push(cur.previousElementSibling);
        if (cur.nextElementSibling) siblingCandidates.push(cur.nextElementSibling);
        cur = cur.parentElement;
        if (!cur || cur === document.body || cur === document.documentElement) break;
      }
      for (const sib of siblingCandidates) {
        if (
          !sib ||
          sib instanceof HTMLInputElement ||
          sib instanceof HTMLButtonElement ||
          sib.querySelector("input, button, select")
        ) {
          continue;
        }
        const candidate = (sib.textContent || "").trim();
        if (candidate && candidate.length <= 60) {
          // A prompt before the next image does not label the preceding field.
          if (sib.nextElementSibling?.matches("img, canvas, picture") && detect.hasCaptchaPrompt(candidate)) continue;
          labelText = candidate;
          break;
        }
      }
    }
    const inputType = el instanceof HTMLInputElement ? (el.type || "text").toLowerCase() : "select";
    const totpModalContext =
      el instanceof HTMLInputElement &&
      (inputType === "text" || inputType === "tel" || inputType === "number")
        ? hasStandaloneTotpContext(el)
        : false;
    const { deliveredCodeContext = false, captchaContext = false } =
      el instanceof HTMLInputElement && inputType !== "password" ? nearbyCodeContext(el) : {};
    const siblingPasswordCount =
      el instanceof HTMLInputElement && inputType === "password"
        ? queryOpen(findModalContainer(el) || el.form || document, 'input[type="password"]').filter(isFieldVisible).length
        : undefined;
    return {
      tagName: combobox ? "select" : el.tagName.toLowerCase(),
      isCombobox: combobox,
      type: el instanceof HTMLInputElement ? el.type : "select",
      name: el.name || "",
      id: el.id || "",
      autocomplete: el.autocomplete || "",
      inputMode: el instanceof HTMLInputElement ? el.inputMode || el.getAttribute("inputmode") || "" : "",
      placeholder: el instanceof HTMLInputElement ? el.placeholder || "" : "",
      label: labelText.trim(),
      ariaLabel: el.getAttribute("aria-label") || "",
      dataTestId: el.getAttribute("data-testid") || el.getAttribute("data-elements-stable-field-name") || "",
      maxLength: el instanceof HTMLInputElement && el.maxLength > 0 ? el.maxLength : undefined,
      required: Boolean(el.required),
      value: "value" in el && typeof el.value === "string" ? el.value : "",
      totpModalContext,
      deliveredCodeContext,
      captchaContext,
      codeBox: isCodeBox(el),
      siblingPasswordCount,
    };
  }

  // Flat forms sometimes put the instruction, image and response side by side.
  function followsCaptchaImage(el) {
    const image = el.previousElementSibling;
    if (!image?.matches("img, canvas, picture")) return false;
    if (detect.hasCaptcha(image.getAttribute("alt"))) return true;
    const instruction = image.previousElementSibling;
    if (!instruction || instruction.matches("input, button") || instruction.querySelector("input, button")) return false;
    const text = instruction.textContent || "";
    return text.length <= 400 && detect.hasCaptchaPrompt(text);
  }

  function nearbyCodeContext(el) {
    const describedBy = el.getAttribute("aria-describedby");
    if (detect.hasCaptcha(el.className) || (describedBy && describedBy.split(/\s+/).some(id =>
      detect.hasCaptchaPrompt(el.getRootNode().getElementById?.(id)?.textContent)))) {
      return { captchaContext: true };
    }
    if (followsCaptchaImage(el)) return { captchaContext: true };
    let cur = el.parentElement;
    let insideForm = true;
    for (let depth = 0; cur && depth < 5; depth += 1) {
      if (cur === document.body || cur === document.documentElement) break;
      const text = (cur.innerText || "").trim();
      if (text.length > 900) break;
      // Only a dedicated challenge block can exclude its field. A registration
      // form may also contain an email, a password and a real authenticator code.
      if (insideForm && (detect.hasCaptchaPrompt(text) || /\bcaptcha\b/i.test(cur.id + " " + cur.className) ||
          (cur !== el.form && followsCaptchaImage(cur))) &&
          cur.querySelectorAll('input:not([type="hidden"],[type="button"],[type="submit"],[type="image"],[type="reset"],[type="radio"],[type="checkbox"])').length === 1) {
        return { captchaContext: true };
      }
      if (text.length >= 10 && detect.hasDeliveredCodeContext(text)) return { deliveredCodeContext: true };
      if (cur === el.form) insideForm = false;
      cur = cur.parentElement;
    }
    return {};
  }

  // Sites often split a code over 4 to 8 small boxes without maxlength="1", or let the first
  // box accept the whole pasted code. Boxes that stay disabled until their turn still count.
  function isCodeBox(el) {
    const textual = input => input instanceof HTMLInputElement &&
      ["text", "tel", "number", "password"].includes(input.type);
    if (!textual(el)) return false;
    const rect = el.getBoundingClientRect();
    const boxShaped = r => r.width >= 24 && r.height >= 14 && r.width <= 96 && r.width <= r.height * 1.6;
    if (!boxShaped(rect)) return false;
    for (let cur = composedParent(el), depth = 0; cur && depth < 5; cur = composedParent(cur), depth += 1) {
      const row = queryOpen(cur, "input").filter(textual)
        .map(input => ({ input, r: input.getBoundingClientRect() }))
        .filter(({ r }) => r.width > 0 && Math.abs(r.top - rect.top) <= 4)
        .sort((a, b) => a.r.left - b.r.left);
      if (row.length < 4) continue;
      return row.length <= 8 && row.every(({ input, r }, index) =>
        boxShaped(r) && Math.abs(r.width - rect.width) <= 4 &&
        (index === 0 || input.maxLength === 1 || input.maxLength < 0));
    }
    return false;
  }

  function hasStandaloneTotpContext(el) {
    if (!(el instanceof HTMLInputElement)) return false;
    let container = el.closest('dialog, [role="dialog"], [aria-modal="true"]') || el.form;
    if (!container) {
      let cur = el.parentElement;
      for (let depth = 0; cur && depth < 6; depth += 1) {
        if (cur === document.body || cur === document.documentElement) break;
        const txt = (cur.innerText || "").trim();
        if (txt.length >= 20 && txt.length <= 1200 && detect.hasTotpModalContext(txt)) {
          container = cur;
          break;
        }
        cur = cur.parentElement;
      }
    }
    if (!container || !(container instanceof HTMLElement)) return false;
    const text = (container.innerText || "").trim();
    if (!text || text.length > 1800 || !detect.hasTotpModalContext(text)) return false;
    const visibleInputs = [...container.querySelectorAll("input")].filter((inp) => {
      if (!(inp instanceof HTMLInputElement)) return false;
      const t = (inp.type || "text").toLowerCase();
      if (
        t === "hidden" ||
        t === "checkbox" ||
        t === "radio" ||
        t === "submit" ||
        t === "button" ||
        t === "file"
      ) {
        return false;
      }
      return isFieldVisible(inp);
    });
    if (visibleInputs.length === 1 && visibleInputs[0] === el) return true;
    if (
      visibleInputs.length >= 6 &&
      visibleInputs.length <= 8 &&
      (visibleInputs.every((inp) => inp.maxLength === 1) || visibleInputs.every(isCodeBox)) &&
      visibleInputs.includes(el)
    ) {
      return true;
    }
    return false;
  }

  function collectFormControls(rootEl, observer) {
    const controls = queryOpen(rootEl || document, 'input, select, [role="combobox"], [aria-haspopup="listbox"]', observer);
    return controls
      .filter(el => el instanceof HTMLInputElement || el instanceof HTMLSelectElement || isAriaCombobox(el))
      .filter(isFieldVisible)
      .map((el) => {
        const r = el.getBoundingClientRect();
        return {
          ...describeElement(el),
          element: el,
          rect: { top: r.top, bottom: r.bottom, left: r.left, right: r.right },
        };
      });
  }

  function findModalContainer(targetField) {
    if (!(targetField instanceof Element)) return null;
    const semantic = composedClosest(targetField, 'dialog, [role="dialog"], [aria-modal="true"]');
    if (semantic && isElementVisible(semantic)) return semantic;
    // Detect legacy overlay modals (e.g. classic Facebook Business Manager dialogs without role="dialog")
    let cur = composedParent(targetField);
    let depth = 0;
    while (cur && cur !== document.body && cur !== document.documentElement && depth < 14) {
      if (cur instanceof HTMLElement && isElementVisible(cur)) {
        const style = window.getComputedStyle(cur);
        const z = parseInt(style.zIndex || "0", 10) || 0;
        const rect = cur.getBoundingClientRect();
        const isOverlay =
          (style.position === "fixed" || (style.position === "absolute" && z >= 100)) &&
          rect.width >= 200 &&
          rect.height >= 100 &&
          rect.width < window.innerWidth * 0.96 &&
          rect.height < window.innerHeight * 0.96;
        if (isOverlay) return cur;
      }
      cur = composedParent(cur);
      depth += 1;
    }
    return null;
  }

  root.LocalVaultFields = Object.freeze({
    composedParent,
    composedClosest,
    composedContains,
    queryOpen,
    isElementVisible,
    isFieldVisible,
    isAriaCombobox,
    describeElement,
    collectFormControls,
    findModalContainer,
  });
})(globalThis);
