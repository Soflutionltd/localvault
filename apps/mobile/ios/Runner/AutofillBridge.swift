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
