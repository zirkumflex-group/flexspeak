import ActivityKit
import SwiftUI
import WidgetKit

@main
struct FlexspeakActivityBundle: WidgetBundle {
    var body: some Widget {
        ChannelLiveActivity()
        CaffeineLiveActivity()
    }
}

/// The Flexspeak dark palette's colours. An activity sits on the system's own dark surface in
/// every theme, so it does not follow the app's.
private enum Ink {
    static let canvas = Color(red: 0x14 / 255, green: 0x16 / 255, blue: 0x1C / 255)
    static let accent = Color(red: 0x8E / 255, green: 0xA8 / 255, blue: 0xFF / 255)
    static let good = Color(red: 0x6F / 255, green: 0xDC / 255, blue: 0x9A / 255)
    static let poor = Color(red: 0xFF / 255, green: 0x6B / 255, blue: 0x63 / 255)
    static let muted = Color(red: 0xA6 / 255, green: 0xA9 / 255, blue: 0xB7 / 255)
}

struct ChannelLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: ChannelActivityAttributes.self) { context in
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(context.attributes.server)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(Ink.muted)
                    Text(context.state.channel)
                        .font(.headline)
                        .foregroundStyle(.white)
                        .lineLimit(1)
                    Heard(state: context.state).font(.caption)
                }
                Spacer(minLength: 8)
                Controls(state: context.state)
            }
            .padding(16)
            .activityBackgroundTint(Ink.canvas.opacity(0.85))
            .activitySystemActionForegroundColor(.white)
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(context.attributes.server).font(.caption2).foregroundStyle(Ink.muted)
                        Text(context.state.channel).font(.headline).lineLimit(1)
                    }
                    .padding(.leading, 10)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    Controls(state: context.state).padding(.trailing, 6)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    Heard(state: context.state)
                        .font(.caption)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.leading, 10)
                }
            } compactLeading: {
                Image(systemName: context.state.talking.isEmpty ? "speaker.wave.2" : "waveform")
                    .foregroundStyle(context.state.talking.isEmpty ? Ink.accent : Ink.good)
            } compactTrailing: {
                Image(systemName: context.state.deafened ? "speaker.slash.fill"
                    : context.state.muted ? "mic.slash.fill" : "mic.fill")
                    .foregroundStyle(context.state.muted || context.state.deafened ? Ink.poor : .white)
            } minimal: {
                Image(systemName: context.state.talking.isEmpty ? "speaker.wave.2" : "waveform")
                    .foregroundStyle(context.state.talking.isEmpty ? Ink.accent : Ink.good)
            }
        }
    }
}

/// Who is heard right now, or how many are in the channel while it is quiet.
private struct Heard: View {
    let state: ChannelActivityAttributes.ContentState

    var body: some View {
        if state.lost {
            Text("Connection lost. Reconnecting…").foregroundStyle(Ink.muted)
        } else if state.talking.isEmpty {
            Text(state.people == 1 ? "Only you here" : "\(state.people) people")
                .foregroundStyle(Ink.muted)
        } else {
            HStack(spacing: 5) {
                Circle().fill(Ink.good).frame(width: 7, height: 7)
                Text(state.talking.joined(separator: ", "))
                    .foregroundStyle(.white)
                    .lineLimit(1)
            }
        }
    }
}

/// Mute and deafen, pressed without opening the app.
private struct Controls: View {
    let state: ChannelActivityAttributes.ContentState

    var body: some View {
        HStack(spacing: 8) {
            Button(intent: ToggleMuteIntent()) {
                Image(systemName: state.muted ? "mic.slash.fill" : "mic.fill")
                    .frame(width: 22, height: 22)
            }
            .tint(state.muted ? Ink.poor : .white.opacity(0.22))
            .accessibilityLabel(state.muted ? "Unmute" : "Mute")
            Button(intent: ToggleDeafenIntent()) {
                Image(systemName: state.deafened ? "speaker.slash.fill" : "headphones")
                    .frame(width: 22, height: 22)
            }
            .tint(state.deafened ? Ink.poor : .white.opacity(0.22))
            .accessibilityLabel(state.deafened ? "Undeafen" : "Deafen")
        }
        .buttonStyle(.borderedProminent)
        .buttonBorderShape(.circle)
        .foregroundStyle(.white)
    }
}

/// The caffeine estimate: the level, and a countdown to sleep-ready that runs by itself.
struct CaffeineLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: CaffeineActivityAttributes.self) { context in
            HStack(spacing: 14) {
                Level(state: context.state, stale: context.isStale).font(.title2.weight(.semibold))
                VStack(alignment: .leading, spacing: 3) {
                    Text("Caffeine").font(.caption.weight(.semibold)).foregroundStyle(Ink.muted)
                    SleepReady(state: context.state, sleepMg: context.attributes.sleepMg)
                        .font(.subheadline)
                        .foregroundStyle(.white)
                }
                Spacer(minLength: 8)
                Cans(count: context.state.cansToday)
            }
            .padding(16)
            .activityBackgroundTint(Ink.canvas.opacity(0.85))
            .activitySystemActionForegroundColor(.white)
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    Level(state: context.state, stale: context.isStale)
                        .font(.title3.weight(.semibold))
                        .padding(.leading, 10)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    Cans(count: context.state.cansToday).padding(.trailing, 10)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    SleepReady(state: context.state, sleepMg: context.attributes.sleepMg)
                        .font(.caption)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.leading, 10)
                }
            } compactLeading: {
                Image(systemName: "bolt.fill").foregroundStyle(Ink.accent)
            } compactTrailing: {
                Text("\(context.state.mg) mg").monospacedDigit().foregroundStyle(.white)
            } minimal: {
                Image(systemName: "bolt.fill").foregroundStyle(Ink.accent)
            }
        }
    }
}

private struct Level: View {
    let state: CaffeineActivityAttributes.ContentState
    let stale: Bool

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 3) {
            Image(systemName: "bolt.fill").font(.caption).foregroundStyle(Ink.accent)
            // Old by now: the app hasn't run for a while, so it is "about".
            Text("\(stale ? "≈" : "")\(state.mg)").monospacedDigit().foregroundStyle(.white)
            Text("mg").font(.caption).foregroundStyle(Ink.muted)
        }
    }
}

/// When the estimate falls under the sleep mark, counted down by the system's clock.
private struct SleepReady: View {
    let state: CaffeineActivityAttributes.ContentState
    let sleepMg: Int

    var body: some View {
        if let at = state.sleepAt, at > state.asOf {
            HStack(spacing: 4) {
                Image(systemName: "moon.fill").foregroundStyle(Ink.muted)
                Text("Sleep-ready in")
                Text(at, style: .relative).monospacedDigit()
            }
        } else {
            Label("Sleep-ready (under \(sleepMg) mg)", systemImage: "moon.fill")
        }
    }
}

private struct Cans: View {
    let count: Int

    var body: some View {
        VStack(spacing: 0) {
            Text("\(count)").font(.headline.monospacedDigit()).foregroundStyle(.white)
            Text(count == 1 ? "can today" : "cans today").font(.caption2).foregroundStyle(Ink.muted)
        }
    }
}
