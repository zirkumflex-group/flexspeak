import AVFoundation
import AVKit
import Observation
import SwiftUI

/// The phone's microphones and where sound is going, kept current as devices come and go.
@MainActor
@Observable
final class AudioRoutes {
    struct Microphone: Identifiable, Equatable {
        let id: String
        let name: String
    }

    var microphones: [Microphone] = []
    var currentMicrophone: String?
    var output = ""
    var sampleRate = 0.0
    var bufferMilliseconds = 0.0
    var problem: String?
    var usesSpeaker = UserDefaults.standard.object(forKey: "usesSpeaker") as? Bool ?? true

    @ObservationIgnored private var observer: NSObjectProtocol?

    init() {
        try? configure()
        refresh()
        observer = NotificationCenter.default.addObserver(
            forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.refresh() }
        }
    }

    private func configure() throws {
        var options: AVAudioSession.CategoryOptions = [.allowBluetooth]
        if usesSpeaker { options.insert(.defaultToSpeaker) }
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(.playAndRecord, mode: .voiceChat, options: options)
        try session.setPreferredSampleRate(48_000)
        try session.setPreferredIOBufferDuration(0.02)
    }

    func activate() throws {
        try configure()
        try AVAudioSession.sharedInstance().setActive(true)
        refresh()
    }

    func deactivate() {
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        refresh()
    }

    func setUsesSpeaker(_ value: Bool) {
        usesSpeaker = value
        UserDefaults.standard.set(value, forKey: "usesSpeaker")
        do {
            try configure()
            problem = nil
        } catch {
            problem = "Cannot change the output: \(error.localizedDescription)"
        }
        refresh()
    }

    func select(_ microphone: Microphone) {
        let session = AVAudioSession.sharedInstance()
        guard let port = session.availableInputs?.first(where: { $0.uid == microphone.id }) else { return }
        do {
            try session.setPreferredInput(port)
            problem = nil
        } catch {
            problem = "Cannot use \(microphone.name): \(error.localizedDescription)"
        }
        refresh()
    }

    func refresh() {
        let session = AVAudioSession.sharedInstance()
        microphones = (session.availableInputs ?? []).map { Microphone(id: $0.uid, name: $0.portName) }
        currentMicrophone = session.currentRoute.inputs.first?.uid
        output = session.currentRoute.outputs.map(\.portName).joined(separator: ", ")
        sampleRate = session.sampleRate
        bufferMilliseconds = session.ioBufferDuration * 1000
    }
}

/// Apple's picker for AirPods, Bluetooth and AirPlay outputs.
struct RoutePicker: UIViewRepresentable {
    func makeUIView(context: Context) -> AVRoutePickerView {
        let view = AVRoutePickerView()
        view.tintColor = UIColor(Palette.accent)
        view.activeTintColor = UIColor(Palette.accent)
        return view
    }

    func updateUIView(_ view: AVRoutePickerView, context: Context) {}
}

struct SettingsView: View {
    @Environment(Voice.self) private var voice
    @Environment(Monster.self) private var monster
    @Environment(\.dismiss) private var dismiss
    @State private var liveActivity = LiveActivityChoice.current

    var body: some View {
        let routes = voice.routes
        @Bindable var look = Look.shared
        NavigationStack {
            List {
                Section("Appearance") {
                    Picker("Color scheme", selection: $look.appearance) {
                        ForEach(Appearance.allCases) { Text($0.title).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    HStack(spacing: 0) {
                        ForEach(ThemeName.allCases) { theme in
                            ThemeSwatch(theme: theme, chosen: look.theme == theme) { look.theme = theme }
                        }
                    }
                    .padding(.vertical, 4)
                }
                .listRowBackground(Palette.surface)

                NotificationSettings()
                    .listRowBackground(Palette.surface)

                Section {
                    Picker("Show", selection: $liveActivity) {
                        ForEach(LiveActivityChoice.allCases) { Text($0.title).tag($0) }
                    }
                } header: {
                    Text("Live Activity")
                } footer: {
                    Text("On the Lock Screen and in the Dynamic Island: your channel with mute and deafen while you are connected, or the caffeine in you by the Monster estimate.")
                }
                .listRowBackground(Palette.surface)
                .onChange(of: liveActivity) { _, choice in
                    LiveActivityChoice.current = choice
                    ChannelActivity.shared.sync(with: voice)
                    CaffeineActivity.shared.sync(with: monster)
                }

                Section {
                    LabeledContent("Playing through", value: routes.output.isEmpty ? "—" : routes.output)
                    Picker("Without headphones", selection: Binding(
                        get: { routes.usesSpeaker },
                        set: { routes.setUsesSpeaker($0) }
                    )) {
                        Text("Speaker").tag(true)
                        Text("Earpiece").tag(false)
                    }
                    HStack {
                        Text("AirPods and Bluetooth")
                        Spacer()
                        RoutePicker().frame(width: 36, height: 36)
                    }
                } header: {
                    Text("Output")
                }
                .listRowBackground(Palette.surface)

                Section {
                    if routes.microphones.isEmpty {
                        Text("No microphones found").foregroundStyle(Palette.muted)
                    }
                    ForEach(routes.microphones) { microphone in
                        Button {
                            routes.select(microphone)
                        } label: {
                            HStack {
                                Text(microphone.name).foregroundStyle(Palette.text)
                                Spacer()
                                if microphone.id == routes.currentMicrophone {
                                    Image(systemName: "checkmark").foregroundStyle(Palette.accent)
                                }
                            }
                        }
                    }
                } header: {
                    Text("Microphone")
                }
                .listRowBackground(Palette.surface)

                if let problem = routes.problem {
                    Section { Text(problem).foregroundStyle(Palette.poor) }
                        .listRowBackground(Palette.surface)
                }

                Section("Audio details") {
                    LabeledContent("Sample rate", value: String(format: "%.0f Hz", routes.sampleRate))
                    LabeledContent("Buffer", value: String(format: "%.1f ms", routes.bufferMilliseconds))
                }
                .listRowBackground(Palette.surface)
            }
            .themedList()
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
            .onAppear { routes.refresh() }
        }
    }
}

/// One theme to choose: its accent on its own background, as the desktop's appearance cards
/// show a sample of each.
private struct ThemeSwatch: View {
    @Environment(\.colorScheme) private var scheme
    let theme: ThemeName
    let chosen: Bool
    let choose: () -> Void

    var body: some View {
        let tones = theme.tones(dark: scheme == .dark)
        Button(action: choose) {
            VStack(spacing: 6) {
                Circle()
                    .fill(Color(uiColor: UIColor(hex: tones.accent)))
                    .frame(width: 22, height: 22)
                    .frame(width: 44, height: 44)
                    .background(Color(uiColor: UIColor(hex: tones.canvas)), in: Circle())
                    .overlay(Circle().strokeBorder(chosen ? Palette.accent : Palette.hairline, lineWidth: chosen ? 2 : 1))
                Text(theme.title)
                    .font(.caption2)
                    .foregroundStyle(chosen ? Palette.text : Palette.muted)
            }
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(theme.title) theme")
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }
}

/// Settings › Notifications: permission first, then a switch for each thing that can notify.
private struct NotificationSettings: View {
    @Environment(\.openURL) private var openURL

    var body: some View {
        let notifier = Notifier.shared
        Section {
            switch notifier.access {
            case .notDetermined:
                Button("Turn On Notifications") { Task { await notifier.ask() } }
            case .denied:
                Button("Allow Notifications in Settings") {
                    if let url = URL(string: UIApplication.openNotificationSettingsURLString) { openURL(url) }
                }
            default:
                ForEach(Notifier.Kind.allCases) { kind in
                    Toggle(kind.title, isOn: Binding(
                        get: { notifier.isOn(kind) },
                        set: { notifier.set(kind, on: $0) }
                    ))
                    if kind == .channel, notifier.isOn(.channel) {
                        Toggle("Only when my name is mentioned", isOn: Binding(
                            get: { notifier.mentionsOnly },
                            set: { notifier.mentionsOnly = $0 }
                        ))
                        .padding(.leading, 16)
                    }
                }
            }
        } header: {
            Text("Notifications")
        } footer: {
            Text("Shown while Flexspeak is in the background or the phone is locked, for as long as you stay connected.")
        }
        .tint(Palette.accent)
        .task { await notifier.refresh() }
    }
}
