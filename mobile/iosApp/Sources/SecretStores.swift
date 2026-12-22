import Foundation
import Security

// THE SHELL'S TWO SECRET STORES (#1135, lane H2): the performer of the generic
// `SecretBatch` and `SyncedSecretsProbe` effects. The shell keeps bytes; Rust
// decides what to keep and where (`crates/screens/src/custody/secrets.rs`).
//
// * DEVICE: `kSecClassGenericPassword`, service `centraid.v1.`, account
//   `centraid.v1.<key>`, `AfterFirstUnlockThisDeviceOnly`, local to this device.
//   A store that cannot be read is set aside for the next service, never deleted
//   (`SecretGenerations`).
// * SYNCED: service `centraid.v1.synced.`, account `<key>`, `kSecAttrSynchronizable`
//   true, `AfterFirstUnlock` WITHOUT `ThisDeviceOnly` (the two go together; a
//   synchronizable item with a device-only accessibility is refused): the seed
//   and the seeds of vaults on their own words.
//
enum SecretStores {
    private static let queue = DispatchQueue(label: "dev.centraid.keychain")

    static func serialized<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { continuation in
            queue.async { continuation.resume(returning: work()) }
        }
    }

    private static let devicePrefix = "centraid.v1."
    private static let syncedService = "centraid.v1.synced."
    private static let probeKey = "availability-probe"

    /// Run `batch` in order, one answer per op.
    static func run(
        _ batch: Centraid_Core_V1_SecretBatch, generations: SecretGenerations = .app
    ) -> Centraid_Core_V1_SecretBatched {
        var done = Centraid_Core_V1_SecretBatched()
        done.answers = batch.ops.map { perform($0, generations) }
        return done
    }

    /// Whether a synchronizable item round-trips right now (iCloud Keychain on).
    /// The Keychain will not answer "is iCloud Keychain on" directly; whether an
    /// item round-trips is the same question asked the only way iOS answers it.
    static func probe() -> Centraid_Core_V1_SyncedSecretsStatus {
        let value = Data("probe".utf8)
        let stored = write(.synced, key: probeKey, value: value)
        let readBack = stored ? read(.synced, key: probeKey) : nil
        _ = delete(.synced, key: probeKey)
        var status = Centraid_Core_V1_SyncedSecretsStatus()
        status.synchronizing = readBack == value
        // True on iOS: an iCloud Keychain item comes back whenever the member
        // signs in, not only during a setup wizard.
        status.restoresAfterSetup = true
        return status
    }

    private enum Store: Equatable { case device(service: String), synced }

    private static func perform(
        _ op: Centraid_Core_V1_SecretOp, _ generations: SecretGenerations
    ) -> Centraid_Core_V1_SecretAnswer {
        var answer = Centraid_Core_V1_SecretAnswer()
        if op.op == .setAside {
            answer.ok = op.store == .device && setAside(generations)
            return answer
        }
        guard op.op == .list || !op.key.allSatisfy(\.isWhitespace) else { return answer }
        let store: Store
        switch op.store {
        case .device:
            guard let service = generations.service() else { return answer }
            store = .device(service: service)
        case .synced: store = .synced
        default: return answer
        }
        switch op.op {
        case .get:
            answer = readAnswer(store, key: op.key)
        case .set:
            if op.value.isEmpty {
                answer.ok = delete(store, key: op.key)
            } else {
                answer.ok = write(store, key: op.key, value: op.value)
                // A SYNCHRONISED SET MUST READ BACK: ok only when the value is there.
                if answer.ok, store == .synced { answer.ok = read(store, key: op.key) == op.value }
            }
        case .delete:
            answer.ok = delete(store, key: op.key)
        case .list:
            return list(store, prefix: op.key)
        default:
            break
        }
        return answer
    }

    private static func setAside(_ generations: SecretGenerations) -> Bool {
        let reads = { (service: String) in list(.device(service: service), prefix: "").ok }
        if let service = generations.service(), reads(service) {
            return true
        }
        return generations.advance(if: reads)
    }

    private static func service(_ store: Store) -> String {
        switch store {
        case .device(let service): service
        case .synced: syncedService
        }
    }

    private static func account(_ store: Store, key: String) -> String {
        store == .synced ? key : devicePrefix + key
    }

    private static func query(_ store: Store, key: String?) -> [String: Any] {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service(store),
        ]
        if let key { query[kSecAttrAccount as String] = account(store, key: key) }
        // THE ONE ATTRIBUTE THE SYNCED STORE EXISTS FOR.
        if store == .synced { query[kSecAttrSynchronizable as String] = kCFBooleanTrue }
        return query
    }

    private static func read(_ store: Store, key: String) -> Data? {
        let answer = readAnswer(store, key: key)
        return answer.ok && answer.found ? answer.value : nil
    }

    private static func readAnswer(_ store: Store, key: String) -> Centraid_Core_V1_SecretAnswer {
        var request = query(store, key: key)
        request[kSecReturnData as String] = kCFBooleanTrue
        request[kSecMatchLimit as String] = kSecMatchLimitOne
        var found: CFTypeRef?
        let status = SecItemCopyMatching(request as CFDictionary, &found)
        return answerForRead(status: status, data: found as? Data)
    }

    private static func validValue(_ data: Data) -> Bool {
        !data.isEmpty && String(data: data, encoding: .utf8) != nil
    }

    static func answerForRead(status: OSStatus, data: Data?) -> Centraid_Core_V1_SecretAnswer {
        var answer = Centraid_Core_V1_SecretAnswer()
        if status == errSecItemNotFound {
            answer.ok = true
        } else if status == errSecSuccess, let data, validValue(data) {
            answer.ok = true
            answer.found = true
            answer.value = data
        }
        return answer
    }

    private static func write(_ store: Store, key: String, value: Data) -> Bool {
        guard validValue(value) else { return false }
        let access = store == .synced ? kSecAttrAccessibleAfterFirstUnlock : kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        return upsert(query(store, key: key), value: value, access: access) == errSecSuccess
    }

    static func upsert(
        _ query: [String: Any], value: Data, access: CFString,
        update: (CFDictionary, CFDictionary) -> OSStatus = { SecItemUpdate($0, $1) },
        add: (CFDictionary) -> OSStatus = { SecItemAdd($0, nil) }
    ) -> OSStatus {
        let changes = [kSecValueData as String: value]
        let status = update(query as CFDictionary, changes as CFDictionary)
        guard status == errSecItemNotFound else { return status }
        var item = query
        item[kSecValueData as String] = value
        item[kSecAttrAccessible as String] = access
        return add(item as CFDictionary)
    }

    private static func delete(_ store: Store, key: String) -> Bool {
        let status = SecItemDelete(query(store, key: key) as CFDictionary)
        return status == errSecSuccess || status == errSecItemNotFound
    }

    private static func list(_ store: Store, prefix: String) -> Centraid_Core_V1_SecretAnswer {
        var request = query(store, key: nil)
        request[kSecReturnAttributes as String] = kCFBooleanTrue
        request[kSecReturnData as String] = kCFBooleanTrue
        request[kSecMatchLimit as String] = kSecMatchLimitAll
        var found: CFTypeRef?
        let status = SecItemCopyMatching(request as CFDictionary, &found)
        return answerForList(status: status, items: found as? [[String: Any]],
                             strip: store == .synced ? "" : devicePrefix, prefix: prefix)
    }

    static func answerForList(
        status: OSStatus, items: [[String: Any]]?, strip: String, prefix: String
    ) -> Centraid_Core_V1_SecretAnswer {
        var answer = Centraid_Core_V1_SecretAnswer()
        if status == errSecItemNotFound {
            answer.ok = true
            return answer
        }
        guard status == errSecSuccess, let items else { return answer }
        var entries = [Centraid_Core_V1_SecretEntry]()
        for item in items {
            guard let account = item[kSecAttrAccount as String] as? String,
                  account.hasPrefix(strip) else { return answer }
            let key = String(account.dropFirst(strip.count))
            guard key.hasPrefix(prefix) else { continue }
            guard !key.allSatisfy(\.isWhitespace), let value = item[kSecValueData as String] as? Data,
                  validValue(value) else { return answer }
            var entry = Centraid_Core_V1_SecretEntry()
            entry.key = key
            entry.value = value
            entries.append(entry)
        }
        answer.ok = true
        answer.entries = entries
        return answer
    }
}
