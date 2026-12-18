import AuthenticationServices
import Foundation

// C entry points for the Rust side. They run inside the LocalVault process, which carries the
// provisioning profile and entitlements (keychain group, app group) that macOS requires.

private struct SyncPayload: Codable {
    var entries: [MacAutofillEntry]
    var passkeys: [MacAutofillPasskey]
}

/// Returns 0 on success, 1 for an invalid payload, 2 when macOS did not answer in time.
@_cdecl("lv_autofill_sync")
public func lvAutofillSync(_ json: UnsafePointer<CChar>) -> Int32 {
    guard let payload = try? JSONDecoder().decode(SyncPayload.self, from: Data(String(cString: json).utf8)) else {
        return 1
    }
    let done = DispatchSemaphore(value: 0)
    MacAutofillStore.saveAll(entries: payload.entries, passkeys: payload.passkeys) {
        done.signal()
    }
    return done.wait(timeout: .now() + 8) == .success ? 0 : 2
}

/// Pending passkeys as CXF JSON, or NULL. Free the result with lv_autofill_free.
@_cdecl("lv_autofill_peek_pending")
public func lvAutofillPeekPending() -> UnsafeMutablePointer<CChar>? {
    guard let json = MacAutofillStore.peekPendingPasskeysCxfJson() else { return nil }
    return strdup(json)
}

@_cdecl("lv_autofill_free")
public func lvAutofillFree(_ pointer: UnsafeMutablePointer<CChar>?) {
    free(pointer)
}

@_cdecl("lv_autofill_acknowledge_pending")
public func lvAutofillAcknowledgePending(_ json: UnsafePointer<CChar>) {
    guard let stored = try? JSONDecoder().decode([[String]].self, from: Data(String(cString: json).utf8)) else { return }
    MacAutofillStore.acknowledgePendingPasskeys(Set(stored))
}

/// Opens System Settings at the AutoFill providers. Returns 0, or 1 before macOS 14.
@_cdecl("lv_autofill_open_settings")
public func lvAutofillOpenSettings() -> Int32 {
    guard #available(macOS 14.0, *) else { return 1 }
    ASSettingsHelper.openCredentialProviderAppSettings { _ in }
    return 0
}

/// Whether LocalVault is turned on as an AutoFill provider: 1 on, 0 off, -1 when macOS did not
/// answer in time.
@_cdecl("lv_autofill_is_enabled")
public func lvAutofillIsEnabled() -> Int32 {
    let done = DispatchSemaphore(value: 0)
    var enabled = false
    ASCredentialIdentityStore.shared.getState { state in
        enabled = state.isEnabled
        done.signal()
    }
    guard done.wait(timeout: .now() + 4) == .success else { return -1 }
    return enabled ? 1 : 0
}

/// Asks macOS to show its own prompt to turn LocalVault on as an AutoFill provider (macOS 15+).
/// Returns 1 when it is on, 0 when the person declined, 2 before macOS 15, -1 without an answer.
@_cdecl("lv_autofill_request_enable")
public func lvAutofillRequestEnable() -> Int32 {
    guard #available(macOS 15.0, *) else { return 2 }
    let done = DispatchSemaphore(value: 0)
    var enabled = false
    ASSettingsHelper.requestToTurnOnCredentialProviderExtension { isOn in
        enabled = isOn
        done.signal()
    }
    guard done.wait(timeout: .now() + 120) == .success else { return -1 }
    return enabled ? 1 : 0
}
