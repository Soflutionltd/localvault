import AppKit
import AuthenticationServices

// Build alongside the two extension sources. No signing, store or authentication needed.
@main
struct PasskeyRegistrationTest {
    @MainActor static func main() throws {
        _ = NSApplication.shared
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let source = dir.appendingPathComponent(MacAutofillStore.pendingPasskeysFileName)
        let batch = dir.appendingPathComponent("importing_passkeys.idx")
        try Data([1]).write(to: source)
        precondition(MacAutofillStore.takeImportBatch(in: dir))
        try Data([2]).write(to: source)
        precondition(MacAutofillStore.takeImportBatch(in: dir))
        let first = try Data(contentsOf: batch)
        precondition(first == Data([1]))
        func key(_ id: String, _ domain: String) -> MacAutofillPasskey {
            MacAutofillPasskey(itemId: "", title: "", credentialId: id, rpId: domain, rpName: "",
                userName: "", userDisplayName: "", userHandleB64: "", privateKeyPkcs8B64: "", signCount: 0)
        }
        let mixed = [key("saved", "one.example"), key("saved", "other.example"), key("later", "one.example")]
        let kept = MacAutofillStore.unacknowledged(mixed, stored: [["one.example", "saved"]])
        precondition(kept.count == 2 && kept[0].rpId == "other.example" && kept[1].credentialId == "later")
        try FileManager.default.removeItem(at: batch)
        precondition(MacAutofillStore.takeImportBatch(in: dir))
        let second = try Data(contentsOf: batch)
        precondition(second == Data([2]))
        precondition(MacPasskeyCrypto.registrationFlags(userVerified: false) == 0x59)
        precondition(MacPasskeyCrypto.registrationFlags(userVerified: true) == 0x5D)
        for verify in [false, true] {
            let controller = CredentialProviderViewController()
            controller.showRegistration(site: "example.org", user: "demo@example.org", verify: verify)
            let view = controller.view
            view.setFrameSize(controller.preferredContentSize)
            let window = NSWindow(contentRect: view.bounds, styleMask: [.borderless], backing: .buffered, defer: false)
            view.wantsLayer = true
            view.layer?.backgroundColor = NSColor.windowBackgroundColor.cgColor
            window.contentView = view
            window.display()
            view.layoutSubtreeIfNeeded()
            precondition(!view.subviews.contains { $0 is NSSearchField && !$0.isHidden })
            let panel = view.subviews.compactMap { $0 as? NSStackView }.first!
            let text = panel.arrangedSubviews.compactMap { ($0 as? NSTextField)?.stringValue }
            precondition(text.contains("example.org") && text.contains("demo@example.org"))
            precondition(text.joined().contains("Touch ID") == verify)
            precondition(view.bounds.contains(panel.frame))
            let button = panel.arrangedSubviews.last as! NSButton
            precondition(button.isEnabled && !button.title.isEmpty && !button.isHidden)
            if verify, CommandLine.arguments.count > 1 {
                let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds)!
                view.cacheDisplay(in: view.bounds, to: bitmap)
                try bitmap.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
            }
        }
        print("Passkey registration UI and verification flags OK")
    }
}
