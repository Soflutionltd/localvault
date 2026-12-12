import AppKit
import Foundation
import IOKit.pwr_mgt
import ServiceManagement

// System services through Apple's own APIs instead of command-line tools, so they also work
// inside the App Sandbox (Mac App Store edition).

@_cdecl("lv_open_url")
public func lvOpenUrl(_ raw: UnsafePointer<CChar>) -> Int32 {
    guard let url = URL(string: String(cString: raw)) else { return 1 }
    return NSWorkspace.shared.open(url) ? 0 : 2
}

@_cdecl("lv_open_path")
public func lvOpenPath(_ raw: UnsafePointer<CChar>, _ reveal: Int32) -> Int32 {
    let url = URL(fileURLWithPath: String(cString: raw))
    if reveal != 0 {
        NSWorkspace.shared.activateFileViewerSelecting([url])
        return 0
    }
    return NSWorkspace.shared.open(url) ? 0 : 2
}

/// 0 = done, 1 = needs macOS 13, 2 = macOS refused (the message is logged by the caller).
@_cdecl("lv_login_item_set")
public func lvLoginItemSet(_ enabled: Int32) -> Int32 {
    guard #available(macOS 13.0, *) else { return 1 }
    do {
        if enabled != 0 {
            if SMAppService.mainApp.status != .enabled {
                try SMAppService.mainApp.register()
            }
        } else if SMAppService.mainApp.status == .enabled {
            try SMAppService.mainApp.unregister()
        }
        return 0
    } catch {
        return 2
    }
}

/// 1 = registered and allowed, 0 = not registered, -1 = needs approval in System Settings.
@_cdecl("lv_login_item_status")
public func lvLoginItemStatus() -> Int32 {
    guard #available(macOS 13.0, *) else { return 0 }
    switch SMAppService.mainApp.status {
    case .enabled: return 1
    case .requiresApproval: return -1
    default: return 0
    }
}

/// Keeps the display awake while a large-type window is shown. Returns 0 on failure.
@_cdecl("lv_keep_awake_begin")
public func lvKeepAwakeBegin() -> UInt32 {
    var assertion = IOPMAssertionID(0)
    let status = IOPMAssertionCreateWithName(
        kIOPMAssertionTypePreventUserIdleDisplaySleep as CFString,
        IOPMAssertionLevel(kIOPMAssertionLevelOn),
        "LocalVault affiche un mot de passe en grands caractères" as CFString,
        &assertion
    )
    return status == kIOReturnSuccess ? assertion : 0
}

@_cdecl("lv_keep_awake_end")
public func lvKeepAwakeEnd(_ assertion: UInt32) {
    if assertion != 0 {
        IOPMAssertionRelease(assertion)
    }
}

// Folders picked by the person stay reachable across launches only through security-scoped
// bookmarks. They are kept in the app's own preferences, keyed by path.
private let bookmarksKey = "LocalVaultFolderBookmarks"

/// Call right after the person picked `raw` in an open panel. 0 = saved.
@_cdecl("lv_folder_access_remember")
public func lvFolderAccessRemember(_ raw: UnsafePointer<CChar>) -> Int32 {
    let path = String(cString: raw)
    let url = URL(fileURLWithPath: path, isDirectory: true)
    do {
        let data = try url.bookmarkData(
            options: [.withSecurityScope],
            includingResourceValuesForKeys: nil,
            relativeTo: nil
        )
        var stored = UserDefaults.standard.dictionary(forKey: bookmarksKey) as? [String: Data] ?? [:]
        stored[path] = data
        UserDefaults.standard.set(stored, forKey: bookmarksKey)
        _ = url.startAccessingSecurityScopedResource()
        return 0
    } catch {
        return 1
    }
}

/// At launch: reopens every remembered folder. Returns how many could not be reopened.
@_cdecl("lv_folder_access_restore_all")
public func lvFolderAccessRestoreAll() -> Int32 {
    guard var stored = UserDefaults.standard.dictionary(forKey: bookmarksKey) as? [String: Data] else {
        return 0
    }
    var failed: Int32 = 0
    for (path, data) in stored {
        var stale = false
        guard let url = try? URL(
            resolvingBookmarkData: data,
            options: [.withSecurityScope],
            relativeTo: nil,
            bookmarkDataIsStale: &stale
        ), url.startAccessingSecurityScopedResource() else {
            failed += 1
            continue
        }
        if stale, let fresh = try? url.bookmarkData(
            options: [.withSecurityScope],
            includingResourceValuesForKeys: nil,
            relativeTo: nil
        ) {
            stored[path] = fresh
        }
    }
    UserDefaults.standard.set(stored, forKey: bookmarksKey)
    return failed
}
