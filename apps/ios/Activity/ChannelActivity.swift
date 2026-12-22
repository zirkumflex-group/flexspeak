import ActivityKit
import AppIntents
import Foundation

// What the app and its Live Activity extension share: the activity's contents and the two
// buttons on it. Both targets compile this file.

/// The channel you are connected to, on the Lock Screen and in the Dynamic Island.
struct ChannelActivityAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        var channel: String
        var people: Int
        /// Who is heard right now, the first few by name.
        var talking: [String]
        var muted: Bool
        var deafened: Bool
        /// The connection is away and being made again.
        var lost = false
    }

    var server: String
}

extension Notification.Name {
    static let flexspeakToggleMute = Notification.Name("io.zirkumflex.flexspeak.toggleMute")
    static let flexspeakToggleDeafen = Notification.Name("io.zirkumflex.flexspeak.toggleDeafen")
}

// A Live Activity's buttons run in the app, which is connected in the background, so they only
// have to tell it what was pressed.

struct ToggleMuteIntent: LiveActivityIntent {
    static var title: LocalizedStringResource = "Mute or Unmute"
    static var description = IntentDescription("Turns your microphone off or on in Flexspeak.")

    func perform() async throws -> some IntentResult {
        NotificationCenter.default.post(name: .flexspeakToggleMute, object: nil)
        return .result()
    }
}

struct ToggleDeafenIntent: LiveActivityIntent {
    static var title: LocalizedStringResource = "Deafen or Undeafen"
    static var description = IntentDescription("Turns Flexspeak's sound off or on.")

    func perform() async throws -> some IntentResult {
        NotificationCenter.default.post(name: .flexspeakToggleDeafen, object: nil)
        return .result()
    }
}

/// The caffeine in you, by the Monster estimate. The curve is known ahead, so the activity is
/// given the moments it reaches and counts down to them by itself; the figure for now is only
/// as fresh as the app's last update, and says so once it is old.
struct CaffeineActivityAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        /// Milligrams at `asOf`.
        var mg: Int
        var asOf: Date
        /// When it falls under the sleep mark; nil once it is there.
        var sleepAt: Date?
        /// When it falls under the level the low notice goes by, if that is on.
        var lowAt: Date?
        var cansToday: Int
    }

    var sleepMg: Int
}
