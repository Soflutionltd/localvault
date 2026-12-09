import Foundation
import LocalAuthentication
import Observation
import UIKit

@Observable
final class VaultStore {
    var unlocked = false
    var status = "Le coffre reste sur cet iPhone."
    var vaults: [VaultSummary] = []
    var items: [ItemSummary] = []
    var selectedVault = ""
    var pairing = ""
    var qrText = ""
    var identityCard = ""
    var incomingCard = ""
    var invite = ""
    var receivedInvite = ""
    var shareEmail = ""
    var shareRole = "readonly"
    var members: [MemberSummary] = []
    private var session: VaultSession?
    private let path: String

    init() {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory())
        path = base.appendingPathComponent("vault.db").path
    }

    func unlock(password: String, rememberFaceID: Bool) {
        do {
            let session = try VaultSession(path: path, password: password, deviceName: deviceName())
            self.session = session
            unlocked = true
            status = "Coffre ouvert."
            if rememberFaceID { storeMasterPassword(password) }
            refresh()
            publishIndex()
        } catch {
            status = error.localizedDescription
        }
    }

    func unlockWithFaceID() {
        let context = LAContext()
        var error: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error) else {
            status = "Face ID indisponible."
            return
        }
        context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: "Ouvrir LocalVault") { ok, _ in
            guard ok, let password = self.readMasterPassword() else { return }
            DispatchQueue.main.async { self.unlock(password: password, rememberFaceID: false) }
        }
    }

    func lock() {
        session = nil
        unlocked = false
        items = []
        vaults = []
        status = "Coffre verrouillé."
    }

    func refresh() {
        guard let session else { return }
        do {
            vaults = try session.listVaults()
            if selectedVault.isEmpty { selectedVault = vaults.first?.id ?? "" }
            if !selectedVault.isEmpty {
                items = try session.listItems(vaultId: selectedVault)
                members = try session.listMembers(vaultId: selectedVault)
            } else {
                members = []
            }
        } catch {
            status = error.localizedDescription
        }
    }

    func createSharedVault(name: String) {
        guard let session, !name.isEmpty else { return }
        do {
            selectedVault = try session.createVault(name: name, kind: "shared")
            refresh()
        } catch {
            status = error.localizedDescription
        }
    }

    func save(title: String, username: String, password: String, url: String) {
        guard let session, !selectedVault.isEmpty else { return }
        do {
            _ = try session.saveLogin(vaultId: selectedVault, title: title, username: username, password: password, url: url, totpUri: nil)
            refresh()
            publishIndex()
        } catch {
            status = error.localizedDescription
        }
    }

    func syncIfUnlocked() {
        guard let session else { return }
        do {
            let peers = try session.syncNow()
            status = "\(peers) pair(s) synchronisé(s)."
            refresh()
            publishIndex()
        } catch {
            status = error.localizedDescription
        }
    }

    func makePairing() {
        guard let session else { return }
        do {
            pairing = try session.pairingPayload()
            qrText = pairing
        } catch {
            status = error.localizedDescription
        }
    }

    func showIdentityCard() {
        guard let session else { return }
        do {
            identityCard = try session.identityCard()
            qrText = identityCard
            status = "Carte prête. Elle ne contient aucun secret."
        } catch {
            status = error.localizedDescription
        }
    }

    func prepareInvite() {
        guard let session, !selectedVault.isEmpty else { return }
        do {
            invite = try session.shareInvite(vaultId: selectedVault, card: incomingCard, label: shareEmail, role: shareRole)
            UIPasteboard.general.string = invite
            status = "Invitation copiée. Envoyez-la vous-même, LocalVault n'envoie pas l'email."
            refresh()
        } catch {
            status = error.localizedDescription
        }
    }

    func acceptInvite() {
        guard let session else { return }
        do {
            try session.acceptShare(payload: receivedInvite)
            receivedInvite = ""
            status = "Invitation acceptée. Les entrées arrivent au prochain contact Wi-Fi."
            refresh()
            publishIndex()
        } catch {
            status = error.localizedDescription
        }
    }

    func revoke(member: MemberSummary) {
        guard let session, !selectedVault.isEmpty else { return }
        do {
            try session.revokeMember(vaultId: selectedVault, ed25519: member.ed25519)
            status = "Accès retiré. Le coffre disparaît chez cette personne au prochain contact."
            refresh()
        } catch {
            status = error.localizedDescription
        }
    }

    func acceptPairing() {
        guard let session else { return }
        do {
            try session.acceptPairing(payload: pairing)
            status = "Appareil appairé."
            pairing = ""
        } catch {
            status = error.localizedDescription
        }
    }

    private func publishIndex() {
        guard let session, let directory = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: AutofillIndex.group) else { return }
        let key = KeychainStore.read(account: "autofill-index", group: AutofillIndex.group) ?? randomKey()
        KeychainStore.save(key, account: "autofill-index", group: AutofillIndex.group)
        do {
            try session.writeAutofillIndex(directory: directory.path, key: key)
            AutofillIndex.register(AutofillIndex.load())
        } catch {
            status = error.localizedDescription
        }
    }

    private func randomKey() -> Data {
        var bytes = [UInt8](repeating: 0, count: 32)
        _ = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        return Data(bytes)
    }

    private func deviceName() -> String {
        UIDevice.current.name
    }

    private func storeMasterPassword(_ password: String) {
        guard let data = password.data(using: .utf8),
              let access = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, .biometryCurrentSet, nil)
        else { return }
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "com.localvault",
            kSecAttrAccount as String: "master-password",
        ]
        SecItemDelete(query as CFDictionary)
        var insert = query
        insert[kSecValueData as String] = data
        insert[kSecAttrAccessControl as String] = access
        SecItemAdd(insert as CFDictionary, nil)
    }

    private func readMasterPassword() -> String? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "com.localvault",
            kSecAttrAccount as String: "master-password",
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var item: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess, let data = item as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }
}
