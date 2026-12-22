import AppIntents
import SwiftUI

/// What a saved channel is good for, shown once it is saved: it is in Shortcuts by itself, and
/// from there on the Home Screen in two taps. iOS lets no app put an icon there on its own.
struct ShortcutView: View {
    @Environment(\.dismiss) private var dismiss
    let place: Place

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    HStack(spacing: 12) {
                        ServerTile(name: place.server, size: 44)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(place.channelName).font(.headline).foregroundStyle(Palette.text)
                            Text("\(place.server) as \(place.nickname)")
                                .font(.footnote)
                                .foregroundStyle(Palette.muted)
                        }
                        Spacer(minLength: 0)
                    }
                    .card(padding: 14)

                    Text("For an icon on the Home Screen that connects you to this channel:")
                        .font(.callout)
                        .foregroundStyle(Palette.text)
                    VStack(alignment: .leading, spacing: 12) {
                        step(1, "Open Flexspeak's page in Shortcuts, below.")
                        step(2, "Hold \(place.channelName) and choose Add to Home Screen.")
                    }
                    // Apple's own button: opens Shortcuts on Flexspeak's page.
                    ShortcutsLink()
                        .shortcutsLinkStyle(.automatic)
                        .frame(maxWidth: .infinity)
                    Text("The channel is on Flexspeak's first screen too. For an automation, such as when your AirPods connect, use the action Connect to Channel.")
                        .font(.footnote)
                        .foregroundStyle(Palette.muted)
                }
                .padding(20)
            }
            .background(Palette.canvas.ignoresSafeArea())
            .navigationTitle("Added to Shortcuts")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
        }
    }

    private func step(_ number: Int, _ text: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text("\(number)")
                .font(.footnote.weight(.bold).monospacedDigit())
                .foregroundStyle(Palette.accent)
                .frame(width: 16)
            Text(text).font(.callout).foregroundStyle(Palette.text)
        }
    }
}
