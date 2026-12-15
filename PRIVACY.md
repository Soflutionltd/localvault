# LocalVault Privacy Policy

Last updated: December 15, 2026

LocalVault is published by Soflution Ltd ("Soflution", "we"). This policy covers the LocalVault apps for iPhone, iPad, Android, Mac, Windows and Linux, and the LocalVault browser extension.

## The short version

LocalVault keeps your vault on your own devices. We do not run a LocalVault account service, we do not store your vault on our servers, and we cannot read your passwords, notes, passkeys or two-factor codes. The apps contain no advertising, no analytics and no tracking.

## Data stored on your device

Everything you put in LocalVault (logins, passwords, passkeys, two-factor secrets, notes, cards, identities, files and settings) is stored on your device in a vault encrypted with your master password. Your master password never leaves your device and is never sent to Soflution. If you enable Face ID, Touch ID or fingerprint unlock, the key that opens your vault is kept in your device's secure storage (Keychain on Apple devices, Keystore on Android). Biometric data itself is handled by your operating system and is never accessible to LocalVault.

## When data leaves your device

- **Browser extension icons.** When you open the unlocked extension on an HTTPS site and an icon is missing, the extension can fetch it directly from that site. You can also request another site's icon from its entry menu. The site sees the request and your IP address. Icon requests omit cookies, referrer information, query parameters and fragments. Up to 256 icons can remain in the browser profile outside the encrypted vault. See the [extension privacy policy](https://github.com/Soflutionltd/privacy/blob/main/localvault.md) for details.

- **Sync between your devices.** When you pair two of your devices, they exchange your encrypted vault directly with each other over your local network. If the devices are not on the same network, the connection can pass through a relay server of the open-source iroh network. The connection is end-to-end encrypted: the relay only forwards encrypted traffic and cannot read it.
- **iCloud Drive (Apple devices).** If you save a backup or export to iCloud Drive, the file is stored in your own iCloud account under Apple's terms. Soflution has no access to it.
- **Watchtower on desktop.** Online checks are optional. Automatic refresh is off by default. When enabled, it runs while the app is unlocked for the sources you choose. You can also refresh manually. Public lists of reported site breaches (Have I Been Pwned, daily), TOTP support (2FA Directory, weekly) and passkey support (Passkeys Directory, weekly) are fetched over HTTPS and compared locally. No list of your sites is sent. The app caches public domains and breach dates on this device. A site breach does not prove that your account was affected.
- **Breached password check.** If you enable this separate check, LocalVault sends only the first five hexadecimal characters of each saved password’s SHA-1 fingerprint to [Pwned Passwords](https://haveibeenpwned.com/API/v3#SearchingPwnedPasswordsByRange) and compares the padded response on your device. It does not send the password, full hash, username, email or site. As with all online checks, the provider can see your IP address and request times. Prefixes reveal partial information and requests may be correlated. The desktop app can recheck daily. It stores check times, entry revisions and alert results encrypted locally, without saving password hashes. Disabling checks stops future requests but does not erase previous results from the local database.
- **Camera.** The camera is used only to scan QR codes (for example to pair a device or add a two-factor code). Images are processed on the device and are not stored or sent anywhere.

## Data we collect

None. Soflution does not collect, sell, share or receive any personal data from LocalVault. There are no user accounts, no crash reports sent to us and no usage statistics.

## Children

LocalVault is a general-audience utility and is not directed at children under 13. It does not collect personal data from anyone.

## Deleting your data

Because your data lives only on your devices, you stay in control of it. Deleting a vault in the desktop app, or uninstalling the app, removes the data from that device. Copies on your other paired devices or in your own iCloud Drive remain until you delete them there.

## Changes

If this policy changes, the new version will be published at this address with a new date.

## Contact

Soflution Ltd
Questions about privacy: open an issue at https://github.com/Soflutionltd/localvault/issues or write to us through https://soflution.com
