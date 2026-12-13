# LocalVault autofill engine

The part of the browser extensions that reads a page: which fields are visible, what their labels and the text
around them say (`fields.js`), and what kind of field each one is (`detect.js`). Chrome, Firefox and Safari run
the same copy.

Edit the files here only, then copy them into every extension:

```bash
node scripts/sync-autofill-engine.mjs          # copy into the extensions
node scripts/sync-autofill-engine.mjs --check  # fail if a copy differs (CI)
node --test packages/autofill-engine/detect.test.cjs  # unit tests of the rules
```

The page corpus in `apps/chrome-extension-corpus` replays saved pages with the real extension on every push.
