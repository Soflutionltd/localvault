# LocalVault

A password manager that stays on your machines. The vault is a file on disk. The Mac app, the Chrome extension, and the iPhone app sync over the local Wi-Fi. There is no account, no mail server, and no relay.

## What it does

- Encrypted vault (Argon2id, XChaCha20-Poly1305). One master password.
- Logins, notes, and TOTP.
- Shared vaults. Access is a file you send yourself, then removed on the next contact.
- Chrome fills the page and can press the next button.
- iPhone app and a credential provider extension.

## Share a vault

1. The other person shows their card (a QR code or text). It contains public keys only.
2. You paste the card, type their email as a label, and choose read-only or editor.
3. You send the invitation file yourself.
4. They import it. Items arrive the next time both devices are on the same Wi-Fi.
5. Remove revokes the key. The vault disappears from their app on the next contact.

A Mac and an iPhone of the same person are two members. A copy that was already decrypted stays on a device that never syncs again.

## Build

Rust 1.91 or newer.

```bash
cargo test --workspace
cargo run -p vault-desktop
```

The Mac installer is `cargo tauri build` inside `apps/desktop`. The iPhone project is `apps/ios`. Chrome loads `apps/chrome-extension` unpacked, then the app installs the native host.

The vault file is `~/.localvault/vault.db`.

## License

Apache License 2.0. See [LICENSE](LICENSE).
