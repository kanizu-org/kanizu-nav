import SwiftUI

@main
struct StaNaviApp: App {
    @State private var store = StationStore()

    var body: some Scene {
        WindowGroup {
            StationScreen(store: store)
                .tint(SnColor.brand)
                .onOpenURL { url in
                    store.handleIncomingAnchorUrl(url.absoluteString)
                }
        }
    }
}
