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
