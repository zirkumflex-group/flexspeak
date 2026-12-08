import SwiftUI

/// The readings as plain tables, as on the desktop's Statistics page.
struct StatisticsView: View {
    @Environment(Voice.self) private var voice
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                Section("Connection") {
                    LabeledContent("Health") {
                        HStack(spacing: 6) {
                            Circle().fill(voice.health.colour).frame(width: 7, height: 7)
                            Text(voice.health.rawValue).foregroundStyle(voice.health.colour)
                        }
                    }
                    row("Ping", voice.ping.map { p in
                        String(format: "%.0f ms ± %.1f", p, voice.pingDeviation ?? 0)
                    })
                    row("Packet loss in", voice.lossIn.map { String(format: "%.1f%%", $0) })
                    row("Packet loss out", voice.lossOut.map { String(format: "%.1f%%", $0) })
                }
                .listRowBackground(Palette.surface)
                Section("Transfers") {
                    row("Upload", rate(voice.upload))
                    row("Download", rate(voice.download))
                    row("Sent this session", bytes(voice.uploaded))
                    row("Received this session", bytes(voice.downloaded))
                    row("Voice packets sent", String(voice.sentPackets))
                    row("Voice packets received", String(voice.receivedPackets))
                    row("Playback gaps", String(voice.playbackGaps))
                    row("Playback callback", "\(voice.callbackFrames) frames")
                }
                .listRowBackground(Palette.surface)
                if let watching = voice.watching {
                    Section("Stream") {
                        row("Name", watching.stream.name)
                        ForEach(watching.details, id: \.self) { detail in
                            Text(detail).monospacedDigit().foregroundStyle(Palette.muted)
                        }
                    }
                    .listRowBackground(Palette.surface)
                }
                Section("Server") {
                    row("Name", voice.server)
                    row("Version", voice.serverVersion)
                    row("Audio", voice.audioDescription)
                }
                .listRowBackground(Palette.surface)
                if !voice.activity.isEmpty {
                    Section("Server log") {
                        ForEach(Array(voice.activity.reversed().enumerated()), id: \.offset) { _, line in
                            Text(line).font(.footnote).foregroundStyle(Palette.muted)
                        }
                    }
                    .listRowBackground(Palette.surface)
                }
            }
            .themedList()
            .navigationTitle("Statistics")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
        }
    }

    private func row(_ label: String, _ value: String?) -> some View {
        LabeledContent(label) {
            Text(value ?? "—")
                .monospacedDigit()
                .foregroundStyle(value == nil ? Palette.faint : Palette.muted)
        }
    }

    private func rate(_ value: Double) -> String { "\(bytes(Int(value)))/s" }

    private func bytes(_ value: Int) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(value), countStyle: .binary)
    }
}
