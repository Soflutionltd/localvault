import AuthenticationServices
import CryptoKit
import Foundation
import Security

struct AutofillEntry: Identifiable, Codable {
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

struct AutofillProfileField: Codable {
    var name: String
    var value: String
    var kind: String
    var section: String
}

struct AutofillProfile: Identifiable, Codable {
    var id: String
    var kind: String
    var title: String
    var subtitle: String
    var brand: String
    var last4: String
    var customFields: [AutofillProfileField]

    enum CodingKeys: String, CodingKey {
        case id, kind, title, subtitle, brand, last4
        case customFields = "custom_fields"
    }
}

enum AutofillSharedStore {
    static let appGroup = "group.com.soflution.localvault"
    static var keychainGroup: String {
        let prefix = (Bundle.main.object(forInfoDictionaryKey: "AppIdentifierPrefix") as? String) ?? ""
        return prefix.isEmpty ? "com.soflution.localvault" : "\(prefix)com.soflution.localvault"
    }
    static let fileName = "autofill.idx"
    static let profilesFileName = "autofill_profiles.idx"
    private static let magic = Data("LVIX".utf8)
    private static let aad = Data("localvault-autofill-v1".utf8)
    private static let profilesAad = Data("localvault-profiles-v1".utf8)

    static func save(_ entries: [AutofillEntry]) {
        guard let directory = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: appGroup
        ) else {
            return
        }
        do {
            let key = loadOrCreateKey()
            let plain = try JSONEncoder().encode(entries)
            let sealed = try AES.GCM.seal(plain, using: key, authenticating: aad)
            var output = Data()
            output.append(magic)
            output.append(1)
            output.append(contentsOf: sealed.nonce)
            output.append(sealed.ciphertext)
            output.append(sealed.tag)
            let target = directory.appendingPathComponent(fileName)
            try output.write(to: target, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
            registerIdentities(entries)
        } catch {
            return
        }
    }

    static func load() -> [AutofillEntry] {
        guard
            let directory = FileManager.default.containerURL(
                forSecurityApplicationGroupIdentifier: appGroup
            ),
            let keyData = KeychainHelper.read(account: "autofill-index-key", accessGroup: keychainGroup),
            let data = try? Data(contentsOf: directory.appendingPathComponent(fileName)),
            let entries = try? decrypt(data, keyData: keyData)
        else {
            return []
        }
        return entries
    }

    static func saveProfiles(_ profiles: [AutofillProfile]) {
        guard let directory = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: appGroup
        ) else {
            return
        }
        do {
            let key = loadOrCreateKey()
            let plain = try JSONEncoder().encode(profiles)
            let sealed = try AES.GCM.seal(plain, using: key, authenticating: profilesAad)
            var output = Data()
            output.append(magic)
            output.append(1)
            output.append(contentsOf: sealed.nonce)
            output.append(sealed.ciphertext)
            output.append(sealed.tag)
            let target = directory.appendingPathComponent(profilesFileName)
            try output.write(to: target, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        } catch {
            return
        }
    }

    static func loadProfiles() -> [AutofillProfile] {
        guard
            let directory = FileManager.default.containerURL(
                forSecurityApplicationGroupIdentifier: appGroup
            ),
            let keyData = KeychainHelper.read(account: "autofill-index-key", accessGroup: keychainGroup),
            let data = try? Data(contentsOf: directory.appendingPathComponent(profilesFileName)),
            let profiles: [AutofillProfile] = try? decryptPayload(data, keyData: keyData, aad: profilesAad)
        else {
            return []
        }
        return profiles
    }

    static func clear() {
        if let directory = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: appGroup
        ) {
            try? FileManager.default.removeItem(at: directory.appendingPathComponent(fileName))
            try? FileManager.default.removeItem(at: directory.appendingPathComponent(profilesFileName))
        }
        KeychainHelper.delete(account: "autofill-index-key", accessGroup: keychainGroup)
        ASCredentialIdentityStore.shared.removeAllCredentialIdentities { _, _ in }
    }

    private static func loadOrCreateKey() -> SymmetricKey {
        if let existing = KeychainHelper.read(account: "autofill-index-key", accessGroup: keychainGroup),
           existing.count == 32
        {
            return SymmetricKey(data: existing)
        }
        let fresh = SymmetricKey(size: .bits256)
        let data = fresh.withUnsafeBytes { Data($0) }
        KeychainHelper.save(data, account: "autofill-index-key", accessGroup: keychainGroup)
        return fresh
    }

    private static func decrypt(_ data: Data, keyData: Data) throws -> [AutofillEntry] {
        try decryptPayload(data, keyData: keyData, aad: aad)
    }

    private static func decryptPayload<T: Decodable>(_ data: Data, keyData: Data, aad: Data) throws -> T {
        guard data.count > 17 + 16, data.starts(with: magic), data[4] == 1 else {
            throw NSError(domain: "LocalVaultAutofill", code: 1)
        }
        let nonce = try AES.GCM.Nonce(data: data.subdata(in: 5..<17))
        let body = data.subdata(in: 17..<data.count)
        let tag = body.suffix(16)
        let ciphertext = body.prefix(body.count - 16)
        let box = try AES.GCM.SealedBox(nonce: nonce, ciphertext: ciphertext, tag: tag)
        let plain = try AES.GCM.open(box, using: SymmetricKey(data: keyData), authenticating: aad)
        return try JSONDecoder().decode(T.self, from: plain)
    }

    private static func registerIdentities(_ entries: [AutofillEntry]) {
        if #available(iOS 17.0, *) {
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
                if #available(iOS 18.0, *), entry.totpSecret != nil {
                    identities.append(
                        ASOneTimeCodeCredentialIdentity(
                            serviceIdentifier: service,
                            label: userLabel,
                            recordIdentifier: entry.id
                        )
                    )
                }
            }
            ASCredentialIdentityStore.shared.replaceCredentialIdentities(identities) { _, _ in }
        } else {
            var identities: [ASPasswordCredentialIdentity] = []
            for entry in entries where !entry.domain.isEmpty && !entry.password.isEmpty {
                let service = ASCredentialServiceIdentifier(identifier: entry.domain, type: .domain)
                let userLabel = entry.username.isEmpty ? entry.title : entry.username
                identities.append(
                    ASPasswordCredentialIdentity(
                        serviceIdentifier: service,
                        user: userLabel,
                        recordIdentifier: entry.id
                    )
                )
            }
            ASCredentialIdentityStore.shared.replaceCredentialIdentities(with: identities) { _, _ in }
        }
    }
}

private enum KeychainHelper {
    static func save(_ data: Data, account: String, accessGroup: String) {
        let query = baseQuery(account: account, accessGroup: accessGroup)
        SecItemDelete(query as CFDictionary)
        var insert = query
        insert[kSecValueData as String] = data
        insert[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(insert as CFDictionary, nil)
        if status != errSecSuccess {
            // Fallback without explicit access group (simulator / ad-hoc provisioning)
            let fallback = baseQuery(account: account, accessGroup: nil)
            SecItemDelete(fallback as CFDictionary)
            var fallbackInsert = fallback
            fallbackInsert[kSecValueData as String] = data
            fallbackInsert[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            SecItemAdd(fallbackInsert as CFDictionary, nil)
        }
    }

    static func read(account: String, accessGroup: String) -> Data? {
        if let grouped = readRaw(account: account, accessGroup: accessGroup) {
            return grouped
        }
        return readRaw(account: account, accessGroup: nil)
    }

    static func delete(account: String, accessGroup: String) {
        SecItemDelete(baseQuery(account: account, accessGroup: accessGroup) as CFDictionary)
        SecItemDelete(baseQuery(account: account, accessGroup: nil) as CFDictionary)
    }

    private static func readRaw(account: String, accessGroup: String?) -> Data? {
        var query = baseQuery(account: account, accessGroup: accessGroup)
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess else { return nil }
        return item as? Data
    }

    private static func baseQuery(account: String, accessGroup: String?) -> [String: Any] {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "com.soflution.localvault",
            kSecAttrAccount as String: account,
        ]
        if let accessGroup {
            query[kSecAttrAccessGroup as String] = accessGroup
        }
        return query
    }
}

enum TotpCode {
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
