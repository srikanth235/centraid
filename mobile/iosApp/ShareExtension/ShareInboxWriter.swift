import Foundation

struct ShareInboxWriter: Sendable {
    static let appGroup = "group.org.centraid"
    static let inboxFolderName = "share-inbox"
    static let manifestFileName = "manifest.json"
    static let payloadFileName = "payload"
    static let supportedVersion = 1
    static let abandonedStagingAge: TimeInterval = 24 * 60 * 60
    static let maxFileBytes: Int64 = 512 * 1024 * 1024
    static let maxTextBytes: Int = 1024 * 1024

    enum ItemKind: String, Codable, Equatable, Sendable {
        case file
        case text
        case url
    }

    struct Manifest: Codable, Equatable, Sendable {
        let v: Int
        let type: ItemKind
        let utiOrMime: String
        let name: String
        let fromApp: String
        let receivedAt: Int64

        enum CodingKeys: String, CodingKey {
            case v
            case type
            case utiOrMime = "uti_or_mime"
            case name
            case fromApp = "from_app"
            case receivedAt = "received_at"
        }

        init(
            type: ItemKind,
            utiOrMime: String,
            name: String,
            fromApp: String,
            receivedAt: Int64
        ) {
            self.v = ShareInboxWriter.supportedVersion
            self.type = type
            self.utiOrMime = utiOrMime
            self.name = name
            self.fromApp = fromApp
            self.receivedAt = receivedAt
        }
    }

    struct WrittenItem: Equatable, Sendable {
        let uuid: String
        let directory: URL
        let manifest: Manifest
        let payloadBytes: Int64
    }

    enum Failure: Error, Equatable, Sendable {
        case noContainer
        case invalidUUID
        case emptyPayload
        case payloadTooLarge
        case io(String)
    }

    let inboxDirectory: URL

    private(set) var remainingBytes: Int64
    private(set) var savedCount = 0

    init(inboxDirectory: URL, byteLimit: Int64 = ShareInboxWriter.maxFileBytes) {
        self.inboxDirectory = inboxDirectory
        self.remainingBytes = min(max(byteLimit, 0), Self.maxFileBytes)
    }

    mutating func record(_ item: WrittenItem) {
        remainingBytes -= item.payloadBytes
        savedCount += 1
    }

    static func inboxDirectoryURL(fileManager: FileManager = .default) -> URL? {
        fileManager
            .containerURL(forSecurityApplicationGroupIdentifier: appGroup)?
            .appendingPathComponent(inboxFolderName, isDirectory: true)
    }

    static func defaultWriter(fileManager: FileManager = .default) throws -> ShareInboxWriter {
        guard let directory = inboxDirectoryURL(fileManager: fileManager) else {
            throw Failure.noContainer
        }
        return ShareInboxWriter(inboxDirectory: directory)
    }

    /// A failed import stays available for the next drain. Only suppress its repeated notice,
    /// and only if we can confirm a prior receipt inside that item's own directory.
    static func firstFailure(in inbox: URL, uuid: String) -> Bool {
        guard UUID(uuidString: uuid) != nil else { return true }
        let item = inbox.appendingPathComponent(uuid, isDirectory: true)
        let manifest = item.appendingPathComponent(manifestFileName)
        let marker = item.appendingPathComponent(".reported")
        do {
            let info = try item.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
            guard info.isDirectory == true, info.isSymbolicLink != true,
                  try manifest.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile == true else { return true }
            try Data().write(to: marker, options: .withoutOverwriting)
            return true
        } catch let error as CocoaError where error.code == .fileWriteFileExists {
            return (try? marker.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) != true
        } catch {
            return true
        }
    }

    static func hasPendingItems(in directory: URL, fileManager: FileManager = .default) -> Bool {
        sweepAbandonedStaging(in: directory, fileManager: fileManager)
        guard let entries = try? fileManager.contentsOfDirectory(
            at: directory,
            includingPropertiesForKeys: [.isDirectoryKey],
            options: [.skipsHiddenFiles]
        ) else {
            return false
        }
        for entry in entries {
            let manifestURL = entry.appendingPathComponent(manifestFileName, isDirectory: false)
            if fileManager.fileExists(atPath: manifestURL.path) {
                return true
            }
        }
        return false
    }

    /// Extension termination can leave a private payload before its manifest/rename commit.
    /// A day-old staging directory cannot belong to a live extension request, so remove only
    /// those incomplete transaction directories when the app next checks the inbox.
    @discardableResult
    static func sweepAbandonedStaging(
        in directory: URL,
        now: Date = Date(),
        fileManager: FileManager = .default
    ) -> Int {
        guard let entries = try? fileManager.contentsOfDirectory(
            at: directory,
            includingPropertiesForKeys: [.isDirectoryKey, .contentModificationDateKey]
        ) else { return 0 }
        var removed = 0
        for entry in entries where entry.lastPathComponent.hasPrefix(".staging-") {
            guard let values = try? entry.resourceValues(forKeys: [.isDirectoryKey, .contentModificationDateKey]),
                  values.isDirectory == true,
                  let modified = values.contentModificationDate,
                  now.timeIntervalSince(modified) >= abandonedStagingAge else { continue }
            do {
                try fileManager.removeItem(at: entry)
                removed += 1
            } catch {
                continue
            }
        }
        return removed
    }

    @discardableResult
    func writeText(
        _ text: String,
        name: String = "",
        fromApp: String = "",
        receivedAtMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000),
        uuid: String = UUID().uuidString.lowercased()
    ) throws -> WrittenItem {
        guard let data = text.data(using: .utf8), !data.isEmpty else {
            throw Failure.emptyPayload
        }
        return try writeData(
            data,
            kind: .text,
            utiOrMime: "public.plain-text",
            name: name,
            fromApp: fromApp,
            receivedAtMs: receivedAtMs,
            uuid: uuid
        )
    }

    @discardableResult
    func writeURL(
        _ url: URL,
        name: String = "",
        fromApp: String = "",
        receivedAtMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000),
        uuid: String = UUID().uuidString.lowercased()
    ) throws -> WrittenItem {
        let string = url.absoluteString
        guard let data = string.data(using: .utf8), !data.isEmpty else {
            throw Failure.emptyPayload
        }
        return try writeData(
            data,
            kind: .url,
            utiOrMime: "public.url",
            name: name.isEmpty ? (url.host ?? string) : name,
            fromApp: fromApp,
            receivedAtMs: receivedAtMs,
            uuid: uuid
        )
    }

    @discardableResult
    func writeData(
        _ data: Data,
        kind: ItemKind,
        utiOrMime: String,
        name: String = "",
        fromApp: String = "",
        receivedAtMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000),
        uuid: String = UUID().uuidString.lowercased()
    ) throws -> WrittenItem {
        guard !data.isEmpty else { throw Failure.emptyPayload }
        let limit: Int64 = kind == .file ? Self.maxFileBytes : Int64(Self.maxTextBytes)
        guard Int64(data.count) <= min(remainingBytes, limit) else { throw Failure.payloadTooLarge }
        let manifest = Manifest(
            type: kind,
            utiOrMime: utiOrMime,
            name: name,
            fromApp: fromApp,
            receivedAt: receivedAtMs
        )
        return try commitItem(uuid: uuid, manifest: manifest) { payloadURL in
            try data.write(
                to: payloadURL,
                options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication]
            )
        }
    }

    @discardableResult
    func writeFile(
        at sourceURL: URL,
        utiOrMime: String,
        name: String = "",
        fromApp: String = "",
        receivedAtMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000),
        uuid: String = UUID().uuidString.lowercased(),
        maxBytes: Int64 = ShareInboxWriter.maxFileBytes,
        checkCancellation: () throws -> Void = { try Task.checkCancellation() }
    ) throws -> WrittenItem {
        guard maxBytes >= 0, maxBytes <= Self.maxFileBytes else {
            throw Failure.payloadTooLarge
        }
        let maxBytes = min(maxBytes, remainingBytes)
        let sourceSize = try fileSize(at: sourceURL)
        guard sourceSize <= maxBytes else {
            throw Failure.payloadTooLarge
        }
        let resolvedName = name.isEmpty ? sourceURL.lastPathComponent : name
        let manifest = Manifest(
            type: .file,
            utiOrMime: utiOrMime,
            name: resolvedName,
            fromApp: fromApp,
            receivedAt: receivedAtMs
        )
        return try commitItem(uuid: uuid, manifest: manifest, checkCancellation: checkCancellation) { payloadURL in
            let input = try FileHandle(forReadingFrom: sourceURL)
            defer { try? input.close() }
            guard FileManager.default.createFile(
                atPath: payloadURL.path,
                contents: nil,
                attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication]
            ) else { throw Failure.io("could not create shared file") }
            let output = try FileHandle(forWritingTo: payloadURL)
            defer { try? output.close() }
            var copied: Int64 = 0
            while true {
                try checkCancellation()
                guard let chunk = try autoreleasepool(invoking: { try input.read(upToCount: 1 << 20) }),
                      !chunk.isEmpty else { break }
                copied += Int64(chunk.count)
                guard copied <= maxBytes else { throw Failure.payloadTooLarge }
                try output.write(contentsOf: chunk)
            }
            guard copied == sourceSize else { throw Failure.io("shared file changed during copy") }
        }
    }

    private func fileSize(at url: URL) throws -> Int64 {
        do {
            // A provider may replace the file between attempts while reusing the same URL.
            var current = url
            current.removeCachedResourceValue(forKey: .fileSizeKey)
            if let size = try current.resourceValues(forKeys: [.fileSizeKey]).fileSize {
                return Int64(size)
            }
            let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
            guard let number = attributes[.size] as? NSNumber else {
                throw Failure.io("could not determine shared file size")
            }
            return number.int64Value
        } catch let failure as Failure {
            throw failure
        } catch {
            throw Failure.io(String(describing: error))
        }
    }

    private func commitItem(
        uuid: String,
        manifest: Manifest,
        checkCancellation: () throws -> Void = { try Task.checkCancellation() },
        writePayload: (URL) throws -> Void
    ) throws -> WrittenItem {
        try checkCancellation()
        let cleanUUID = uuid.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanUUID.isEmpty,
              !cleanUUID.contains("/"),
              !cleanUUID.contains(".."),
              !cleanUUID.hasPrefix(".")
        else {
            throw Failure.invalidUUID
        }

        let fileManager = FileManager.default
        do {
            try fileManager.createDirectory(at: inboxDirectory, withIntermediateDirectories: true)
            excludeFromBackup(inboxDirectory)

            let stagingDir = inboxDirectory.appendingPathComponent(".staging-\(cleanUUID)", isDirectory: true)
            let finalDir = inboxDirectory.appendingPathComponent(cleanUUID, isDirectory: true)
            if fileManager.fileExists(atPath: stagingDir.path) {
                try fileManager.removeItem(at: stagingDir)
            }
            try fileManager.createDirectory(at: stagingDir, withIntermediateDirectories: true)

            do {
                let payloadURL = stagingDir.appendingPathComponent(Self.payloadFileName, isDirectory: false)
                try writePayload(payloadURL)
                let payloadBytes = try fileSize(at: payloadURL)
                guard payloadBytes <= remainingBytes else { throw Failure.payloadTooLarge }
                excludeFromBackup(payloadURL)

                let encoder = JSONEncoder()
                encoder.outputFormatting = [.sortedKeys]
                let manifestData = try encoder.encode(manifest)
                let manifestURL = stagingDir.appendingPathComponent(Self.manifestFileName, isDirectory: false)
                try manifestData.write(
                    to: manifestURL,
                    options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication]
                )
                excludeFromBackup(manifestURL)
                excludeFromBackup(stagingDir)

                try checkCancellation()
                if fileManager.fileExists(atPath: finalDir.path) {
                    try fileManager.removeItem(at: finalDir)
                }
                try fileManager.moveItem(at: stagingDir, to: finalDir)
                return WrittenItem(uuid: cleanUUID, directory: finalDir, manifest: manifest, payloadBytes: payloadBytes)
            } catch {
                try? fileManager.removeItem(at: stagingDir)
                throw error
            }
        } catch let failure as Failure {
            throw failure
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            throw Failure.io(String(describing: error))
        }
    }

    private func excludeFromBackup(_ url: URL) {
        var mutable = url
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? mutable.setResourceValues(values)
    }
}
