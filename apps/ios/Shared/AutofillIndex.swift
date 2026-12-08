import AuthenticationServices
import CryptoKit
import Foundation

struct AutofillEntry: Identifiable, Decodable {
    var id: String
    var domain: String
    var username: String
    var password: String
    var totpSecret: String?

    enum CodingKeys: String, CodingKey {
        case id, domain, username, password
        case totpSecret = "totp_secret"
    }
}

enum AutofillIndex {
    static let group = "group.com.localvault.shared"
    static let fileName = "autofill.idx"

    static func decrypt(_ data: Data, key: Data) throws -> [AutofillEntry] {
        guard data.count > 17, data.starts(with: Data("LVIX".utf8)), data[4] == 1 else {
            throw IndexError.illisible
        }
        let nonce = try AES.GCM.Nonce(data: data.subdata(in: 5..<17))
        let body = data.subdata(in: 17..<data.count)
        guard body.count > 16 else { throw IndexError.illisible }
        let tag = body.suffix(16)
        let ciphertext = body.prefix(body.count - 16)
        let box = try AES.GCM.SealedBox(nonce: nonce, ciphertext: ciphertext, tag: tag)
        let symmetric = SymmetricKey(data: key)
        let plain = try AES.GCM.open(box, using: symmetric, authenticating: Data("localvault-index-v1".utf8))
        return try JSONDecoder().decode([AutofillEntry].self, from: plain)
    }

    static func load() -> [AutofillEntry] {
        guard
            let directory = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group),
            let key = KeychainStore.read(account: "autofill-index", group: group),
            let data = try? Data(contentsOf: directory.appendingPathComponent(fileName)),
            let entries = try? decrypt(data, key: key)
        else {
            return []
        }
        return entries
    }

    static func register(_ entries: [AutofillEntry]) {
        var identities: [any ASCredentialIdentity] = []
        for entry in entries where !entry.domain.isEmpty {
            let service = ASCredentialServiceIdentifier(identifier: entry.domain, type: .domain)
            identities.append(ASPasswordCredentialIdentity(serviceIdentifier: service, user: entry.username, recordIdentifier: entry.id))
            if entry.totpSecret != nil {
                identities.append(ASOneTimeCodeCredentialIdentity(serviceIdentifier: service, label: entry.username, recordIdentifier: entry.id))
            }
        }
        ASCredentialIdentityStore.shared.replaceCredentialIdentities(identities) { _, _ in }
    }
}

enum IndexError: Error {
    case illisible
}

enum KeychainStore {
    static func save(_ data: Data, account: String, group: String?) {
        let query = base(account: account, group: group)
        SecItemDelete(query as CFDictionary)
        var insert = query
        insert[kSecValueData as String] = data
        insert[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        SecItemAdd(insert as CFDictionary, nil)
    }

    static func read(account: String, group: String?) -> Data? {
        var query = base(account: account, group: group)
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess else { return nil }
        return item as? Data
    }

    private static func base(account: String, group: String?) -> [String: Any] {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "com.localvault",
            kSecAttrAccount as String: account,
        ]
        if let group {
            query[kSecAttrAccessGroup as String] = group
        }
        return query
    }
}

enum TotpCode {
    static func current(uri: String, now: Date = Date()) -> String? {
        guard let secret = secret(from: uri) else { return nil }
        let counter = UInt64(now.timeIntervalSince1970) / 30
        var big = counter.bigEndian
        let counterData = Data(bytes: &big, count: 8)
        let code = HMAC<Insecure.SHA1>.authenticationCode(for: counterData, using: SymmetricKey(data: secret))
        let bytes = Data(code)
        let offset = Int(bytes[bytes.count - 1] & 0x0f)
        guard bytes.count >= offset + 4 else { return nil }
        let binary = (UInt32(bytes[offset] & 0x7f) << 24)
            | (UInt32(bytes[offset + 1]) << 16)
            | (UInt32(bytes[offset + 2]) << 8)
            | UInt32(bytes[offset + 3])
        return String(format: "%06d", binary % 1_000_000)
    }

    private static func secret(from uri: String) -> Data? {
        guard let components = URLComponents(string: uri),
              let raw = components.queryItems?.first(where: { $0.name == "secret" })?.value
        else { return nil }
        return base32Decode(raw)
    }

    private static func base32Decode(_ text: String) -> Data? {
        let alphabet = Array("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567")
        var buffer = 0
        var bits = 0
        var output = Data()
        for character in text.uppercased().filter({ $0 != "=" && $0 != " " }) {
            guard let value = alphabet.firstIndex(of: character) else { return nil }
            buffer = (buffer << 5) | value
            bits += 5
            if bits >= 8 {
                bits -= 8
                output.append(UInt8((buffer >> bits) & 0xff))
            }
        }
        return output
    }
}
