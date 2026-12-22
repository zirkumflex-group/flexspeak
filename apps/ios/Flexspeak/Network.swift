import Foundation
import Network

/// The phone's way to the internet: whether there is one, and which. A connection made over
/// Wi-Fi doesn't survive a move to cellular, and would take half a minute to notice by itself.
@MainActor
final class NetworkPath {
    private(set) var online = true
    /// The way changed: another network took over, or there is one again.
    var changed: (() -> Void)?

    private let monitor = NWPathMonitor()
    /// The interface in use, by name (`en0`, `pdp_ip0`); nil until the first report and offline.
    private var interface: String?
    private var reported = false

    init() {
        monitor.pathUpdateHandler = { [weak self] path in
            let online = path.status == .satisfied
            // The first interface is the one traffic takes.
            let interface = online ? path.availableInterfaces.first?.name : nil
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.update(online: online, interface: interface) }
            }
        }
        monitor.start(queue: DispatchQueue(label: "io.zirkumflex.flexspeak.network"))
    }

    private func update(online: Bool, interface: String?) {
        let moved = reported && online && (!self.online || interface != self.interface)
        reported = true
        self.online = online
        // Kept while offline, or coming back on the same Wi-Fi would not be told from never
        // having left; `online` tells that already.
        if online { self.interface = interface }
        if moved { changed?() }
    }
}
