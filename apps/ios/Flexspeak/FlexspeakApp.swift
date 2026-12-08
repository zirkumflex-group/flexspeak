import SwiftUI

@main
struct FlexspeakApp: App {
    @State private var voice = Voice.launched()

    var body: some Scene {
        WindowGroup {
            Root().environment(voice)
        }
    }
}

/// Connect, or the server once connected, in the chosen theme and appearance.
private struct Root: View {
    @Environment(Voice.self) private var voice

    var body: some View {
        Group {
            if voice.phase == .connected {
                ServerView()
            } else {
                ConnectView()
            }
        }
        .preferredColorScheme(Look.shared.appearance.scheme)
        .tint(Palette.accent)
    }
}
