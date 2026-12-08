import SwiftUI
import UserNotifications

/// System notifications for what happens while Flexspeak is in the background or the phone is
/// locked. They are made on the phone: the app stays connected in the background, so nothing
/// has to come from a server. Their text is never logged.
@MainActor
@Observable
final class Notifier: NSObject, UNUserNotificationCenterDelegate {
    static let shared = Notifier()

    /// What can raise a notification; each has its own switch in Settings.
    enum Kind: String, CaseIterable, Identifiable {
        case poke, direct, channel, server, stream, request, connection, caffeine

        var id: String { rawValue }
        var title: String {
            switch self {
            case .poke: "Pokes"
            case .direct: "Private messages"
            case .channel: "Channel messages"
            case .server: "Server messages"
            case .stream: "Someone goes live in your channel"
            case .request: "Someone asks to watch your share"
            case .connection: "Connection lost and restored"
            case .caffeine: "Caffeine running low"
            }
        }
        /// Messages to everyone are quiet until asked for; what is meant for you is on.
        var onAtFirst: Bool { self != .server }
    }

    /// Whether the phone lets Flexspeak notify at all.
    var access = UNAuthorizationStatus.notDetermined
    /// Channel messages notify only when they name you.
    var mentionsOnly = UserDefaults.standard.object(forKey: "notify.mentionsOnly") as? Bool ?? true {
        didSet { UserDefaults.standard.set(mentionsOnly, forKey: "notify.mentionsOnly") }
    }
    /// The offer to turn notifications on was answered or put away.
    var offered = UserDefaults.standard.bool(forKey: "notify.offered") {
        didSet { UserDefaults.standard.set(offered, forKey: "notify.offered") }
    }
    private var switches: [Kind: Bool] = [:]
    weak var voice: Voice?
    weak var monster: Monster?

    private override init() {
        super.init()
        for kind in Kind.allCases {
            switches[kind] = UserDefaults.standard.object(forKey: "notify.\(kind.rawValue)") as? Bool ?? kind.onAtFirst
        }
    }

    /// Takes over the phone's notification centre for the app and learns where permission stands.
    func start(for voice: Voice) {
        self.voice = voice
        let center = UNUserNotificationCenter.current()
        center.delegate = self
        center.setNotificationCategories([
            UNNotificationCategory(
                identifier: "direct",
                actions: [UNTextInputNotificationAction(
                    identifier: "reply", title: "Reply", options: [],
                    textInputButtonTitle: "Send", textInputPlaceholder: "Message"
                )],
                intentIdentifiers: []
            ),
            UNNotificationCategory(
                identifier: "request",
                actions: [
                    UNNotificationAction(identifier: "allow", title: "Allow", options: []),
                    UNNotificationAction(identifier: "deny", title: "Deny", options: [.destructive]),
                ],
                intentIdentifiers: []
            ),
        ])
        Task { await refresh() }
    }

    func refresh() async {
        access = await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
    }

    /// Asks the phone for permission. Called from the offer and from Settings, never at launch.
    func ask() async {
        offered = true
        _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])
        await refresh()
    }

    func isOn(_ kind: Kind) -> Bool { switches[kind] ?? kind.onAtFirst }

    func set(_ kind: Kind, on: Bool) {
        switches[kind] = on
        UserDefaults.standard.set(on, forKey: "notify.\(kind.rawValue)")
    }

    /// A text message that isn't your own. A channel message can be held back unless it names you.
    func message(from: String, text: String, scope: ChatScope, ownName: String) {
        switch scope {
        case .direct:
            post(.direct, title: from, body: text, route: .chat(scope), category: "direct")
        case .channel:
            let named = !ownName.isEmpty && text.localizedCaseInsensitiveContains(ownName)
            if named || !mentionsOnly {
                post(.channel, title: "\(from) in your channel", body: text, route: .chat(scope))
            }
        case .server:
            post(.server, title: "\(from) to the server", body: text, route: .chat(scope))
        }
    }

    /// Shows a notification, unless the app is in front: then the screen itself shows what
    /// happened, and a banner over it would only repeat it.
    func post(
        _ kind: Kind, title: String, body: String, route: Route? = nil,
        category: String? = nil, details: [String: Any] = [:]
    ) {
        guard isOn(kind), access == .authorized || access == .provisional,
              UIApplication.shared.applicationState != .active else { return }
        let content = UNMutableNotificationContent()
        content.title = String(title.prefix(64))
        content.body = String(body.prefix(240))
        content.sound = .default
        var info = details
        info["kind"] = kind.rawValue
        switch route {
        case .chat(.channel): info["chat"] = "channel"
        case .chat(.server): info["chat"] = "server"
        case .chat(.direct(let key)):
            info["chat"] = "direct"
            info["key"] = key
            // One person's messages stack as one conversation.
            content.threadIdentifier = "direct-\(key)"
        case .stream(let id): info["stream"] = id
        case nil: break
        }
        content.userInfo = info
        if let category { content.categoryIdentifier = category }
        UNUserNotificationCenter.current().add(
            UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil)
        )
    }

    /// A notification was tapped, or one of its buttons was. The system may call this on any
    /// thread and wants its answer on the main one.
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        let info = response.notification.request.content.userInfo
        let action = response.actionIdentifier
        let typed = (response as? UNTextInputNotificationResponse)?.userText
        let chat = info["chat"] as? String
        let key = info["key"] as? String
        let stream = info["stream"] as? String
        let client = info["client"] as? Int
        let name = info["name"] as? String
        let monster = info["monster"] != nil
        DispatchQueue.main.async {
            MainActor.assumeIsolated {
                if monster {
                    Notifier.shared.monster?.open()
                    return
                }
                guard let voice = Notifier.shared.voice else { return }
                switch action {
                case "reply":
                    if let typed, let key { voice.say(typed, to: .direct(key)) }
                case "allow", "deny":
                    if let client {
                        voice.decide(ShareRequest(id: client, name: name ?? ""), allow: action == "allow")
                    }
                default:
                    switch chat {
                    case "channel": voice.route = .chat(.channel)
                    case "server": voice.route = .chat(.server)
                    case "direct": if let key { voice.route = .chat(.direct(key)) }
                    default: if let stream { voice.route = .stream(stream) }
                    }
                }
            }
            completionHandler()
        }
    }

    /// The app is in front: nothing is posted then, and nothing left over is shown. The low
    /// caffeine notice is set by the clock, so it shows wherever the app is.
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        let timed = notification.request.content.userInfo["monster"] != nil
        completionHandler(timed ? [.banner, .sound] : [])
    }
}
