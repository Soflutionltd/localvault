<div align="center">

<a href="https://github.com/Soflutionltd/localvault/releases/latest"><img src="docs/assets/localvault-banner.png" width="100%" alt="LocalVault by Soflution. Your passwords. Your computer. Your control."></a>

### Download LocalVault

Windows and Linux 0.1.27 · [macOS 0.1.26](https://github.com/Soflutionltd/localvault/releases/tag/v0.1.26)

Upgrading from the earlier Tauri desktop app? Back up your vault first and install the new desktop app manually. The update feed below is for the GPUI desktop app.

<a href="https://github.com/Soflutionltd/localvault/releases/download/v0.1.26/LocalVault-GPUI-0.1.26-darwin-universal.dmg"><img src="docs/assets/download-mac.svg" width="212" alt="Download for Mac, Apple Silicon and Intel, universal DMG"></a>
<a href="https://github.com/Soflutionltd/localvault/releases/download/v0.1.27/LocalVault-GPUI-0.1.27-windows-x86_64.exe"><img src="docs/assets/download-windows.svg" width="212" alt="Download for Windows, 64-bit x64, EXE installer"></a>
<a href="https://github.com/Soflutionltd/localvault/releases/download/v0.1.27/LocalVault-GPUI-0.1.27-linux-x86_64.AppImage"><img src="docs/assets/download-linux.svg" width="212" alt="Download for Linux, 64-bit x64, AppImage"></a>

[Windows MSI](https://github.com/Soflutionltd/localvault/releases/download/v0.1.27/LocalVault-GPUI-0.1.27-windows-x86_64.msi) &nbsp; · &nbsp; [Debian / Ubuntu](https://github.com/Soflutionltd/localvault/releases/download/v0.1.27/LocalVault-GPUI-0.1.27-linux-x86_64.deb) &nbsp; · &nbsp; [Windows, Linux and browser checksums](https://github.com/Soflutionltd/localvault/releases/download/v0.1.27/SHA256SUMS.txt) &nbsp; · &nbsp; [Latest release](https://github.com/Soflutionltd/localvault/releases/latest)

**A free, local-first password manager. No cloud account. No subscription.**

</div>

### LocalVault in 30 seconds

https://github.com/user-attachments/assets/3e96ca47-b035-4c5f-9c4a-d23780b2ee55

<div align="center">

<sub>Unmute the player to hear the original soundtrack.</sub>

## LocalVault in your browser

Your passwords live in an encrypted vault on your computer. Sign in and fill forms without leaving the page.

<table align="center">
  <tr>
    <td align="center" valign="top">
      <a href="docs/assets/localvault-autofill.webp"><img src="docs/assets/thumb-autofill.webp" width="188" alt="Work and personal logins for the same site"></a><br>
      <sub>Pick the right account</sub>
    </td>
    <td align="center" valign="top">
      <a href="docs/assets/localvault-generator.webp"><img src="docs/assets/thumb-generator.webp" width="188" alt="Password length, number and symbol options"></a><br>
      <sub>Generate a password</sub>
    </td>
    <td align="center" valign="top">
      <a href="docs/assets/localvault-verification.webp"><img src="docs/assets/thumb-verification.webp" width="188" alt="A six-digit code with a Fill button"></a><br>
      <sub>Fill a one-time code</sub>
    </td>
  </tr>
</table>

<table align="center">
  <tr>
    <td align="center" valign="top">
      <a href="docs/assets/localvault-identities.webp"><img src="docs/assets/thumb-identities.webp" width="188" alt="Saved contact and shipping details"></a><br>
      <sub>Fill a shipping address</sub>
    </td>
    <td align="center" valign="top">
      <a href="docs/assets/localvault-vaults.webp"><img src="docs/assets/thumb-vaults.webp" width="188" alt="Personal and Work vaults selected for this browser"></a><br>
      <sub>Choose which vaults to use</sub>
    </td>
  </tr>
</table>

[Switch from 1Password](#switch-from-1password) &nbsp; · &nbsp; [Features](#features) &nbsp; · &nbsp; [Security](#security) &nbsp; · &nbsp; [Developers](#developers) &nbsp; · &nbsp; [License](#license)

</div>

## What if your password manager went offline?

With LocalVault, you can still unlock your vault, find a login, generate a password and get a verification code. Try it in airplane mode. Your computer has everything it needs.

LocalVault stores your encrypted items on your own device. You can keep a single copy on one computer, pair devices over Wi-Fi or share a vault with your team. None of those choices requires a Soflution account.

## Switch from 1Password

1. **Create a vault.** Choose a master password, generate a recovery code and store the recovery kit somewhere safe, away from your computer.
2. **Bring your logins over.** Open the import preview for a 1Password `.1pux` export. Keep your existing vaults separate or bring them into one vault. The importer handles custom fields, tags, favorites, one-time codes and attachments.
3. **Check before you switch.** Compare a few important items, open an attachment and test a sign-in. Make an encrypted backup before retiring your old password manager.

> **Keep exports private.** A `.1pux` or CSV export can contain readable passwords. Keep it out of shared folders and remove the unencrypted copy once you've verified the import.

Coming from somewhere else? LocalVault also reads [CSV files](crates/vault-core/src/import_csv.rs), [Credential Exchange Format](crates/vault-core/src/import_cxf.rs) and [Google Authenticator transfer QR codes](crates/vault-core/src/import_gauth.rs).

## Features

### One site, two accounts

Use a personal account and a work account on the same website? Choose the one you want in the sign-in form. The [browser extension](apps/chrome-extension) works with LocalVault Desktop in Chrome, Brave, Edge and other Chromium browsers.

- **Sign in** with passwords or passkeys on supported sites. Fill verification codes even when a site gives each digit its own box.
- **Sign up** with a generated password. Save the new login or update an existing one when you change a password.
- **Fill forms** with saved identities and payment cards. Choose which vaults the browser can access.
- **Use the keyboard.** Press <kbd>⌘</kbd> + <kbd>Shift</kbd> + <kbd>L</kbd> on Mac or <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>L</kbd> on Windows and Linux to request autofill.

**Browser setup:** Install [LocalVault Desktop](#download-localvault) first. Use the [Chrome Web Store](https://chromewebstore.google.com/detail/localvault/dklehdpjfphipppijcanlfhklnammneb) for automatic browser updates. For a manual installation, download [LocalVault Browser Extension 0.2.149](https://github.com/Soflutionltd/localvault/releases/download/v0.1.27/LocalVault-Browser-Extension.zip), extract the ZIP and [load the folder](apps/desktop/README.md#chrome) containing `manifest.json`. Use one installation method per browser profile.

**Choose a vault in your browser.** The extension remembers your selection across restarts. If that vault becomes unavailable, suggestions stop until you reconnect or choose another vault. Choose **All vaults** to see suggestions from every enabled vault you can access.

### Everything that goes with a login

Keep a recovery code next to a login, a receipt with a software license or an encrypted attachment with a secure note. Search across accounts, organize items with tags and favorites, or archive what you no longer use.

- **Personal:** logins, passkeys, one-time codes, identities, cards, bank details, secure notes and Wi-Fi credentials.
- **Work:** API credentials, SSH keys, servers, databases, software licenses and custom fields.
- **Password health:** find weak or reused passwords, insecure HTTP addresses and sites where two-factor authentication is available. Online breach checks are optional.

### Share one vault, keep the rest private

Create a separate vault for a project or household. Exchange a public identity card, choose **Editor**, **Read-only** or **Autofill-only**, then send the invitation. Your other vaults stay separate.

Removing a member rotates the vault key. The change reaches other devices when they sync. It cannot erase information someone already copied. Change shared passwords when access ends.

### Move between devices and recover from a loss

- **Pair devices** with a QR code. Sync directly on a local network, use an encrypted relay connection across networks or exchange encrypted changes through a folder you choose.
- **Back up independently of sync.** Save an encrypted backup, keep rotating snapshots in a configured backup folder or use a trusted device as a backup guardian.
- **Recover offline.** A recovery code can help you regain access to an existing vault or a compatible backup. The code alone cannot recreate a missing vault.
- **Mobile:** explore the [Flutter client for iOS and Android](apps/mobile), [iOS AutoFill provider](apps/mobile/ios/LocalVaultAutofill) and [Rust bindings](crates/vault-ffi). The download buttons above are for desktop.

## Security

**What does “local” mean?** Your primary vault lives on your device. LocalVault encrypts item contents before writing them to SQLite. You do not need a hosted vault or a remote sign-in to unlock it.

**Does LocalVault use the network?** Yes. Desktop settings enable local sync and remote relay support by default. You can turn off relay sync for local network pairing. If you select a cloud-backed sync folder, that provider handles the encrypted files. Updates and optional breach checks also use the network. See the [desktop defaults](apps/desktop/src-tauri/src/settings.rs) and [sync implementation](crates/vault-sync/src/lib.rs).

### Follow the code

| What it protects | How it works | Source |
| :--- | :--- | :--- |
| Master password | Argon2id derives a key using a salt. Defaults: 64 MiB, three passes, four lanes. | [Key derivation](crates/vault-core/src/kdf.rs) |
| Saved items | XChaCha20-Poly1305 encrypts and authenticates the contents. | [Cryptography](crates/vault-core/src/crypto.rs) · [Storage](crates/vault-core/src/store.rs) |
| Shared vaults | X25519 protects shared keys. Ed25519 signatures authenticate identities and signed messages. | [Sharing](crates/vault-core/src/store.rs) · [Sync](crates/vault-sync) |
| Browser connection | A native messaging host connects the extension to the desktop app over an encrypted local channel. | [Native host](crates/vault-native-host) |
| An unattended computer | Configurable automatic locking, clipboard clearing and Touch ID on supported Macs. | [Desktop settings](apps/desktop/src-tauri/src/settings.rs) |
| Recovery | Encrypted backups, an offline recovery code and snapshots before in-app updates. | [Backups](crates/vault-sync/src/backup.rs) · [Recovery](crates/vault-core/src/store.rs) |

Found a security issue? **Please report it privately** using the [security policy](SECURITY.md). Never post a vault, recovery code or real credentials in a public issue.

## Developers

**The vault core is 100% Rust.** The same [Rust library](crates/vault-core) handles cryptography, storage, migration, passkeys and one-time codes. It inherits the workspace rule that forbids unsafe Rust in that crate. The [desktop app](apps/desktop) uses Tauri and the system WebView. The desktop UI and browser extension use web technologies; the mobile clients use Dart and Swift.

- [Command-line interface](crates/vault-cli) for working with LocalVault from the terminal.
- [Local MCP server](crates/vault-mcp) for compatible assistants. It is disabled by default. Only connect clients you trust with the data they receive.
- [Core tests](crates/vault-core/src/tests.rs) and [continuous integration](.github/workflows/ci.yml) for the Rust workspace and browser extension.

<details>
<summary><strong>Run the desktop app and tests from source</strong></summary>

Install Rust 1.91 or newer, Node.js for the extension tests and the [Tauri prerequisites for your system](https://v2.tauri.app/start/prerequisites/). From the repository root:

```sh
cargo build -p vault-desktop -p vault-native-host
cargo run -p vault-desktop
```

```sh
cargo test --workspace
node --test apps/chrome-extension/detect.test.cjs
```

The [desktop guide](apps/desktop/README.md) covers local development on Mac. For packaging, see the [release workflow](.github/workflows/release.yml).

</details>

## License

LocalVault is **source available** under the [PolyForm Shield License 1.0.0](LICENSE). You can inspect the code, use it for personal or internal business purposes and contribute changes. The license restricts competing products and services. See the [contributor agreement](CLA.md) before submitting a pull request.

<details>
<summary>Platform and browser icons</summary>

The icons represent desktop platforms, mobile projects, browser integrations and import sources. They do not imply endorsement or an extension for every browser shown.

The Android robot is reproduced or modified from work created and shared by Google and used according to terms described in the [Creative Commons 3.0 Attribution License](https://creativecommons.org/licenses/by/3.0/). Android and Google Chrome are trademarks of Google LLC.

</details>

---

<div align="center">

<a href="https://soflution.com/"><img src="docs/assets/soflution-logo.png" width="54" alt="Soflution"></a>

### Made with ❤️ by [Soflution](https://soflution.com/)

Want to help? [Report a bug](https://github.com/Soflutionltd/localvault/issues) with a fictional example, suggest a feature or share LocalVault with someone who wants to keep their passwords offline.

[Soflution on GitHub](https://github.com/Soflutionltd) &nbsp; · &nbsp; [@Soflutionltd on X](https://x.com/Soflutionltd) &nbsp; · &nbsp; [Website](https://soflution.com/) &nbsp; · &nbsp; [Back to downloads](https://github.com/Soflutionltd/localvault/releases/latest)

</div>
