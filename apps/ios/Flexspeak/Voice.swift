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
    var waitMs: Double?
    var silent: Int?
    var lingering: Bool?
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

/// One session's way back to the app. A session takes a moment to end, and what it still says
/// by then must not be taken for the next one's: its last word would end that one too.
private final class Line: @unchecked Sendable {
    let voice: Voice
    let number: Int

    init(voice: Voice, number: Int) {
        self.voice = voice
        self.number = number
    }
}

private let deliver: FlexspeakCallback = { json, context in
    guard let json, let context else { return }
    let data = Data(bytes: json, count: strlen(json))
    let line = Unmanaged<Line>.fromOpaque(context).takeUnretainedValue()
    DispatchQueue.main.async { line.voice.receive(data, from: line) }
}

/// A connection that dropped while the session gets it back by itself, as on desktop: the tree
/// stays, dimmed, under a word on why and when it is tried next.
struct Outage: Equatable {
    var cause: String
    var nextTry: Date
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
    /// What the warning is about, so only that getting better takes it away.
    private var warningSource: String?
    /// The connection dropped and is coming back; nil while it is up.
    var outage: Outage?
    /// How long the server has answered nothing, in seconds. It counts as lost after 30.
    var silentSeconds = 0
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
    /// The connection ended and is being made afresh, which the session could not do itself.
    var reconnecting = false
    /// The sheet a preview scene opens on (see Scenes.swift).
    var openingSheet: String?
    /// Why the server turned the connection away, in plain words, until it has stopped.
    private var refusal: String?
    /// What the running connection was made with, to make it again when it drops.
    private(set) var lastConnection: Destination?
    /// The channel still to be reached: a shortcut's, or the one to go back to after a drop.
    private var bound: (channel: Int, name: String, password: String)?
    private var boundWait: Task<Void, Never>?
    /// Where to go once the running session has ended.
    private var next: Destination?
    private var lastChannel: Int?
    /// The channel passwords that were given, by channel, to come back with.
    private var channelPasswords: [Int: String] = [:]
    private var retry: Task<Void, Never>?
    private var attempts = 0
    /// Tries made while the server still held an earlier connection of ours.
    private var lingers = 0
    /// Which session is the running one; an earlier one's last events are not for the screen.
    private var number = 0
    private let network = NetworkPath()
    private var networkCheck: Task<Void, Never>?
    /// When the app last came to the front or the network changed. A drop found right after is
    /// from before that, and trying again at once is worth it.
    private var refreshed = Date.distantPast
    /// Whose stream was on screen when the connection dropped, to watch it again.
    private var rewatch: (uid: String, until: Date)?
    /// Whose stream ended last by itself, and when: a drop ends it just before it says so.
    private var lost: (uid: String, at: Date)?

    /// For what runs outside the screens: a shortcut that connects.
    private(set) static weak var current: Voice?

    var unreadTotal: Int { unread.values.reduce(0, +) }
    var ownName: String { channels.lazy.flatMap(\.members).first { $0.isSelf }?.name ?? "" }

    private var session: OpaquePointer?
    @ObservationIgnored private var observers: [NSObjectProtocol] = []

    init() {
        Voice.current = self
        routes.restart = { [weak self] in self?.send(["type": "restartAudio"]) }
        network.changed = { [weak self] in self?.networkChanged() }
        // The Live Activity's two buttons (see Activity/ChannelActivity.swift).
        let center = NotificationCenter.default
        observers = [
            // Swiped away while connected in the background.
            center.addObserver(forName: UIApplication.willTerminateNotification, object: nil, queue: .main) { _ in
                flexspeak_leave_all()
            },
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

    func connect(to destination: Destination) async {
        guard phase == .idle else { return }
        attempts = 0
        lingers = 0
        lastChannel = nil
        rewatch = nil
        channelPasswords = [:]
        lastConnection = destination
        if let channel = destination.channel {
            if !destination.channelPassword.isEmpty { channelPasswords[channel] = destination.channelPassword }
            head(for: channel, name: destination.channelName)
        } else {
            head(for: nil)
        }
        await open()
    }

    /// Goes to a saved channel from wherever the app is: joins it on the server you are on,
    /// or leaves that server for the other one.
    func go(to destination: Destination) {
        failure = nil
        if phase == .connected, session != nil {
            if outage == nil, let here = lastConnection, Places.same(here.address, destination.address),
               let channel = destination.channel {
                if !destination.channelPassword.isEmpty { channelPasswords[channel] = destination.channelPassword }
                head(for: channel, name: destination.channelName)
                arrive()
                return
            }
            // It connects once this session has said its last.
            next = destination
            disconnect()
            return
        }
        if phase != .idle { cancelReconnect() }
        phase = .idle
        Task { await connect(to: destination) }
    }

    /// Notes the channel to end up in. One that never shows up in the tree is given up on.
    private func head(for channel: Int?, name: String = "") {
        boundWait?.cancel()
        bound = channel.map { ($0, name, channelPasswords[$0] ?? "") }
    }

    /// Joins the channel being headed for, once the tree shows it and you are not in it yet.
    /// The server puts you there on connecting when it can, so this is for when it could not.
    private func arrive() {
        guard let wanted = bound, let currentChannel else { return }
        guard let channel = channels.first(where: { $0.id == wanted.channel }) else {
            // The tree arrives in pieces.
            guard boundWait == nil || boundWait?.isCancelled == true else { return }
            boundWait = Task { [weak self] in
                try? await Task.sleep(for: .seconds(6))
                guard !Task.isCancelled, let self, self.bound?.channel == wanted.channel else { return }
                self.boundWait = nil
                self.bound = nil
                let name = wanted.name.isEmpty ? "The channel" : "“\(wanted.name)”"
                self.warn("\(name) is no longer on this server.", source: "Join")
            }
            return
        }
        head(for: nil)
        boundWait = nil
        guard channel.id != currentChannel else { return }
        if channel.hasPassword, wanted.password.isEmpty {
            channelNeedingPassword = channel.id
        } else {
            join(channel, password: wanted.password)
        }
    }

    /// Asks for a new connection now, rather than waiting for the next try or for the old one
    /// to be given up on.
    func tryNow() {
        guard phase == .connected, session != nil else { return }
        outage?.nextTry = .now
        send(["type": "reconnect"])
    }

    /// The app came to the front: whatever went wrong behind it is put right now.
    func cameForward() {
        refreshed = .now
        guard session != nil else { return }
        routes.recover()
        if outage != nil { tryNow() } else { checkNetwork() }
    }

    /// Another network took over, or there is one again.
    private func networkChanged() {
        refreshed = .now
        if reconnecting, session == nil {
            retry?.cancel()
            retry = Task { [weak self] in await self?.open() }
        } else if outage != nil {
            tryNow()
        } else {
            checkNetwork()
        }
    }

    /// Gives the connection a few seconds to show it still works, and makes a new one if it
    /// doesn't. The old way may well live on, as Wi-Fi does while cellular comes and goes.
    private func checkNetwork() {
        guard phase == .connected else { return }
        networkCheck?.cancel()
        networkCheck = Task { [weak self] in
            for _ in 0..<6 {
                try? await Task.sleep(for: .seconds(1))
                guard !Task.isCancelled, let self, self.phase == .connected, self.outage == nil else { return }
                if self.silentSeconds >= 3, self.network.online {
                    self.tryNow()
                    return
                }
            }
        }
    }

    private func warn(_ text: String?, source: String) {
        warning = text
        warningSource = source
    }

    /// Stops connecting, or trying to get a dropped connection back.
    func cancelReconnect() {
        retry?.cancel()
        retry = nil
        reconnecting = false
        lastConnection = nil
        next = nil
        // What this session still has to say is about a connection nobody waits for.
        number += 1
        if let session {
            player.stop()
            self.session = nil
            flexspeak_disconnect(session)
        }
        clear()
        phase = .idle
        status = ""
    }

    private func open() async {
        guard let destination = lastConnection else { return }
        number += 1
        let mine = number
        phase = .connecting
        failure = nil
        let quiet = reconnecting || lingers > 0
        if !quiet { status = "Waiting for microphone access…" }
        let allowed = await AVAudioApplication.requestRecordPermission()
        // Cancelled, or sent elsewhere, while the phone was asking.
        guard mine == number else { return }
        guard allowed else {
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
        if !quiet { status = "Connecting…" }
        // Straight into the channel: nobody hears you pass through the server's default one.
        let channel = UInt64(clamping: bound?.channel ?? 0)
        let channelPassword = bound?.password ?? ""
        // Let go of when the session has said its last (`stopped`).
        let line = UInt(bitPattern: Unmanaged.passRetained(Line(voice: self, number: mine)).toOpaque())
        let opened: UInt? = await Task.detached {
            let pointer = flexspeak_connect(
                destination.address, destination.nickname, destination.password,
                channel, channelPassword, deliver, UnsafeMutableRawPointer(bitPattern: line)
            )
            return pointer.map { UInt(bitPattern: $0) }
        }.value
        guard let made = opened.flatMap({ OpaquePointer(bitPattern: $0) }) else { return }
        // Cancelled while it was being made, or over already.
        guard mine == number, phase != .idle, lastConnection != nil else {
            flexspeak_disconnect(made)
            return
        }
        session = made
    }

    func disconnect() {
        lastConnection = nil
        head(for: nil)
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
        if !password.isEmpty { channelPasswords[channel.id] = password }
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

    /// Saves the way to a channel on this server, for Shortcuts and the Connect screen.
    func save(_ channel: Channel) -> Place? {
        guard var destination = lastConnection else { return nil }
        destination.channel = channel.id
        destination.channelName = channel.name
        destination.channelPassword = channelPasswords[channel.id] ?? ""
        let place = Places.shared.save(destination, server: server)
        if place == nil { warn("The phone's Keychain didn't keep this channel. Try again.", source: "Places") }
        return place
    }

    /// Sends a text message. False when it can't go: the person has left the server, or the
    /// connection is away.
    @discardableResult
    func say(_ text: String, to scope: ChatScope) -> Bool {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, outage == nil else { return false }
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

    /// Someone's identity, which outlives a reconnect; their number doesn't.
    private func uid(of client: Int) -> String? {
        channels.lazy.flatMap(\.members).first { $0.id == client }?.uid.flatMap { $0.isEmpty ? nil : $0 }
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

    fileprivate func receive(_ data: Data, from line: Line) {
        guard let event = try? JSONDecoder().decode(Wire.self, from: data) else { return }
        // Nothing comes after it.
        if event.type == "stopped" { Unmanaged.passUnretained(line).release() }
        guard line.number == number else {
            // The phone's audio is given back once nobody uses it.
            if event.type == "stopped", phase == .idle { routes.deactivate() }
            return
        }
        switch event.type {
        case "status":
            if !reconnecting, lingers == 0 { status = event.text ?? "" }
        case "connected":
            audioDescription = event.text ?? ""
            // A new session starts muted. A connection the session brought back by itself keeps
            // the microphone as it was, and so must the buttons, or they show muted while it talks.
            if phase != .connected {
                muted = true
                deafened = false
            }
            phase = .connected
            silentSeconds = 0
            // The session goes back to its channel by itself, but knows only the password it
            // first connected with.
            if outage != nil, let lastChannel {
                head(for: lastChannel, name: channels.first { $0.id == lastChannel }?.name ?? "")
            }
            if reconnecting || outage != nil {
                reconnecting = false
                outage = nil
                warning = nil
                Notifier.shared.post(.connection, title: "Reconnected", body: "You're back on the server.")
            }
            attempts = 0
            lingers = 0
            if !inbox.open() {
                warn("Screen sharing is unavailable: the local link to the broadcast extension can't be opened.", source: "Broadcast")
            }
        case "reconnecting":
            // Before a first connection there is nothing to come back to.
            guard phase == .connected else { break }
            let first = outage == nil
            outage = Outage(cause: event.text ?? "", nextTry: .now.addingTimeInterval((event.waitMs ?? 0) / 1000))
            guard first else { break }
            networkCheck?.cancel()
            if let lost, Date.now.timeIntervalSince(lost.at) < 2 {
                // The stream itself may have to be started again by whoever shares it.
                rewatch = (lost.uid, .now.addingTimeInterval(120))
                streamNotice = nil
            }
            talking = []
            streamers = []
            transmitting = false
            level = 0
            silentSeconds = 0
            ping = nil
            lossIn = nil
            lossOut = nil
            health = .unknown
            Notifier.shared.post(.connection, title: "Connection lost", body: "Flexspeak is reconnecting.")
            if network.online, Date.now.timeIntervalSince(refreshed) < 8 { tryNow() }
        case "state":
            server = event.server ?? ""
            serverVersion = event.serverVersion ?? ""
            channels = event.channels ?? []
            currentChannel = event.current
            if let current = event.current { lastChannel = current }
            arrive()
            canTalk = event.canTalk ?? false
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
            silentSeconds = event.silent ?? 0
        case "streamers":
            streamers = Set(event.ids ?? [])
        case "refused":
            refusal = event.text
        case "warning":
            warn(event.text, source: event.source ?? "")
        case "recovered":
            if warningSource == event.source { warning = nil }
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
            // Back on the stream that was on screen when the connection dropped.
            if let wanted = rewatch {
                if Date.now > wanted.until {
                    rewatch = nil
                } else if watching == nil, let stream = streams.first(where: { uid(of: $0.publisher) == wanted.uid }) {
                    rewatch = nil
                    watch(stream)
                }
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
                lost = uid(of: stream.publisher).map { ($0, .now) }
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
            if let session {
                player.stop()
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
                    if let lastChannel { head(for: lastChannel) }
                    Notifier.shared.post(.connection, title: "Connection lost", body: "Flexspeak is reconnecting.")
                }
                reconnecting = true
                phase = .connecting
                attempts += 1
                rewatch = nil
                let wait = min(30, [2, 4, 8, 15][min(attempts - 1, 3)] * (attempts > 4 ? 2 : 1))
                status = "Connection lost. Reconnecting…"
                retry?.cancel()
                retry = Task { [weak self] in
                    try? await Task.sleep(for: .seconds(wait))
                    guard !Task.isCancelled else { return }
                    await self?.open()
                }
            } else if event.lingering == true, lastConnection != nil, next == nil, lingers < 12 {
                // An earlier connection of ours the server hasn't given up on, which takes it
                // half a minute.
                lingers += 1
                phase = .connecting
                status = "The server still has your last connection. Trying again…"
                retry?.cancel()
                retry = Task { [weak self] in
                    try? await Task.sleep(for: .seconds(5))
                    guard !Task.isCancelled else { return }
                    await self?.open()
                }
            } else {
                // "Check its spelling" is no help to a phone without a network.
                failure = event.error != nil && !network.online
                    ? "The phone has no internet connection. Try again once it does."
                    : refusal ?? event.error
                reconnecting = false
                lastConnection = nil
                phase = .idle
                status = ""
            }
            refusal = nil
            clear()
            routes.deactivate()
            if let next {
                self.next = nil
                failure = nil
                Task { await connect(to: next) }
            }
        default:
            break
        }
        ChannelActivity.shared.sync(with: self)
    }

    /// Forgets what the ended session showed.
    private func clear() {
        inbox.close()
        sharing = Sharing()
        watching = nil
        outage = nil
        networkCheck?.cancel()
        silentSeconds = 0
        warning = nil
        streamNotice = nil
        channelNeedingPassword = nil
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
        ChannelActivity.shared.sync(with: self)
    }
}
