import SwiftUI

@main
struct FlexspeakApp: App {
    @State private var voice: Voice
    @State private var monster: Monster

    init() {
        let voice = Voice.launched()
        let monster = Monster()
        _voice = State(initialValue: voice)
        _monster = State(initialValue: monster)
        // Before launch finishes: the system hands over a tapped notification only then.
        Notifier.shared.start(for: voice)
        Notifier.shared.monster = monster
    }

    var body: some Scene {
        WindowGroup {
            Root()
                .environment(voice)
                .environment(monster)
                .task {
                    ChannelActivity.shared.clearLeftovers()
                    CaffeineActivity.shared.clearLeftovers()
                    ChannelActivity.shared.sync(with: voice)
                    monster.start(server: Voice.testBackend, voice: voice)
                    if voice.openingSheet == "monster" {
                        voice.openingSheet = nil
                        monster.open()
                    }
                }
        }
    }
}

/// Connect, or the server once connected, in the chosen theme and appearance.
private struct Root: View {
    @Environment(Voice.self) private var voice
    @Environment(Monster.self) private var monster
    @Environment(\.scenePhase) private var scenePhase

    var body: some View {
        @Bindable var monster = monster
        Group {
            if voice.phase == .connected {
                ServerView()
            } else {
                ConnectView()
            }
        }
        .sheet(isPresented: $monster.showing) { MonsterView() }
        // The caffeine beside names is asked for the people the tree shows.
        .onChange(of: voice.channels) { _, channels in monster.see(channels) }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { voice.cameForward() }
        }
        .preferredColorScheme(Look.shared.appearance.scheme)
        .tint(Palette.accent)
    }
}
