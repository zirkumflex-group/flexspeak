import SwiftUI

struct ConnectView: View {
    @Environment(Voice.self) private var voice
    @Environment(Monster.self) private var monster
    @AppStorage("address") private var address = "ts.zirkumflex.io"
    @AppStorage("nickname") private var nickname = ""
    @State private var password = ""
    @State private var showingSettings = false
    @State private var explaining: Place?
    private let places = Places.shared

    private var ready: Bool {
        voice.phase == .idle
            && !address.trimmingCharacters(in: .whitespaces).isEmpty
            && !nickname.trimmingCharacters(in: .whitespaces).isEmpty
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                HStack {
                    Text("Flexspeak")
                        .font(.largeTitle.bold())
                        .foregroundStyle(Palette.text)
                    Spacer()
                    Button { monster.open() } label: {
                        Image(systemName: "bolt")
                            .font(.title3)
                            .frame(width: 32, height: 32)
                            .foregroundStyle(Palette.muted)
                    }
                    .glassIconButton()
                    .accessibilityLabel("Monster")
                    Button { showingSettings = true } label: {
                        Image(systemName: "gearshape")
                            .font(.title3)
                            .frame(width: 32, height: 32)
                            .foregroundStyle(Palette.muted)
                    }
                    .glassIconButton()
                    .accessibilityLabel("Settings")
                }
                .padding(.top, 32)

                VStack(spacing: 0) {
                    field("Server", text: $address, keyboard: .URL)
                    Palette.hairline.frame(height: 1).padding(.leading, 14)
                    field("Nickname", text: $nickname)
                    Palette.hairline.frame(height: 1).padding(.leading, 14)
                    HStack {
                        Text("Password").foregroundStyle(Palette.muted)
                            .frame(width: 92, alignment: .leading)
                        SecureField("Optional", text: $password)
                            .foregroundStyle(Palette.text)
                    }
                    .padding(14)
                }
                .card(padding: 0)

                Button {
                    Task {
                        await voice.connect(to: Destination(
                            address: address.trimmingCharacters(in: .whitespaces),
                            nickname: nickname.trimmingCharacters(in: .whitespaces),
                            password: password
                        ))
                    }
                } label: {
                    Group {
                        if voice.phase == .connecting {
                            ProgressView().tint(Palette.onAccent)
                        } else {
                            Text("Connect").fontWeight(.semibold)
                        }
                    }
                    .frame(maxWidth: .infinity, minHeight: 34)
                    .foregroundStyle(Palette.onAccent)
                }
                .prominentButton()
                .disabled(!ready)
                .accessibilityIdentifier("connect")

                if voice.phase == .connecting {
                    HStack {
                        Text(voice.status)
                            .font(.footnote)
                            .foregroundStyle(Palette.muted)
                        Spacer()
                        Button("Cancel") { voice.cancelReconnect() }
                            .buttonStyle(Toned())
                    }
                }
                if let failure = voice.failure {
                    Text(failure)
                        .font(.footnote)
                        .foregroundStyle(Palette.poor)
                }
                if !places.all.isEmpty { saved }
            }
            .padding(20)
            .frame(maxWidth: 520)
            .frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
        .background(Palette.canvas.ignoresSafeArea())
        .sheet(isPresented: $showingSettings) { SettingsView() }
        .sheet(item: $explaining) { ShortcutView(place: $0) }
    }

    /// The saved channels, each one tap away.
    private var saved: some View {
        VStack(alignment: .leading, spacing: 0) {
            Overline("Channels")
            VStack(spacing: 0) {
                ForEach(places.all) { place in
                    if place != places.all.first {
                        Palette.hairline.frame(height: 1).padding(.leading, 56)
                    }
                    HStack(spacing: 0) {
                        Button { voice.go(to: places.destination(place)) } label: {
                            HStack(spacing: 12) {
                                ServerTile(name: place.server)
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(place.channelName)
                                        .font(.callout.weight(.medium))
                                        .foregroundStyle(Palette.text)
                                    Text(place.server).font(.caption).foregroundStyle(Palette.muted)
                                }
                                .lineLimit(1)
                                Spacer(minLength: 0)
                            }
                            .padding(.leading, 14)
                            .frame(minHeight: 56)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Connect to \(place.channelName) on \(place.server)")
                        Menu {
                            Button("Add to Home Screen…", systemImage: "plus.app") { explaining = place }
                            Button("Remove", systemImage: "trash", role: .destructive) { places.remove(place) }
                        } label: {
                            Image(systemName: "ellipsis")
                                .foregroundStyle(Palette.muted)
                                .frame(width: 48, height: 56)
                                .contentShape(Rectangle())
                        }
                        .accessibilityLabel("Options for \(place.channelName)")
                    }
                }
            }
            .card(padding: 0)
        }
    }

    private func field(_ label: String, text: Binding<String>, keyboard: UIKeyboardType = .default) -> some View {
        HStack {
            Text(label).foregroundStyle(Palette.muted)
                .frame(width: 92, alignment: .leading)
            TextField(label, text: text)
                .keyboardType(keyboard)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .foregroundStyle(Palette.text)
                .accessibilityIdentifier(label.lowercased())
        }
        .padding(14)
    }
}
