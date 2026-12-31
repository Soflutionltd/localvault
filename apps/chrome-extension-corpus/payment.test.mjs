// Run with node payment.test.mjs after npm ci in the corpus. No real vault or checkout.
import assert from "node:assert/strict";
import { cp, mkdtemp, readFile, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright-core";

const fixture = await mkdtemp(join(tmpdir(), "lv-payment-"));
const extension = join(fixture, "extension");
let browser;
try {
  await cp(new URL("../chrome-extension/", import.meta.url), extension, { recursive: true, dereference: true });
  const worker = join(extension, "background.js");
  const source = await readFile(worker, "utf8");
  const manifestPath = join(extension, "manifest.json");
  const manifest = JSON.parse(await readFile(manifestPath, "utf8"));
  manifest.permissions = manifest.permissions.filter(p => p !== "nativeMessaging");
  delete manifest.key;
  await writeFile(manifestPath, JSON.stringify(manifest));
  const card = { kind: "card", title: "Test", id: "card", vault_id: "demo", brand: "Visa", subtitle: "Visa •••• 4242", last4: "4242" };
  const person = { kind: "identity", title: "Demo Example", id: "profile", vault_id: "demo" };
  const fields = obj => Object.entries(obj).map(([name,value]) => ({ name, value, kind: "text" }));
  const items = {
    card: { ...card, custom_fields: [{ name: "Address", kind: "password", value: "NEVER_FILL" }, ...fields({ Cardholder: person.title, Number: "4242".repeat(4), Expiry: "07/32", CVC: "123" })] },
    second: { ...card, id: "second", custom_fields: fields({ Cardholder: person.title, Number: "7777".repeat(4),
      Type: "mc", Expiry: "07 / 2032", CVC: "123", Adresse: "42 Example St", "Complément d’adresse": "Suite 2",
      "Code postal": "01234", Ville: "Demo", "Région ou province": "Example", Pays: "France" }) },
    profile: { ...person, custom_fields: fields({ "Full name": person.title, Address: "1 Test Street", City: "Testville",
      "Postal code": "12345", Country: "France", Password: "NEVER_FILL" }) },
  };
  const answers = { cards: [card, { ...card, id: "second", title:"Test Two", brand:"mc", subtitle: "Mastercard •••• 7777", last4: "7777" }], identities: [person] };
  await writeFile(worker, source.replace("function queueNative(command, backgroundMatch = false) {", `
    async function queueNative(command) {
      if (command.cmd === "reveal" && globalThis.dropReveal) {
        globalThis.dropReveal = false;
        return {ok:false, offline:true};
      }
      if (command.cmd === "reveal") return (${JSON.stringify(items)})[command.item_id];
      if (command.cmd === "autofill_profiles") {
        if (globalThis.failOnce) {
          globalThis.failOnce = false;
          return { ok:false, offline:true };
        }
        if (globalThis.openingOnce) {
          globalThis.openingOnce = false;
          return { cards:[], accounts_opening:true };
        }
        return ${JSON.stringify(answers)};
      }
      return {ok:true, exists:true, unlocked:true, matches:[]};
    }
    function unusedQueue(command) {`));
  // Make the isolated menu inspectable only in this throwaway copy.
  const content = join(extension, "content.js");
  await writeFile(content, (await readFile(content, "utf8")).replace(
    'popupHost.attachShadow({ mode: "closed" })', 'popupHost.attachShadow({ mode: "open" })')
    .replace('prefs = { ...prefs, ...res };', 'prefs = { ...prefs, ...res }; document.documentElement.dataset.lvFixtureReady = "1";')
    .replace('if (message.open) childMenu.open = true;', 'if (message.open) { childMenu.open = true; childMenu.field.dataset.menuReady = "1"; }'));
  browser = await chromium.launchPersistentContext(join(fixture, "profile"), {
    channel: "chromium", headless: true, viewport: { width: 900, height: 740 },
    args: ["--disable-extensions-except=" + extension, "--load-extension=" + extension],
  });
  const sw = browser.serviceWorkers()[0] || await browser.waitForEvent("serviceworker", {timeout: 5000});
  await sw.evaluate(() => chrome.storage.local.set({lv_browser_enrolled: true,lv_browser_locked:false}));
  const page = browser.pages()[0];
  page.setDefaultTimeout(4500);
  page.on("pageerror", error => console.error(error.message));
  const frame = name => '<iframe title="'+name+'" src="https://js.stripe.com/'+name+'"></iframe>';
  const compact = await readFile(new URL("pages/25-card-billing.html", import.meta.url), "utf8");
  // Only attach provider URLs inside the intercepted browser session.
  const hosted = (await readFile(new URL("pages/26-hosted-billing.html", import.meta.url), "utf8"))
    .replaceAll(/<iframe title="(cc-number|cc-exp|cc-csc)"><\/iframe>/g, (_, name) => frame(name));
  await browser.route("**/*", route => {
    const url = new URL(route.request().url());
    if (url.protocol === "chrome-extension:") return route.continue();
    if (url.pathname === "/hosted") return route.fulfill({ contentType:"text/html", body:hosted });
    if (url.pathname === "/fr") return route.fulfill({ contentType:"text/html; charset=utf-8", body:`<style>input,select{display:block;width:300px;height:36px}</style>
      <form><select autocomplete="cc-type"><option>Visa</option><option value="MC">Mastercard</option></select>
      <input autocomplete="cc-number"><label>Cryptogramme visuel<input type=password maxlength=3></label>
      <fieldset><legend>Format de l’adresse</legend><input autocomplete="given-name"><input autocomplete="family-name">
      <input autocomplete="address-line1"><input autocomplete="address-line2"><input autocomplete="postal-code">
      <label>Ville<input name="address.city"></label><select autocomplete="country"><option>Germany</option><option value="FR">France</option></select></fieldset>
      <fieldset><legend>Livraison</legend><input autocomplete="address-line1"></fieldset></form>` });
    if (url.pathname === "/compact") return route.fulfill({ contentType:"text/html", body:compact });
    if (url.pathname === "/distinct") return route.fulfill({ contentType: "text/html",
      body: '<form>'+frame("cc-number")+'</form><form>'+frame("cc-csc")+'</form>' });
    if (url.pathname === "/ambiguous") return route.fulfill({ contentType: "text/html",
      body: '<form>'+frame("cc-number")+frame("cc-number")+'</form>' });
    if (url.pathname === "/two") return route.fulfill({ contentType: "text/html",
      body: '<style>input{width:300px;height:40px}</style>'+ '<form><input autocomplete="cc-number"><input autocomplete="billing address-line1"></form>'.repeat(2) });
    const html = url.host === "checkout.example" ? `
      <style>body{width:480px;margin:55px auto;font:15px system-ui}iframe,input,select{width:100%;height:42px;border:1px solid #ccc;padding:0;box-sizing:border-box}iframe{display:block}input{padding-left:12px}</style>
      <h2>Payment</h2><form>${frame("cc-number")}${frame("cc-exp")}${frame("cc-csc")}
      <section><h3>Informations de facturation</h3>
      <input autocomplete="billing name"><select autocomplete="billing country"><option value="DE">Germany</option><option value="FR">France</option></select>
      <input autocomplete="billing address-line1" oninput="if(!document.querySelector('#zip')) setTimeout(()=>this.insertAdjacentHTML('afterend','<input id=zip autocomplete=postal-code><input autocomplete=address-level2>'),40)">
      </section><input autocomplete="shipping address-line1" placeholder="Shipping">
      <iframe src="https://unrelated.example/cc-number"></iframe></form>` :
      `<style>body{margin:0}input{border:0;width:100%;height:40px;padding-left:12px;box-sizing:border-box;font:15px system-ui}</style>
      <input autocomplete="${url.pathname.slice(1)}" placeholder="${url.pathname.slice(1)}">`;
    return route.fulfill({ contentType: "text/html", body: html });
  });
  const go = async (path = "") => {
    await page.goto("https://checkout.example/" + path);
    await Promise.all(page.frames().map(frame => frame.waitForFunction(() => document.documentElement.dataset.lvFixtureReady)));
  };
  await go();
  const control = kind => page.frameLocator('[title="'+kind+'"]').locator("input");
  await control("cc-number").click();
  const menu = page.locator("[data-popup]");
  await menu.waitFor();
  const box = await menu.boundingBox();
  assert.ok(box.height > 100 && box.y + box.height <= 740);
  assert.ok(box.y >= (await page.locator('[title="cc-number"]').boundingBox()).y + 42);
  if (process.env.LV_SCREENSHOT) await page.screenshot({path: process.env.LV_SCREENSHOT});
  await menu.locator("button").filter({hasText: "4242"}).first().click();
  await page.waitForFunction(() => document.querySelector("#zip")?.value === "12345");
  assert.equal((await control("cc-number").inputValue()).replaceAll(" ", ""), "4242".repeat(4));
  assert.equal(await control("cc-exp").inputValue(), "07/32");
  assert.equal(await control("cc-csc").inputValue(), "123");
  assert.equal(await page.locator('[autocomplete="billing name"]').inputValue(), person.title);
  assert.equal(await page.locator("select").inputValue(), "FR");
  assert.equal(await page.locator('[autocomplete="billing address-line1"]').inputValue(), "1 Test Street");
  assert.equal(await page.locator('[autocomplete="address-level2"]').inputValue(), "Testville");
  assert.equal(await page.locator('[autocomplete="shipping address-line1"]').inputValue(), "");
  assert.equal(await page.frameLocator('iframe[src*="unrelated"]').locator("input").inputValue(), "");
  await go("compact");
  const compactNumber = page.locator('[autocomplete="cc-number"]');
  await sw.evaluate(() => { globalThis.openingOnce = true; });
  await page.evaluate(() => {
    for (const title of ["Livraison", "Shipping", "Versand", "Envío", "Spedizione", "Entrega"]) {
      document.forms[0].insertAdjacentHTML("beforeend",
        '<section aria-label="' + title + '"><input autocomplete="postal-code"></section>');
    }
  });
  const expiration = page.locator('[autocomplete="cc-exp"]');
  await expiration.evaluate(input => { input.placeholder = "MM / AA"; input.maxLength = 7; });
  await compactNumber.click();
  await menu.waitFor();
  const anchor = await page.locator("label").boundingBox();
  const loading = await menu.boundingBox();
  assert.ok(Math.abs(loading.x - anchor.x) < 1 && Math.abs(loading.y - anchor.y - anchor.height - 6) < 1);
  const ownCard = menu.locator("button").filter({hasText: "7777"}).first();
  await ownCard.waitFor();
  assert.equal((await menu.boundingBox()).x, loading.x);
  if (process.env.LV_COMPACT_SCREENSHOT) await page.screenshot({path: process.env.LV_COMPACT_SCREENSHOT});
  await ownCard.click();
  await page.waitForFunction(() => document.querySelector('[autocomplete="postal-code"]').value === "01234");
  assert.equal(await page.locator("select").inputValue(), "FR");
  assert.deepEqual(await page.locator("section input").evaluateAll(inputs => inputs.map(input => input.value)), Array(6).fill(""));
  assert.equal(await expiration.inputValue(), "07 / 32");
  assert.equal((await compactNumber.inputValue()).replaceAll(" ", ""), "7777".repeat(4));
  await go("fr");
  assert.equal(await page.locator('legend').first().textContent(), 'Format de l’adresse');
  await page.locator('[autocomplete="cc-number"]').click();
  await ownCard.waitFor();
  assert.equal(await ownCard.locator('[aria-label="Mastercard"]').count(), 1);
  await ownCard.click();
  await page.waitForFunction(() => document.querySelector('[autocomplete="cc-number"]').value);
  assert.deepEqual(await page.locator('select,input:not([autocomplete="cc-number"])').evaluateAll(nodes => nodes.map(node => node.value)),
    ['MC','123','Demo','Example','42 Example St','Suite 2','01234','Demo','FR','']);
  await go("compact");
  await sw.evaluate(() => { globalThis.failOnce = true; });
  await compactNumber.click();
  await ownCard.waitFor();
  await sw.evaluate(() => { globalThis.dropReveal = true; });
  await ownCard.click();
  await menu.getByText(/indisponibles|unavailable/i).waitFor();
  assert.equal(await compactNumber.inputValue(), "");
  await page.keyboard.press("Escape");
  await menu.waitFor({state:"detached"});
  await compactNumber.click();
  await ownCard.click();
  await page.waitForFunction(() => document.querySelector('[autocomplete="cc-number"]').value.length > 0);
  await go();
  await control("cc-number").click();
  await ownCard.click();
  await page.waitForFunction(() => document.querySelector("#zip")?.value === "01234");
  assert.equal(await page.locator('[autocomplete="billing address-line1"]').inputValue(), "42 Example St");
  assert.equal(await page.locator('[autocomplete="address-level2"]').inputValue(), "Demo");
  assert.equal(await page.locator('[autocomplete="shipping address-line1"]').inputValue(), "");
  await go("hosted");
  await control("cc-number").click();
  await ownCard.waitFor();
  const row = await page.locator(".row").boundingBox();
  const hostedBox = await menu.boundingBox();
  if (process.env.LV_HOSTED_SCREENSHOT) await page.screenshot({path: process.env.LV_HOSTED_SCREENSHOT});
  assert.ok(Math.abs(hostedBox.x - row.x) < 1 && hostedBox.y >= row.y + row.height + 5,
    JSON.stringify({row, hostedBox}));
  assert.equal(await page.frameLocator('[title="cc-number"]').locator("[data-popup]").count(), 0);
  await ownCard.click();
  await page.waitForFunction(() => document.querySelector("#country").textContent === "France" &&
    document.querySelector("#postal").value === "01234");
  assert.equal(await page.locator("#first").inputValue(), "Demo");
  assert.equal(await page.locator("#last").inputValue(), "Example");
  assert.equal(await control("cc-exp").inputValue(), "07/32");
  assert.equal(await control("cc-csc").inputValue(), "123");
  assert.deepEqual(await page.locator("fieldset input").evaluateAll(inputs => inputs.map(el => el.value)), ["", ""]);
  assert.equal(await page.locator('[type="search"]').inputValue(), "");
  assert.equal(await menu.count(), 0);
  if (process.env.LV_DETAILS_SCREENSHOT) await page.screenshot({path: process.env.LV_DETAILS_SCREENSHOT});
  await go("hosted");
  await page.evaluate(() => {
    document.querySelector("#first").value = "Existing";
    const choices = document.querySelector("#choices");
    choices.append(choices.lastElementChild.cloneNode(true));
    document.querySelector("#country").onkeydown = event => {
      if (event.key === "Escape") choices.hidden = true;
    };
  });
  await control("cc-exp").click();
  await ownCard.waitFor();
  const expiryBox = await menu.boundingBox();
  assert.equal(expiryBox.x, hostedBox.x);
  assert.equal(expiryBox.y, hostedBox.y);
  await ownCard.click();
  await page.waitForFunction(() => document.querySelector("#postal").value === "01234");
  await page.waitForFunction(() => document.querySelector("#country").getAttribute("aria-expanded") === "true" &&
    document.querySelector("#choices").hidden);
  assert.equal(await page.locator("#country").textContent(), "");
  assert.equal(await page.locator("#first").inputValue(), "Existing");
  // A country may be rendered only after searching. An unrelated billing
  // section without a form owner must stay untouched through late re-renders.
  await go("hosted");
  await page.evaluate(() => {
    const form = document.querySelector("form");
    const section = document.createElement("section");
    section.innerHTML = form.innerHTML;
    form.replaceWith(section);
    document.body.insertAdjacentHTML("beforeend", '<section><input id="outside" autocomplete="billing given-name"></section>');
    const country = document.querySelector("#country");
    const list = document.querySelector("#choices");
    const search = list.querySelector("input");
    const option = list.lastElementChild;
    option.remove();
    country.onclick = () => { list.hidden = false; };
    search.oninput = () => { if (search.value === "France") list.append(option); };
    list.onclick = event => { country.textContent = event.target.textContent; list.hidden = true; };
  });
  await control("cc-number").click();
  await ownCard.click();
  await page.waitForFunction(() => document.querySelector("#country").textContent === "France");
  assert.equal(await page.locator("#first").inputValue(), "Demo");
  assert.equal(await page.locator("#outside").inputValue(), "");
  for (const linked of [true, false]) {
    await go("hosted");
    await page.evaluate(linked => {
      const other = document.createElement("form");
      document.body.append(other);
      other.append(document.querySelector("#choices"));
      if (!linked) document.querySelector("#country").removeAttribute("aria-controls");
    }, linked);
    await control("cc-number").click();
    await ownCard.click();
    await page.locator("#choices").waitFor();
    await page.waitForTimeout(900);
    assert.equal(await page.locator("#country").textContent(), "");
    assert.equal(await page.locator("#choices input").inputValue(), "");
    assert.equal(await page.locator("#first").inputValue(), "Demo");
  }
  await go("two");
  const number = page.locator('[autocomplete="cc-number"]');
  await page.evaluate(() => {
    document.forms[0].id = "elsewhere";
    document.forms[1].insertAdjacentHTML("beforeend",
      '<input id="separate" autocomplete="cc-csc" form="elsewhere"><input id="moved" autocomplete="billing address-line1">');
    document.forms[1].elements[0].oninput = () => document.querySelector("#moved").setAttribute("form", "elsewhere");
  });
  await number.last().click();
  await menu.locator("button").filter({hasText: "4242"}).first().click();
  await page.waitForFunction(() => document.forms[1].elements[0].value.length);
  assert.equal(await number.first().inputValue(), "");
  assert.equal(await page.locator("#separate").inputValue(), "");
  assert.equal(await page.locator("#moved").inputValue(), "");
  assert.equal(await page.locator('[autocomplete="billing address-line1"]').first().inputValue(), "");
  assert.equal(await page.locator('[autocomplete="billing address-line1"]').nth(1).inputValue(), "1 Test Street");
  await go("ambiguous");
  const duplicate = page.frameLocator("iframe").first().locator("input");
  await duplicate.click();
  await menu.locator("button").filter({hasText: "4242"}).first().click();
  await page.waitForTimeout(600);
  assert.equal(await duplicate.inputValue(), "");
  assert.equal(await page.frameLocator("iframe").last().locator("input").inputValue(), "");
  await go("distinct");
  await control("cc-number").click();
  await menu.locator("button").filter({hasText: "4242"}).first().click();
  await page.waitForTimeout(600);
  assert.equal(await control("cc-number").inputValue(), "");
  assert.equal(await control("cc-csc").inputValue(), "");
  await go();
  await control("cc-exp").click();
  await menu.waitFor();
  // Target the originating document. Chromium may otherwise dispatch to a sibling frame.
  await control("cc-exp").focus();
  await page.frameLocator('[title="cc-exp"]').locator('input:focus[data-menu-ready]').waitFor();
  await ownCard.waitFor();
  await control("cc-exp").press("ArrowDown");
  await page.waitForFunction(() => {
    const popup = [...document.documentElement.children].find(el => el.shadowRoot?.querySelector("[data-popup]"));
    const selected = [...(popup?.shadowRoot.querySelectorAll("button") || [])].find(el => el.textContent.includes("7777"));
    return selected && getComputedStyle(selected).color === "rgb(255, 255, 255)";
  });
  await control("cc-exp").press("Escape");
  await menu.waitFor({state: "detached"});
  await sw.evaluate(() => chrome.storage.local.set({lv_prefs: {allowPaymentIframes: false}}));
  await page.reload();
  await control("cc-number").click();
  await page.waitForTimeout(300);
  assert.equal(await menu.count(), 0);
  console.log("Split payment, keyboard, billing, form isolation, ambiguous and disabled frames OK");
} finally {
  await browser?.close();
  await rm(fixture, {recursive:true,force:true});
}
