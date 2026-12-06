import CryptoKit
import Foundation

struct FileFollowCursor: Codable, Equatable, Sendable {
    static let prefix = "iosfiles1:"
    static let maxEncodedBytes = 4096
    static let deferredLimit = 32
    static let deferredBytesLimit = 4096

    var version = 1
    var afterExternalID = ""
    var fingerprint = ""
    var deferredExternalIDs: [String] = []

    static func decode(_ token: String) -> FileFollowCursor? {
        guard token.hasPrefix(prefix) else {
            return token.isEmpty ? FileFollowCursor() : FileFollowCursor(afterExternalID: token)
        }
        var payload = String(token.dropFirst(prefix.count))
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        while payload.count % 4 != 0 { payload.append("=") }
        guard let data = Data(base64Encoded: payload),
              let value = try? JSONDecoder().decode(FileFollowCursor.self, from: data),
              value.version == 1,
              value.deferredExternalIDs.count <= deferredLimit,
              value.deferredExternalIDs.allSatisfy({ !$0.isEmpty && $0.utf8.count <= 1024 }),
              value.deferredExternalIDs.reduce(0, { $0 + $1.utf8.count }) <= deferredBytesLimit
        else { return nil }
        return value
    }

    var encoded: String? {
        guard deferredExternalIDs.count <= Self.deferredLimit,
              deferredExternalIDs.allSatisfy({ !$0.isEmpty && $0.utf8.count <= 1024 }),
              deferredExternalIDs.reduce(0, { $0 + $1.utf8.count }) <= Self.deferredBytesLimit,
              let data = try? JSONEncoder.sorted.encode(self) else { return nil }
        let token = Self.prefix + data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
        return token.utf8.count <= Self.maxEncodedBytes ? token : nil
    }

    mutating func deferItem(_ externalID: String) -> Bool {
        guard !externalID.isEmpty, externalID.utf8.count <= 1024 else { return false }
        let alreadyDeferred = deferredExternalIDs.contains(externalID)
        if !deferredExternalIDs.contains(externalID) {
            guard deferredExternalIDs.count < Self.deferredLimit else { return false }
            deferredExternalIDs.append(externalID)
            deferredExternalIDs.sort()
        }
        guard encoded != nil else {
            if !alreadyDeferred {
                deferredExternalIDs.removeAll { $0 == externalID }
            }
            return false
        }
        return true
    }

    mutating func resolve(_ externalID: String) {
        deferredExternalIDs.removeAll { $0 == externalID }
    }
}

struct FileFollowEntry: Codable, Equatable, Sendable {
    let externalID: String
    let path: String
    let title: String
    let mediaType: String
    let size: Int64?
    let modified: String
    let folderPath: String
    let fileCreatedAt: String?
    let tags: [String]

    init(
        externalID: String,
        path: String,
        title: String,
        mediaType: String,
        size: Int64?,
        modified: String,
        folderPath: String = "",
        fileCreatedAt: String? = nil,
        tags: [String] = []
    ) {
        self.externalID = externalID
        self.path = path
        self.title = title
        self.mediaType = mediaType
        self.size = size
        self.modified = modified
        self.folderPath = folderPath
        self.fileCreatedAt = fileCreatedAt
        self.tags = tags
    }
}

enum FileFollowMime {
    static let unknown = "application/octet-stream"
    private static let neverInline: Set<String> = ["text/html", "application/xhtml+xml", "image/svg+xml"]
    private static let sniffedBinary: Set<String> = ["application/pdf", "image/png", "image/jpeg", "image/webp", "image/gif"]

    static func resolve(at url: URL, declared: String) -> String {
        let trimmed = declared.trimmingCharacters(in: .whitespacesAndNewlines)
        let base = baseMediaType(trimmed)
        guard let handle = try? FileHandle(forReadingFrom: url) else {
            return base.isEmpty ? unknown : trimmed
        }
        defer { try? handle.close() }
        let prefix = (try? handle.read(upToCount: 4096)) ?? Data()
        return resolve(prefix: prefix, declared: trimmed)
    }

    static func resolve(prefix: Data, declared: String) -> String {
        let trimmed = declared.trimmingCharacters(in: .whitespacesAndNewlines)
        let base = baseMediaType(trimmed)
        guard let sniffed = sniff(prefix: prefix) else {
            return base.isEmpty ? unknown : trimmed
        }
        if base.isEmpty || base == unknown { return sniffed }
        if neverInline.contains(sniffed), sniffed != base { return sniffed }
        if sniffedBinary.contains(sniffed), sniffed != base { return sniffed }
        if sniffed == "application/zip",
           !base.hasPrefix("application/vnd.openxmlformats-officedocument."),
           base != "application/zip" {
            return sniffed
        }
        return trimmed
    }

    static func sniff(prefix: Data) -> String? {
        let bytes = Array(prefix.prefix(4096))
        guard !bytes.isEmpty else { return nil }
        if bytes.starts(with: [0x25, 0x50, 0x44, 0x46, 0x2D]) { return "application/pdf" }
        if bytes.starts(with: [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) { return "image/png" }
        if bytes.starts(with: [0xFF, 0xD8, 0xFF]) { return "image/jpeg" }
        if bytes.count >= 12,
           Array(bytes[0..<4]) == [0x52, 0x49, 0x46, 0x46],
           Array(bytes[8..<12]) == [0x57, 0x45, 0x42, 0x50] {
            return "image/webp"
        }
        if bytes.starts(with: [0x47, 0x49, 0x46, 0x38, 0x37, 0x61])
            || bytes.starts(with: [0x47, 0x49, 0x46, 0x38, 0x39, 0x61]) {
            return "image/gif"
        }
        if bytes.starts(with: [0x50, 0x4B, 0x03, 0x04]) { return "application/zip" }
        if let text = String(bytes: bytes, encoding: .utf8) {
            let lowered = text.drop(while: \.isWhitespace).lowercased()
            if lowered.hasPrefix("<svg") || (lowered.hasPrefix("<?xml") && lowered.contains("<svg")) {
                return "image/svg+xml"
            }
            if lowered.hasPrefix("<!doctype html") || lowered.hasPrefix("<html") || lowered.hasPrefix("<script") {
                return "text/html"
            }
            let printable = bytes.allSatisfy { $0 == 0x0A || $0 == 0x0D || $0 == 0x09 || ($0 >= 0x20 && $0 != 0x7F) }
            if printable { return "text/plain" }
        }
        return nil
    }

    private static func baseMediaType(_ mediaType: String) -> String {
        mediaType.split(separator: ";", maxSplits: 1).first?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased() ?? ""
    }
}

struct FileFollowWalk: Sendable {
    let ref: String
    let label: String
    let rootPath: String
    let entries: [FileFollowEntry]
    let fingerprint: String
    let complete: Bool

    static func fingerprint(_ entries: [FileFollowEntry]) -> String? {
        let encoder = JSONEncoder.sorted
        guard let data = try? encoder.encode(entries) else { return nil }
        return SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }
}

extension JSONEncoder {
    fileprivate static var sorted: JSONEncoder {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        return encoder
    }
}

enum FileFollowPaging {
    static let perFileLimit = UInt64(448 * 1024 * 1024)
    static let pageLimit = UInt64(448 * 1024 * 1024)
    static let recordLimit = 64

    static func nextTotal(current: UInt64, adding size: UInt64) -> UInt64? {
        guard size <= perFileLimit else { return nil }
        let (next, overflow) = current.addingReportingOverflow(size)
        return !overflow && next <= pageLimit ? next : nil
    }
}
