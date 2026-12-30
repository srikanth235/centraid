import AuthenticationServices
import Foundation
import LocalAuthentication
import Security

/// The app's half of the copy the fill extension reads (#1301). The core decides when the copy is written and
/// when it goes. This keeps the copy's key, and says it with whether the phone fills from Centraid at all.
@MainActor final class LockerFill {
    nonisolated static let change = "locker.fill"
    /// A new key is said once more; past this the phone's keychain takes none, and the next launch tries again.
    private static let mostTries = 3

    private let core: any ScreenCore
    private let folder: URL
    private let keys: LockerFillKeys
    private let phoneFills: @Sendable () async -> Bool
    private(set) var saying: Task<Void, Never>?
    private var again = false

    init(
        core: any ScreenCore, folder: URL, keys: LockerFillKeys = .phone,
        phoneFills: @escaping @Sendable () async -> Bool = LockerFill.phoneFills
    ) {
        self.core = core
        self.folder = folder
        self.keys = keys
        self.phoneFills = phoneFills
    }

    nonisolated static func phoneFills() async -> Bool {
        await ASCredentialIdentityStore.shared.state().isEnabled
    }

    /// One at a time: what changes while one is said is said once after it.
    func say() {
        guard saying == nil else {
            again = true
            return
        }
        saying = Task {
            repeat {
                again = false
                await sayNow()
            } while again
            saying = nil
        }
    }

    private func sayNow() async {
        let fills = await phoneFills()
        let keys = keys
        for _ in 0..<Self.mostTries {
            let key = await SecretStores.serialized { fills ? keys.current() : keys.own() }
            var copy = Centraid_Core_V1_LockerFillCopy()
            copy.key = key ?? Data()
            copy.off = !fills
            switch await tell(copy) {
            case .kept?:
                VaultFileProtection.secure(fill: folder)
                return
            case .off?:
                await SecretStores.serialized { keys.delete() }
                return
            case .newKey?:
                guard await SecretStores.serialized({ keys.mint() }) else { return }
            default:
                return
            }
        }
    }

    private func tell(_ copy: Centraid_Core_V1_LockerFillCopy) async -> Centraid_Core_V1_LockerFillCopied? {
        var fill = Centraid_Core_V1_LockerFillRequest()
        fill.kind = .copy(copy)
        var request = Centraid_Core_V1_Request()
        request.kind = .lockerFill(fill)
        guard let answer = try? await core.call(request, lane: .bulk), case .lockerFill(let said)? = answer.kind
        else { return nil }
        return said.copied
    }
}

/// The key of the copy, twice in this phone's keychain and never synced. `own` is the app's alone, for writing
/// the copy with nobody asked. The one in the group shared with the extension opens only after an owner check,
/// and iOS drops it with the phone's passcode, so it is put back from `own` when it is missing.
struct LockerFillKeys: Sendable {
    var service: String
    var group: String?

    static let phone = LockerFillKeys(service: LockerFillStore.service, group: LockerFillStore.keychainGroup)
    private static let ownAccount = "app-key"

    private var ownEntry: [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: Self.ownAccount,
        ]
    }

    private var sharedEntry: [String: Any] { LockerFillStore.sharedKey(service: service, group: group) }

    func own() -> Data? {
        var query = ownEntry
        query[kSecReturnData as String] = true
        var found: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess else { return nil }
        return found as? Data
    }

    func current() -> Data? {
        guard let key = own() else { return nil }
        if !hasShared() { _ = share(key) }
        return key
    }

    /// Whether the extension could ask for the key. Asks the member for nothing.
    func hasShared() -> Bool {
        let quiet = LAContext()
        quiet.interactionNotAllowed = true
        var query = sharedEntry
        query[kSecUseAuthenticationContext as String] = quiet
        let status = SecItemCopyMatching(query as CFDictionary, nil)
        return status == errSecSuccess || status == errSecInteractionNotAllowed
    }

    /// The old key goes from both places before the new one is in either.
    func mint() -> Bool {
        guard delete() else { return false }
        var key = Data(count: 32)
        let filled = key.withUnsafeMutableBytes { SecRandomCopyBytes(kSecRandomDefault, $0.count, $0.baseAddress!) }
        guard filled == errSecSuccess else { return false }
        var entry = ownEntry
        entry[kSecValueData as String] = key
        entry[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        guard SecItemAdd(entry as CFDictionary, nil) == errSecSuccess else { return false }
        _ = share(key)
        return true
    }

    /// Fails on a phone with no passcode. The extension's page then says to set one.
    private func share(_ key: Data) -> Bool {
        guard let owner = SecAccessControlCreateWithFlags(
            nil, kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly, .userPresence, nil
        ) else { return false }
        var entry = sharedEntry
        entry[kSecValueData as String] = key
        entry[kSecAttrAccessControl as String] = owner
        return SecItemAdd(entry as CFDictionary, nil) == errSecSuccess
    }

    @discardableResult func delete() -> Bool {
        [sharedEntry, ownEntry]
            .map { SecItemDelete($0 as CFDictionary) }
            .allSatisfy { $0 == errSecSuccess || $0 == errSecItemNotFound }
    }
}
