import Foundation
import LocalAuthentication
import Security

/// What the app and its fill extension share (#1301): the folder of the sealed copy, and the entry that holds
/// the copy's key. The key stays in this phone's keychain, and iOS gives it only to the owner: the entry
/// needs a passcode on the phone, and goes when the passcode does.
enum LockerFillStore {
    static let appGroup = "group.org.centraid"
    static let service = "org.centraid.locker-fill"
    static let account = "copy-key"

    static var folder: URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: appGroup)?
            .appendingPathComponent("locker-fill", isDirectory: true)
    }

    /// The one keychain group both hold, with this build's team in front.
    static var keychainGroup: String? {
        Bundle.main.object(forInfoDictionaryKey: "CentraidLockerFillKeychainGroup") as? String
    }

    static func sharedKey(service: String = service, group: String? = keychainGroup) -> [String: Any] {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        if let group { query[kSecAttrAccessGroup as String] = group }
        return query
    }

    /// The copy's key, for the owner `context` just checked.
    static func key(knowing context: LAContext) -> Data? {
        var query = sharedKey()
        query[kSecReturnData as String] = true
        query[kSecUseAuthenticationContext as String] = context
        var found: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess else { return nil }
        return found as? Data
    }
}
