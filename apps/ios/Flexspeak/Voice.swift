import AVFoundation
import Foundation
import Observation
import SwiftUI
import UIKit

struct Member: Decodable, Identifiable, Equatable {
    let id: Int
    /// Their identity as text; empty until the server has sent it.
    var uid: String?
    let name: String
    let isSelf: Bool
    let micMuted: Bool
    /// Their microphone is switched off in their client, as opposed to muted.
    var micDeactivated: Bool?
    let soundMuted: Bool
    var canPoke: Bool?
    var canMove: Bool?
}

/// How your own connection is doing, in the desktop's words.
enum Health: String {
    case good = "Good", fair = "Fair", poor = "Poor", unknown = "Unavailable"

    var colour: Color {
        switch self {
        case .good: Palette.good
        case .fair: Palette.fair
        case .poor: Palette.poor
        case .unknown: Palette.unknown
        }
    }
}

struct Channel: Decodable, Identifiable, Equatable {
    let id: Int
    let name: String
    let depth: Int
    let hasPassword: Bool
    let canJoin: Bool
    let members: [Member]
}

struct StreamInfo: Decodable, Identifiable, Equatable {
    let id: String
    let publisher: Int
    let name: String
    let viewers: Int
    let hasAudio: Bool
}

/// The stream being watched, and how it is going.
struct Watch: Equatable {
    let slot: Int
    let stream: StreamInfo
    var phase: String
    var detail: String
    var summary = ""
    /// Codec, size, frame rate, bitrate, decoder and path, for Statistics.
    var details: [String] = []
}

struct ShareRequest: Decodable, Identifiable, Equatable {
    let id: Int
    let name: String
}

struct ShareViewer: Decodable, Identifiable, Equatable {
    let id: Int
    let name: String
    let ready: Bool
}

/// Your own screen share.
struct Sharing: Equatable {
    var active = false
    var live = false
    var detail = ""
    var requests: [ShareRequest] = []
    var viewers: [ShareViewer] = []
    var videoFrames = 0
}

struct Poke: Identifiable {
    let id = UUID()
    let from: String
    let message: String
}

/// Where a message goes: your channel, the whole server, or one person, by their identity so
/// the conversation survives them reconnecting.
enum ChatScope: Hashable {
    case channel, server
    case direct(String)
}

struct ChatLine: Identifiable, Equatable {
    let id = UUID()
    let scope: ChatScope
    let own: Bool
    let from: String
    let text: String
    let at: Date
    /// A poke, kept as history rather than as a chat line.
    var poke = false
}

/// Someone you have a private conversation with.
struct ChatPeer: Identifiable, Hashable {
    let key: String
    var name: String
    var id: String { key }
}

/// Where a tapped notification wants the app to go.
enum Route: Equatable {
    case chat(ChatScope)
    case stream(String)
}

/// One event from the Rust session. Each type fills in only its own fields.
private struct Wire: Decodable {
    let type: String
    var text: String?
    var error: String?
    var server: String?
    var serverVersion: String?
    var channels: [Channel]?
    var current: Int?
    var canTalk: Bool?
    var ids: [Int]?
    var value: Bool?
    var level: Double?
    var sent: Int?
    var received: Int?
    var gaps: Int?
    var callbackFrames: Int?
    var upload: Double?
    var download: Double?
    var uploaded: Int?
    var downloaded: Int?
    var ping: Double?
    var pingDeviation: Double?
    var lossIn: Double?
    var lossOut: Double?
    var health: String?
    var muted: Bool?
    var deafened: Bool?
    var pending: Bool?
    var channel: Int?
    var from: String?
    var source: String?
    var lines: [String]?
    var streams: [StreamInfo]?
    var slot: Int?
    var stream: StreamInfo?
    var active: Bool?
    var phase: String?
    var detail: String?
    var codec: String?
    var decoder: String?
    var path: String?
    var fps: Double?
    var width: Int?
    var height: Int?
    var live: Bool?
    var requests: [ShareRequest]?
    var viewers: [ShareViewer]?
    var videoFrames: Int?
    var bytes: Int?
    var scope: String?
    var key: String?
    var own: Bool?
    var peer: String?
}

private let deliver: FlexspeakCallback = { json, context in
    guard let json, let context else { return }
    let data = Data(bytes: json, count: strlen(json))
    let voice = Unmanaged<Voice>.fromOpaque(context).takeUnretainedValue()
    DispatchQueue.main.async { voice.receive(data) }
}

/// The connection and everything the screens show about it.
@MainActor
@Observable
final class Voice {
    enum Phase { case idle, connecting, connected }

    var phase = Phase.idle
    var status = ""
    var failure: String?
    var warning: String?
    var server = ""
    var serverVersion = ""
    var channels: [Channel] = []
    var currentChannel: Int?
    var canTalk = false
    var talking: Set<Int> = []
    var transmitting = false
    var muted = true
    var deafened = false
    var level = 0.0
    var sentPackets = 0
    var receivedPackets = 0
    var playbackGaps = 0
    var callbackFrames = 0
    let routes = AudioRoutes()
    var upload = 0.0
    var download = 0.0
    var uploaded = 0
    var downloaded = 0
    var ping: Double?
    var pingDeviation: Double?
    var lossIn: Double?
    var lossOut: Double?
    var health = Health.unknown
    /// Everyone the server says is streaming, in any channel.
    var streamers: Set<Int> = []
    var audioDescription = ""
    var poke: Poke?
    var channelNeedingPassword: Int?
    var activity: [String] = []
    var streams: [StreamInfo] = []
    var watching: Watch?
    var sharing = Sharing()
    var shareAccess = UserDefaults.standard.string(forKey: "shareAccess") ?? "private" {
        didSet { UserDefaults.standard.set(shareAccess, forKey: "shareAccess") }
    }
    var shareQuality = UserDefaults.standard.string(forKey: "shareQuality") ?? "balanced" {
        didSet { UserDefaults.standard.set(shareQuality, forKey: "shareQuality") }
    }
    var streamNotice: String?
    /// Text chat since connecting, oldest first; nothing is kept past the connection.
    var chat: [ChatLine] = []
    /// The people you have a private conversation with, the latest first.
    var peers: [ChatPeer] = []
    var unread: [ChatScope: Int] = [:]
    /// The conversation on screen; its lines count as read.
    var openChat: ChatScope?
    /// Where a tapped notification leads, until the screen has gone there.
    var route: Route?
    /// The connection dropped and is being made again.
    var reconnecting = false
    /// The sheet a preview scene opens on (see Scenes.swift).
    var openingSheet: String?
    /// Why the server turned the connection away, in plain words, until it has stopped.
    private var refusal: String?
    /// What the running connection was made with, to make it again when it drops.
    private var lastConnection: (address: String, nickname: String, password: String)?
    /// The channel to go back to after reconnecting.
    private var rejoin: Int?
    private var lastChannel: Int?
    private var retry: Task<Void, Never>?
    private var attempts = 0

    var unreadTotal: Int { unread.values.reduce(0, +) }
    var ownName: String { channels.lazy.flatMap(\.members).first { $0.isSelf }?.name ?? "" }

    private var session: OpaquePointer?
    @ObservationIgnored private var observers: [NSObjectProtocol] = []

    init() {
        // The Live Activity's two buttons (see Activity/ChannelActivity.swift).
        let center = NotificationCenter.default
        observers = [
            center.addObserver(forName: .flexspeakToggleMute, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated {
                    guard let self, self.phase == .connected else { return }
                    self.setMuted(!self.muted)
                    ChannelActivity.shared.sync(with: self)
                }
            },
            center.addObserver(forName: .flexspeakToggleDeafen, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated {
                    guard let self, self.phase == .connected else { return }
                    self.setDeafened(!self.deafened)
                    ChannelActivity.shared.sync(with: self)
                }
            },
        ]
    }
    @ObservationIgnored private lazy var inbox = ScreenInbox(
        started: { [weak self] in DispatchQueue.main.async { self?.broadcastStarted() } },
        ended: { [weak self] in DispatchQueue.main.async { self?.broadcastEnded() } }
    )
    /// Draws the watched stream.
    @ObservationIgnored let player = StreamPlayer()
    /// The watched stream's own volume, 0 to 200%.
    var streamVolume = 100.0
    /// The stream's byte count at the last reading, for its bitrate.
    @ObservationIgnored private var streamBytes: (count: Int, at: Date)?

    func connect(address: String, nickname: String, password: String) async {
        guard phase == .idle else { return }
        attempts = 0
        rejoin = nil
        lastChannel = nil
        lastConnection = (address, nickname, password)
        await open()
    }

    /// Stops trying to get a dropped connection back.
    func cancelReconnect() {
        retry?.cancel()
        retry = nil
        reconnecting = false
        lastConnection = nil
        if let session {
            player.stop()
            self.session = nil
            flexspeak_disconnect(session)
        }
        phase = .idle
        status = ""
    }

    private func open() async {
        guard let (address, nickname, password) = lastConnection else { return }
        phase = .connecting
        failure = nil
        if !reconnecting { status = "Waiting for microphone access…" }
        guard await AVAudioApplication.requestRecordPermission() else {
            phase = .idle
            reconnecting = false
            failure = "Flexspeak needs the microphone. Allow it in Settings, then connect again."
            return
        }
        do {
            try routes.activate()
        } catch {
            phase = .idle
            reconnecting = false
            failure = "Cannot start audio: \(error.localizedDescription)"
            return
        }
        if !reconnecting { status = "Connecting…" }
        let context = Unmanaged.passUnretained(self).toOpaque()
        let opened: UInt? = await Task.detached {
            let pointer = address.withCString { address in
                nickname.withCString { nickname in
                    password.withCString { password in
                        flexspeak_connect(address, nickname, password, deliver, context)
                    }
                }
            }
            return pointer.map { UInt(bitPattern: $0) }
        }.value
        let made = opened.flatMap { OpaquePointer(bitPattern: $0) }
        // Cancelled while it was being made.
        if lastConnection == nil, let made {
            flexspeak_disconnect(made)
            return
        }
        session = made
    }

    func disconnect() {
        lastConnection = nil
        guard let session else {
            // A preview scene has no connection behind it.
            if phase == .connected { phase = .idle }
            return
        }
        player.stop()
        self.session = nil
        status = "Disconnecting…"
        flexspeak_disconnect(session)
    }

    func setMuted(_ value: Bool) {
        muted = value
        send(["type": "mute", "value": value])
    }

    func setDeafened(_ value: Bool) {
        deafened = value
        send(["type": "deafen", "value": value])
    }

    func join(_ channel: Channel, password: String = "") {
        send(["type": "join", "channel": channel.id, "password": password])
    }

    func poke(_ member: Member, message: String) {
        send(["type": "poke", "client": member.id, "message": message])
    }

    func move(_ member: Member, to channel: Channel) {
        send(["type": "move", "client": member.id, "channel": channel.id])
    }

    /// What private conversations with someone are filed under, as the session files them.
    func chatKey(_ member: Member) -> String {
        member.uid.flatMap { $0.isEmpty ? nil : $0 } ?? "#\(member.id)"
    }

    /// The person behind a private conversation, while they are on the server.
    func member(for key: String) -> Member? {
        channels.lazy.flatMap(\.members).first { self.chatKey($0) == key }
    }

    /// Opens, or starts, the private conversation with someone.
    func conversation(with member: Member) -> ChatScope {
        let key = chatKey(member)
        remember(ChatPeer(key: key, name: member.name))
        return .direct(key)
    }

    /// Sends a text message. False when it can't go: the person has left the server.
    @discardableResult
    func say(_ text: String, to scope: ChatScope) -> Bool {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return false }
        switch scope {
        case .channel:
            send(["type": "chat", "to": "channel", "message": text])
        case .server:
            send(["type": "chat", "to": "server", "message": text])
        case .direct(let key):
            guard let member = member(for: key) else { return false }
            send(["type": "chat", "to": "client", "client": member.id, "message": text])
        }
        return true
    }

    /// Marks a conversation as the one on screen, or none.
    func read(_ scope: ChatScope?) {
        openChat = scope
        if let scope { unread[scope] = nil }
    }

    private func remember(_ peer: ChatPeer) {
        peers.removeAll { $0.key == peer.key }
        peers.insert(peer, at: 0)
    }

    private func file(_ line: ChatLine) {
        chat.append(line)
        if chat.count > 2000 { chat.removeFirst(chat.count - 2000) }
        let seen = openChat == line.scope && UIApplication.shared.applicationState == .active
        if !line.own, !seen { unread[line.scope, default: 0] += 1 }
    }

    private func broadcastStarted() {
        send(["type": "startSharing", "access": shareAccess, "quality": shareQuality])
    }

    private func broadcastEnded() {
        send(["type": "stopSharing"])
    }

    /// Stops the broadcast; the extension notices and ends, which stops the share.
    func stopSharing() {
        inbox.endBroadcast()
        send(["type": "stopSharing"])
    }

    func decide(_ request: ShareRequest, allow: Bool) {
        send(["type": "decideViewer", "client": request.id, "allow": allow])
    }

    func watch(_ stream: StreamInfo) {
        streamNotice = nil
        send(["type": "watch", "stream": stream.id])
    }

    func stopWatching() {
        guard let watching else { return }
        player.stop()
        send(["type": "stopWatching", "stream": watching.stream.id])
        self.watching = nil
    }

    /// Watches another stream in place of the one on screen.
    func switchWatch(to stream: StreamInfo) {
        stopWatching()
        watch(stream)
    }

    func setStreamVolume(_ percent: Double) {
        streamVolume = percent
        guard let watching else { return }
        send(["type": "streamVolume", "slot": watching.slot, "percent": percent])
    }

    private func send(_ command: [String: Any]) {
        guard let session,
              let data = try? JSONSerialization.data(withJSONObject: command),
              let json = String(data: data, encoding: .utf8) else { return }
        flexspeak_command(session, json)
    }

    fileprivate func receive(_ data: Data) {
        guard let event = try? JSONDecoder().decode(Wire.self, from: data) else { return }
        switch event.type {
        case "status":
            status = event.text ?? ""
        case "connected":
            audioDescription = event.text ?? ""
            // A new session starts muted. A connection the session brought back by itself keeps
            // the microphone as it was, and so must the buttons, or they show muted while it talks.
            if phase != .connected {
                muted = true
                deafened = false
            }
            phase = .connected
            if reconnecting {
                reconnecting = false
                warning = nil
                Notifier.shared.post(.connection, title: "Reconnected", body: "You're back on the server.")
            }
            attempts = 0
            if !inbox.open() {
                warning = "Screen sharing is unavailable: the local link to the broadcast extension can't be opened."
            }
        case "state":
            server = event.server ?? ""
            serverVersion = event.serverVersion ?? ""
            channels = event.channels ?? []
            currentChannel = event.current
            if let current = event.current { lastChannel = current }
            canTalk = event.canTalk ?? false
            // Back where you were before the connection dropped.
            // The tree arrives in pieces, so this waits until that channel is in it.
            if let wanted = rejoin, let current = currentChannel,
               let channel = channels.first(where: { $0.id == wanted }) {
                rejoin = nil
                if wanted != current, !channel.hasPassword { join(channel) }
            }
        case "talking":
            talking = Set(event.ids ?? [])
        case "transmitting":
            transmitting = event.value ?? false
        case "meter":
            level = event.level ?? 0
            sentPackets = event.sent ?? 0
            receivedPackets = event.received ?? 0
            playbackGaps = event.gaps ?? 0
            callbackFrames = event.callbackFrames ?? 0
        case "usage":
            upload = event.upload ?? 0
            download = event.download ?? 0
            uploaded = event.uploaded ?? 0
            downloaded = event.downloaded ?? 0
            ping = event.ping
            pingDeviation = event.pingDeviation
            lossIn = event.lossIn
            lossOut = event.lossOut
            health = event.health.flatMap(Health.init) ?? .unknown
        case "streamers":
            streamers = Set(event.ids ?? [])
        case "refused":
            refusal = event.text
        case "warning":
            warning = event.text
        case "recovered":
            warning = nil
        case "password":
            channelNeedingPassword = event.channel
        case "poked":
            let from = event.from ?? "Someone"
            let text = event.text ?? ""
            poke = Poke(from: from, message: text)
            if let key = event.key, !key.isEmpty {
                remember(ChatPeer(key: key, name: from))
                file(ChatLine(scope: .direct(key), own: false, from: from, text: text, at: .now, poke: true))
                Notifier.shared.post(.poke, title: "\(from) poked you", body: text, route: .chat(.direct(key)))
            } else {
                Notifier.shared.post(.poke, title: "\(from) poked you", body: text)
            }
        case "chat":
            let scope: ChatScope
            switch event.scope {
            case "server": scope = .server
            case "private": scope = .direct(event.key ?? "")
            default: scope = .channel
            }
            let own = event.own ?? false
            let from = event.from ?? ""
            let text = event.text ?? ""
            if case .direct(let key) = scope {
                remember(ChatPeer(key: key, name: own ? (event.peer ?? "") : from))
            }
            file(ChatLine(scope: scope, own: own, from: from, text: text, at: .now))
            if !own { Notifier.shared.message(from: from, text: text, scope: scope, ownName: ownName) }
        case "activity":
            activity = Array((activity + (event.lines ?? [])).suffix(50))
        case "catalog":
            let known = Set(streams.map(\.id))
            streams = event.streams ?? []
            // Someone in your channel went live.
            let here = Set(channels.first { $0.id == currentChannel }?.members.map(\.id) ?? [])
            for stream in streams where !known.contains(stream.id) && here.contains(stream.publisher) {
                let name = channels.lazy.flatMap(\.members).first { $0.id == stream.publisher }?.name ?? "Someone"
                Notifier.shared.post(.stream, title: "\(name) is live", body: stream.name, route: .stream(stream.id))
            }
        case "notice":
            streamNotice = event.text
        case "sharing":
            let asked = Set(sharing.requests.map(\.id))
            for request in event.requests ?? [] where !asked.contains(request.id) {
                Notifier.shared.post(
                    .request, title: "\(request.name) wants to watch", body: "Allow them to see your screen?",
                    category: "request", details: ["client": request.id, "name": request.name]
                )
            }
            sharing = Sharing(
                active: event.active ?? false, live: event.live ?? false, detail: event.detail ?? "",
                requests: event.requests ?? [], viewers: event.viewers ?? [],
                videoFrames: event.videoFrames ?? 0
            )
            if !sharing.active { inbox.endBroadcast() }
        case "watch":
            guard let stream = event.stream, let slot = event.slot else { break }
            if event.active == true {
                let same = watching?.stream.id == stream.id && watching?.slot == slot
                let summary = same ? watching?.summary ?? "" : ""
                watching = Watch(slot: slot, stream: stream, phase: event.phase ?? "",
                                 detail: event.detail ?? "", summary: summary)
                if !same, let session {
                    streamBytes = nil
                    player.start(session: session, slot: slot)
                    send(["type": "streamVolume", "slot": slot, "percent": streamVolume])
                }
            } else if watching?.stream.id == stream.id {
                player.stop()
                watching = nil
                streamNotice = event.detail
            }
        case "streamStats":
            // How much arrived since the last reading, as a bitrate.
            var rate = ""
            if let bytes = event.bytes {
                if let last = streamBytes, bytes >= last.count {
                    let seconds = Date.now.timeIntervalSince(last.at)
                    if seconds > 0.2 {
                        rate = String(format: "%.1f Mbit/s", Double(bytes - last.count) * 8 / seconds / 1_000_000)
                    }
                }
                streamBytes = (bytes, .now)
            }
            let details = [
                (event.codec ?? "").replacingOccurrences(of: "video/", with: ""),
                event.width.flatMap { w in event.height.map { "\(w)×\($0)" } } ?? "",
                event.fps.map { String(format: "%.0f fps", $0) } ?? "",
                rate,
                event.decoder ?? "",
                event.path ?? "",
            ].filter { !$0.isEmpty }
            watching?.summary = details.prefix(4).joined(separator: " · ")
            watching?.details = details
        case "stopped":
            inbox.close()
            sharing = Sharing()
            player.stop()
            watching = nil
            if let session {
                self.session = nil
                flexspeak_disconnect(session)
            }
            // A connection that was up and dropped is made again; one the server turned away,
            // or that never came up at first, is not.
            let dropped = event.error != nil && refusal == nil && lastConnection != nil
                && (phase == .connected || reconnecting)
            if dropped {
                if !reconnecting {
                    // The tree is already empty by now, so this is the last channel it showed.
                    rejoin = lastChannel
                    Notifier.shared.post(.connection, title: "Connection lost", body: "Flexspeak is reconnecting.")
                }
                reconnecting = true
                phase = .connecting
                attempts += 1
                let wait = min(30, [2, 4, 8, 15][min(attempts - 1, 3)] * (attempts > 4 ? 2 : 1))
                status = "Connection lost. Reconnecting…"
                retry?.cancel()
                retry = Task { [weak self] in
                    try? await Task.sleep(for: .seconds(wait))
                    guard !Task.isCancelled else { return }
                    await self?.open()
                }
            } else {
                failure = refusal ?? event.error
                reconnecting = false
                lastConnection = nil
                phase = .idle
                status = ""
            }
            refusal = nil
            chat = []
            peers = []
            unread = [:]
            openChat = nil
            channels = []
            currentChannel = nil
            talking = []
            streams = []
            streamers = []
            activity = []
            ping = nil
            health = .unknown
            routes.deactivate()
        default:
            break
        }
        ChannelActivity.shared.sync(with: self)
    }
}
