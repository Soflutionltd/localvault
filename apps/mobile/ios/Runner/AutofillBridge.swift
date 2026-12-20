import AuthenticationServices
import Flutter
import UIKit

enum AutofillChannel {
    static let name = "com.soflution.localvault/autofill"

    static func register(messenger: FlutterBinaryMessenger) {
        let channel = FlutterMethodChannel(name: name, binaryMessenger: messenger)
        channel.setMethodCallHandler { call, result in
            switch call.method {
            case "isEnabled":
                ASCredentialIdentityStore.shared.getState { state in
                    DispatchQueue.main.async {
                        result(state.isEnabled)
                    }
                }
            case "syncEntries":
                guard
                    let args = call.arguments as? [String: Any],
                    let rawList = args["entries"] as? [[String: Any]]
                else {
                    result(0)
                    return
                }
                let entries: [AutofillEntry] = rawList.compactMap { dict in
                    guard
                        let id = dict["id"] as? String,
                        let title = dict["title"] as? String,
                        let domain = dict["domain"] as? String,
                        let username = dict["username"] as? String,
                        let password = dict["password"] as? String
                    else { return nil }
                    return AutofillEntry(
                        id: id,
                        title: title,
                        domain: domain,
                        username: username,
                        password: password,
                        totpSecret: dict["totp_secret"] as? String,
                        favorite: dict["favorite"] as? Bool,
                        updatedMs: (dict["updated_ms"] as? NSNumber)?.int64Value
                    )
                }
                DispatchQueue.global(qos: .userInitiated).async {
                    AutofillSharedStore.save(entries)
                    DispatchQueue.main.async {
                        result(entries.count)
                    }
                }
            case "syncPasskeys":
                guard
                    let args = call.arguments as? [String: Any],
                    let rawList = args["passkeys"] as? [[String: Any]]
                else {
                    result(0)
                    return
                }
                let passkeys: [AutofillPasskey] = rawList.compactMap { dict in
                    guard
                        let credentialId = dict["credential_id"] as? String,
                        let rpId = dict["rp_id"] as? String,
                        let privateKey = dict["private_key_pkcs8_b64"] as? String
                    else { return nil }
                    return AutofillPasskey(
                        itemId: (dict["item_id"] as? String) ?? "",
                        title: (dict["title"] as? String) ?? rpId,
                        credentialId: credentialId,
                        rpId: rpId,
                        rpName: (dict["rp_name"] as? String) ?? "",
                        userName: (dict["user_name"] as? String) ?? "",
                        userDisplayName: (dict["user_display_name"] as? String) ?? "",
                        userHandleB64: (dict["user_handle_b64"] as? String) ?? "",
                        privateKeyPkcs8B64: privateKey,
                        signCount: UInt32((dict["sign_count"] as? Int) ?? 0),
                        createdAtUnix: nil
                    )
                }
                DispatchQueue.global(qos: .userInitiated).async {
                    AutofillSharedStore.savePasskeys(passkeys)
                    DispatchQueue.main.async {
                        result(passkeys.count)
                    }
                }
            case "peekPendingPasskeysCxf":
                DispatchQueue.global(qos: .userInitiated).async {
                    let json = AutofillSharedStore.peekPendingPasskeysCxfJson()
                    DispatchQueue.main.async {
                        result(json)
                    }
                }
            case "syncProfiles":
                guard
                    let args = call.arguments as? [String: Any],
                    let rawList = args["profiles"] as? [[String: Any]]
                else {
                    result(0)
                    return
                }
                let profiles: [AutofillProfile] = rawList.compactMap { dict in
                    guard
                        let id = dict["id"] as? String,
                        let kind = dict["kind"] as? String,
                        let title = dict["title"] as? String
                    else { return nil }
                    let rawFields = dict["custom_fields"] as? [[String: Any]] ?? []
                    let fields: [AutofillProfileField] = rawFields.compactMap { f in
                        guard let name = f["name"] as? String, let value = f["value"] as? String else { return nil }
                        return AutofillProfileField(
                            name: name,
                            value: value,
                            kind: (f["kind"] as? String) ?? "text",
                            section: (f["section"] as? String) ?? ""
                        )
                    }
                    return AutofillProfile(
                        id: id,
                        kind: kind,
                        title: title,
                        subtitle: (dict["subtitle"] as? String) ?? "",
                        brand: (dict["brand"] as? String) ?? "",
                        last4: (dict["last4"] as? String) ?? "",
                        customFields: fields
                    )
                }
                DispatchQueue.global(qos: .userInitiated).async {
                    AutofillSharedStore.saveProfiles(profiles)
                    DispatchQueue.main.async {
                        result(profiles.count)
                    }
                }
            case "clearEntries":
                AutofillSharedStore.clear()
                result(nil)
            case "requestEnable":
                DispatchQueue.main.async {
                    if #available(iOS 18.0, *) {
                        ASSettingsHelper.requestToTurnOnCredentialProviderExtension { enabled in
                            DispatchQueue.main.async {
                                result(enabled)
                            }
                        }
                    } else if #available(iOS 17.0, *) {
                        ASSettingsHelper.openCredentialProviderAppSettings { error in
                            DispatchQueue.main.async {
                                if error != nil, let url = URL(string: UIApplication.openSettingsURLString) {
                                    UIApplication.shared.open(url, options: [:], completionHandler: nil)
                                }
                                result(false)
                            }
                        }
                    } else {
                        if let url = URL(string: UIApplication.openSettingsURLString) {
                            UIApplication.shared.open(url, options: [:], completionHandler: nil)
                        }
                        result(false)
                    }
                }
            case "openSettings":
                DispatchQueue.main.async {
                    if #available(iOS 17.0, *) {
                        ASSettingsHelper.openCredentialProviderAppSettings { error in
                            DispatchQueue.main.async {
                                if error != nil, let url = URL(string: UIApplication.openSettingsURLString) {
                                    UIApplication.shared.open(url, options: [:], completionHandler: nil)
                                }
                                result(nil)
                            }
                        }
                    } else {
                        if let url = URL(string: UIApplication.openSettingsURLString) {
                            UIApplication.shared.open(url, options: [:], completionHandler: nil)
                        }
                        result(nil)
                    }
                }
            default:
                result(FlutterMethodNotImplemented)
            }
        }
    }
}

enum ICloudBackupChannel {
    static let name = "com.soflution.localvault/icloud"
    static let containerId = "iCloud.com.soflution.localvault"

    static func register(messenger: FlutterBinaryMessenger) {
        let channel = FlutterMethodChannel(name: name, binaryMessenger: messenger)
        channel.setMethodCallHandler { call, result in
            switch call.method {
            case "getContainerPath":
                DispatchQueue.global(qos: .userInitiated).async {
                    let fm = FileManager.default
                    let base =
                        fm.url(forUbiquityContainerIdentifier: containerId)
                        ?? fm.url(forUbiquityContainerIdentifier: nil)
                    guard let root = base else {
                        DispatchQueue.main.async { result(nil) }
                        return
                    }
                    // Availability checks must not create backup folders. The vault
                    // engine creates this directory only when configuring a backup.
                    let docs = root.appendingPathComponent("Documents", isDirectory: true)
                    DispatchQueue.main.async { result(docs.path) }
                }
            default:
                result(FlutterMethodNotImplemented)
            }
        }
    }
}

enum CredentialExchangeChannel {
    static let name = "com.soflution.localvault/credential_exchange"

    private static let lock = NSLock()
    private static var channel: FlutterMethodChannel?
    private static var pendingPayloads: [String] = []
    private static var importsInFlight = 0
    private static var lastError: String?

    static func register(messenger: FlutterBinaryMessenger) {
        let ch = FlutterMethodChannel(name: name, binaryMessenger: messenger)
        ch.setMethodCallHandler { call, result in
            switch call.method {
            case "hasIncomingTransfer":
                // Check intent without fetching credentials or consuming a pending error.
                let pending = lock.withLock {
                    importsInFlight > 0 || !pendingPayloads.isEmpty || lastError != nil
                }
                result(pending)
            case "peekPendingPayload":
                lock.lock()
                let next = pendingPayloads.first
                lock.unlock()
                result(next)
            case "ackPendingPayload":
                lock.lock()
                if !pendingPayloads.isEmpty {
                    pendingPayloads.removeFirst()
                }
                lock.unlock()
                result(nil)
            case "consumeLastError":
                lock.lock()
                let err = lastError
                lastError = nil
                lock.unlock()
                result(err)
            case "canExport":
                if #available(iOS 26.0, *) {
                    result(true)
                } else {
                    result(false)
                }
            case "exportCxfPayload":
                guard
                    let args = call.arguments as? [String: Any],
                    let cxfJson = args["json"] as? String,
                    !cxfJson.isEmpty
                else {
                    result(FlutterError(code: "INVALID_ARGS", message: "Données CXF manquantes.", details: nil))
                    return
                }
                if #available(iOS 26.0, *) {
                    DispatchQueue.main.async {
                        guard let window = activePresentationWindow() else {
                            result(FlutterError(code: "NO_WINDOW", message: "Fenêtre iOS introuvable pour le transfert.", details: nil))
                            return
                        }
                        Task { @MainActor in
                            do {
                                let manager = ASCredentialExportManager(presentationAnchor: window)
                                let options = try await manager.requestExport()
                                let payload = try buildExportedCredentialData(
                                    fromCxfJson: cxfJson,
                                    formatVersion: options.formatVersion
                                )
                                try await manager.exportCredentials(payload)
                                result(true)
                            } catch {
                                let nsErr = error as NSError
                                if nsErr.domain == NSCocoaErrorDomain && nsErr.code == NSUserCancelledError {
                                    result(false)
                                } else {
                                    result(FlutterError(
                                        code: "EXPORT_FAILED",
                                        message: error.localizedDescription,
                                        details: nil
                                    ))
                                }
                            }
                        }
                    }
                } else {
                    result(FlutterError(
                        code: "UNSUPPORTED_OS",
                        message: "Le transfert direct vers une autre app nécessite iOS 26 ou supérieur.",
                        details: nil
                    ))
                }
            default:
                result(FlutterMethodNotImplemented)
            }
        }
        lock.lock()
        channel = ch
        lock.unlock()
    }

    @discardableResult
    static func handleUserActivity(_ userActivity: NSUserActivity) -> Bool {
        if #available(iOS 26.0, *) {
            guard userActivity.activityType == ASCredentialExchangeActivity else {
                return false
            }
            guard let token = userActivity.userInfo?[ASCredentialImportToken] as? UUID else {
                enqueueError("missing_transfer_token")
                return true
            }
            lock.withLock { importsInFlight += 1 }
            Task {
                defer { lock.withLock { importsInFlight -= 1 } }
                do {
                    let manager = ASCredentialImportManager()
                    let exported = try await manager.importCredentials(token: token)
                    let jsonString = try serializeToCxfJson(exported)
                    enqueuePayload(jsonString)
                } catch {
                    enqueueError("transfer_failed")
                }
            }
            return true
        }
        return false
    }

    private static func enqueuePayload(_ json: String) {
        lock.lock()
        pendingPayloads.append(json)
        let activeChannel = channel
        lock.unlock()
        DispatchQueue.main.async {
            activeChannel?.invokeMethod("onCredentialExchangeReady", arguments: nil)
        }
    }

    private static func enqueueError(_ message: String) {
        lock.lock()
        lastError = message
        let activeChannel = channel
        lock.unlock()
        DispatchQueue.main.async {
            activeChannel?.invokeMethod("onCredentialExchangeError", arguments: message)
        }
    }

    @available(iOS 26.0, *)
    private static func serializeToCxfJson(_ data: ASExportedCredentialData) throws -> String {
        let accountsJson: [[String: Any]] = data.accounts.map { account in
            let collectionsJson: [[String: Any]] = account.collections.map { serializeCollection($0) }
            let itemsJson: [[String: Any]] = account.items.map { item in
                var dict: [String: Any] = [
                    "id": item.id.base64EncodedString(),
                    "title": item.title,
                    "favorite": item.favorite,
                    "tags": item.tags,
                ]
                if let created = item.created {
                    dict["creationAt"] = Int64(created.timeIntervalSince1970)
                }
                if let modified = item.lastModified {
                    dict["modifiedAt"] = Int64(modified.timeIntervalSince1970)
                }
                if let subtitle = item.subtitle, !subtitle.isEmpty {
                    dict["subtitle"] = subtitle
                }
                if let scope = item.scope {
                    dict["scope"] = [
                        "urls": scope.urls.map { $0.absoluteString }
                    ]
                }
                dict["credentials"] = item.credentials.compactMap { serializeCredential($0) }
                return dict
            }
            return [
                "id": account.id.base64EncodedString(),
                "userName": account.userName,
                "email": account.email,
                "collections": collectionsJson,
                "items": itemsJson,
            ]
        }

        let root: [String: Any] = [
            "version": ["major": 1, "minor": 0],
            "exporter": data.exporterDisplayName.isEmpty
                ? data.exporterRelyingPartyIdentifier
                : data.exporterDisplayName,
            "timestamp": Int64(data.timestamp.timeIntervalSince1970),
            "accounts": accountsJson,
        ]
        let serialized = try JSONSerialization.data(withJSONObject: root, options: [])
        return String(decoding: serialized, as: UTF8.self)
    }

    @available(iOS 26.0, *)
    private static func serializeCollection(_ collection: ASImportableCollection) -> [String: Any] {
        return [
            "id": collection.id.base64EncodedString(),
            "title": collection.title,
            "items": collection.items.map { ["item": $0.item.base64EncodedString()] },
            "subCollections": collection.subcollections.map { serializeCollection($0) },
        ]
    }

    @available(iOS 26.0, *)
    private static func serializeCredential(_ cred: ASImportableCredential) -> [String: Any]? {
        switch cred {
        case .passkey(let pk):
            return [
                "type": "passkey",
                "credentialId": base64Url(pk.credentialID),
                "rpId": pk.relyingPartyIdentifier,
                "userName": pk.userName,
                "userDisplayName": pk.userDisplayName,
                "userHandle": base64Url(pk.userHandle),
                "key": base64Url(pk.key),
            ]
        case .basicAuthentication(let basic):
            var out: [String: Any] = ["type": "basic-auth"]
            if let u = basic.userName { out["userName"] = ["value": u.value] }
            if let p = basic.password { out["password"] = ["value": p.value] }
            return out
        case .totp(let totp):
            let secretStr = encodeTotpSecret(totp.secret)
            var out: [String: Any] = [
                "type": "totp",
                "secret": secretStr,
                "period": Int(totp.period),
                "digits": Int(totp.digits),
                "algorithm": totp.algorithm.rawValue.uppercased(),
            ]
            if let issuer = totp.issuer, !issuer.isEmpty { out["issuer"] = issuer }
            if let userName = totp.userName, !userName.isEmpty { out["username"] = userName }
            return out
        case .note(let note):
            return [
                "type": "note",
                "content": ["value": note.content.value],
            ]
        case .customFields(let section):
            let fields: [[String: Any]] = section.fields.map { f in
                var entry: [String: Any] = [
                    "value": f.value,
                    "fieldType": f.fieldType.rawValue,
                ]
                if let label = f.label { entry["label"] = label }
                return entry
            }
            var out: [String: Any] = [
                "type": "custom-fields",
                "fields": fields,
            ]
            if let label = section.label { out["label"] = label }
            return out
        case .creditCard(let card):
            var out: [String: Any] = ["type": "credit-card"]
            if let v = card.fullName { out["fullName"] = ["value": v.value] }
            if let v = card.number { out["number"] = ["value": v.value] }
            if let v = card.cardType { out["cardType"] = ["value": v.value] }
            if let v = card.expiryDate { out["expiryDate"] = ["value": v.value] }
            if let v = card.verificationNumber { out["verificationNumber"] = ["value": v.value] }
            if let v = card.pin { out["pin"] = ["value": v.value] }
            return out
        case .sshKey(let ssh):
            return [
                "type": "ssh-key",
                "keyType": ssh.keyType,
                "privateKey": String(decoding: ssh.privateKey, as: UTF8.self),
            ]
        case .wifi(let wifi):
            var out: [String: Any] = ["type": "wifi"]
            if let v = wifi.ssid { out["ssid"] = ["value": v.value] }
            if let v = wifi.passphrase { out["networkSecurityKey"] = ["value": v.value] }
            return out
        case .apiKey(let api):
            var out: [String: Any] = ["type": "api-key"]
            if let v = api.key { out["key"] = ["value": v.value] }
            if let v = api.userName { out["userName"] = ["value": v.value] }
            return out
        default:
            return nil
        }
    }

    private static func base64Url(_ data: Data) -> String {
        return data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    private static func encodeTotpSecret(_ data: Data) -> String {
        if let asText = String(data: data, encoding: .utf8) {
            let clean = asText.trimmingCharacters(in: .whitespacesAndNewlines)
            let isBase32 = clean.count >= 16 && clean.unicodeScalars.allSatisfy { s in
                (s >= "A" && s <= "Z") || (s >= "a" && s <= "z") || (s >= "2" && s <= "7") || s == "="
            }
            if isBase32 {
                return clean.uppercased()
            }
        }
        let alphabet = Array("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567")
        var output = ""
        var buffer: UInt32 = 0
        var bitsLeft = 0
        for byte in data {
            buffer = (buffer << 8) | UInt32(byte)
            bitsLeft += 8
            while bitsLeft >= 5 {
                bitsLeft -= 5
                let idx = Int((buffer >> bitsLeft) & 0x1F)
                output.append(alphabet[idx])
            }
        }
        if bitsLeft > 0 {
            let idx = Int((buffer << (5 - bitsLeft)) & 0x1F)
            output.append(alphabet[idx])
        }
        return output
    }

    @MainActor
    private static func activePresentationWindow() -> UIWindow? {
        for scene in UIApplication.shared.connectedScenes {
            guard let windowScene = scene as? UIWindowScene else { continue }
            if let key = windowScene.windows.first(where: { $0.isKeyWindow }) {
                return key
            }
            if let first = windowScene.windows.first {
                return first
            }
        }
        return nil
    }

    private static func decodeBase64OrUrl(_ input: String) -> Data {
        let trimmed = input.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { return Data() }
        var normalized = trimmed
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        let rem = normalized.count % 4
        if rem > 0 {
            normalized.append(String(repeating: "=", count: 4 - rem))
        }
        if let decoded = Data(base64Encoded: normalized) {
            return decoded
        }
        return Data(trimmed.utf8)
    }

    @available(iOS 26.0, *)
    private static func buildExportedCredentialData(
        fromCxfJson cxfJson: String,
        formatVersion: ASExportedCredentialData.FormatVersion
    ) throws -> ASExportedCredentialData {
        guard
            let jsonData = cxfJson.data(using: .utf8),
            let root = try JSONSerialization.jsonObject(with: jsonData, options: []) as? [String: Any]
        else {
            throw NSError(
                domain: "LocalVault.CredentialExchange",
                code: 1,
                userInfo: [NSLocalizedDescriptionKey: "Format JSON CXF invalide."]
            )
        }

        let rpId = (root["exporterRpId"] as? String) ?? "com.localvault.app"
        let displayName = (root["exporterDisplayName"] as? String) ?? "LocalVault"
        let tsSec = (root["timestamp"] as? NSNumber)?.doubleValue ?? Date().timeIntervalSince1970
        let exportDate = Date(timeIntervalSince1970: tsSec)

        let rawAccounts = (root["accounts"] as? [[String: Any]]) ?? []
        let accounts: [ASImportableAccount] = try rawAccounts.map { acc in
            let accId = decodeBase64OrUrl((acc["id"] as? String) ?? UUID().uuidString)
            let userName = (acc["username"] as? String)
                ?? (acc["userName"] as? String)
                ?? "LocalVault"
            let email = (acc["email"] as? String) ?? ""
            let fullName = acc["fullName"] as? String

            let rawCollections = (acc["collections"] as? [[String: Any]]) ?? []
            let collections: [ASImportableCollection] = rawCollections.map { col in
                let colId = decodeBase64OrUrl((col["id"] as? String) ?? UUID().uuidString)
                let colTitle = (col["title"] as? String) ?? "Coffre"
                let linkedItems: [ASImportableLinkedItem] = ((col["items"] as? [[String: Any]]) ?? []).compactMap { ref in
                    guard let rawItemId = ref["item"] as? String, !rawItemId.isEmpty else { return nil }
                    return ASImportableLinkedItem(item: decodeBase64OrUrl(rawItemId))
                }
                return ASImportableCollection(
                    id: colId,
                    created: exportDate,
                    lastModified: exportDate,
                    title: colTitle,
                    subtitle: col["subtitle"] as? String,
                    items: linkedItems,
                    subcollections: []
                )
            }

            let rawItems = (acc["items"] as? [[String: Any]]) ?? []
            let items: [ASImportableItem] = try rawItems.map { item in
                let itemId = decodeBase64OrUrl((item["id"] as? String) ?? UUID().uuidString)
                let created = (item["creationAt"] as? NSNumber).map { Date(timeIntervalSince1970: $0.doubleValue) } ?? exportDate
                let modified = (item["modifiedAt"] as? NSNumber).map { Date(timeIntervalSince1970: $0.doubleValue) } ?? created
                let title = (item["title"] as? String) ?? "Sans titre"
                let subtitle = item["subtitle"] as? String
                let favorite = (item["favorite"] as? Bool) ?? false
                let tags = (item["tags"] as? [String]) ?? []

                var scope: ASImportableCredentialScope?
                if let scopeDict = item["scope"] as? [String: Any],
                   let rawUrls = scopeDict["urls"] as? [String] {
                    let parsedUrls = rawUrls.compactMap { raw -> URL? in
                        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                        if trimmed.isEmpty { return nil }
                        if let u = URL(string: trimmed), u.scheme != nil {
                            return u
                        }
                        return URL(string: "https://\(trimmed)")
                    }
                    if !parsedUrls.isEmpty {
                        scope = ASImportableCredentialScope(urls: parsedUrls)
                    }
                }

                let rawCreds = (item["credentials"] as? [[String: Any]]) ?? []
                let credentials: [ASImportableCredential] = try rawCreds.map { raw in
                    guard let credential = buildCredential(from: raw) else {
                        throw CocoaError(.coderInvalidValue)
                    }
                    return credential
                }

                return ASImportableItem(
                    id: itemId,
                    created: created,
                    lastModified: modified,
                    title: title,
                    subtitle: subtitle,
                    favorite: favorite,
                    scope: scope,
                    credentials: credentials,
                    tags: tags
                )
            }

            return ASImportableAccount(
                id: accId,
                userName: userName,
                email: email,
                fullName: fullName,
                collections: collections,
                items: items
            )
        }

        return ASExportedCredentialData(
            accounts: accounts,
            formatVersion: formatVersion,
            exporterRelyingPartyIdentifier: rpId,
            exporterDisplayName: displayName,
            timestamp: exportDate
        )
    }

    @available(iOS 26.0, *)
    private static func buildCredential(from dict: [String: Any]) -> ASImportableCredential? {
        guard let type = dict["type"] as? String else { return nil }
        switch type {
        case "basic-auth":
            let userVal = ((dict["username"] as? [String: Any])?["value"] as? String)
                ?? ((dict["userName"] as? [String: Any])?["value"] as? String)
            let passVal = (dict["password"] as? [String: Any])?["value"] as? String
            let userField = userVal.flatMap { v -> ASImportableEditableField? in
                v.isEmpty ? nil : ASImportableEditableField(id: nil, fieldType: .string, value: v, label: nil)
            }
            let passField = passVal.flatMap { v -> ASImportableEditableField? in
                v.isEmpty ? nil : ASImportableEditableField(id: nil, fieldType: .concealedString, value: v, label: nil)
            }
            if userField == nil && passField == nil { return nil }
            return .basicAuthentication(
                ASImportableCredential.BasicAuthentication(userName: userField, password: passField)
            )

        case "passkey":
            guard
                let credIdStr = dict["credentialId"] as? String,
                let rpId = dict["rpId"] as? String,
                let keyStr = dict["key"] as? String
            else { return nil }
            let credId = decodeBase64OrUrl(credIdStr)
            let keyData = decodeBase64OrUrl(keyStr)
            if credId.isEmpty || rpId.isEmpty || keyData.isEmpty { return nil }
            let userName = (dict["username"] as? String)
                ?? (dict["userName"] as? String)
                ?? ""
            let userDisplayName = (dict["userDisplayName"] as? String) ?? userName
            let userHandle = decodeBase64OrUrl((dict["userHandle"] as? String) ?? "")
            return .passkey(
                ASImportableCredential.Passkey(
                    credentialID: credId,
                    relyingPartyIdentifier: rpId,
                    userName: userName,
                    userDisplayName: userDisplayName,
                    userHandle: userHandle,
                    key: keyData
                )
            )

        case "totp":
            guard let secretStr = dict["secret"] as? String, !secretStr.isEmpty else { return nil }
            guard
                let period = UInt16(exactly: (dict["period"] as? NSNumber)?.uint64Value ?? 30),
                let digits = UInt16(exactly: (dict["digits"] as? NSNumber)?.uint64Value ?? 6),
                period > 0, digits > 0
            else { return nil }
            let algoStr = ((dict["algorithm"] as? String) ?? "sha1").lowercased()
            let algo: ASImportableCredential.TOTP.Algorithm
            switch algoStr {
            case "sha256": algo = .sha256
            case "sha512": algo = .sha512
            default: algo = .sha1
            }
            let issuer = dict["issuer"] as? String
            let userName = (dict["username"] as? String) ?? (dict["userName"] as? String)
            return .totp(
                ASImportableCredential.TOTP(
                    secret: Data(secretStr.utf8),
                    period: period,
                    digits: digits,
                    userName: userName,
                    algorithm: algo,
                    issuer: issuer
                )
            )

        case "note":
            guard let value = (dict["content"] as? [String: Any])?["value"] as? String, !value.isEmpty else {
                return nil
            }
            return .note(
                ASImportableCredential.Note(
                    content: ASImportableEditableField(id: nil, fieldType: .string, value: value, label: nil)
                )
            )

        case "custom-fields":
            let rawFields = (dict["fields"] as? [[String: Any]]) ?? []
            let fields: [ASImportableEditableField] = rawFields.compactMap { f in
                guard let value = f["value"] as? String else { return nil }
                let label = f["label"] as? String
                let rawType = (f["fieldType"] as? String) ?? "string"
                let fieldType: ASImportableEditableField.FieldType
                switch rawType {
                case "concealed-string", "concealedString":
                    fieldType = .concealedString
                case "year-month", "yearMonth":
                    fieldType = .yearMonth
                default:
                    fieldType = ASImportableEditableField.FieldType(rawValue: rawType) ?? .string
                }
                return ASImportableEditableField(id: nil, fieldType: fieldType, value: value, label: label)
            }
            if fields.isEmpty { return nil }
            return .customFields(
                ASImportableCredential.CustomFields(
                    id: nil,
                    label: dict["label"] as? String,
                    fields: fields
                )
            )

        default:
            return nil
        }
    }
}
