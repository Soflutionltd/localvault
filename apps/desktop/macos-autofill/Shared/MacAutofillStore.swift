import AuthenticationServices
import CryptoKit
import Foundation
import Security

struct MacAutofillEntry: Identifiable, Codable {
    var id: String
    var title: String
    var domain: String
    var username: String
    var password: String
    var totpSecret: String?

    enum CodingKeys: String, CodingKey {
        case id, title, domain, username, password
        case totpSecret = "totp_secret"
    }
}

struct MacAutofillPasskey: Identifiable, Codable {
    var id: String { credentialId }
    var itemId: String
    var title: String
    var credentialId: String
    var rpId: String
    var rpName: String
    var userName: String
    var userDisplayName: String
    var userHandleB64: String
    var privateKeyPkcs8B64: String
    var signCount: UInt32
    var createdAtUnix: Int64?

    enum CodingKeys: String, CodingKey {
        case itemId = "item_id"
        case title
        case credentialId = "credential_id"
        case rpId = "rp_id"
        case rpName = "rp_name"
        case userName = "user_name"
        case userDisplayName = "user_display_name"
        case userHandleB64 = "user_handle_b64"
        case privateKeyPkcs8B64 = "private_key_pkcs8_b64"
        case signCount = "sign_count"
        case createdAtUnix = "created_at_unix"
    }
}

enum MacAutofillStore {
    /// The app's bundle identifier, read from whichever bundle runs this code (the app or its
    /// `.autofill` extension), so the GitHub edition (com.localvault.desktop) and the Mac App
    /// Store edition (com.soflution.localvault) each use their own group.
    static let appIdentifier: String = {
        let own = Bundle.main.bundleIdentifier ?? "com.localvault.desktop"
        let suffix = ".autofill"
        return own.hasSuffix(suffix) ? String(own.dropLast(suffix.count)) : own
    }()
    static let appGroup = "TB8CC687M3.\(appIdentifier)"
    static let keychainGroup = "TB8CC687M3.\(appIdentifier)"
    static let serviceName = "\(appIdentifier).autofill"
    static let entriesFileName = "autofill.idx"
    static let passkeysFileName = "autofill_passkeys.idx"
    static let pendingPasskeysFileName = "pending_passkeys.idx"
    private static let importingFileName = "importing_passkeys.idx"

    // The host and the credential provider are separate processes. Move an encrypted
    // batch aside before import so acknowledging it cannot erase a newer registration.
    private static func withQueueLock<T>(in dir: URL, _ body: () -> T?) -> T? {
        let fd = open(dir.appendingPathComponent("passkey-queue.lock").path, O_CREAT | O_RDWR, 0o600)
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        guard flock(fd, LOCK_EX) == 0 else { return nil }
        defer { flock(fd, LOCK_UN) }
        return body()
    }

    static func takeImportBatch(in dir: URL) -> Bool {
        withQueueLock(in: dir) {
            let target = dir.appendingPathComponent(importingFileName)
            if FileManager.default.fileExists(atPath: target.path) { return true }
            let source = dir.appendingPathComponent(pendingPasskeysFileName)
            guard FileManager.default.fileExists(atPath: source.path) else { return false }
            do {
                try FileManager.default.moveItem(at: source, to: target)
                return true
            } catch { return false }
        } ?? false
    }

    private static let magic = Data("LVIX".utf8)
    private static let entriesAad = Data("localvault-mac-autofill-v1".utf8)
    private static let passkeysAad = Data("localvault-mac-passkeys-v1".utf8)
    private static let pendingAad = Data("localvault-mac-pending-passkeys-v1".utf8)

    static func containerDirectory() -> URL? {
        if let url = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: appGroup) {
            try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
            return url
        }
        let fallback = FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Group Containers/\(appGroup)", isDirectory: true)
        try? FileManager.default.createDirectory(at: fallback, withIntermediateDirectories: true)
        return fallback
    }

    static func saveAll(entries: [MacAutofillEntry], passkeys: [MacAutofillPasskey], completion: (() -> Void)? = nil) {
        let importing: [MacAutofillPasskey] = readEncrypted(fileName: importingFileName, aad: pendingAad) ?? []
        let pending = importing + loadPendingPasskeys()
        var mergedPasskeys = passkeys
        for pk in pending where !mergedPasskeys.contains(where: { $0.credentialId == pk.credentialId }) {
            mergedPasskeys.append(pk)
        }
        _ = writeEncrypted(entries, fileName: entriesFileName, aad: entriesAad)
        _ = writeEncrypted(mergedPasskeys, fileName: passkeysFileName, aad: passkeysAad)
        registerIdentities(entries: entries, passkeys: mergedPasskeys, completion: completion)
    }

    static func loadEntries() -> [MacAutofillEntry] {
        readEncrypted(fileName: entriesFileName, aad: entriesAad) ?? []
    }

    static func loadPasskeys() -> [MacAutofillPasskey] {
        readEncrypted(fileName: passkeysFileName, aad: passkeysAad) ?? []
    }

    static func appendPendingPasskey(_ passkey: MacAutofillPasskey, completion: @escaping (Bool) -> Void) {
        // Never replace an unreadable queue or report a credential that was not persisted.
        guard let dir = containerDirectory() else { completion(false); return }
        let saved: Bool? = withQueueLock(in: dir) {
            var pending: [MacAutofillPasskey] = []
            if FileManager.default.fileExists(atPath: dir.appendingPathComponent(pendingPasskeysFileName).path) {
                guard let existing: [MacAutofillPasskey] = readEncrypted(fileName: pendingPasskeysFileName, aad: pendingAad) else {
                    return false
                }
                pending = existing
            }
            if !pending.contains(where: { $0.credentialId == passkey.credentialId }) {
                pending.append(passkey)
            }
            return writeEncrypted(pending, fileName: pendingPasskeysFileName, aad: pendingAad)
                && loadPendingPasskeys().contains(where: { $0.credentialId == passkey.credentialId })
        }
        guard saved == true else { completion(false); return }

        var current = loadPasskeys()
        if !current.contains(where: { $0.credentialId == passkey.credentialId }) {
            current.append(passkey)
        }
        _ = writeEncrypted(current, fileName: passkeysFileName, aad: passkeysAad)
        registerIdentities(entries: loadEntries(), passkeys: current) { completion(true) }
    }

    static func loadPendingPasskeys() -> [MacAutofillPasskey] {
        readEncrypted(fileName: pendingPasskeysFileName, aad: pendingAad) ?? []
    }

    static func peekPendingPasskeysCxfJson() -> String? {
        guard let dir = containerDirectory(), takeImportBatch(in: dir),
              let batch: [MacAutofillPasskey] = readEncrypted(fileName: importingFileName, aad: pendingAad) else { return nil }
        // A deferred batch must not hide newer registrations.
        let pending = batch + loadPendingPasskeys()
        guard !pending.isEmpty else { return nil }
        let items: [[String: Any]] = pending.map { pk in
            let now = pk.createdAtUnix ?? Int64(Date().timeIntervalSince1970)
            let cred: [String: Any] = [
                "type": "passkey",
                "credentialId": pk.credentialId,
                "rpId": pk.rpId,
                "rpName": pk.rpName,
                "userName": pk.userName,
                "userDisplayName": pk.userDisplayName,
                "userHandle": pk.userHandleB64,
                "key": pk.privateKeyPkcs8B64,
                "creationAt": now,
                "signCount": Int(pk.signCount),
            ]
            return [
                "id": pk.credentialId,
                "title": pk.title.isEmpty ? (pk.rpName.isEmpty ? pk.rpId : pk.rpName) : pk.title,
                "creationAt": now,
                "scope": ["urls": ["https://\(pk.rpId)"]],
                "credentials": [cred],
            ]
        }
        let root: [String: Any] = [
            "version": ["major": 1, "minor": 0],
            "exporter": "LocalVault macOS AutoFill",
            "timestamp": Int64(Date().timeIntervalSince1970),
            "accounts": [[
                "id": "localvault-macos-autofill",
                "userName": "",
                "email": "",
                "collections": [],
                "items": items,
            ]],
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: root, options: []) else {
            return nil
        }
        return String(decoding: data, as: UTF8.self)
    }

    static func unacknowledged(_ batch: [MacAutofillPasskey], stored: Set<[String]>) -> [MacAutofillPasskey] {
        batch.filter { !stored.contains([$0.rpId, $0.credentialId]) }
    }

    static func acknowledgePendingPasskeys(_ stored: Set<[String]>) {
        guard !stored.isEmpty, let dir = containerDirectory() else { return }
        // Re-read both files under the writer lock. A registration that arrived
        // after the snapshot, or a key with an ambiguous destination, survives.
        _ = withQueueLock(in: dir) {
            for name in [importingFileName, pendingPasskeysFileName] {
                guard let batch: [MacAutofillPasskey] = readEncrypted(fileName: name, aad: pendingAad) else { continue }
                let remaining = unacknowledged(batch, stored: stored)
                guard remaining.count != batch.count else { continue }
                if remaining.isEmpty {
                    try? FileManager.default.removeItem(at: dir.appendingPathComponent(name))
                } else {
                    _ = writeEncrypted(remaining, fileName: name, aad: pendingAad)
                }
            }
            return true
        }
    }

    static func clear(completion: (() -> Void)? = nil) {
        if let dir = containerDirectory() {
            try? FileManager.default.removeItem(at: dir.appendingPathComponent(entriesFileName))
            try? FileManager.default.removeItem(at: dir.appendingPathComponent(passkeysFileName))
            try? FileManager.default.removeItem(at: dir.appendingPathComponent(pendingPasskeysFileName))
            try? FileManager.default.removeItem(at: dir.appendingPathComponent(importingFileName))
        }
        MacKeychainHelper.delete(account: "autofill-index-key")
        ASCredentialIdentityStore.shared.removeAllCredentialIdentities { _, _ in
            completion?()
        }
    }

    static func registerIdentities(
        entries: [MacAutofillEntry],
        passkeys: [MacAutofillPasskey],
        completion: (() -> Void)? = nil
    ) {
        if #available(macOS 14.0, *) {
            var identities: [any ASCredentialIdentity] = []
            for entry in entries where !entry.domain.isEmpty {
                let service = ASCredentialServiceIdentifier(identifier: entry.domain, type: .domain)
                let userLabel = entry.username.isEmpty ? entry.title : entry.username
                if !entry.password.isEmpty {
                    identities.append(
                        ASPasswordCredentialIdentity(
                            serviceIdentifier: service,
                            user: userLabel,
                            recordIdentifier: entry.id
                        )
                    )
                }
                if #available(macOS 15.0, *), entry.totpSecret != nil {
                    identities.append(
                        ASOneTimeCodeCredentialIdentity(
                            serviceIdentifier: service,
                            label: userLabel,
                            recordIdentifier: entry.id
                        )
                    )
                }
            }
            for pk in passkeys where !pk.rpId.isEmpty {
                if let credID = MacPasskeyCrypto.decodeBase64Flexible(pk.credentialId),
                   !credID.isEmpty,
                   let userHandle = MacPasskeyCrypto.decodeBase64Flexible(pk.userHandleB64)
                {
                    identities.append(
                        ASPasskeyCredentialIdentity(
                            relyingPartyIdentifier: pk.rpId,
                            userName: pk.userName.isEmpty ? pk.title : pk.userName,
                            credentialID: credID,
                            userHandle: userHandle,
                            recordIdentifier: pk.credentialId
                        )
                    )
                }
            }
            ASCredentialIdentityStore.shared.replaceCredentialIdentities(identities) { _, _ in
                completion?()
            }
        } else {
            completion?()
        }
    }

    @discardableResult
    private static func writeEncrypted<T: Encodable>(_ value: T, fileName: String, aad: Data) -> Bool {
        guard let dir = containerDirectory() else { return false }
        do {
            let key = loadOrCreateKey()
            let plain = try JSONEncoder().encode(value)
            let sealed = try AES.GCM.seal(plain, using: key, authenticating: aad)
            var output = Data()
            output.append(magic)
            output.append(1)
            output.append(contentsOf: sealed.nonce)
            output.append(sealed.ciphertext)
            output.append(sealed.tag)
            let target = dir.appendingPathComponent(fileName)
            try output.write(to: target, options: [.atomic])
            try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: target.path)
            return true
        } catch {
            return false
        }
    }

    private static func readEncrypted<T: Decodable>(fileName: String, aad: Data) -> T? {
        guard
            let dir = containerDirectory(),
            let keyData = MacKeychainHelper.read(account: "autofill-index-key"),
            let data = try? Data(contentsOf: dir.appendingPathComponent(fileName)),
            let decoded: T = try? decryptPayload(data, keyData: keyData, aad: aad)
        else {
            return nil
        }
        return decoded
    }

    private static func loadOrCreateKey() -> SymmetricKey {
        if let existing = MacKeychainHelper.read(account: "autofill-index-key"),
           existing.count == 32
        {
            return SymmetricKey(data: existing)
        }
        let fresh = SymmetricKey(size: .bits256)
        let data = fresh.withUnsafeBytes { Data($0) }
        MacKeychainHelper.save(data, account: "autofill-index-key")
        return fresh
    }

    private static func decryptPayload<T: Decodable>(_ data: Data, keyData: Data, aad: Data) throws -> T {
        guard data.count > 17 + 16, data.starts(with: magic), data[4] == 1 else {
            throw NSError(domain: "LocalVaultMacAutofill", code: 1)
        }
        let nonce = try AES.GCM.Nonce(data: data.subdata(in: 5..<17))
        let body = data.subdata(in: 17..<data.count)
        let tag = body.suffix(16)
        let ciphertext = body.prefix(body.count - 16)
        let box = try AES.GCM.SealedBox(nonce: nonce, ciphertext: ciphertext, tag: tag)
        let plain = try AES.GCM.open(box, using: SymmetricKey(data: keyData), authenticating: aad)
        return try JSONDecoder().decode(T.self, from: plain)
    }
}

enum MacPasskeyCrypto {
    // Explicit save supplies UP. Only a successful verification supplies UV.
    static func registrationFlags(userVerified: Bool) -> UInt8 {
        0x59 | (userVerified ? 0x04 : 0)
    }
    // UP (0x01) | UV (0x04) | BE (0x08) | BS (0x10) = 0x1D
    private static let flagsAssertion: UInt8 = 0x1D

    struct RegistrationResult {
        let passkey: MacAutofillPasskey
        let credentialID: Data
        let attestationObject: Data
    }

    struct AssertionResult {
        let credentialID: Data
        let userHandle: Data
        let authenticatorData: Data
        let signature: Data
    }

    static func createPasskey(
        rpId: String,
        rpName: String,
        userName: String,
        userDisplayName: String,
        userHandle: Data,
        userVerified: Bool
    ) -> RegistrationResult? {
        let normalizedRp = rpId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !normalizedRp.isEmpty else { return nil }

        var credBytes = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, credBytes.count, &credBytes) == errSecSuccess else {
            return nil
        }
        let credentialID = Data(credBytes)
        let privateKey = P256.Signing.PrivateKey()
        let pkcs8Der = privateKey.derRepresentation

        let rawPub = privateKey.publicKey.rawRepresentation
        guard rawPub.count == 64 else { return nil }
        let xCoord = rawPub.prefix(32)
        let yCoord = rawPub.suffix(32)
        let coseKey = encodeCoseEs256Key(x: xCoord, y: yCoord)

        let rpHash = Data(SHA256.hash(data: Data(normalizedRp.utf8)))
        var authData = Data()
        authData.append(rpHash)
        authData.append(registrationFlags(userVerified: userVerified))
        authData.append(contentsOf: [0, 0, 0, 0])
        authData.append(Data(repeating: 0, count: 16))
        var credLenBE = UInt16(credentialID.count).bigEndian
        authData.append(Data(bytes: &credLenBE, count: 2))
        authData.append(credentialID)
        authData.append(coseKey)

        let attestationObject = encodeNoneAttestationObject(authData: authData)
        let now = Int64(Date().timeIntervalSince1970)
        let pk = MacAutofillPasskey(
            itemId: "",
            title: rpName.isEmpty ? normalizedRp : rpName,
            credentialId: encodeBase64Url(credentialID),
            rpId: normalizedRp,
            rpName: rpName,
            userName: userName,
            userDisplayName: userDisplayName.isEmpty ? userName : userDisplayName,
            userHandleB64: encodeBase64Url(userHandle),
            privateKeyPkcs8B64: encodeBase64Url(pkcs8Der),
            signCount: 0,
            createdAtUnix: now
        )
        return RegistrationResult(
            passkey: pk,
            credentialID: credentialID,
            attestationObject: attestationObject
        )
    }

    static func signAssertion(
        passkey: MacAutofillPasskey,
        clientDataHash: Data
    ) -> AssertionResult? {
        guard clientDataHash.count == 32,
              let keyBytes = decodeBase64Flexible(passkey.privateKeyPkcs8B64),
              let credID = decodeBase64Flexible(passkey.credentialId),
              let userHandle = decodeBase64Flexible(passkey.userHandleB64)
        else {
            return nil
        }

        let privateKey: P256.Signing.PrivateKey
        if let derKey = try? P256.Signing.PrivateKey(derRepresentation: keyBytes) {
            privateKey = derKey
        } else if keyBytes.count == 32, let rawKey = try? P256.Signing.PrivateKey(rawRepresentation: keyBytes) {
            privateKey = rawKey
        } else if let x963Key = try? P256.Signing.PrivateKey(x963Representation: keyBytes) {
            privateKey = x963Key
        } else {
            return nil
        }

        let normalizedRp = passkey.rpId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let rpHash = Data(SHA256.hash(data: Data(normalizedRp.utf8)))
        var authData = Data()
        authData.append(rpHash)
        authData.append(flagsAssertion)
        var signCountBE = (passkey.signCount > 0 ? passkey.signCount &+ 1 : 0).bigEndian
        authData.append(Data(bytes: &signCountBE, count: 4))

        var signedPayload = Data()
        signedPayload.append(authData)
        signedPayload.append(clientDataHash)

        guard let signature = try? privateKey.signature(for: signedPayload) else {
            return nil
        }
        return AssertionResult(
            credentialID: credID,
            userHandle: userHandle,
            authenticatorData: authData,
            signature: signature.derRepresentation
        )
    }

    static func encodeBase64Url(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    static func decodeBase64Flexible(_ input: String) -> Data? {
        let trimmed = input.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { return Data() }
        var normalized = trimmed
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        let rem = normalized.count % 4
        if rem > 0 {
            normalized.append(String(repeating: "=", count: 4 - rem))
        }
        return Data(base64Encoded: normalized)
    }

    private static func encodeCoseEs256Key(x: Data, y: Data) -> Data {
        var out = Data()
        cborHead(&out, major: 5, value: 5)
        cborHead(&out, major: 0, value: 1); cborHead(&out, major: 0, value: 2)
        cborHead(&out, major: 0, value: 3); cborHead(&out, major: 1, value: 6)
        cborHead(&out, major: 1, value: 0); cborHead(&out, major: 0, value: 1)
        cborHead(&out, major: 1, value: 1); cborBytes(&out, x)
        cborHead(&out, major: 1, value: 2); cborBytes(&out, y)
        return out
    }

    private static func encodeNoneAttestationObject(authData: Data) -> Data {
        var out = Data()
        cborHead(&out, major: 5, value: 3)
        cborText(&out, "fmt"); cborText(&out, "none")
        cborText(&out, "attStmt"); cborHead(&out, major: 5, value: 0)
        cborText(&out, "authData"); cborBytes(&out, authData)
        return out
    }

    private static func cborHead(_ out: inout Data, major: UInt8, value: UInt64) {
        let prefix = major << 5
        if value < 24 {
            out.append(prefix | UInt8(value))
        } else if value <= UInt64(UInt8.max) {
            out.append(prefix | 24)
            out.append(UInt8(value))
        } else if value <= UInt64(UInt16.max) {
            out.append(prefix | 25)
            var v = UInt16(value).bigEndian
            out.append(Data(bytes: &v, count: 2))
        } else {
            out.append(prefix | 26)
            var v = UInt32(value).bigEndian
            out.append(Data(bytes: &v, count: 4))
        }
    }

    private static func cborBytes(_ out: inout Data, _ data: Data) {
        cborHead(&out, major: 2, value: UInt64(data.count))
        out.append(data)
    }

    private static func cborText(_ out: inout Data, _ text: String) {
        let utf8 = Data(text.utf8)
        cborHead(&out, major: 3, value: UInt64(utf8.count))
        out.append(utf8)
    }
}

private enum MacKeychainHelper {
    static func save(_ data: Data, account: String) {
        let query = baseQuery(account: account)
        SecItemDelete(query as CFDictionary)
        var insert = query
        insert[kSecValueData as String] = data
        insert[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        SecItemAdd(insert as CFDictionary, nil)
    }

    static func read(account: String) -> Data? {
        var query = baseQuery(account: account)
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess else { return nil }
        return item as? Data
    }

    static func delete(account: String) {
        SecItemDelete(baseQuery(account: account) as CFDictionary)
    }

    private static func baseQuery(account: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: MacAutofillStore.serviceName,
            kSecAttrAccount as String: account,
            kSecAttrAccessGroup as String: MacAutofillStore.keychainGroup,
            kSecUseDataProtectionKeychain as String: true,
        ]
    }
}

enum MacTotpCode {
    static func current(uri: String, now: Date = Date()) -> String? {
        guard let components = URLComponents(string: uri),
              let rawSecret = components.queryItems?.first(where: { $0.name == "secret" })?.value,
              let secret = base32Decode(rawSecret)
        else { return nil }

        let period = UInt64(components.queryItems?.first(where: { $0.name == "period" })?.value ?? "30") ?? 30
        let digits = Int(components.queryItems?.first(where: { $0.name == "digits" })?.value ?? "6") ?? 6
        let algo = (components.queryItems?.first(where: { $0.name == "algorithm" })?.value ?? "SHA1").uppercased()

        let counter = UInt64(now.timeIntervalSince1970) / max(period, 1)
        var big = counter.bigEndian
        let counterData = Data(bytes: &big, count: 8)
        let key = SymmetricKey(data: secret)

        let bytes: Data
        switch algo {
        case "SHA256":
            bytes = Data(HMAC<SHA256>.authenticationCode(for: counterData, using: key))
        case "SHA512":
            bytes = Data(HMAC<SHA512>.authenticationCode(for: counterData, using: key))
        default:
            bytes = Data(HMAC<Insecure.SHA1>.authenticationCode(for: counterData, using: key))
        }

        guard let last = bytes.last else { return nil }
        let offset = Int(last & 0x0f)
        guard bytes.count >= offset + 4 else { return nil }
        let binary = (UInt32(bytes[offset] & 0x7f) << 24)
            | (UInt32(bytes[offset + 1]) << 16)
            | (UInt32(bytes[offset + 2]) << 8)
            | UInt32(bytes[offset + 3])
        var mod: UInt32 = 1
        for _ in 0..<min(max(digits, 6), 8) {
            mod *= 10
        }
        return String(format: "%0*u", min(max(digits, 6), 8), binary % mod)
    }

    private static func base32Decode(_ text: String) -> Data? {
        let alphabet = Array("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567")
        var buffer = 0
        var bits = 0
        var output = Data()
        for ch in text.uppercased().filter({ $0 != "=" && $0 != " " && $0 != "-" }) {
            guard let idx = alphabet.firstIndex(of: ch) else { return nil }
            buffer = (buffer << 5) | idx
            bits += 5
            if bits >= 8 {
                bits -= 8
                output.append(UInt8((buffer >> bits) & 0xff))
            }
        }
        return output
    }
}
