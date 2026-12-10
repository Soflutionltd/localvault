# Security Policy

## Cryptographic Design

LocalVault is built around a 100% Rust core (`unsafe_code = "forbid"` at the workspace level) with zero cloud dependency:

- **Key Derivation**: Argon2id (`v0x13`, 64 MiB memory, 3 iterations, parallelism 4, 256-bit key).
- **Authenticated Encryption**: XChaCha20-Poly1305 with 192-bit random nonces (`getrandom` OS CSPRNG) and Associated Authenticated Data (AAD).
- **Vault Sharing & Revocation**: X25519 ephemeral key wrapping of Data Encryption Keys (DEKs) + Ed25519 identity signatures. Revoking a member rotates keys and removes access on the next sync.
- **Memory Hygiene**: Sensitive buffers and derived keys are wrapped with `zeroize` / `Zeroizing` to wipe secret material on drop.
- **Browser & AI Agent IPC**: End-to-end encrypted local IPC (X25519 + XChaCha20-Poly1305) with explicit per-host trust approval.
- **Storage**: Single encrypted SQLite database on disk (`~/.localvault/vault.db`) with strict `0600` file permissions on Unix systems.

## Reporting a Vulnerability

If you discover a security vulnerability in LocalVault, **please do not open a public GitHub issue**.

Instead, report it privately using [GitHub Security Advisories](https://github.com/Soflutionltd/localvault/security/advisories/new) or email **security@soflution.com**.

Please include:
- A clear description of the vulnerability and potential impact
- Minimal steps to reproduce or a proof of concept
- Affected version(s) and platform (macOS, Linux, Windows, browser extension, mobile)

We aim to acknowledge reports within 48 hours and publish a coordinated fix as quickly as possible.
