import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, before, test } from 'node:test';
import { setTimeout as wait } from 'node:timers/promises';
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
    window.addEventListener('load', () => {
      window.lightweightBoot = !document.querySelector('script[src="popup.js"],script[src="detect.js"],link[href="popup.css"]');
    });\n`
    + readFileSync(file('popup-boot.js'), 'utf8'));
  writeFileSync(file('control.html'), '<!doctype html><title>Test</title>');
  writeFileSync(file('background.js'), readFileSync(file('background.js'), 'utf8') + `
    sendNative = async (command) => {
      const { mode, calls } = await chrome.storage.local.get(['mode', 'calls']);
      if (command.cmd === 'unlock_touch_id') {
        await chrome.storage.local.set({ calls: [...(calls || []), command.biometric_only] });
        if (mode === 'success') {
          await chrome.storage.local.set({ mode: 'open' });
          return { ok: true, unlocked: true };
        }
        if (mode === 'closed') await new Promise(resolve => setTimeout(resolve, 400));
        return { ok: false, unlocked: false, error: 'Annulé' };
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
        touch_id_available: mode !== 'password' };
    };
  `);
  session = await startTestSession({ extensions: [extension] });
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

test('the popup renders before a slow host replies', async (t) => {
  const elapsed = await open('slow');
  assert.ok(elapsed < 2000, 'loading UI after ' + elapsed + ' ms');
  t.diagnostic('Loading UI after ' + elapsed + ' ms');
  assert.equal(await popup('view.lightweightBoot'), true);
  await wait(100);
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
