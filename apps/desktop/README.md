# LocalVault on Mac and Chrome

The app and the extension talk only on this machine. There is no server, no HTTP port, and no online account. The vault is `~/.localvault/vault.db`. Wi-Fi sync uses the local network. See the repository README for the product and the license.

## Mac app

From the repository root:

```bash
cargo build -p vault-desktop -p vault-native-host
cargo run -p vault-desktop
```

On the first launch, create the vault with a master password of at least 8 characters. Key derivation takes a few seconds. Touch ID stores that password in the Keychain for later unlocks. The vault locks after 5 minutes without activity. A copied secret is cleared from the clipboard after 30 seconds, if the clipboard still holds that secret.

The main screen creates a personal or shared vault, searches items, saves a login with a TOTP secret, generates a password, imports a 1Password CSV, shows a Wi-Fi pairing QR code, and prepares a vault invitation from someone else's card.

A signed and notarized app, with the macOS AutoFill extension (Soflution certificate and profiles required):

```bash
./apps/desktop/scripts/build-macos-app.sh
```

`cargo tauri build` also works for a local test, but the app it makes has no macOS AutoFill extension.

## Chrome

1. Open `chrome://extensions`.
2. Turn on developer mode.
3. Load the unpacked extension from `apps/chrome-extension`.
4. Copy the extension id shown under LocalVault (32 letters from a to p).
5. In the app, give the path of `vault-native-host` and that id, then install the Chrome host.
6. Accept the host the first time it connects.
7. Reload the extension.

On a login field, a suggestion opens in a closed shadow DOM. Nothing is filled when the page loads. A click fills the username and password, then clicks Next, Continue, Sign in, or Log in. That click is skipped for a CAPTCHA, a signup form, an empty required field, or a form that posts to another registrable domain. The choice is remembered for 45 seconds so a TOTP code can follow. Frames from another origin are ignored.

## Checks

```bash
cargo test -p vault-desktop -p vault-native-host
node --test apps/chrome-extension/detect.test.cjs
cd apps/desktop && npm install && npx tsc --noEmit
```
