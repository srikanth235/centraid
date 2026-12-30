#if canImport(UIKit)
import Foundation

/// Excludes the vault shelf root and every `centraid-vault-*` directory from
/// iCloud/Finder backup (`isExcludedFromBackup = true`) and applies
/// `.completeUntilFirstUserAuthentication` (required so background uploads and
/// capture keep working while the phone is locked).
///
/// Bounded work: never walks individual blob files inside `vault.bytes/`
/// (which may hold 90,000+ files); APFS directory protection inheritance and
/// QA1719 directory exclusion cover descendants while we mark immediate vault
/// entries, `vault.bytes/` shard directories (<= 256), and `vault.staging/`
/// entries.
enum VaultFileProtection {
    static let dataProtection = FileProtectionType.completeUntilFirstUserAuthentication
    static let vaultDirectoryPrefix = "centraid-vault-"

    static func secure(directory: String) {
        let fm = FileManager.default
        let root = URL(fileURLWithPath: directory, isDirectory: true)
        exclude(root)

        guard let items = try? fm.contentsOfDirectory(
            at: root,
            includingPropertiesForKeys: [.isDirectoryKey],
            options: []
        ) else { return }

        for item in items {
            exclude(item)
            if isDirectory(item), item.lastPathComponent.hasPrefix(vaultDirectoryPrefix) {
                secureVaultDirectory(item, fileManager: fm)
            }
        }
    }

    /// The sealed copy the fill extension reads, in the folder both share.
    static func secure(fill folder: URL) {
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        exclude(folder)
        let items = try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
        items?.forEach(exclude)
    }

    private static func secureVaultDirectory(_ vaultRoot: URL, fileManager fm: FileManager) {
        if let children = try? fm.contentsOfDirectory(
            at: vaultRoot,
            includingPropertiesForKeys: [.isDirectoryKey],
            options: []
        ) {
            for child in children {
                exclude(child)
            }
        }

        let bytesRoot = vaultRoot.appendingPathComponent("vault.bytes", isDirectory: true)
        if let shards = try? fm.contentsOfDirectory(
            at: bytesRoot,
            includingPropertiesForKeys: [.isDirectoryKey],
            options: []
        ) {
            for shard in shards where isDirectory(shard) {
                exclude(shard)
            }
        }

        let stagingRoot = vaultRoot.appendingPathComponent("vault.staging", isDirectory: true)
        if let staged = try? fm.contentsOfDirectory(
            at: stagingRoot,
            includingPropertiesForKeys: nil,
            options: []
        ) {
            for entry in staged {
                exclude(entry)
            }
        }
    }

    private static func isDirectory(_ url: URL) -> Bool {
        (try? url.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true
    }

    private static func exclude(_ url: URL) {
        var item = url
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        do {
            try item.setResourceValues(values)
        } catch {
            NSLog("centraid: could not exclude %@ from backup: %@", url.path, "\(error)")
        }
        do {
            try FileManager.default.setAttributes(
                [.protectionKey: dataProtection],
                ofItemAtPath: url.path
            )
        } catch {
            NSLog("centraid: could not set data protection on %@: %@", url.path, "\(error)")
        }
    }
}
#endif
