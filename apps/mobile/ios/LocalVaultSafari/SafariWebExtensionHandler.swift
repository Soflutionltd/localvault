import Foundation
import LocalAuthentication
import SafariServices

final class SafariWebExtensionHandler: NSObject, NSExtensionRequestHandling {
    func beginRequest(with context: NSExtensionContext) {
        guard
            let item = context.inputItems.first as? NSExtensionItem,
            let message = item.userInfo?[SFExtensionMessageKey] as? [String: Any],
            let cmd = message["cmd"] as? String
        else {
            finish(context, payload: ["ok": false, "error": "Requête invalide."])
            return
        }

        switch cmd {
        case "status":
            let entries = AutofillSharedStore.load()
            let profiles = AutofillSharedStore.loadProfiles()
            let unlocked = !entries.isEmpty || !profiles.isEmpty
            finish(context, payload: ["ok": true, "unlocked": unlocked])

        case "matches":
            let rawUrl = (message["url"] as? String) ?? ""
            let entries = AutofillSharedStore.load()
            let host = normalizeUrlHost(rawUrl)
            let matched = entries.filter { domainMatches(host: host, target: $0.domain) }
            let list: [[String: Any]] = matched.map { entry in
                [
                    "id": entry.id,
                    "kind": "login",
                    "title": entry.title,
                    "username": entry.username,
                    "has_totp": entry.totpSecret != nil,
                ]
            }
            finish(context, payload: ["ok": true, "matches": list])

        case "autofill_profiles":
            let profiles = AutofillSharedStore.loadProfiles()
            let identities: [[String: Any]] = profiles.filter { $0.kind == "identity" }.map { p in
                [
                    "id": p.id,
                    "kind": "identity",
                    "title": p.title,
                    "subtitle": p.subtitle,
                ]
            }
            let cards: [[String: Any]] = profiles.filter { $0.kind == "card" }.map { p in
                [
                    "id": p.id,
                    "kind": "card",
                    "title": p.title,
                    "brand": p.brand,
                    "last4": p.last4,
                    "subtitle": p.subtitle,
                ]
            }
            finish(context, payload: ["ok": true, "identities": identities, "cards": cards])

        case "list_items", "search":
            let query = ((message["query"] as? String) ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let entries = AutofillSharedStore.load()
            let profiles = AutofillSharedStore.loadProfiles()
            var items: [[String: Any]] = []
            for entry in entries {
                if !query.isEmpty
                    && !entry.title.lowercased().contains(query)
                    && !entry.username.lowercased().contains(query)
                    && !entry.domain.lowercased().contains(query)
                {
                    continue
                }
                items.append([
                    "id": entry.id,
                    "kind": "login",
                    "title": entry.title,
                    "username": entry.username,
                    "has_totp": entry.totpSecret != nil,
                ])
            }
            for profile in profiles {
                if !query.isEmpty
                    && !profile.title.lowercased().contains(query)
                    && !profile.subtitle.lowercased().contains(query)
                {
                    continue
                }
                items.append([
                    "id": profile.id,
                    "kind": profile.kind,
                    "title": profile.title,
                    "username": profile.subtitle,
                    "has_totp": false,
                ])
            }
            finish(context, payload: ["ok": true, "items": items])

        case "reveal", "totp":
            let itemId = (message["item_id"] as? String) ?? ""
            let requestUrl = (message["url"] as? String) ?? ""
            authenticateOwner(reason: "Déverrouillez LocalVault pour remplir dans Safari") { [weak self] authorized in
                guard let self else { return }
                guard authorized else {
                    self.finish(context, payload: ["ok": false, "error": "Authentification biométrique annulée."])
                    return
                }
                if let entry = AutofillSharedStore.load().first(where: { $0.id == itemId }) {
                    if !requestUrl.isEmpty && !entry.domain.isEmpty {
                        let reqHost = self.normalizeUrlHost(requestUrl)
                        if !self.domainMatches(host: reqHost, target: entry.domain) {
                            self.finish(context, payload: ["ok": false, "error": "Domaine non correspondant."])
                            return
                        }
                    }
                    let totp = entry.totpSecret.flatMap { TotpCode.current(uri: $0) }
                    let remaining = 30 - (Int(Date().timeIntervalSince1970) % 30)
                    if cmd == "totp" {
                        if let totp {
                            self.finish(context, payload: ["ok": true, "code": totp, "seconds_remaining": remaining])
                        } else {
                            self.finish(context, payload: ["ok": false, "error": "Aucun code 2FA."])
                        }
                        return
                    }
                    var body: [String: Any] = [
                        "ok": true,
                        "id": entry.id,
                        "kind": "login",
                        "title": entry.title,
                        "username": entry.username,
                        "password": entry.password,
                        "urls": entry.domain.isEmpty ? [] : ["https://\(entry.domain)"],
                    ]
                    if let totp {
                        body["totp"] = totp
                        body["totp_seconds"] = remaining
                    }
                    self.finish(context, payload: body)
                    return
                }
                if let profile = AutofillSharedStore.loadProfiles().first(where: { $0.id == itemId }) {
                    let fields: [[String: Any]] = profile.customFields.map { f in
                        [
                            "name": f.name,
                            "value": f.value,
                            "kind": f.kind,
                            "section": f.section,
                        ]
                    }
                    self.finish(context, payload: [
                        "ok": true,
                        "id": profile.id,
                        "kind": profile.kind,
                        "title": profile.title,
                        "custom_fields": fields,
                    ])
                    return
                }
                self.finish(context, payload: ["ok": false, "error": "Élément introuvable."])
            }

        default:
            finish(context, payload: ["ok": false, "error": "Commande non prise en charge dans Safari."])
        }
    }

    private func authenticateOwner(reason: String, completion: @escaping (Bool) -> Void) {
        let context = LAContext()
        var error: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) else {
            completion(false)
            return
        }
        context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { success, _ in
            DispatchQueue.main.async {
                completion(success)
            }
        }
    }

    private func normalizeUrlHost(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let host = URL(string: trimmed)?.host ?? trimmed
        var lower = host.lowercased()
        if lower.hasPrefix("www.") {
            lower = String(lower.dropFirst(4))
        }
        return lower
    }

    private func domainMatches(host: String, target: String) -> Bool {
        let h = host.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let d = target.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !h.isEmpty, !d.isEmpty, d.contains("."), h.contains(".") else { return false }
        let dParts = d.split(separator: ".")
        guard dParts.count >= 2 else { return false }
        return h == d || h.hasSuffix("." + d)
    }

    private func finish(_ context: NSExtensionContext, payload: [String: Any]) {
        let response = NSExtensionItem()
        response.userInfo = [SFExtensionMessageKey: payload]
        context.completeRequest(returningItems: [response], completionHandler: nil)
    }
}
