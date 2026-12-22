import AuthenticationServices
import CryptoKit
import Darwin
import Foundation
import Security

struct AutofillEntry: Identifiable, Codable {
    var id: String
    var title: String
    var domain: String
    var username: String
    var password: String
    var totpSecret: String?
    var favorite: Bool?
    var updatedMs: Int64?

    var canFillPassword: Bool { !password.isEmpty }
    var isFavorite: Bool { favorite ?? false }
    var updatedAtMs: Int64 { updatedMs ?? 0 }

    enum CodingKeys: String, CodingKey {
        case id, title, domain, username, password, favorite
        case totpSecret = "totp_secret"
        case updatedMs = "updated_ms"
    }
}

// Keep the credential type attached to the displayed row, even during search.
enum AutofillPickerSection {
    case suggested([AutofillEntry])
    case passkeys([AutofillPasskey])
    case entries([AutofillEntry])

    static func sections(suggestions: [AutofillEntry], entries: [AutofillEntry],
                         passkeys: [AutofillPasskey]) -> [Self] {
        var seen = Set<String>()
        let suggested = suggestions.filter { seen.insert($0.id).inserted }
        let remaining = entries.filter { seen.insert($0.id).inserted }
        var sections: [Self] = []
        if !suggested.isEmpty { sections.append(.suggested(suggested)) }
        if !passkeys.isEmpty { sections.append(.passkeys(passkeys)) }
        if !remaining.isEmpty { sections.append(.entries(remaining)) }
        return sections
    }

    var count: Int {
        switch self {
        case .suggested(let entries), .entries(let entries): return entries.count
        case .passkeys(let keys): return keys.count
        }
    }

    enum Row {
        case entry(AutofillEntry, suggested: Bool)
        case passkey(AutofillPasskey)
    }

    func row(at index: Int) -> Row? {
        guard (0..<count).contains(index) else { return nil }
        switch self {
        case .suggested(let entries): return .entry(entries[index], suggested: true)
        case .entries(let entries): return .entry(entries[index], suggested: false)
        case .passkeys(let keys): return .passkey(keys[index])
        }
    }
}

enum AutofillTextField: CaseIterable {
    case username, password, code

    func value(in entry: AutofillEntry) -> String? {
        switch self {
        case .username: return entry.username.isEmpty ? nil : entry.username
        case .password: return entry.password.isEmpty ? nil : entry.password
        case .code: return entry.totpSecret.flatMap { TotpCode.current(uri: $0) }
        }
    }
}

extension AutofillEntry {
    // A stale QuickType selection must never resolve to a different account.
    static func resolve(_ entries: [Self], record: String?, user: String, host: String) -> Self? {
        guard record != nil || !user.isEmpty else { return nil }
        let candidates = entries.filter { entry in
            if let record, record != entry.id { return false }
            let label = entry.username.isEmpty ? entry.title : entry.username
            return (user.isEmpty || label == user)
                && AutofillDomainMatcher.domainsMatch(host, entry.domain)
        }
        guard let match = candidates.first, candidates.allSatisfy({ $0.id == match.id }) else { return nil }
        return match
    }
}

struct AutofillPasskey: Identifiable, Codable {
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

struct AutofillUsageStat: Codable {
    var lastUsedMs: Int64
    var useCount: Int
}

enum AutofillSharedStore {
    static let appGroup = "group.com.soflution.localvault"
    static var keychainGroup: String {
        let prefix = (Bundle.main.object(forInfoDictionaryKey: "AppIdentifierPrefix") as? String) ?? ""
        return prefix.isEmpty ? "com.soflution.localvault" : "\(prefix)com.soflution.localvault"
    }
    static let fileName = "autofill.idx"
    static let passkeysFileName = "autofill_passkeys.idx"
    static let pendingPasskeysFileName = "pending_passkeys.idx"
    static let profilesFileName = "autofill_profiles.idx"
    static let usageFileName = "autofill_usage.idx"
    private static let magic = Data("LVIX".utf8)
    private static let aad = Data("localvault-autofill-v1".utf8)
    private static let passkeysAad = Data("localvault-passkeys-v1".utf8)
    private static let pendingPasskeysAad = Data("localvault-pending-passkeys-v1".utf8)
    private static let profilesAad = Data("localvault-profiles-v1".utf8)
    private static let usageAad = Data("localvault-usage-v1".utf8)

    static func save(_ entries: [AutofillEntry]) {
        guard writeEncrypted(entries, fileName: fileName, aad: aad) else { return }
        registerIdentities(entries: entries, passkeys: loadPasskeys())
    }

    static func load() -> [AutofillEntry] {
        readEncrypted(fileName: fileName, aad: aad) ?? []
    }

    // The extension can register another credential while the app imports a previous batch.
    // Use a stable lock file because the encrypted indexes are replaced atomically.
    private static func withPendingLock(_ body: (URL) -> Bool) -> Bool {
        guard let directory = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: appGroup
        ) else { return false }
        let lock = directory.appendingPathComponent("pending-passkeys.lock")
        let fd = open(lock.path, O_CREAT | O_RDWR | O_CLOEXEC, 0o600)
        guard fd >= 0 else { return false }
        defer { close(fd) }
        guard flock(fd, LOCK_EX) == 0 else { return false }
        defer { flock(fd, LOCK_UN) }
        return body(directory.appendingPathComponent(pendingPasskeysFileName))
    }

    static func unconfirmed(_ pending: [AutofillPasskey], saved: [AutofillPasskey]) -> [AutofillPasskey] {
        func equalBytes(_ left: String, _ right: String) -> Bool {
            guard let bytes = PasskeyCrypto.decodeBase64Flexible(left), !bytes.isEmpty else { return false }
            return bytes == PasskeyCrypto.decodeBase64Flexible(right)
        }
        return pending.filter { key in
            !saved.contains {
                $0.rpId.caseInsensitiveCompare(key.rpId) == .orderedSame
                    && equalBytes($0.credentialId, key.credentialId)
                    && equalBytes($0.userHandleB64, key.userHandleB64)
                    && equalBytes($0.privateKeyPkcs8B64, key.privateKeyPkcs8B64)
            }
        }
    }

    private static func pendingForWrite(_ url: URL) -> [AutofillPasskey]? {
        if !FileManager.default.fileExists(atPath: url.path) { return [] }
        return readEncrypted(fileName: pendingPasskeysFileName, aad: pendingPasskeysAad)
    }

    static func savePasskeys(_ passkeys: [AutofillPasskey]) {
        var merged = passkeys
        let saved = withPendingLock { url in
            guard let pending = pendingForWrite(url) else { return false }
            let remaining = unconfirmed(pending, saved: passkeys)
            for key in remaining where !merged.contains(where: {
                $0.rpId == key.rpId && $0.credentialId == key.credentialId
            }) {
                merged.append(key)
            }
            guard writeEncrypted(merged, fileName: passkeysFileName, aad: passkeysAad) else { return false }
            return remaining.count == pending.count
                || writeEncrypted(remaining, fileName: pendingPasskeysFileName, aad: pendingPasskeysAad)
        }
        if saved { registerIdentities(entries: load(), passkeys: merged) }
    }

    static func loadPasskeys() -> [AutofillPasskey] {
        readEncrypted(fileName: passkeysFileName, aad: passkeysAad) ?? []
    }

    static func appendPendingPasskey(_ passkey: AutofillPasskey) -> Bool {
        var current: [AutofillPasskey] = []
        let saved = withPendingLock { url in
            guard var pending = pendingForWrite(url) else { return false }
            if !pending.contains(where: { $0.credentialId == passkey.credentialId && $0.rpId == passkey.rpId }) {
                pending.append(passkey)
            }
            guard writeEncrypted(pending, fileName: pendingPasskeysFileName, aad: pendingPasskeysAad) else { return false }
            current = loadPasskeys()
            if !current.contains(where: { $0.credentialId == passkey.credentialId && $0.rpId == passkey.rpId }) {
                current.append(passkey)
            }
            return writeEncrypted(current, fileName: passkeysFileName, aad: passkeysAad)
        }
        if saved { registerIdentities(entries: load(), passkeys: current) }
        return saved
    }

    static func loadPendingPasskeys() -> [AutofillPasskey] {
        readEncrypted(fileName: pendingPasskeysFileName, aad: pendingPasskeysAad) ?? []
    }

    static func peekPendingPasskeysCxfJson() -> String? {
        let pending = loadPendingPasskeys()
        guard !pending.isEmpty else { return nil }
        let items: [[String: Any]] = pending.map { pk in
            var cred: [String: Any] = [
                "type": "passkey",
                "credentialId": pk.credentialId,
                "rpId": pk.rpId,
                "rpName": pk.rpName,
                "userName": pk.userName,
                "userDisplayName": pk.userDisplayName,
                "userHandle": pk.userHandleB64,
                "key": pk.privateKeyPkcs8B64,
                "signCount": Int(pk.signCount),
            ]
            if let created = pk.createdAtUnix, created > 0 {
                cred["creationAt"] = created
            }
            return [
                "id": pk.credentialId,
                "title": pk.title.isEmpty ? (pk.rpName.isEmpty ? pk.rpId : pk.rpName) : pk.title,
                "scope": ["urls": ["https://\(pk.rpId)"]],
                "credentials": [cred],
            ]
        }
        let root: [String: Any] = [
            "version": ["major": 1, "minor": 0],
            "exporter": "LocalVault AutoFill",
            "timestamp": Int64(Date().timeIntervalSince1970),
            "accounts": [[
                "id": "localvault-autofill",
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

    static func saveProfiles(_ profiles: [AutofillProfile]) {
        _ = writeEncrypted(profiles, fileName: profilesFileName, aad: profilesAad)
    }

    static func loadProfiles() -> [AutofillProfile] {
        readEncrypted(fileName: profilesFileName, aad: profilesAad) ?? []
    }

    static func loadUsage() -> [String: AutofillUsageStat] {
        readEncrypted(fileName: usageFileName, aad: usageAad) ?? [:]
    }

    static func recordUsage(entryId: String) {
        guard !entryId.isEmpty else { return }
        var stats = loadUsage()
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        let prev = stats[entryId]
        stats[entryId] = AutofillUsageStat(
            lastUsedMs: nowMs,
            useCount: (prev?.useCount ?? 0) + 1
        )
        _ = writeEncrypted(stats, fileName: usageFileName, aad: usageAad)
    }

    /// Immediately promotes the just-filled entry's TOTP identity in Apple's QuickType store so
    /// when a multi-account site transitions from login to the 2FA screen seconds later, iOS
    /// offers that exact account's 6-digit verification code right above the keyboard.
    static func promoteActiveOtp(for entry: AutofillEntry, completion: @escaping () -> Void) {
        guard #available(iOS 18.0, macOS 15.0, *),
              let rawSecret = entry.totpSecret,
              !rawSecret.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              TotpCode.current(uri: rawSecret) != nil
        else {
            completion()
            return
        }
        let entries = load()
        let passkeys = loadPasskeys()
        var finished = false
        let finishOnce: () -> Void = {
            DispatchQueue.main.async {
                guard !finished else { return }
                finished = true
                completion()
            }
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.45, execute: finishOnce)
        registerIdentities(
            entries: entries,
            passkeys: passkeys,
            promotedOtpEntry: entry,
            completion: finishOnce
        )
    }

    static func clear() {
        if let directory = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: appGroup
        ) {
            try? FileManager.default.removeItem(at: directory.appendingPathComponent(fileName))
            try? FileManager.default.removeItem(at: directory.appendingPathComponent(passkeysFileName))
            try? FileManager.default.removeItem(at: directory.appendingPathComponent(pendingPasskeysFileName))
            try? FileManager.default.removeItem(at: directory.appendingPathComponent(profilesFileName))
            try? FileManager.default.removeItem(at: directory.appendingPathComponent(usageFileName))
        }
        KeychainHelper.delete(account: "autofill-index-key", accessGroup: keychainGroup)
        ASCredentialIdentityStore.shared.removeAllCredentialIdentities { _, _ in }
    }

    @discardableResult
    private static func writeEncrypted<T: Encodable>(_ value: T, fileName: String, aad: Data) -> Bool {
        guard let directory = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: appGroup
        ) else {
            return false
        }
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
            let target = directory.appendingPathComponent(fileName)
            try output.write(to: target, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
            return true
        } catch {
            return false
        }
    }

    private static func readEncrypted<T: Decodable>(fileName: String, aad: Data) -> T? {
        guard
            let directory = FileManager.default.containerURL(
                forSecurityApplicationGroupIdentifier: appGroup
            ),
            let keyData = KeychainHelper.read(account: "autofill-index-key", accessGroup: keychainGroup),
            let data = try? Data(contentsOf: directory.appendingPathComponent(fileName)),
            let decoded: T = try? decryptPayload(data, keyData: keyData, aad: aad)
        else {
            return nil
        }
        return decoded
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

    private static func identityRank(
        for entry: AutofillEntry,
        usage: [String: AutofillUsageStat],
        nowMs: Int64,
        isPromoted: Bool = false
    ) -> Int {
        if isPromoted {
            return 100_000
        }
        var rank = entry.isFavorite ? 60 : 10
        if let stat = usage[entry.id] {
            rank += min(stat.useCount, 100) * 10
            let ageMs = max(0, nowMs - stat.lastUsedMs)
            let dayMs: Int64 = 86_400_000
            if ageMs <= 7 * dayMs {
                rank += 500
            } else if ageMs <= 30 * dayMs {
                rank += 250
            } else if ageMs <= 180 * dayMs {
                rank += 100
            } else {
                rank += 40
            }
        }
        return rank
    }

    private static func registerIdentities(
        entries: [AutofillEntry],
        passkeys: [AutofillPasskey],
        promotedOtpEntry: AutofillEntry? = nil,
        completion: (() -> Void)? = nil
    ) {
        let usage = loadUsage()
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)

        let passwordEntries = entries.filter(\.canFillPassword)
        let otpEntries = entries.filter {
            guard let s = $0.totpSecret else { return false }
            return !s.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }

        if #available(iOS 17.0, macOS 14.0, *) {
            var identities: [any ASCredentialIdentity] = []
            var seenPasswords = Set<String>()
            for entry in passwordEntries {
                let domains = AutofillDomainMatcher.identityDomains(for: entry.domain)
                guard !domains.isEmpty else { continue }
                let userLabel = entry.username.isEmpty ? entry.title : entry.username
                let rank = identityRank(for: entry, usage: usage, nowMs: nowMs)
                for domain in domains {
                    let key = "\(entry.id)|\(domain)"
                    guard seenPasswords.insert(key).inserted else { continue }
                    let service = ASCredentialServiceIdentifier(identifier: domain, type: .domain)
                    let identity = ASPasswordCredentialIdentity(
                        serviceIdentifier: service,
                        user: userLabel,
                        recordIdentifier: entry.id
                    )
                    identity.rank = rank
                    identities.append(identity)
                }
            }
            if #available(iOS 18.0, macOS 15.0, *) {
                var seenOtps = Set<String>()
                var orderedOtps = otpEntries
                if let promoted = promotedOtpEntry {
                    orderedOtps.removeAll { $0.id == promoted.id }
                    orderedOtps.insert(promoted, at: 0)
                }
                for entry in orderedOtps {
                    let domains = AutofillDomainMatcher.identityDomains(for: entry.domain)
                    guard !domains.isEmpty else { continue }
                    let userLabel = entry.username.isEmpty ? entry.title : entry.username
                    let isPromoted = (entry.id == promotedOtpEntry?.id)
                    let rank = identityRank(
                        for: entry,
                        usage: usage,
                        nowMs: nowMs,
                        isPromoted: isPromoted
                    )
                    for domain in domains {
                        let key = "\(entry.id)|\(domain)"
                        guard seenOtps.insert(key).inserted else { continue }
                        let service = ASCredentialServiceIdentifier(identifier: domain, type: .domain)
                        let identity = ASOneTimeCodeCredentialIdentity(
                            serviceIdentifier: service,
                            label: userLabel,
                            recordIdentifier: entry.id
                        )
                        identity.rank = rank
                        identities.append(identity)
                    }
                }
            }
            for pk in passkeys where !pk.rpId.isEmpty {
                if let credID = PasskeyCrypto.decodeBase64Flexible(pk.credentialId),
                   !credID.isEmpty,
                   let userHandle = PasskeyCrypto.decodeBase64Flexible(pk.userHandleB64)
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
            var identities: [ASPasswordCredentialIdentity] = []
            var seenPasswords = Set<String>()
            for entry in passwordEntries {
                let domains = AutofillDomainMatcher.identityDomains(for: entry.domain)
                guard !domains.isEmpty else { continue }
                let userLabel = entry.username.isEmpty ? entry.title : entry.username
                let rank = identityRank(for: entry, usage: usage, nowMs: nowMs)
                for domain in domains {
                    let key = "\(entry.id)|\(domain)"
                    guard seenPasswords.insert(key).inserted else { continue }
                    let service = ASCredentialServiceIdentifier(identifier: domain, type: .domain)
                    let identity = ASPasswordCredentialIdentity(
                        serviceIdentifier: service,
                        user: userLabel,
                        recordIdentifier: entry.id
                    )
                    identity.rank = rank
                    identities.append(identity)
                }
            }
            ASCredentialIdentityStore.shared.replaceCredentialIdentities(with: identities) { _, _ in
                completion?()
            }
        }
    }
}

enum AutofillDomainMatcher {
    private static let multiPartSuffixes: Set<String> = [
        "co.uk", "org.uk", "ac.uk", "gov.uk",
        "co.jp", "ne.jp", "or.jp",
        "com.au", "net.au", "org.au",
        "com.br", "com.mx", "co.nz", "co.za", "co.in",
        "com.sg", "com.hk", "com.tw", "co.kr", "com.cn",
        "com.tr", "com.ar", "com.co", "com.pl", "com.ua",
        "com.es", "com.fr", "asso.fr", "gouv.fr", "tm.fr",
    ]

    private static let multiTenantPlatforms: Set<String> = [
        "github.io", "gitlab.io", "pages.dev", "workers.dev",
        "vercel.app", "netlify.app", "herokuapp.com", "appspot.com",
        "firebaseapp.com", "web.app", "cloudfront.net", "azurewebsites.net",
        "s3.amazonaws.com", "blogspot.com", "wordpress.com", "tumblr.com",
        "wixsite.com", "myshopify.com", "notion.site", "fly.dev",
        "onrender.com", "railway.app", "supabase.co",
    ]

    private static let equivalentDomainGroups: [[String]] = [
        ["facebook.com", "fb.com", "messenger.com", "meta.com", "workplace.com"],
        [
            "google.com", "google.fr", "google.co.uk", "google.de", "google.es",
            "google.it", "google.ca", "google.be", "google.ch", "gmail.com",
            "youtube.com", "android.com",
        ],
        ["apple.com", "icloud.com", "me.com", "mac.com"],
        [
            "microsoft.com", "live.com", "outlook.com", "hotmail.com", "hotmail.fr",
            "msn.com", "office.com", "office365.com", "microsoftonline.com",
            "xbox.com", "skype.com",
        ],
        [
            "amazon.com", "amazon.fr", "amazon.co.uk", "amazon.de", "amazon.es",
            "amazon.it", "amazon.ca", "amazon.co.jp", "audible.com", "audible.fr",
            "primevideo.com",
        ],
        ["x.com", "twitter.com"],
        ["paypal.com", "paypal.fr", "paypal.me"],
        ["yahoo.com", "yahoo.fr", "ymail.com"],
        ["proton.me", "protonmail.com", "protonmail.ch"],
        ["ebay.com", "ebay.fr", "ebay.co.uk", "ebay.de"],
    ]

    /// Compact equivalent sets registered directly in Apple's QuickType store so cross-brand
    /// logins (e.g. saved on fb.com / meta.com, signing in on facebook.com) appear immediately.
    private static let quickTypeExpansionGroups: [[String]] = [
        ["facebook.com", "fb.com", "messenger.com", "meta.com"],
        ["x.com", "twitter.com"],
        ["apple.com", "icloud.com"],
        ["proton.me", "protonmail.com"],
        ["paypal.com", "paypal.fr"],
    ]

    static func normalizeHost(_ raw: String) -> String {
        var cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if let schemeRange = cleaned.range(of: "://") {
            cleaned = String(cleaned[schemeRange.upperBound...])
        }
        if let sepIdx = cleaned.firstIndex(where: { $0 == "/" || $0 == "?" || $0 == "#" }) {
            cleaned = String(cleaned[..<sepIdx])
        }
        if let atIdx = cleaned.lastIndex(of: "@") {
            cleaned = String(cleaned[cleaned.index(after: atIdx)...])
        }
        if let colon = cleaned.firstIndex(of: ":") {
            cleaned = String(cleaned[..<colon])
        }
        while cleaned.hasSuffix(".") {
            cleaned.removeLast()
        }
        if cleaned.hasPrefix("www.") {
            cleaned = String(cleaned.dropFirst(4))
        }
        return cleaned
    }

    static func registrableDomain(_ rawHost: String) -> String {
        let host = normalizeHost(rawHost)
        guard !host.isEmpty, host != "localhost", host.contains(".") else {
            return host
        }
        if isIPAddress(host) {
            return host
        }
        for platform in multiTenantPlatforms {
            if host == platform || host.hasSuffix("." + platform) {
                return host
            }
        }
        let labels = host.split(separator: ".").map(String.init)
        let keep: Int
        if labels.count >= 3 {
            let lastTwo = "\(labels[labels.count - 2]).\(labels[labels.count - 1])"
            keep = multiPartSuffixes.contains(lastTwo) ? 3 : 2
        } else {
            keep = 2
        }
        guard labels.count > keep else {
            return host
        }
        return labels.suffix(keep).joined(separator: ".")
    }

    static func identityDomains(for rawDomain: String) -> [String] {
        let reg = registrableDomain(rawDomain)
        guard !reg.isEmpty, reg.contains(".") else { return [] }
        var out: [String] = [reg]
        for group in quickTypeExpansionGroups where group.contains(reg) {
            for candidate in group where !out.contains(candidate) {
                out.append(candidate)
            }
            return out
        }
        for group in equivalentDomainGroups where group.contains(reg) {
            if let primary = group.first, !out.contains(primary) {
                out.append(primary)
            }
            break
        }
        return out
    }

    static func domainsMatch(_ rawA: String, _ rawB: String) -> Bool {
        let a = normalizeHost(rawA)
        let b = normalizeHost(rawB)
        guard !a.isEmpty, !b.isEmpty, a.contains("."), b.contains(".") else {
            return false
        }
        if a == b || a.hasSuffix("." + b) || b.hasSuffix("." + a) {
            return true
        }
        let regA = registrableDomain(a)
        let regB = registrableDomain(b)
        if regA == regB {
            return true
        }
        for group in equivalentDomainGroups {
            if group.contains(regA) && group.contains(regB) {
                return true
            }
        }
        return false
    }

    private static func isIPAddress(_ host: String) -> Bool {
        let parts = host.split(separator: ".")
        guard parts.count == 4 else { return false }
        return parts.allSatisfy { part in
            guard let n = Int(part), n >= 0, n <= 255 else { return false }
            return true
        }
    }
}

enum PasskeyCrypto {
    static func matching(_ keys: [AutofillPasskey], rp: String, allowed: Set<Data>) -> [AutofillPasskey] {
        guard !rp.isEmpty else { return [] }
        return keys.filter { key in
            guard key.rpId.lowercased() == rp.lowercased(),
                  let id = decodeBase64Flexible(key.credentialId), !id.isEmpty else { return false }
            return allowed.isEmpty || allowed.contains(id)
        }
    }

    // UP (0x01) | UV (0x04) | BE (0x08) | BS (0x10) | AT (0x40) = 0x5D
    private static let flagsRegistration: UInt8 = 0x5D
    // UP (0x01) | UV (0x04) | BE (0x08) | BS (0x10) = 0x1D
    private static let flagsAssertion: UInt8 = 0x1D

    struct RegistrationResult {
        let passkey: AutofillPasskey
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
        userHandle: Data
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

        // Raw representation of P-256 public key in CryptoKit is 64 bytes: X (32B) || Y (32B).
        let rawPub = privateKey.publicKey.rawRepresentation
        guard rawPub.count == 64 else { return nil }
        let xCoord = rawPub.prefix(32)
        let yCoord = rawPub.suffix(32)
        let coseKey = encodeCoseEs256Key(x: xCoord, y: yCoord)

        let rpHash = Data(SHA256.hash(data: Data(normalizedRp.utf8)))
        var authData = Data()
        authData.append(rpHash)
        authData.append(flagsRegistration)
        authData.append(contentsOf: [0, 0, 0, 0]) // signCount = 0 for synced passkeys
        authData.append(Data(repeating: 0, count: 16)) // zero AAGUID for "none" attestation
        var credLenBE = UInt16(credentialID.count).bigEndian
        authData.append(Data(bytes: &credLenBE, count: 2))
        authData.append(credentialID)
        authData.append(coseKey)

        let attestationObject = encodeNoneAttestationObject(authData: authData)

        let now = Int64(Date().timeIntervalSince1970)
        let pk = AutofillPasskey(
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
        passkey: AutofillPasskey,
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

    // CTAP2 canonical CBOR: { 1: 2, 3: -7, -1: 1, -2: x, -3: y }
    private static func encodeCoseEs256Key(x: Data, y: Data) -> Data {
        var out = Data()
        cborHead(&out, major: 5, value: 5)
        cborHead(&out, major: 0, value: 1); cborHead(&out, major: 0, value: 2)
        cborHead(&out, major: 0, value: 3); cborHead(&out, major: 1, value: 6) // -7
        cborHead(&out, major: 1, value: 0); cborHead(&out, major: 0, value: 1) // -1: 1
        cborHead(&out, major: 1, value: 1); cborBytes(&out, x) // -2: x
        cborHead(&out, major: 1, value: 2); cborBytes(&out, y) // -3: y
        return out
    }

    // CTAP2 canonical CBOR: { "fmt": "none", "attStmt": {}, "authData": authData }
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

private enum KeychainHelper {
    static func save(_ data: Data, account: String, accessGroup: String) {
        let query = baseQuery(account: account, accessGroup: accessGroup)
        SecItemDelete(query as CFDictionary)
        var insert = query
        insert[kSecValueData as String] = data
        insert[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(insert as CFDictionary, nil)
        if status != errSecSuccess {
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
        let trimmed = uri.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }

        var rawSecret: String?
        var period: UInt64 = 30
        var digits = 6
        var algo = "SHA1"

        if trimmed.lowercased().hasPrefix("otpauth://") {
            let encoded = trimmed.replacingOccurrences(of: " ", with: "%20")
            if let components = URLComponents(string: trimmed) ?? URLComponents(string: encoded),
               let items = components.queryItems
            {
                rawSecret = items.first(where: { $0.name.lowercased() == "secret" })?.value
                if let pStr = items.first(where: { $0.name.lowercased() == "period" })?.value,
                   let pVal = UInt64(pStr), pVal > 0
                {
                    period = pVal
                }
                if let dStr = items.first(where: { $0.name.lowercased() == "digits" })?.value,
                   let dVal = Int(dStr)
                {
                    digits = dVal
                }
                if let aStr = items.first(where: { $0.name.lowercased() == "algorithm" })?.value,
                   !aStr.isEmpty
                {
                    algo = aStr.uppercased()
                }
            } else if let qIndex = trimmed.firstIndex(of: "?") {
                let queryPart = trimmed[trimmed.index(after: qIndex)...]
                for pair in queryPart.split(separator: "&") {
                    let kv = pair.split(separator: "=", maxSplits: 1)
                    guard kv.count == 2 else { continue }
                    let key = kv[0].lowercased()
                    let val = String(kv[1]).removingPercentEncoding ?? String(kv[1])
                    if key == "secret" { rawSecret = val }
                    else if key == "period", let p = UInt64(val), p > 0 { period = p }
                    else if key == "digits", let d = Int(val) { digits = d }
                    else if key == "algorithm", !val.isEmpty { algo = val.uppercased() }
                }
            }
        } else {
            // Raw Base32 secret stored without otpauth:// wrapper
            rawSecret = trimmed
        }

        guard let secretText = rawSecret,
              let secret = base32Decode(secretText),
              !secret.isEmpty
        else { return nil }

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
