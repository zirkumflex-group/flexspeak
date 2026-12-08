import ActivityKit
import SwiftUI
import WidgetKit

@main
struct FlexspeakActivityBundle: WidgetBundle {
    var body: some Widget {
        ChannelLiveActivity()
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
        if state.talking.isEmpty {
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
