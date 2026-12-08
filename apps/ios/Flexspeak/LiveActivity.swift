import ActivityKit
import Foundation

/// Settings › Live Activity: what shows on the Lock Screen and in the Dynamic Island while
/// connected.
enum LiveActivityChoice: String, CaseIterable, Identifiable {
    case off, channel

    var id: String { rawValue }
    var title: String {
        switch self {
        case .off: "Off"
        case .channel: "Connected channel"
        }
    }

    static var current: LiveActivityChoice {
        get { UserDefaults.standard.string(forKey: "liveActivity").flatMap(LiveActivityChoice.init) ?? .channel }
        set { UserDefaults.standard.set(newValue.rawValue, forKey: "liveActivity") }
    }
}

/// Keeps the channel's Live Activity in step with the connection: started on connecting, ended
/// on disconnecting, and updated when the channel, its people, who talks or your own mute
/// changes. The system limits how often an activity may change, so changes are gathered.
@MainActor
final class ChannelActivity {
    static let shared = ChannelActivity()

    private var activity: Activity<ChannelActivityAttributes>?
    private var shown: ChannelActivityAttributes.ContentState?
    private var wanted: ChannelActivityAttributes.ContentState?
    private var lastUpdate = Date.distantPast
    private var pending: Task<Void, Never>?
    /// The least time between two updates.
    private let pace: TimeInterval = 1

    private init() {}

    /// Ends what an earlier run of the app left on the Lock Screen.
    func clearLeftovers() {
        for stale in Activity<ChannelActivityAttributes>.activities {
            Task { await stale.end(nil, dismissalPolicy: .immediate) }
        }
    }

    func sync(with voice: Voice) {
        guard LiveActivityChoice.current == .channel, voice.phase == .connected,
              let channel = voice.channels.first(where: { $0.id == voice.currentChannel }) else {
            end()
            return
        }
        let heard = channel.members.filter { voice.talking.contains($0.id) }.map(\.name)
        let state = ChannelActivityAttributes.ContentState(
            channel: channel.name, people: channel.members.count, talking: Array(heard.prefix(3)),
            muted: voice.muted, deafened: voice.deafened
        )
        guard let activity else {
            guard ActivityAuthorizationInfo().areActivitiesEnabled else { return }
            self.activity = try? Activity.request(
                attributes: ChannelActivityAttributes(server: voice.server),
                content: ActivityContent(state: state, staleDate: nil)
            )
            shown = state
            lastUpdate = .now
            return
        }
        guard state != shown else { return }
        wanted = state
        guard pending == nil else { return }
        let wait = max(0, pace - Date.now.timeIntervalSince(lastUpdate))
        pending = Task { [weak self] in
            try? await Task.sleep(for: .seconds(wait))
            guard let self, let state = self.wanted else { return }
            self.pending = nil
            self.shown = state
            self.lastUpdate = .now
            await activity.update(ActivityContent(state: state, staleDate: nil))
        }
    }

    func end() {
        pending?.cancel()
        pending = nil
        wanted = nil
        shown = nil
        guard let activity else { return }
        self.activity = nil
        Task { await activity.end(nil, dismissalPolicy: .immediate) }
    }
}
