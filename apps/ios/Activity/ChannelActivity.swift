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
