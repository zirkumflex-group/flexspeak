import SwiftUI

/// The connected screen: the channel tree, as the desktop's sidebar draws it, under the voice
/// bar, which floats over it.
struct ServerView: View {
    @Environment(Voice.self) private var voice
    @Environment(Monster.self) private var monster
    @Environment(\.scenePhase) private var scenePhase
    @State private var showingStatistics = false
    @State private var showingSettings = false
    @State private var showingShare = false
    @State private var showingChat = false
    @State private var chatScope = ChatScope.channel
    @State private var joining: Channel?
    @State private var channelPassword = ""
    @State private var poking: Member?
    @State private var pokeMessage = ""
    @State private var explaining: Place?

    var body: some View {
        @Bindable var voice = voice
        NavigationStack {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 2) {
                    if voice.sharing.active { SharingBanner() }
                    if !voice.streams.isEmpty {
                        Overline("Streams")
                        ForEach(voice.streams) { streamRow($0) }
                    }
                    if let notice = voice.streamNotice, !notice.isEmpty {
                        Text(notice)
                            .font(.footnote)
                            .foregroundStyle(Palette.muted)
                            .padding(.horizontal, 8)
                            .padding(.bottom, 8)
                    }
                    ForEach(voice.channels) { channel in
                        channelRow(channel)
                        ForEach(channel.members) { member in
                            memberRow(member, in: channel)
                        }
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                // The last known tree, while there is no server to ask anything of.
                .opacity(voice.outage == nil ? 1 : 0.42)
                .allowsHitTesting(voice.outage == nil)
            }
            .background(Palette.surface.ignoresSafeArea())
            .safeAreaInset(edge: .bottom, spacing: 0) {
                VoiceBar(showingShare: $showingShare)
            }
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                titleItem
                ToolbarItemGroup(placement: .topBarTrailing) {
                    Button { monster.open() } label: {
                        Image(systemName: "bolt")
                    }
                    .accessibilityLabel("Monster")
                    Button { openChat(.channel) } label: {
                        Image(systemName: voice.unreadTotal > 0 ? "bubble.left.fill" : "bubble.left")
                            .foregroundStyle(voice.unreadTotal > 0 ? Palette.accent : Palette.text)
                    }
                    .accessibilityLabel(voice.unreadTotal > 0 ? "Chat, \(voice.unreadTotal) unread" : "Chat")
                    // Four buttons don't fit beside the server's name, so the two used least share one.
                    Menu {
                        if let here = voice.channels.first(where: { $0.id == voice.currentChannel }) {
                            Button("Add \(here.name) to Shortcuts", systemImage: "plus.app") {
                                explaining = voice.save(here)
                            }
                        }
                        Button("Statistics", systemImage: "chart.xyaxis.line") { showingStatistics = true }
                        Button("Settings", systemImage: "gearshape") { showingSettings = true }
                    } label: {
                        Image(systemName: "ellipsis")
                    }
                    .accessibilityLabel("More")
                }
            }
            // The title bar's icons are plain ink, as on desktop; the accent is for selection.
            .tint(Palette.text)
            .navigationDestination(isPresented: $showingChat) {
                ChatView(scope: chatScope).tint(Palette.accent)
            }
        }
        .sheet(isPresented: $showingStatistics) { StatisticsView() }
        .sheet(isPresented: $showingSettings) { SettingsView() }
        .sheet(isPresented: $showingShare) { ShareView() }
        .sheet(item: $explaining) { ShortcutView(place: $0) }
        .fullScreenCover(isPresented: watchingBinding) { WatchView() }
        .alert(item: $voice.poke) { poke in
            Alert(title: Text("\(poke.from) poked you"), message: Text(poke.message))
        }
        .alert("Channel password", isPresented: joiningBinding) {
            SecureField("Password", text: $channelPassword)
            Button("Join") {
                if let joining { voice.join(joining, password: channelPassword) }
                channelPassword = ""
                joining = nil
            }
            Button("Cancel", role: .cancel) { joining = nil; channelPassword = "" }
        }
        .alert(pokeTitle, isPresented: pokingBinding) {
            TextField("Message", text: $pokeMessage)
            Button("Poke") {
                if let poking { voice.poke(poking, message: pokeMessage) }
                pokeMessage = ""
                poking = nil
            }
            Button("Cancel", role: .cancel) { poking = nil; pokeMessage = "" }
        }
        .onChange(of: voice.channelNeedingPassword) { _, id in
            guard let id else { return }
            joining = voice.channels.first { $0.id == id }
            voice.channelNeedingPassword = nil
        }
        .onChange(of: voice.route) { _, route in follow(route) }
        // A tapped notification sets the route before the app is in front again.
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { follow(voice.route) }
        }
        .onAppear {
            follow(voice.route)
            // A preview scene opens on one of the sheets.
            switch voice.openingSheet {
            case "statistics": showingStatistics = true
            case "settings": showingSettings = true
            case "share": showingShare = true
            case "chat": openChat(.channel)
            default: break
            }
            voice.openingSheet = nil
        }
    }

    private func openChat(_ scope: ChatScope) {
        chatScope = scope
        showingChat = true
    }

    /// Goes where a tapped notification leads. An open chat follows by itself.
    private func follow(_ route: Route?) {
        // Navigation asked for while the app is still coming forward is dropped, so it waits.
        guard scenePhase == .active else { return }
        switch route {
        case .chat(let scope):
            if !showingChat {
                openChat(scope)
                voice.route = nil
            }
        case .stream(let id):
            voice.route = nil
            if let stream = voice.streams.first(where: { $0.id == id }) { voice.watch(stream) }
        case nil:
            break
        }
    }

    /// How far each level of the tree steps in.
    private static let indent: CGFloat = 22

    private var pokeTitle: String { "Poke \(poking?.name ?? "")" }
    private var watchingBinding: Binding<Bool> {
        Binding(get: { voice.watching != nil }, set: { if !$0 { voice.stopWatching() } })
    }
    private var joiningBinding: Binding<Bool> {
        Binding(get: { joining != nil }, set: { if !$0 { joining = nil } })
    }
    private var pokingBinding: Binding<Bool> {
        Binding(get: { poking != nil }, set: { if !$0 { poking = nil } })
    }

    /// The server leads the bar as plain content, not as a button on glass.
    @ToolbarContentBuilder
    private var titleItem: some ToolbarContent {
        if #available(iOS 26.0, *) {
            ToolbarItem(placement: .topBarLeading) { title }
                .sharedBackgroundVisibility(.hidden)
        } else {
            ToolbarItem(placement: .topBarLeading) { title }
        }
    }

    /// The server, as the root of the tree: its tile, its name, and how many are online.
    private var title: some View {
        HStack(spacing: 8) {
            ServerTile(name: voice.server)
            VStack(alignment: .leading, spacing: 0) {
                Text(voice.server)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(Palette.text)
                    .lineLimit(1)
                Text(voice.outage == nil ? "\(onlineCount) online" : "Connection lost")
                    .font(.caption2)
                    .foregroundStyle(Palette.faint)
            }
        }
        // A toolbar would squeeze it to a letter otherwise.
        .fixedSize()
        .accessibilityElement(children: .combine)
    }

    private var onlineCount: Int { voice.channels.reduce(0) { $0 + $1.members.count } }

    private func publisherName(_ stream: StreamInfo) -> String {
        voice.channels.lazy.flatMap(\.members).first { $0.id == stream.publisher }?.name ?? "Someone"
    }

    /// A stream not yet watched: a dark box, as a player's, with who shares what and Watch.
    private func streamRow(_ stream: StreamInfo) -> some View {
        let publisher = publisherName(stream)
        return HStack(spacing: 10) {
            ServerTile(name: publisher, size: 34)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    LiveDot()
                    Text(stream.name).fontWeight(.semibold).foregroundStyle(.white).lineLimit(1)
                }
                Text("\(publisher) · \(stream.viewers) watching\(stream.hasAudio ? " · Includes audio" : "")")
                    .font(.caption)
                    .foregroundStyle(.white.opacity(0.62))
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            Button("Watch") { voice.watch(stream) }
                .buttonStyle(Toned(tone: .primary))
        }
        .padding(12)
        .background(Palette.screen, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
                .strokeBorder(Palette.hairline, lineWidth: 1)
        )
        .padding(.bottom, 6)
    }

    /// A channel's name says where people are before anything else: the accent while you are in
    /// it, full ink with people in it, muted when empty and faint when you can't join.
    private func channelRow(_ channel: Channel) -> some View {
        let current = channel.id == voice.currentChannel
        let ink = current ? Palette.accent
            : !channel.canJoin ? Palette.faint
            : channel.members.isEmpty ? Palette.muted : Palette.text
        return Button {
            guard !current else { return }
            if channel.hasPassword { joining = channel } else { voice.join(channel) }
        } label: {
            HStack(spacing: 8) {
                Image(systemName: channel.hasPassword ? "lock" : "speaker.wave.2")
                    .font(.footnote)
                    .foregroundStyle(current ? Palette.accent : Palette.faint)
                    .frame(width: 20)
                Text(channel.name)
                    .font(.callout)
                    .fontWeight(current ? .semibold : channel.members.isEmpty ? .regular : .medium)
                    .foregroundStyle(ink)
                    .lineLimit(1)
                Spacer()
            }
            .padding(.horizontal, 8)
            .frame(minHeight: 40)
            .background(current ? Palette.raised : .clear, in: RoundedRectangle(cornerRadius: Radius.row, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .contextMenu {
            Button("Add to Shortcuts", systemImage: "plus.app") { explaining = voice.save(channel) }
        }
        .disabled(!channel.canJoin)
        .padding(.leading, CGFloat(channel.depth) * Self.indent)
        .padding(.top, 2)
    }

    private func memberRow(_ member: Member, in channel: Channel) -> some View {
        HStack(spacing: 8) {
            voiceMark(member).frame(width: 20, height: 20)
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 8) {
                    Text(member.name)
                        .font(.callout)
                        .foregroundStyle(Palette.text)
                        .lineLimit(1)
                    if member.isSelf {
                        Text("you").font(.footnote).foregroundStyle(Palette.faint)
                    }
                }
                // The caffeine in them, on a line of its own so a long name gives up no room.
                if let mg = caffeine(member) {
                    Text("\(mg) mg")
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(Palette.faint)
                        .accessibilityLabel("\(mg) milligrams of caffeine")
                }
            }
            Spacer()
            if voice.streamers.contains(member.id) {
                Image(systemName: "dot.radiowaves.left.and.right")
                    .font(.footnote)
                    .foregroundStyle(Palette.live)
                    .accessibilityLabel("Streaming")
            }
        }
        // Members line up with a channel's subchannels, one level below its own name.
        .padding(.leading, CGFloat(channel.depth + 1) * Self.indent + 8)
        .padding(.trailing, 8)
        .frame(minHeight: 36)
        .contentShape(Rectangle())
        .contextMenu {
            if !member.isSelf {
                Button("Message") { openChat(voice.conversation(with: member)) }
                if member.canPoke != false {
                    Button("Poke…") { poking = member }
                }
                if member.canMove != false {
                    Menu("Move to") {
                        ForEach(voice.channels.filter { $0.id != channel.id }) { target in
                            Button(target.name) { voice.move(member, to: target) }
                        }
                    }
                }
            }
        }
    }

    /// Whole milligrams, and nothing under one: yours from your own cans, other people's from
    /// the collection server, which tells only of linked accounts that aren't hidden.
    private func caffeine(_ member: Member) -> Int? {
        guard monster.besideNames, monster.signedIn else { return nil }
        if member.isSelf {
            let mg = Int(monster.caffeine.mg.rounded())
            return mg >= 1 ? mg : nil
        }
        return member.uid.flatMap { monster.levels[$0] }
    }

    /// The voice column, where TeamSpeak keeps it: a quiet dot that grows and glows while the
    /// person is heard, or what silences them. Sound off wins over a muted microphone, and
    /// muted over a microphone switched off.
    @ViewBuilder
    private func voiceMark(_ member: Member) -> some View {
        if member.soundMuted {
            Struck(symbol: "headphones", size: 14).accessibilityLabel("Sound off")
        } else if member.micMuted {
            Struck(symbol: "mic", size: 14).accessibilityLabel("Muted")
        } else if member.micDeactivated == true {
            Image(systemName: "mic.badge.xmark")
                .font(.system(size: 13))
                .foregroundStyle(Palette.muted)
                .accessibilityLabel("Microphone off")
        } else if voice.talking.contains(member.id) {
            Circle()
                .fill(Palette.good)
                .frame(width: 10, height: 10)
                .shadow(color: Palette.good.opacity(0.7), radius: 4)
                .accessibilityLabel("Talking")
        } else {
            Circle()
                .fill(Palette.faint.opacity(0.7))
                .frame(width: 8, height: 8)
                .accessibilityHidden(true)
        }
    }
}

/// The voice controls, floating over the tree on glass: four buttons over the microphone meter,
/// as on desktop, and under them what the desktop's status bar says.
struct VoiceBar: View {
    @Environment(Voice.self) private var voice
    @Binding var showingShare: Bool
    /// How long the server says nothing before it is worth a word, as on desktop.
    private static let unstableAfter = 5

    var body: some View {
        VStack(spacing: 8) {
            if Notifier.shared.access == .notDetermined, !Notifier.shared.offered {
                HStack(spacing: 10) {
                    Image(systemName: "bell.badge").foregroundStyle(Palette.accent)
                    Text("Get pokes and messages while Flexspeak is in the background.")
                        .font(.footnote)
                        .foregroundStyle(Palette.text)
                    Spacer(minLength: 0)
                    Button("Turn On") { Task { await Notifier.shared.ask() } }
                        .buttonStyle(Toned(tone: .primary))
                    Button { Notifier.shared.offered = true } label: {
                        Image(systemName: "xmark").font(.footnote.weight(.semibold)).foregroundStyle(Palette.muted)
                            .frame(width: 28, height: 34)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Not now")
                }
                .padding(.leading, 14)
                .padding(.trailing, 6)
                .padding(.vertical, 8)
                .glass(in: RoundedRectangle(cornerRadius: 22, style: .continuous))
            }
            if voice.outage != nil || voice.silentSeconds >= Self.unstableAfter { ConnectionStrip() }
            if let warning = voice.warning {
                Button { voice.warning = nil } label: {
                    HStack(spacing: 8) {
                        Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Palette.fair)
                        Text(warning)
                            .font(.footnote)
                            .foregroundStyle(Palette.text)
                            .multilineTextAlignment(.leading)
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .glass(in: RoundedRectangle(cornerRadius: 18, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityHint("Dismisses this notice")
            }
            VStack(spacing: 10) {
                HStack(spacing: 8) {
                    control(voice.muted ? "Unmute" : "Mute") {
                        voice.setMuted(!voice.muted)
                    } glyph: {
                        if voice.muted { Struck(symbol: "mic.fill", size: 18) } else { icon("mic.fill") }
                    }
                    control(voice.deafened ? "Undeafen" : "Deafen") {
                        voice.setDeafened(!voice.deafened)
                    } glyph: {
                        if voice.deafened { Struck(symbol: "headphones", size: 18) } else { icon("headphones") }
                    }
                    // Red at rest means one thing here: your own share is live.
                    control(voice.sharing.active ? "Sharing" : "Share Screen") {
                        showingShare = true
                    } glyph: {
                        icon("rectangle.on.rectangle", ink: voice.sharing.active ? Palette.live : Palette.text)
                    }
                    .disabled(voice.sharing.active || voice.outage != nil)
                    control("Disconnect") {
                        voice.disconnect()
                    } glyph: {
                        icon("phone.down.fill", ink: Palette.poor)
                    }
                }
                meter
                status
            }
            .padding(12)
            .glass(in: RoundedRectangle(cornerRadius: 30, style: .continuous))
        }
        .padding(.horizontal, 12)
        .padding(.bottom, 4)
    }

    private func icon(_ name: String, ink: Color = Palette.text) -> some View {
        Image(systemName: name).font(.system(size: 18, weight: .medium)).foregroundStyle(ink)
    }

    private func control<Glyph: View>(
        _ label: String, action: @escaping () -> Void, @ViewBuilder glyph: () -> Glyph
    ) -> some View {
        Button(action: action) {
            glyph()
                .frame(maxWidth: .infinity, minHeight: 46)
                .background(Palette.wash(0.08), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }

    /// Shows when you are heard.
    private var meter: some View {
        GeometryReader { box in
            ZStack(alignment: .leading) {
                Capsule().fill(Palette.wash(0.10))
                Capsule().fill(Palette.good)
                    .frame(width: box.size.width * min(1, voice.muted ? 0 : sqrt(voice.level)))
            }
        }
        .frame(height: 3)
        .padding(.horizontal, 4)
        .accessibilityHidden(true)
    }

    /// Your own connection, as a dot and a word in its colour like the readings beside it.
    private var status: some View {
        HStack(spacing: 12) {
            HStack(spacing: 5) {
                Circle().fill(voice.health.colour).frame(width: 7, height: 7)
                Text(voice.health.rawValue).foregroundStyle(voice.health.colour)
            }
            reading("Ping", voice.ping.map { String(format: "%.0f ms", $0) })
            reading("Loss", voice.lossIn.map { String(format: "%.1f%%", $0) })
            Spacer(minLength: 0)
        }
        .font(.caption.monospacedDigit())
        .padding(.horizontal, 4)
    }

    private func reading(_ label: String, _ value: String?) -> some View {
        HStack(spacing: 4) {
            Text(label).foregroundStyle(Palette.muted)
            Text(value ?? "—").foregroundStyle(value == nil ? Palette.faint : Palette.text)
        }
    }
}

/// Over the voice bar while the connection is away or has gone quiet: why, when it is tried
/// next, and a way not to wait.
private struct ConnectionStrip: View {
    @Environment(Voice.self) private var voice

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "wifi.exclamationmark").foregroundStyle(Palette.fair)
            VStack(alignment: .leading, spacing: 1) {
                Text(voice.outage == nil ? "Connection unstable" : "Connection lost")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(Palette.text)
                TimelineView(.periodic(from: .now, by: 1)) { context in
                    Text(detail(at: context.date))
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(Palette.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 0)
            Button(voice.outage == nil ? "Reconnect" : "Try Now") { voice.tryNow() }
                .buttonStyle(Toned(tone: .primary))
        }
        .padding(.leading, 14)
        .padding(.trailing, 8)
        .padding(.vertical, 8)
        .glass(in: RoundedRectangle(cornerRadius: 22, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("connectionStrip")
    }

    private func detail(at now: Date) -> String {
        guard let outage = voice.outage else {
            return "Nothing heard from the server for \(voice.silentSeconds) s"
        }
        let wait = Int(outage.nextTry.timeIntervalSince(now).rounded(.up))
        let next = wait > 0 ? "trying again in \(wait) s" : "reconnecting…"
        return outage.cause.isEmpty ? next.prefix(1).uppercased() + next.dropFirst() : "\(outage.cause)\n\(next.prefix(1).uppercased() + next.dropFirst())"
    }
}
