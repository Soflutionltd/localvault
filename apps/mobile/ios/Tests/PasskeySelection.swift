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
        let login = AutofillEntry(id: "login", title: "Test", domain: "example.org",
            username: first.userName, password: UUID().uuidString)
        var alternate = login
        alternate.id = "other"
        let mixed = AutofillPickerSection.sections(suggestions: [login, login],
            entries: [alternate, login], passkeys: matches)
        precondition(mixed.map(\.count) == [1, 1, 1])
        guard case .entry(let selected, true) = mixed[0].row(at: 0),
              case .passkey(let key) = mixed[1].row(at: 0),
              case .entry(let remaining, false) = mixed[2].row(at: 0) else {
            preconditionFailure("Mixed picker must keep logins and passkeys separate")
        }
        precondition(selected.id == login.id && key.credentialId == second.credentialId && remaining.id == alternate.id)
        precondition(mixed[0].row(at: 1) == nil)
        let noKeys = AutofillPickerSection.sections(suggestions: [login], entries: [login], passkeys: [])
        precondition(noKeys.count == 1 && noKeys.first?.count == 1)
        let onlyKey = AutofillPickerSection.sections(suggestions: [], entries: [], passkeys: matches)
        precondition(onlyKey.count == 1 && onlyKey.first?.count == 1)
        precondition(AutofillPickerSection.sections(suggestions: [], entries: [], passkeys: []).isEmpty)
        let accounts = [login, alternate]
        precondition(AutofillEntry.resolve(accounts, record: login.id, user: login.username, host: "accounts.example.org")?.id == login.id)
        precondition(AutofillEntry.resolve(accounts, record: "removed", user: login.username, host: login.domain) == nil)
        precondition(AutofillEntry.resolve(accounts, record: nil, user: login.username, host: login.domain) == nil)
        precondition(AutofillEntry.resolve(accounts, record: login.id, user: login.username, host: "other.test") == nil)
        precondition(AutofillEntry.resolve(accounts, record: login.id, user: "changed", host: login.domain) == nil)
        precondition(AutofillEntry.resolve([login], record: nil, user: "", host: login.domain) == nil)
        precondition(AutofillTextField.username.value(in: login) == login.username)
        precondition(AutofillTextField.password.value(in: login) == login.password)
        precondition(AutofillTextField.code.value(in: login) == nil)
        alternate.totpSecret = String(repeating: "A", count: 16)
        precondition(AutofillTextField.username.value(in: alternate) == login.username)
        precondition(AutofillTextField.password.value(in: alternate) == login.password)
        precondition(AutofillTextField.code.value(in: alternate)?.count == 6)
        alternate.username = ""
        precondition(AutofillTextField.username.value(in: alternate) == nil)
        alternate.username = login.username
        alternate.password = ""
        precondition(!alternate.canFillPassword && login.canFillPassword)
        precondition(AutofillTextField.username.value(in: alternate) == login.username)
        precondition(AutofillTextField.password.value(in: alternate) == nil)

        let hash = Data(repeating: 3, count: 32)
        let assertion = PasskeyCrypto.signAssertion(passkey: matches[0], clientDataHash: hash)
        precondition(assertion?.credentialID == id && assertion?.userHandle == handle)
        precondition(PasskeyCrypto.signAssertion(passkey: second, clientDataHash: Data()) == nil)
        print("Passkey selection and assertion OK")
    }
}
