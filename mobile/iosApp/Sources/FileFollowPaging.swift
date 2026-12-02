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
