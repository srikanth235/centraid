import Foundation
import UIKit

/// What the phone says of itself for the chat's model plan: network, free space and memory. It is
/// pushed to Rust when it changes, never polled by Rust.
@MainActor
final class ChatDeviceFacts {
    struct Override: Sendable {
        var network: ChatDeviceWatcher.Network?
        var freeBytes: UInt64?
        var memoryBytes: UInt64?
        /// Withhold the facts, so Chat stays on "Checking this phone".
        var hold = false
        /// How many notifications the phone says it can hold (`NotifyLaunched.pending_cap`).
        var pendingCap: UInt32?
    }

    /// `CENTRAID_DEBUG_FACTS="network=cellular,free=200000000,memory=2000000000"` (any subset;
    /// `hold=1` withholds the facts and `cap=3` lowers the notification cap) in a DEBUG launch
    /// environment, so the model-lifecycle and Notify boards can be reached on a simulator. A
    /// release build compiles an empty override and reads no environment.
    nonisolated static let debugOverride: Override = {
        #if DEBUG
        parse(ProcessInfo.processInfo.environment["CENTRAID_DEBUG_FACTS"] ?? "")
        #else
        Override()
        #endif
    }()

    nonisolated static func parse(_ text: String) -> Override {
        var result = Override()
        for pair in text.split(separator: ",") {
            let parts = pair.split(separator: "=", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
            guard parts.count == 2 else { continue }
            switch parts[0] {
            case "network":
                switch parts[1] {
                case "wifi": result.network = .wifi
                case "cellular": result.network = .cellular
                case "offline": result.network = .offline
                default: break
                }
            case "free": result.freeBytes = UInt64(parts[1])
            case "memory": result.memoryBytes = UInt64(parts[1])
            case "hold": result.hold = parts[1] == "1"
            case "cap": result.pendingCap = UInt32(parts[1]).flatMap { $0 > 0 ? $0 : nil }
            default: break
            }
        }
        return result
    }

    private let send: (Centraid_Core_V1_AssistFacts) async -> Bool
    private var lastSent: Centraid_Core_V1_AssistFacts?
    private var observations: [NotificationObservation] = []

    /// `send` answers whether the core took the facts; only facts it took count as said.
    init(send: @escaping (Centraid_Core_V1_AssistFacts) async -> Bool) {
        self.send = send
        ChatModelStore.prepareDirectory()
        observations = [
            .chatNetworkChanged,
            .chatModelFilesChanged,
            UIApplication.willEnterForegroundNotification,
            UIApplication.didBecomeActiveNotification,
        ].map { name in
            NotificationObservation(NotificationCenter.default.addObserver(
                forName: name, object: nil, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated { self?.refresh() }
            })
        }
        observations.append(NotificationObservation(NotificationCenter.default.addObserver(
            forName: UIAccessibility.reduceMotionStatusDidChangeNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.refresh(force: true) }
        }))
        refresh()
    }

    func refresh(force: Bool = false) {
        // Facts make Rust load the model, which a launch in the background must not.
        guard !Self.debugOverride.hold, UIApplication.shared.applicationState != .background else { return }
        let facts = Self.read()
        guard force || facts != lastSent else { return }
        Task { [weak self] in
            guard let self, await self.send(facts) else { return }
            self.lastSent = facts
        }
    }

    nonisolated static func read() -> Centraid_Core_V1_AssistFacts {
        var facts = Centraid_Core_V1_AssistFacts()
        switch ChatDeviceWatcher.shared.network {
        case .wifi: facts.network = .wifi
        case .cellular: facts.network = .cellular
        case .offline: facts.network = .offline
        case .unspecified: facts.network = .unspecified
        }
        facts.freeBytes = debugOverride.freeBytes ?? freeBytes()
        facts.memoryBytes = debugOverride.memoryBytes ?? ProcessInfo.processInfo.physicalMemory
        return facts
    }

    private nonisolated static func freeBytes() -> UInt64 {
        let values = try? ChatModelStore.directory.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
        return values?.volumeAvailableCapacityForImportantUsage.map { UInt64(max(0, $0)) } ?? 0
    }
}
