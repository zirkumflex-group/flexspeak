import Foundation
import Observation
import SwiftUI
import UserNotifications

// What the Monster page shows, as the Rust side describes it (rust/src/collection.rs). The
// rules are the desktop's own: the flavours, the rarities, the sign-in steps and the caffeine
// estimate all come from there, so the phone never works one out differently.

struct Flavour: Decodable, Identifiable, Equatable {
    let id: String
    let name: String
    let line: String
    /// Dark base, main colour, highlight, second colour.
    let palette: [UInt32]
    let aliases: [String]
    let common: Bool
    let sugar: Int
    let kcal: Int
}

struct RarityInfo: Decodable, Identifiable, Equatable {
    let id: String
    let name: String
    let color: UInt32
}

struct Can: Decodable, Identifiable, Equatable {
    let id: Int
    let flavour: String
    let at: Int
    let rarity: String
    let seed: Int
}

/// A step of signing in, in the page's place.
struct Gate: Decodable, Equatable {
    struct Identity: Decodable, Equatable {
        let source: String
        let name: String
        let uid: String
        let linked: Bool
    }

    let step: String
    var email: String?
    var wrong: Bool?
    var triesLeft: Int?
    var resent: Bool?
    var kind: String?
    var waiting: Bool?
    /// The username step was opened from the account, not by signing in.
    var asked: Bool?
    var identities: [Identity]?
}

struct Board: Decodable, Equatable {
    var total = 0
    var flavours = 0
    var currentStreak = 0
    var longestStreak = 0
    var longestBreak = 0
    var bestDay = 0
    var litres = 0.0
    var caffeineG = 0.0
    var sugarG = 0
    var kcal = 0
    var byRarity: [Int] = []
}

/// The caffeine in you and its curve: six hours back, eighteen ahead.
struct CaffeineCurve: Decodable, Equatable {
    var now = 0
    var mg = 0.0
    var halfLife = 5.0
    var from = 0
    var step = 300
    var points: [Double] = []
    var sleepMg = 50
    var sleepAt: Int?
    var lowAt: Int?
    var today = 0
    var opened: [Int] = []
}

struct Standing: Decodable, Identifiable, Equatable {
    let user: Int
    let name: String
    let you: Bool
    let cards: Int
    let legendary: Int
    let flavours: Int
    var id: Int { user }
}

/// Someone's board, opened from the leaderboard.
struct Visit: Decodable, Equatable {
    let user: Int
    let name: String
    let loading: Bool
    var problem: String?
    var board: Board?
    var cans: [Can]?
}

private struct MonsterWire: Decodable {
    struct Account: Decodable, Equatable {
        let id: Int
        let name: String
        let needsName: Bool
    }

    struct Notice: Decodable, Equatable {
        var added: String?
        var failed: String?
    }

    let type: String
    var flavours: [Flavour]?
    var rarities: [RarityInfo]?
    var levels: [String: Int]?
    var url: String?
    var text: String?
    var online: Bool?
    var signedIn: Bool?
    var busy: Bool?
    var loading: Bool?
    var adding: Bool?
    var gate: Gate?
    var problem: String?
    var me: Account?
    var hidden: Bool?
    var notice: Notice?
    var ranking: String?
    var people: [Standing]?
    var peopleLoading: Bool?
    var peopleProblem: String?
    var board: Board?
    var caffeine: CaffeineCurve?
    var cans: [Can]?
    var opened: Int?
    var visit: Visit?
}

private let deliverMonster: FlexspeakCallback = { json, context in
    guard let json, let context else { return }
    let data = Data(bytes: json, count: strlen(json))
    let monster = Unmanaged<Monster>.fromOpaque(context).takeUnretainedValue()
    DispatchQueue.main.async { monster.receive(data) }
}

/// The Monster page's state: the collection, the account, and the caffeine estimate.
@MainActor
@Observable
final class Monster {
    /// The page is on screen.
    var showing = false
    /// Whether this build has a collection server at all.
    var online = true
    var signedIn = false
    var busy = false
    var loading = false
    var adding = false
    var gate: Gate?
    var problem: String?
    /// What others see of the account. Nobody picked it yet while `needsName`.
    var username = ""
    var needsName = false
    var hidden = false
    var addFailure: String?
    var ranking = "collection"
    var people: [Standing] = []
    var peopleLoading = false
    var peopleProblem: String?
    var board = Board()
    var caffeine = CaffeineCurve()
    /// Oldest first.
    var cans: [Can] = []
    var visit: Visit?
    var visitCans: [Can] = []
    var flavours: [Flavour] = []
    var rarities: [RarityInfo] = []
    /// The caffeine beside names in the channel tree, by a member row's uid.
    var levels: [String: Int] = [:]
    /// The passkey page to show.
    var browsing: URL?
    /// The card just added, while it is being opened.
    var revealing: Can?

    // The estimate's options, kept on this phone as the desktop keeps them on the computer.
    var besideNames = Monster.stored("caffeine.besideNames", true) {
        didSet { store(besideNames, "caffeine.besideNames") }
    }
    var lowNotice = Monster.stored("caffeine.lowNotice", true) {
        didSet { store(lowNotice, "caffeine.lowNotice") }
    }
    var lowMg = Monster.stored("caffeine.lowMg", 80) {
        didSet { store(lowMg, "caffeine.lowMg") }
    }
    var useWeight = Monster.stored("caffeine.useWeight", false) {
        didSet { store(useWeight, "caffeine.useWeight") }
    }
    var weightKg = Monster.stored("caffeine.weightKg", 70) {
        didSet { store(weightKg, "caffeine.weightKg") }
    }

    weak var voice: Voice?
    private var collection: OpaquePointer?

    private static func stored<T>(_ key: String, _ otherwise: T) -> T {
        UserDefaults.standard.object(forKey: key) as? T ?? otherwise
    }

    private func store(_ value: some Any, _ key: String) {
        UserDefaults.standard.set(value, forKey: key)
        sendSettings()
    }

    /// Starts the state. `server` stands in for the collection server this build was made for,
    /// for a test server; empty keeps it.
    func start(server: String, voice: Voice) {
        guard collection == nil else { return }
        self.voice = voice
        let context = Unmanaged.passUnretained(self).toOpaque()
        collection = server.withCString { flexspeak_collection_open($0, deliverMonster, context) }
        sendSettings()
        // The cans of a session kept from before, so the caffeine is known without the page.
        send(["type": "warm"])
    }

    func send(_ command: [String: Any]) {
        guard let collection,
              let data = try? JSONSerialization.data(withJSONObject: command),
              let json = String(data: data, encoding: .utf8) else { return }
        flexspeak_collection_command(collection, json)
    }

    func open() {
        showing = true
        send(["type": "open"])
    }

    func add(_ flavour: Flavour) {
        addFailure = nil
        send(["type": "add", "flavour": flavour.id])
    }

    func flavour(_ id: String) -> Flavour? {
        flavours.first { $0.id == id } ?? flavours.last
    }

    func rarity(_ id: String) -> RarityInfo? {
        rarities.first { $0.id == id }
    }

    /// The flavours to offer: most drunk first, then in their usual order; a search keeps the
    /// ones whose name, or another name they are sold under, holds every word.
    func offered(_ query: String) -> [(flavour: Flavour, count: Int)] {
        var counts: [String: (count: Int, last: Int)] = [:]
        for can in cans {
            let old = counts[can.flavour] ?? (0, 0)
            counts[can.flavour] = (old.count + 1, max(old.last, can.at))
        }
        let words = query.lowercased().split(separator: " ")
        let matching = flavours.enumerated().filter { _, flavour in
            let names = ([flavour.name] + flavour.aliases).map { $0.lowercased() }
            return words.allSatisfy { word in names.contains { $0.contains(word) } }
        }
        return matching
            .sorted { a, b in
                let (ca, cb) = (counts[a.element.id] ?? (0, 0), counts[b.element.id] ?? (0, 0))
                return ca != cb ? ca > cb : a.offset < b.offset
            }
            .map { ($0.element, counts[$0.element.id]?.count ?? 0) }
    }

    /// Tells the Rust side what the voice connection shows, for the caffeine beside names.
    func see(_ channels: [Channel]) {
        let members = channels.flatMap(\.members)
        send([
            "type": "members",
            "uids": members.compactMap(\.uid).filter { !$0.isEmpty },
            "own": members.first { $0.isSelf }?.uid ?? "",
        ])
    }

    private func sendSettings() {
        var settings: [String: Any] = [
            "type": "settings",
            "besideNames": besideNames,
            "nickname": UserDefaults.standard.string(forKey: "nickname") ?? "",
        ]
        if lowNotice { settings["low"] = lowMg }
        if useWeight { settings["weight"] = weightKg }
        send(settings)
    }

    fileprivate func receive(_ data: Data) {
        guard let event = try? JSONDecoder().decode(MonsterWire.self, from: data) else { return }
        switch event.type {
        case "flavours":
            flavours = event.flavours ?? []
            rarities = event.rarities ?? []
        case "levels":
            levels = event.levels ?? [:]
        case "browse":
            browsing = event.url.flatMap(URL.init)
        case "announce":
            // Your channel hears of the card, as it does from the desktop app.
            if let text = event.text, let voice, voice.phase == .connected {
                voice.say(text, to: .channel)
            }
        case "monster":
            online = event.online ?? false
            signedIn = event.signedIn ?? false
            busy = event.busy ?? false
            loading = event.loading ?? false
            adding = event.adding ?? false
            gate = event.gate
            problem = event.problem
            username = event.me?.name ?? ""
            needsName = event.me?.needsName ?? false
            hidden = event.hidden ?? false
            ranking = event.ranking ?? "collection"
            people = event.people ?? []
            peopleLoading = event.peopleLoading ?? false
            peopleProblem = event.peopleProblem
            board = event.board ?? Board()
            caffeine = event.caffeine ?? CaffeineCurve()
            if let cans = event.cans { self.cans = cans }
            if let failed = event.notice?.failed {
                addFailure = failed
                send(["type": "dismissNotice"])
            }
            // The card of the can just added opens, also when it turned up only after its answer
            // was lost and the page said that adding it failed.
            if let opened = event.opened, let can = self.cans.first(where: { $0.id == opened }) {
                revealing = can
                addFailure = nil
            }
            if let visit = event.visit {
                if self.visit?.user != visit.user { visitCans = [] }
                if let cans = visit.cans { visitCans = cans }
                self.visit = visit
            } else {
                self.visit = nil
                visitCans = []
            }
            // The passkey page has done its part.
            if gate?.step != "passkey" { browsing = nil }
            if !signedIn { levels = [:] }
            scheduleLowNotice()
            CaffeineActivity.shared.sync(with: self)
        default:
            break
        }
    }

    /// One notification for the moment the estimate falls under the low mark, set by the
    /// system's clock so it comes with the app closed too. Only on the way down, as on desktop.
    private func scheduleLowNotice() {
        let center = UNUserNotificationCenter.current()
        center.removePendingNotificationRequests(withIdentifiers: ["caffeine-low"])
        guard signedIn, lowNotice, Notifier.shared.isOn(.caffeine), let at = caffeine.lowAt else { return }
        let wait = TimeInterval(at) - Date.now.timeIntervalSince1970
        guard wait > 1 else { return }
        let content = UNMutableNotificationContent()
        content.title = "Caffeine running low"
        content.body = "You're about to drop under \(lowMg) mg."
        content.sound = .default
        content.userInfo = ["kind": Notifier.Kind.caffeine.rawValue, "monster": true]
        center.add(UNNotificationRequest(
            identifier: "caffeine-low", content: content,
            trigger: UNTimeIntervalNotificationTrigger(timeInterval: wait, repeats: false)
        ))
    }
}

extension Color {
    /// An sRGB `0xrrggbb` from the shared rules: a flavour's palette, a rarity's colour.
    init(rgb: UInt32) {
        self.init(uiColor: UIColor(hex: rgb))
    }
}
