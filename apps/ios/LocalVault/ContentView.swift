import CoreImage.CIFilterBuiltins
import SwiftUI

struct ContentView: View {
    @Bindable var store: VaultStore
    @State private var password = ""
    @State private var remember = false
    @State private var title = ""
    @State private var username = ""
    @State private var secret = ""
    @State private var url = ""
    @State private var vaultName = ""

    var body: some View {
        NavigationStack {
            if store.unlocked {
                unlocked
            } else {
                gate
            }
        }
    }

    private var gate: some View {
        Form {
            Text("LocalVault").font(.largeTitle)
            SecureField("Mot de passe maître", text: $password)
            Toggle("Face ID ensuite", isOn: $remember)
            Button("Déverrouiller") {
                store.unlock(password: password, rememberFaceID: remember)
                password = ""
            }
            Button("Face ID") { store.unlockWithFaceID() }
            Text(store.status).foregroundStyle(.secondary)
        }
    }

    private var unlocked: some View {
        List {
            Section("Coffres") {
                ForEach(store.vaults, id: \.id) { vault in
                    Button(vault.name) { store.selectedVault = vault.id; store.refresh() }
                }
                TextField("Nouveau coffre partagé", text: $vaultName)
                Button("Créer") { store.createSharedVault(name: vaultName); vaultName = "" }
            }
            Section("Entrées") {
                ForEach(store.items, id: \.id) { item in
                    VStack(alignment: .leading) {
                        Text(item.title)
                        Text(item.username).font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
            Section("Ajouter") {
                TextField("Titre", text: $title)
                TextField("Identifiant", text: $username)
                SecureField("Mot de passe", text: $secret)
                TextField("Adresse", text: $url)
                Button("Enregistrer") {
                    store.save(title: title, username: username, password: secret, url: url)
                    secret = ""
                }
            }
            Section("Partage") {
                Button("Ma carte") { store.showIdentityCard() }
                Text("La carte ne contient aucun secret. L'invitation se copie, puis s'envoie avec votre propre email.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                if !store.identityCard.isEmpty {
                    Text(store.identityCard).font(.caption2).lineLimit(3)
                    Button("Copier ma carte") { UIPasteboard.general.string = store.identityCard }
                }
                TextField("Carte reçue", text: $store.incomingCard, axis: .vertical)
                TextField("Email", text: $store.shareEmail)
                    .textInputAutocapitalization(.never)
                    .keyboardType(.emailAddress)
                Picker("Rôle", selection: $store.shareRole) {
                    Text("Lecture seule").tag("readonly")
                    Text("Édition").tag("editor")
                }
                Button("Préparer l'invitation") { store.prepareInvite() }
                if !store.invite.isEmpty {
                    Text(store.invite).font(.caption2).lineLimit(3)
                    Button("Copier l'invitation") { UIPasteboard.general.string = store.invite }
                }
                TextField("Invitation reçue", text: $store.receivedInvite, axis: .vertical)
                Button("Accepter l'invitation") { store.acceptInvite() }
                ForEach(store.members.filter { !$0.removed }, id: \.ed25519) { member in
                    HStack {
                        Text(member.label.isEmpty ? "sans email" : member.label)
                        Spacer()
                        Text(member.role == "admin" || member.role == "owner" ? "propriétaire" : member.role == "manager" ? "administrateur" : member.role == "editor" ? "édition" : member.role == "autofill" ? "remplissage seul" : "lecture seule")
                            .foregroundStyle(.secondary)
                        if member.role != "owner" && member.role != "admin" && member.role != "manager" {
                            Button("Retirer") { store.revoke(member: member) }
                        }
                    }
                }
            }
            Section("Wi-Fi") {
                Button("Afficher le QR") { store.makePairing() }
                if let image = qr(store.qrText) { image.interpolation(.none).resizable().frame(width: 180, height: 180) }
                TextField("Coller un appairage", text: $store.pairing)
                Button("Appairer") { store.acceptPairing() }
            }
            Text(store.status).foregroundStyle(.secondary)
        }
        .refreshable { store.syncIfUnlocked() }
        .navigationTitle("LocalVault")
        .toolbar { Button("Verrouiller") { store.lock() } }
    }

    private func qr(_ text: String) -> Image? {
        guard !text.isEmpty else { return nil }
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        guard let output = filter.outputImage else { return nil }
        let scaled = output.transformed(by: CGAffineTransform(scaleX: 8, y: 8))
        return Image(uiImage: UIImage(ciImage: scaled))
    }
}
