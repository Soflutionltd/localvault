<div align="center">

<a href="https://github.com/Soflutionltd/localvault/releases/latest">
  <img src="docs/assets/hero-banner.svg" alt="LocalVault — Local-first password manager powered by a 100% Rust core" width="100%" />
</a>

<br />
<br />

<!-- Top Metrics & Downloads Counter -->
<p>
  <a href="https://github.com/Soflutionltd/localvault/releases">
    <img src="https://img.shields.io/github/downloads/Soflutionltd/localvault/total?style=for-the-badge&logo=github&label=Total%20Downloads&color=2563EB&labelColor=0F172A" alt="Total Downloads" />
  </a>
  <a href="https://github.com/Soflutionltd/localvault/releases/latest">
    <img src="https://img.shields.io/github/v/release/Soflutionltd/localvault?style=for-the-badge&label=Latest%20Release&color=0891B2&labelColor=0F172A" alt="Latest Release" />
  </a>
  <a href="#-100-rust-core--built-for-speed">
    <img src="https://img.shields.io/badge/Core-100%25%20Rust%20(%23!%5Bforbid(unsafe)%5D)-EA580C?style=for-the-badge&logo=rust&logoColor=white&labelColor=0F172A" alt="100% Rust Core" />
  </a>
  <a href="https://github.com/Soflutionltd/localvault/actions/workflows/ci.yml">
    <img src="https://img.shields.io/github/actions/workflow/status/Soflutionltd/localvault/ci.yml?branch=main&style=for-the-badge&label=CI%20macOS%20%7C%20Linux%20%7C%20Windows&labelColor=0F172A" alt="CI Status" />
  </a>
  <a href="LICENSE">
    <img src="https://img.shields.io/badge/License-PolyForm%20Shield%201.0.0-10B981?style=for-the-badge&labelColor=0F172A" alt="PolyForm Shield 1.0.0 License" />
  </a>
</p>

<h3>The local-first, zero-cloud password manager engineered in Rust.</h3>

<p>
  <strong>No cloud accounts. No monthly subscription. No Electron bloat.</strong><br />
  Your encrypted vault lives on your own disk and syncs directly across your devices over Wi-Fi.<br />
  <sub>Built by <a href="https://soflution.com"><strong>Soflution</strong></a> · <a href="https://x.com/Soflutionltd">X (@Soflutionltd)</a> · <a href="https://github.com/Soflutionltd">GitHub</a></sub>
</p>

<br />

<!-- Download Buttons for macOS, Linux, Windows -->
<p>
  <a href="https://github.com/Soflutionltd/localvault/releases/latest">
    <img src="https://img.shields.io/badge/Download%20for%20macOS-Apple%20Silicon%20%26%20Intel%20(.dmg)-2563EB?style=for-the-badge&logo=apple&logoColor=white&labelColor=0F172A" alt="Download LocalVault for macOS" height="40" />
  </a>
  &nbsp;
  <a href="https://github.com/Soflutionltd/localvault/releases/latest">
    <img src="https://img.shields.io/badge/Download%20for%20Linux-AppImage%20%26%20.deb-0D9488?style=for-the-badge&logo=linux&logoColor=white&labelColor=0F172A" alt="Download LocalVault for Linux" height="40" />
  </a>
  &nbsp;
  <a href="https://github.com/Soflutionltd/localvault/releases/latest">
    <img src="https://img.shields.io/badge/Download%20for%20Windows-Installer%20(.exe%20%2F%20.msi)-0284C7?style=for-the-badge&logo=windows&logoColor=white&labelColor=0F172A" alt="Download LocalVault for Windows" height="40" />
  </a>
</p>

<p>
  <a href="#-download">All Installers &amp; Checksums</a> ·
  <a href="#-why-localvault">Why LocalVault</a> ·
  <a href="#-100-rust-core--built-for-speed">Rust Performance</a> ·
  <a href="#-verifiable-security--cryptography">Security</a> ·
  <a href="#-reliability--data-durability">Reliability</a> ·
  <a href="#-complete-ecosystem">Ecosystem</a> ·
  <a href="#-build-from-source">Build from Source</a>
</p>

</div>

---

<div align="center">
  <img src="docs/assets/app-showcase.svg" alt="LocalVault Desktop App and Browser Extension Showcase" width="100%" />
</div>

---

## 📦 Download

All official installers and SHA-256 checksums are published on [GitHub Releases](https://github.com/Soflutionltd/localvault/releases/latest).

| Platform | Package Formats | Architecture | Notes | Download |
| :--- | :--- | :--- | :--- | :--- |
| **macOS** | `.dmg` | Apple Silicon (`arm64`) & Intel (`x86_64`) | macOS 12+ · Touch ID & Keychain support | [**Download for macOS →**](https://github.com/Soflutionltd/localvault/releases/latest) |
| **Linux** | `.AppImage`, `.deb` | `x86_64` | Native GTK / WebKitGTK · XDG autostart | [**Download for Linux →**](https://github.com/Soflutionltd/localvault/releases/latest) |
| **Windows** | `.exe` (NSIS), `.msi` | `x86_64` | Windows 10 / 11 · Native WebView2 | [**Download for Windows →**](https://github.com/Soflutionltd/localvault/releases/latest) |
| **Browser Extension** | Chrome · Brave · Edge · Chromium | All desktop OS | Persistent native port · Autofill & TOTP | [**Download Extension →**](https://github.com/Soflutionltd/localvault/releases/latest) |
| **Mobile** | iOS & Android | ARM64 | Credential Provider + Wi-Fi P2P sync | [`apps/mobile`](apps/mobile) · [`apps/ios`](apps/ios) |

> **Note:** Linux and Windows release bundles are built automatically by the [multi-platform Release workflow](.github/workflows/release.yml) starting with the next tagged release (prior `v0.1.0` ships macOS `.dmg` only). You can also compile natively on all three platforms in seconds via [Build from Source](#-build-from-source).

---

## 💡 Why LocalVault?

Most modern password managers force a false trade-off: either hand your entire digital life to a centralized cloud vendor (with recurring subscriptions, vendor lock-in, and high-value server breaches) or settle for clunky, dated tools that lack autofill, mobile sync, and team sharing.

**LocalVault gives you the polish of a modern password manager while keeping 100% physical sovereignty over your vault.**

| Capability | **LocalVault** | Typical Cloud / Electron Managers |
| :--- | :--- | :--- |
| **Where your vault lives** | Single encrypted SQLite file on **your disk** (`~/.localvault/vault.db`) | Vendor cloud servers (centralized honeypot) |
| **Account or subscription required** | **Never** — free & source-available (`PolyForm Shield 1.0.0`) | Mandatory account + recurring per-seat fee |
| **Core engine** | **100% Rust** (`unsafe_code = "forbid"`) | JavaScript / Electron / closed-source runtime |
| **Desktop installer size** | **10.97 MB** (measured on macOS `v0.1.0` `.dmg`) | ~120–200 MB (estimated typical Electron bundles) |
| **Works 100% offline forever** | **Yes** — zero network required to unlock, edit, or search | Often degraded or locked behind cloud auth |
| **Device-to-device sync** | Direct **end-to-end encrypted Wi-Fi LAN P2P** (or your own folder) | Vendor servers required |
| **Shared team vaults & revocation** | Built-in **X25519 + Ed25519** cryptographic invites & instant key revocation | Paid team tier on vendor infrastructure |
| **Browser extension speed** | **Persistent native port** + memory-only session cache (instant paint) | Cloud sync latency / heavy background scripts |
| **AI agent integration (MCP)** | **Native local MCP server** (`vault-mcp`) with explicit opt-in & per-vault scoping | Rarely native or requires cloud tokens |
| **1Password migration** | Native **`.1pux`** (vaults, categories, TOTP, tags, attachments) & **CSV** import | Varies |

---

## ⚡ 100% Rust Core — Built for Speed

<div align="center">
  <img src="docs/assets/performance-comparison.svg" alt="LocalVault Performance and Footprint Comparison" width="100%" />
</div>

Every single performance-critical and security-critical component of LocalVault is written in **100% safe Rust** (`edition = "2024"`, `[workspace.lints.rust] unsafe_code = "forbid"`):

- **`vault-core`**: Cryptographic primitives (Argon2id, XChaCha20-Poly1305, X25519, Ed25519, HKDF), encrypted SQLite store, `.1pux` / CSV importers, TOTP RFC 6238 engine, password generator, and recovery flows.
- **`vault-sync`**: Peer-to-peer Wi-Fi LAN synchronization (Iroh) and conflict-free offline folder sync.
- **`vault-native-host`**: Encrypted local IPC bridge between your browser extension and the desktop app using a persistent native port.
- **`vault-cli`**: Fast native command-line interface for automation, scripting, password generation, and TOTP codes.
- **`vault-mcp`**: Model Context Protocol server exposing strictly scoped, opt-in vault access to local AI coding assistants.
- **`vault-ffi`**: UniFFI Rust bindings powering the mobile apps with the exact same cryptographic engine.
- **`vault-desktop` (`src-tauri`)**: Lightweight Tauri 2 native host using the OS system WebView — **no bundled Chromium, no Node.js runtime, no Electron overhead**.

> **Full architectural transparency:** While the entire backend, cryptography, storage, sync, IPC, CLI, and MCP engine is **100% Rust**, the desktop UI renders inside the OS native WebView (HTML/CSS/JS), the browser extension uses standard browser JS/CSS (required by Chrome/Brave/Edge), and the mobile client uses Flutter/Swift wired directly to our Rust `vault-ffi` core.

---

## 🔐 Verifiable Security & Cryptography

<div align="center">
  <img src="docs/assets/architecture.svg" alt="LocalVault Zero-Cloud Security and Architecture Diagram" width="100%" />
</div>

Security in LocalVault is verifiable directly in the source code — not hidden behind marketing claims:

| Layer | Implementation | Source |
| :--- | :--- | :--- |
| **Key Derivation (KDF)** | **Argon2id `v0x13`** — 64 MiB memory, 3 iterations, 4 parallel lanes, 256-bit KEK | [`crates/vault-core/src/kdf.rs`](crates/vault-core/src/kdf.rs) |
| **Authenticated Encryption** | **XChaCha20-Poly1305** AEAD with 192-bit OS CSPRNG nonces (`getrandom`) & strict AAD binding | [`crates/vault-core/src/crypto.rs`](crates/vault-core/src/crypto.rs) |
| **Shared Vaults & Revocation** | Ephemeral **X25519** DEK wrapping + **Ed25519** signatures; revoking a member rotates keys and purges access on next sync | [`crates/vault-core/src/crypto.rs`](crates/vault-core/src/crypto.rs) |
| **Memory Hygiene** | Sensitive key material wrapped in `zeroize` / `Zeroizing` and wiped on drop or lock | Workspace-wide |
| **Rust Safety Guarantee** | `unsafe_code = "forbid"` enforced across the entire Cargo workspace | [`Cargo.toml`](Cargo.toml) |
| **Browser & MCP IPC** | End-to-end encrypted local channel (**X25519 + XChaCha20-Poly1305**) with explicit user approval per host key | [`crates/vault-native-host/src/lib.rs`](crates/vault-native-host/src/lib.rs) |
| **Clipboard Protection** | Auto-clear timer + macOS concealed pasteboard markers (`TransientType`, `ConcealedType`, `AutoGeneratedType`) | [`apps/desktop/src-tauri/src/macos.rs`](apps/desktop/src-tauri/src/macos.rs) |
| **Lock & Rate Limiting** | Auto-lock on idle, sleep, or screen lock; IPC unlock rate limiting; Touch ID + Keychain on macOS | [`apps/desktop/src-tauri/src/lib.rs`](apps/desktop/src-tauri/src/lib.rs) |
| **Strict Desktop CSP** | `default-src 'self'; style-src 'self'; img-src 'self' data:` — zero external scripts or network calls | [`apps/desktop/src-tauri/tauri.conf.json`](apps/desktop/src-tauri/tauri.conf.json) |

See [SECURITY.md](SECURITY.md) for our vulnerability disclosure policy.

---

## 🛡️ Reliability & Data Durability

A password manager must never lose data and must never corrupt your vault:

- **Single Atomic Local Database**: All items, vaults, tags, custom fields, TOTP secrets, and encrypted attachments live in `~/.localvault/vault.db` with `0600` file permissions on Unix.
- **Atomic Config Saves & Backups**: Settings are written to a temporary file, synced to disk (`sync_all()`), backed up (`settings.json.bak`), and atomically renamed.
- **Automatic Pre-Update Snapshots**: Before applying an in-app update, LocalVault creates an encrypted local snapshot of `vault.db` (and multi-account vaults) in `~/.localvault/backups/`, retaining the latest 5 snapshots.
- **Offline Recovery Code**: Reset your master password safely without losing any vault data using your offline recovery code.
- **Conflict-Free Offline Sync**: Concurrent edits made offline on multiple devices converge deterministically when devices reconnect over Wi-Fi or shared encrypted folder sync.
- **Continuous Cross-Platform Testing**: Automated Rust workspace tests (crypto round-trips, tamper rejection, `.1pux`/CSV import, sharing & revocation, offline sync convergence, IPC security & rate limiting) + browser extension detection unit tests run on **macOS, Linux, and Windows** on every push.

---

## 🌐 Complete Ecosystem

- **Multi-Account & Multi-Vault Desktop App**: Personal and shared vaults, favorites, Watchtower health audit, rich item categories (Logins, Credit Cards, Identities, Secure Notes, API Credentials, SSH Keys, Servers, Databases, Wi-Fi QR, Software Licenses), encrypted attachments, and instant global search.
- **Browser Extension (Chrome, Brave, Edge, Chromium)**: Instant popup open via persistent native port, 1Password-style `Accounts & Vaults` switcher, intelligent domain matching, autofill for logins, 2FA OTP split fields, credit cards, and identities, plus one-click password generator.
- **Zero-Server Shared Vaults**:
  1. Your teammate shares their public identity card (QR code or text — public keys only).
  2. You paste the card, choose **Editor**, **Read-Only**, or **Autofill-Only**, and send the invitation file yourself.
  3. Items synchronize automatically the next time devices connect over Wi-Fi or synced folder.
  4. Revoking a member rotates keys and removes the vault on their next contact.
- **Native AI Agent MCP Server (`vault-mcp`)**: Disabled by default; opt-in per vault so local coding agents can request scoped credentials securely without ever dumping your master vault into `.env` files.
- **One-Click Migration**: Full **1Password `.1pux`** archive importer (preserving vaults, categories, custom fields, TOTP, tags, favorites, archives, and attachments) and **CSV** import.

---

## 🛠️ Build from Source

### Prerequisites

- **Rust 1.91+** (`rustup` recommended)
- **Linux only**: `libwebkit2gtk-4.1-dev`, `libappindicator3-dev`, `librsvg2-dev`, `patchelf`, `libssl-dev`, `libgtk-3-dev`, `libxdo-dev`

### Run Tests & Launch Desktop App

```bash
# Run the full Rust test suite (crypto, sync, IPC, MCP, CLI, desktop backend)
cargo test --workspace

# Run the browser extension unit tests
node apps/chrome-extension/detect.test.cjs

# Run the desktop application in development mode
cargo run -p vault-desktop
```

### Build a Native Installer

```bash
# Install Tauri CLI v2 (once)
cargo install tauri-cli --version "^2" --locked

# Build sidecar binaries (vault-cli, vault-mcp, vault-native-host) and desktop installer
sh apps/desktop/scripts/prepare-sidecars.sh
cd apps/desktop/src-tauri
cargo tauri build
```

### Load the Browser Extension Locally

1. Open `chrome://extensions` (or `brave://extensions` / `edge://extensions`).
2. Enable **Developer mode** and click **Load unpacked**.
3. Select `apps/chrome-extension`.
4. Open **LocalVault Desktop → Settings → Browser** and register the extension ID to install the encrypted native messaging host.

---

## 📁 Workspace Structure

```text
localvault/
├── crates/
│   ├── vault-core/          # Crypto (Argon2id, XChaCha20, X25519, Ed25519), SQLite store, .1pux/CSV import
│   ├── vault-sync/          # Peer-to-peer Wi-Fi LAN (Iroh) & offline folder sync
│   ├── vault-native-host/   # Encrypted X25519 local IPC bridge for browser extensions
│   ├── vault-cli/           # Native Rust command-line tool
│   ├── vault-mcp/           # Opt-in Model Context Protocol server for AI agents
│   └── vault-ffi/           # UniFFI bindings for iOS & Android
├── apps/
│   ├── desktop/             # Tauri 2 desktop app (macOS, Linux, Windows)
│   ├── chrome-extension/    # Chrome / Brave / Edge / Chromium extension
│   ├── mobile/              # Flutter mobile client (iOS & Android)
│   └── ios/                 # Native iOS Credential Provider Extension
└── docs/assets/             # Architecture & showcase visuals
```

---

## 📄 License

LocalVault is source-available software licensed under the **PolyForm Shield License 1.0.0**. You may download, audit, use (for personal or internal business purposes), and submit improvements for free, but you may not use the code to build, resell, or redistribute a competing product or service. See [LICENSE](LICENSE) for the full terms and [CLA.md](CLA.md) for contributor terms.

---

<div align="center">

<a href="https://soflution.com">
  <img src="docs/assets/soflution-logo.png" width="56" height="56" alt="Soflution" />
</a>

### Built by [Soflution](https://soflution.com)

*Structure. Products. Execution.*

<p>
  <a href="https://soflution.com">
    <img src="https://img.shields.io/badge/Website-soflution.com-2563EB?style=for-the-badge&logo=googlechrome&logoColor=white&labelColor=0F172A" alt="Soflution Website" />
  </a>
  &nbsp;
  <a href="https://x.com/Soflutionltd">
    <img src="https://img.shields.io/badge/X-@Soflutionltd-111827?style=for-the-badge&logo=x&logoColor=white&labelColor=0F172A" alt="Soflution on X" />
  </a>
  &nbsp;
  <a href="https://github.com/Soflutionltd">
    <img src="https://img.shields.io/badge/GitHub-Soflutionltd-181717?style=for-the-badge&logo=github&logoColor=white&labelColor=0F172A" alt="Soflution on GitHub" />
  </a>
</p>

</div>
