import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { after, before, test } from 'node:test';
import { setTimeout as wait } from 'node:timers/promises';
import { runInNewContext } from 'node:vm';
import { startTestSession } from 'rocketwright/testing';

// Run the real action popup and service worker. Never connect to a real vault.
const extension = mkdtempSync(join(tmpdir(), 'lv-test-popup-'));
let session;
let control;
before(async () => {
  cpSync(new URL('../chrome-extension', import.meta.url), extension, { recursive: true });
  const file = (name) => join(extension, name);
  const manifest = JSON.parse(readFileSync(file('manifest.json'), 'utf8'));
  manifest.permissions = manifest.permissions.filter((name) => name !== 'nativeMessaging');
  writeFileSync(file('manifest.json'), JSON.stringify(manifest));
  const id = createHash('sha256').update(Buffer.from(manifest.key, 'base64')).digest('hex')
    .slice(0, 32).replace(/./g, (c) => String.fromCharCode(97 + parseInt(c, 16)));
  // Simulate a Mac in CI too, independently of the test browser's host.
  writeFileSync(file('popup-boot.js'), `Object.defineProperty(navigator, 'platform', { value: 'MacIntel' });
    // No test may contact a saved site. Mock only remote icon requests and
    // the test tab's metadata, leaving Chromium's local icon cache intact.
    window.iconCalls = [];
    const localFetch = globalThis.fetch;
    globalThis.fetch = async (input, options) => {
      if (!String(input).startsWith('https:')) return localFetch(input, options);
      const {credentials, referrerPolicy, redirect, cache} = options;
      window.iconCalls.push({url:String(input), credentials, referrerPolicy, redirect, cache});
      if (String(input).endsWith('/bad.png')) return new Response('error', {headers:{'Content-Type':'text/html'}});
      return new Response('<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48"><circle cx="24" cy="24" r="20" fill="#2770ff"/></svg>',
        {headers:{'Content-Type':'image/svg+xml'}});
    };
    const tabsQuery = chrome.tabs.query.bind(chrome.tabs);
    chrome.tabs.query = async (args) => {
      const tabs = await tabsQuery(args);
      if (tabs[0]?.url.includes('22-admin-icon.html?remote')) {
        const {iconTab} = await chrome.storage.local.get('iconTab');
        if (iconTab) Object.assign(tabs[0], iconTab);
      }
      return tabs;
    };
    window.addEventListener('load', () => {
      window.lightweightBoot = !document.querySelector('script[src="popup.js"],script[src="detect.js"],link[href="popup.css"]');
    });\n`
    + readFileSync(file('popup-boot.js'), 'utf8'));
  // Replace only the system authenticator in the throwaway copy.
  writeFileSync(file('passkey-guard.js'), `
    if (navigator.credentials && location.search === '?quick-fr') {
      for (const method of ['create', 'get']) {
        Object.defineProperty(navigator.credentials, method, {configurable:true, value:async () => ({id:'system'})});
      }
    }\n` + readFileSync(file('passkey-guard.js'), 'utf8'));
  writeFileSync(file('control.html'), '<!doctype html><title>Test</title>');
  writeFileSync(file('background.js'), readFileSync(file('background.js'), 'utf8')
    // Simulate browser-provided navigation metadata in the isolated test extension only.
    .replace('chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {', header => header + `
      if (message.cmd === 'open-popup' && new URL(sender.url).search === '?toolbar-denied') {
        const originalOpen = chrome.action.openPopup;
        chrome.action.openPopup = async () => {
          chrome.action.openPopup = originalOpen;
          const {toolbarAttempts = 0} = await chrome.storage.session.get("toolbarAttempts");
          await chrome.storage.session.set({toolbarAttempts:toolbarAttempts + 1});
          throw new Error("Toolbar unavailable");
        };
      }
      const testURL = sender.tab && ({
        '?quick-fr':message.cmd?.startsWith('passkey_') ? 'https://accounts.monapp.example/' : null,
        '?lv-start':'https://accounts.google.com/update',
        '?lv-check':'https://myaccount.google.com/u/3/security-checkup/1',
        '?lv-other':'https://myaccount.google.com.example.org/u/3/security-checkup/1',
        '?lv-mail':'https://mail.google.com/mail/u/3/',
      })[new URL(sender.url).search];
      if (testURL && message.cmd !== 'open-save-popup') {
        sender = {...sender, url:testURL, origin:new URL(testURL).origin, tab:{...sender.tab,url:testURL}};
        if (message.cmd === 'save-candidate' || (message.cmd === 'matches' && !message.continuationId)) {
          message.url = testURL;
        }
      }
    `) + `
    // Keep the worker's real queue, port lifetime and timers in the test.
    // The test manifest has no nativeMessaging permission.
    chrome.runtime.connectNative = () => {
      let receive, disconnected, closed = false;
      return {
        onMessage: { addListener(fn) { receive = fn; } },
        onDisconnect: { addListener(fn) { disconnected = fn; } },
        disconnect() { closed = true; },
        async postMessage(command) {
          const result = await fakeHost(command);
          if (closed) return;
          if (!result) disconnected();
          else receive({ ...result, id: command.id });
        }
      };
    };
    async function fakeHost(command) {
      const {fixture} = await chrome.storage.local.get("fixture");
      if (fixture) {
        const {accounts, vaults, items} = fixture;
        if (fixture.lockOnFrame && command.cmd === "matches" && command.url === "https://frame.example.org/") {
          await setBrowserLocked(true);
        }
        if (fixture.firstMatchLost && command.cmd === "matches") {
          await chrome.storage.local.set({fixture:{...fixture,firstMatchLost:false}});
          return nativeTimeoutAnswer();
        }
        if (fixture.matchTimeout && command.cmd === "matches") return nativeTimeoutAnswer();
        if (fixture.matchDelay && command.cmd === "matches") {
          const {reads = 0} = await chrome.storage.session.get("reads");
          await chrome.storage.session.set({reads: reads + 1});
          await new Promise(resolve => setTimeout(resolve, fixture.matchDelay));
        }
        if (fixture.desktopLocked && command.cmd === "matches") {
          return {ok:false, unlocked:false, error:"coffre verrouillé"};
        }
        if (command.cmd === "status" && fixture.activeAccount) {
          return {ok:true, unlocked:true, active_account_id:fixture.activeAccount};
        }
        if (command.cmd === "autofill_profiles") {
          if (fixture.slowProfiles) {
            await chrome.storage.session.set({profileRead:'pending'});
            await new Promise(resolve => setTimeout(resolve, 900));
            await chrome.storage.session.set({profileRead:'done'});
          }
          if (fixture.trackScope) await chrome.storage.session.set({profileScope:command.scope_account_id || null});
          if (fixture.opening) {
            await chrome.storage.local.set({fixture:{...fixture,opening:false}});
            return {ok:true,identities:fixture.openingProfiles || [],cards:[],accounts_opening:true};
          }
          return {ok:true, identities:fixture.profiles || [], cards:[], ...fixture.profileStatus};
        }
        if (command.cmd === "browser_unlock_cancel" && fixture.verification) {
          await chrome.storage.session.set({cancelledApproval:command.request_id});
          return {ok:true};
        }
        if (command.cmd === "unlock_via_app" && fixture.verification) {
          if (!command.system_prompt) return {ok:false};
          return {ok:true, pending:true, request_id:'verify-' + command.account_id};
        }
        if (command.cmd === "passkey_register" || command.cmd === "passkey_sign") {
          if (fixture.verification === 'pending') return {ok:true, pending:true};
          if (fixture.verification && (!command.verification_required || command.verification_id !== 'verify-two' ||
              fixture.verification === 'denied')) return {ok:false, verification_failed:true};
        }
        if (command.cmd === "passkey_register") {
          if (fixture.registrationFailure) return {ok:false};
          await chrome.storage.session.set({pkTest:{account:command.account_id, newItem:command.new_item, vault:command.vault_id, item:command.item_id || null, ...(command.email && {email:command.email})}});
          return {ok:true, credential_id_b64:'AQ', client_data_json_b64:'Ag', attestation_object_b64:'Aw',
            authenticator_data_b64:'BA', public_key_spki_b64:'BQ', account_id:command.account_id, vault_id:command.vault_id, item_id:command.item_id || 'created'};
        }
        if (command.cmd === "passkey_list" && fixture.emptyPasskeys) return {ok:true, passkeys:[]};
        if (command.cmd === "passkey_list") return {ok:true, passkeys:[{item_id:'login-b', vault_id:'b', account_id:'two',
          user_name:'member@example.org', credential_id:'AQ', title:'Demo'}]};
        if (command.cmd === "passkey_sign") return {ok:true, credential_id_b64:command.credential_id,
          client_data_json_b64:'Ag', authenticator_data_b64:'BA', signature_b64:'BQ', user_handle_b64:'Bg'};
        if (command.cmd === "save") {
          if (fixture.identityEditor) {
            const fields = command.custom_fields || [];
            const secrets = fields.filter(f => f.kind === "password" && /^(Usual password|Mot de passe habituel)$/.test(f.name));
            await chrome.storage.session.set({identitySave:{
              count:secrets.length, exact:secrets[0]?.value === " synthetic value ",
              kind:command.kind || "edit", loginPassword:!!command.password,
            }});
            return {ok:true};
          }
          if (fixture.recovery) {
            if (command.totp_uri) return {ok:true, item_id:command.item_id, account_id:'one', vault_id:'v'};
            const {writes = 0} = await chrome.storage.session.get("writes");
            await chrome.storage.session.set({writes:writes + 1, recoverySave:{
              id:command.item_id, count:command.recovery_codes.length, account:command.scope_account_id, vault:command.vault_id,
              onlyCodes:!command.password && !command.totp_uri && !command.username,
            }});
            return {ok:true};
          }
          if (fixture.editFields) {
            const item = items.find(row => row.id === command.item_id);
            if (!item) return {ok:false};
            Object.assign(item, {custom_fields:command.custom_fields, username:command.username, password:command.password});
            await chrome.storage.local.set({fixture});
          }
          await chrome.storage.session.set({savedAccount:command.scope_account_id || null, savedItem:command.item_id || null, savedOrigin:command.url, savedTest:{vault:command.vault_id,password:command.password}});
          return {ok:true};
        }
        // An older host may ignore request filters. Never return an unrelated suggestion.
        if (["vaults","save_vaults"].includes(command.cmd) && fixture.desktopLocked) {
          return {ok:false,unlocked:false,error:'coffre verrouillé'};
        }
        if (["vaults","save_vaults"].includes(command.cmd)) {
          return {ok:true, accounts, vaults, scoped_recovery_save:fixture.recovery, can_create_vault:fixture.creation};
        }
        if (command.cmd === "create_save_vault") {
          if (!fixture.creation || fixture.refuse || command.password || command.username ||
              !vaults.some(v => v.account_id === command.account_id && v.id === command.vault_id)) return {ok:false};
          const account = accounts.find(a => a.id === command.account_id);
          vaults.push({id:'created', name:command.title, account_id:account.id, account_name:account.name});
          await chrome.storage.local.set({fixture});
          return {ok:true, account_id:account.id, vault_id:'created'};
        }
        if (command.cmd === "matches") return {ok: true, matches: (fixture.siteItems || items).map(
          row => ({...row, login_email:command.include_login_email ? row.login_email : undefined})), locked_accounts: fixture.lockedAccounts || [], requested: command.vault_ids, scope: command.scope_account_id};
        if (command.cmd === "list_items" && fixture.globalSearch) {
          await new Promise(resolve => setTimeout(resolve, 450));
        }
        if (command.cmd === "search" && fixture.globalSearch) {
          await new Promise(resolve => setTimeout(resolve, 300));
          return {ok:true, items:items.filter(row => row.username.includes(command.query))};
        }
        if (command.cmd === "list_items" || command.cmd === "search") return {ok: true, items};
        if (command.cmd === "autofill_fill") {
          if (fixture.fillDelay) await new Promise(resolve => setTimeout(resolve, fixture.fillDelay));
          const item = items.find(row => row.id === command.item_id);
          if (fixture.expiringCode) {
            await chrome.storage.local.set({fixture:{...fixture,expiringCode:false}});
            return {ok:true, username:item.username, totp:'000000', totp_seconds:1};
          }
          return {ok:true, username:item.username, login_email:command.include_login_email ? item.login_email : undefined,
            password:item.password, has_passkey:item.has_passkey, totp:fixture.testCodes?.[item.id] || '123456'};
        }
        if (command.cmd === "reveal" && fixture.preview) {
          if (fixture.trackScope) await chrome.storage.session.set({revealScope:command.scope_account_id || null});
          const item = items.find(row => row.id === command.item_id);
          if (item?.kind === "identity") await chrome.storage.session.set({profileRead:item.id});
          if (item) return {...item, ok:true, item_id:item.id};
        }
        if (command.cmd === "reveal") return {ok: false};
      }
      const { mode, calls } = await chrome.storage.local.get(['mode', 'calls']);
      if (command.cmd === 'unlock_touch_id') {
        if (mode === 'delayed') await chrome.storage.local.set({toolbarSlot:command.toolbar || null});
        await chrome.storage.local.set({ calls: [...(calls || []), command.biometric_only] });
        if (mode === 'disconnect') return null;
        if (mode === 'delayed') {
          await new Promise(resolve => {
            const listener = (changes, area) => {
              if (area !== 'local' || !changes.decision) return;
              chrome.storage.onChanged.removeListener(listener);
              resolve();
            };
            chrome.storage.onChanged.addListener(listener);
          });
          const {decision} = await chrome.storage.local.get('decision');
          if (decision !== 'accept') return { ok: false, unlocked: false, error: 'Annulé' };
        }
        if (mode === 'success' || mode === 'delayed') {
          await chrome.storage.local.set({ mode: 'open' });
          return { ok: true, unlocked: true };
        }
        if (mode === 'closed') await new Promise(resolve => setTimeout(resolve, 400));
        return { ok: false, unlocked: false, error: 'Annulé' };
      }
      if (mode === 'stale-port' && command.cmd === 'status') {
        await chrome.storage.local.set({ mode: 'cancel' });
        return null;
      }
      if (mode === 'stalled' && command.cmd === 'status') {
        await chrome.storage.local.set({mode:'password'});
        await new Promise(resolve => setTimeout(resolve, 3700));
      }
      if (mode === 'slow') await new Promise(resolve => setTimeout(resolve, 2500));
      if (mode === 'offline') return { ok: false, offline: true, connection_error: 'missing' };
      if (mode === 'denied') {
        const { refusals = 0 } = await chrome.storage.local.get('refusals');
        await chrome.storage.local.set({ refusals: refusals + 1 });
      }
      if (mode === 'unreachable' || mode === 'denied') {
        return {ok: false, offline: true, connection_error: mode};
      }
      return { ok: true, exists: mode !== 'empty', unlocked: mode === 'open',
        touch_id_available: mode !== 'password', toolbar_touch: mode === 'delayed' };
    };
  `);
  // Only expose the closed field popup in the disposable test copy.
  writeFileSync(file('options.js'), readFileSync(file('options.js'), 'utf8').replace(
    'async function load() {', 'async function load() { await new Promise(resolve => { window.resumeSettings = resolve; });',
  ));
  const hook = 'globalThis.__localVaultAnalyzePageFields = analyzePageFields;';
  writeFileSync(file('content.js'), readFileSync(file('content.js'), 'utf8')
    .replace('location.origin !== "https://accounts.google.com" || !form', 'location.search !== "?google-password" || !form')
    .replace('ext.i18n?.getUILanguage?.()', '(location.search === "?quick-fr" ? "fr-FR" : ext.i18n?.getUILanguage?.())')
    .replace('activePasskeyOverlay = host;', 'activePasskeyOverlay = host; globalThis.passkeyCard = card;')
    .replace(hook, hook + `
    globalThis.fieldMenu = {
      hasRedactedOffer() {
        const candidate = saveOffer?.model.candidate;
        return !!candidate?.redirected && !candidate.password && candidate.url === 'https://accounts.google.com';
      },
      moreEmails() { showEmailPicker(); },
      passwordAccounts(expand = false) {
        if (expand) [...popupShadow.querySelectorAll('button')].find(button => button.textContent === quickLabel('showAll'))?.click();
        return getFilteredPopupSuggestions().map(entry => entry.username);
      },
      hasMoreEmails() { return !!popupShadow.querySelector("[data-lv-emails]"); },
      filterEmails(query) {
        const input = popupShadow.querySelector("input[data-lv-popup-search]");
        input.value = query;
        input.dispatchEvent(new Event('input'));
        return getFilteredPopupSuggestions().map(row => row.title);
      },
      lockState() {
        return {
          browser:this.text().includes(accountText.browserLocked),
          desktop:this.text().includes(accountText.desktopLocked),
          action:this.text().includes(passkeyText.unlock),
          manual:this.text().includes(accountText.openManually),
        };
      },
      hasTimeoutMessage() { return this.text().includes(accountText.unavailable); },
      openUsername() { openSuggestionsForField(document.querySelector('[name=username]'), {userAsked:true,forceOpen:true}); },
      fillCode() { revealAndFillLogin('login', document.getElementById('otp'), true, {autoAdvanceTotp:true}); },
      async returnToPassword(passwordDone = true) {
        await sendRuntimeMessageAsync({cmd:'set-login-flow', itemId:'login', username:'demo@example.org',
          url:location.href, passwordDone, autoSubmit:passwordDone});
        scheduleLoginFlowCheck();
      },
      async flowActive() {
        return !!(await sendRuntimeMessageAsync({cmd:'get-login-flow',url:location.href})).flow;
      },
      notice() { return bannerShadow.textContent + noticeShadow.textContent; },
      linkSetup() {
        saveOffer = {id:123, model:{candidate:{username:"old@example.org"}}};
        showOtpQrBanner({issuer:"Example",account:"new@example.org",uri:"test-only"}, [
          {id:"new", title:"Example", username:"new@example.org", _fromDomainMatch:true},
        ], {hasDomainMatch:true});
        bannerShadow.lastElementChild.lastElementChild.firstElementChild.click();
      },
      linked() { return lastLinkedItemId === "new"; },
      async legacyTargets() { return (await recoveryTargets(location.href))?.vaults.length; },
      expireSetup() {
        lastLinkedAt = 0;
        remembered = detect.remember("old", Date.now());
      },
      recovery() {
        if (!recoveryCard?.isConnected) return null;
        const select = recoveryCard.querySelector("select");
        return {id:select.value ? JSON.parse(select.value)[2] : "", disabled:recoveryCard.querySelector("button")?.disabled,
          masked:!/[0-9]{9}/.test(recoveryCard.textContent),
          offered:!!saveOffer, choices:Array.from(select.options, option => option.value ? JSON.parse(option.value) : [])};
      },
      saveRecovery() { recoveryCard.querySelector("button").click(); },
      showStatus() {
        showSaveToast('Example');
        const status = noticeShadow.querySelector('[role=status]');
        const bounds = status.getBoundingClientRect();
        return [status.textContent, Math.abs(bounds.left + bounds.width/2 - innerWidth/2) < 1,
          bounds.bottom < innerHeight, getComputedStyle(status).backgroundColor, bannerHost.isConnected];
      },
      dialogHitTargets() {
        const row = [...popupShadow.querySelectorAll('button')].find(btn => btn.textContent.includes('Example'));
        const badge = trackedFields.get(currentField)?.btn;
        const reachable = (element, host) => {
          if (!element?.isConnected) return false;
          const rect = element.getBoundingClientRect();
          return rect.width > 0 && rect.height > 0 &&
            document.elementFromPoint(rect.left + rect.width/2, rect.top + rect.height/2) === host;
        };
        return [reachable(row, popupHost), reachable(badge, badgesHost)];
      },
      clickExample() {
        const row = [...popupShadow.querySelectorAll('button')].find(btn => btn.textContent.includes('Example'));
        if (!row || !popupHost.isConnected || popupHost.getBoundingClientRect().top < currentField.getBoundingClientRect().bottom) return false;
        row.dispatchEvent(new PointerEvent('pointerdown', {bubbles:true, composed:true}));
        row.dispatchEvent(new MouseEvent('mousedown', {bubbles:true, composed:true, cancelable:true}));
        return true;
      },
      fieldLogos() {
        return [...trackedFields.values()].filter(({btn}) => btn.isConnected).map(({btn}) => {
          const logo = btn.querySelector('button:first-child > :first-child');
          return !!logo && logo.getBoundingClientRect().width > 0 &&
            (logo instanceof SVGElement ? logo.getBBox().width > 0 : logo.naturalWidth > 0);
        });
      },
      breakImageLinks() {
        for (const {btn} of trackedFields.values()) {
          for (const image of btn.querySelectorAll('img')) image.src = 'data:image/png;base64,AA==';
        }
      },
      badgeGap(id) {
        const field = document.getElementById(id);
        const {btn} = trackedFields.get(field) || {};
        if (!btn || btn.style.display === 'none') return null;
        return Math.round(field.getBoundingClientRect().right - btn.getBoundingClientRect().right);
      },
      badges() { return [...trackedFields.values()].filter(entry=>entry.btn.isConnected && entry.btn.style.display!=='none').length; },
      menuState() {
        return [popupHost.isConnected, ...[...trackedFields.values()].map(({btn}) =>
          btn.querySelector('button[data-lv-pill-part="caret"]').getAttribute('aria-expanded'))];
      },
      clickFirstLogin() {
        popupShadow.querySelector('[data-lv-popup-list]').firstElementChild.dispatchEvent(
          new MouseEvent('mousedown', {button:0, bubbles:true, cancelable:true}));
      },
      newPassword() { openSuggestionsForField(document.getElementById('new'), {quickFillIfSingle:true,userAsked:true}); },
      pickPassword(index) { chooseSuggestion(getFilteredPopupSuggestions()[index]); },
      recent(id) { lastFilledLogin = {itemId:id, host:location.hostname, at:Date.now()}; },
      generate(value) { fillPasswordValue(document.querySelector('[name=password]'), value); },
      hasInlineSave() { return bannerHost.isConnected && !!bannerShadow.querySelector('[aria-haspopup]'); },
      open() { openSuggestionsForField(document.querySelector('#otp'), {userAsked:true, forceOpen:true}); },
      text() { return popupShadow.textContent; },
      addresses() { return [...popupShadow.querySelectorAll('span')].map(node => node.textContent).filter(text => text.endsWith('@example.org')); },
      password() { openSuggestionsForField(document.querySelector('#password'), {userAsked:true, forceOpen:true}); scheduleQuickSignInCheck(); },
      fillCombined() { revealAndFillLogin('login', document.getElementById('password'), false); },
      clickCode() { quickShadow.querySelector('[data-quick-wrap] button').click(); },
      chooseCode(id) { revealAndFillLogin(id, document.getElementById('otp'), true); scheduleLoginFlowCheck(); },
      staleSetup() { lastLinkedItemId = 'admin'; lastLinkedAt = Date.now(); },
      rememberLogin() { remembered = detect.remember('login', Date.now()); },
      banner() { return quickShadow.textContent; },
      hasBanner() { return quickHost.isConnected; },
      dismissMenu() { closePopup(); return quickHost.checkVisibility({visibilityProperty:true}) && !quickHost.inert; },
      placement() {
        const rect = popupHost.getBoundingClientRect();
        const field = currentField.getBoundingClientRect();
        const list = popupShadow.querySelector('[data-lv-popup-list]');
        return {above:rect.bottom <= field.top, below:rect.top >= field.bottom,
          fits:rect.top >= 6 && rect.bottom <= innerHeight - 6 && rect.height > 100,
          scrolls:list.scrollHeight > list.clientHeight,
          banner:quickHost.checkVisibility({visibilityProperty:true}), inert:quickHost.inert};
      },
      moveDuringFade() {
        const panel = document.getElementById('signin');
        const matches = quickMatches.slice();
        panel.style.opacity = '0';
        checkQuickTarget();
        const hidden = !quickHost.isConnected;
        // A field lookup completes mid-fade, before transitionend updates visibility.
        panel.style.opacity = '0.8';
        scheduleQuickSignInCheck({matches});
        const visible = quickHost.isConnected;
        panel.style.transform = 'translateX(120vw)';
        checkQuickTarget();
        return [hidden, visible, !quickHost.isConnected];
      },
      hasLoginTarget() { return !!findPreferredField("login"); },
      tryApiFill() { fillPasswordValue(document.getElementById("key"), "example"); },
      hasSaveCandidate() { return !!lastTypedSaveCandidate; },
      badge(id) { openSuggestionsForField(document.getElementById(id), {quickFillIfSingle:true,userAsked:true,forceOpen:true}); },
      fillProfile(id) { revealAndFillIdentity('profile', document.getElementById(id)); },
      fillLogin(id, options) { revealAndFillLogin('login', document.getElementById(id), false, options); },
      startEmail() {
        openSuggestionsForField(document.querySelector('[name=email]'), {userAsked:true,forceOpen:true});
      },
      enterConsumed() {
        let consumed = false;
        handlePopupKey('Enter', () => { consumed = true; });
        return consumed;
      },
      startLogin() {
        openSuggestionsForField(document.querySelector('[name=password]'), {userAsked:true, forceOpen:true});
        scheduleQuickSignInCheck();
      },
      header() {
        const pill = quickShadow.querySelector('[data-quick-wrap]').firstElementChild;
        const {x,y,width,height} = pill.getBoundingClientRect();
        return {text:pill.textContent, x,y,width,height};
      },
      expand() { quickShadow.querySelector('[aria-expanded]').click(); },
      quickAddresses() { return [...quickShadow.querySelectorAll('span')].map(node => node.textContent).filter(text => text.includes('@')); },
      quickSelect(id) { triggerQuickSignIn(quickMatches.find(item => item.id === id)); },
      search(text) {
        const input = quickShadow.querySelector('input');
        input.value = text;
        input.dispatchEvent(new Event('input'));
      },
      choose() { chooseSuggestion(getFilteredPopupSuggestions()[0]); }
    };
  `));
  session = await startTestSession({ extensions: [extension], serve: fileURLToPath(new URL('./pages', import.meta.url)) });
  control = await session.open('chrome-extension://' + id + '/control.html');
});
after(async () => {
  await session?.close();
  rmSync(extension, { recursive: true, force: true });
});

async function popup(expression) {
  return control.evaluate(`const view = chrome.extension.getViews({type: 'popup'})[0];
    return view ? (${expression}) : null;`);
}

async function until(expression) {
  const end = Date.now() + 3500;
  while (Date.now() < end) {
    if (await popup(expression)) return;
    await wait(25);
  }
  assert.fail('Timed out waiting for ' + expression);
}

async function open(mode, enrolled = true) {
  await popup('view.close()');
  await control.evaluate('return chrome.storage.local.remove("decision")');
  await control.evaluate(`return chrome.storage.session.clear()`);
  await control.evaluate(`return chrome.storage.local.set({
    mode: '${mode}', calls: [], lv_browser_enrolled: ${enrolled}, lv_browser_locked: ${mode !== 'open'}
  })`);
  if (mode === 'slow') {
    await control.evaluate(`return chrome.storage.local.set({lv_browser_locked: false})`);
    await control.evaluate(`return chrome.storage.session.set({
      lv_popup_snapshot: {savedAt: Date.now(), unlocked: true, revision: 1, vaultFilterKey: '',
        allItems: [{id: 'cached', title: 'Cached item', kind: 'login'}]}
    })`);
  }
  const start = Date.now();
  await control.evaluate('return chrome.action.openPopup()');
  await until("view.document.querySelector('.offline-wrap, .split')");
  return Date.now() - start;
}

async function calls() {
  return control.evaluate("return chrome.storage.local.get('calls').then(data => data.calls)");
}

test('settings link to Lobby Suite and ship a scannable iPhone code without the desktop app', async () => {
  const url = await control.evaluate("return chrome.runtime.getURL('options.html')");
  const page = await session.open(url);
  try {
    assert.equal(await page.evaluate(`
      document.querySelectorAll('.nav-item')[1].click();
      return !location.hash && !document.querySelector('input, select, .nav-item:enabled')
        && !!document.querySelector('.desktop-download a');
    `), true);
    const links = await page.evaluate(`
      const image = document.querySelector('.mobile-download img');
      await image.decode();
      const script = document.createElement('script');
      script.src = chrome.runtime.getURL('vendor/jsQR.js');
      await new Promise((resolve, reject) => {
        script.onload = resolve;
        script.onerror = reject;
        document.head.append(script);
      });
      const canvas = document.createElement('canvas');
      const width = canvas.width = image.width;
      const height = canvas.height = image.height;
      const ctx = canvas.getContext('2d');
      ctx.drawImage(image, 0, 0, width, height);
      const code = jsQR(ctx.getImageData(0, 0, width, height).data, width, height);
      return [...Array.from(document.querySelectorAll('.downloads a'), link => link.href), code?.data];
    `);
    assert.deepEqual(links, ['https://lobby.antoinep-templates.workers.dev/apps/localvault',
      'https://apps.apple.com/app/id6846352307', 'https://apps.apple.com/app/id6846352307']);
    assert.equal(await page.evaluate(`
      window.resumeSettings();
      for (let attempt = 0; attempt < 100; attempt++) {
        if (document.querySelector('.nav-item:enabled') && document.querySelector('input')) return true;
        await new Promise(resolve => setTimeout(resolve, 25));
      }
      return false;
    `), true);
  } finally {
    await page.close();
  }
});

test('the popup renders before a slow host replies', async (t) => {
  const elapsed = await open('slow');
  assert.ok(elapsed < 2000, 'loading UI after ' + elapsed + ' ms');
  t.diagnostic('Loading UI after ' + elapsed + ' ms');
  assert.equal(await popup('view.lightweightBoot'), true);
  await wait(100);
  assert.equal(await popup("!!view.document.querySelector('#left-pane')"), false);
  await wait(950);
  assert.doesNotMatch(await popup("view.document.body.innerText"), /Autoriser|autorisation/i);
  assert.equal(await popup("!!view.document.querySelector('#left-pane')"), false);
  await popup('view.close()');
});

test('offline and missing accounts never prompt', async () => {
  await open('offline');
  await until("view.document.body.innerText.includes('Ouvrez LocalVault')");
  assert.deepEqual(await calls(), []);
  await open('empty');
  await until("view.document.body.innerText.includes('Aucun compte')");
  assert.deepEqual(await calls(), []);
});

test('an interrupted link is not reported as a closed or uninstalled app', async () => {
  await open('unreachable');
  await until("view.document.body.innerText.includes('interrompue')");
  assert.equal(await popup("!!view.document.querySelector('.offline-card button')"), false);
  assert.deepEqual(await calls(), []);
  await open('denied');
  await until("view.document.body.innerText.includes('Connexion refusée')");
  assert.deepEqual(await calls(), []);
});

test('a stalled opening status leaves the spinner and recovers without prompting', async () => {
  await open('stalled');
  await until("view.document.body.innerText.includes('interrompue')");
  await until("view.document.activeElement?.type === 'password'");
  assert.deepEqual(await calls(), []);
});

test('a stale port on opening recovers before the only Touch ID attempt', async () => {
  await open('stale-port');
  await until("view.document.activeElement?.type === 'password'");
  assert.deepEqual(await calls(), [true]);
});

test('an interrupted link has no lock icon and reconnects to the password form', async () => {
  await open('unreachable');
  await until("view.document.body.innerText.includes('interrompue')");
  assert.equal(await popup("view.document.querySelector('.brand-btn img').src.endsWith('/icon-32.png')"), true);
  assert.equal(await popup("!!view.document.querySelector('input[type=password]')"), false);
  assert.deepEqual(await calls(), []);
  await control.evaluate("return chrome.storage.local.set({mode: 'password'})");
  await until("view.document.activeElement?.type === 'password'");
  assert.equal(await popup("view.document.querySelector('.brand-btn img').src.endsWith('/icon-locked-32.png')"), true);
  assert.deepEqual(await calls(), []);
});

test('an interrupted link recovers to an already open desktop without a prompt', async () => {
  await open('unreachable');
  await until("view.document.body.innerText.includes('interrompue')");
  await control.evaluate("return chrome.storage.local.set({mode: 'open', lv_browser_locked: false})");
  await until("view.document.querySelector('#left-pane')");
  assert.deepEqual(await calls(), []);
});

test('a refusal during reconnection stops polling without a second request', async () => {
  await open('offline');
  await until("view.document.body.innerText.includes('Ouvrez LocalVault')");
  await control.evaluate("return chrome.storage.local.set({mode: 'denied', refusals: 0})");
  await until("view.document.body.innerText.includes('Connexion refusée')");
  await wait(1800);
  assert.equal(await control.evaluate("return chrome.storage.local.get('refusals').then(d => d.refusals)"), 1);
});

test('first browser authorization remains explicit', async () => {
  await open('cancel', false);
  await until("view.document.body.innerText.includes('Autoriser ce navigateur')");
  assert.deepEqual(await calls(), []);
});

test('without biometrics the password field is focused', async () => {
  await open('password');
  await until("view.document.activeElement?.type === 'password'");
  assert.deepEqual(await calls(), []);
});

test('one automatic Touch ID attempt, password after cancellation', async () => {
  await open('cancel');
  await until("view.document.activeElement?.type === 'password'");
  assert.deepEqual(await calls(), [true]);
});

test('a destroyed popup resumes on password without looping', async () => {
  await open('closed');
  await until("view.document.querySelector('.touch-pending')");
  await popup('view.close()');
  await until("view.document.activeElement?.type === 'password'");
  assert.deepEqual(await calls(), [true]);
});

test('a late Touch ID reply keeps the prompt alive and survives reopening', async () => {
  await open('delayed');
  await until("view.document.querySelector('.touch-pending')");
  // Exercise both old 35-second deadlines with real timers on demand.
  await wait(process.env.LV_LONG_TOUCH_TEST ? 37000 : 450);
  assert.equal(await popup("!!view.document.querySelector('.touch-pending')"), true);
  const slot = await control.evaluate("return chrome.storage.local.get('toolbarSlot').then(d => d.toolbarSlot)");
  assert.deepEqual(slot, await popup(`(() => {
    const rect = view.document.querySelector('.touch-pending').getBoundingClientRect();
    return [view.innerWidth, view.innerHeight, view.innerHeight - rect.top - rect.height / 2];
  })()`));
  assert.equal(await popup("!!view.document.querySelector('.touch-pending svg')"), false);
  assert.deepEqual(await calls(), [true]);
  const status = await control.evaluate("return chrome.runtime.sendMessage({cmd:'status'})");
  assert.equal(status.unlocked, false);
  await popup('view.close()');
  await control.evaluate('return chrome.action.openPopup()');
  await until("view.document.querySelector('.touch-pending')");
  await control.evaluate("return chrome.storage.local.set({decision:'accept'})");
  await until("view.document.querySelector('#left-pane')");
  assert.deepEqual(await calls(), [true]);
});

test('a later browser lock wins over a delayed biometric success', async () => {
  await open('delayed');
  await until("view.document.querySelector('.touch-pending')");
  await until("view.chrome.storage.local.get('calls').then(d => d.calls.length === 1)");
  await control.evaluate("return chrome.runtime.sendMessage({cmd:'lock_browser'})");
  await control.evaluate("return chrome.storage.local.set({decision:'accept'})");
  await until("view.document.activeElement?.type === 'password'");
  assert.equal(await control.evaluate("return chrome.storage.local.get('lv_browser_locked').then(d => d.lv_browser_locked)"), true);
  assert.equal(await popup("!!view.document.querySelector('#left-pane')"), false);
  assert.deepEqual(await calls(), [true]);
});

test('a real native disconnect stops the prompt without retrying it', async () => {
  await open('disconnect');
  await until("view.document.body.innerText.includes('interrompue')");
  assert.deepEqual(await calls(), [true]);
});

test('Touch ID success shows the vault', async () => {
  await open('success');
  await until("view.document.querySelector('#left-pane')");
  assert.deepEqual(await calls(), [true]);
});

test('an already unlocked browser never prompts again', async () => {
  await open('open');
  await until("view.document.querySelector('#left-pane')");
  assert.deepEqual(await calls(), []);
});

test('the fallback creation tab asks for a password without opening Touch ID', async () => {
  await popup('view.close()');
  await control.evaluate("return chrome.storage.local.set({mode: 'cancel', calls: [], lv_browser_locked: true})");
  const tab = await session.open(new URL('/popup.html?create=login', control.url()).href);
  try {
    const ready = await tab.evaluate(`return new Promise(resolve => {
      const timer = setInterval(() => {
        if (document.querySelector('.unlock-form')) { clearInterval(timer); resolve(true); }
      }, 20);
      setTimeout(() => { clearInterval(timer); resolve(false); }, 2500);
    })`);
    assert.equal(ready, true);
    assert.deepEqual(await calls(), []);
  } finally {
    await tab.close();
  }
});

test('one vault across accounts survives closing, locking and reconnecting', async () => {
  const accounts = ['Hotel', 'Service', 'Office'].map((name, i) => ({id: 'acc' + i, name, unlocked: true}));
  const vaults = accounts.map(({id}, i) => ({
    account_id: id, id: '00000000-0000-4000-8000-00000000000' + i,
    name: i === 2 ? 'Archive' : 'Restaurant', kind: 'shared', icon: i === 1 ? 'fluent:lotus' : '',
  }));
  const items = Array.from({length: 15}, (_, i) => {
    const vault = vaults[i < 13 ? 0 : i - 12];
    return {account_id: vault.account_id, vault_id: vault.id, id: 'demo' + i, title: 'Google ' + i,
      username: 'test' + i, kind: 'login'};
  });
  const set = (data) => control.evaluate(`return chrome.storage.local.set(${JSON.stringify(data)})`);
  const matches = () => control.evaluate("return chrome.runtime.sendMessage({cmd:'matches',url:'https://accounts.example.org'})");
  const click = (selector) => popup(`view.document.querySelector('${selector}').click()`);
  const drawer = async (count) => {
    await until("view.document.querySelector('.split') && view.document.querySelector('.brand-btn')");
    await click('.brand-btn');
    await until(`view.document.querySelectorAll('.drawer-account-group').length === ${count}`);
    assert.equal(await popup("view.document.querySelectorAll('button.drawer-account-row.clickable').length"), 1);
  };
  const fixture = {accounts, vaults, items};
  try {
    await set({fixture, lv_suggestion_scope: null});
    await open('open');
    await drawer(3);
    await until("view.document.querySelector('.drawer-account-group:nth-of-type(2) .drawer-vault-badge img')?.naturalWidth > 0");
    assert.match(await popup("view.document.querySelector('.drawer-account-group:nth-of-type(2) .drawer-vault-badge img').src"), /\/lotus\.webp$/);
    assert.equal((await matches()).matches.length, 15);
    await click('.drawer-account-group:nth-of-type(2) .drawer-vault-row');
    await until("view.document.querySelector('.vault-scope-name')?.textContent === 'Service › Restaurant'");
    await until("view.document.querySelector('.vault-scope-dot img')?.naturalWidth > 0");
    assert.match(await popup("view.document.querySelector('.vault-scope-dot img').src"), /\/lotus\.webp$/);
    const scoped = await matches();
    assert.deepEqual(scoped.requested, [vaults[1].id]);
    assert.equal(scoped.scope, 'acc1');
    assert.deepEqual(scoped.matches.map((m) => m.id), ['demo13']);
    await drawer(3);
    await click('.drawer-vault-row.selected');
    await until("!view.document.querySelector('.accounts-drawer')");
    await open('password');
    await set({fixture: {accounts: accounts.slice(0, 1), vaults: vaults.slice(0, 1), items: items.slice(0, 13)}});
    await open('open');
    await until("view.document.querySelector('.vault-scope-name')?.textContent === 'Coffre indisponible'");
    assert.deepEqual((await matches()).matches, []);
    await set({fixture});
    await open('open');
    await until("view.document.querySelector('.vault-scope-name')?.textContent === 'Service › Restaurant'");
    assert.equal((await matches()).matches.length, 1);
    // One shared UUID, separate account permissions and labels.
    const shared = {...vaults[1], account_id: accounts[0].id, name: "Other"};
    await set({fixture: {accounts, vaults: [shared, ...vaults], items: [
      ...items, {...items[13], account_id: accounts[0].id, id: "other"}
    ]}});
    await open('open');
    await until("view.document.querySelector('.vault-scope-name')?.textContent === 'Service › Restaurant'");
    assert.deepEqual((await matches()).matches.map((m) => m.id), ['demo13']);
    await set({fixture});
    await set({lv_prefs: {enabledVaultIds: [vaults[0].id]}});
    assert.deepEqual((await matches()).matches, []);
    await set({lv_prefs: {enabledVaultIds: []}});
    await drawer(3);
    await click('.drawer-account-row.clickable');
    await until("!view.document.querySelector('.vault-scope-name')");
    assert.equal((await matches()).matches.length, 15);
    await set({fixture: {accounts: accounts.slice(0, 1), vaults: vaults.slice(0, 1), items: items.slice(0, 13)}});
    await open('open');
    await drawer(1);
    await click('.drawer-vault-row');
    await until("view.document.querySelector('.vault-scope-name')?.textContent === 'Hotel › Restaurant'");
    assert.equal((await matches()).matches.length, 13);
    await click('.vault-scope-clear');
    await until("!view.document.querySelector('.vault-scope-name')");
  } finally {
    await control.evaluate("return chrome.storage.local.remove(['fixture', 'lv_suggestion_scope', 'lv_prefs'])");
  }
});

test('Microsoft challenge matches the displayed address, toolbar keeps all site accounts and local logos', async () => {
  const accounts = [{id:'demo', name:'Demo', unlocked:true}];
  const vaults = [{id:'v', name:'Test', account_id:'demo'}];
  const items = ['Microsoftonline', 'admin.microsoft.com', 'Office'].map((title, i) => ({
    account_id:'demo', vault_id:'v', id:'ms'+i, title, kind:'login', username:'demo'+i+'@example.org',
    urls: i === 2 ? ['https://login.microsoftonline.com/common'] : [], has_totp: i !== 0,
  }));
  const fixture = {accounts, vaults, items};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_locked:false})`);
  const page = await session.open('21-microsoft-otp.html');
  const run = (code) => page.inExtension('LocalVault', code, 8000);
  try {
    await open('open');
    await until("view.document.querySelectorAll('.list-row .brand-logo img').length === 3");
    await until("Array.from(view.document.querySelectorAll('.list-row .brand-logo img')).every(img => img.complete && img.naturalWidth)");
    const badges = () => popup("Array.from(view.document.querySelectorAll('.list-row'), row => [row.querySelector('.row-sub').textContent, row.querySelector('.row-2fa')?.textContent || '']).sort()");
    const expected = items.map(item => [item.username, item.has_totp ? '2FA' : '']);
    assert.deepEqual(await badges(), expected);
    await popup("view.updateTotpBadge('ms0', true), view.renderPanesOnly()");
    assert.deepEqual(await badges(), items.map(item => [item.username, '2FA']));
    await popup("view.updateTotpBadge('ms0', false), view.renderPanesOnly()");
    assert.deepEqual(await badges(), expected);
    assert.equal(await popup("view.buildPopupAvatar({title:'Microsoft',urls:['https://microsoft.com.example.org']}).textContent"), 'MI');
    assert.ok(await popup("!!view.buildPopupAvatar({title:'Microsoft Online'},true).querySelector('img')"));
    await popup('view.close()');
    await run(`fieldMenu.open()`);
    const menu = async (needle) => {
      for (let i = 0; i < 80; i++) {
        const text = await run('return fieldMenu.text()');
        if (text.includes(needle)) return text;
        await wait(25);
      }
      assert.fail('Unexpected field menu: ' + await run('return fieldMenu.text()'));
    };
    assert.doesNotMatch(await menu('Aucun'), /demo[012]@/i);
    await run("document.getElementById('displayName').textContent = ' DEMO2@EXAMPLE.ORG '");
    assert.doesNotMatch(await menu('demo2@'), /demo[01]@/i);
    // The provider switches accounts while the native host is answering.
    await run("fieldMenu.choose(); document.getElementById('displayName').textContent = 'demo1@example.org'");
    assert.doesNotMatch(await menu('demo1@'), /demo[02]@/i);
    assert.equal(await page.evaluate("document.querySelector('#otp').value"), '');
    await run("document.getElementById('displayName').removeAttribute('id'); fieldMenu.open()");
    assert.doesNotMatch(await menu('demo1@'), /demo[02]@/i);
    await run("document.querySelector('main > div').remove(); document.querySelector('[name=loginfmt]').remove(); fieldMenu.open()");
    assert.match(await menu('demo2@'), /demo1@/);
    await run("document.querySelector('main').insertAdjacentHTML('afterbegin','<div id=displayName>demo2@example.org</div>'); fieldMenu.open()");
    for (let i = 0; i < 50 && (await run('return fieldMenu.text()')).includes('demo1@'); i++) await wait(25);
    assert.doesNotMatch(await menu('demo2@'), /demo1@/);
    await run("document.getElementById('displayName').dataset.email = 'demo1@example.org'");
    assert.doesNotMatch(await menu('Aucun'), /demo[012]@/i);
    await run("delete document.getElementById('displayName').dataset.email");
    assert.doesNotMatch(await menu('demo2@'), /demo[01]@/i);
    await run("fieldMenu.choose()");
    for (let i = 0; i < 50 && !await page.evaluate("document.querySelector('#otp').value"); i++) await wait(25);
    assert.equal(await page.evaluate("document.querySelector('#otp').value"), '123456');
    // Without a single saved code, a password must never become a code suggestion.
    fixture.items = [items[0]];
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}})`);
    await run("document.querySelector('#otp').value=''; document.getElementById('displayName').textContent='demo0@example.org'; fieldMenu.open()");
    assert.doesNotMatch(await menu('Aucun'), /demo[012]@/i);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('the browser favicon appears in suggestions and the detail without a remote icon service', async () => {
  const page = await session.open('22-admin-icon.html?step=signin');
  const url = page.url().split('?')[0];
  const items = ['Workspace admin', 'Second user'].map((title, i) => ({
    account_id:'demo', vault_id:'v', id:'site'+i, title, kind:'login', username:'demo'+i+'@example.org',
    urls:[url], has_totp:true, favorite:i === 0,
  }));
  const fixture = {accounts:[{id:'demo', name:'Demo', unlocked:true}],
    vaults:[{id:'v', name:'Test', account_id:'demo'}], items, preview:true};
  try {
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_locked:false})`);
    for (let i = 0; i < 80; i++) {
      if (await control.evaluate("return chrome.tabs.query({active:true,currentWindow:true}).then(([tab]) => !!tab.favIconUrl)")) break;
      await wait(25);
    }
    await open('open');
    await until("view.document.querySelectorAll('.list-row .site-icon img').length === 2");
    await until("view.document.querySelector('.detail-avatar.site-icon img')?.naturalWidth > 0");
    assert.equal(await popup("view.document.querySelectorAll('.list-row .row-2fa').length"), 2);
    assert.equal(await popup("view.document.querySelectorAll('.list-row .row-fav-badge').length"), 1);
    assert.equal(await popup("view.document.querySelectorAll('.site-icon img[src^=blob]').length"), 3);
    assert.equal(await popup("view.lookupFavicon('https://never-visited.example.invalid/')"), null);
    assert.deepEqual(await popup("Array.from(view.faviconPages({urls:['https://example.org/']}))"), ['https://example.org/']);
    const nextTitle = await popup("view.document.querySelectorAll('.list-row .row-title')[1].textContent");
    await popup("view.document.querySelectorAll('.list-row')[1].click()");
    await until("view.document.querySelector('.detail-title')?.textContent === " + JSON.stringify(nextTitle) +
      " && view.document.querySelector('.detail-avatar.site-icon img')?.naturalWidth > 0");
  } finally {
    await popup('view.close()');
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('adding a business identifier on any create form keeps leading zeros in the main group', async () => {
  const fixture = {accounts:[{id:'one',name:'Demo',unlocked:true}],vaults:[{id:'v',name:'Personal',account_id:'one'}],
    items:[], identityEditor:true};
  try {
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}})`);
    await open('open');
    await until("view.document.querySelector('#right-pane')");
    await popup("view.chrome.i18n.getUILanguage = () => 'fr-FR', true");
    for (const kind of ['identity', 'card', 'login']) {
      const field = await popup(`(() => {
        view.enterCreateMode('${kind}');
        view.document.querySelector('.add-field').click();
        const row = view.document.querySelector('.extra-field');
        const type = row.querySelector('select');
        type.value = 'D-U-N-S';
        type.dispatchEvent(new view.Event('change'));
        const value = row.querySelector('input:last-child');
        value.value = '001234567';
        return view.addedFields([{kind:type, name:row.querySelector('input'), value}])[0];
      })()`);
      assert.deepEqual(field,{name:'D-U-N-S',kind:'text',value:'001234567',section:''});
    }
  } finally {
    await popup('view.close()');
    await control.evaluate('return chrome.storage.session.clear()');
  }
});

test('identity editor masks the optional usual password and keeps it out of browser drafts', async () => {
  const fixture = {accounts:[{id:'one',name:'Demo',unlocked:true}],vaults:[{id:'v',name:'Personal',account_id:'one'}],
    items:[], identityEditor:true};
  try {
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}})`);
    for (const mode of ['create','edit','existing','empty']) {
      await open('open');
      await until("view.document.querySelector('#right-pane')");
      await popup("view.chrome.i18n.getUILanguage = () => 'fr-FR', true");
      if (mode === 'create' || mode === 'empty') {
        await popup("view.enterCreateMode('identity')");
      } else {
        const fields = mode === 'existing' ? [{kind:'password',name:'Mot de passe habituel',value:'before'}] : [];
        await popup(`(() => {
          const pane = view.document.querySelector('#right-pane');
          pane.replaceChildren();
          view.renderEditItemPane(pane,{kind:'identity',id:'example',title:'Demo',custom_fields:${JSON.stringify(fields)}});
        })()`);
      }
      const state = await popup(`(() => {
        const form = view.document.querySelector('.form-stack');
        const passwords = form.querySelectorAll('input[type=password]');
        const password = passwords[0];
        const title = form.querySelector('input');
        title.value = 'Demo';
        title.dispatchEvent(new view.Event('input'));
        const filled = !!password?.value;
        if (password && '${mode}' !== 'empty') {
          password.value = ' synthetic value ';
          password.dispatchEvent(new view.Event('input'));
        }
        return [passwords.length,filled,form.innerText.includes('Mot de passe habituel'),
          form.scrollWidth <= form.clientWidth];
      })()`);
      assert.deepEqual(state,[1,mode === 'existing',true,true]);
      if (mode === 'create') {
        await wait(200);
        const keys = await control.evaluate("return chrome.storage.session.get('lvCreateDraft').then(store=>Object.keys(store.lvCreateDraft.fields))");
        assert.deepEqual(keys,['title']);
      }
      await popup("view.document.querySelector('.form-stack button[type=submit]').click()");
      let saved;
      for (let i=0;i<70 && !saved;i++) {
        await wait(25);
        saved = await control.evaluate("return chrome.storage.session.get('identitySave').then(s=>s.identitySave)");
      }
      assert.deepEqual(saved,{count:mode === 'empty' ? 0 : 1, exact:mode !== 'empty',
        kind:mode === 'create' || mode === 'empty' ? 'identity' : 'edit', loginPassword:false});
    }
  } finally {
    await popup('view.close()');
    await control.evaluate("return chrome.storage.local.remove('fixture')");
    await control.evaluate('return chrome.storage.session.clear()');
  }
});

test('editing keeps the site header and appends fields without replacing the login', async () => {
  const page = await session.open('22-admin-icon.html');
  const item = {id:'sample', account_id:'demo', vault_id:'v', account_name:'Demo', kind:'login',
    title:'Workspace', urls:[page.url()], username:'00301', password:'fixture',
    custom_fields:[
      {name:'Key',kind:'security',value:'line1\nline2',section:'Protected'},
      {name:'Backup',kind:'recovery_codes',value:'[]',section:'Codes'},
    ]};
  const fixture = {accounts:[{id:'demo', name:'Demo', unlocked:true}],
    vaults:[{id:'v', name:'Test', account_id:'demo'}], items:[item], preview:true, editFields:true};
  const click = selector => popup(`view.document.querySelector('${selector}').click()`);
  const header = () => popup(`Array.from(view.document.querySelectorAll('.detail-crumb,.detail-title,.detail-sub'), node=>node.textContent)`);
  try {
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_locked:false})`);
    await open('open');
    await until("view.document.querySelector('.detail-avatar.site-icon img')?.naturalWidth > 0");
    const original = await header();
    assert.deepEqual(original.slice(1), [item.title,page.url()]);
    assert.match(original[0], /Test/);
    await popup("view.chrome.i18n.getUILanguage = () => 'fr-FR', true");
    await click('.detail-vault-actions button');
    await until("view.document.querySelector('.detail-avatar.site-icon img')?.naturalWidth > 0");
    assert.deepEqual(await header(), original);
    await click('.add-field');
    await click('.detail-vault-bar button');
    await click('.detail-vault-actions button');
    assert.equal(await popup("view.document.querySelectorAll('.extra-field').length"), 0);
    await click('.add-field');
    assert.equal(await popup("view.document.activeElement.type"), 'email');
    assert.equal(await popup("view.document.querySelector('.form-stack').checkValidity()"), false);
    await popup("view.document.activeElement.value = 'second@example.org'");
    assert.deepEqual(await popup(`Array.from(view.document.querySelectorAll('.form-stack > div')).slice(1,5)
      .map(row => row.querySelector('input:last-child')?.type || row.querySelector('input').type)`),
      ['email','text','password','url']);
    await click('.add-field');
    await popup(`(() => {
      const row = view.document.querySelectorAll('.extra-field')[1];
      const type = row.querySelector('select');
      type.value = 'text';
      type.dispatchEvent(new view.Event('change'));
      row.querySelector('input').value = 'Reference';
      row.querySelector('input:last-child').value = '0007';
    })()`);
    await click('.add-field');
    await popup("view.document.activeElement.closest('.extra-field').querySelector('button').click()");
    assert.equal(await popup("view.document.querySelectorAll('.extra-field').length"), 2);
    await click('.add-field');
    await popup(`(() => {
      const row = view.document.activeElement.closest('.extra-field');
      const type = row.querySelector('select');
      type.value = 'security';
      type.dispatchEvent(new view.Event('change'));
      row.querySelector('input').value = 'Key';
      row.querySelector('input[type=password]').value = 'synthetic';
    })()`);
    assert.equal(await popup("view.document.querySelector('.form-stack').checkValidity()"), true);
    assert.equal(await popup("view.document.querySelector('#right-pane').scrollWidth <= view.document.querySelector('#right-pane').clientWidth"), true);
    await click('.form-stack button[type=submit]');
    await until("view.document.querySelector('#right-pane').textContent.includes('second@example.org')");
    const saved = await control.evaluate("return chrome.storage.local.get('fixture').then(({fixture}) => fixture.items[0])");
    assert.deepEqual(await popup(`Array.from(view.document.querySelectorAll('#right-pane .field-row')).slice(0,4)
      .map(row => row.querySelector('.field-value,.field-link')?.textContent)`),
      ['second@example.org',item.username,'••••••••••••',page.url()]);
    assert.equal(await popup("view.document.querySelectorAll('.passkey-row').length"), 0);
    assert.equal(saved.username, item.username);
    assert.equal(saved.password, item.password);
    assert.deepEqual(saved.custom_fields, [
      item.custom_fields[0],
      {name:'E-mail',kind:'email',value:'second@example.org',section:''},
      {name:'Reference',kind:'text',value:'0007',section:''},
      {name:'Key',kind:'security',value:'synthetic',section:''},
      item.custom_fields[1],
    ]);
    assert.doesNotMatch(await popup("view.document.querySelector('#right-pane').textContent"), /synthetic|line1/);
  } finally {
    await popup('view.close()');
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('a saved email stays first without a username and a passkey follows the site', async () => {
  const page = await session.open('22-admin-icon.html');
  const item = {id:'sample', account_id:'demo', vault_id:'v', account_name:'Demo', kind:'login',
    title:'Workspace', urls:[page.url()], username:'', password:'fixture',
    passkeys:[{rp_id:'example.org',user_name:'sample'}],
    custom_fields:[
      {name:'Reference',kind:'text',value:'0001',section:''},
      {name:'E-mail',kind:'text',value:'member@example.org',section:''},
    ]};
  const fixture = {accounts:[{id:'demo', name:'Demo', unlocked:true}],
    vaults:[{id:'v', name:'Test', account_id:'demo'}], items:[item], preview:true};
  try {
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_locked:false})`);
    await open('open');
    await until("view.document.querySelector('.passkey-row')");
    assert.deepEqual(await popup(`Array.from(view.document.querySelectorAll('#right-pane .field-row'),
      row => row.classList.contains('passkey-row') ? 'passkey' : row.querySelector('.field-value,.field-link')?.textContent)`),
      ['member@example.org','••••••••••••',page.url(),'passkey','0001']);
    await popup("view.document.querySelector('.detail-vault-actions button').click()");
    assert.deepEqual(await popup(`Array.from(view.document.querySelectorAll('.form-stack > .form-field input'),
      input => input.type === 'password' ? 'masked' : input.value).slice(0,5)`),
      [item.title,'member@example.org','','masked',page.url()]);
  } finally {
    await popup('view.close()');
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('autofill-only previews discard hidden fields from older hosts', async () => {
  const page = await session.open('22-admin-icon.html');
  const item = {id:'sample', account_id:'demo', vault_id:'v', kind:'login', autofill_only:true,
    title:'Workspace', urls:[page.url()], username:'00301', custom_fields:[
      {name:'Answer', kind:'security', value:'private-answer'},
      {name:'Reference', kind:'text', value:'public-reference'},
    ]};
  const fixture = {accounts:[{id:'demo', name:'Demo', unlocked:true}],
    vaults:[{id:'v', name:'Test', account_id:'demo'}], items:[item], preview:true};
  try {
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_locked:false})`);
    await open('open');
    await until("view.document.querySelector('#right-pane')?.textContent.includes('public-reference')");
    assert.doesNotMatch(await popup("view.document.querySelector('#right-pane').textContent"), /Answer|private-answer/);
    assert.equal(await popup("view.document.querySelector('.detail-vault-actions')"), null);
    assert.deepEqual(await popup("view.send({cmd:'reveal',itemId:'sample'}).then(reply=>reply.custom_fields.map(field=>field.name))"), ['Reference']);
  } finally {
    await popup('view.close()');
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('direct site favicon is fetched once without cookies and reused locally, even away from the site', async () => {
  const page = await session.open('22-admin-icon.html?remote');
  const url = 'https://portal.example.org/admin/login';
  const iconTab = {url:url+'?ticket=private', favIconUrl:'https://portal.example.org/assets/logo.svg?v=42#hash'};
  const items = ['Workspace admin', 'Second user', 'Other site'].map((title, i) => ({
    account_id:'demo', vault_id:'v', id:'site'+i, title, kind:'login', username:'demo'+i+'@example.org',
    urls:[i === 2 ? 'https://other.example.org/login?ticket=private' : url], has_totp:true,
  }));
  const fixture = {accounts:[{id:'demo', name:'Demo', unlocked:true}],
    vaults:[{id:'v', name:'Test', account_id:'demo'}], items, preview:true};
  const policy = {credentials:'omit', referrerPolicy:'no-referrer', redirect:'error', cache:'no-store'};
  try {
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, iconTab:${JSON.stringify(iconTab)}})`);
    await open('open');
    await until("view.document.querySelectorAll('.list-row .site-icon img').length === 2");
    assert.deepEqual(await popup('view.iconCalls'), [{url:'https://portal.example.org/assets/logo.svg', ...policy}]);
    const stored = await control.evaluate(`const cache = await caches.open('localvault-site-icons-v1');
      return Promise.all((await cache.keys()).map(async k => [k.url, (await cache.match(k)).headers.get('Content-Type')]));`);
    assert.equal(stored.length, 1);
    assert.match(stored[0][0], /^https:\/\/localvault\.invalid\/icons\/[a-f0-9]{64}$/);
    assert.equal(stored[0][1], 'image/png');
    await control.evaluate("return chrome.storage.local.remove('iconTab')");
    await open('open');
    await until("view.document.querySelectorAll('.list-row .site-icon img').length === 2");
    assert.deepEqual(await popup('view.iconCalls'), []);
    await popup("Array.from(view.document.querySelectorAll('.list-row')).find(row => row.textContent.includes('Other site')).click()");
    await until("view.document.querySelector('.detail-title')?.textContent === 'Other site'");
    await popup("view.document.querySelector('.menu-wrap button').click()");
    await popup("Array.from(view.document.querySelectorAll('.menu-item')).find(b => b.textContent.includes('Récupérer l’icône')).click()");
    await until("view.document.querySelectorAll('.list-row .site-icon img').length === 3 && view.document.querySelector('.detail-avatar.site-icon img')?.naturalWidth === 64");
    assert.deepEqual(await popup('view.iconCalls'), [{url:'https://other.example.org/favicon.ico', ...policy}]);
    // A manual download must not report success when the local write fails.
    await popup("view.Cache.prototype.put = async () => { throw new Error('Storage unavailable'); }");
    assert.equal(await popup("view.fallbackIcon(new URL('https://full.example.org/'), true)"), null);
    // Exercise same-origin fallback with an empty icon cache.
    for (const [favIconUrl, expected] of [
      ['https://tracker.example.net/foreign.ico', ['/favicon.ico']],
      ['https://portal.example.org/bad.png', ['/bad.png', '/favicon.ico']],
      [url + '?ticket=private', ['/favicon.ico']],
    ]) {
      await control.evaluate("return caches.delete('localvault-site-icons-v1')");
      await control.evaluate(`return chrome.storage.local.set({iconTab:${JSON.stringify({url, favIconUrl})}})`);
      await open('open');
      await until("view.document.querySelectorAll('.list-row .site-icon img').length === 2");
      assert.deepEqual(await popup('view.iconCalls'), expected.map(path => ({url:'https://portal.example.org' + path, ...policy})));
    }
    for (const blocked of ['http://example.org/', 'https://127.0.0.1/', 'https://printer.local/', 'https://[::1]/', 'https://user:pass@example.org/']) {
      assert.equal(await popup(`view.iconPage(new Set([${JSON.stringify(blocked)}]))`), null);
    }
  } finally {
    await popup('view.close()');
    await page.close();
    await control.evaluate("return chrome.storage.local.remove(['fixture', 'iconTab'])");
    await control.evaluate("return caches.delete('localvault-site-icons-v1')");
  }
});

test('Google password step restricts both the field and the quick sign-in banner to the selected address', async () => {
  const items = Array.from({length:15}, (_, i) => ({
    account_id:'demo', vault_id:'v', id:'user'+i, title:'Login', kind:'login', username:'demo'+i+'@example.org',
    urls:['https://accounts.google.com'], has_password:true, favorite:i === 0,
  }));
  const fixture = {accounts:[{id:'demo', name:'Demo', unlocked:true}],
    vaults:[{id:'v', name:'Test', account_id:'demo'}], items};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('23-google-password.html');
  const run = code => page.inExtension('LocalVault', code, 8000);
  const texts = () => run('return [fieldMenu.text(), fieldMenu.banner()]');
  async function check(expected) {
    for (let i = 0; i < 80; i++) {
      const both = await texts();
      if (expected ? both.every(text => text.includes(expected)) : both[0].includes('Aucun') && !both[1]) {
        for (const text of both) assert.deepEqual(text.match(/demo\d+@example.org/g) || [], expected ? [expected] : []);
        return;
      }
      await wait(35);
    }
    assert.fail('Unexpected account suggestions: ' + JSON.stringify(await texts()));
  }
  try {
    await run('fieldMenu.password()');
    await check('demo2@example.org');
    await run(`const link = document.querySelector('[role=link]');
      link.textContent = 'Changer de compte';
      link.setAttribute('aria-label', 'Selected account: DEMO8@EXAMPLE.ORG. Switch account');`);
    await check('demo8@example.org');
    await run(`document.querySelector('[role=link]').setAttribute('aria-label', 'Selected account: missing@example.org');`);
    await check(null);
    await run(`document.querySelector('[role=link]').setAttribute('aria-label', 'Selected account: demo1@example.org');`);
    await check('demo1@example.org');
    // Expanding the banner intentionally closes the field menu.
    await run('fieldMenu.expand()');
    await run('fieldMenu.search("demo8")');
    await wait(200);
    assert.doesNotMatch(await run('return fieldMenu.banner()'), /demo8@example.org/);
    await run('fieldMenu.expand()');
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('Google logins use one bundled icon across domains, generic titles and cached suggestions', async () => {
  const page = await session.open('22-admin-icon.html?remote');
  const iconTab = {url:'https://accounts.google.com/signin', favIconUrl:'https://accounts.google.com/different.ico'};
  const items = [
    ['accounts.google.com', 'https://accounts.google.com/signin'],
    ['Connexion', 'https://GOOGLE.COM./'],
    ['google.com', 'google.com'],
    ['Google', 'https://mail.google.fr/'],
    ['Gmail', 'https://gmail.com'],
    ['Connexion', null],
    ['Google Workspace', 'https://admin.google.co.uk/'],
  ].map(([title, url], i) => ({
    account_id:'demo', vault_id:'v', id:'g'+i, title, kind:'login', username:'demo'+i+'@example.org',
    urls:url ? [url] : [], has_totp:i !== 6, favorite:i === 0,
  }));
  const fixture = {accounts:[{id:'demo', name:'Demo', unlocked:true}],
    vaults:[{id:'v', name:'Test', account_id:'demo'}], items, preview:true};
  const rows = ".list-row .brand-logo img[src='icons/google.svg']";
  try {
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, iconTab:${JSON.stringify(iconTab)}})`);
    await open('open');
    await until(`view.document.querySelectorAll("${rows}").length === ${items.length}`);
    await until(`Array.from(view.document.querySelectorAll("${rows}")).every(img => img.complete && img.naturalWidth)`);
    assert.equal(await popup("view.document.querySelectorAll('.list-row .row-2fa').length"), 6);
    await popup("Array.from(view.document.querySelectorAll('.list-row')).find(row => row.textContent.includes('demo5@')).click()");
    await until(`view.document.querySelector(".detail-avatar.brand-logo img[src='icons/google.svg']")?.naturalWidth > 0`);
    assert.deepEqual(await popup('view.iconCalls'), []);
    // The avatar can finish rendering before the session storage write completes.
    const readCached = "chrome.storage.session.get('lv_popup_snapshot').then(snapshot => snapshot.lv_popup_snapshot?.siteMatchesByDomain?.['accounts.google.com'])";
    await until(readCached);
    const cached = await control.evaluate("return " + readCached);
    assert.equal(cached.length, items.length);
    assert.ok(cached.every(item => item.brandIcon === 'icons/google.svg' && !item.urls));
    for (const url of ['https://notgoogle.com', 'https://accounts.google.com.example.org', 'https://example.org/?next=google.com', 'https://user@google.com']) {
      const row = {title:'Google', username:'demo@gmail.com', urls:[url]};
      assert.equal(await popup(`view.buildPopupAvatar(${JSON.stringify(row)}).querySelector('img') === null`), true);
    }
    assert.equal(await popup("view.buildPopupAvatar({title:'Google',kind:'note'}).classList.contains('brand-logo')"), false);
    assert.equal(await page.inExtension('LocalVault', "return LocalVaultBrandIcon.forHost('accounts.google.com')", 8000), 'icons/google.svg');
  } finally {
    await popup('view.close()');
    await page.close();
    await control.evaluate("return chrome.storage.local.remove(['fixture', 'iconTab'])");
  }
});

test('foreground searches pass badges without crossing writes or sharing stale results', async () => {
  const source = readFileSync(new URL('../chrome-extension/background.js', import.meta.url), 'utf8');
  const start = source.indexOf('function queueNative(');
  const end = source.indexOf('\n}', start) + 2;
  assert.ok(start > 0 && end > start);
  const nativeQueue = [];
  const worker = {nativeQueue, nativeInFlight:null, scopeGeneration:0, lockGeneration:0, nextNativeReqId:1,
    structuredClone, setTimeout(){}, NATIVE_QUEUE_WAIT_MS:30000, pumpNativeQueue(){}};
  runInNewContext(source.slice(start, end), worker);
  const request = (url, background = false, account = 'one') =>
    worker.queueNative({cmd:'matches', url, scope_account_id:account, vault_ids:['v']}, background);
  const initial = request('active', true);
  worker.nativeInFlight = nativeQueue.shift();
  worker.queueNative({cmd:'status'});
  const joined = request('active');
  assert.deepEqual(nativeQueue.map(entry => entry.command.cmd), ['status']);
  nativeQueue.shift().resolve({ok:true});
  worker.nativeInFlight.resolve({matches:[{id:'one'}]});
  worker.nativeInFlight = null;
  (await initial).matches[0].id = 'changed';
  assert.equal((await joined).matches[0].id, 'one');
  request('active');
  worker.queueNative({cmd:'save'});
  request('badge', true);
  request('active', true);
  request('active');
  request('other');
  request('active', false, 'two');
  worker.scopeGeneration++;
  request('active');
  worker.lockGeneration++;
  request('active');
  assert.deepEqual(nativeQueue.map(({command}) => command.url || command.cmd),
    ['active', 'save', 'active', 'other', 'active', 'active', 'active', 'badge']);
  for (const entry of nativeQueue) entry.resolve({ok:false});
});

test('a late match response cannot turn a timed out popup into an empty vault', async () => {
  const source = readFileSync(new URL('../chrome-extension/popup.js', import.meta.url), 'utf8');
  const start = source.indexOf('function sendOnce(');
  const end = source.indexOf('function deriveProfilesFromAllItems', start);
  assert.ok(start > 0 && end > start);
  let expire, reply;
  const worker = {
    ext:{runtime:{id:'local', sendMessage(_message, callback) {reply = callback;}}},
    setTimeout(callback) { expire = callback; }, clearTimeout() {},
  };
  runInNewContext(source.slice(start, end), worker);
  const pending = worker.send({cmd:'matches'});
  expire();
  reply({ok:true,matches:[]});
  const response = await pending;
  assert.equal(response.offline, true);
  assert.equal(response.connection_error, 'unreachable');
  assert.equal(response.matches, undefined);
});

test('one interrupted domain lookup recovers for the focused login', async () => {
  const fixture = {firstMatchLost:true, accounts:[], vaults:[], items:[
    {account_id:'demo', vault_id:'v', id:'login', title:'Example', kind:'login',
      username:'member@example.org', has_password:true},
  ]};
  await control.evaluate("return chrome.storage.local.set({fixture:" + JSON.stringify(fixture)
    + ", mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})");
  const page = await session.open('22-admin-icon.html');
  const run = code => page.inExtension('LocalVault', code, 8000);
  try {
    await run('fieldMenu.startLogin()');
    let recovered = false;
    for (let attempt = 0; attempt < 60 && !recovered; attempt++) {
      await wait(25);
      recovered = await run("return fieldMenu.text().includes('member@example.org')");
    }
    assert.ok(recovered);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('a timed out login search uses the localized message in the field menu', async () => {
  await control.evaluate("return chrome.storage.local.set({fixture:{matchTimeout:true,items:[],accounts:[],vaults:[]}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})");
  const page = await session.open('22-admin-icon.html');
  const run = code => page.inExtension('LocalVault', code, 8000);
  try {
    await run('fieldMenu.startLogin()');
    let localized = false;
    for (let attempt = 0; attempt < 60 && !localized; attempt++) {
      await wait(25);
      localized = await run('return fieldMenu.hasTimeoutMessage()');
    }
    assert.ok(localized);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('an extension update preserves enrollment, explicit locks and the inactivity deadline', async () => {
  const source = readFileSync(new URL('../chrome-extension/background.js', import.meta.url), 'utf8');
  const storage = {lv_browser_enrolled:true, lv_browser_locked:false, lv_browser_last_activity:Date.now() - 10000};
  let onInstall, icon;
  const worker = {
    chrome:{runtime:{onInstalled:{addListener(listener) { onInstall = listener; }}},
      storage:{local:{get:async () => ({...storage}), set:async changes => Object.assign(storage, changes)}}},
    setupContextMenus(){}, ensureLockSyncAlarm(){}, syncBrowserDefaultManager:async () => {},
    getPrefs:async () => ({desktopIntegration:true, browserAutoLockMinutes:1}),
    setActionLockIcon(state) { icon = state; }, sendNative:async () => ({ok:true, unlocked:true}),
    lockGeneration:0,
  };
  const block = (from, to) => source.slice(source.indexOf(from), source.indexOf(to, source.indexOf(from)));
  runInNewContext([
    block('const BROWSER_LOCK_KEY', '\nconst '),
    block('const BROWSER_ENROLLED_KEY', '\nconst '),
    block('const BROWSER_ACTIVITY_KEY', '\nconst '),
    block('async function browserAuthState()', 'async function markBrowserEnrolled()'),
    block('async function setBrowserLocked(', '\n}') + '\n}',
    block('async function evaluateBrowserAutoLock()', 'function ensureLockSyncAlarm()'),
    block('async function syncLockIconWithDesktop()', '\n}') + '\n}',
    block('chrome.runtime.onInstalled.addListener', 'chrome.runtime.onStartup.addListener'),
  ].join('\n'), worker);
  for (const [manual, age, expected] of [[false,10000,false], [true,10000,true], [false,70000,true]]) {
    const last = Date.now() - age;
    Object.assign(storage, {lv_browser_locked:manual, lv_browser_last_activity:last});
    icon = null;
    onInstall({reason:'update'});
    await wait(0);
    assert.equal(icon, expected ? 'browser_locked' : 'unlocked');
    assert.deepEqual(storage, {lv_browser_enrolled:true, lv_browser_locked:expected, lv_browser_last_activity:last});
  }
});

for (const lock of ['browser', 'desktop']) {
  test('login focus explains a ' + lock + ' lock and a refused toolbar open without retrying', async () => {
    const fixture = {matchDelay:240, desktopLocked:lock === 'desktop',
      items:[], accounts:[], vaults:[]};
    await control.evaluate("return chrome.storage.session.remove('toolbarAttempts')");
    await control.evaluate('return chrome.storage.local.set(' + JSON.stringify({
      fixture, mode:'open', lv_browser_enrolled:true, lv_browser_locked:lock === 'browser',
    }) + ')');
    const page = await session.open('22-admin-icon.html?toolbar-denied');
    const run = code => page.inExtension('LocalVault', code, 8000);
    const attempts = () => control.evaluate("return chrome.storage.session.get('toolbarAttempts')");
    try {
      await page.focus('[name=email]');
      for (let poll = 0; poll < 60 && !await run('return fieldMenu.lockState().action'); poll++) await wait(50);
      await wait(250);
      assert.deepEqual(await run('return fieldMenu.lockState()'),
        {browser:lock === 'browser', desktop:lock === 'desktop', action:true, manual:false});
      assert.deepEqual(await attempts(), {});
      assert.equal(await run('return fieldMenu.enterConsumed()'), false);
      await run('fieldMenu.startEmail()');
      for (let poll = 0; poll < 60 && !await run('return fieldMenu.lockState().manual'); poll++) await wait(50);
      for (let poll = 0; poll < 60 && !(await attempts()).toolbarAttempts; poll++) await wait(50);
      await wait(250);
      assert.deepEqual(await attempts(), {toolbarAttempts:1});
      assert.equal(await run('return fieldMenu.lockState().manual'), true);
      assert.equal(await page.evaluate("return document.querySelector('[name=email]').value"), '');
    } finally {
      await page.close();
      await control.evaluate("return chrome.storage.local.remove('fixture')");
      await control.evaluate("return chrome.storage.session.remove('toolbarAttempts')");
    }
  });
}

test('a mixed login form shows accounts before a slow profile lookup finishes', async (t) => {
  const fixture = {slowProfiles:true, accounts:[], vaults:[],
    profiles:[{id:'profile',kind:'identity',title:'Visitor',subtitle:'visitor@example.org'}], items:[
    {id:'sample', kind:'login', title:'Example', username:'member@example.org', has_password:true},
  ]};
  await control.evaluate("return chrome.storage.local.set({fixture:" + JSON.stringify(fixture)
    + ", mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})");
  const page = await session.open('22-admin-icon.html?quick-fr');
  const run = code => page.inExtension('LocalVault', code, 8000);
  try {
    await page.evaluate(`document.querySelector('form').insertAdjacentHTML('beforeend',
      '<input name="given-name" autocomplete="given-name">')`);
    const start = Date.now();
    await run('fieldMenu.startEmail()');
    for (let i = 0; i < 50; i++) {
      if (await run('return fieldMenu.text().includes("member@example.org")')) break;
      await wait(25);
    }
    assert.ok(await run('return fieldMenu.text().includes("member@example.org")'));
    t.diagnostic('Account visible in ' + (Date.now() - start) + ' ms');
    const phase = () => control.evaluate("return chrome.storage.session.get('profileRead').then(entry => entry.profileRead)");
    for (let i = 0; i < 20 && !await phase(); i++) await wait(25);
    assert.equal(await phase(), 'pending');
    await wait(1000);
    assert.equal(await phase(), 'done');
    assert.ok(await run('return fieldMenu.text().includes("member@example.org")'));
    await page.evaluate("document.querySelector('[name=email]').value = 'visitor@example.org'");
    await page.focus('[name=email]');
    await wait(1200);
    assert.ok(await run('return fieldMenu.text().includes("Visitor")'));
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
    await control.evaluate("return chrome.storage.session.remove('profileRead')");
  }
});

test('a French two-factor grid replaces the QR prompt and requires a confirmed destination', async () => {
  const fixture = {recovery:true, accounts:[], vaults:[
    {id:'v',account_id:'one',name:'Personal',role:'owner'},
    {id:'v',account_id:'two',name:'Shared',role:'editor'},
    {id:'read',account_id:'one',name:'Shared',role:'readonly'},
  ], items:['old','new','other'].map(id => ({
    id, account_id:'one', vault_id:id === 'other' ? 'read' : 'v', title:'Example', kind:'login',
    username:id + '@example.org', has_password:true, has_totp:true,
  }))};
  await control.evaluate("return chrome.storage.session.remove(['writes','recoverySave'])");
  await control.evaluate("return chrome.storage.local.set({fixture:" + JSON.stringify(fixture)
    + ", mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})");
  const page = await session.open('22-admin-icon.html?quick-fr');
  const run = code => page.inExtension('LocalVault', code, 8000);
  try {
    await run('fieldMenu.linkSetup()');
    for (let i = 0; i < 50 && !await run('return fieldMenu.linked()'); i++) await wait(25);
    assert.ok(await run('return fieldMenu.linked()'));
    await page.evaluate(`history.pushState(null, '', '/settings/authentication/recovery-codes');
      document.body.innerHTML = '<main><h1>Vérifiez votre compte</h1><p>Codes à usage unique</p><div id="grid"></div></main>';
      for (let i = 0; i < 8; i++) {
        const cell = document.createElement('div');
        cell.textContent = String(100000000 + i * 10472951);
        document.getElementById('grid').append(cell);
      }`);
    await wait(500);
    assert.equal(await run('return fieldMenu.recovery()'), null);
    await page.evaluate(`document.querySelector('h1').textContent =
      'Passez en revue et enregistrez vos codes d’authentification à 2 facteurs';
      document.body.append(document.createElement('aside'));
      window.churn = setInterval(() => document.querySelector('aside').textContent = 'Updated', 50);`);
    await wait(950);
    const card = await run('return fieldMenu.recovery()');
    assert.equal(card?.id, 'new');
    assert.equal(card.disabled, false);
    assert.equal(card.masked, true);
    assert.equal(card.offered, false);
    assert.ok(!card.choices.some(([, vault]) => vault === 'read'));
    assert.deepEqual(card.choices.slice(-2), [['one','v'],['two','v']]);
    await page.evaluate('clearInterval(window.churn)');
    await wait(1350);
    assert.equal((await run('return fieldMenu.recovery()'))?.id, 'new', 'QR expiry must not close recovery');
    assert.deepEqual(await control.evaluate("return chrome.storage.session.get('writes')"), {});
    await run('fieldMenu.saveRecovery(); fieldMenu.saveRecovery()');
    await wait(400);
    assert.deepEqual(await control.evaluate("return chrome.storage.session.get(['writes','recoverySave'])"),
      {writes:1,recoverySave:{id:'new',count:8,onlyCodes:true,account:'one',vault:'v'}});
    await run('fieldMenu.expireSetup()');
    await page.evaluate("document.getElementById('grid').firstChild.textContent = String(500000000 + 23)");
    await wait(650);
    const ambiguous = await run('return fieldMenu.recovery()');
    assert.equal(ambiguous?.id, '');
    assert.equal(ambiguous.disabled, true);
    await control.evaluate("return chrome.storage.local.get('fixture').then(({fixture}) => chrome.storage.local.set({fixture:{...fixture, recovery:false}}))");
    assert.equal(await run('return fieldMenu.legacyTargets()'), 0);
    await control.evaluate("return chrome.storage.local.set({lv_browser_locked:true})");
    await wait(150);
    assert.equal(await run('return fieldMenu.recovery()'), null);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
    await control.evaluate("return chrome.storage.session.remove(['writes','recoverySave'])");
  }
});

test('a slow login lookup serves the badge, field and banner together', async (t) => {
  const fixture = {matchDelay: 550, accounts:[], vaults:[], items:[
    {account_id:'demo', vault_id:'v', id:'login', title:'Example', kind:'login',
      username:'member@example.org', has_password:true, has_totp:true},
  ]};
  await control.evaluate("return chrome.storage.session.remove('reads')");
  await control.evaluate("return chrome.storage.local.set({fixture:" + JSON.stringify(fixture)
    + ", mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})");
  const page = await session.open('22-admin-icon.html');
  const run = code => page.inExtension('LocalVault', code, 8000);
  try {
    const start = Date.now();
    await run('fieldMenu.startLogin(); fieldMenu.startLogin()');
    let menuAt, accountAt, bannerAt;
    while (Date.now() - start < 6000) {
      const [menu, banner] = await run('return [fieldMenu.text(), fieldMenu.banner()]');
      if (menu) menuAt ??= Date.now() - start;
      if (menu.includes('member@example.org')) accountAt ??= Date.now() - start;
      if (banner.includes('member@example.org')) bannerAt ??= Date.now() - start;
      if (accountAt && bannerAt) break;
      await wait(20);
    }
    await wait(360);
    const reads = await control.evaluate("return chrome.storage.session.get('reads').then(entry => entry.reads)");
    t.diagnostic(JSON.stringify({menuAt, accountAt, bannerAt, reads}));
    assert.ok(accountAt && bannerAt);
    assert.ok(menuAt < accountAt);
    assert.equal(reads, 1);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('a lock during frame lookup discards both the frame and parent matches', async () => {
  const fixture = {lockOnFrame:true, accounts:[], vaults:[], items:[
    {id:'private', kind:'login', username:'member@example.org', has_password:true},
  ]};
  await control.evaluate("return chrome.storage.local.set({fixture:" + JSON.stringify(fixture)
    + ", mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})");
  const page = await session.open('22-admin-icon.html');
  try {
    const reply = await page.inExtension('LocalVault',
      "return chrome.runtime.sendMessage({cmd:'matches',url:'https://frame.example.org/'})", 8000);
    assert.equal(reply.ok, false);
    assert.deepEqual(reply.matches, []);
    assert.equal(await control.evaluate("return chrome.storage.local.get('lv_browser_locked').then(entry => entry.lv_browser_locked)"), true);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('a dismissed field and a disabled banner stay hidden when a slow search finishes', async () => {
  const fixture = {matchDelay: 900, accounts:[], vaults:[], items:[
    {id:'private', kind:'login', username:'member@example.org', has_password:true},
  ]};
  const prefs = await control.evaluate("return chrome.storage.local.get('lv_prefs')");
  await control.evaluate("return chrome.storage.local.set({fixture:" + JSON.stringify(fixture)
    + ", mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})");
  const page = await session.open('22-admin-icon.html');
  const run = code => page.inExtension('LocalVault', code, 8000);
  try {
    await run('fieldMenu.startLogin()');
    for (let i=0; i<60 && !(await run('return fieldMenu.text()')); i++) await wait(25);
    assert.ok(await run('return fieldMenu.text()'));
    await run("document.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape', bubbles:true}))");
    await control.evaluate('return chrome.storage.local.set({lv_prefs:{desktopIntegration:true,showQuickSignInBanner:false}})');
    await wait(1200);
    assert.deepEqual(await run('return [fieldMenu.text(),fieldMenu.banner()]'), ['', '']);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove(['fixture','lv_prefs'])");
    await control.evaluate("return chrome.storage.local.set(" + JSON.stringify(prefs) + ")");
  }
});

test('quick sign-in keeps the primary login in place and hides technical entries', async () => {
  const items = ['login','login','login','api','ssh','server','database','securenote','login'].map((kind,i) => ({
    account_id:'demo', vault_id:'v', id:'item'+i, title:i === 8 ? 'OAuth web client' : 'Account '+i,
    kind, username:i === 8 ? '' : 'demo'+i+'@example.org', has_password:true, favorite:i === 0,
  }));
  const fixture = {accounts:[{id:'demo', name:'Demo', unlocked:true}],
    vaults:[{id:'v', name:'Test', account_id:'demo'}], items};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('22-admin-icon.html?quick-fr');
  const run = code => page.inExtension('LocalVault', code, 8000);
  try {
    await run('fieldMenu.startLogin()');
    for (let i=0; i<80 && !(await run('return fieldMenu.banner()')).includes('Autres identifiants'); i++) await wait(35);
    const before = await run('return fieldMenu.header()');
    assert.match(before.text, /Connexion/);
    assert.match(await run('return fieldMenu.banner()'), /Autres identifiants \(2\)/);
    const fields = await run('return fieldMenu.text()');
    assert.doesNotMatch(fields, /OAuth|Account [3-8]/);
    assert.match(fields, /demo0@example.org/);
    await run('fieldMenu.expand()');
    assert.deepEqual(await run('return fieldMenu.header()'), before);
    assert.equal(await run('return fieldMenu.text()'), '');
    const expanded = await run('return fieldMenu.banner()');
    assert.doesNotMatch(expanded, /OAuth|Account [3-8]/);
    assert.deepEqual(expanded.match(/demo\d@example.org/g).sort(), ['demo0@example.org','demo1@example.org','demo2@example.org']);
    await run('fieldMenu.search("absent")');
    assert.match(await run('return fieldMenu.banner()'), /Aucun identifiant/);
    await run('fieldMenu.expand()');
    assert.deepEqual(await run('return fieldMenu.header()'), before);
    assert.doesNotMatch(await run('return fieldMenu.banner()'), /Aucun identifiant/);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

async function withCodeAccounts(callback, initial = '22-admin-icon.html') {
  const items = ['admin','owner'].map(id => ({
    id, kind:'login', username:id+'@example.org', title:'Workspace '+id, urls:[session.origin+'/admin/login'],
    password:'example', has_password:true, has_totp:true,
  }));
  const fixture = {accounts:[], vaults:[], items, testCodes:{admin:'222222',owner:'333333'}};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open(initial);
  const run = code => page.inExtension('LocalVault',code,8000);
  const challenge = async (rejected, selectOwner = true, beforeChallenge) => {
    await page.evaluate(`history.replaceState(null, '', '/admin/login');
      document.querySelector('form').onsubmit = event => event.preventDefault();`);
    await run('fieldMenu.startLogin()');
    await waitForCodeBanner(run, true);
    if (selectOwner) {
      await run("fieldMenu.quickSelect('owner')");
      for (let i=0; i<60 && !(await run('return fieldMenu.flowActive()')); i++) await wait(35);
      assert.equal(await page.evaluate('document.querySelector("[name=email]").value'), 'owner@example.org');
      assert.ok(await run('return fieldMenu.flowActive()'));
    }
    if (beforeChallenge) await beforeChallenge();
    await page.evaluate(`history.replaceState(null, '', '/admin/verify');
      document.body.innerHTML = '<main><p>Enter your authenticator code</p>' +
        '${rejected ? '<p role="alert">Invalid code</p>' : ''}' +
        '<form><input id="otp" autocomplete="one-time-code" inputmode="numeric"><button>Verify</button></form></main>';
      document.querySelector('form').onsubmit = event => event.preventDefault();`);
  };
  try { await callback(page,run,challenge); }
  finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
}

test('code account on /admin/verify follows the selected owner even after rejection', () => withCodeAccounts(async (page,run,challenge) => {
  await challenge(true);
  await run('fieldMenu.open()');
  await waitForCodeBanner(run, true);
  await wait(350);
  const first = await run('return fieldMenu.addresses()[0]');
  await run('fieldMenu.clickCode()');
  await wait(350);
  assert.deepEqual([first,await page.evaluate('document.getElementById("otp").value')],['owner@example.org','333333']);
}));

test('code account on focus cannot be replaced by an earlier QR setup', () => withCodeAccounts(async (page,run,challenge) => {
  await challenge(false);
  await run('fieldMenu.staleSetup(); document.getElementById("otp").focus()');
  await wait(700);
  assert.equal(await page.evaluate('document.getElementById("otp").value'),'333333');
}));

test('code account survives a full navigation in its own tab only', () => withCodeAccounts(async (page,run,challenge) => {
  await challenge(true);
  await run("setTimeout(() => location.replace('/35-authenticator.html'), 10)");
  for (let i=0; i<60 && !page.url().endsWith('/35-authenticator.html'); i++) await wait(35);
  assert.ok(page.url().endsWith('/35-authenticator.html'));
  await waitForCodeBanner(run,true);
  assert.match(await run('return fieldMenu.banner()'),/owner@example.org/);
  const other = await session.open('35-authenticator.html');
  try {
    const otherRun = code => other.inExtension('LocalVault',code,8000);
    await waitForCodeBanner(otherRun,true);
    assert.doesNotMatch(await otherRun('return fieldMenu.banner()'),/@example.org/);
    await otherRun('fieldMenu.clickCode()');
    assert.match(await otherRun('return fieldMenu.banner()'),/owner@example.org/);
  } finally { await other.close(); }
}));

test('code account cannot follow a password step to a sibling origin', () => withCodeAccounts(async (page,run) => {
  await run('return fieldMenu.returnToPassword(false)');
  assert.equal(await run('return fieldMenu.flowActive()'), true);
  await run("setTimeout(() => location.replace('35-authenticator.html?lv-check'), 10)");
  for (let i=0; i<60 && !page.url().endsWith('?lv-check'); i++) await wait(35);
  assert.ok(page.url().endsWith('?lv-check'));
  assert.equal(await run('return fieldMenu.flowActive()'), false);
}, '22-admin-icon.html?lv-start'));

test('code account chosen manually wins over a delayed automatic lookup', () => withCodeAccounts(async (page,run,challenge) => {
  await challenge(false,true,async () => {
    await control.evaluate("const {fixture} = await chrome.storage.local.get('fixture'); return chrome.storage.local.set({fixture:{...fixture,fillDelay:420}})");
  });
  await run("fieldMenu.chooseCode('admin')");
  await wait(950);
  assert.equal(await page.evaluate('document.getElementById("otp").value'),'222222');
}));

test('code account is forgotten when the user changes the sign-in address', () => withCodeAccounts(async (page,run,challenge) => {
  await challenge(false, true, async () => {
    await page.evaluate(`const email = document.querySelector('[name=email]');
      email.value = 'admin@example.org';
      email.dispatchEvent(new Event('input',{bubbles:true}));`);
    assert.equal(await run('return fieldMenu.flowActive()'),false);
  });
  await run('document.getElementById("otp").focus()');
  await waitForCodeBanner(run,true);
  await wait(450);
  assert.equal(await page.evaluate('document.getElementById("otp").value'),'');
  assert.equal(await run('return fieldMenu.enterConsumed()'),false);
}));

test('code account is an explicit choice without a login or displayed address', () => withCodeAccounts(async (page,run,challenge) => {
  await challenge(false,false);
  await run('fieldMenu.open()');
  await waitForCodeBanner(run,true);
  await wait(400);
  assert.deepEqual(await run('return fieldMenu.addresses().sort()'),['admin@example.org','owner@example.org']);
  assert.equal(await run('return fieldMenu.enterConsumed()'),false);
  await run('fieldMenu.clickCode()');
  await wait(350);
  assert.equal(await page.evaluate('document.getElementById("otp").value'),'');
  assert.match(await run('return fieldMenu.banner()'),/owner@example.org/);
}));

async function withAuthenticator(callback, expiringCode = false) {
  const items = [
    {id:'password', kind:'login', username:'other@example.org', has_password:true},
    {id:'login', kind:'login', username:'member@example.org', password:'example', has_password:true, has_totp:true},
  ];
  const fixture = {accounts:[], vaults:[], items, expiringCode};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('35-authenticator.html?quick-fr');
  const run = code => page.inExtension('LocalVault',code,8000);
  try {
    await page.evaluate(`window.submissions = 0;
      document.querySelector('form').onsubmit = event => { event.preventDefault(); window.submissions++; };`);
    await run('return fieldMenu.badges()');
    await callback(page,run);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
}

async function waitForCodeBanner(run, visible) {
  const shown = () => run('return !!fieldMenu.banner()');
  for (let i=0; i<60 && (await shown()) !== visible; i++) await wait(35);
  assert.equal(await shown(), visible);
}

test('authenticator banner returns when a masked code is rejected after verification', () => withAuthenticator(async (page,run) => {
  await page.evaluate(`const field = document.querySelector('input');
    field.type = 'password';
    field.value = '';
    document.querySelector('[role=alert]').remove();`);
  await waitForCodeBanner(run, true);
  await run('fieldMenu.clickCode()');
  await wait(300);
  await page.evaluate('document.querySelector("input").disabled = true');
  await waitForCodeBanner(run, false);
  await page.evaluate(`document.querySelector('input').disabled = false;
    document.querySelector('form').insertAdjacentHTML('beforebegin','<p role="alert">Code invalide. Réessayez.</p>');`);
  await waitForCodeBanner(run, true);
  assert.match(await run('return fieldMenu.banner()'), /Remplir le code/);
  assert.deepEqual(await page.evaluate('return [document.querySelector("input").value,window.submissions]'), ['123456',0]);
}));

test('authenticator banner offers only code-capable accounts and replaces a rejected code on request', () => withAuthenticator(async (page,run) => {
  await waitForCodeBanner(run, true);
  const banner = await run('return fieldMenu.banner()');
  assert.match(banner, /Remplir le code/);
  assert.match(banner, /member@example.org/);
  assert.doesNotMatch(banner, /other@example.org/);
  assert.equal(await page.evaluate('return document.querySelector("input").value'), '111111');
  await run('fieldMenu.clickCode()');
  await wait(650);
  assert.deepEqual(await page.evaluate('return [document.querySelector("input").value,window.submissions]'), ['123456',0]);
}));

test('authenticator refusal prevents replay on focus and automatic submission', () => withAuthenticator(async (page,run) => {
  await run('fieldMenu.rememberLogin()');
  await page.evaluate('document.querySelector("input").value = ""; document.querySelector("input").focus()');
  await wait(550);
  assert.equal(await page.evaluate('return document.querySelector("input").value'), '');
  await page.evaluate(`document.querySelector('input').addEventListener('input', () => document.querySelector('[role=alert]').remove())`);
  await run('fieldMenu.fillCode()');
  await wait(650);
  assert.deepEqual(await page.evaluate('return [document.querySelector("input").value,window.submissions]'), ['123456',0]);
}));

test('authenticator expiry waits for a new code before filling', () => withAuthenticator(async (page,run) => {
  await run('fieldMenu.fillCode()');
  await wait(350);
  assert.equal(await page.evaluate('return document.querySelector("input").value'), '111111');
  await wait(1300);
  assert.deepEqual(await page.evaluate('return [document.querySelector("input").value,window.submissions]'), ['123456',0]);
}, true));

test('authenticator expiry also waits on a combined password and code form', () => withAuthenticator(async (page,run) => {
  await page.evaluate(`document.querySelector('input').value = '';
    document.querySelector('form').insertAdjacentHTML('afterbegin','<input type="password" id="password">')`);
  await run('fieldMenu.fillCombined()');
  await wait(350);
  assert.equal(await page.evaluate('return document.getElementById("otp").value'), '');
  await wait(1300);
  assert.equal(await page.evaluate('return document.getElementById("otp").value'), '123456');
}, true));

test('authenticator expiry respects manual edits while waiting', () => withAuthenticator(async (page,run) => {
  await run('fieldMenu.fillCode()');
  await wait(300);
  await page.evaluate(`const field = document.querySelector('input');
    field.value = '765432';
    field.dispatchEvent(new InputEvent('input',{bubbles:true}));`);
  await wait(1250);
  assert.deepEqual(await page.evaluate('return [document.querySelector("input").value,window.submissions]'), ['765432',0]);
}, true));

test('authenticator banner tracks account changes and excludes recovery mode on the same form', () => withAuthenticator(async (page,run) => {
  await waitForCodeBanner(run, true);
  await page.evaluate(`document.querySelector('form').insertAdjacentHTML('beforebegin','<p data-email="other@example.org">other@example.org</p>')`);
  await waitForCodeBanner(run, false);
  await page.evaluate('document.querySelector("[data-email]").remove()');
  await waitForCodeBanner(run, true);
  await page.evaluate(`document.querySelector('label').textContent = 'Code de secours';
    document.querySelector('input').placeholder = 'xxxx-xxxx';
    document.querySelector('input').value = '';`);
  await waitForCodeBanner(run, false);
  await page.focus('#otp');
  const toolbar = await control.evaluate(`const [tab] = await chrome.tabs.query({active:true,currentWindow:true});
    return chrome.tabs.sendMessage(tab.id, {cmd:'fill-totp-code', code:'123456'})`);
  assert.equal(toolbar.filled, false);
  assert.equal(await run('return fieldMenu.badges()'), 0);
  await run('fieldMenu.fillCode()');
  await wait(300);
  assert.equal(await page.evaluate('return document.querySelector("input").value'), '');
  await page.evaluate(`document.querySelector('label').outerHTML = '<a href="#backup">Use a recovery code</a>';
    document.querySelector('input').placeholder = '000000';`);
  await waitForCodeBanner(run, true);
}));

async function withCodeChallenge(callback, delay = 0) {
  const item = {id:'login', name:'Demo', kind:'login', username:'member@example.org', has_totp:true};
  const fixture = {accounts:[], vaults:[], items:[item], fillDelay:delay};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('31-recovery.html');
  const run = code => page.inExtension('LocalVault',code,8000);
  try {
    await page.evaluate(`window.submissions = 0;
      document.querySelector('form').onsubmit = event => { event.preventDefault(); window.submissions++; };`);
    await run('return fieldMenu.badges()');
    await callback(page,run);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
}

test('e-mail recovery never offers an authenticator code', () => withCodeChallenge(async (page,run) => {
  await run('fieldMenu.open()');
  await wait(450);
  assert.equal(await run('return fieldMenu.badges()'), 0);
  assert.equal(await run('return fieldMenu.banner()'), '');
  assert.equal(await run('return fieldMenu.text()'), '');
}));

test('a CAPTCHA gets no badge, suggestion or fallback fill, even beside a real OTP', () => withCodeChallenge(async (page,run) => {
  await page.evaluate(`document.querySelector('main').innerHTML = '<form><section>' +
    '<p>Pour valider votre inscription, saisissez les caractères que vous voyez dans l’image suivante</p>' +
    '<img alt="Illustration"><div><input id="otp" name="code" maxlength="8"></div>' +
    '<button type="button">Valider la saisie du captcha</button></section></form>';`);
  await page.focus('#otp');
  await run('fieldMenu.open()');
  await wait(450);
  assert.equal(await run('return fieldMenu.badges()'), 0);
  assert.equal(await run('return fieldMenu.text()'), '');
  const fillFromToolbar = () => control.evaluate(`const [tab] = await chrome.tabs.query({active:true,currentWindow:true});
    return chrome.tabs.sendMessage(tab.id, {cmd:'fill-totp-code', code:'123456'})`);
  assert.equal((await fillFromToolbar()).filled, false);
  assert.equal(await page.evaluate("document.getElementById('otp').value"), '');
  await page.evaluate(`document.querySelector('form').insertAdjacentHTML('afterbegin',
    '<input autocomplete="username" name="username">')`);
  assert.equal((await fillFromToolbar()).filled, false);
  assert.deepEqual(await page.evaluate("Array.from(document.querySelectorAll('input'),el=>el.value)"), ['','']);
  await page.evaluate("document.querySelector('[name=username]').remove()");
  await page.evaluate(`document.querySelector('form').insertAdjacentHTML('beforeend',
    '<label>Code de vérification<input autocomplete="one-time-code"></label>');`);
  assert.deepEqual(await run('return __localVaultAnalyzePageFields().map(field=>field.kind)'), ['ignore','totp']);
  await page.evaluate(`document.querySelector('#otp').autocomplete='one-time-code';
    document.querySelector('button').textContent='Valider'`);
  assert.deepEqual(await run('return __localVaultAnalyzePageFields().map(field=>field.kind)'), ['ignore','totp']);
  await page.evaluate(`document.querySelector('p').remove();
    document.querySelector('button').textContent='Valider la saisie du captcha'`);
  assert.deepEqual(await run('return __localVaultAnalyzePageFields().map(field=>field.kind)'), ['ignore','totp']);
  assert.equal((await fillFromToolbar()).filled, true);
  assert.deepEqual(await page.evaluate("Array.from(document.querySelectorAll('input'),el=>el.value)"), ['','123456']);
  await page.evaluate(`document.querySelector('form').innerHTML =
    '<input autocomplete="username"><p>Recopiez les caractères de l’image</p>' +
    '<img alt="Illustration"><input name="code" autocomplete="one-time-code">' +
    '<button type="button">Valider la saisie du captcha</button>' +
    '<input autocomplete="one-time-code" aria-label="Authenticator code">'`);
  assert.deepEqual(await run('return __localVaultAnalyzePageFields().map(field=>field.kind)'), ['username','ignore','totp']);
}));

test('manual code entry closes the default suggestion and leaves Enter to the site', () => withCodeChallenge(async (page,run) => {
  await page.evaluate("document.querySelector('p').textContent = 'Code de votre application d’authentification'");
  await page.focus('#otp');
  await run('fieldMenu.open()');
  for (let i=0; i<60 && !(await run('return fieldMenu.text()')).includes('member@example.org'); i++) await wait(30);
  assert.match(await run('return fieldMenu.text()'), /member@example/);
  const allowed = await page.evaluate(`const field = document.getElementById('otp');
    field.value = '654321';
    field.dispatchEvent(new InputEvent('input',{bubbles:true,inputType:'insertFromPaste'}));
    return field.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true,cancelable:true}));`);
  assert.equal(allowed, true);
  await wait(300);
  assert.equal(await run('return fieldMenu.text()'), '');
  assert.equal(await page.evaluate("document.getElementById('otp').value"), '654321');
}));

test('manual entry wins over a delayed code and its confirmation', () => withCodeChallenge(async (page,run) => {
  await page.evaluate("document.querySelector('p').textContent = 'Code de votre application d’authentification'");
  await run('fieldMenu.fillCode()');
  await wait(90);
  await page.evaluate(`const field = document.getElementById('otp');
    field.value = '135790';
    field.dispatchEvent(new InputEvent('input',{bubbles:true,inputType:'insertText'}));`);
  await wait(800);
  assert.deepEqual(await page.evaluate("[document.getElementById('otp').value, window.submissions]"), ['135790',0]);
}, 420));

test('manual code edits cancel an already scheduled confirmation', () => withCodeChallenge(async (page,run) => {
  await page.evaluate(`document.querySelector('p').textContent = 'Code de votre application d’authentification';
    const button = document.querySelector('button');
    button.disabled = true;`);
  await run('fieldMenu.fillCode()');
  const code = () => page.evaluate("document.getElementById('otp').value");
  for (let i=0; i<60 && !(await code()); i++) await wait(30);
  assert.equal(await code(), '123456', 'explicit selection still fills an authenticator code');
  await page.evaluate(`const field = document.getElementById('otp');
    field.value = '765432';
    field.dispatchEvent(new InputEvent('input',{bubbles:true}));
    document.querySelector('button').disabled = false;`);
  await wait(320);
  assert.deepEqual(await page.evaluate("[document.getElementById('otp').value, window.submissions]"), ['765432',0]);
}));

test('typed login keeps Enter unless the user navigates the suggestions', async () => {
  const item = {id:'login', title:'Example', kind:'login', username:'demo@example.org', password:'example', has_password:true};
  const fixture = {accounts:[], vaults:[], items:[item]};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('30-returned-login.html?manual');
  const run = code => page.inExtension('LocalVault',code,8000);
  try {
    await page.evaluate("document.querySelector('form').onsubmit = event => event.preventDefault()");
    for (const navigate of [false,true]) {
      await page.focus('[name=username]');
      await run('fieldMenu.openUsername()');
      for (let i=0; i<60 && !(await run('return fieldMenu.text()')).includes(item.username); i++) await wait(30);
      assert.match(await run('return fieldMenu.text()'), /demo@example/);
      await page.evaluate(`const field = document.querySelector('[name=username]');
        field.value = 'demo';
        field.dispatchEvent(new InputEvent('input',{bubbles:true}));
        field.blur();`);
      await page.focus('[name=username]');
      for (let i=0; i<60 && !(await run('return fieldMenu.text()')).includes(item.username); i++) await wait(30);
      assert.match(await run('return fieldMenu.text()'), /demo@example/);
      const allowed = await page.evaluate(`const field = document.querySelector('[name=username]');
        const press = key => field.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true}));
        if (${navigate}) press('ArrowDown');
        return press('Enter');`);
      assert.equal(allowed, !navigate);
      await wait(300);
      assert.equal(await page.evaluate("document.getElementById('password').value"), navigate ? item.password : '');
    }
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('field suggestions stay clickable above clipped dialogs and close with their panel', async () => {
  const profile = { id:'profile', account_id:'one', vault_id:'v', kind:'identity', title:'Example',
    custom_fields:[{name:'Email', kind:'text', value:'demo@example.org'}] };
  const fixture = { accounts:[{id:'one', name:'Demo', unlocked:true}], preview:true, siteItems:[],
    vaults:[{id:'v', name:'Personal', account_id:'one'}], profiles:[profile], items:[profile] };
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)},
    mode:'open',lv_browser_enrolled:true,lv_browser_locked:false})`);
  const page = await session.open('30-returned-login.html');
  const run = code => page.inExtension('LocalVault',code,8000);
  try {
    for (const kind of ['dialog', 'popover', 'aria']) {
      await page.evaluate(`
        const layer = document.createElement('${kind}' === 'dialog' ? 'dialog' : 'div');
        layer.style.cssText = 'position:fixed;inset:60px auto auto 50px;width:390px;height:110px;margin:0;'+
          'padding:16px;transform:translate(24px, 8px);overflow:hidden;background:white';
        layer.id = 'contact';
        layer.innerHTML = '<form><label>Contact email<input type="email" placeholder="Email" required style="width:290px;height:34px"></label>' +
          '<button>Save</button></form>';
        document.body.replaceChildren(layer);
        layer.querySelector('form').onsubmit = e => { e.preventDefault(); window.submitted = true; };
        if (layer.showModal) layer.showModal();
        else if ('${kind}' === 'popover') { layer.popover = 'manual'; layer.showPopover(); }
        else { layer.setAttribute('role','dialog'); layer.setAttribute('aria-modal','true'); }
        layer.querySelector('input').focus();
      `);
      for (let i=0; i<70 && !(await run('return fieldMenu.text().includes("Example") && fieldMenu.badges()')); i++) await wait(30);
      const hit = await run('return fieldMenu.dialogHitTargets()');
      assert.deepEqual(hit, [true, true], kind + ' must not hide the menu or field icon');
      if (kind === 'aria') {
        await page.evaluate("document.querySelector('#contact').setAttribute('aria-hidden', 'true')");
        for (let i=0; i<30 && await run('return fieldMenu.text() || fieldMenu.badges()'); i++) await wait(30);
        assert.equal(await run('return fieldMenu.text()'), '', 'a hidden panel must not retain an interactive menu');
        assert.equal(await run('return fieldMenu.badges()'), 0);
        continue;
      }
      assert.equal(await page.evaluate(`
        const field = document.querySelector('#contact input');
        return field.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape', bubbles:true, cancelable:true}));
      `), false, 'Escape dismisses the suggestions before the site dialog');
      assert.equal(await run('return fieldMenu.text()'), '');
      await page.evaluate(`const field = document.querySelector('#contact input'); field.blur(); field.focus();`);
      for (let i=0; i<70 && !(await run('return fieldMenu.text().includes("Example")')); i++) await wait(30);
      assert.equal(await run('return fieldMenu.clickExample()'), true);
      for (let i=0; i<60 && !(await page.evaluate('return !!document.querySelector("#contact input").value')); i++) await wait(30);
      assert.deepEqual(await page.evaluate(`return [document.querySelector('#contact input').value,
        document.querySelector('#contact').matches(':modal,:popover-open'), !!window.submitted]`), ['demo@example.org', true, false]);
      await page.evaluate(`
        const layer = document.querySelector('#contact');
        if (layer.close) layer.close(); else layer.hidePopover();
      `);
      await wait(100);
      assert.equal(await run('return fieldMenu.badges()'), 0);
    }
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
    await control.evaluate('return chrome.storage.session.clear()');
  }
});

test('an animated email dialog gets a badge and keeps the selected address on the first click', async () => {
  const profile = { id:'profile', account_id:'one', vault_id:'v', kind:'identity', title:'Example',
    custom_fields:[{name:'Email', kind:'text', value:'demo@example.org'}] };
  const fixture = { accounts:[{id:'one', name:'Demo', unlocked:true}], preview:true, siteItems:[],
    vaults:[{id:'v', name:'Personal', account_id:'one'}], profiles:[profile], items:[profile] };
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)},
    mode:'open',lv_browser_enrolled:true,lv_browser_locked:false})`);
  const page = await session.open('30-returned-login.html');
  const run = code => page.inExtension('LocalVault',code,8000);
  try {
    await page.evaluate(`
      document.body.innerHTML = '<input type="search" placeholder="Search">' +
        '<div role="dialog" aria-modal="true" style="opacity:0"><form>' +
        '<input type="email" placeholder="Email" required><button>Continue with email</button></form></div>';
      const panel = document.querySelector('[role=dialog]');
      panel.querySelector('form').onsubmit = e => { e.preventDefault(); window.submitted = true; };
      for (const name of ['pointerdown','mousedown']) {
        document.addEventListener(name, e => { if (!panel.contains(e.target)) panel.remove(); });
      }
    `);
    await wait(180);
    assert.equal(await run('return fieldMenu.badges()'), 0);
    await page.evaluate(`
      const panel = document.querySelector('[role=dialog]');
      panel.style.transition = 'opacity 160ms';
      panel.style.opacity = '1';
    `);
    for (let i=0; i<50 && await run('return fieldMenu.badges()')!==1; i++) await wait(30);
    assert.equal(await run('return fieldMenu.badges()'), 1, 'visible without another DOM edit or click');
    await page.evaluate('document.querySelector("input[type=email]").focus()');
    for (let i=0; i<60 && !(await run('return fieldMenu.text().includes("Example")')); i++) await wait(30);
    assert.equal(await run('return fieldMenu.clickExample()'), true);
    for (let i=0; i<60 && !(await page.evaluate('return !!document.querySelector("input[type=email]")?.value')); i++) await wait(30);
    assert.deepEqual(await page.evaluate(`return [document.querySelector('input[type=email]')?.value,
      document.querySelector('input[type=search]').value, !!window.submitted]`), ['demo@example.org','',false]);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
    await control.evaluate('return chrome.storage.session.clear()');
  }
});

test('field logos survive unavailable extension images on both login fields', async () => {
  const page = await session.open('30-returned-login.html');
  const run = code => page.inExtension('LocalVault',code,8000);
  try {
    for (let i=0; i<60 && await run('return fieldMenu.badges()')!==2; i++) await wait(35);
    assert.equal(await run('return fieldMenu.badges()'), 2);
    await run('fieldMenu.breakImageLinks()');
    await wait(150);
    assert.deepEqual(await run('return fieldMenu.fieldLogos()'), [true, true]);
  } finally {
    await page.close();
  }
});

test('status messages stay centered and separate from save prompts', async () => {
  const page = await session.open('30-returned-login.html?status');
  try {
    const info = await page.inExtension('LocalVault', 'return fieldMenu.showStatus()', 8000);
    assert.deepEqual(info.slice(0,3), ['Example', true, true]);
    assert.ok(['rgb(255, 255, 255)', 'rgb(37, 53, 80)'].includes(info[3]));
    assert.equal(info[4], false);
  } finally {
    await page.close();
  }
});

for (const scenario of ['empty', 'passkey', 'prefilled']) {
  test(`an email-only login stops silently at a password field (${scenario})`, async () => {
    const passkey = scenario === 'passkey';
    const original = scenario === 'prefilled' ? 'typed-by-user' : '';
    const item = {id:'login', kind:'login', username:'demo@example.org', password:'', has_password:false, has_passkey:passkey};
    const fixture = {accounts:[], vaults:[], items:[item]};
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
    const page = await session.open('30-returned-login.html?email-only=' + scenario);
    const run = code => page.inExtension('LocalVault',code,8000);
    try {
      await page.evaluate(`window.submissions = 0;
        document.querySelector('form').onsubmit = event => { event.preventDefault(); window.submissions++; };`);
      for (let i=0; i<60 && await run('return fieldMenu.badges()')!==2; i++) await wait(35);
      if (original) await page.evaluate(`document.getElementById("password").value = '${original}'`);
      if (passkey) await run('return fieldMenu.returnToPassword(false)');
      else await run("fieldMenu.fillLogin('password', {startFlow:true,forceSubmit:true})");
      for (let i=0; i<60 && !await page.evaluate('document.querySelector("[name=username]").value'); i++) await wait(35);
      assert.equal(await page.evaluate('document.querySelector("[name=username]").value'), item.username);
      assert.equal(await run('return fieldMenu.notice()'), '');
      await wait(350);
      assert.equal(await run('return fieldMenu.flowActive()'), false);
      assert.deepEqual(await page.evaluate('[document.getElementById("password").value,window.submissions]'), [original,0]);
      assert.equal(await run('return fieldMenu.badges()'), 2);
    } finally {
      await page.close();
      await control.evaluate("return chrome.storage.local.remove('fixture')");
    }
  });
}

async function withDelayedLogin(check) {
  const item = {id:'login', kind:'login', username:'demo@example.org', password:'example', has_password:true};
  const fixture = {accounts:[], vaults:[], items:[item]};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('36-delayed-login.html');
  const run = code => page.inExtension('LocalVault',code,8000);
  try {
    await page.evaluate(`window.submissions = 0;
      const form = document.querySelector('form');
      form.onsubmit = event => { event.preventDefault(); window.submissions++; };
      form.querySelector('#password').addEventListener('input', () => {
        setTimeout(() => { form.querySelector('button').disabled = false; }, 320);
      });`);
    await run('return fieldMenu.badges()');
    await check(page, run);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
}

test('one-shot inline choice waits for a delayed button and stops after rejection', () => withDelayedLogin(async (page,run) => {
  await page.evaluate(`const form = document.querySelector('form');
    form.addEventListener('submit', () => {
      form.querySelector('#password').value = '';
      form.insertAdjacentHTML('beforeend', '<p role="alert">Mot de passe incorrect</p>');
      form.querySelector('#password').focus();
    });`);
  await run('fieldMenu.startLogin()');
  for (let i=0; i<60 && !await run('return fieldMenu.addresses().length'); i++) await wait(35);
  await run('fieldMenu.clickFirstLogin()');
  await wait(1900);
  assert.deepEqual(await page.evaluate('[window.submissions, document.querySelector("#password").value]'), [1,'']);
}));

test('one-shot quick sign-in waits for a delayed Valider button', () => withDelayedLogin(async (page,run) => {
  await page.evaluate("document.querySelector('button').textContent = 'Valider'");
  await waitForCodeBanner(run,true);
  await run("fieldMenu.quickSelect('login')");
  await wait(900);
  assert.equal(await page.evaluate('window.submissions'), 1);
}));

async function addLoginChallenge(page) {
  await page.evaluate(`
    const form = document.querySelector('form');
    const button = form.querySelector('button');
    button.textContent = 'Continuer';
    button.insertAdjacentHTML('beforebegin',
      '<div class="cf-turnstile"><input type="hidden" name="cf-turnstile-response"></div>');
    form.insertAdjacentHTML('afterend', '<a href="/register">Créer un compte</a>');
    window.responseField = form.querySelector('[name="cf-turnstile-response"]');
    window.clicks = 0;
    button.addEventListener('click', () => window.clicks++);
  `);
}

test('one-shot quick sign-in waits for late Turnstile completion, then stops on rejection', () => withDelayedLogin(async (page,run) => {
  await addLoginChallenge(page);
  await waitForCodeBanner(run,true);
  await run("fieldMenu.quickSelect('login')");
  await wait(1800);
  assert.deepEqual(await page.evaluate('[window.clicks, window.submissions]'), [0,0]);
  await page.evaluate(`
    const form = document.querySelector('form');
    form.addEventListener('submit', () => {
      form.insertAdjacentHTML('beforeend', '<p role="alert">Invalid credentials</p>');
    });
    window.responseField.value = 'complete';
  `);
  await wait(650);
  assert.deepEqual(await page.evaluate('[window.clicks, window.submissions]'), [1,1]);
  await page.evaluate("document.querySelector('[role=alert]').remove(); window.responseField.value='renewed'");
  await wait(500);
  assert.deepEqual(await page.evaluate('[window.clicks, window.submissions]'), [1,1]);
}));

test('one-shot waits for Continuer even after Turnstile completes first', () => withDelayedLogin(async (page,run) => {
  await addLoginChallenge(page);
  await page.evaluate(`
    window.responseField.value = 'complete';
    document.querySelector('button').setAttribute('aria-disabled','true');
  `);
  await run("fieldMenu.fillLogin('password',{startFlow:true})");
  await wait(1750);
  assert.equal(await page.evaluate('window.clicks'), 0);
  await page.evaluate("document.querySelector('button').removeAttribute('aria-disabled')");
  await wait(650);
  assert.deepEqual(await page.evaluate('[window.clicks, window.submissions]'), [1,1]);
}));

for (const [reason, change, count] of [
  ['another CAPTCHA', "form.insertAdjacentHTML('beforeend','<div class=captcha></div>')", 0],
  ['a response owned by another form', "responseField.setAttribute('form','other')", 0],
  ['an expired response', "responseField.value=''", 0],
  ['a manual click', "form.querySelector('button').click()", 1],
  ['a changed address', "form.querySelector('[name=username]').value='other@example.org'", 0],
  ['a removed widget', "responseField.parentElement.remove()", 0],
]) {
  test('Turnstile never causes an extra submission after ' + reason, () => withDelayedLogin(async (page,run) => {
    await addLoginChallenge(page);
    await run("fieldMenu.fillLogin('password',{startFlow:true})");
    await wait(600);
    assert.deepEqual(await page.evaluate('[window.clicks, document.querySelector("button").disabled]'), [0,false]);
    await page.evaluate(`const form = document.querySelector('form');
      const responseField = window.responseField;
      responseField.value='complete';
      ${change};`);
    await wait(650);
    assert.deepEqual(await page.evaluate('[window.clicks, window.submissions]'), [count,count]);
  }));
}

test('one-shot sign-in respects a site that already submitted during fill', () => withDelayedLogin(async (page,run) => {
  await page.evaluate(`const button = document.querySelector('button');
    button.disabled = false;
    button.textContent = 'Sign in';
    document.querySelector('#password').oninput = () => button.form.requestSubmit();`);
  await run("fieldMenu.fillLogin('password',{startFlow:true})");
  await wait(700);
  assert.equal(await page.evaluate('window.submissions'), 1);
}));

test('one-shot Enter advances once per distinct step, even if the password form returns', () => withDelayedLogin(async (page,run) => {
  await page.evaluate(`const form = document.querySelector('form');
    form.innerHTML = '<input name="username" autocomplete="username"><button disabled>Suivant →</button>';
    form.querySelector('input').oninput = () => setTimeout(() => { form.querySelector('button').disabled = false; }, 250);
    form.addEventListener('submit', () => {
      form.innerHTML = '<p>demo@example.org</p><input type="password" id="password" autocomplete="current-password"><button>Se connecter</button>';
    });`);
  await run('fieldMenu.openUsername()');
  for (let i=0; i<60 && !await run('return fieldMenu.addresses().length'); i++) await wait(35);
  assert.equal(await run('return fieldMenu.enterConsumed()'),true);
  for (let i=0; i<50 && await page.evaluate('window.submissions')<2; i++) await wait(50);
  await wait(650);
  assert.deepEqual(await page.evaluate('[window.submissions, document.querySelector("#password")?.value]'), [2,'']);
  assert.equal(await run('return fieldMenu.flowActive()'),false);
}));

for (const [reason,change] of [
  ['manual edit', "field.value = 'changed'; field.dispatchEvent(new Event('input',{bubbles:true}))"],
  ['visible refusal', "form.insertAdjacentHTML('beforeend','<p role=alert>Invalid credentials</p>')"],
  ['other destination', "form.querySelector('button').setAttribute('formaction','https://other.invalid/')"],
  ['registration', "form.insertAdjacentHTML('afterbegin','<h1>Créer un compte</h1>')"],
  ['captcha', "form.insertAdjacentHTML('beforeend','<div class=captcha></div>')"],
  ['missing consent', "form.insertAdjacentHTML('beforeend','<input type=checkbox required>')"],
  ['navigation', "history.replaceState(null,'','/different')"],
]) {
  test('one-shot cancels pending submission after ' + reason, () => withDelayedLogin(async (page,run) => {
    await page.evaluate(`const field = document.getElementById('password');
      const form = field.form;
      field.addEventListener('input', () => setTimeout(() => { ${change} }, 160), {once:true});`);
    await run("fieldMenu.fillLogin('password',{startFlow:true})");
    await wait(720);
    assert.ok(await page.evaluate('document.getElementById("password").value.length'));
    assert.equal(await page.evaluate('window.submissions'),0);
  }));
}

for (const inside of [false, true]) {
  test('one-shot confines a formless login to its own group, inside=' + inside, () => withDelayedLogin(async (page,run) => {
    await page.evaluate(`const form = document.querySelector('form');
      const group = document.createElement('div');
      group.append(...form.querySelectorAll('label'));
      form.replaceWith(group);
      const button = document.createElement('button');
      button.textContent = 'Valider';
      button.onclick = () => window.submissions++;
      (${inside} ? group : document.body).append(button);`);
    await run("fieldMenu.fillLogin('password',{startFlow:true})");
    await wait(650);
    assert.deepEqual(await page.evaluate('[document.getElementById("password").value,window.submissions]'),['example',Number(inside)]);
  }));
}

test('one-shot never submits a restored account', () => withDelayedLogin(async (page,run) => {
  await page.evaluate(`const user = document.querySelector('[name=username]');
    user.oninput = () => { user.value = 'different@example.org'; };`);
  await run("fieldMenu.fillLogin('password',{startFlow:true})");
  await wait(720);
  assert.deepEqual(await page.evaluate('[document.getElementById("password").value,window.submissions]'),['',0]);
}));

for (const [label,html] of [
  ['external action','<button type="button">Valider</button>'],
  ['navigation link','<a href="#unrelated" role="button">Valider</a>'],
]) {
  test('one-shot never follows an unrelated ' + label, () => withDelayedLogin(async (page,run) => {
    await page.evaluate(`const form = document.querySelector('form');
      form.querySelector('button').hidden = true;
      form.insertAdjacentHTML('${label === 'external action' ? 'afterend' : 'beforeend'}','${html}');
      document.querySelector('[type=button], [role=button]').onclick = e => { e.preventDefault(); window.submissions++; };`);
    await run("fieldMenu.fillLogin('password',{startFlow:true})");
    await wait(720);
    assert.deepEqual(await page.evaluate('[document.getElementById("password").value,window.submissions]'),['example',0]);
  }));
}

for (const captcha of [false,true]) {
  test('one-shot waits for code verification with late captcha=' + captcha, () => withAuthenticator(async (page,run) => {
    await page.evaluate(`document.querySelector('[role=alert]').remove();
      const otp = document.getElementById('otp');
      otp.value = '';
      const button = otp.form.querySelector('button');
      button.disabled = true;
      otp.oninput = () => setTimeout(() => {
        if (${captcha}) otp.form.insertAdjacentHTML('beforeend','<div class=captcha></div>');
        button.disabled = false;
      },320);`);
    await run('fieldMenu.fillCode()');
    await wait(800);
    assert.deepEqual(await page.evaluate('[document.getElementById("otp").value,window.submissions]'),['123456',captcha ? 0 : 1]);
  }));
}

for (const scenario of ['match', 'other-account', 'other-form', 'other-site', 'disabled']) {
  test(`Google password step with external Next: ${scenario}`, async () => {
    const item = {id:'login',kind:'login',username:'demo2@example.org',password:'example',has_password:true};
    const fixture = {accounts:[], vaults:[], items:[item]};
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
    const page = await session.open('23-google-password.html' + (scenario === 'other-site' ? '' : '?google-password'));
    try {
      await page.evaluate(`window.submissions = 0;
        document.querySelector('form button').remove();
        document.querySelector('main').insertAdjacentHTML('beforeend','<div id="passwordNext"><button type="button">Suivant</button></div>');
        const action = document.querySelector('#passwordNext button');
        action.onclick = () => window.submissions++;
        if ('${scenario}' === 'other-form') document.querySelector('main').appendChild(document.createElement('form')).appendChild(action);
        if ('${scenario}' === 'disabled') action.disabled = true;
        if ('${scenario}' === 'other-account') document.querySelector('[role=link]').textContent = 'other@example.org';`);
      await page.inExtension('LocalVault', `fieldMenu.fillLogin('password',{startFlow:true})`,8000);
      await wait(750);
      if (scenario === 'match') assert.equal(await page.evaluate('document.getElementById("password").value'),item.password);
      assert.equal(await page.evaluate('window.submissions'), scenario === 'match' ? 1 : 0);
    } finally {
      await page.close();
      await control.evaluate("return chrome.storage.local.remove('fixture')");
    }
  });
}

test('one-shot respects the site opt-out', () => withDelayedLogin(async (page,run) => {
  const key = 'autosubmit:127.0.0.1';
  await control.evaluate(`return chrome.storage.local.set({'${key}':false})`);
  try {
    await run("fieldMenu.fillLogin('password',{startFlow:true})");
    await wait(720);
    assert.deepEqual(await page.evaluate('[window.submissions, document.getElementById("password").value]'),[0,'example']);
  } finally {
    await control.evaluate(`return chrome.storage.local.remove('${key}')`);
  }
}));

test('a returned password field stops silently and still allows manual selection', async () => {
  const item = {id:'login', kind:'login', username:'demo@example.org', password:'example', has_password:true};
  const fixture = {accounts:[], vaults:[], items:[item]};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('30-returned-login.html?retry');
  const run = code => page.inExtension('LocalVault',code,8000);
  try {
    await page.evaluate(`window.submissions = 0;
      document.querySelector('form').onsubmit = event => { event.preventDefault(); window.submissions++; };`);
    for (let i=0; i<60 && await run('return fieldMenu.badges()')!==2; i++) await wait(35);
    await run('return fieldMenu.returnToPassword()');
    for (let i=0; i<30 && await run('return fieldMenu.flowActive()'); i++) await wait(30);
    assert.equal(await run('return fieldMenu.flowActive()'), false, 'stop the previous attempt');
    assert.equal(await run('return fieldMenu.notice()'), '', 'an empty field cannot prove rejection');
    await wait(350);
    assert.deepEqual(await page.evaluate('[document.getElementById("password").value,window.submissions]'), ['',0]);
    assert.equal(await run('return fieldMenu.badges()'), 2);
    await run("fieldMenu.fillLogin('password')");
    for (let i=0; i<50 && !await page.evaluate('document.getElementById("password").value'); i++) await wait(30);
    assert.equal(await page.evaluate('document.getElementById("password").value'), item.password);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('editing the identifier cancels the previous login before a password step is mounted', async () => {
  await withPasswordChoices(async ({run,fixture,set,page}) => {
    fixture.items.push({id:'login',kind:'login',username:'old-alias',password:'example'});
    await set();
    await page.evaluate(`document.body.innerHTML = '<form><input autocomplete="username" name="username"><button>Continuer</button></form>'`);
    await run('return fieldMenu.returnToPassword(false)');
    await page.evaluate(`const user = document.querySelector('input');
      user.value = 'new@example.org';
      user.dispatchEvent(new Event('input',{bubbles:true}));
      user.closest('form').innerHTML = '<p>new@example.org <a>Modifier</a></p><input type="password" id="password">';`);
    await wait(550);
    assert.equal(await page.evaluate('document.getElementById("password").value.length'),0);
    assert.equal(await run('return fieldMenu.flowActive()'),false);
  });
});

test('a late login reply cannot overwrite a manually corrected address or submit the form', async () => {
  await withPasswordChoices(async ({run,fixture,set,page}) => {
    fixture.items.push({id:'login',kind:'login',username:'old-alias',password:'example'});
    fixture.fillDelay = 350;
    await set();
    await page.evaluate(`document.body.innerHTML = '<form><input id="identifier" autocomplete="username"><button>Continuer</button></form>';
      window.submitted = false;
      document.querySelector('form').onsubmit = event => { event.preventDefault(); window.submitted = true; };`);
    await run("fieldMenu.fillLogin('identifier',{startFlow:true,forceSubmit:true})");
    await page.evaluate(`const user = document.getElementById('identifier');
      user.value = 'new@example.org';
      user.dispatchEvent(new Event('input',{bubbles:true}));`);
    await wait(750);
    assert.equal(await page.evaluate('document.getElementById("identifier").value'),'new@example.org');
    assert.equal(await page.evaluate('window.submitted'),false);
    assert.equal(await run('return fieldMenu.flowActive()'),false);
  });
});

test('password continuation does not rewrite a selected username or use a conflicting one', async () => {
  await withPasswordChoices(async ({run,fixture,set,page}) => {
    fixture.items.push({id:'login',kind:'login',username:'demo@example.org',password:'example'});
    await set();
    await page.evaluate(`document.body.innerHTML = '<form><input name="userId" autocomplete="username" value="new-alias"><input id="password" type="password"></form>';`);
    await run('return fieldMenu.returnToPassword(false)');
    await wait(550);
    assert.equal(await page.evaluate('document.querySelector("input").value'),'new-alias');
    assert.equal(await page.evaluate('document.getElementById("password").value.length'),0);
    assert.equal(await run('return fieldMenu.flowActive()'),false);
  });
});

test('a fixed account with an edit link blocks a different pending login', async () => {
  await withPasswordChoices(async ({run,fixture,set,page}) => {
    fixture.items.push({id:'login',kind:'login',username:'demo@example.org',password:'example'});
    await set();
    await page.evaluate(`document.body.innerHTML = '<main><div>other-profile <button>Modifier</button></div><form><input id="password" type="password"></form></main>';`);
    await run('return fieldMenu.returnToPassword(false)');
    await wait(550);
    assert.equal(await page.evaluate('document.getElementById("password").value.length'),0);
    assert.equal(await run('return fieldMenu.flowActive()'),false);
  });
});

test('a returned password field on the same path also ends a two-step attempt', async () => {
  const item = {id:'login', kind:'login', username:'demo@example.org', password:'example', has_password:true};
  const fixture = {accounts:[], vaults:[], items:[item], fillDelay:550};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('30-returned-login.html?second-step');
  const run = code => page.inExtension('LocalVault',code,8000);
  try {
    await page.evaluate("document.querySelector('form').onsubmit = event => event.preventDefault()");
    for (let i=0; i<60 && await run('return fieldMenu.badges()')!==2; i++) await wait(35);
    await run('return fieldMenu.returnToPassword(false)');
    await wait(300);
    await page.evaluate("document.querySelector('h1').textContent = 'S’identifier maintenant'");
    const password = () => page.evaluate('document.getElementById("password").value');
    for (let i=0; i<60 && !await password(); i++) await wait(35);
    assert.equal(await password(), item.password);
    assert.equal(await run('return fieldMenu.flowActive()'), true, 'waiting for a possible code');
    await page.evaluate(`document.getElementById('password').value = '';
      document.querySelector('h1').textContent = 'S’identifier à nouveau';`);
    for (let i=0; i<40 && await run('return fieldMenu.flowActive()'); i++) await wait(35);
    assert.equal(await run('return fieldMenu.flowActive()'), false, 'stop even without navigation');
    assert.equal(await password(), '');
    assert.equal(await run('return fieldMenu.notice()'), '');
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('quick sign-in follows the visible challenge when a dashboard hides its login in place', async () => {
  const item = {account_id:'demo', vault_id:'v', id:'login', title:'Example', kind:'login',
    username:'demo@example.org', has_password:true};
  const fixture = {accounts:[{id:'demo',name:'Demo',unlocked:true}], vaults:[{id:'v',name:'Test',account_id:'demo'}], items:[item]};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('29-billing-tabs.html#below');
  const run = code => page.inExtension('LocalVault',code,8000);
  const banner = () => run('return fieldMenu.hasBanner()');
  const expectBanner = async (visible, reason) => {
    for (let i=0; i<50 && (await banner()) !== visible; i++) await wait(35);
    assert.equal(await banner(), visible, reason);
  };
  try {
    await wait(500);
    assert.equal(await banner(), false, 'login below the fold');
    await page.evaluate("document.getElementById('signin').scrollIntoView()");
    await expectBanner(true, 'visible form');
    await run('fieldMenu.expand()');
    await page.evaluate("document.body.classList.add('connected')");
    await expectBanner(false, 'CSS-only tab switch, expanded menu');
    await wait(400);
    assert.equal(await banner(), false);
    await page.evaluate("document.body.classList.remove('connected')");
    await expectBanner(true, 'CSS-only return');
    await page.evaluate(`const panel = document.getElementById('signin');
      panel.style.transition = 'opacity 200ms';
      panel.getBoundingClientRect();
      panel.style.opacity = '0';`);
    await expectBanner(false, 'transparent parent after a fade');
    await page.evaluate("document.getElementById('signin').style.opacity = '1'");
    await expectBanner(true, 'fade in');
    await page.evaluate("document.getElementById('signin').style.transform = 'translateX(120vw)'");
    await expectBanner(false, 'offscreen panel');
    await page.evaluate("document.getElementById('signin').removeAttribute('style')");
    await expectBanner(true, 'visible panel');
    await page.evaluate("document.getElementById('below').style.height = '0'; document.body.style.height = '300vh'; window.scrollTo(0,0)");
    await wait(350);
    await page.evaluate('window.scrollTo(0, innerHeight)');
    await expectBanner(false, 'scrolled past the login');
    await page.evaluate('window.scrollTo(0, 0)');
    await expectBanner(true, 'scrolled back to the login');
    await page.evaluate(`history.replaceState(null, '', '/dashboard/settings?tab=billing');
      document.body.classList.add('connected');`);
    await expectBanner(false, 'dashboard navigation');
    await wait(400);
    assert.equal(await banner(), false);
    await page.evaluate("document.body.classList.remove('connected')");
    await expectBanner(true, 'a visible login inside the dashboard is still allowed');
    assert.deepEqual(await run('return fieldMenu.moveDuringFade()'), [true, true, true],
      'a mid-fade login lookup must not keep the banner over an offscreen panel');
    await page.evaluate("document.getElementById('signin').removeAttribute('style')");
    await expectBanner(true, 'visible again after a mid-fade move');
    await page.evaluate("document.getElementById('signin').hidden = true");
    await expectBanner(false, 'hidden form');
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('a late match cannot reopen quick sign-in after the form is hidden', async () => {
  const fixture = {matchDelay: 650, accounts:[], vaults:[], items:[
    {id:'private', kind:'login', username:'member@example.org', has_password:true},
  ]};
  await control.evaluate("return chrome.storage.session.remove('reads')");
  await control.evaluate("return chrome.storage.local.set({fixture:" + JSON.stringify(fixture)
    + ", mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})");
  const page = await session.open('29-billing-tabs.html?slow');
  const run = code => page.inExtension('LocalVault',code,8000);
  try {
    const started = () => control.evaluate("return chrome.storage.session.get('reads').then(entry => !!entry.reads)");
    for (let i=0; i<80 && !await started(); i++) await wait(35);
    assert.ok(await started(), 'lookup started');
    assert.equal(await run('return fieldMenu.hasBanner()'), false);
    await page.evaluate("document.body.classList.add('connected')");
    await wait(1000);
    assert.equal(await run('return fieldMenu.hasBanner()'), false);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
    await control.evaluate("return chrome.storage.session.remove('reads')");
  }
});

test('quick sign-in leaves a signed-in workspace and never targets a masked API key', async () => {
  const items = ['person', 'other'].map(id => ({
    account_id:'demo', vault_id:'v', id, title:'Example', kind:'login',
    username:id+'@example.org', has_password:true,
  }));
  const fixture = {accounts:[{id:'demo',name:'Demo',unlocked:true}], vaults:[{id:'v',name:'Test',account_id:'demo'}], items};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('22-admin-icon.html');
  const run = code => page.inExtension('LocalVault',code,8000);
  const banner = () => run('return fieldMenu.hasBanner()');
  try {
    await run('fieldMenu.startLogin()');
    for (let i=0; i<80 && !(await banner()); i++) await wait(35);
    assert.ok(await banner());
    await run('fieldMenu.expand()');
    await page.evaluate(`history.replaceState(null, '', '/dashboard/settings?tab=ai');
      document.body.innerHTML = '<nav><button>Se déconnecter</button></nav>' +
        '<button>Se connecter avec un fournisseur</button><form>' +
        '<label><span>Clé API</span><input id="key" type="password" placeholder="sk-ant-…" autocomplete="off"></label>' +
        '<button disabled>Connecter</button></form>';
      document.getElementById('key').focus();`);
    await wait(600);
    assert.equal(await banner(), false);
    assert.equal(await run('return fieldMenu.badges()'), 0);
    assert.equal(await run('return fieldMenu.hasLoginTarget()'), false);
    await run('fieldMenu.tryApiFill()');
    assert.equal(await page.evaluate("return document.getElementById('key').value"), "");
    await page.evaluate(`const key = document.getElementById('key');
      key.value = 'sample';
      key.dispatchEvent(new Event('input',{bubbles:true}));`);
    assert.equal(await run('return fieldMenu.hasSaveCandidate()'), false);
    await page.evaluate(`document.querySelector('nav').remove();`);
    await wait(500);
    assert.equal(await banner(), false);
    await page.evaluate(`document.body.innerHTML = '<a href="/logout">Sign out</a>' +
      '<form><label>Password<input type="password"></label><button>Save</button></form>';`);
    await wait(500);
    assert.equal(await banner(), false);
    await page.evaluate(`document.querySelector('form button').textContent = 'Sign in';`);
    for (let i=0; i<80 && !(await banner()); i++) await wait(35);
    assert.ok(await banner());
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('a detached field with a stale ARIA label does not abort autofill', async () => {
  const page = await session.open('22-admin-icon.html');
  try {
    assert.equal(await page.inExtension('LocalVault', `
      const detached = document.createElement('input');
      detached.type = 'email';
      detached.setAttribute('aria-labelledby', 'former-label');
      return globalThis.LocalVaultFields.describeElement(detached).type;
    `, 8000), 'email');
  } finally {
    await page.close();
  }
});

test('admin hint beats a recent client, field menu owns the viewport and releases the pill', async () => {
  const page = await session.open('22-admin-icon.html');
  const run = code => page.inExtension('LocalVault', code, 8000);
  const origin = await page.evaluate('location.origin');
  const items = Array.from({length:12}, (_,index) => ({
    account_id:'demo', vault_id:'v', id:'user'+index, title:'Portal', kind:'login',
    username:(index === 1 ? 'admin' : 'aaa'+index)+'@example.org', has_password:true, favorite:index === 0,
    urls:[origin + '/admin/login'],
  }));
  const fixture = {accounts:[{id:'demo',name:'Demo',unlocked:true}],
    vaults:[{id:'v',name:'Test',account_id:'demo'}], items, preview:true};
  try {
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
    await page.evaluate(`history.replaceState(null, '', '/admin/login');
      document.querySelector('[name=email]').placeholder='admin@example.org';
      document.querySelector('form').style.cssText='position:fixed;bottom:270px;left:20px;'`);
    await run('fieldMenu.startLogin()');
    for (let i=0; i<80 && !(await run('return fieldMenu.banner() && fieldMenu.addresses().length')); i++) await wait(35);
    assert.equal((await run('return fieldMenu.addresses()'))[0], 'admin@example.org');
    assert.match(await run('return fieldMenu.banner()'), /admin@example.org/);
    const first = await run('return fieldMenu.placement()');
    assert.ok(first.fits && !first.banner && first.inert);
    await page.evaluate(`document.querySelector('form').style.bottom='20px'; window.dispatchEvent(new Event('resize'))`);
    await wait(130);
    const low = await run('return fieldMenu.placement()');
    assert.ok(low.fits && low.above && !low.banner && low.scrolls);
    await page.evaluate(`document.querySelector('form').style.bottom='85vh'; window.dispatchEvent(new Event('resize'))`);
    await wait(130);
    const high = await run('return fieldMenu.placement()');
    assert.ok(high.fits && high.below && !high.banner);
    assert.ok(await run('return fieldMenu.dismissMenu()'));
    assert.ok((await run('return fieldMenu.header()')).height > 0);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('a saved login suggests and fills its separate email only for email prompts', async () => {
  const item = {id:'login', title:'Portal', kind:'login', username:'00123', login_email:'Demo+tag@example.org',
    has_password:true, password:'fixture'};
  const fixture = {accounts:[], vaults:[], items:[item]};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  try {
    for (const [label, expected] of [['Adresse e-mail', item.login_email], ['Identifiant ou e-mail', item.username],
        ['Identifiant', item.username], ['Email', item.login_email]]) {
      const page = await session.open('22-admin-icon.html');
      const run = code => page.inExtension('LocalVault', code, 8000);
      try {
        await page.evaluate(`const form = document.querySelector('form');
          form.onsubmit = event => event.preventDefault();
          const input = form.querySelector('[name=email]');
          input.type = '${label === 'Email' ? 'email' : 'text'}';
          input.id = 'identifier';
          input.insertAdjacentHTML('beforebegin', '<label for="identifier">${label}</label>');
          if ('${label}' === 'Adresse e-mail') {
            form.style.cssText = 'margin:100px auto;width:500px;font:18px system-ui;';
            input.style.cssText = 'display:block;width:100%;margin-top:8px;padding:12px;font:inherit;';
            form.querySelector('button').remove();
            form.querySelector('[name=password]').remove();
          }`);
        await run('fieldMenu.startEmail()');
        for (let i=0; i<60 && !(await run('return fieldMenu.text()')).includes(expected); i++) await wait(35);
        assert.ok((await run('return fieldMenu.text()')).includes(expected), label);
        if (label === 'Email') {
          for (let i=0; i<60 && !await run('return fieldMenu.banner()'); i++) await wait(35);
          assert.ok((await run('return fieldMenu.banner()')).includes(expected));
        }
        await run(label === 'Email' ? "fieldMenu.quickSelect('login')" : 'fieldMenu.clickFirstLogin()');
        for (let i=0; i<60 && !await page.evaluate('document.querySelector("input").value'); i++) await wait(35);
        assert.equal(await page.evaluate('document.querySelector("input").value'), expected, label);
      } finally {
        await page.close();
      }
    }
  } finally {
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('password menu collapses a displayed handle until Show all and resets on account change', async () => {
  await withPasswordChoices(async ({run,fixture,set,page}) => {
    fixture.items = ['sample-one','sample-two'].map(username => ({username,id:username,kind:'login',has_password:true,title:username}));
    await set();
    await page.evaluate(`document.body.innerHTML='<form><p>sample-two<button type=button>Modifier</button></p><input type=password id=new autocomplete=current-password></form>'`);
    await run('fieldMenu.newPassword()');
    for (let attempt=0; attempt<60 && !(await run('return fieldMenu.passwordAccounts()')).length; attempt++) await wait(35);
    assert.deepEqual(await run('return fieldMenu.passwordAccounts()'), ['sample-two']);
    assert.equal((await run('return fieldMenu.passwordAccounts(true)')).length, 2);
    await page.evaluate(`document.querySelector('p').firstChild.nodeValue='sample-one'`);
    await wait(60);
    assert.deepEqual(await run('return fieldMenu.passwordAccounts()'), ['sample-one']);
    assert.equal(await page.evaluate(`return document.querySelector('input').value`), '');
  });
});

test('a handle alone cannot fill an email field and an email login can continue on a password step', async () => {
  await withPasswordChoices(async ({run,fixture,set,page}) => {
    const item = {id:'login',kind:'login',username:'demo-alias',password:'fixture'};
    fixture.items = [item];
    await set();
    await page.evaluate(`document.body.innerHTML='<form><input type="email" name="email" id="address"></form>'`);
    await run("fieldMenu.fillLogin('address')");
    await wait(350);
    assert.equal(await page.evaluate('document.getElementById("address").value'), '');
    item.login_email = 'demo@example.org';
    await set();
    await page.evaluate(`document.body.innerHTML='<form><p>demo@example.org</p><input type="password" id="password"></form>'`);
    await run('return fieldMenu.returnToPassword(false)');
    for (let i=0; i<60 && !await page.evaluate('document.getElementById("password").value'); i++) await wait(35);
    assert.equal(await page.evaluate('document.getElementById("password").value'), item.password);
  });
});

test('login autofill avoids premature password validation while the site updates its model', async () => {
  const item = {id:'login',kind:'login',username:'demo@example.org',password:'ExampleOnly!123',has_password:true};
  const fixture = {accounts:[], vaults:[], items:[item]};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('22-admin-icon.html');
  const run = code => page.inExtension('LocalVault',code,8000);
  try {
    await page.evaluate(`const password = document.querySelector('[name=password]');
      const form = password.form;
      form.onsubmit = event => event.preventDefault();
      window.passwordEvents = [];
      let model = '';
      for (const type of ['focus','focusin','input','change','blur','focusout']) {
        password.addEventListener(type, () => window.passwordEvents.push(type));
      }
      password.addEventListener('input', () => queueMicrotask(() => { model = password.value; }));
      password.addEventListener('blur', () => {
        password.setAttribute('aria-invalid', String(!model || model !== password.value));
      });`);
    await page.focus('[name=email]');
    await waitForCodeBanner(run,true);
    await run("fieldMenu.quickSelect('login')");
    for (let i=0; i<60 && !await page.evaluate('window.passwordEvents.includes("change")'); i++) await wait(35);
    const invalid = () => page.evaluate('document.querySelector("[name=password]").getAttribute("aria-invalid")');
    assert.deepEqual(await page.evaluate('Array.from(document.querySelectorAll("input"), el => el.value)'), [item.username,item.password]);
    assert.equal(await invalid(), null);
    assert.deepEqual(await page.evaluate('window.passwordEvents'), ['input','change']);
    assert.equal(await page.evaluate('document.activeElement.name'), 'email');
    await page.focus('[name=password]');
    await page.focus('[name=email]');
    assert.equal(await invalid(), 'false');
    await page.evaluate(`const field = document.querySelector('[name=password]');
      field.value = '';
      field.dispatchEvent(new Event('input',{bubbles:true}));`);
    await page.focus('[name=password]');
    await page.focus('[name=email]');
    assert.equal(await invalid(), 'true', 'the site can still report a real error');
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('selected login collapses immediately and stays closed when the site refocuses filled fields', async () => {
  const item = {id:'login', kind:'login', username:'demo@example.org', password:'fixture', has_password:true};
  const fixture = {accounts:[], vaults:[], items:[item], fillDelay:600};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('22-admin-icon.html');
  const run = code => page.inExtension('LocalVault', code, 8000);
  const waitForMenu = async () => {
    for (let i=0; i<60 && !(await run('return fieldMenu.text()')).includes(item.username); i++) await wait(35);
    assert.match(await run('return fieldMenu.text()'), /demo@example.org/);
  };
  try {
    await page.evaluate(`document.querySelector('form').onsubmit = event => event.preventDefault();
      document.querySelector('[name=password]').addEventListener('input', event => {
        requestAnimationFrame(() => event.target.focus());
      }, {once:true});`);
    for (let i=0; i<60 && await run('return fieldMenu.badges()')!==2; i++) await wait(35);
    await page.focus('[name=email]');
    await waitForMenu();
    const afterChoice = await run('fieldMenu.clickFirstLogin(); return fieldMenu.menuState()');
    for (let i=0; i<60 && !await page.evaluate('document.activeElement.name === "password"'); i++) await wait(35);
    assert.equal(await page.evaluate('document.activeElement.name'), 'password');
    assert.deepEqual(await page.evaluate('Array.from(document.querySelectorAll("input"), el => el.value)'), [item.username,item.password]);
    await wait(450);
    assert.deepEqual(await run('return fieldMenu.menuState()'), [false,'false','false']);
    assert.deepEqual(afterChoice, [false,'false','false']);
    assert.equal(await run('return fieldMenu.badges()'), 2);
    assert.equal(await run('return fieldMenu.enterConsumed()'), false);
    await page.focus('[name=email]');
    await wait(250);
    assert.equal(await run('return fieldMenu.text()'), '');
    await run('fieldMenu.startEmail()');
    await waitForMenu();
    // The first fill already populated the field. Observe the second input before
    // clearing it, otherwise a late reply can refill it and close the new menu.
    await page.evaluate(`document.querySelector('[name=password]').addEventListener('input', () => {
      window.secondFillDone = true;
    }, {once:true})`);
    assert.equal(await run('return fieldMenu.enterConsumed()'), true);
    assert.equal(await run('return fieldMenu.text()'), '');
    for (let i=0; i<60 && !await page.evaluate('window.secondFillDone === true'); i++) await wait(35);
    assert.equal(await page.evaluate('window.secondFillDone === true'), true);
    assert.equal(await page.evaluate('document.querySelector("[name=password]").value'), item.password);
    await page.evaluate('document.querySelector("[name=password]").value = ""');
    await page.focus('[name=password]');
    await waitForMenu();
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('manual password entry cancels pending and visible suggestions, keeping the badge usable', async () => {
  const item = {id:'login',kind:'login',username:'demo@example.org',has_password:true};
  const fixture = {accounts:[], vaults:[], items:[item], matchDelay:300};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('22-admin-icon.html');
  const run = code => page.inExtension('LocalVault', code, 8000);
  const assertClosed = async () => {
    assert.deepEqual(await run('return fieldMenu.menuState()'), [false,'false','false']);
    assert.equal(await run('return fieldMenu.badges()'), 2);
    assert.equal(await run('return fieldMenu.enterConsumed()'), false);
  };
  const assertOpen = async () => {
    for (let i=0; i<60 && !(await run('return fieldMenu.text()')).includes(item.username); i++) await wait(35);
    assert.match(await run('return fieldMenu.text()'), /demo@example.org/);
  };
  try {
    for (let i=0; i<60 && await run('return fieldMenu.badges()')!==2; i++) await wait(35);
    await page.focus('[name=password]');
    await page.evaluate(`const field = document.querySelector('[name=password]');
      field.value = 'manual';
      field.dispatchEvent(new InputEvent('input',{bubbles:true,inputType:'insertText'}));`);
    await wait(500);
    await assertClosed();
    await page.evaluate("document.querySelector('[name=password]').blur()");
    await page.focus('[name=password]');
    await wait(400);
    await assertClosed();
    await run('fieldMenu.startLogin()');
    await assertOpen();
    await page.evaluate(`const field = document.querySelector('[name=password]');
      field.type = 'text';
      field.value = 'replacement';
      field.dispatchEvent(new InputEvent('input',{bubbles:true,inputType:'insertFromPaste'}));`);
    await assertClosed();
    assert.equal(await page.evaluate("document.querySelector('[name=password]').value === 'replacement'"), true);
    await page.evaluate(`const field = document.querySelector('[name=password]');
      field.blur(); field.type = 'password'; field.value = '';`);
    await page.focus('[name=password]');
    await assertOpen();
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('admin quick sign-in keeps every site login under a prefilled editable address', async () => {
  const page = await session.open('22-admin-icon.html?quick-fr');
  const run = code => page.inExtension('LocalVault', code, 8000);
  const formValues = () => page.evaluate("return [...document.querySelectorAll('input')].map(e=>e.value)");
  const waitForAdmin = async () => {
    for (let i=0; i<80; i++) {
      if ((await run('return fieldMenu.banner()')).includes('admin@example.org')) return;
      await wait(35);
    }
    assert.fail('Administrator did not appear');
  };
  const origin = await page.evaluate('location.origin');
  const siteItems = ['member', 'admin', 'billing', 'partner', 'team', 'qa', 'demo'].map(id => ({
    id, account_id:'demo', vault_id:'v', title:'Portal', kind:'login', username:id+'@example.org',
    urls:[origin + (id === 'admin' ? '/admin/login' : '/login')], favorite:id === 'member', has_password:true,
    password:'fixture-'+id,
  }));
  const items = [...siteItems, {...siteItems[0], id:'other', username:'unrelated@example.net'}];
  const fixture = {accounts:[{id:'demo',name:'Demo',unlocked:true}], vaults:[{id:'v',name:'Test',account_id:'demo'}],
    siteItems, items, preview:true, fillDelay:150};
  try {
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
    await page.evaluate(`history.replaceState(null, '', '/admin/login?quick-fr');
      const email = document.querySelector('[name=email]');
      email.value = email.placeholder = 'admin@example.org';
      document.querySelector('form').addEventListener('submit', event => event.preventDefault());`);
    await run('fieldMenu.startLogin()');
    await waitForAdmin();
    await run('fieldMenu.dismissMenu()');
    const header = await run('return fieldMenu.header()');
    assert.match(header.text, /admin@example.org/);
    assert.match(await run('return fieldMenu.banner()'), /Autres identifiants \(6\) ▾/);
    await run('fieldMenu.expand()');
    assert.deepEqual(await run('return fieldMenu.header()'), header);
    const all = await run('return fieldMenu.quickAddresses()');
    assert.equal(all[0], 'admin@example.org');
    assert.deepEqual(all.sort(), siteItems.map(item => item.username).sort());
    assert.doesNotMatch(await run('return fieldMenu.banner()'), /unrelated/);
    assert.deepEqual(await formValues(), ['admin@example.org','']);
    // A site may turn the form into a fixed-account challenge while the host responds.
    await run('fieldMenu.quickSelect("billing"); document.querySelector("[name=email]").readOnly = true;');
    await wait(350);
    assert.deepEqual(await formValues(), ['admin@example.org','']);
    await waitForAdmin();
    assert.doesNotMatch(await run('return fieldMenu.banner()'), /billing@example.org|Autres identifiants/);
    await page.evaluate(`const email = document.querySelector('[name=email]');
      email.type = 'text';
      email.name = 'account';`);
    await run('fieldMenu.startLogin()');
    await wait(400);
    await waitForAdmin();
    assert.doesNotMatch(await run('return fieldMenu.banner()'), /Autres identifiants/);
    await page.evaluate(`const email = document.querySelector('[name=account]');
      email.name = 'email';
      email.type = 'email';
      email.readOnly = false;
      email.addEventListener('input', () => { email.value = 'admin@example.org'; }, {once:true});`);
    await run('fieldMenu.startLogin()');
    await waitForAdmin();
    await run('fieldMenu.quickSelect("billing")');
    await wait(350);
    assert.deepEqual(await formValues(), ['admin@example.org','']);
    await waitForAdmin();
    assert.match((await run('return fieldMenu.header()')).text, /admin@example.org/);
    await run('fieldMenu.quickSelect("billing")');
    for (let i=0; i<80 && !await page.evaluate("return !!document.querySelector('[name=password]').value"); i++) await wait(35);
    assert.deepEqual(await formValues(), ['billing@example.org','fixture-billing']);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('admin hint yields to typing before lookup, offscreen menu ignores Enter', async () => {
  const page = await session.open('22-admin-icon.html');
  const run = code => page.inExtension('LocalVault', code, 8000);
  const fixture = {matchDelay: 500, accounts:[], vaults:[], items:['admin','member'].map(id => ({
    id, kind:'login', username:id+'@example.org', has_password:true,
  }))};
  try {
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)},mode:'open',lv_browser_enrolled:true,lv_browser_locked:false})`);
    await page.evaluate(`history.replaceState(null, '', '/admin/login');
      document.querySelector('[name=email]').placeholder='admin@example.org';`);
    await run('fieldMenu.startEmail()');
    await page.evaluate(`const email=document.querySelector('[name=email]');
      email.value='member@example.org'; email.dispatchEvent(new Event('input',{bubbles:true}));`);
    for (let i=0; i<80 && !(await run('return fieldMenu.addresses().length')); i++) await wait(35);
    assert.equal((await run('return fieldMenu.addresses()'))[0], 'member@example.org');
    // The form can move in the same frame as the key press, before layout observers run.
    assert.equal(await run(`document.querySelector('form').style.cssText='position:fixed;top:150vh';
      return fieldMenu.enterConsumed()`), false);
    await run('fieldMenu.startEmail()');
    await wait(650);
    assert.equal(await run('return fieldMenu.enterConsumed()'), false);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('admin page puts the administrator first in both menus and keeps service logins searchable', async () => {
  const items = [
    ['Member', 'aaa'], ['Portal', 'admin'], ['Review · MCP · test', 'mcp-review'],
    ['API key', 'api'], ['Clé API', 'service'], ['Access token', 'token'], ['Example API', 'member'],
  ].map(([title,user],index) => ({
    account_id:'demo', vault_id:'v', id:'user'+index, title, kind:'login',
    username:user+'@example.org', has_password:true, favorite:index === 0,
  }));
  const fixture = {accounts:[{id:'demo',name:'Demo',unlocked:true}],
    vaults:[{id:'v',name:'Test',account_id:'demo'}], items, preview:true};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('22-admin-icon.html');
  const run = code => page.inExtension('LocalVault', code, 8000);
  try {
    const check = await control.evaluate("return chrome.runtime.sendMessage({cmd:'matches',url:'https://portal.example.org',saveCheckUsername:'MCP-review@example.org'})");
    assert.equal(check.excludedLoginExists, true);
    assert.deepEqual(check.matches.map(item => item.id).sort(), ['user0','user1','user6']);
    await page.evaluate("history.replaceState(null, '', '/admin/login')");
    await run('fieldMenu.startLogin()');
    for (let i=0; i<80 && !(await run('return fieldMenu.banner()')).includes('admin@example.org'); i++) await wait(35);
    assert.match(await run('return fieldMenu.banner()'), /admin@example.org/);
    assert.deepEqual(await run('return fieldMenu.addresses()'), ['admin@example.org','aaa@example.org','member@example.org']);
    await run('fieldMenu.expand()');
    assert.doesNotMatch(await run('return fieldMenu.banner()'), /MCP|API key|Clé API|Access token/);
    await open('open');
    await until("view.document.querySelector('.row-sub')?.textContent === 'admin@example.org'");
    assert.equal(await popup("view.document.querySelectorAll('.list-row').length"), 3);
    await popup(`(() => {
      const input = view.document.querySelector('.search-input');
      input.value = 'mcp-review';
      input.dispatchEvent(new view.Event('input'));
    })()`);
    await until("view.document.querySelector('.row-title')?.textContent.includes('MCP')");
  } finally {
    await popup('view.close()');
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

test('global search is immediate from site suggestions and all items, even across a filter switch', async () => {
  const site = {id:'here', account_id:'demo', vault_id:'v', kind:'login', title:'Site', username:'here@example.org'};
  const other = {...site, id:'other', vault_id:'second', title:'Elsewhere', username:'rare@example.net'};
  const fixture = {accounts:[{id:'demo',name:'Demo',unlocked:true}],
    vaults:[{id:'v',name:'Test',account_id:'demo'},{id:'second',name:'Other',account_id:'demo'}],
    items:[site,other], siteItems:[site], globalSearch:true, preview:true};
  const page = await session.open('22-admin-icon.html');
  const type = value => popup(`(() => {
    const input = view.document.querySelector(".search-input");
    input.focus();
    input.value = ${JSON.stringify(value)};
    input.dispatchEvent(new view.Event("input"));
    return Array.from(view.document.querySelectorAll(".row-title"), row=>row.textContent);
  })()`);
  const rows = () => popup("Array.from(view.document.querySelectorAll('.row-title'), row=>row.textContent)");
  try {
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}})`);
    await open('open');
    await until("view.document.querySelector('.filter-trigger-label')?.textContent === 'Suggestions' && view.document.querySelector('.row-title')");
    await until("view.document.querySelector('.row-title')?.textContent === 'Site' && view.document.querySelector('.detail-avatar')");
    // Site logins can render before the catalog arrives. At cold start, switch
    // views immediately and apply the pending query when the catalog is ready.
    const initialRows = await type('rare');
    assert.ok(await popup("!!view.document.querySelector('.list-scroll progress, .row-title')"));
    assert.ok(initialRows.every(title => title === 'Elsewhere'));
    assert.equal(await popup("view.document.querySelector('.filter-trigger-label').textContent"), 'Tous les éléments');
    await until("view.getVaultById('second') && view.document.querySelector('.row-title')?.textContent === 'Elsewhere'");
    assert.deepEqual(await type(''), ['Site']);
    assert.equal(await popup("view.document.querySelector('.filter-trigger-label').textContent"), 'Suggestions');
    // Once loaded the matching row must appear in the same input event.
    assert.deepEqual(await type('rare'), ['Elsewhere']);
    await popup("view.document.querySelector('.filter-trigger').click()");
    await popup("Array.from(view.document.querySelectorAll('.filter-option')).find(node=>node.textContent.includes('Tous les éléments')).click()");
    assert.equal(await popup("view.document.querySelector('.search-input').value"),'rare');
    assert.deepEqual(await rows(), ['Elsewhere']);
    await wait(180);
    assert.deepEqual(await type('here@'), ['Site']);
    await wait(750);
    assert.deepEqual(await rows(), ['Site']);
    assert.deepEqual((await type('')).sort(), ['Elsewhere','Site']);
    assert.deepEqual(await type('rare'), ['Elsewhere']);
    assert.deepEqual(await type('nomatch'), []);
    assert.deepEqual((await type('')).sort(), ['Elsewhere','Site']);
    await wait(500);
    assert.deepEqual((await rows()).sort(), ['Elsewhere','Site']);
    assert.deepEqual(await type('rare'), ['Elsewhere']);
    await popup("view.document.querySelector('.filter-trigger').click()");
    await popup("Array.from(view.document.querySelectorAll('.filter-option')).find(node=>node.textContent.includes('Favoris')).click()");
    assert.equal(await popup("view.document.querySelector('.search-input').value"),'');
    assert.deepEqual(await rows(), []);
    assert.deepEqual(await type('rare'), ['Elsewhere']);
    await until("view.document.querySelector('#right-pane')?.textContent.includes('Elsewhere')");
    const click = selector => popup(`view.document.querySelector('${selector}').click()`);
    await click('.brand-btn');
    await click('.drawer-edit-btn');
    await popup("Array.from(view.document.querySelectorAll('.drawer-vault-row')).find(row=>row.textContent.includes('Other')).querySelector('input').click()");
    await click('.drawer-save-btn');
    await until("view.document.querySelector('.search-input').value === '' && !view.document.querySelector('.drawer-save-btn')");
    assert.deepEqual(await type('rare'), []);
    await wait(750);
    assert.deepEqual(await rows(), []);
    assert.equal(await popup("view.document.querySelector('#right-pane').textContent.includes('Elsewhere')"),false);
  } finally {
    await popup("view.close()");
    await page.close();
    await control.evaluate("return chrome.storage.local.remove(['fixture','lv_prefs'])");
  }
});

test('other email addresses are scoped, deduplicated and only fill the selected field', async () => {
  const account = {id:'demo',name:'Demo',unlocked:true};
  const login = {account_id:'demo',vault_id:'v',kind:'login',title:'Private service',username:'demo@example.org',id:'site'};
  const fixture = {accounts:[account],vaults:[{id:'v',name:'Test',account_id:'demo'}],siteItems:[login],
    profiles:[{id:'person',kind:'identity',vault_id:'v',subtitle:'Example · Demo@example.org'}],
    items:[login, {...login,id:'other',username:'other@example.net'},
      ...[{archived:true},{deleted:true},{autofill_only:true},{vault_id:'excluded'},{kind:'card'}]
        .map((extra,i)=>({...login,id:'skip'+i,username:'skip'+i+'@example.org',...extra}))]};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open',
    lv_browser_enrolled:true,lv_browser_locked:false,lv_prefs:{enabledVaultIds:['v']}})`);
  const page = await session.open('24-email-confirmation.html');
  const run = code => page.inExtension('LocalVault',code,8000);
  try {
    await page.evaluate(`document.body.innerHTML='<form><label>Email address<input type=email id=contact></label><input type=password id=password value=unchanged><input type=email id=second></form>';
      window.submitted = false;
      document.querySelector("form").onsubmit=e=>{e.preventDefault();window.submitted=true;};`);
    await page.focus("#contact");
    for (let i=0;i<80 && !await run("return fieldMenu.hasMoreEmails()");i++) await wait(25);
    assert.ok(await run("return fieldMenu.hasMoreEmails()"));
    await run("fieldMenu.moreEmails()");
    for (let i=0;i<80 && !(await run("return fieldMenu.text()")).includes("other@example.net");i++) await wait(25);
    assert.deepEqual(await run("return fieldMenu.filterEmails('')"),['Demo@example.org','other@example.net']);
    assert.doesNotMatch(await run("return fieldMenu.text()"), /Private service|skip/);
    assert.deepEqual(await run("return fieldMenu.filterEmails('OTHER')"),['other@example.net']);
    await run("fieldMenu.choose()");
    for (let i=0;i<80 && !await page.evaluate("return document.getElementById('contact').value");i++) await wait(25);
    assert.deepEqual(await page.evaluate("return [...document.querySelectorAll('input')].map(el=>el.value)"),['other@example.net','unchanged','']);
    assert.equal(await page.evaluate('return window.submitted'),false);
    await run("fieldMenu.password()");
    await wait(250);
    assert.equal(await run("return fieldMenu.hasMoreEmails()"),false);
    await page.focus("#second");
    for (let i=0;i<80 && !await run("return fieldMenu.hasMoreEmails()");i++) await wait(25);
    assert.ok(await run("return fieldMenu.hasMoreEmails()"));
    await run("fieldMenu.moreEmails()");
    for (let i=0;i<80 && !(await run("return fieldMenu.text()")).includes("other@example.net");i++) await wait(25);
    assert.match(await run("return fieldMenu.text()"), /other@example.net/);
    await control.evaluate("return chrome.storage.local.set({lv_browser_locked:true})");
    for (let i=0;i<80 && await run("return fieldMenu.text()");i++) await wait(25);
    assert.equal(await run("return fieldMenu.text()"),'');
    assert.equal(await page.evaluate("return document.getElementById('second').value"),'');
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove(['fixture','lv_prefs','lv_browser_locked'])");
  }
});

test('a mixed phone or email prompt uses the identity email even in telephone mode', async () => {
  await withPasswordChoices(async ({run,fixture,set,page,values}) => {
    fixture.items[0].custom_fields = [
      {name:'E-mail',kind:'email',value:'guest@example.org'},
      {name:'Prénom',kind:'text',value:'Camille'},
      {name:'Téléphone',kind:'phone',value:'0612345678'}];
    await set();
    for (const [label, expected] of [['Numéro de téléphone ou adresse e-mail','guest@example.org'],
      ['Email or phone number','guest@example.org'], ['Numéro de téléphone','0612345678']]) {
      await page.evaluate(`document.body.innerHTML='<form><label>${label}<input type=tel autocomplete=tel id=contact></label><input autocomplete=given-name></form>'`);
      await run("fieldMenu.fillProfile('contact')");
      for (let attempt=0; attempt<60 && !(await values())[0]; attempt++) await wait(35);
      assert.deepEqual(await values(), [expected,'Camille']);
    }
  });
});

test('identity and login fill the email confirmation, never a separate contact', async () => {
  const identity = {account_id:'demo', vault_id:'v', id:'profile', title:'Example', kind:'identity',
    username:'demo@example.org', custom_fields:[{name:'Prénom', value:'Camille'}]};
  const login = {...identity, id:'login', kind:'login', username:'login@example.org'};
  const fixture = {accounts:[{id:'demo', name:'Demo', unlocked:true}], preview:true,
    vaults:[{id:'v', name:'Test', account_id:'demo'}], items:[identity, login]};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open('24-email-confirmation.html');
  const run = code => page.inExtension('LocalVault', code, 8000);
  const values = () => page.evaluate("return [...document.querySelectorAll('input[type=email]')].map(el => el.value)");
  async function check(expected) {
    for (let i=0; i<60; i++) {
      if (JSON.stringify(await values()) === JSON.stringify(expected)) return;
      await wait(35);
    }
    assert.deepEqual(await values(), expected);
  }
  try {
    await run("fieldMenu.fillProfile('first')");
    await check(['demo@example.org','demo@example.org','','']);
    await run("fieldMenu.fillLogin('address2')");
    await check(['login@example.org','login@example.org','','']);
    await run("fieldMenu.fillProfile('contact')");
    await check(['login@example.org','login@example.org','demo@example.org','']);
    await run("document.getElementById('address2').readOnly = true; fieldMenu.fillProfile('address')");
    await check(['demo@example.org','login@example.org','demo@example.org','']);
    await run(`document.getElementById('address2').readOnly = false;
      document.querySelector('[for=address2]').textContent = 'Adresse e-mail de secours';
      document.getElementById('address2').value = 'other@example.org';
      fieldMenu.fillLogin('address')`);
    await check(['login@example.org','other@example.org','demo@example.org','']);
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
  }
});

async function withSavePopup(testBody, initial = '22-admin-icon.html') {
  const fixture = {
    creation:true,
    accounts: [{id:'one',name:'Demo',unlocked:true},{id:'two',name:'Studio',unlocked:true}],
    vaults: [
      {id:'p', name:'Personal', kind:'personal', account_id:'one', account_name:'Demo'},
      {id:'b', name:'Team', kind:'shared', account_id:'two', account_name:'Studio', icon:'fluent:rocket'},
      {id:'r', name:'Read only', role:'readonly', account_id:'one', account_name:'Demo'},
      {id:'a', name:'Team', kind:'shared', account_id:'one', account_name:'Demo'},
      {id:'f', name:'Fill only', autofill_only:true, account_id:'two', account_name:'Studio'},
    ], items: [],
  };
  await popup('view.close()');
  await control.evaluate('return chrome.storage.session.clear()');
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false})`);
  const page = await session.open(initial);
  const run = code => page.inExtension('LocalVault', code, 8000);
  const root = 'view.document.querySelector("#save-view")?.shadowRoot';
  const trigger = root + '.querySelector("button[aria-haspopup]")';
  const click = label => popup(`Array.from(${root}.querySelectorAll('button')).find(b => b.textContent===${JSON.stringify(label)}).click()`);
  const saved = async () => {
    let saved;
    for (let i=0; i<80 && !saved; i++) {
      saved = await control.evaluate("return chrome.storage.session.get('savedTest').then(x=>x.savedTest || null)");
      if (!saved) await wait(25);
    }
    return saved;
  };
  try {
    await testBody({page, run, root, trigger, click, saved, fixture});
  } finally {
    await popup('view.close()');
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
    await control.evaluate('return chrome.storage.session.clear()');
  }
}

async function submitTestLogin(run) {
  await run(`const form = document.querySelector('form');
    form.onsubmit = event => event.preventDefault();
    form.elements.email.value = 'member@example.org';
    form.elements.password.value = 'Test-Entry';
    form.requestSubmit();`);
}

async function expectPendingSave(expected) {
  for (let attempt = 0; attempt < 75; attempt++) {
    const pending = await control.evaluate("return chrome.storage.session.get('pendingSave').then(value => !!value.pendingSave)");
    if (pending === expected) return;
    await wait(40);
  }
  assert.fail(expected ? 'Submission not captured' : 'Unexpected pending save');
}

test('Google password save isolates tabs, frames, requests and stale dismissals', async () => {
  const source = readFileSync(new URL('../chrome-extension/background.js', import.meta.url), 'utf8');
  const storage = {};
  const session = {
    get: async () => structuredClone(storage),
    set: async entries => Object.assign(storage, structuredClone(entries)),
    remove: async key => { delete storage[key]; },
  };
  let locked = false;
  const worker = {URL, chrome:{storage:{session},runtime:{getURL:name => 'chrome-extension://test/' + name}},
    evaluateBrowserAutoLock:async () => locked, tabDraftUsernames:new Map(),
    baseHost:url => new URL(url).hostname, PENDING_SAVE_TTL_MS:180000};
  runInNewContext(source.slice(source.indexOf('let pendingQueue ='), source.indexOf('// Card values never travel')), worker);
  const sender = (id, url) => ({url, origin:new URL(url).origin, frameId:0, tab:{id,url}});
  const start = sender(1, 'https://accounts.google.com/password');
  const check = sender(1, 'https://myaccount.google.com/security-checkup');
  const request = {cmd:'get-pending-save',forPrompt:true};
  const submission = {cmd:'save-candidate', password:'Test-Entry', submitted:true, pendingId:'first'};
  await worker.pendingForTab(submission, start);
  for (const blocked of [sender(2, check.url), {...check,frameId:2}, sender(1, 'http://myaccount.google.com/security'),
    sender(1, 'https://myaccount.google.com/settings'), {...check,tab:start.tab}]) {
    assert.equal((await worker.pendingForTab(request, blocked)).pending, null);
  }
  assert.equal((await worker.pendingForTab({cmd:'get-pending-save'},check)).pending,null);
  await worker.pendingForTab({...submission,pendingId:'next'},start);
  await worker.pendingForTab({cmd:'clear-pending-save',pendingId:'first'},check);
  const {pending} = await worker.pendingForTab(request,check);
  assert.equal(pending.pendingId,'next');
  assert.equal('password' in pending,false);
  locked = true;
  assert.equal((await worker.pendingForTab(request,check)).pending,null);
  locked = false;
  await worker.pendingForTab({...submission,inferred:true},start);
  assert.ok((await worker.pendingForTab(request,check)).pending.expiresAt > 0);
  await worker.pendingForTab(submission,sender(2,'https://example.org/signin'));
  await worker.forgetPending(1);
  assert.equal((await worker.pendingForTab(request,check)).pending,null);
  assert.ok(storage.pendingSave[2].expiresAt > 0);
});

test('Google password save follows security check and mail without giving either document the secret', async () => {
  await withSavePopup(async ({run, trigger, click, saved}) => {
    await submitTestLogin(run);
    await expectPendingSave(true);
    await control.evaluate(`return chrome.storage.session.get('pendingSave').then(({pendingSave}) => {
      const entry = Object.values(pendingSave)[0];
      if (entry.expiresAt !== null) throw new Error('Pending submission would expire');
      entry.vaultId = 'b';
      return chrome.storage.session.set({pendingSave});
    })`);
    await run("setTimeout(() => location.replace('?lv-check'), 10)");
    await until(trigger);
    assert.equal(await run('return fieldMenu.hasRedactedOffer()'), true);
    assert.match(await popup(trigger+'.textContent'), /Studio/);
    await popup('view.close()');
    await wait(180);
    assert.equal(await run('return fieldMenu.hasInlineSave()'), true);
    await run("setTimeout(() => location.replace('?lv-mail'), 10)");
    await until(trigger);
    assert.equal(await run('return fieldMenu.hasRedactedOffer()'), true);
    await click('Enregistrer');
    await expectPendingSave(false);
    assert.deepEqual(await saved(), {vault:'b',password:'Test-Entry'});
    assert.equal(await control.evaluate("return chrome.storage.session.get('savedOrigin').then(s=>s.savedOrigin)"),
      'https://accounts.google.com');
  }, '22-admin-icon.html?lv-start');
});

test('Google password save restores an already visible update and keeps the selected account', async () => {
  await withSavePopup(async ({run, root, click, saved, fixture}) => {
    await setupLoginHistory(fixture, [{password:'Outdated'}, {password:'Test-Entry',username:'other@example.org'}]);
    await submitTestLogin(run);
    await until(root + '?.textContent.includes("Mettre à jour")');
    await run("setTimeout(() => location.replace('?lv-check'), 10)");
    for (let attempt=0; attempt<80; attempt++) {
      await wait(40);
      if (await run('return fieldMenu.hasRedactedOffer()').catch(() => false)) break;
    }
    assert.equal(await run('return fieldMenu.hasRedactedOffer()'), true);
    await until(root + '?.textContent.includes("Mettre à jour")');
    await click('Mettre à jour');
    await expectPendingSave(false);
    assert.deepEqual(await saved(), {vault:'p',password:'Test-Entry'});
    assert.equal(await control.evaluate("return chrome.storage.session.get('savedItem').then(s=>s.savedItem)"), 'login-0');
  }, '22-admin-icon.html?lv-start');
});

test('Google password save keeps the draft timeout when leaving without submitting', async () => {
  await withSavePopup(async ({run, trigger}) => {
    await run("fieldMenu.generate('Draft-Only')");
    await until(trigger);
    await run("setTimeout(() => location.replace('?lv-other'), 10)");
    await wait(550);
    const limited = await control.evaluate(`return chrome.storage.session.get('pendingSave').then(({pendingSave}) => {
      const entry = Object.values(pendingSave)[0];
      return entry.submitted && entry.expiresAt > Date.now();
    })`);
    assert.equal(limited, true);
  }, '22-admin-icon.html?lv-start');
});

test('Google password save excludes lookalikes and stays dismissed on the next page', async () => {
  await withSavePopup(async ({run, trigger, click}) => {
    await submitTestLogin(run);
    await expectPendingSave(true);
    await run("setTimeout(() => location.replace('?lv-other'), 10)");
    await wait(750);
    assert.equal(await popup('true'), null);
    assert.equal(await run('return fieldMenu.hasInlineSave()'), false);
    await expectPendingSave(true);
    await run("setTimeout(() => location.replace('?lv-check'), 10)");
    await until(trigger);
    await click('×');
    await expectPendingSave(false);
    await run("setTimeout(() => location.replace('?lv-mail'), 10)");
    await wait(700);
    assert.equal(await popup('true'), null);
    assert.equal(await run('return fieldMenu.hasInlineSave()'), false);
  }, '22-admin-icon.html?lv-start');
});

test('save popup discards rejected submissions after navigation', async () => {
  await withSavePopup(async ({run}) => {
    await submitTestLogin(run);
    await expectPendingSave(true);
    await run("setTimeout(() => location.replace('33-rejected-login.html'), 10)");
    await expectPendingSave(false);
    assert.equal(await popup('!!view.document.querySelector("#save-view")'), null);
  });
});

test('save popup closes on a delayed password rejection', async () => {
  await withSavePopup(async ({run, trigger}) => {
    await submitTestLogin(run);
    await until(trigger);
    await wait(1250);
    await expectPendingSave(true);
    await until(trigger);
    await run(`document.querySelector('[name=password]').setAttribute('aria-invalid', 'true')`);
    await expectPendingSave(false);
    for (let attempt = 0; attempt < 50 && await popup('true'); attempt++) await wait(30);
    assert.equal(await popup('true'), null);
  });
});

test('save popup catches a rejection mounted late and revealed by a CSS change', async () => {
  await withSavePopup(async ({run, trigger}) => {
    await submitTestLogin(run);
    await run("document.querySelector('form').remove()");
    await until(trigger);
    await run(`document.body.insertAdjacentHTML('beforeend',
      '<form style="display:none"><p role="alert">Incorrect password</p></form>')`);
    await wait(100);
    await expectPendingSave(true);
    await run("document.querySelector('form').style.display = 'block'");
    await expectPendingSave(false);
    for (let attempt = 0; attempt < 50 && await popup('true'); attempt++) await wait(30);
    assert.equal(await popup('true'), null);
  });
});

async function setupLoginHistory(fixture, items, preview = true) {
  fixture.preview = preview;
  fixture.lockedAccounts = ['Studio'];
  fixture.items = items.map((item, index) => ({
    account_id:'one', vault_id:'p', id:'login-' + index, kind:'login', title:'Site',
    username:'member@example.org', has_password:true, ...item,
  }));
  fixture.siteItems = fixture.items.map(({password, custom_fields, ...summary}) => summary);
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}})`);
}

test('save popup stays silent for an imported login among duplicate addresses and a locked account', async () => {
  await withSavePopup(async ({run, fixture}) => {
    await setupLoginHistory(fixture, [
      {password:'Outdated'},
      {password:'', username:'Member@example.org', custom_fields:[
        {kind:'password', name:'Token', section:'Formulaire web', value:'Other'},
        {kind:'password', name:'session_key_field', section:'Formulaire web', value:'Test-Entry'},
      ]},
    ]);
    await submitTestLogin(run);
    await expectPendingSave(true);
    await expectPendingSave(false);
    assert.equal(await popup('true'), null);
    assert.equal(await run('return fieldMenu.hasInlineSave()'), false);
  });
});

test('save popup recognizes an existing password retyped on a reset without an email field', async () => {
  await withSavePopup(async ({run, fixture}) => {
    await setupLoginHistory(fixture, [
      {password:'Outdated'},
      {password:'Test-Entry'},
    ]);
    await run(`const form = document.querySelector('form');
      form.onsubmit = event => event.preventDefault();
      form.elements.email.remove();
      form.elements.password.autocomplete = 'new-password';
      form.elements.password.value = 'Test-Entry';
      form.requestSubmit();`);
    await expectPendingSave(true);
    await expectPendingSave(false);
    assert.equal(await popup('true'), null);
    assert.equal(await run('return fieldMenu.hasInlineSave()'), false);
  });
});

test('a separate login email identifies the existing entry for password saves', async () => {
  await withSavePopup(async ({run, fixture, root, click, saved}) => {
    const item = {username:'00123', login_email:'member@example.org', password:'Test-Entry'};
    await setupLoginHistory(fixture, [item]);
    await submitTestLogin(run);
    await expectPendingSave(true);
    await expectPendingSave(false);
    assert.equal(await popup('true'), null);
    await setupLoginHistory(fixture, [{...item, password:'Outdated'}]);
    await submitTestLogin(run);
    await until(root + '?.textContent.includes("Mettre à jour")');
    await click('Mettre à jour');
    assert.deepEqual(await saved(), {vault:'p',password:'Test-Entry'});
    assert.equal(await control.evaluate("return chrome.storage.session.get('savedItem').then(entry => entry.savedItem)"), 'login-0');
  });
});

test('save popup still offers the right update when another user has the submitted password', async () => {
  await withSavePopup(async ({run, fixture, root, click, saved}) => {
    await setupLoginHistory(fixture, [
      {password:'Outdated', custom_fields:[{name:'Password',kind:'password',value:'Test-Entry'}]},
      {password:'Test-Entry', username:'other@example.org'},
      {password:'Test-Entry', username:''},
    ]);
    await submitTestLogin(run);
    await until(root + '?.textContent.includes("Mettre à jour")');
    assert.match(await popup(root + '.textContent'), /Studio.*verrouillé/);
    await click('Mettre à jour');
    assert.deepEqual(await saved(), {vault:'p',password:'Test-Entry'});
  });
});

test('save popup never interprets a failed lookup as a changed password', async () => {
  await withSavePopup(async ({run, fixture}) => {
    await setupLoginHistory(fixture, [{password:'Test-Entry'}], false);
    await submitTestLogin(run);
    await expectPendingSave(true);
    await expectPendingSave(false);
    assert.equal(await popup('true'), null);
  });
});

test('save picker creates once in the chosen account and waits for explicit login confirmation', async () => {
  await withSavePopup(async ({run, root, trigger, click, saved}) => {
    await submitTestLogin(run);
    await until(trigger);
    await popup(trigger + '.click()');
    await popup(root + '.querySelector("button[value=b]").click()');
    await popup(trigger + '.click()');
    await popup(root + '.querySelector("#lv-new-vault").click()');
    const create = root + '.querySelector("#lv-create-vault")';
    const setName = value => popup(`(() => {
      const field = ${root}.querySelector("#lv-vault-name");
      field.value = ${JSON.stringify(value)};
      field.dispatchEvent(new view.Event("input"));
    })()`);
    await setName("  ");
    assert.equal(await popup(create + '.disabled'), true);
    await setName("team");
    assert.equal(await popup(create + '.disabled'), true);
    await setName("  Atlas  ");
    assert.equal(await popup(create + '.disabled'), false);
    await popup(create + '.click(), ' + create + '.click()');
    await until(trigger + '.textContent.includes("Atlas")');
    assert.match(await popup(trigger+'.textContent'), /Studio/);
    assert.deepEqual(await control.evaluate("return chrome.storage.local.get('fixture').then(({fixture}) => fixture.vaults.filter(v => v.id === 'created').map(v => [v.account_id, v.name]))"), [['two','Atlas']]);
    assert.equal(await control.evaluate("return chrome.storage.session.get('savedTest').then(s => !!s.savedTest)"), false);
    await click('Enregistrer');
    assert.deepEqual(await saved(), {vault:'created',password:'Test-Entry'});
    assert.equal(await control.evaluate("return chrome.storage.session.get('savedAccount').then(s => s.savedAccount)"), 'two');
  });
});

test('save picker keeps the draft after refusal and cancels without changing the destination', async () => {
  await withSavePopup(async ({run, root, trigger, fixture, click, saved}) => {
    fixture.refuse = true;
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}})`);
    await submitTestLogin(run);
    await until(trigger);
    await popup(trigger + '.click()');
    await popup(root + '.querySelector("#lv-new-vault").click()');
    await popup(`(() => {
      const field = ${root}.querySelector("#lv-vault-name");
      field.value = "Atlas";
      field.dispatchEvent(new view.Event("input"));
      ${root}.querySelector("#lv-create-vault").click();
    })()`);
    await until(root + '.querySelector("[role=alert]").textContent');
    assert.equal(await popup(root + '.querySelector("#lv-vault-name").value'), "Atlas");
    await popup(root + '.querySelector("#lv-create-vault").previousElementSibling.click()');
    assert.match(await popup(trigger+'.textContent'), /Personal/);
    await click('Enregistrer');
    assert.deepEqual(await saved(), {vault:'p',password:'Test-Entry'});
  });
});

test('save picker keeps the exact account when two accounts share a vault', async () => {
  await withSavePopup(async ({run, root, trigger, fixture, click, saved}) => {
    fixture.vaults.push({id:'b', name:'Team', kind:'shared', account_id:'one', account_name:'Demo'});
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}})`);
    await submitTestLogin(run);
    await until(trigger);
    await popup(trigger + '.click()');
    await popup(root + '.querySelector("button[value=b][data-account=two]").click()');
    assert.match(await popup(trigger+'.textContent'), /Studio/);
    await click('Enregistrer');
    assert.deepEqual(await saved(), {vault:'b',password:'Test-Entry'});
    assert.equal(await control.evaluate("return chrome.storage.session.get('savedAccount').then(s => s.savedAccount)"), 'two');
  });
});

test('open save picker learns about synced vaults and never switches automatically', async () => {
  await withSavePopup(async ({run, root, trigger, click, saved, fixture}) => {
    await submitTestLogin(run);
    await until(trigger);
    await click('Modifier');
    await popup(trigger + '.click()');
    fixture.vaults.push({id:'sync', name:'Synced', account_id:'one', account_name:'Demo'});
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}})`);
    await until(root + '.querySelector("button[value=sync]")');
    assert.match(await popup(trigger + '.textContent'), /Personal/);
    await popup(root + '.querySelector("button[value=sync]").click()');
    await click('Enregistrer');
    assert.deepEqual(await saved(), {vault:'sync', password:'Test-Entry'});
  });
});

test('save picker refuses a stale destination after lock and restores it on unlock', async () => {
  await withSavePopup(async ({run, root, trigger, click, fixture}) => {
    await submitTestLogin(run);
    await until(trigger);
    fixture.desktopLocked = true;
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}})`);
    await popup(trigger + '.click()');
    await until('!' + root + '.querySelector("[role=option]")');
    await click('Enregistrer');
    assert.equal(await control.evaluate("return chrome.storage.session.get('savedTest').then(s => !!s.savedTest)"), false);
    fixture.desktopLocked = false;
    fixture.creation = false;
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}})`);
    await until(root + '.querySelector("[role=option]")');
    assert.equal(await popup(root + '.querySelector("#lv-new-vault").hidden'), true);
    assert.match(await popup(trigger + '.textContent'), /Personal/);
  });
});

test('save popup groups writable vaults below the trigger and saves the last submitted value', async () => {
  await withSavePopup(async ({run, root, trigger, click, saved}) => {
    await run(`document.querySelector('[name=email]').value='test@example.org';
      fieldMenu.generate('First-01');`);
    await until(trigger);
    await popup(trigger + '.click()');
    const layout = await popup(`(() => {
      const root = ${root};
      const button = ${trigger}.getBoundingClientRect();
      const list = root.querySelector('[role=listbox]').getBoundingClientRect();
      return {aligned:list.top >= button.bottom && list.left === button.left && list.width === button.width,
        groups:Array.from(root.querySelectorAll('[role=group]'), g=>g.getAttribute('aria-label')),
        ids:Array.from(root.querySelectorAll('[role=option]'), o=>o.value),
        icons:Array.from(root.querySelectorAll('[role=option] img'), img=>new URL(img.src).pathname)};
    })()`);
    assert.deepEqual(layout,{aligned:true,groups:['Demo','Studio'],ids:['p','a','b'],
      icons:['/icons/vaults/shield.webp','/icons/vaults/sun.webp','/icons/vaults/rocket.webp']});
    await popup(root + '.querySelector("button[value=b]").click()');
    assert.match(await popup(trigger+'.textContent'), /Studio/);
    await until(trigger + '.querySelector("img[src$=rocket\\\\.webp]")?.naturalWidth > 0');
    await popup('view.close()');
    await run(`const pw=document.querySelector('[name=password]');
      pw.value='Final-02';
      pw.dispatchEvent(new Event('input',{bubbles:true}));
      pw.form.onsubmit=e=>{e.preventDefault();};
      const btn=pw.form.querySelector('button');
      btn.textContent="S’inscrire";
      btn.click();`);
    await until(trigger);
    assert.match(await popup(trigger+'.textContent'), /Studio/);
    await until(trigger + '.querySelector("img[src$=rocket\\\\.webp]")?.naturalWidth > 0');
    assert.equal(await run('return fieldMenu.hasInlineSave()'), false);
    await click('Enregistrer');
    assert.deepEqual(await saved(), {vault:'b',password:'Final-02'});
  });
});

test('save popup reuses the open window, replaces a generated password and reads the live field', async () => {
  await withSavePopup(async ({run, root, trigger, click, saved}) => {
    await open('open');
    await popup('view.originalWindow = true');
    await run("fieldMenu.generate('First-01')");
    await until(trigger);
    await popup('view.originalTrigger = ' + trigger);
    await run("fieldMenu.generate('Other-02')");
    await until('view.originalTrigger && !view.originalTrigger.isConnected');
    assert.equal(await popup('view.originalWindow && view.document.querySelectorAll("#save-view").length'), 1);
    assert.equal(await popup('view.document.querySelector("#app").inert'), true);
    await click('Modifier');
    assert.equal(await popup(root + '.querySelector("input[type=password]").value'), 'Other-02');
    await popup(trigger + '.click()');
    await popup(root + '.querySelector("button[value=b]").click()');
    await run("document.querySelector('[name=password]').value = 'Final-03'");
    await click('Enregistrer');
    assert.deepEqual(await saved(), {vault:'b', password:'Final-03'});
  });
});

test('a password draft never reads a key from a repurposed input', async () => {
  await withSavePopup(async ({run, trigger, click, saved}) => {
    await run("fieldMenu.generate('First-01')");
    await until(trigger);
    await run(`const field = document.querySelector('[name=password]');
      field.name = 'apiKey';
      field.value = 'sample';
      field.dispatchEvent(new Event('input',{bubbles:true}));`);
    await click('Enregistrer');
    assert.equal((await saved())?.password, 'First-01');
  });
});

test('save popup keeps the chosen vault through Suivant and a same-origin navigation', async () => {
  await withSavePopup(async ({run, root, trigger, click, saved}) => {
    await run("fieldMenu.generate('First-01')");
    await until(trigger);
    await popup(trigger + '.click()');
    await popup(root + '.querySelector("button[value=b]").click()');
    await popup('view.close()');
    await run(`const pw=document.querySelector('[name=password]');
      pw.value='Final-02';
      const btn=pw.form.querySelector('button');
      btn.type='button';
      btn.textContent='Suivant';
      btn.onclick=()=>{pw.value=''; setTimeout(()=>location.replace('?next'), 10);};
      btn.click();`);
    await until(trigger);
    assert.match(await popup(trigger+'.textContent'), /Studio/);
    await until(trigger + '.querySelector("img[src$=rocket\\\\.webp]")?.naturalWidth > 0');
    await click('Enregistrer');
    assert.deepEqual(await saved(), {vault:'b', password:'Final-02'});
  });
});

test('save popup closes if the submitted login can no longer be saved', async () => {
  await withSavePopup(async ({run, trigger}) => {
    await run("fieldMenu.generate('First-01')");
    await until(trigger);
    await control.evaluate(`const {fixture}=await chrome.storage.local.get("fixture");
      fixture.vaults.forEach(v=>v.role='readonly');
      return chrome.storage.local.set({fixture});`);
    await run(`const pw=document.querySelector('[name=password]');
      pw.form.onsubmit=e=>e.preventDefault();
      pw.form.requestSubmit();`);
    for (let i=0; i<100 && await popup('true'); i++) await wait(30);
    assert.equal(await popup('true'), null);
    assert.equal(await run('return fieldMenu.hasInlineSave()'), false);
  });
});

test('save popup never substitutes a recently filled login for a different signup', async () => {
  await withSavePopup(async ({run, trigger, root, fixture}) => {
    fixture.items = [{id:'old', account_id:'one', vault_id:'p', title:'Example',
      kind:'login', username:'old@example.org'}];
    await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}})`);
    await run(`fieldMenu.recent('old');
      document.querySelector('[name=email]').value='signup@example.org';
      fieldMenu.generate('First-01');`);
    await until(trigger);
    assert.match(await popup(root + '.textContent'), /signup@example.org/);
    assert.doesNotMatch(await popup(root + '.textContent'), /old@example.org/);
  });
});

async function withPasswordChoices(testBody, resetPage = false) {
  await popup('view.close()');
  await control.evaluate('return chrome.storage.session.clear()');
  const profile = {account_id:'one', vault_id:'v', id:'profile', kind:'identity', title:'Camille',
    custom_fields:[{name:'Code PIN',kind:'password',value:'1234'},
      {name:'Mot de passe habituel',kind:'password',value:' Test secret 5 '}]};
  const fixture = {accounts:[{id:'one', name:'Demo', unlocked:true}], preview:true,
    vaults:[{id:'v',name:'Personal',account_id:'one'}],
    profiles:[{id:'profile',kind:'identity',vault_id:'v',title:'Camille',has_usual_password:true},
      {id:'other',kind:'identity',vault_id:'v',title:'No secret',has_usual_password:false}],
    items:[profile]};
  const set = () => control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)},
    mode:'open',lv_browser_enrolled:true,lv_browser_locked:false})`);
  await set();
  const page = await session.open(resetPage ? '32-new-password.html?quick-fr' : '22-admin-icon.html');
  const run = code => page.inExtension('LocalVault',code,8000);
  const values = () => page.evaluate("return [...document.querySelectorAll('input')].map(e=>e.value)");
  const openNew = async () => {
    await run("fieldMenu.newPassword()");
    for (let i=0; i<70; i++) {
      const text = await run("return fieldMenu.text()");
      if (text) return text;
      await wait(25);
    }
    assert.fail('New password suggestions did not open');
  };
  try {
    if (!resetPage) await page.evaluate(`document.querySelector('form').innerHTML =
      '<input type="email" name="email" value="new@example.org">' +
      '<input type="password" autocomplete="current-password" value="old">' +
      '<label>New password<input type="password" id="new"></label>' +
      '<label>Confirm password<input type="password" autocomplete="new-password"></label>' +
      '<button type="submit">Enregistrer</button>';`);
    await testBody({run,values,openNew,fixture,set,page});
  } finally {
    await popup('view.close()');
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
    await control.evaluate('return chrome.storage.session.clear()');
  }
}

test('new password offers generation first and only configured identity passwords after a click', async () => {
  await withPasswordChoices(async ({run,values,openNew}) => {
    const text = await openNew();
    assert.match(text,/Nouveau mot de passe.*Générer un mot de passe fort.*Utiliser le mot de passe habituel.*Camille/);
    assert.doesNotMatch(text,/No secret|Test secret|1234|Comptes|verrouillé/);
    assert.deepEqual(await values(), ['new@example.org','old','','']);
    assert.equal(await control.evaluate("return chrome.storage.session.get('profileRead').then(x=>!!x.profileRead)"),false);
    await run('fieldMenu.pickPassword(1)');
    for (let i=0; i<60 && !(await values())[2]; i++) await wait(30);
    assert.deepEqual(await values(), ['new@example.org','old',' Test secret 5 ',' Test secret 5 ']);
    assert.equal(await control.evaluate("return chrome.storage.session.get('profileRead').then(x=>x.profileRead)"),'profile');
  });
});

test('new password refreshes incomplete identity suggestions on a single-field reset', async () => {
  await withPasswordChoices(async ({run,values,openNew,fixture,set}) => {
    fixture.opening = true;
    fixture.openingProfiles = [fixture.profiles[1]];
    await set();
    assert.match(await openNew(), /Générer un mot de passe fort.*Ouverture de vos comptes/);
    let menu = '';
    for (let attempt = 0; attempt < 60 && !menu.includes('Camille'); attempt++) {
      await wait(50);
      menu = await run('return fieldMenu.text()');
    }
    assert.match(menu, /Générer un mot de passe fort.*Utiliser le mot de passe habituel.*Camille/);
    assert.doesNotMatch(menu, /Ouverture|No secret|Test secret/);
    assert.deepEqual(await values(), ['']);
    assert.deepEqual(await control.evaluate("return chrome.storage.session.get('profileRead')"), {});
    await run('fieldMenu.pickPassword(1)');
    for (let attempt = 0; attempt < 60 && !(await values())[0]; attempt++) await wait(30);
    assert.deepEqual(await values(), [' Test secret 5 ']);
  }, true);
});

test('new password retries an empty first response without reading the identity secret', async () => {
  await withPasswordChoices(async ({run,values,openNew,fixture,set}) => {
    const profiles = fixture.profiles;
    fixture.profiles = [];
    await set();
    assert.match(await openNew(), /Générer un mot de passe fort.*Rechercher le mot de passe habituel/);
    fixture.profiles = profiles;
    await set();
    for (let attempt = 0; attempt < 50 && !/Camille/.test(await run('return fieldMenu.text()')); attempt++) {
      await wait(40);
    }
    assert.match(await run('return fieldMenu.text()'), /Utiliser le mot de passe habituel.*Camille/);
    assert.deepEqual(await control.evaluate("return chrome.storage.session.get('profileRead')"), {});
    assert.deepEqual(await values(), ['']);
  }, true);
});

test('new password scopes both lookup and choice to the open account even with a locked sibling', async () => {
  await withPasswordChoices(async ({run,values,openNew,fixture,set}) => {
    fixture.trackScope = true;
    fixture.accounts.unshift({id:'two',name:'Other',unlocked:false});
    fixture.profileStatus = {has_locked_accounts:true};
    fixture.profiles.unshift({...fixture.profiles[1],title:'Camille',favorite:true,id:'duplicate'});
    await set();
    const menu = await openNew();
    assert.match(menu, /Utiliser le mot de passe habituel.*Camille/);
    assert.doesNotMatch(menu, /Déverrouillez|autres comptes|Test secret/);
    assert.deepEqual(await control.evaluate("return chrome.storage.session.get(['profileScope','profileRead'])"), {profileScope:'one'});
    await run('fieldMenu.pickPassword(1)');
    for (let i=0; i<60 && !(await values())[0]; i++) await wait(30);
    assert.deepEqual(await values(), [' Test secret 5 ']);
    assert.deepEqual(await control.evaluate("return chrome.storage.session.get(['revealScope','profileRead'])"),
      {revealScope:'one',profileRead:'profile'});
  }, true);
});

test('new password excludes a second open account and rejects an account switch before the click', async () => {
  await withPasswordChoices(async ({run,values,openNew,fixture,set}) => {
    fixture.trackScope = true;
    fixture.activeAccount = 'one';
    fixture.accounts.unshift({id:'two',name:'Other',unlocked:true});
    fixture.vaults.push({id:'w',name:'Other',account_id:'two'});
    fixture.profiles.unshift({id:'foreign',kind:'identity',vault_id:'w',title:'Other',favorite:true,has_usual_password:true});
    await set();
    const menu = await openNew();
    assert.match(menu, /Utiliser le mot de passe habituel.*Camille/);
    assert.doesNotMatch(menu, /Other|Déverrouillez/);
    fixture.activeAccount = 'two';
    await set();
    await run('fieldMenu.pickPassword(1)');
    await wait(400);
    assert.deepEqual(await control.evaluate("return chrome.storage.session.get(['profileRead','revealScope'])"), {});
    assert.deepEqual(await values(), ['']);
  }, true);
});

test('new password honors the selected vault and never widens it if that account locks', async () => {
  await withPasswordChoices(async ({run,values,openNew,fixture,set}) => {
    const vaultId = '12345678-0000-4000-8000-000000000001';
    fixture.activeAccount = 'two';
    fixture.accounts.push({id:'two',name:'Other',unlocked:true});
    fixture.vaults.push({id:vaultId,name:'Selected',account_id:'one'});
    fixture.profiles.push({...fixture.profiles[0],id:'selected',vault_id:vaultId,title:'Selected'});
    await set();
    try {
      await control.evaluate(`return chrome.storage.local.set({lv_suggestion_scope:{accountId:'one',vaultId:'${vaultId}'}})`);
      const menu = await openNew();
      assert.match(menu, /Utiliser le mot de passe habituel.*Selected/);
      assert.doesNotMatch(menu, /Camille|Déverrouillez/);
      fixture.accounts[0].unlocked = false;
      await set();
      await run('fieldMenu.pickPassword(1)');
      await wait(350);
      assert.deepEqual(await values(), ['']);
      assert.deepEqual(await control.evaluate("return chrome.storage.session.get('profileRead')"), {});
      assert.doesNotMatch(await openNew(), /Camille|Selected|Utiliser le mot de passe habituel|Déverrouillez/);
    } finally {
      await control.evaluate("return chrome.storage.local.remove('lv_suggestion_scope')");
    }
  }, true);
});

test('new password preserves a full desktop lock without opening suggestions on focus', async () => {
  await withPasswordChoices(async ({run,values,fixture,set,page}) => {
    fixture.desktopLocked = true;
    await set();
    const locked = await run('return chrome.runtime.sendMessage({cmd:"autofill_profiles",usualPassword:true}).then(reply=>reply.locked)');
    assert.equal(locked, true);
    await page.focus('#new');
    await wait(350);
    assert.equal(await run('return fieldMenu.text()'), '');
    assert.deepEqual(await values(), ['']);
    assert.deepEqual(await control.evaluate("return chrome.storage.session.get('profileRead')"), {});
  }, true);
});

test('new password lets the user recheck after unlocking without filling automatically', async () => {
  await withPasswordChoices(async ({run,values,openNew,fixture,set}) => {
    const profiles = fixture.profiles;
    fixture.profiles = [];
    fixture.profileStatus = {has_locked_accounts:true};
    await set();
    const menu = await openNew();
    assert.match(menu, /Rechercher le mot de passe habituel.*identité/);
    assert.doesNotMatch(menu, /Déverrouillez|autres comptes/);
    fixture.profiles = profiles;
    fixture.profileStatus = {};
    await set();
    await run('fieldMenu.pickPassword(1)');
    for (let attempt = 0; attempt < 20 && !/Camille/.test(await run('return fieldMenu.text()')); attempt++) {
      await wait(25);
    }
    assert.match(await run('return fieldMenu.text()'), /Utiliser le mot de passe habituel.*Camille/);
    assert.deepEqual(await values(), ['']);
    assert.deepEqual(await control.evaluate("return chrome.storage.session.get('profileRead')"), {});
  }, true);
});

test('new password never reopens after choosing the generator while accounts open', async () => {
  await withPasswordChoices(async ({run,values,openNew,fixture,set}) => {
    fixture.opening = true;
    await set();
    assert.match(await openNew(), /Ouverture de vos comptes/);
    await run('fieldMenu.pickPassword(0)');
    await wait(800);
    assert.equal(await run('return fieldMenu.text()'), '');
    assert.equal((await values())[0].length, 20);
  }, true);
});

test('new password distinguishes unavailable and unconfigured identities regardless of locked accounts', async () => {
  await withPasswordChoices(async ({openNew,fixture,set}) => {
    fixture.profiles = [fixture.profiles[1]];
    for (const [status, message] of [
      [{has_locked_accounts:true}, /Définir le mot de passe habituel.*No secret/],
      [{profiles_unavailable:true}, /Rechercher le mot de passe habituel.*Réessayez/],
      [{}, /Définir le mot de passe habituel.*No secret/],
    ]) {
      fixture.profileStatus = status;
      await set();
      const menu = await openNew();
      assert.match(menu, /Générer un mot de passe fort/);
      assert.match(menu, message);
      assert.doesNotMatch(menu, /Utiliser le mot de passe habituel|Déverrouillez|autres comptes/);
    }
  }, true);
});

test('an identity without a usual password opens its editor on that field, and checking again keeps the menu', async () => {
  await withPasswordChoices(async ({run,values,openNew,fixture,set}) => {
    const configured = fixture.profiles[0];
    fixture.items[0].custom_fields.pop();
    fixture.profiles = [{...configured, has_usual_password:false}];
    await set();
    assert.match(await openNew(), /Définir le mot de passe habituel.*Camille/);
    await run('fieldMenu.pickPassword(1)');
    await until("view.document.activeElement?.matches('[data-usual-password]')");
    assert.match(await popup("view.document.querySelector('.detail-title').textContent"), /Camille/);
    assert.deepEqual(await control.evaluate("return chrome.storage.session.get('openUsualPassword')"), {});
    assert.equal(await run('return fieldMenu.text()'), '');
    assert.deepEqual(await values(), ['']);
    await popup('view.close()');

    // The next visit offers it, once saved.
    fixture.items[0].custom_fields.push({name:'Usual password',kind:'password',value:'Test secret 6'});
    fixture.profiles = [configured];
    await set();
    assert.match(await openNew(), /Utiliser le mot de passe habituel.*Camille/);
    await run('fieldMenu.pickPassword(1)');
    for (let i=0; i<60 && !(await values())[0]; i++) await wait(30);
    assert.deepEqual(await values(), ['Test secret 6']);

    fixture.profileStatus = {profiles_unavailable:true};
    fixture.profiles = [{...configured, has_usual_password:false}];
    await set();
    assert.match(await openNew(), /Réessayez/);
    await run('fieldMenu.pickPassword(1)');
    for (let i=0; i<12; i++) {
      assert.match(await run('return fieldMenu.text()'), /Rechercher le mot de passe habituel/);
      await wait(20);
    }

    // No identity at all: start one.
    fixture.profileStatus = {};
    fixture.profiles = [];
    await set();
    await openNew();
    for (let i=0; i<200 && !/Définir/.test(await run('return fieldMenu.text()')); i++) await wait(25);
    assert.match(await run('return fieldMenu.text()'), /Définir le mot de passe habituel/);
    await run('fieldMenu.pickPassword(1)');
    await until("view.createKind === 'identity' || [...view.document.querySelectorAll('input')].some(e => /habituel|usual/i.test(e.getAttribute('aria-label') || ''))");
  }, true);
});

test('new password generation works with no usual password and leaves the current password intact', async () => {
  await withPasswordChoices(async ({run,values,openNew,fixture,set}) => {
    fixture.profiles = [];
    await set();
    const text = await openNew();
    assert.match(text,/Générer un mot de passe fort/);
    assert.doesNotMatch(text,/Utiliser le mot de passe habituel|Comptes|Aucun élément/);
    await run('fieldMenu.pickPassword(0)');
    const result = await values();
    assert.equal(result[2].length,20);
    assert.deepEqual(result, ['new@example.org','old',result[2],result[2]]);
    await until('view.document.querySelector("#save-view")');
  });
});

test('new password ignores a profile whose usual password was removed before selection', async () => {
  await withPasswordChoices(async ({run,values,openNew,fixture,set,page}) => {
    await page.evaluate(`document.querySelector("form").innerHTML =
      '<h2>Choose a new password</h2><label>New password<input id="new" type="password" autocomplete="new-password"></label>';`);
    assert.match(await openNew(), /Camille/);
    fixture.items[0].custom_fields.pop();
    await set();
    await run('fieldMenu.pickPassword(1)');
    for (let i=0; i<60; i++) {
      if (await control.evaluate("return chrome.storage.session.get('profileRead').then(x=>x.profileRead)")) break;
      await wait(25);
    }
    await wait(50);
    assert.deepEqual(await values(), ['']);
  });
});

test('Reddit-style slotted login: field badges, inline selection and the toolbar fill the visible pair', async () => {
  await popup('view.close()');
  await control.evaluate('return chrome.storage.session.clear()');
  const login = {account_id:'one', vault_id:'v', id:'sample', kind:'login', title:'Example login',
    username:'test@example.org', password:'Fixture-01'};
  const fixture = {accounts:[{id:'one',name:'Demo',unlocked:true}],vaults:[{id:'v',name:'Test',account_id:'one'}],items:[login]};
  await control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)},
    mode:'open',lv_browser_enrolled:true,lv_browser_locked:false})`);
  const page = await session.open('22-admin-icon.html');
  const run = code => page.inExtension('LocalVault',code,8000);
  const values = () => page.evaluate('return window.inputs.map(input=>input.value)');
  async function checkFilled() {
    for (let i=0;i<60 && !(await values())[1];i++) await wait(25);
    assert.deepEqual(await values(), [login.username,login.password,'']);
    assert.deepEqual(await page.evaluate('return window.changed'), ['username','password']);
  }
  try {
    await page.evaluate(`document.body.innerHTML='<auth-flow-modal><section><fieldset></fieldset><button disabled>Se connecter</button></section></auth-flow-modal>';
      const modal=document.querySelector('auth-flow-modal');
      modal.attachShadow({mode:'open'}).innerHTML='<div role="dialog" style="width:430px;min-height:180px"><h2>Se connecter</h2><slot></slot></div>';
      window.changed=[];
      window.inputs=['username','password','hidden'].map((name,i)=>{
        const host=document.createElement('faceplate-text-input');
        host.style.display='block';
        if(i===2) host.setAttribute('aria-hidden','true');
        document.querySelector('fieldset').append(host);
        const root=host.attachShadow({mode:'open'});
        root.innerHTML='<label>*<span><input style="width:304px;height:20px;margin:12px"></span></label>';
        const input=root.querySelector('input');
        input.type=i===0?'text':'password';
        input.autocomplete=i===0?'username webauthn':'current-password';
        input.name=name;
        host.addEventListener('input',()=>window.changed.push(name));
        return input;
      });`);
    for (let i=0; i<60 && await run('return fieldMenu.badges()')!==2; i++) await wait(30);
    assert.equal(await run('return fieldMenu.badges()'), 2);
    const manual = await control.evaluate(`const [tab]=await chrome.tabs.query({active:true,currentWindow:true});
      return chrome.runtime.sendMessage({cmd:'fill-tab',kind:'login',itemId:'sample',tabId:tab.id})`);
    assert.equal(manual?.ok, true, manual?.error);
    await checkFilled();
    await page.evaluate('window.changed=[];window.inputs.forEach(el=>el.value="");window.inputs[0].focus()');
    for (let i=0;i<60 && !/test@example.org/.test(await run('return fieldMenu.text()'));i++) await wait(25);
    assert.match(await run('return fieldMenu.text()'),/test@example.org/);
    await run('fieldMenu.choose()');
    await checkFilled();
  } finally {
    await page.close();
    await control.evaluate("return chrome.storage.local.remove('fixture')");
    await control.evaluate('return chrome.storage.session.clear()');
  }
});

async function openPersonalSignup({fixture, set, page, run}, {usual = true, extra = ''} = {}) {
  const profile = fixture.items[0];
  if (!usual) profile.custom_fields = profile.custom_fields.slice(0, 1);
  fixture.profiles[0].has_usual_password = usual;
  profile.custom_fields.push({name:'E-mail',kind:'text',value:'demo@example.org'},
    {name:'Nom',kind:'text',value:'Martin'}, {name:'Prénom',kind:'text',value:'Camille'});
  await set();
  await page.evaluate(`document.body.innerHTML =
    '<h1>Créer un compte personnel</h1><form>' +
    '<label>Adresse électronique<input id="first"></label>' +
    '<label>Confirmation de l’adresse électronique<input id="copy"></label>' +
    '<label>Mot de passe<input type="password" id="primary"></label>' +
    '<label>Confirmation du mot de passe<input type="password" id="repeat"></label>' +
    '<label>Nom de naissance<input id="surname"></label><label>Prénom<input id="firstName"></label>' +
    '${extra}</form><form><input type="password" autocomplete="new-password"></form>';
    document.getElementById("first").focus();`);
  for (let i=0;i<60 && !/Camille/.test(await run('return fieldMenu.text()'));i++) await wait(25);
  const menu = await run('return fieldMenu.text()');
  assert.match(menu,/Camille/);
  return menu;
}

test('personal signup explicitly offers the identity password and fills both pairs on selection', async () => {
  await withPasswordChoices(async context => {
    const {run,values,fixture} = context;
    fixture.trackScope = true;
    const menu = await openPersonalSignup(context);
    assert.match(menu,/With usual password|Avec le mot de passe habituel/);
    assert.doesNotMatch(menu,/Test secret/);
    assert.deepEqual(await values(), Array(7).fill(''));
    await run('fieldMenu.choose()');
    for (let i=0;i<60 && !(await values())[0];i++) await wait(25);
    assert.deepEqual(await values(), ['demo@example.org','demo@example.org',' Test secret 5 ',' Test secret 5 ','Martin','Camille','']);
    assert.equal(await control.evaluate("return chrome.storage.session.get('revealScope').then(s=>s.revealScope)"), 'one');
    assert.equal(await run('return fieldMenu.hasInlineSave()'),false);
  });
});

test('personal signup without a usual password never generates one on identity selection', async () => {
  await withPasswordChoices(async context => {
    const {run,values,page} = context;
    const menu = await openPersonalSignup(context,{usual:false});
    assert.doesNotMatch(menu,/With usual password|Avec le mot de passe habituel/);
    await run('fieldMenu.choose()');
    for (let i=0;i<60 && !(await values())[0];i++) await wait(25);
    assert.deepEqual(await values(), ['demo@example.org','demo@example.org','','','Martin','Camille','']);
    assert.equal(await run('return fieldMenu.hasInlineSave()'),false);
    await page.evaluate('document.getElementById("primary").focus()');
    for (let i=0;i<60 && !/Générer/.test(await run('return fieldMenu.text()'));i++) await wait(25);
    await run('fieldMenu.pickPassword(0)');
    const filled = await values();
    assert.equal(filled[2].length,20);
    assert.equal(filled[2],filled[3]);
  });
});

test('personal signup does not reveal the usual password from another account', async () => {
  await withPasswordChoices(async context => {
    const {fixture,run,values} = context;
    fixture.accounts.push({id:'two',name:'Other',unlocked:true});
    fixture.vaults.push({id:'w',name:'Second',account_id:'two'});
    fixture.activeAccount = 'two';
    const menu = await openPersonalSignup(context);
    assert.doesNotMatch(menu,/With usual password|Avec le mot de passe habituel/);
    await run('fieldMenu.choose()');
    for (let i=0;i<60 && !(await values())[0];i++) await wait(25);
    assert.deepEqual((await values()).slice(2,4), ['','']);
  });
});

test('personal signup refuses a current password and synthetic selection', async () => {
  await withPasswordChoices(async context => {
    const {run,values,page} = context;
    const menu = await openPersonalSignup(context,{extra:'<input type="password" autocomplete="current-password">'});
    assert.doesNotMatch(menu,/With usual password|Avec le mot de passe habituel/);
    await run('fieldMenu.choose()');
    for (let i=0;i<60 && !(await values())[0];i++) await wait(25);
    assert.deepEqual((await values()).slice(2,4), ['','']);
    await openPersonalSignup(context);
    await page.evaluate('document.getElementById("first").dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true}))');
    await wait(125);
    assert.deepEqual(await values(), Array(7).fill(''));
  });
});

test('a registered user heading and a signup link do not authorize a password', async () => {
  await withPasswordChoices(async ({run,values,fixture,set,page}) => {
    fixture.items[0].username = 'demo@example.org';
    await set();
    await page.evaluate(`document.body.innerHTML =
      '<h1>Registered users</h1><form><input type="email"><input type="password">' +
      '<a href="/register">Create an account</a><button>Continue</button></form>';
      document.querySelector('input').focus();`);
    for (let i=0;i<60 && !/Camille/.test(await run('return fieldMenu.text()'));i++) await wait(25);
    const menu = await run('return fieldMenu.text()');
    assert.match(menu,/Camille/);
    assert.doesNotMatch(menu,/With usual password|Avec le mot de passe habituel/);
    await run('fieldMenu.choose()');
    for (let i=0;i<60 && !(await values())[0];i++) await wait(25);
    assert.deepEqual(await values(), ['demo@example.org','']);
  });
});

test('personal signup leaves a password typed after the menu opened intact', async () => {
  await withPasswordChoices(async context => {
    const {run,values,page} = context;
    await openPersonalSignup(context);
    await page.evaluate('document.getElementById("primary").value="typed"');
    await run('fieldMenu.choose()');
    for (let i=0;i<60 && !(await values())[0];i++) await wait(25);
    assert.deepEqual((await values()).slice(2,4), ['typed','']);
  });
});

test('new password stays within a composed form and requires a separate choice from the identity', async () => {
  await withPasswordChoices(async ({run,values,openNew,fixture,set,page}) => {
    fixture.items[0].username='new@example.org';
    await set();
    await page.evaluate(`document.body.innerHTML='<form><input id="email" type="email" autocomplete="email"><div id="host"></div><input id="confirm" type="password" autocomplete="new-password"></form><form><input id="other" type="password" autocomplete="new-password"></form>';
      document.getElementById('host').attachShadow({mode:'open'}).innerHTML='<input id="new" type="password" autocomplete="new-password">';`);
    await run("fieldMenu.fillProfile('email')");
    for (let i=0;i<60 && !(await values())[0];i++) await wait(25);
    assert.deepEqual(await values(), ['new@example.org','','']);
    await page.evaluate("document.getElementById('host').shadowRoot.querySelector('input').focus()");
    for (let i=0;i<60 && !/Camille/.test(await run('return fieldMenu.text()'));i++) await wait(25);
    assert.match(await run('return fieldMenu.text()'), /Camille/);
    await run('fieldMenu.pickPassword(1)');
    for (let i=0;i<60 && !(await values())[1];i++) await wait(25);
    assert.deepEqual(await values(), ['new@example.org',' Test secret 5 ','']);
    assert.equal(await page.evaluate("return document.getElementById('host').shadowRoot.querySelector('input').value"),' Test secret 5 ');
  });
});

test('a nested French signup heading offers both password choices despite a sign-in link', async () => {
  await withPasswordChoices(async ({run,values,page}) => {
    await page.evaluate(`document.body.innerHTML =
      '<header><button>Se connecter</button></header><main><div><h1>S’inscrire</h1></div>' +
      '<p>Vous avez déjà un profil ? <a href="#">Se connecter</a></p><section><form>' +
      '<label>Prénom et nom<input name="fullName"></label>' +
      '<label>Adresse e-mail<input type="email" name="email"></label>' +
      '<label>Numéro de téléphone<input type="tel"></label>' +
      '<label>Nom d’utilisateur<input name="username"></label>' +
      '<label>Mot de passe<input name="password" type="password"></label>' +
      '<p>12 à 26 caractères</p><p>Un caractère spécial (!@#$%&*)</p>' +
      '<button>Continuer</button></form></section></main>';
      document.querySelector('[name=username]').parentElement.style.cssText = "display:block;height:140vh";
      document.querySelector('input[type=password]').scrollIntoView();
      document.querySelector('input[type=password]').focus();`);
    for (let i=0;i<60 && !/Camille/.test(await run('return fieldMenu.text()'));i++) await wait(25);
    assert.match(await run('return fieldMenu.text()'), /Générer un mot de passe fort.*Utiliser le mot de passe habituel.*Camille/);
    assert.deepEqual(await values(), ['', '', '', '', '']);
    await run('fieldMenu.pickPassword(0)');
    const generated = (await values()).at(-1);
    assert.equal(generated.length, 20);
    assert.ok(/^[A-Za-z0-9!@#$%&*]+$/.test(generated) && /[!@#$%&*]/.test(generated));
  });
});

test('registration with a separate public username suggests identities and a new password', async () => {
  await withPasswordChoices(async ({run,values,fixture,set,page}) => {
    fixture.opening = true;
    fixture.items[0].username = 'private-name';
    fixture.items[0].custom_fields = [{name:'E-mail',kind:'text',value:'demo@example.org'}];
    fixture.items[0].custom_fields.push({name:'Ville',kind:'text',value:'Lyon'});
    fixture.items.push({id:'login',kind:'login',title:'Existing login',account_id:'one',vault_id:'v',
      username:'existing@example.org',has_password:true});
    await set();
    await page.evaluate(`document.body.innerHTML = \`
      <h1>Inscription 100% gratuite</h1>
      <form>
        <label>E-mail<input type="email" name="email" placeholder="Par ex. johndoe@example.com"></label>
        <label>Nom d'utilisateur<input name="username" placeholder="Visible par tous les membres"></label>
        <label>Mot de passe<input name="password" type="password" placeholder="Longueur minimale : 6 caractères"></label>
        <label>Emplacement<input name="location" placeholder="Entrez votre ville"></label>
        <label>Âge<input type="number" name="age"></label>
        <button>Continuer</button>
      </form>\`;
      document.querySelector('form').addEventListener('focusin',event => event.stopPropagation());`);
    const focus = async (name, expected) => {
      await page.evaluate("document.getElementsByName('" + name + "')[0].focus()");
      for (let i=0;i<60 && !expected.test(await run('return fieldMenu.text()'));i++) await wait(25);
      assert.match(await run('return fieldMenu.text()'), expected);
    };
    await focus('email', /Camille/);
    assert.match(await run('return fieldMenu.text()'), /Identités/);
    assert.doesNotMatch(await run('return fieldMenu.text()'), /Existing login/);
    await run('fieldMenu.choose()');
    for (let i=0;i<60 && !(await values())[0];i++) await wait(25);
    assert.deepEqual(await values(), ['demo@example.org','','','Lyon','']);
    fixture.opening = false;
    fixture.items[0].custom_fields.push({name:'Identifiant / Pseudo',kind:'text',value:'skyline'});
    await page.evaluate("document.querySelector('h1').remove()");
    await set();
    await focus('username', /Camille/);
    await run('fieldMenu.choose()');
    for (let i=0;i<60 && !(await values())[1];i++) await wait(25);
    assert.deepEqual(await values(), ['demo@example.org','skyline','','Lyon','']);
    await focus('password', /Générer un mot de passe fort/);
    await run('fieldMenu.choose()');
    assert.equal((await values())[2].length,20);
    assert.equal(await run('return fieldMenu.hasInlineSave()'),false);
  });
});

test('the city badge on registration waits for consent and protects a public handle beside a login link', async () => {
  await withPasswordChoices(async ({run,values,fixture,set,page}) => {
    fixture.profiles = fixture.profiles.slice(0,1);
    fixture.items[0].username = 'private-name';
    fixture.items[0].custom_fields = [{name:'Ville',kind:'text',value:'Lyon'},
      {name:'E-mail',kind:'text',value:'demo@example.org'},
      {name:'Pseudo',kind:'text',value:'private@example.org'}];
    await set();
    await page.evaluate(`document.body.innerHTML =
      '<form><input type="email"><input name="username" placeholder="Visible par tous les membres">' +
      '<input type="password"><input id="city" autocomplete="address-level2">' +
      '<button>Continuer</button><button type="button">Se connecter</button></form>';`);
    await run("fieldMenu.badge('city')");
    for (let i=0;i<60 && !/Camille/.test(await run('return fieldMenu.text()'));i++) await wait(25);
    assert.match(await run('return fieldMenu.text()'), /Camille/);
    assert.deepEqual(await values(), ['','','','']);
    await run("fieldMenu.choose()");
    for (let i=0;i<60 && !(await values())[0];i++) await wait(25);
    assert.deepEqual(await values(), ['demo@example.org','','','Lyon']);
  });
});

test('a city search keeps its icon only, and typing an unlisted value closes the menu until the icon is clicked', async () => {
  await withPasswordChoices(async ({run,fixture,set,page}) => {
    fixture.siteItems = [{id:'login',kind:'login',title:'Existing login',account_id:'one',vault_id:'v',
      username:'existing@example.org',has_password:true}];
    await set();
    const text = () => run('return fieldMenu.text()');
    const shows = async pattern => {
      for (let i=0;i<80 && !pattern.test(await text());i++) await wait(25);
      assert.match(await text(), pattern);
    };
    const type = (id, value) => page.evaluate(`const field = document.getElementById('${id}');
      field.value = '${value}'; field.dispatchEvent(new Event('input', {bubbles:true}))`);
    const focus = id => page.evaluate(`document.activeElement.blur(); document.getElementById('${id}').focus()`);
    const click = id => page.evaluate(`document.getElementById('${id}').dispatchEvent(new MouseEvent('mousedown', {bubbles:true}))`);
    const staysClosed = async () => { await wait(400); assert.equal(await text(), ''); };
    await page.evaluate(`document.body.innerHTML = '<form style="width:400px"><label>Emplacement' +
      '<input id="city" style="width:300px;height:40px" placeholder="Entrez votre ville"></label></form>'`);
    await focus('city');
    await staysClosed();
    await click('city');
    await staysClosed();
    assert.equal(await run('return fieldMenu.badges()'), 1);
    await run("fieldMenu.badge('city')");
    await shows(/Camille/);
    await type('city', 'Ly');
    assert.equal(await text(), '');
    assert.equal(await run('return fieldMenu.badges()'), 1);
    await run("fieldMenu.badge('city')");
    await shows(/Camille/);
    // Typing before the profiles arrive cancels the menu as well.
    await run("fieldMenu.dismissMenu(); fieldMenu.badge('city')");
    await type('city', 'Lyo');
    await staysClosed();

    await page.evaluate(`document.body.innerHTML = '<form style="width:400px">' +
      '<input id="first" style="width:300px;height:40px" autocomplete="given-name">' +
      '<input id="last" style="width:300px;height:40px" autocomplete="family-name"></form>'`);
    await focus('first');
    await shows(/Camille/);
    await type('first', 'Al');
    assert.equal(await text(), '');
    await focus('first');
    await staysClosed();
    await focus('last');
    await shows(/Camille/);

    await page.evaluate(`document.body.innerHTML = '<h1>Connexion</h1><form style="width:400px">' +
      '<input id="user" style="width:300px;height:40px" type="email" autocomplete="username">' +
      '<input id="pass" style="width:300px;height:40px" type="password" autocomplete="current-password">' +
      '<button>Se connecter</button></form>'`);
    await focus('user');
    await shows(/existing@example.org/);
    await type('user', 'exi');
    await shows(/existing@example.org/);
    await type('user', 'zzz');
    assert.equal(await text(), '');
    await run("fieldMenu.badge('user')");
    await shows(/existing@example.org/);
    assert.equal(await page.evaluate("return document.getElementById('user').value"), 'zzz');
  });
});

test('a sign-in next to a registration heading keeps its existing login menu', async () => {
  await withPasswordChoices(async ({run,fixture,set,page}) => {
    fixture.items.push({id:'login',kind:'login',title:'Existing login',account_id:'one',vault_id:'v',
      username:'existing@example.org',has_password:true});
    await set();
    await page.evaluate(`document.body.innerHTML =
      '<h1>Inscription</h1><form><input type="email"><input name="username">' +
      '<input type="password" autocomplete="current-password"><button>Se connecter</button></form>';
      document.querySelector('input[type=password]').focus();`);
    for (let i=0;i<60 && !/existing@example.org/.test(await run('return fieldMenu.text()'));i++) await wait(25);
    assert.match(await run('return fieldMenu.text()'), /existing@example.org/);
    assert.doesNotMatch(await run('return fieldMenu.text()'), /Générer un mot de passe fort/);
  });
});

test('work email with username autocomplete fills the address, never the company alias', async () => {
  await withPasswordChoices(async ({run,values,fixture,set,page}) => {
    Object.assign(fixture.items[0], {title:'Example',username:'example',
      custom_fields:[{name:'E-mail',kind:'text',value:'office@example.org'}]});
    await set();
    await page.evaluate(`document.body.innerHTML='<form><input type="email" id="email" autocomplete="username" placeholder="Enter your work email…"></form>'`);
    await run("fieldMenu.fillProfile('email')");
    for (let i=0;i<60 && !(await values())[0];i++) await wait(25);
    assert.deepEqual(await values(), ['office@example.org']);
  });
});

test('identity fill isolates ungrouped fields and honors explicit form owners', async () => {
  await withPasswordChoices(async ({run,values,fixture,set,page}) => {
    fixture.items[0].username='new@example.org';
    fixture.items[0].custom_fields=[{name:'Prénom', value:'Camille', kind:'text'}];
    await set();
    for (const html of [
      '<input id="email" type="email" autocomplete="email"><div><input autocomplete="given-name"><input type="password" autocomplete="new-password"></div>',
      '<form><input id="email" type="email" autocomplete="email"><input form="other" autocomplete="given-name"><input form="other" type="password" autocomplete="new-password"><input form="other" type="password" autocomplete="new-password"></form><form id="other"></form>',
    ]) {
      await page.evaluate('document.body.innerHTML=' + JSON.stringify(html));
      await run("fieldMenu.fillProfile('email')");
      for (let i=0;i<60 && !(await values())[0];i++) await wait(25);
      const result = await values();
      assert.equal(result[0], 'new@example.org');
      assert.ok(result.slice(1).every(value => value === ''));
    }
  });
});

test('identity fill uses the exact contact address for a text login labelled E-mail', async () => {
  await withPasswordChoices(async ({run, values, fixture, set, page}) => {
    fixture.items[0].username = 'sample';
    fixture.items[0].custom_fields = [
      {name:'Identifiant / Pseudo', kind:'text', value:'  sample'},
      {name:'E-mail', kind:'text', value:'  Demo+Team@example.org\u00a0'},
    ];
    await set();
    await page.evaluate('document.body.innerHTML = ' + JSON.stringify(
      readFileSync(new URL('./pages/28-email-login-fr.html', import.meta.url), 'utf8')));
    await run("fieldMenu.fillProfile('identifier')");
    for (let i=0; i<60 && !(await values())[0]; i++) await wait(25);
    assert.deepEqual(await values(), ['Demo+Team@example.org']);
    await page.evaluate('document.body.innerHTML = \'<form><input id="alias" autocomplete="username" inputmode="email" placeholder="Visible par tous les membres"></form>\'');
    await run("fieldMenu.fillProfile('alias')");
    for (let i=0; i<60 && !(await values())[0]; i++) await wait(25);
    assert.deepEqual(await values(), ['sample']);
  });
});

test('one localhost login still expands and manual search never grants another port password access', async () => {
  const probe = await session.open('22-admin-icon.html');
  const login = new URL(probe.url());
  await probe.close();
  login.hostname = 'localhost';
  const other = new URL(login);
  other.port = String(Number(login.port) === 5173 ? 5174 : 5173);
  const primary = {account_id:'demo', vault_id:'v', id:'local', kind:'login', title:'This project',
    username:'one@example.org', urls:[login.href], has_password:true};
  const second = {...primary, id:'other', title:'Second project', username:'two@example.net', urls:[other.href], favorite:true};
  const external = {...primary, id:'external', title:'External account', username:'team@example.net',
    urls:['https://external.example.org/login?private=hidden']};
  const items = [primary, second, external, ...[{archived:true}, {deleted:true}, {autofill_only:true}, {kind:'api'},
    {title:'MCP service'}].map((flags, index) => ({...external, id:'blocked'+index, username:'blocked@example.net', ...flags}))];
  const fixture = {accounts:[{id:'demo', name:'Demo', unlocked:true}], vaults:[{id:'v', name:'Test', account_id:'demo'}],
    siteItems:[primary, second], items, globalSearch:true};
  await control.evaluate('return chrome.storage.local.set(' + JSON.stringify({
    fixture, mode:'open', lv_browser_enrolled:true, lv_browser_locked:false,
  }) + ')');
  const page = await session.open(login.href);
  const run = code => page.inExtension('LocalVault',code,8000);
  const banner = () => run('return fieldMenu.banner()');
  const waitFor = async pattern => {
    for (let i=0;i<80 && !pattern.test(await banner());i++) await wait(35);
    assert.match(await banner(), pattern);
  };
  try {
    await run('fieldMenu.startLogin()');
    await waitFor(/one@example.org/);
    assert.doesNotMatch(await banner(), /two@example.net/);
    assert.doesNotMatch(await run('return fieldMenu.text()'), /two@example.net/);
    const before = await run('return fieldMenu.header()');
    await run('fieldMenu.expand()');
    assert.deepEqual(await run('return fieldMenu.header()'), before);
    assert.doesNotMatch(await banner(), /two@example.net|team@example.net/);
    await run('fieldMenu.search("example.net")');
    await waitFor(/team@example.net/);
    assert.match(await banner(), /two@example.net/);
    assert.doesNotMatch(await banner(), /blocked|private=hidden|MCP/);
    // A site can target the shadow host, but must not drive the picker.
    await page.evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown", {key:"Escape", bubbles:true, composed:true}))');
    assert.match(await banner(), /team@example.net/);
    await run('fieldMenu.search("Second project")');
    await wait(175);
    await run('fieldMenu.search("external.example.org")');
    await waitFor(/team@example.net/);
    assert.doesNotMatch(await banner(), /two@example.net/);
    assert.deepEqual(await page.evaluate("return [...document.querySelectorAll('input')].map(e=>e.value)"), ['', '']);
    const refused = await run('return chrome.runtime.sendMessage({cmd:"autofill_fill", itemId:"other"}).then(reply=>reply.ok)');
    assert.equal(refused, false);
    const otpAllowed = await control.evaluate('const [tab] = await chrome.tabs.query({active:true,currentWindow:true}); ' +
      'return chrome.runtime.sendMessage({cmd:"fill-totp-tab", tabId:tab.id, itemId:"other", code:"000000"}).then(reply=>reply.ok)');
    assert.equal(otpAllowed, false);
    const matched = await run('return chrome.runtime.sendMessage({cmd:"autofill_fill", itemId:"local"}).then(reply=>reply.ok)');
    assert.equal(matched, true);
    await run('fieldMenu.search("")');
    assert.doesNotMatch(await banner(), /team@example.net/);
    await run('fieldMenu.search("Second project")');
    await waitFor(/two@example.net/);
    await control.evaluate('return chrome.storage.local.set({lv_browser_locked:true})');
    for (let i=0;i<50 && (await run('return fieldMenu.hasBanner()'));i++) await wait(25);
    assert.equal(await run('return fieldMenu.hasBanner()'), false);
  } finally {
    await page.close();
    await control.evaluate('return chrome.storage.local.remove("fixture")');
    await control.evaluate('return chrome.storage.local.set({lv_browser_locked:false})');
  }
});

test('the card number icon sits at the right edge and only makes room for a visible network logo', async () => {
  const page = await session.open('13-card-payment.html');
  const run = code => page.inExtension('LocalVault', code, 8000);
  const gap = async expected => {
    let actual;
    for (let attempt = 0; attempt < 60; attempt++) {
      actual = await run("return fieldMenu.badgeGap('cardnumber')");
      if (actual === expected) return;
      await wait(25);
    }
    assert.equal(actual, expected);
  };
  const dot = "url(\\'data:image/svg+xml,<svg xmlns=%22http://www.w3.org/2000/svg%22/>\\')";
  try {
    await gap(6);
    // Decorative overlay, transparent to clicks: hidden first, then shown with the first digit.
    await page.evaluate(`const field = document.getElementById('cardnumber');
      const box = document.createElement('div');
      box.style.cssText = 'position:relative';
      field.replaceWith(box);
      box.append(field);
      field.style.boxSizing = 'border-box';
      box.insertAdjacentHTML('beforeend', '<svg id="logo" style="position:absolute;right:10px;top:8px;width:32px;height:20px;pointer-events:none;opacity:0"></svg>');`);
    await gap(6);
    await page.evaluate("logo.style.opacity = 1; cardnumber.dispatchEvent(new Event('input', {bubbles:true}))");
    await gap(48);
    await page.evaluate(`logo.remove(); cardnumber.style.background = '${dot} no-repeat right 10px center';
      cardnumber.dispatchEvent(new Event('input', {bubbles:true}))`);
    await gap(68);
    // A decoration on the left takes no room on the right.
    await page.evaluate("cardnumber.style.backgroundPosition = '10px center'; cardnumber.dispatchEvent(new Event('input', {bubbles:true}))");
    await gap(6);
  } finally {
    await page.close();
  }
});

test('passkey manager keeps the chosen destination and never silently falls back', async () => {
  await withSavePopup(async ({run, page, fixture}) => {
    fixture.vaults[0].role = 'owner';
    fixture.vaults[1].role = 'editor';
    fixture.siteItems = ['p', 'b', 'r'].map((vault, index) => ({
      id:'login-' + vault, vault_id:vault, account_id:fixture.vaults[index].account_id,
      kind:'login', title:'Demo', username:['other@example.org','member@example.org','hidden@example.org'][index],
    }));
    const apply = () => control.evaluate(`return chrome.storage.local.set({fixture:${JSON.stringify(fixture)}})`);
    await apply();
    const begin = async (method = 'create', rp = 'monapp.example', mediation = 'optional', verification = 'preferred', name = 'member@example.org') => {
      await page.evaluate(`window.pkOutcome = null;
        window.pkAbort = new AbortController();
        navigator.credentials.${method}({signal:pkAbort.signal, mediation:"${mediation}", publicKey:{
          authenticatorSelection:{userVerification:'${verification}'}, userVerification:'${verification}',
          rp:{id:'${rp}',name:'Demo'}, rpId:'${rp}', user:{name:'${name}',displayName:'Member',id:new Uint8Array([1])},
          challenge:new Uint8Array([2]), pubKeyCredParams:[{type:'public-key',alg:-7}]
        }}).then(key => window.pkOutcome = key.id, err => window.pkOutcome = err.name);`);
    };
    const dialog = async label => {
      let content = '';
      for (let attempt=0; attempt<80; attempt++) {
        content = await run("return globalThis.passkeyCard?.isConnected && !passkeyCard.inert ? passkeyCard.innerText : ''");
        if (content.includes(label)) return content;
        await wait(25);
      }
      assert.fail('Expected ' + label + ' in synthetic passkey dialog, got ' + content);
    };
    const actions = () => run(`return Array.from(passkeyCard.querySelectorAll('button'),
      b => b.getAttribute('aria-label') || b.title || b.textContent.trim())`);
    const clickButton = label => run(`Array.from(passkeyCard.querySelectorAll('button')).find(b =>
      b.textContent.trim()===${JSON.stringify(label)} || b.title===${JSON.stringify(label)}).click()`);
    const outcome = async expected => {
      let state;
      for (let attempt=0; attempt<80 && !state; attempt++) {
        state = await page.evaluate('return window.pkOutcome');
        if (!state) await wait(25);
      }
      assert.equal(state, expected);
    };
    const recorded = () => control.evaluate("return chrome.storage.session.get('pkTest').then(s=>s.pkTest)");
    await begin();
    const choices = await dialog('Enregistrer');
    assert.match(choices, /other@example.org/);
    assert.doesNotMatch((await actions()).join(' '), /autre gestionnaire|clé de sécurité/i);
    assert.doesNotMatch(choices, /hidden@example.org/);
    await clickButton('Enregistrer');
    await outcome('AQ');
    assert.deepEqual(await recorded(), {account:'two', newItem:false, vault:'b', item:'login-b'});
    await begin();
    await dialog('Nouvel élément');
    await clickButton('Nouvel élément');
    await dialog('Enregistrer');
    await clickButton('Enregistrer');
    await outcome('AQ');
    assert.deepEqual(await recorded(), {account:'two', newItem:true, vault:'b', item:null});
    // The site names the passkey itself and freezes the address typed at sign-up.
    for (const [addresses, email] of [[['Typed@example.org'], 'typed@example.org'], [['a@example.org', 'b@example.org'], undefined]]) {
      await page.evaluate(`document.body.insertAdjacentHTML('beforeend', '<form id="pk-signup">' +
        ${JSON.stringify(addresses)}.map(v => '<input type="email" name="email" readonly value="' + v + '">').join('') + '</form>')`);
      await begin('create', 'monapp.example', 'optional', 'preferred', 'member_0001');
      await dialog('Nouvel élément');
      await clickButton('Nouvel élément');
      await dialog(email || 'member_0001');
      await clickButton('Enregistrer');
      await outcome('AQ');
      assert.equal((await recorded()).email, email);
      await page.evaluate("document.getElementById('pk-signup').remove()");
    }
    await begin('get');
    await dialog('member@example.org');
    await run("passkeyCard.querySelector('.pk-item').click()");
    await outcome('AQ');
    await begin();
    await dialog('Nouvel élément');
    await clickButton('Annuler');
    await outcome('NotAllowedError');
    await begin();
    await dialog('Nouvel élément');
    await page.evaluate('window.pkAbort.abort()');
    await outcome('AbortError');
    await begin('get', 'monapp.example', 'conditional');
    await dialog('Autres options');
    await clickButton('Utiliser une clé d’accès');
    await outcome('AQ');
    fixture.verification = 'approved';
    await apply();
    await begin('get', 'monapp.example', 'optional', 'required');
    await dialog('member@example.org');
    await run("passkeyCard.querySelector('.pk-item').click()");
    await outcome('AQ');
    fixture.verification = 'denied';
    await apply();
    await begin('create', 'monapp.example', 'optional', 'required');
    await dialog('Nouvel élément');
    await clickButton('Enregistrer');
    await dialog('vérification');
    await clickButton('Annuler');
    await outcome('NotAllowedError');
    fixture.verification = 'pending';
    await apply();
    await control.evaluate("return chrome.storage.session.set({lv_app_unlock:{requestId:'another-tab', state:'pending'}})");
    await begin('get', 'monapp.example', 'optional', 'required');
    await dialog('member@example.org');
    await run("passkeyCard.querySelector('.pk-item').click()");
    await page.evaluate('window.pkAbort.abort()');
    await outcome('AbortError');
    let sessionState;
    for (let attempt=0; attempt<60; attempt++) {
      sessionState = await control.evaluate("return chrome.storage.session.get(['lv_app_unlock','cancelledApproval'])");
      if (sessionState.cancelledApproval) break;
      await wait(25);
    }
    assert.equal(sessionState.cancelledApproval, 'verify-two');
    assert.equal(sessionState.lv_app_unlock.requestId, 'another-tab');
    await control.evaluate("return chrome.storage.session.remove('lv_app_unlock')");
    delete fixture.verification;
    fixture.registrationFailure = true;
    await apply();
    await begin();
    await dialog('Nouvel élément');
    await clickButton('Enregistrer');
    await dialog('indisponible');
    assert.equal(await page.evaluate('return window.pkOutcome'), null);
    await clickButton('Annuler');
    await outcome('NotAllowedError');
    await begin('create', 'other.example');
    await dialog('indisponible');
    assert.equal(await page.evaluate('return window.pkOutcome'), null);
    assert.deepEqual(await actions(), ['Annuler', 'Réessayer']);
    await clickButton('×');
    await outcome('NotAllowedError');
    fixture.emptyPasskeys = true;
    await apply();
    await begin('get');
    await dialog('Aucune clé d’accès correspondante');
    assert.deepEqual(await actions(), ['Annuler', 'Réessayer']);
    assert.equal(await page.evaluate('return window.pkOutcome'), null);
    delete fixture.emptyPasskeys;
    await apply();
    await clickButton('Réessayer');
    await dialog('member@example.org');
    assert.equal((await actions()).length, 2);
    await run("passkeyCard.querySelector('.pk-item').click()");
    await outcome('AQ');
    delete fixture.registrationFailure;
    fixture.vaults.push({...fixture.vaults[1], account_id:'one', account_name:'Demo'});
    fixture.siteItems.push({...fixture.siteItems[1], account_id:'one', username:'second@example.org'});
    await apply();
    await begin();
    await dialog('second@example.org');
    await run("Array.from(passkeyCard.querySelectorAll('button')).find(b => b.textContent.includes('second@example.org')).click()");
    await clickButton('Enregistrer');
    await outcome('AQ');
    assert.equal((await recorded()).account, 'one');
    // Opting out of interception remains independent of the LocalVault prompt.
    await page.evaluate("window.dispatchEvent(new CustomEvent('lv-passkey-guard-config', {detail:{enabled:false, intercept:false}}))");
    await begin();
    await outcome('system');
  }, '22-admin-icon.html?quick-fr');
});

test('passkey manager queues early registrations and cancels timeouts without the system', async () => {
  const page = new EventTarget();
  page.top = page;
  const timers = new Set();
  const requests = [];
  let systemCalls = 0;
  let cancelled;
  const credentials = {create:async () => { systemCalls++; }};
  page.addEventListener('lv-passkey-request', event => requests.push(event.detail.reqId));
  page.addEventListener('lv-passkey-cancel', event => { cancelled = event.detail.reqId; });
  runInNewContext(readFileSync(new URL('../chrome-extension/passkey-guard.js', import.meta.url), 'utf8'), {
    window:page, document:new EventTarget(), navigator:{credentials}, location:{hostname:'monapp.example'},
    MutationObserver:class {}, DOMException, CustomEvent, Uint8Array, btoa,
    setTimeout(callback) { timers.add(callback); return callback; },
    clearTimeout(callback) { timers.delete(callback); },
  });
  const register = () => credentials.create({publicKey:{
    rp:{name:'Demo'}, user:{id:new Uint8Array([1]), name:'member@example.org'}, challenge:new Uint8Array([2]),
  }});
  const first = register();
  assert.equal(requests.length, 0);
  page.dispatchEvent(new CustomEvent('lv-passkey-guard-config', {detail:{enabled:true, intercept:true}}));
  assert.equal(requests.length, 1);
  const [expire] = timers;
  expire();
  await assert.rejects(first, {name:'NotAllowedError'});
  assert.equal(cancelled, requests[0]);
  const second = register();
  page.dispatchEvent(new CustomEvent('lv-passkey-response', {detail:{reqId:requests[1], action:'error'}}));
  await assert.rejects(second, {name:'NotAllowedError'});
  assert.equal(systemCalls, 0);
});
