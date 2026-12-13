// Builds the Firefox edition of the browser extension from apps/chrome-extension: same code, a manifest
// rewritten for Firefox (background scripts instead of a service worker, add-on id, no Chrome-only keys).
// Output: dist/firefox-extension (folder) and dist/localvault-firefox-<version>.zip (for addons.mozilla.org).
import { cpSync, readFileSync, rmSync, writeFileSync, mkdirSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const source = join(root, 'apps/chrome-extension');
const distDir = join(root, 'dist');
const out = join(distDir, 'firefox-extension');

// Must match FIREFOX_EXTENSION_ID in crates/vault-native-host: the desktop app allows this id only.
const FIREFOX_ID = 'localvault@soflution.com';
// Firefox 142 (desktop and Android) is the first to read data_collection_permissions; it also runs content
// scripts in the page's own world ("world": "MAIN", since 128).
const MIN_FIREFOX = '142.0';
const CHROME_ONLY_PERMISSIONS = new Set(['favicon']);

execFileSync(process.execPath, [join(root, 'scripts/sync-autofill-engine.mjs'), '--check'], { stdio: 'inherit' });

rmSync(out, { recursive: true, force: true });
mkdirSync(distDir, { recursive: true });
cpSync(source, out, { recursive: true });

const manifest = JSON.parse(readFileSync(join(source, 'manifest.json'), 'utf8'));
if (!manifest.background?.service_worker) throw new Error('Expected a service_worker background in the Chrome manifest.');
delete manifest.key;
manifest.background = { scripts: [manifest.background.service_worker] };
manifest.permissions = manifest.permissions.filter((permission) => !CHROME_ONLY_PERMISSIONS.has(permission));
if (manifest.options_page) {
  manifest.options_ui = { page: manifest.options_page, open_in_tab: true };
  delete manifest.options_page;
}
manifest.browser_specific_settings = {
  gecko: {
    id: FIREFOX_ID,
    strict_min_version: MIN_FIREFOX,
    // Nothing leaves the computer: the extension talks only to the LocalVault app through native messaging.
    data_collection_permissions: { required: ['none'] },
  },
};
writeFileSync(join(out, 'manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`);

const zipPath = join(distDir, `localvault-firefox-${manifest.version}.zip`);
rmSync(zipPath, { force: true });
execFileSync('zip', ['-qr', '-X', zipPath, '.', '-x', '.*'], { cwd: out, stdio: 'inherit' });
console.log(`Firefox extension ${manifest.version}: ${out}\nPackage: ${zipPath}`);
