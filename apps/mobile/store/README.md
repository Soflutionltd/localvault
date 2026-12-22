# LocalVault mobile: store listings

Assets and texts used for the App Store and Google Play. Screenshots come from the real app (simulator, fictional data: "Alex Rivers", example.com addresses).

| Folder | Store | Size |
| --- | --- | --- |
| `ios/iphone-6.9/` | App Store, iPhone 6.9" | 1320 × 2868 |
| `ios/ipad-13/` | App Store, iPad 13" | 2064 × 2752 |
| `android/phone/` | Google Play, phone | 1304 × 2608 (2:1) |
| `android/tablet-10/` | Google Play, 10" tablet | 1548 × 2064 |
| `android/icon-512.png` | Google Play icon | 512 × 512 |
| `android/feature-graphic.png` | Google Play feature graphic | 1024 × 500 |

Identifiers: App Store Connect app `6846352307`, bundle `com.soflution.localvault`; Google Play package `com.soflution.localvault`.
Privacy policy: https://github.com/Soflutionltd/localvault/blob/main/PRIVACY.md · Support: https://github.com/Soflutionltd/localvault/issues

## Google Play listing

The default listing is English (en-US), with a French (fr-FR) translation. The welcome screen and demo support both languages.

### fr-FR

- **App name (30):** LocalVault
- **Short description (80):** Vos mots de passe restent sur vos appareils. Sans compte, sans cloud.
- **Full description:**

```
LocalVault garde vos mots de passe sur vos appareils, pas dans le cloud de quelqu'un d'autre.

Aucun compte en ligne ni abonnement requis. Votre coffre est chiffré sur votre téléphone avec votre mot de passe principal, et vous seul pouvez l'ouvrir.

TOUT AU MÊME ENDROIT
• Identifiants, cartes, identités, notes sécurisées, réseaux Wi-Fi, clés API et plus, rangés en 11 catégories
• Codes de double authentification (2FA) qui se renouvellent en direct
• Plusieurs coffres pour séparer le perso et le travail
• Partage d'un réseau Wi-Fi par code QR

SÉCURITÉ
• Chiffrement local, cœur écrit en Rust
• Déverrouillage par empreinte digitale ou reconnaissance faciale
• Code de récupération
• Bilan de sécurité : mots de passe faibles ou réutilisés, et en option ceux apparus dans une fuite. Seuls les cinq premiers caractères d’une empreinte du mot de passe sont transmis pour cette vérification.
• Générateur de mots de passe

SYNCHRONISATION SANS CLOUD
Associez votre ordinateur ou un autre téléphone avec un code QR : vos coffres se synchronisent entre vos appareils, directement sur le même réseau ou via un relais chiffré sinon, toujours chiffrés de bout en bout.

CODE SOURCE
Le code source de LocalVault est consultable sur GitHub (Soflutionltd/localvault) sous licence PolyForm Shield 1.0.0.

Gratuit, sans publicité et sans aucune collecte de données.
```

### en-US

- **App name (30):** LocalVault Password Manager
- **Short description (80):** Your passwords stay on your devices. No account, no cloud, no subscription.
- **Full description:**

```
LocalVault keeps your passwords on your devices, not in someone else's cloud.

No online account or subscription required. Your vault is encrypted on your phone with your master password, and only you can open it.

The welcome screen and demo are available in English and French. Some other screens are in French.

EVERYTHING IN ONE PLACE
• Logins, cards, identities, secure notes, Wi-Fi networks, API keys and more, in 11 categories
• Two-factor authentication (2FA) codes that refresh live
• Several vaults to keep work and home separate
• Share a Wi-Fi network with a QR code

SECURITY
• Local encryption, core written in Rust
• Fingerprint or face unlock
• Recovery code
• Password health: weak or reused passwords and, as an option, breached ones. Only the first five characters of a password hash are sent for this check.
• Password generator

SYNC WITHOUT THE CLOUD
Pair your computer or another phone with a QR code: your vaults sync between your devices, directly on the same network or through an encrypted relay otherwise, always end-to-end encrypted.

SOURCE CODE
LocalVault’s source code is available on GitHub (Soflutionltd/localvault) under the PolyForm Shield License 1.0.0.

Free, with no ads and no data collection.
```

- **Category:** Tools · **Tags:** Password manager, Security
- **Contact email:** contact@soflution.com · **Website:** https://github.com/Soflutionltd/localvault

## Declarations (answers to give, both stores)

These are legal statements: the account owner confirms them.

- **Data collected / shared:** none. No hosted account, no analytics, no ads, no crash reporting. All vault data stays on the device, encrypted. Optional sync is device to device, end-to-end encrypted.
- **Data encrypted in transit:** yes. **Users can delete their data:** yes (delete the vault in the app or uninstall).
- **Ads:** no. **In-app purchases:** no. **Target audience:** 18 and over (general utility, not for children).
- **Content rating (IARC):** utility, no violence, no user-generated content shared between users, no location sharing, no purchases. Expected rating: Everyone / PEGI 3.
- **Government app / news app / health app / financial features:** no. **App access:** personal vaults require local authentication. Provide the review instructions below for builds that include the demo.
- **Encryption:** standard, published algorithms (Argon2id, XChaCha20-Poly1305, HKDF-SHA-256, TLS 1.3 over QUIC) from open-source libraries, no proprietary cryptography. Exempt as a mass-market product under U.S. EAR Category 5 Part 2. Distribution in France on the App Store needs a French (ANSSI) encryption declaration uploaded in App Store Connect.

## Google Play app access

Use only with a package verified to include the demo. Version code 33 does not have this option.

**Instruction name**

LocalVault offline demo and full local access

**Review instructions**

Tap Try LocalVault on welcome or lock screen. No login or code. Open Nova Mail, edit, Save in demo. X resets samples.
Full access on first use: Create an account, enter reviewer@example.com, choose and confirm a 10+ character password, tap Create my vault. No email check. If shown, turn biometrics off and continue. Keep lock defaults. Tap Copy setup key, add it to an authenticator, enter your password and its 6-digit code. Tap Enable. Save recovery code, tap I saved my code. Backups optional.

The sample vault is temporary and isolated from real vaults. The example address is a local label. There is no shared password, remote account or static pairing code.
