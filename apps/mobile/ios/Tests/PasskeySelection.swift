import Foundation

// Run on a Mac with Shared/AutofillSharedStore.swift. In-memory fixtures only.
@main
struct PasskeySelectionTest {
    static func main() {
        let handle = Data([1, 2, 3])
        func make(_ site: String) -> AutofillPasskey {
            PasskeyCrypto.createPasskey(rpId: site, rpName: site, userName: "alex@example.org",
                userDisplayName: "Alex", userHandle: handle)!.passkey
        }
        let first = make("example.org")
        let second = make("example.org")
        let other = make("other.test")
        let keys = [first, second, other]
        let outstanding = AutofillSharedStore.unconfirmed([first, second], saved: [first])
        precondition(outstanding.map(\.credentialId) == [second.credentialId])
        precondition(AutofillSharedStore.unconfirmed(keys, saved: keys).isEmpty)
        var conflict = first
        conflict.privateKeyPkcs8B64 = second.privateKeyPkcs8B64
        precondition(AutofillSharedStore.unconfirmed([first], saved: [conflict]).count == 1)
        conflict = first
        conflict.rpId = other.rpId
        precondition(AutofillSharedStore.unconfirmed([first], saved: [conflict]).count == 1)
        let id = PasskeyCrypto.decodeBase64Flexible(second.credentialId)!
        let matches = PasskeyCrypto.matching(keys, rp: "EXAMPLE.org", allowed: [id])
        precondition(matches.map(\.credentialId) == [second.credentialId])
        precondition(PasskeyCrypto.matching(keys, rp: "example.org", allowed: []).count == 2)
        precondition(PasskeyCrypto.matching(keys, rp: "other.test", allowed: [id]).isEmpty)
        precondition(PasskeyCrypto.matching(keys, rp: "example.org", allowed: [Data([0])]).isEmpty)
        let hash = Data(repeating: 3, count: 32)
        let assertion = PasskeyCrypto.signAssertion(passkey: matches[0], clientDataHash: hash)
        precondition(assertion?.credentialID == id && assertion?.userHandle == handle)
        precondition(PasskeyCrypto.signAssertion(passkey: second, clientDataHash: Data()) == nil)
        print("Passkey selection and assertion OK")
    }
}
