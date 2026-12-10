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
                        totpSecret: dict["totp_secret"] as? String
                    )
                }
                DispatchQueue.global(qos: .userInitiated).async {
                    AutofillSharedStore.save(entries)
                    DispatchQueue.main.async {
                        result(entries.count)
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
            case "openSettings":
                DispatchQueue.main.async {
                    if let url = URL(string: UIApplication.openSettingsURLString) {
                        UIApplication.shared.open(url, options: [:], completionHandler: nil)
                    }
                    result(nil)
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
                    let docs = root.appendingPathComponent("Documents", isDirectory: true)
                    do {
                        try fm.createDirectory(at: docs, withIntermediateDirectories: true)
                        DispatchQueue.main.async { result(docs.path) }
                    } catch {
                        DispatchQueue.main.async { result(nil) }
                    }
                }
            default:
                result(FlutterMethodNotImplemented)
            }
        }
    }
}
