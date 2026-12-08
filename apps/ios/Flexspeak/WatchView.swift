import SwiftUI

/// A watched stream fills the screen, as a video player does. Its name and Stop float over the
/// bottom on glass, and a tap on the picture puts them away.
struct WatchView: View {
    @Environment(Voice.self) private var voice
    @State private var picture: UIImage?
    @State private var controls = true
    private let tick = Timer.publish(every: 1.0 / 30, on: .main, in: .common).autoconnect()

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            if let picture {
                Image(uiImage: picture).resizable().scaledToFit()
            } else {
                VStack(spacing: 12) {
                    ProgressView().tint(.white)
                    Text(voice.watching?.phase ?? "").foregroundStyle(.white.opacity(0.7))
                }
            }
        }
        .contentShape(Rectangle())
        .onTapGesture { withAnimation(.snappy) { controls.toggle() } }
        .overlay(alignment: .bottom) {
            // While it connects there is nothing to cover, so the bar stays.
            if controls || picture == nil {
                bar.transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .preferredColorScheme(.dark)
        .onReceive(tick) { _ in
            if let frame = voice.nextFrame() { picture = frame }
        }
    }

    private var bar: some View {
        HStack(spacing: 12) {
            LiveDot()
            VStack(alignment: .leading, spacing: 1) {
                Text(voice.watching?.stream.name ?? "")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.white)
                    .lineLimit(1)
                let summary = voice.watching?.summary ?? ""
                if !summary.isEmpty {
                    Text(summary)
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.white.opacity(0.7))
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 8)
            Button { voice.stopWatching() } label: {
                Label("Stop", systemImage: "xmark")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(Palette.poor)
                    .padding(.horizontal, 12)
                    .frame(minHeight: 36)
                    .background(.white.opacity(0.1), in: Capsule())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Stop watching")
        }
        .padding(.leading, 18)
        .padding(.trailing, 8)
        .padding(.vertical, 8)
        .glass(in: Capsule())
        .padding(.horizontal, 16)
        .padding(.bottom, 8)
    }
}
