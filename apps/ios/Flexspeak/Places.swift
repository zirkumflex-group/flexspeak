import AppIntents
import Foundation
import Observation
import Security
import SwiftUI

// A channel on a server, saved so one tap goes there: from the Connect screen, from the
// Shortcuts app, and from an icon Shortcuts puts on the Home Screen.

/// Everything needed to connect.
struct Destination: Equatable {
    var address: String
    var nickname: String
    var password = ""
    /// The channel to arrive in; nil for the one the server puts you in.
    var channel: Int?
    var channelName = ""
    var channelPassword = ""
}

/// A saved channel. Its passwords are in the Keychain, not in here.
struct Place: Codable, Identifiable, Hashable {
    let id: UUID
    var address: String
    var nickname: String
    /// The server's own name, as it called itself when this was saved.
    var server: String
    var channel: Int
    var channelName: String
}

@MainActor
@Observable
final class Places {
    static let shared = Places()

    private(set) var all: [Place] = []

    private struct Secrets: Codable, Equatable {
        var server = ""
        var channel = ""
    }

    private init() {
        if let data = UserDefaults.standard.data(forKey: "places"),
           let saved = try? JSONDecoder().decode([Place].self, from: data) {
            all = saved
        }
    }

    func place(address: String, channel: Int) -> Place? {
        all.first { $0.channel == channel && Self.same($0.address, address) }
    }

    /// Saves where `destination` leads. A channel saved before is brought up to date and keeps
    /// its identity, so icons made for it still work. Nil when the Keychain won't keep its
    /// passwords: an icon that can't connect is worse than none.
    func save(_ destination: Destination, server: String) -> Place? {
        guard let channel = destination.channel else { return nil }
        let known = place(address: destination.address, channel: channel)
        let place = Place(
            id: known?.id ?? UUID(), address: destination.address, nickname: destination.nickname,
            server: server.isEmpty ? destination.address : server,
            channel: channel, channelName: destination.channelName
        )
        guard keep(Secrets(server: destination.password, channel: destination.channelPassword), for: place.id) else {
            return nil
        }
        if let index = all.firstIndex(where: { $0.id == place.id }) {
            all[index] = place
        } else {
            all.append(place)
        }
        store()
        return place
    }

    func remove(_ place: Place) {
        all.removeAll { $0.id == place.id }
        SecItemDelete(query(place.id) as CFDictionary)
        store()
    }

    func destination(_ place: Place) -> Destination {
        let secrets = secrets(place.id)
        return Destination(
            address: place.address, nickname: place.nickname, password: secrets.server,
            channel: place.channel, channelName: place.channelName, channelPassword: secrets.channel
        )
    }

    /// Whether two addresses, as typed, are the same server.
    static func same(_ one: String, _ other: String) -> Bool {
        one.trimmingCharacters(in: .whitespaces).lowercased() == other.trimmingCharacters(in: .whitespaces).lowercased()
    }

    private func store() {
        UserDefaults.standard.set(try? JSONEncoder().encode(all), forKey: "places")
        // Shortcuts lists one entry per saved channel, and learns of changes only when told.
        FlexspeakShortcuts.updateAppShortcutParameters()
    }

    private func query(_ id: UUID) -> [CFString: Any] {
        [kSecClass: kSecClassGenericPassword, kSecAttrService: "flexspeak.places", kSecAttrAccount: id.uuidString]
    }

    private func keep(_ secrets: Secrets, for id: UUID) -> Bool {
        SecItemDelete(query(id) as CFDictionary)
        guard secrets != Secrets() else { return true }
        guard let data = try? JSONEncoder().encode(secrets) else { return false }
        var item = query(id)
        item[kSecValueData] = data
        item[kSecAttrAccessible] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        return SecItemAdd(item as CFDictionary, nil) == errSecSuccess
    }

    private func secrets(_ id: UUID) -> Secrets {
        var search = query(id)
        search[kSecReturnData] = true
        search[kSecMatchLimit] = kSecMatchLimitOne
        var result: CFTypeRef?
        guard SecItemCopyMatching(search as CFDictionary, &result) == errSecSuccess, let data = result as? Data,
              let secrets = try? JSONDecoder().decode(Secrets.self, from: data) else { return Secrets() }
        return secrets
    }
}

// MARK: - Shortcuts

/// A saved channel, as the Shortcuts app shows it.
struct PlaceEntity: AppEntity {
    static var typeDisplayRepresentation: TypeDisplayRepresentation = "Channel"
    static var defaultQuery = PlaceQuery()

    let id: UUID
    let channel: String
    let server: String

    var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: "\(channel)", subtitle: "\(server)", image: .init(systemName: "speaker.wave.2"))
    }

    init(_ place: Place) {
        id = place.id
        channel = place.channelName
        server = place.server
    }
}

struct PlaceQuery: EntityQuery {
    @MainActor
    func entities(for identifiers: [UUID]) async throws -> [PlaceEntity] {
        Places.shared.all.filter { identifiers.contains($0.id) }.map(PlaceEntity.init)
    }

    @MainActor
    func suggestedEntities() async throws -> [PlaceEntity] {
        Places.shared.all.map(PlaceEntity.init)
    }
}

/// Opens Flexspeak and goes to a saved channel, whatever it was connected to before.
struct ConnectIntent: AppIntent {
    static var title: LocalizedStringResource = "Connect to Channel"
    static var description = IntentDescription(
        "Opens Flexspeak, connects to the server and joins the channel. Save a channel in Flexspeak first: hold it in the channel list and choose Add to Shortcuts."
    )
    static var openAppWhenRun = true

    @Parameter(title: "Channel")
    var place: PlaceEntity

    static var parameterSummary: some ParameterSummary { Summary("Connect to \(\.$place)") }

    @MainActor
    func perform() async throws -> some IntentResult {
        guard let place = Places.shared.all.first(where: { $0.id == place.id }) else {
            throw $place.needsValueError("That channel is no longer saved in Flexspeak. Which one instead?")
        }
        Voice.current?.go(to: Places.shared.destination(place))
        return .result()
    }
}

/// Puts an entry for every saved channel into the Shortcuts app by itself, and into Siri.
struct FlexspeakShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: ConnectIntent(),
            phrases: [
                "Connect to \(\.$place) in \(.applicationName)",
                "Join \(\.$place) in \(.applicationName)",
            ],
            shortTitle: "Connect to Channel",
            systemImageName: "headphones"
        )
    }
}
