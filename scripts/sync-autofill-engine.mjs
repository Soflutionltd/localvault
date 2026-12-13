// Copies the shared autofill engine (packages/autofill-engine) into every browser extension, or with --check
// fails when a copy differs from the source. The extensions load their copy: a browser cannot load a file from
// outside the extension's folder.
import { copyFileSync, readFileSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const source = join(root, 'packages/autofill-engine');
const files = ['detect.js', 'fields.js'];
const targets = ['apps/chrome-extension', 'apps/mobile/ios/LocalVaultSafari/Resources'];
const check = process.argv.includes('--check');

const stale = [];
for (const target of targets) {
  for (const file of files) {
    const from = join(source, file);
    const to = join(root, target, file);
    let current = null;
    try { current = readFileSync(to, 'utf8'); } catch { /* missing: copied below, or reported */ }
    if (current === readFileSync(from, 'utf8')) continue;
    if (check) stale.push(relative(root, to));
    else copyFileSync(from, to);
  }
}
if (stale.length) {
  console.error(`These copies differ from packages/autofill-engine: ${stale.join(', ')}.\nRun: node scripts/sync-autofill-engine.mjs`);
  process.exit(1);
}
console.log(check ? 'Autofill engine copies are up to date.' : 'Autofill engine copied into every extension.');
