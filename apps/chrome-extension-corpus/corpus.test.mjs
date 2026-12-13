// Replays every saved page of pages/ in a throwaway browser with the real LocalVault extension loaded, and checks
// what the extension makes of each field: the menu it would open (data-lv-group: login, totp, identity, card or
// ignore) and, when given, the precise kind of field (data-lv-kind). A page joins the corpus with every
// suggestion bug: the same mistake cannot come back unnoticed.
import assert from 'node:assert/strict';
import { readdirSync } from 'node:fs';
import { after, before, test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { startTestSession } from 'rocketwright/testing';

const extension = fileURLToPath(new URL('../chrome-extension', import.meta.url));
const pagesDir = fileURLToPath(new URL('./pages', import.meta.url));
const pages = readdirSync(pagesDir).filter((name) => name.endsWith('.html')).sort();

// Runs in the extension's own space: what it decided for each field, next to what the page expects.
const READ_DECISIONS = `
  const decisions = globalThis.__localVaultAnalyzePageFields();
  const seen = new Set(decisions.map((d) => d.element));
  const describe = (el) => el.getAttribute('aria-label') || el.labels?.[0]?.textContent?.trim() || el.placeholder || el.name || el.id || el.tagName;
  const rows = decisions
    .filter((d) => d.element.hasAttribute('data-lv-group'))
    .map((d) => ({ field: describe(d.element), group: d.group, kind: d.kind,
      expectedGroup: d.element.getAttribute('data-lv-group'), expectedKind: d.element.getAttribute('data-lv-kind') }));
  const missing = [...document.querySelectorAll('[data-lv-group]')].filter((el) => !seen.has(el)).map(describe);
  return { rows, missing };
`;

let session;
before(async () => {
  session = await startTestSession({ extensions: [extension], serve: pagesDir });
});
after(async () => {
  await session?.close();
});

test('the corpus has pages', () => {
  assert.ok(pages.length >= 20, `only ${pages.length} pages in the corpus`);
});

for (const name of pages) {
  test(name, async () => {
    const page = await session.open(name);
    try {
      const { rows, missing } = await page.inExtension('LocalVault', READ_DECISIONS, 8000);
      assert.deepEqual(missing, [], `fields the extension did not see at all: ${missing.join(', ')}`);
      assert.ok(rows.length > 0, 'the page has no field marked with data-lv-group');
      const wrong = rows
        .filter((r) => r.group !== r.expectedGroup || (r.expectedKind && r.kind !== r.expectedKind))
        .map((r) => `"${r.field}": got ${r.group}/${r.kind}, expected ${r.expectedGroup}${r.expectedKind ? `/${r.expectedKind}` : ''}`);
      assert.deepEqual(wrong, [], `\n${wrong.join('\n')}`);
    } finally {
      await page.close();
    }
  });
}
