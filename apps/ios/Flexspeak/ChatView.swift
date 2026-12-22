import SwiftUI

/// Text chat: your channel, the whole server, and private conversations, as the desktop's chat
/// column has them. One colour per place, everywhere: the channel is the accent, the server
/// muted, a private conversation `private`.
struct ChatView: View {
    @Environment(Voice.self) private var voice
    @State var scope: ChatScope
    @State private var draft = ""
    @FocusState private var typing: Bool

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 14) {
                    if lines.isEmpty {
                        Text(empty)
                            .font(.footnote)
                            .foregroundStyle(Palette.muted)
                            .frame(maxWidth: .infinity)
                            .padding(.top, 40)
                    }
                    ForEach(lines) { line in
                        row(line).id(line.id)
                    }
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
            }
            .scrollDismissesKeyboard(.interactively)
            .onChange(of: lines.last?.id) { _, last in
                if let last { withAnimation(.snappy) { proxy.scrollTo(last, anchor: .bottom) } }
            }
            .onAppear {
                if let last = lines.last?.id { proxy.scrollTo(last, anchor: .bottom) }
            }
        }
        .background(Palette.surface.ignoresSafeArea())
        .safeAreaInset(edge: .top, spacing: 0) { places }
        .safeAreaInset(edge: .bottom, spacing: 0) { composer }
        .navigationTitle("Chat")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear { voice.read(scope) }
        .onDisappear { voice.read(nil) }
        .onChange(of: scope) { _, scope in voice.read(scope) }
        .onChange(of: voice.route) { _, route in
            if case .chat(let wanted) = route {
                scope = wanted
                voice.route = nil
            }
        }
    }

    private var lines: [ChatLine] { voice.chat.filter { $0.scope == scope } }

    private var empty: String {
        switch scope {
        case .channel: "Nothing said in your channel yet."
        case .server: "Nothing said to the whole server yet."
        case .direct: "No messages yet."
        }
    }

    private func colour(_ scope: ChatScope) -> Color {
        switch scope {
        case .channel: Palette.accent
        case .server: Palette.muted
        case .direct: Palette.private
        }
    }

    private func name(_ scope: ChatScope) -> String {
        switch scope {
        case .channel: voice.channels.first { $0.id == voice.currentChannel }?.name ?? "Channel"
        case .server: voice.server.isEmpty ? "Server" : voice.server
        case .direct(let key): voice.peers.first { $0.key == key }?.name ?? "Private"
        }
    }

    /// One tab per conversation, the open one underlined in its colour.
    private var places: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 4) {
                ForEach([ChatScope.channel, .server] + voice.peers.map { .direct($0.key) }, id: \.self) { place in
                    let open = place == scope
                    Button { scope = place } label: {
                        HStack(spacing: 6) {
                            Image(systemName: glyph(place)).font(.caption)
                            Text(name(place)).font(.subheadline.weight(open ? .semibold : .regular)).lineLimit(1)
                            if let count = voice.unread[place], count > 0 {
                                Text("\(min(count, 99))")
                                    .font(.caption2.weight(.bold).monospacedDigit())
                                    .foregroundStyle(Palette.surface)
                                    .padding(.horizontal, 5)
                                    .frame(minWidth: 16, minHeight: 16)
                                    .background(colour(place), in: Capsule())
                            }
                        }
                        .foregroundStyle(open ? colour(place) : Palette.muted)
                        .padding(.horizontal, 10)
                        .frame(height: 40)
                        .overlay(alignment: .bottom) {
                            Capsule().fill(open ? colour(place) : .clear).frame(height: 2).padding(.horizontal, 8)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(open ? .isSelected : [])
                }
            }
            .padding(.horizontal, 8)
        }
        .background(Palette.surface)
        .overlay(alignment: .bottom) { Palette.hairline.frame(height: 1) }
    }

    private func glyph(_ scope: ChatScope) -> String {
        switch scope {
        case .channel: "speaker.wave.2"
        case .server: "server.rack"
        case .direct: "person"
        }
    }

    @ViewBuilder
    private func row(_ line: ChatLine) -> some View {
        HStack(alignment: .top, spacing: 10) {
            if line.poke {
                Image(systemName: "bell")
                    .font(.footnote)
                    .foregroundStyle(Palette.faint)
                    .frame(width: 28, height: 28)
            } else {
                Text(String(line.from.prefix(1)).uppercased())
                    .font(.caption.weight(.bold))
                    .foregroundStyle(.white)
                    .frame(width: 28, height: 28)
                    .background(Palette.tile(line.from), in: Circle())
            }
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(line.from)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(line.own ? Palette.muted : Palette.text)
                    if line.own { Text("you").font(.caption).foregroundStyle(Palette.faint) }
                    if line.poke { Text("poked you").font(.caption).foregroundStyle(Palette.faint) }
                    Text(line.at, style: .time)
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(Palette.faint)
                }
                if !line.text.isEmpty {
                    Text(linked(line.text))
                        .font(.callout)
                        .italic(line.poke)
                        .foregroundStyle(line.poke ? Palette.faint : Palette.text)
                        .textSelection(.enabled)
                }
            }
            Spacer(minLength: 0)
        }
        .opacity(line.poke ? 0.85 : 1)
        .accessibilityElement(children: .combine)
    }

    /// The text with its web addresses as links.
    private func linked(_ text: String) -> AttributedString {
        var result = AttributedString(text)
        guard let detector = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue) else {
            return result
        }
        for match in detector.matches(in: text, range: NSRange(text.startIndex..., in: text)) {
            guard let url = match.url, let range = Range(match.range, in: text),
                  let place = Range(range, in: result) else { continue }
            result[place].link = url
            result[place].foregroundColor = Palette.accent
        }
        return result
    }

    /// The person a private conversation is with has left: it can be read, not written to.
    private var gone: Bool {
        if case .direct(let key) = scope { return voice.member(for: key) == nil }
        return false
    }

    private var cannotSend: Bool {
        gone || voice.outage != nil || draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// The message box floats over the lines on glass, edged in the place's colour while typing.
    private var composer: some View {
        HStack(alignment: .bottom, spacing: 8) {
            TextField(gone ? "\(name(scope)) has left the server" : "Message \(name(scope))", text: $draft, axis: .vertical)
                .lineLimit(1...5)
                .focused($typing)
                .disabled(gone)
                .foregroundStyle(Palette.text)
                .padding(.horizontal, 16)
                .padding(.vertical, 11)
                .glass(in: RoundedRectangle(cornerRadius: 22, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 22, style: .continuous)
                        .strokeBorder(typing ? colour(scope).opacity(0.7) : .clear, lineWidth: 1)
                )
            Button {
                if voice.say(draft, to: scope) { draft = "" }
            } label: {
                Image(systemName: "arrow.up")
                    .font(.body.weight(.semibold))
                    .foregroundStyle(Palette.onAccent)
                    .frame(width: 44, height: 44)
                    .background(Palette.accent, in: Circle())
            }
            .buttonStyle(.plain)
            .disabled(cannotSend)
            .opacity(cannotSend ? 0.42 : 1)
            .accessibilityLabel("Send")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }
}
