import SwiftUI

@main
struct FlexspeakApp: App {
    @State private var voice: Voice

    init() {
        let voice = Voice.launched()
        _voice = State(initialValue: voice)
        // Before launch finishes: the system hands over a tapped notification only then.
        Notifier.shared.start(for: voice)
    }

    var body: some Scene {
        WindowGroup {
            Root()
                .environment(voice)
                .task {
                    ChannelActivity.shared.clearLeftovers()
                    ChannelActivity.shared.sync(with: voice)
                }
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
