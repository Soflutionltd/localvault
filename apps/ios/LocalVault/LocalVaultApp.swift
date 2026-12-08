import SwiftUI

@main
struct LocalVaultApp: App {
    @State private var store = VaultStore()
    @Environment(\.scenePhase) private var scenePhase

    var body: some Scene {
        WindowGroup {
            ContentView(store: store)
                .onChange(of: scenePhase) { _, phase in
                    if phase == .active {
                        store.syncIfUnlocked()
                    }
                }
        }
    }
}
