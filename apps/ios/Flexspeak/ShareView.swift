import ReplayKit
import SwiftUI

/// Apple's system button for starting a broadcast, kept out of sight behind our own button.
final class BroadcastPicker {
    let view: RPSystemBroadcastPickerView = {
        let picker = RPSystemBroadcastPickerView(frame: CGRect(x: 0, y: 0, width: 1, height: 1))
        picker.preferredExtension = "io.zirkumflex.flexspeak.broadcast"
        picker.showsMicrophoneButton = false
        return picker
    }()

    func present() {
        view.subviews.compactMap { $0 as? UIButton }.first?.sendActions(for: .touchUpInside)
    }
}

private struct PickerHost: UIViewRepresentable {
    let picker: BroadcastPicker
    func makeUIView(context: Context) -> RPSystemBroadcastPickerView { picker.view }
    func updateUIView(_ view: RPSystemBroadcastPickerView, context: Context) {}
}

struct ShareView: View {
    @Environment(Voice.self) private var voice
    @Environment(\.dismiss) private var dismiss
    @State private var picker = BroadcastPicker()

    var body: some View {
        @Bindable var voice = voice
        NavigationStack {
            List {
                Section {
                    Text("Your whole screen is shared, including notifications. iOS can't share one app alone. Sound isn't shared yet.")
                        .font(.footnote)
                        .foregroundStyle(Palette.muted)
                }
                .listRowBackground(Palette.surface)
                Section("Who can watch") {
                    Picker("Access", selection: $voice.shareAccess) {
                        Text("Approve each viewer").tag("private")
                        Text("Anyone in the channel").tag("public")
                    }
                    .pickerStyle(.inline)
                    .labelsHidden()
                }
                .listRowBackground(Palette.surface)
                Section("Quality") {
                    Picker("Quality", selection: $voice.shareQuality) {
                        Text("Balanced · 720p").tag("balanced")
                        Text("Data saver · 480p").tag("saver")
                    }
                    .pickerStyle(.inline)
                    .labelsHidden()
                }
                .listRowBackground(Palette.surface)
                Section {
                    Button { picker.present() } label: {
                        Text("Start Broadcast")
                            .fontWeight(.semibold)
                            .frame(maxWidth: .infinity, minHeight: 34)
                            .foregroundStyle(Palette.onAccent)
                    }
                    .prominentButton()
                    .accessibilityIdentifier("startBroadcast")
                } footer: {
                    Text("Tap Start Broadcast in the system sheet that opens. You'll go live after its countdown.")
                }
                .listRowBackground(Color.clear)
                .listRowInsets(EdgeInsets())
            }
            .themedList()
            .navigationTitle("Share Screen")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
            .background(PickerHost(picker: picker).frame(width: 1, height: 1).opacity(0.02))
            .onChange(of: voice.sharing.active) { _, active in
                if active { dismiss() }
            }
        }
    }
}

/// While sharing: who is watching, who is asking, and how to stop. A plain well, with the one
/// red the app has for what is live.
struct SharingBanner: View {
    @Environment(Voice.self) private var voice

    var body: some View {
        let sharing = voice.sharing
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                LiveDot(on: sharing.live)
                VStack(alignment: .leading, spacing: 1) {
                    Text(sharing.live ? "You're live" : "Starting…")
                        .fontWeight(.semibold)
                        .foregroundStyle(Palette.text)
                    Text(sharing.live ? "\(sharing.viewers.count) watching" : sharing.detail)
                        .font(.caption)
                        .foregroundStyle(Palette.muted)
                        .lineLimit(2)
                }
                Spacer()
                Button("Stop") { voice.stopSharing() }
                    .buttonStyle(Toned(tone: .danger))
            }
            ForEach(sharing.requests) { request in
                HStack(spacing: 8) {
                    Text("\(request.name) wants to watch")
                        .font(.footnote)
                        .foregroundStyle(Palette.text)
                        .lineLimit(1)
                    Spacer()
                    Button("Deny") { voice.decide(request, allow: false) }
                        .buttonStyle(Toned())
                    Button("Allow") { voice.decide(request, allow: true) }
                        .buttonStyle(Toned(tone: .primary))
                }
            }
        }
        .padding(12)
        .background(Palette.recess, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .padding(.bottom, 6)
    }
}
