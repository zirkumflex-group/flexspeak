import Foundation

// Preview scenes, as the desktop app has them (`--scene` there too): a screen filled with made-up
// people, with no connection behind it, so every state can be looked at and photographed in
// the simulator without joining a real server. Debug builds only.
//
//   --scene server | talking | sharing | watch | chat | statistics | settings | share | lost | unstable
//   --scene monster     the Monster page, on the server `--backend http://…` names
//   --theme flexspeak | grove | ocean | ember | iris     --appearance system | light | dark

extension Voice {
    /// A collection server to use in place of the one the build was made for (`--backend`, debug
    /// builds only): a local one for testing. Empty keeps the built-in one.
    static var testBackend: String {
        #if DEBUG
        let arguments = ProcessInfo.processInfo.arguments
        if let index = arguments.firstIndex(of: "--backend"), arguments.indices.contains(index + 1) {
            return arguments[index + 1]
        }
        #endif
        return ""
    }

    /// The app's state at launch: empty, or a preview scene when a debug build is asked for one.
    static func launched() -> Voice {
        let voice = Voice()
        #if DEBUG
        let arguments = ProcessInfo.processInfo.arguments
        func value(_ flag: String) -> String? {
            arguments.firstIndex(of: flag).flatMap { arguments.indices.contains($0 + 1) ? arguments[$0 + 1] : nil }
        }
        if let theme = value("--theme").flatMap(ThemeName.init) { Look.shared.theme = theme }
        if let appearance = value("--appearance").flatMap(Appearance.init) { Look.shared.appearance = appearance }
        // The Monster page has no made-up state: it opens on whatever `--backend` holds.
        if value("--scene") == "monster" {
            voice.openingSheet = "monster"
        } else if let scene = value("--scene") {
            voice.show(scene: scene)
        }
        #endif
        return voice
    }

    #if DEBUG
    private func show(scene: String) {
        func person(_ id: Int, _ name: String, you: Bool = false, muted: Bool = false,
                    deaf: Bool = false, off: Bool = false) -> Member {
            Member(id: id, name: name, isSelf: you, micMuted: muted, micDeactivated: off,
                   soundMuted: deaf, canPoke: true, canMove: true)
        }
        server = "Zirkumflex"
        serverVersion = "6.0.0-beta12"
        audioDescription = "iPhone Microphone → Speaker · 48 kHz"
        channels = [
            Channel(id: 1, name: "Lobby", depth: 0, hasPassword: false, canJoin: true, members: [
                person(1, "Jan", you: true, muted: scene != "talking"),
                person(2, "Mara"),
                person(3, "Theo", muted: true),
                person(4, "Noor", deaf: true),
            ]),
            Channel(id: 2, name: "Raid night", depth: 1, hasPassword: false, canJoin: true, members: [
                person(5, "Ines"),
                person(6, "Kofi", off: true),
            ]),
            Channel(id: 3, name: "Focus room", depth: 0, hasPassword: true, canJoin: true, members: []),
            Channel(id: 4, name: "Officers", depth: 0, hasPassword: false, canJoin: false, members: []),
            Channel(id: 5, name: "AFK", depth: 0, hasPassword: false, canJoin: true, members: []),
        ]
        currentChannel = 1
        canTalk = true
        talking = [2]
        streamers = [2]
        streams = [StreamInfo(id: "demo", publisher: 2, name: "Mara's screen", viewers: 2, hasAudio: true)]
        muted = scene != "talking"
        level = scene == "talking" ? 0.35 : 0
        if scene == "talking" { talking = [1, 2] }
        ping = 31
        pingDeviation = 4
        lossIn = 0.3
        lossOut = 0.1
        health = .good
        upload = 5_200
        download = 11_400
        uploaded = 1_840_000
        downloaded = 6_120_000
        sentPackets = 4_210
        receivedPackets = 18_932
        callbackFrames = 512
        activity = ["Mara connected", "Theo joined your channel", "Ines joined Raid night"]
        if scene == "lost" {
            outage = Outage(cause: "The server shut down", nextTry: .now.addingTimeInterval(14))
            talking = []
            streams = []
            streamers = []
            ping = nil
            lossIn = nil
            health = .unknown
        }
        if scene == "unstable" {
            silentSeconds = 9
            health = .fair
        }
        if scene == "sharing" {
            sharing = Sharing(
                active: true, live: true, detail: "",
                requests: [ShareRequest(id: 5, name: "Ines")],
                viewers: [ShareViewer(id: 2, name: "Mara", ready: true), ShareViewer(id: 3, name: "Theo", ready: true)],
                videoFrames: 900
            )
            warning = "Playback was interrupted for a moment."
        }
        if scene == "chat" {
            let say = { (from: String, text: String, own: Bool) in
                ChatLine(scope: .channel, own: own, from: from, text: text, at: .now)
            }
            chat = [
                say("Mara", "Raid starts at nine, who's in?", false),
                say("Theo", "Me, after dinner. Notes are at https://example.com/raid", false),
                say("Jan", "Count me in", true),
                ChatLine(scope: .direct("mara"), own: false, from: "Mara", text: "Got a minute?", at: .now),
                ChatLine(scope: .direct("theo"), own: false, from: "Theo", text: "Wake up", at: .now, poke: true),
            ]
            peers = [ChatPeer(key: "mara", name: "Mara"), ChatPeer(key: "theo", name: "Theo")]
            unread = [.direct("mara"): 1, .server: 2]
        }
        if ["statistics", "settings", "share", "chat"].contains(scene) { openingSheet = scene }
        if scene == "watch" {
            watching = Watch(slot: 0, stream: streams[0], phase: "Receiving", detail: "",
                             summary: "VP8 · 1920×1080 · 30 fps · Direct")
        }
        phase = .connected
    }
    #endif
}
