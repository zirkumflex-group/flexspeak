import ActivityKit
import Foundation

/// Settings › Live Activity: what shows on the Lock Screen and in the Dynamic Island while
/// connected.
enum LiveActivityChoice: String, CaseIterable, Identifiable {
    case off, channel, caffeine

    var id: String { rawValue }
    var title: String {
        switch self {
        case .off: "Off"
        case .channel: "Connected channel"
        case .caffeine: "Caffeine"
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
            muted: voice.muted, deafened: voice.deafened, lost: voice.outage != nil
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

/// Keeps the caffeine Live Activity in step with the estimate: there while the choice is
/// Caffeine and there is caffeine to speak of, whether connected or not. It can only be started
/// with the app in front, and changes when the app hears of a new can or a minute has passed.
@MainActor
final class CaffeineActivity {
    static let shared = CaffeineActivity()

    private var activity: Activity<CaffeineActivityAttributes>?
    private var shown: CaffeineActivityAttributes.ContentState?

    private init() {}

    func clearLeftovers() {
        for stale in Activity<CaffeineActivityAttributes>.activities {
            Task { await stale.end(nil, dismissalPolicy: .immediate) }
        }
    }

    func sync(with monster: Monster) {
        let curve = monster.caffeine
        guard LiveActivityChoice.current == .caffeine, monster.signedIn, curve.mg >= 1 else {
            end()
            return
        }
        let date = { (seconds: Int?) in seconds.map { Date(timeIntervalSince1970: TimeInterval($0)) } }
        let state = CaffeineActivityAttributes.ContentState(
            mg: Int(curve.mg.rounded()), asOf: date(curve.now) ?? .now,
            sleepAt: date(curve.sleepAt), lowAt: date(curve.lowAt), cansToday: curve.today
        )
        // The figure counts as old after a quarter of an hour without the app.
        let content = ActivityContent(state: state, staleDate: state.asOf.addingTimeInterval(15 * 60))
        guard let activity else {
            guard ActivityAuthorizationInfo().areActivitiesEnabled else { return }
            self.activity = try? Activity.request(
                attributes: CaffeineActivityAttributes(sleepMg: curve.sleepMg), content: content
            )
            shown = state
            return
        }
        guard state != shown else { return }
        shown = state
        Task { await activity.update(content) }
    }

    func end() {
        shown = nil
        guard let activity else { return }
        self.activity = nil
        Task { await activity.end(nil, dismissalPolicy: .immediate) }
    }
}
