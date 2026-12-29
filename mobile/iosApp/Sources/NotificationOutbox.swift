import Foundation

struct NotificationOutboxStore: Sendable {
    static let supportedVersion = 1

    struct Envelope: Codable, Equatable, Sendable {
        let v: Int
        var items: [NotificationOutbox.Press]

        init(items: [NotificationOutbox.Press]) {
            self.v = NotificationOutboxStore.supportedVersion
            self.items = items
        }
    }

    let fileURL: URL

    init(fileURL: URL) {
        self.fileURL = fileURL
    }

    func read() -> [NotificationOutbox.Press]? {
        do {
            let data = try Data(contentsOf: fileURL)
            let envelope = try JSONDecoder().decode(Envelope.self, from: data)
            guard envelope.v == Self.supportedVersion else { return nil }
            return envelope.items
        } catch let error as CocoaError where error.code == .fileReadNoSuchFile || error.code == .fileNoSuchFile {
            return []
        } catch {
            return nil
        }
    }

    @discardableResult
    func write(_ presses: [NotificationOutbox.Press]) -> Bool {
        var url = fileURL
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        guard let data = try? encoder.encode(Envelope(items: presses)) else { return false }
        do {
            try FileManager.default.createDirectory(
                at: url.deletingLastPathComponent(),
                withIntermediateDirectories: true
            )
            try data.write(to: url, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        } catch {
            return false
        }
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? url.setResourceValues(values)
        return true
    }
}

enum NotificationOutbox {
    static let maximumPending = 256
    static let retentionMilliseconds: Int64 = 30 * 24 * 60 * 60 * 1000

    struct Press: Codable, Equatable, Sendable {
        var pressID: String
        var action: String
        var notificationID: String
        var verb: Int
        var entityID: String = ""
        var reminderID: String = ""
        var snooze: String = ""
        var atMs: Int64 = 0
        var key: String = ""
        var ownerVaultId: String = ""

        enum CodingKeys: String, CodingKey {
            case pressID = "id"
            case action
            case notificationID = "notification_id"
            case verb
            case entityID = "entity"
            case reminderID = "reminder_id"
            case snooze
            case atMs = "at"
            case key
            case ownerVaultId = "owner_vault_id"
        }

        init(
            pressID: String,
            action: String? = nil,
            notificationID: String,
            verb: Int,
            entityID: String = "",
            reminderID: String = "",
            snooze: String = "",
            atMs: Int64 = 0,
            key: String = "",
            ownerVaultId: String = ""
        ) {
            self.pressID = pressID
            self.action = action ?? Self.actionName(for: verb)
            self.notificationID = notificationID
            self.verb = verb
            self.entityID = entityID
            self.reminderID = reminderID
            self.snooze = snooze
            self.atMs = atMs
            self.key = key.isEmpty ? pressID : key
            self.ownerVaultId = ownerVaultId
        }

        func proto() -> Centraid_Core_V1_NotifyPress? {
            guard let protoVerb = Centraid_Core_V1_NotificationVerb(rawValue: verb) else { return nil }
            var press = Centraid_Core_V1_NotifyPress()
            press.id = pressID
            press.verb = protoVerb
            press.entityID = entityID
            press.reminderID = reminderID
            press.snooze = snooze
            press.atMs = atMs
            press.key = key.isEmpty ? pressID : key
            press.ownerVaultID = ownerVaultId
            return press
        }

        static func actionName(for verb: Int) -> String {
            switch Centraid_Core_V1_NotificationVerb(rawValue: verb) {
            case .done: return "done"
            case .snooze: return "snooze"
            case .open: return "open"
            case .tomorrow: return "tomorrow"
            case .undo: return "undo"
            case .skip: return "skip"
            default: return String(verb)
            }
        }

    }

    private static let io = BlockingIO("notification-outbox")

    private static var defaultStore: NotificationOutboxStore? {
        guard let base = try? FileManager.default.url(
            for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true
        ) else { return nil }
        return NotificationOutboxStore(fileURL: base.appendingPathComponent("notification-outbox.json"))
    }

    @discardableResult
    static func add(
        notificationID: String,
        verb: Int,
        entityID: String = "",
        reminderID: String = "",
        snooze: String = "",
        ownerVaultId: String = "",
        atMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000),
        store: NotificationOutboxStore? = nil
    ) async -> Press? {
        let id = UUID().uuidString
        let press = Press(
            pressID: id,
            notificationID: notificationID,
            verb: verb,
            entityID: entityID,
            reminderID: reminderID,
            snooze: snooze,
            atMs: atMs,
            key: id,
            ownerVaultId: ownerVaultId
        )
        let saved = await transaction(in: store, nowMs: atMs) { $0.append(press) }
        return saved?.contains(press) == true ? press : nil
    }

    static func remove(_ pressID: String, store: NotificationOutboxStore? = nil) async {
        _ = await transaction(in: store) { $0.removeAll { $0.pressID == pressID } }
    }

    static func pending(
        store: NotificationOutboxStore? = nil,
        nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000)
    ) async -> [Press]? {
        await transaction(in: store, nowMs: nowMs) { _ in }
    }

    private static func transaction(
        in store: NotificationOutboxStore?,
        nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000),
        _ change: @Sendable (inout [Press]) -> Void
    ) async -> [Press]? {
        await io.run {
            guard let resolved = store ?? defaultStore, let stored = resolved.read() else { return nil }
            var presses = stored
            change(&presses)
            let result = bounded(presses, nowMs: nowMs)
            guard result == stored || resolved.write(result) else { return nil }
            return result
        }
    }

    private static func bounded(_ presses: [Press], nowMs: Int64) -> [Press] {
        let fresh = presses.filter { press in
            guard press.atMs > 0 else { return false }
            if nowMs > press.atMs, nowMs - press.atMs > retentionMilliseconds {
                return false
            }
            return true
        }
        guard fresh.count > maximumPending else { return fresh }
        return Array(fresh.sorted {
            if $0.atMs != $1.atMs { return $0.atMs < $1.atMs }
            return $0.pressID < $1.pressID
        }.suffix(maximumPending))
    }
}
