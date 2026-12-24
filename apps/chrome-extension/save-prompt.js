// The action popup and its in-page fallback use the same editor.
// The caller owns the live password and validates the destination before saving.
globalThis.LocalVaultSavePrompt = function renderSavePrompt(model, emit, toolbar = false) {
  const { candidate, existingItem, domainMatches, note, passkey } = model;
  let {vaults, canCreateVault, creating} = model;
  const livePicker = !passkey && canCreateVault !== undefined;
  const languages = ["en", "fr", "es", "it", "de", "pt"];
  const locale = Math.max(0, languages.indexOf((chrome.i18n?.getUILanguage?.() || navigator.language || "en").split("-")[0]));
  const labels = {
    add: ["New vault", "Nouveau coffre", "Nueva caja fuerte", "Nuova cassaforte", "Neuer Tresor", "Novo cofre"],
    name: ["New vault name", "Nom du nouveau coffre", "Nombre de la nueva caja fuerte", "Nome della nuova cassaforte", "Name des neuen Tresors", "Nome do novo cofre"],
    create: ["Create and select", "Créer et sélectionner", "Crear y seleccionar", "Crea e seleziona", "Erstellen und auswählen", "Criar e selecionar"],
    cancel: ["Cancel", "Annuler", "Cancelar", "Annulla", "Abbrechen", "Cancelar"],
    unavailable: ["Choose an available vault", "Choisissez un coffre disponible", "Elige una caja fuerte disponible", "Scegli una cassaforte disponibile", "Verfügbaren Tresor auswählen", "Escolha um cofre disponível"],
    failed: ["Check the vault list before trying again.", "Vérifiez la liste des coffres avant de réessayer.", "Comprueba la lista de cajas fuertes antes de volver a intentarlo.", "Controlla le casseforti prima di riprovare.", "Prüfe vor einem neuen Versuch die Tresorliste.", "Verifique a lista de cofres antes de tentar novamente."],
    duplicate: ["This vault name is already in use.", "Ce nom de coffre est déjà utilisé.", "Ya existe una caja fuerte con este nombre.", "Questo nome è già in uso.", "Dieser Tresorname ist bereits vergeben.", "Este nome de cofre já está em uso."],
  };
  const label = key => labels[key][locale];
  const ACCENT = "#1A6DFF";
  const ICON_URL = chrome.runtime.getURL("icons/icon-32.png");
  const dark = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
  const bg = dark ? "#1c1c1e" : "#ffffff";
  const fg = dark ? "#f5f5f7" : "#1d1d1f";
  const sub = dark ? "#a1a1a6" : "#6e6e73";
  const segBg = dark ? "#2c2c2e" : "#e5e5ea";
  const segActiveBg = dark ? "#3a3a3c" : "#ffffff";
  const fieldBg = dark ? "#2c2c2e" : "#f5f5f7";
  const hoverBg = dark ? "rgba(255,255,255,0.06)" : "rgba(0,0,0,0.04)";
  const border = dark ? "rgba(255,255,255,0.14)" : "rgba(0,0,0,0.12)";

  const defaultHost = new URL(candidate.url).hostname.replace(/^www\./, "");
  const cleanDefaultTitle = model.title;
  const buildQuickSiteIcon = (size) => {
    const icon = document.createElement("img");
    icon.style.cssText = "border-radius:7px;object-fit:contain;flex:none";
    icon.width = icon.height = size;
    icon.alt = "";
    icon.src = model.brand ? chrome.runtime.getURL(model.brand) :
      (toolbar ? chrome.runtime.getURL("_favicon/?pageUrl=" + encodeURIComponent(candidate.url) + "&size=32") : model.siteIcon || ICON_URL);
    icon.onerror = () => { icon.onerror = null; icon.src = ICON_URL; };
    return icon;
  };

  const vaultsById = new Map(vaults.map((v) => [v.id, v]));
  const updatableMatches = Array.isArray(domainMatches)
    ? domainMatches
    : [];
  const canUpdateExisting = updatableMatches.length > 0;

  const preferUpdateTab =
    !candidate.vaultId && canUpdateExisting && (Boolean(existingItem) || !String(candidate.username || "").trim());
  let activeTab = preferUpdateTab ? "update" : "new";
  let editing = false;
  let selectedUpdateId = existingItem?.id || "";
  let selectedVaultId =
    candidate.vaultId || existingItem?.vault_id ||
    vaults.find((v) => v.kind === "personal")?.id ||
    vaults[0]?.id ||
    "";
  let selectedAccountId = candidate.vaultAccountId || (!candidate.vaultId && existingItem?.account_id) ||
    vaults.find(v => v.id === selectedVaultId)?.account_id;
  const selectedVault = () => vaults.find(v => v.id === selectedVaultId && v.account_id === selectedAccountId);
  let nameOpen = false;
  let saveButton;
  const canSaveNew = () => !nameOpen && !creating && (!livePicker || Boolean(selectedVault()));
  const updateSaveButton = () => {
    if (!saveButton) return;
    saveButton.disabled = !canSaveNew();
    saveButton.style.opacity = saveButton.disabled ? ".45" : "1";
  };
  let draftTitle = existingItem?.title || cleanDefaultTitle;
  let draftUsername = candidate.username || existingItem?.username || "";
  let draftPassword = candidate.password || "";
  let showPassword = false;
  let editedPassword = false;

  const card = document.createElement("div");
  card.style.cssText = [
    `background:${bg}`,
    `color:${fg}`,
    `border:1px solid ${border}`,
    toolbar ? "border-radius:0" : "border-radius:0 0 16px 16px",
    "padding:14px",
    "width:386px",
    "box-sizing:border-box",
    toolbar ? "max-height:590px" : "max-height:calc(100dvh - 8px)",
    toolbar ? "max-width:100%" : "max-width:calc(100vw - 16px)",
    "overflow-y:auto",
    "overscroll-behavior:contain",
    "box-shadow:0 20px 48px rgba(0,0,0,0.24), 0 2px 8px rgba(0,0,0,0.08)",
    "font:13px/1.4 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif",
    "display:flex",
    "flex-direction:column",
    "gap:12px",
    toolbar ? "border:0;box-shadow:none" : "",
  ].join(";");

  const fieldStyle = [
    "width:100%",
    "box-sizing:border-box",
    `background:${fieldBg}`,
    `color:${fg}`,
    `border:1px solid ${border}`,
    "border-radius:9px",
    "padding:7px 10px",
    "font:12.5px/1.3 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif",
    "outline:none",
  ].join(";");

  const makeFieldRow = (labelText, control) => {
    const wrap = document.createElement(control.tagName === "DIV" ? "div" : "label");
    wrap.style.cssText = "display:flex;flex-direction:column;gap:4px;";
    const lbl = document.createElement("span");
    lbl.textContent = labelText;
    lbl.style.cssText = `font-size:11px;font-weight:600;color:${sub};`;
    wrap.append(lbl, control);
    return wrap;
  };

  const getVaultLabelParts = (vaultId, fallbackAccName, fallbackAccColor, accountId) => {
    const v = accountId ? vaults.find(row => row.id === vaultId && row.account_id === accountId)
      : vaultsById.get(vaultId);
    return {
      vault: v,
      accountName: v?.account_name || fallbackAccName || "LocalVault",
      accountColor: v?.account_color || fallbackAccColor || ACCENT,
      vaultName: v?.name || passkey?.personal || "Personnel",
      isPersonal: !v || v.kind === "personal",
    };
  };

  const { colorForAccount, vaultImage } = LocalVaultVaults;
  const accountBadge = (accountName, color) => {
    const badge = document.createElement("span");
    badge.textContent = accountName.trim().charAt(0).toUpperCase();
    badge.style.cssText = "width:19px;height:19px;border-radius:6px;color:white;font:700 11px/1 system-ui;display:inline-grid;place-items:center;flex:none";
    badge.style.backgroundColor = colorForAccount(color);
    return badge;
  };
  const caption = (name) => {
    const text = document.createElement("span");
    text.textContent = name;
    text.style.cssText = "overflow:hidden;white-space:nowrap;text-overflow:ellipsis;min-width:0";
    return text;
  };
  const buildAccountVaultBadge = (meta) => {
    const row = document.createElement("span");
    row.style.cssText = "display:flex;align-items:center;gap:7px;min-width:0;font:500 12.5px/1.3 system-ui";
    const pipe = document.createElement("span");
    pipe.style.cssText = `width:1px;height:14px;background:${border};flex:none`;
    row.append(accountBadge(meta.accountName, meta.accountColor), caption(meta.accountName), pipe,
      vaultImage(meta.vault), caption(meta.vaultName));
    return row;
  };

  // The menu participates in layout so Chrome can grow the popup below the trigger.
  const vaultPicker = () => {
    const wrap = document.createElement("div");
    const trigger = document.createElement("button");
    trigger.type = "button";
    trigger.style.cssText = `${fieldStyle};display:flex;align-items:center;justify-content:space-between;gap:6px;cursor:pointer;outline:revert`;
    trigger.setAttribute("aria-haspopup", "listbox");
    trigger.setAttribute("aria-controls", "lv-destinations");
    const arrow = document.createElement("span");
    arrow.style.cssText = `display:flex;color:${sub};transition:transform .15s`;
    arrow.innerHTML = '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="m6 9 6 6 6-6"/></svg>';
    const menu = document.createElement("div");
    menu.style.cssText = `box-sizing:border-box;width:100%;margin-top:5px;border-radius:11px;background:${bg};box-shadow:0 0 0 1px ${border},0 3px 12px rgba(0,0,0,.08)`;
    const add = document.createElement("button");
    add.type = "button";
    add.id = "lv-new-vault";
    add.textContent = "+  " + label("add");
    add.style.cssText = `width:100%;padding:8px 10px;text-align:left;background:transparent;color:${ACCENT};font:600 13px system-ui;border:none;border-bottom:1px solid ${border};cursor:pointer`;
    const list = document.createElement("div");
    list.id = "lv-destinations";
    list.setAttribute("role", "listbox");
    list.setAttribute("aria-label", passkey?.destination || "Coffre de destination");
    list.style.cssText = "box-sizing:border-box;width:100%;padding:4px;max-height:215px;overflow:auto;overscroll-behavior:contain";
    const editor = document.createElement("div");
    editor.style.padding = "9px";
    editor.hidden = true;
    const name = document.createElement("input");
    name.type = "text";
    name.id = "lv-vault-name";
    name.autocomplete = "off";
    name.maxLength = 100;
    name.style.cssText = fieldStyle + ";outline:revert";
    const error = document.createElement("div");
    error.setAttribute("role", "alert");
    error.style.cssText = "color:" + (dark ? "#ff817b" : "#b42318") + ";font-size:12px";
    const actions = document.createElement("div");
    actions.style.cssText = "display:flex;justify-content:flex-end;gap:7px;margin-top:10px";
    const cancel = document.createElement("button");
    const create = document.createElement("button");
    cancel.type = create.type = "button";
    create.id = "lv-create-vault";
    cancel.textContent = label("cancel");
    create.textContent = label("create");
    cancel.style.cssText = `border:0;border-radius:8px;padding:7px 10px;cursor:pointer;background:transparent;color:${fg};font:600 12px system-ui`;
    create.style.cssText = cancel.style.cssText + `;background:${ACCENT};color:white`;
    actions.append(cancel, create);
    editor.append(makeFieldRow(label("name"), name), error, actions);
    const validate = () => {
      const trimmed = name.value.trim();
      const duplicate = trimmed && vaults.some(v => v.account_id === selectedAccountId &&
        v.name.trim().toLowerCase() === trimmed.toLowerCase());
      if (duplicate) error.textContent = label("duplicate");
      else if (error.textContent === label("duplicate")) error.textContent = "";
      create.disabled = creating || !trimmed || duplicate || !canCreateVault || !selectedVault();
      cancel.disabled = name.disabled = Boolean(creating);
      create.style.opacity = create.disabled ? ".5" : "1";
      updateSaveButton();
    };
    const options = [];
    let timer;
    const poll = () => {
      if (!livePicker || !wrap.isConnected || menu.hidden || nameOpen) return;
      if (!document.hidden) emit({type:"refresh-vaults"});
      timer = setTimeout(poll, 2000);
    };
    const refresh = () => {
      const meta = getVaultLabelParts(selectedVaultId, null, null, selectedAccountId);
      trigger.replaceChildren(buildAccountVaultBadge(meta), arrow);
      trigger.title = meta.accountName + " · " + meta.vaultName;
      if (livePicker && !selectedVault()) {
        trigger.title = label("unavailable");
        trigger.replaceChildren(caption(trigger.title), arrow);
      }
      add.hidden = !canCreateVault || !selectedVault()?.account_id || nameOpen;
      validate();
      trigger.setAttribute("aria-label", (passkey?.destination || "Coffre de destination") + ", " + trigger.title);
      for (const option of options) {
        const selected = option.value === selectedVaultId && option.dataset.account === (selectedAccountId || "");
        option.setAttribute("aria-selected", String(selected));
        option.lastChild.textContent = selected ? "✓" : "";
      }
    };
    const toggle = (open, focus = true) => {
      clearTimeout(timer);
      menu.hidden = !open;
      if (open) poll();
      trigger.setAttribute("aria-expanded", String(open));
      arrow.style.transform = open ? "rotate(180deg)" : "";
      if (!focus) return;
      if (!open) return trigger.focus({preventScroll:true});
      const active = options.find(o => o.getAttribute("aria-selected") === "true") || options[0];
      if (!active) return;
      active.focus({preventScroll:true});
      list.scrollTop = Math.max(0, active.offsetTop - list.offsetTop - 60);
      // Keep the trigger and the list together in a short popup.
      list.scrollIntoView({block:"nearest"});
    };
    const renderOptions = () => {
      options.length = 0;
      list.replaceChildren();
      const groups = new Map();
      for (const vault of vaults) {
        const key = vault.account_id || vault.account_name || "";
        if (!groups.has(key)) groups.set(key, []);
        groups.get(key).push(vault);
      }
      for (const groupVaults of groups.values()) {
        const meta = getVaultLabelParts(groupVaults[0].id, null, null, groupVaults[0].account_id);
        const group = document.createElement("div");
        group.setAttribute("role", "group");
        group.setAttribute("aria-label", meta.accountName);
        if (list.childElementCount) group.style.cssText = `border-top:1px solid ${border};margin-top:5px;padding-top:5px`;
        const heading = document.createElement("div");
        heading.style.cssText = `display:flex;align-items:center;gap:8px;padding:6px 8px;color:${sub};font:600 12px/1.4 system-ui`;
        heading.append(accountBadge(meta.accountName, meta.accountColor), caption(meta.accountName));
        group.append(heading);
        for (const vault of groupVaults) {
          const option = document.createElement("button");
          option.type = "button";
          option.tabIndex = -1;
          option.value = vault.id;
          option.dataset.account = vault.account_id || "";
          option.setAttribute("role", "option");
          option.style.cssText = `display:flex;align-items:center;gap:9px;width:100%;padding:6px 9px 6px 21px;cursor:pointer;background:transparent;border:none;border-radius:7px;color:${fg};font:500 13px/1.3 system-ui`;
          const check = document.createElement("span");
          check.style.cssText = `margin-left:auto;color:${ACCENT};font-weight:700`;
          option.append(vaultImage(vault), caption(vault.name), check);
          option.onmouseenter = () => { option.style.background = hoverBg; };
          option.onmouseleave = () => { option.style.background = "transparent"; };
          option.onclick = () => {
            selectedVaultId = vault.id;
            selectedAccountId = vault.account_id;
            emit({type:"choose", vaultId:vault.id, accountId:selectedAccountId});
            refresh();
            toggle(false);
          };
          group.append(option);
          options.push(option);
        }
        list.append(group);
      }
    };
    const editName = open => {
      nameOpen = open;
      clearTimeout(timer);
      editor.hidden = !open;
      list.hidden = open;
      trigger.disabled = open;
      name.value = error.textContent = "";
      refresh();
      if (open) name.focus();
      else toggle(false);
    };
    add.onclick = () => editName(true);
    cancel.onclick = () => editName(false);
    name.oninput = () => { error.textContent = ""; validate(); };
    create.onclick = () => {
      if (create.disabled) return;
      creating = true;
      validate();
      emit({type:"create-vault", name:name.value.trim(), vaultId:selectedVaultId, accountId:selectedAccountId});
    };
    card.updateVaults = update => {
      const changed = JSON.stringify(vaults) !== JSON.stringify(update.vaults);
      if (!changed && !creating && !update.createFailed && !update.createdId && canCreateVault === update.canCreateVault) return;
      const focused = list.querySelector(":focus");
      const scroll = list.scrollTop;
      vaults = update.vaults;
      canCreateVault = update.canCreateVault;
      creating = false;
      if (changed) {
        vaultsById.clear();
        for (const vault of vaults) vaultsById.set(vault.id, vault);
        renderOptions();
        list.scrollTop = scroll;
      }
      if (update.createdId) {
        selectedVaultId = update.createdId;
        selectedAccountId = vaultsById.get(selectedVaultId)?.account_id;
        editName(false);
      } else {
        if (update.createFailed) error.textContent = label("failed");
        refresh();
        if (changed && focused && !menu.hidden) {
          const next = options.find(o => o.value === focused.value && o.dataset.account === focused.dataset.account);
          (next || trigger).focus({preventScroll:true});
        }
      }
    };
    renderOptions();
    trigger.onclick = () => toggle(menu.hidden);
    wrap.onfocusout = (event) => {
      if (!nameOpen && event.relatedTarget && !wrap.contains(event.relatedTarget)) toggle(false, false);
    };
    wrap.onkeydown = (event) => {
      if (nameOpen) {
        event.stopPropagation();
        if (event.key === "Escape" && !creating) editName(false);
        if (event.key === "Enter" && event.target === name && !event.isComposing) {
          event.preventDefault();
          create.click();
        }
        return;
      }
      if (!menu.hidden && !add.hidden && event.key === "ArrowUp" && event.target === options[0]) {
        event.preventDefault();
        event.stopPropagation();
        add.focus();
        return;
      }
      if (event.key === "Escape" && !menu.hidden) {
        event.preventDefault();
        event.stopPropagation();
        toggle(false);
      } else if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
        event.preventDefault();
        event.stopPropagation();
        if (menu.hidden) return toggle(true);
        if (!options.length) return;
        const index = options.indexOf(event.target);
        const next = event.key === "Home" ? 0 : event.key === "End" ? options.length - 1
          : (index + (event.key === "ArrowDown" ? 1 : -1) + options.length) % options.length;
        options[next].focus();
      }
    };
    refresh();
    toggle(false, false);
    if (livePicker) menu.append(add, editor);
    menu.append(list);
    wrap.append(trigger, menu);
    return wrap;
  };


  const selectedUpdateTarget = () =>
    updatableMatches.find((m) => m.id === selectedUpdateId) || null;

  const performSave = (mode) => {
    if (creating || (mode === "new" && !canSaveNew())) return;
    const target = mode === "update" ? selectedUpdateTarget() : null;
    if (mode === "update" && !target) return;
    if (passkey) {
      emit({type:"register", vaultId:target?.vault_id || selectedVaultId, itemId:target?.id});
      return;
    }
    // An existing entry never loses its password to an empty one.
    if (mode === "update" && !draftPassword && !candidate.redirected) return;

    const targetVaultId = target ? target.vault_id : selectedVaultId;
    const vMeta = getVaultLabelParts(targetVaultId, target?.account_name, target?.account_color, target ? target.account_id : selectedAccountId);
    const isDirectUpdate = mode === "update" && !editing;
    const finalTitle = isDirectUpdate
      ? target.title || defaultHost
      : draftTitle.trim() || target?.title || defaultHost;
    const existingUsername = (target?.username || "").trim();
    const finalUsername = isDirectUpdate
      ? existingUsername || draftUsername.trim()
      : draftUsername.trim();

    const savePayload = {
      cmd: "save",
      itemId: target ? target.id : undefined,
      vaultId: targetVaultId || undefined,
      vaultAccountId: target ? target.account_id : selectedAccountId,
      kind: "login",
      ...(editedPassword ? {password: draftPassword} : {}),
    };
    if (isDirectUpdate) {
      // Never overwrite an existing item's title or username during a quick password update.
      if (!target.title && finalTitle) savePayload.title = finalTitle;
      if (!existingUsername && finalUsername) savePayload.username = finalUsername;
    } else {
      savePayload.title = finalTitle;
      savePayload.username = finalUsername;
    }

    emit({type:"save", payload:savePayload, success:target
      ? `« ${finalTitle} » mis à jour dans LocalVault.`
      : `Enregistré dans ${vMeta.vaultName}.`});
  };

  const renderBannerContent = () => {
    nameOpen = false;
    saveButton = null;
    card.replaceChildren();

    // Header
    const head = document.createElement("div");
    head.style.cssText = "display:flex;align-items:center;gap:9px;";
    const logo = document.createElement("img");
    logo.src = ICON_URL;
    logo.alt = "LocalVault";
    logo.style.cssText = "width:22px;height:22px;border-radius:6px;flex:0 0 auto;";
    const heading = document.createElement("div");
    heading.textContent = passkey?.saveTitle || "Enregistrer cette connexion ?";
    heading.style.cssText = "font-weight:700;font-size:14.5px;flex:1;min-width:0;";
    const xBtn = document.createElement("button");
    xBtn.type = "button";
    xBtn.textContent = "×";
    xBtn.title = "Fermer";
    xBtn.style.cssText = `border:0;background:transparent;color:${sub};font-size:19px;line-height:1;width:26px;height:26px;border-radius:999px;cursor:pointer;display:flex;align-items:center;justify-content:center;flex:0 0 auto;`;
    xBtn.addEventListener("click", () => emit({type:"dismiss"}));
    head.append(logo, heading);
    if (passkey) {
      xBtn.title = passkey.cancel;
      xBtn.setAttribute("aria-label", passkey.cancel);
    }
    head.append(xBtn);
    card.append(head);
    if (note) {
      const noteLine = document.createElement("div");
      noteLine.textContent = note;
      noteLine.style.cssText = `font-size:11.5px;line-height:1.35;color:${sub};`;
      card.append(noteLine);
    }

    // Segmented control: "Nouvel élément" | "Mettre à jour l'élément existant"
    if (canUpdateExisting) {
      const seg = document.createElement("div");
      seg.style.cssText = `display:grid;grid-template-columns:1fr 1fr;gap:3px;padding:3px;border-radius:11px;background:${segBg};`;

      const makeSegBtn = (id, labelText) => {
        const isActive = activeTab === id;
        const btn = document.createElement("button");
        btn.type = "button";
        btn.textContent = labelText;
        btn.style.cssText = [
          "border:0",
          "border-radius:8.5px",
          "padding:7px 8px",
          "font:600 12px/1.2 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif",
          "cursor:pointer",
          "text-align:center",
          `background:${isActive ? segActiveBg : "transparent"}`,
          `color:${fg}`,
          isActive ? "box-shadow:0 1px 3px rgba(0,0,0,0.14)" : "box-shadow:none",
        ].join(";");
        btn.addEventListener("click", () => {
          if (creating || activeTab === id) return;
          activeTab = id;
          editing = false;
          if (id === "new") {
            draftTitle = cleanDefaultTitle;
            draftUsername = candidate.username || "";
          } else {
            const chosen = selectedUpdateTarget();
            if (chosen) {
              draftTitle = chosen.title || cleanDefaultTitle;
              draftUsername = candidate.username || chosen.username || "";
            }
          }
          renderBannerContent();
        });
        return btn;
      };

      seg.append(
        makeSegBtn("new", passkey?.newItem || "Nouvel élément"),
        makeSegBtn("update", passkey?.updateItem || "Mettre à jour l'élément existant"),
      );
      card.append(seg);
    }

    // Edit form subview (shared by both "Nouvel élément" -> Modifier and "Mettre à jour" -> Modifier)
    if (editing) {
      const formBox = document.createElement("div");
      formBox.style.cssText = "display:flex;flex-direction:column;gap:8px;";

      const titleInput = document.createElement("input");
      titleInput.type = "text";
      titleInput.value = draftTitle;
      titleInput.style.cssText = fieldStyle;
      titleInput.addEventListener("input", () => {
        draftTitle = titleInput.value;
      });

      const userInput = document.createElement("input");
      userInput.type = "text";
      userInput.value = draftUsername;
      userInput.placeholder = "Adresse e-mail ou identifiant";
      userInput.style.cssText = fieldStyle;
      userInput.addEventListener("input", () => {
        draftUsername = userInput.value;
      });

      const pwWrap = document.createElement("div");
      pwWrap.style.cssText = "position:relative;display:flex;align-items:center;";
      const pwInput = document.createElement("input");
      pwInput.type = showPassword ? "text" : "password";
      pwInput.value = draftPassword;
      pwInput.style.cssText = `${fieldStyle};padding-right:34px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace;`;
      pwInput.addEventListener("input", () => {
        draftPassword = pwInput.value;
        editedPassword = true;
      });
      const eyeBtn = document.createElement("button");
      eyeBtn.type = "button";
      eyeBtn.title = "Afficher / masquer le mot de passe";
      eyeBtn.style.cssText = `position:absolute;right:6px;border:0;background:transparent;color:${sub};cursor:pointer;display:flex;align-items:center;justify-content:center;padding:4px;`;
      eyeBtn.innerHTML =
        '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/></svg>';
      eyeBtn.addEventListener("click", () => {
        showPassword = !showPassword;
        pwInput.type = showPassword ? "text" : "password";
      });
      pwWrap.append(pwInput, eyeBtn);

      formBox.append(
        makeFieldRow("Titre", titleInput),
        makeFieldRow("Identifiant", userInput),
        ...(candidate.redirected ? [] : [makeFieldRow("Mot de passe", pwWrap)]),
      );

      if (activeTab === "new" && (vaults.length > 0 || livePicker)) {
        formBox.append(makeFieldRow("Coffre", vaultPicker()));
      }

      const editFooter = document.createElement("div");
      editFooter.style.cssText = "display:flex;justify-content:flex-end;gap:8px;margin-top:2px;";
      const backBtn = document.createElement("button");
      backBtn.type = "button";
      backBtn.textContent = "Retour";
      backBtn.style.cssText = `border:1px solid ${border};border-radius:9px;padding:7px 12px;background:transparent;color:${fg};font-weight:600;font-size:12.5px;cursor:pointer;`;
      backBtn.addEventListener("click", () => {
        if (creating) return;
        editing = false;
        renderBannerContent();
      });
      const confirmBtn = document.createElement("button");
      confirmBtn.type = "button";
      confirmBtn.textContent = activeTab === "update" ? "Mettre à jour" : "Enregistrer";
      confirmBtn.style.cssText = `border:0;border-radius:9px;padding:7px 14px;background:${ACCENT};color:#fff;font-weight:600;font-size:12.5px;cursor:pointer;`;
      confirmBtn.addEventListener("click", () => performSave(activeTab));
      if (activeTab === "new") { saveButton = confirmBtn; updateSaveButton(); }
      editFooter.append(backBtn, confirmBtn);

      card.append(formBox, editFooter);
      return;
    }

    // Tab 1: "Nouvel élément" compact preview (1Password style)
    if (activeTab === "new") {
      const previewCard = document.createElement("div");
      previewCard.style.cssText = `display:flex;align-items:center;gap:10px;padding:10px 12px;border-radius:11px;border:1px solid ${border};`;

      const siteIcon = buildQuickSiteIcon(30);
      const info = document.createElement("div");
      info.style.cssText = "min-width:0;flex:1;display:flex;flex-direction:column;gap:1px;";
      const tEl = document.createElement("div");
      tEl.textContent = draftTitle || defaultHost;
      tEl.style.cssText = "font-weight:600;font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;";
      const uEl = document.createElement("div");
      uEl.textContent = draftUsername || passkey?.noUsername || "Sans identifiant";
      uEl.style.cssText = `font-size:11.5px;color:${sub};overflow:hidden;text-overflow:ellipsis;white-space:nowrap;`;
      info.append(tEl, uEl);

      const editBtn = document.createElement("button");
      editBtn.type = "button";
      editBtn.style.cssText = `display:inline-flex;align-items:center;gap:5px;border:0;background:transparent;color:${fg};font:600 12.5px/1 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;padding:5px 7px;border-radius:7px;cursor:pointer;flex:0 0 auto;`;
      editBtn.innerHTML =
        '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4 12.5-12.5Z"/></svg><span>Modifier</span>';
      editBtn.addEventListener("mouseenter", () => {
        editBtn.style.background = hoverBg;
      });
      editBtn.addEventListener("mouseleave", () => {
        editBtn.style.background = "transparent";
      });
      editBtn.addEventListener("click", () => {
        if (creating) return;
        editing = true;
        renderBannerContent();
      });

      previewCard.append(siteIcon, info);
      if (!passkey) previewCard.append(editBtn);
      card.append(previewCard);

      // No vault list: the app is locked or not reached, so the destination cannot be chosen.
      if (vaults.length === 0) {
        const vaultHint = document.createElement("div");
        vaultHint.textContent = "Déverrouillez LocalVault sur cet ordinateur pour choisir le coffre.";
        vaultHint.style.cssText = `font-size:11.5px;color:${sub};padding:0 2px;`;
        card.append(vaultHint);
      }

      if (vaults.length || livePicker) card.append(vaultPicker());

      const footer = document.createElement("div");
      footer.style.cssText = "display:flex;align-items:center;justify-content:flex-start;gap:8px;";
      const saveBtn = document.createElement("button");
      saveBtn.type = "button";
      saveBtn.textContent = passkey?.save || "Enregistrer";
      saveBtn.style.cssText = `border:0;border-radius:9px;padding:8px 16px;background:${ACCENT};color:#fff;font-weight:600;font-size:13px;cursor:pointer;`;
      saveBtn.addEventListener("click", () => performSave("new"));
      if (passkey) footer.style.justifyContent = "flex-end";
      saveButton = saveBtn;
      updateSaveButton();
      footer.append(saveBtn);
      card.append(footer);
      return;
    }

    // Tab 2: "Mettre à jour l'élément existant" grouped by Account | Vault with radios
    const groups = new Map();
    for (const m of updatableMatches) {
      const gKey = `${m.account_id || ""}|${m.vault_id || ""}`;
      if (!groups.has(gKey)) {
        const meta = getVaultLabelParts(m.vault_id, m.account_name, m.account_color, m.account_id);
        groups.set(gKey, { key: gKey, meta, items: [] });
      }
      groups.get(gKey).items.push(m);
    }
    const orderedGroups = [...groups.values()].sort((a, b) => {
      if (existingItem) {
        const aHas = a.items.some((i) => i.id === existingItem.id);
        const bHas = b.items.some((i) => i.id === existingItem.id);
        if (aHas !== bHas) return aHas ? -1 : 1;
      }
      if (a.meta.isPersonal !== b.meta.isPersonal) return a.meta.isPersonal ? -1 : 1;
      return a.meta.vaultName.localeCompare(b.meta.vaultName, "fr", { sensitivity: "base" });
    });

    const listWrap = document.createElement("div");
    listWrap.style.cssText =
      "display:flex;flex-direction:column;gap:8px;max-height:270px;overflow-y:auto;padding-right:2px;";

    orderedGroups.forEach((group, groupIdx) => {
      if (groupIdx > 0) {
        const div = document.createElement("div");
        div.style.cssText = `height:1px;background:${border};margin:2px 0;flex:0 0 auto;`;
        listWrap.append(div);
      }

      const gHeader = buildAccountVaultBadge(group.meta);
      gHeader.style.padding = "2px 4px";
      listWrap.append(gHeader);

      for (const item of group.items) {
        const isChecked = selectedUpdateId === item.id;
        const row = document.createElement("button");
        row.type = "button";
        row.style.cssText = [
          "display:flex",
          "align-items:center",
          "gap:10px",
          "width:100%",
          "text-align:left",
          "border:0",
          "border-radius:10px",
          "padding:7px 8px",
          "cursor:pointer",
          `background:${isChecked ? (dark ? "rgba(26,109,255,0.16)" : "rgba(26,109,255,0.08)") : "transparent"}`,
          `color:${fg}`,
        ].join(";");
        row.addEventListener("mouseenter", () => {
          if (!isChecked) row.style.background = hoverBg;
        });
        row.addEventListener("mouseleave", () => {
          if (!isChecked) row.style.background = "transparent";
        });

        const siteIcon = buildQuickSiteIcon(28);
        const meta = document.createElement("div");
        meta.style.cssText = "min-width:0;flex:1;display:flex;flex-direction:column;gap:1px;";
        const titleEl = document.createElement("span");
        titleEl.textContent = item.title || defaultHost;
        titleEl.style.cssText =
          "font-weight:600;font-size:12.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;";
        const userEl = document.createElement("span");
        userEl.textContent = item.username || passkey?.noUsername || "Sans identifiant";
        userEl.style.cssText = `font-size:11.5px;color:${sub};overflow:hidden;text-overflow:ellipsis;white-space:nowrap;`;
        meta.append(titleEl, userEl);

        const radio = document.createElement("span");
        radio.style.cssText = [
          "width:18px",
          "height:18px",
          "border-radius:999px",
          "flex:0 0 auto",
          "display:inline-flex",
          "align-items:center",
          "justify-content:center",
          `border:${isChecked ? `5px solid ${ACCENT}` : `1.5px solid ${dark ? "rgba(255,255,255,0.32)" : "rgba(0,0,0,0.28)"}`}`,
          `background:${isChecked ? "#ffffff" : "transparent"}`,
          "box-sizing:border-box",
        ].join(";");

        row.append(siteIcon, meta, radio);
        row.addEventListener("click", () => {
          selectedUpdateId = item.id;
          draftTitle = item.title || cleanDefaultTitle;
          draftUsername = item.username || candidate.username || "";
          renderBannerContent();
        });
        listWrap.append(row);
      }
    });

    card.append(listWrap);

    const hasSelection = Boolean(selectedUpdateTarget());
    const updateFooter = document.createElement("div");
    updateFooter.style.cssText = "display:flex;justify-content:flex-end;gap:8px;padding-top:2px;";

    const editUpdateBtn = document.createElement("button");
    editUpdateBtn.type = "button";
    editUpdateBtn.textContent = "Modifier";
    editUpdateBtn.disabled = !hasSelection;
    editUpdateBtn.style.cssText = `border:1px solid ${border};border-radius:9px;padding:7px 12px;background:transparent;color:${fg};font-weight:600;font-size:12.5px;cursor:${hasSelection ? "pointer" : "default"};opacity:${hasSelection ? "1" : "0.45"};`;
    editUpdateBtn.addEventListener("click", () => {
      const chosen = selectedUpdateTarget();
      if (!chosen) return;
      draftTitle = chosen.title || cleanDefaultTitle;
      draftUsername = chosen.username || candidate.username || "";
      editing = true;
      renderBannerContent();
    });

    const updateBtn = document.createElement("button");
    updateBtn.type = "button";
    updateBtn.textContent = passkey?.save || "Mettre à jour";
    updateBtn.disabled = !hasSelection;
    updateBtn.style.cssText = `border:0;border-radius:9px;padding:7px 14px;background:${ACCENT};color:#fff;font-weight:600;font-size:12.5px;cursor:${hasSelection ? "pointer" : "default"};opacity:${hasSelection ? "1" : "0.45"};`;
    updateBtn.addEventListener("click", () => performSave("update"));

    if (!passkey) updateFooter.append(editUpdateBtn);
    updateFooter.append(updateBtn);
    card.append(updateFooter);
  };

  renderBannerContent();
  return card;
};
