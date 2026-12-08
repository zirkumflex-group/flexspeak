import SwiftUI

/// A watched stream fills the screen, as a video player does, and turns with the phone. Two
/// fingers zoom into it, to read a shared screen; a tap puts its controls away, which float
/// over the bottom on glass.
struct WatchView: View {
    @Environment(Voice.self) private var voice
    @State private var controls = true

    var body: some View {
        let player = voice.player
        ZStack {
            Color.black.ignoresSafeArea()
            StreamSurface(player: player) {
                withAnimation(.snappy) { controls.toggle() }
            }
            .ignoresSafeArea()
            if !player.hasPicture {
                VStack(spacing: 12) {
                    ProgressView().tint(.white)
                    Text(voice.watching?.phase ?? "").foregroundStyle(.white.opacity(0.7))
                }
                .allowsHitTesting(false)
            }
        }
        .overlay(alignment: .bottom) {
            // While it connects there is nothing to cover, so the bar stays.
            if controls || !player.hasPicture {
                bar.transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .statusBarHidden(!controls && player.hasPicture)
        .persistentSystemOverlays(controls ? .automatic : .hidden)
        .preferredColorScheme(.dark)
    }

    private var bar: some View {
        VStack(spacing: 10) {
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
            HStack(spacing: 6) {
                // The stream's own volume, on top of the app's: up to twice as loud.
                tool(voice.streamVolume == 0 ? "speaker.slash.fill" : "speaker.wave.2.fill",
                     voice.streamVolume == 0 ? "Unmute stream" : "Mute stream") {
                    voice.setStreamVolume(voice.streamVolume == 0 ? 100 : 0)
                }
                Slider(value: Binding(
                    get: { voice.streamVolume }, set: { voice.setStreamVolume($0) }
                ), in: 0...200)
                .tint(.white)
                .accessibilityLabel("Stream volume")
                if voice.player.pictureInPicturePossible || voice.player.pictureInPictureActive {
                    tool("pip.enter", "Picture in Picture") { voice.player.togglePictureInPicture() }
                }
                let others = voice.streams.filter { $0.id != voice.watching?.stream.id }
                if !others.isEmpty {
                    Menu {
                        ForEach(others) { stream in
                            Button(stream.name) { voice.switchWatch(to: stream) }
                        }
                    } label: {
                        Image(systemName: "rectangle.stack")
                            .font(.body)
                            .foregroundStyle(.white)
                            .frame(width: 40, height: 36)
                    }
                    .accessibilityLabel("Other streams")
                }
            }
        }
        .padding(.leading, 16)
        .padding(.trailing, 10)
        .padding(.vertical, 10)
        .glass(in: RoundedRectangle(cornerRadius: 26, style: .continuous))
        .frame(maxWidth: 520)
        .padding(.horizontal, 16)
        .padding(.bottom, 8)
    }

    private func tool(_ symbol: String, _ label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.body)
                .foregroundStyle(.white)
                .frame(width: 40, height: 36)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

/// The stream's picture in a view that two fingers zoom and one drags, up to six times its
/// size. A double tap zooms in on that spot, or back out.
private struct StreamSurface: UIViewRepresentable {
    let player: StreamPlayer
    let tapped: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(player: player, tapped: tapped) }

    func makeUIView(context: Context) -> UIScrollView {
        let scroll = UIScrollView()
        scroll.delegate = context.coordinator
        scroll.minimumZoomScale = 1
        scroll.maximumZoomScale = 6
        scroll.bouncesZoom = true
        scroll.showsVerticalScrollIndicator = false
        scroll.showsHorizontalScrollIndicator = false
        scroll.contentInsetAdjustmentBehavior = .never
        scroll.backgroundColor = .black
        player.view.frame = scroll.bounds
        player.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        scroll.addSubview(player.view)
        let double = UITapGestureRecognizer(target: context.coordinator, action: #selector(Coordinator.zoom(_:)))
        double.numberOfTapsRequired = 2
        let single = UITapGestureRecognizer(target: context.coordinator, action: #selector(Coordinator.tap))
        single.require(toFail: double)
        scroll.addGestureRecognizer(double)
        scroll.addGestureRecognizer(single)
        return scroll
    }

    func updateUIView(_ scroll: UIScrollView, context: Context) {
        context.coordinator.tapped = tapped
    }

    final class Coordinator: NSObject, UIScrollViewDelegate {
        let player: StreamPlayer
        var tapped: () -> Void

        init(player: StreamPlayer, tapped: @escaping () -> Void) {
            self.player = player
            self.tapped = tapped
        }

        func viewForZooming(in scroll: UIScrollView) -> UIView? { player.view }

        @objc func tap() { tapped() }

        @objc func zoom(_ gesture: UITapGestureRecognizer) {
            guard let scroll = gesture.view as? UIScrollView else { return }
            if scroll.zoomScale > 1 {
                scroll.setZoomScale(1, animated: true)
            } else {
                let point = gesture.location(in: player.view)
                let size = CGSize(width: scroll.bounds.width / 2.5, height: scroll.bounds.height / 2.5)
                scroll.zoom(to: CGRect(
                    x: point.x - size.width / 2, y: point.y - size.height / 2,
                    width: size.width, height: size.height
                ), animated: true)
            }
        }
    }
}
