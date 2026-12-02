import Foundation
import Network

extension Notification.Name {
    static let chatNetworkChanged = Notification.Name("centraid.chat.networkChanged")
}

/// The network the phone is on, which the downloader reads to hold a transfer to Wi-Fi and the
/// device facts report to Rust.
final class ChatDeviceWatcher: @unchecked Sendable {
    static let shared = ChatDeviceWatcher()

    enum Network { case unspecified, offline, cellular, wifi }

    private let monitor = NWPathMonitor()
    private let lock = NSLock()
    private var current: Network = .unspecified

    private init() {
        monitor.pathUpdateHandler = { [weak self] path in
            let kind: Network
            if path.status != .satisfied {
                kind = .offline
            } else if path.usesInterfaceType(.cellular) || path.isExpensive {
                kind = .cellular
            } else {
                kind = .wifi
            }
            self?.lock.lock()
            self?.current = kind
            self?.lock.unlock()
            DispatchQueue.main.async { NotificationCenter.default.post(name: .chatNetworkChanged, object: nil) }
        }
        monitor.start(queue: DispatchQueue(label: "dev.centraid.chat.network"))
    }

    var network: Network {
        // The DEBUG network override must reach the downloader too, or Rust would draw
        // "Waiting for Wi-Fi" while the transfer runs on the real Wi-Fi.
        if let forced = ChatDeviceFacts.debugOverride.network { return forced }
        lock.lock()
        defer { lock.unlock() }
        return current
    }
}
