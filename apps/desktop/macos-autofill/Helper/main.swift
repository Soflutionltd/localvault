import AuthenticationServices
import Foundation

struct SyncPayload: Codable {
    var entries: [MacAutofillEntry]
    var passkeys: [MacAutofillPasskey]
}

let args = CommandLine.arguments
let command = args.count > 1 ? args[1] : ""

switch command {
case "sync":
    let input = FileHandle.standardInput.readDataToEndOfFile()
    guard let payload = try? JSONDecoder().decode(SyncPayload.self, from: input) else {
        fputs("invalid json payload\n", stderr)
        exit(1)
    }
    let sem = DispatchSemaphore(value: 0)
    MacAutofillStore.saveAll(entries: payload.entries, passkeys: payload.passkeys) {
        sem.signal()
    }
    _ = sem.wait(timeout: .now() + 8)
    exit(0)

case "peek-pending":
    if let json = MacAutofillStore.peekPendingPasskeysCxfJson() {
        FileHandle.standardOutput.write(Data(json.utf8))
    }
    exit(0)

case "clear-pending":
    MacAutofillStore.clearPendingPasskeys()
    exit(0)

case "clear":
    let sem = DispatchSemaphore(value: 0)
    MacAutofillStore.clear {
        sem.signal()
    }
    _ = sem.wait(timeout: .now() + 5)
    exit(0)

case "open-settings":
    if #available(macOS 14.0, *) {
        let sem = DispatchSemaphore(value: 0)
        ASSettingsHelper.openCredentialProviderAppSettings { _ in
            sem.signal()
        }
        _ = sem.wait(timeout: .now() + 5)
    }
    exit(0)

default:
    fputs("usage: localvault-autofill-sync <sync|peek-pending|clear-pending|clear|open-settings>\n", stderr)
    exit(2)
}
