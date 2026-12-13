# Extension page corpus

Saved pages replayed in a throwaway browser with the real LocalVault extension loaded. For every field marked
`data-lv-group` (and optionally `data-lv-kind`), the test checks what the extension decides: the menu it would
open (`login`, `totp`, `identity`, `card` or `ignore`) and the precise kind of field.

```bash
npm install
npx rocketwright install-browser   # once
npm test
```

Every suggestion bug adds a page here before it is fixed. Pages are simplified copies written by hand: the
form and the text around it, never a real name, e-mail, phone number or value typed by someone.
