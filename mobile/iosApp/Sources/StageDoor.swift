import CryptoKit
import Foundation
import SwiftProtobuf

/// THE STAGE DOOR, STREAMED (#1025 S5; #1080 ruling 6; #1135): bytes go in,
/// the core names them.
///
/// `begin` declares the media type, the length (0 when the
/// platform does not know it before the read) and where the bytes live;
/// `chunk` is numbered from zero and sized by the core's own ceiling
/// (`StageBegun.chunk_bytes`, never this shell's guess); `end` answers the
/// handle; `abort` drops the session when this shell's own read broke or its
/// task was cancelled after `begin`, so a failed stage never holds one of the
/// core's four places. A BLAKE3 is the vault's identity and no Apple API
/// computes one, so the shell never names its own bytes. A refusal ends the stage where it
/// happened. A library cursor uses `pause` between quanta, preserving its reader,
/// staging id and chunk sequence; restart proofs remain the core's decision. For an archive original, `end` returns an opaque staged receipt and
/// Rust commits it into the ZIP asynchronously. On the front core a normal
/// stage goes to the vault in front.
enum StageDoor {
    /// A finished stage, or the core's typed refusal (nil when it gave none).
    enum Outcome {
        case staged(Centraid_Core_V1_StageHandle)
        case refused(Centraid_Core_V1_Error?)
    }

    /// Where the bytes live, and what they are a rendering of.
    struct Begin {
        var mediaType: String
        var ownerVaultID = ""
        var byteSize: UInt64 = 0
        /// Hash bytes for a non-mutating witness check without retaining them in the vault,
        /// backup ledger, or blob store.
        var hashOnly = false
        /// A PhotoKit local identifier with its role suffix, for bytes the
        /// operating system's library holds: no second copy is kept.
        var osRef = ""
        var sourceKey = ""
        var versionToken = ""
        var pairedRole = ""
        var quantumBytes: UInt64 = 0
        var streamLane: UInt32 = 0
        var captureOffsetMinutes: Int?
        var captureLatitude: Double?
        var captureLongitude: Double?
        var resumeOffset: UInt64 = 0
        var resumeFirst64K = Data()
        var resumeBoundary64K = Data()
        /// A derivative: the original's content hash (64 hex) and the tier.
        var forHash = ""
        var tier = ""
        /// The BLAKE3 of these bytes; a core that already holds them answers the handle at `begin`.
        var heldHash = ""
        var exportJobID = ""
        var exportPhotoID = ""
        var exportHash = ""
    }

    /// Stream into `core`. `read` answers the next slice of at most `max`
    /// bytes, empty at the end, or throws when the source broke: a callback,
    /// so a 900 MB video never exists in memory at once.
    static func stage(
        _ core: any ScreenCore,
        _ begin: Begin,
        read: (Int) async throws -> Data
    ) async -> Outcome {
        let frame = Self.frame(begin)
        let begun: Centraid_Core_V1_StageBegun
        switch await send(core, owner: begin.ownerVaultID, .begin(frame)) {
        case let .success(.begun(answer)?): begun = answer
        case let .success(.handle(held)?) where !begin.heldHash.isEmpty: return .staged(held)
        case let .failure(refusal): return .refused(refusal.error)
        default: return .refused(nil)
        }
        guard begun.resumeOffset == 0 else {
            await abort(core, begun.stagingID, owner: begin.ownerVaultID)
            return .refused(nil)
        }
        let chunkBytes = min(max(Int(begun.chunkBytes), 1), StageCursor.sliceBytes)
        var seq: UInt64 = 0
        while true {
            let slice: Data
            do {
                try Task.checkCancellation()
                slice = try await read(chunkBytes)
                try Task.checkCancellation()
            } catch {
                await abort(core, begun.stagingID, owner: begin.ownerVaultID)
                return .refused(nil)
            }
            if slice.isEmpty { break }
            var chunk = Centraid_Core_V1_StageChunk()
            chunk.stagingID = begun.stagingID
            chunk.seq = seq
            chunk.payload = slice
            let sent = await send(core, owner: begin.ownerVaultID, .chunk(chunk))
            if Task.isCancelled {
                await abort(core, begun.stagingID, owner: begin.ownerVaultID)
                return .refused(nil)
            }
            if case let .failure(refusal) = sent {
                // The core closes a session it refused a chunk of; this covers a call that never reached it.
                await abort(core, begun.stagingID, owner: begin.ownerVaultID)
                return .refused(refusal.error)
            }
            seq += 1
        }
        do {
            try Task.checkCancellation()
        } catch {
            await abort(core, begun.stagingID, owner: begin.ownerVaultID)
            return .refused(nil)
        }
        var end = Centraid_Core_V1_StageEnd()
        end.stagingID = begun.stagingID
        let ended = await send(core, owner: begin.ownerVaultID, .end(end))
        if Task.isCancelled {
            // Screen closure also cancels its archive lease in Rust; this abort is idempotent for
            // a session which End already closed, and covers End interrupted before it arrived.
            await abort(core, begun.stagingID, owner: begin.ownerVaultID)
            return .refused(nil)
        }
        switch ended {
        case let .success(.handle(handle)?): return .staged(handle)
        case let .failure(refusal):
            await abort(core, begun.stagingID, owner: begin.ownerVaultID)
            return .refused(refusal.error)
        default:
            await abort(core, begun.stagingID, owner: begin.ownerVaultID)
            return .refused(nil)
        }
    }

    static func frame(_ begin: Begin) -> Centraid_Core_V1_StageBegin {
        var frame = Centraid_Core_V1_StageBegin()
        frame.mediaType = begin.mediaType.isEmpty ? "application/octet-stream" : begin.mediaType
        frame.byteSize = begin.byteSize
        frame.source = !begin.exportJobID.isEmpty ? .exportArchive : (begin.hashOnly ? .hashOnly : (begin.osRef.isEmpty ? .owned : .osLibrary))
        frame.osRef = begin.osRef
        frame.sourceKey = begin.sourceKey
        frame.versionToken = begin.versionToken
        frame.pairedRole = begin.pairedRole
        frame.quantumBytes = begin.quantumBytes
        frame.streamLane = begin.streamLane
        if let offset = begin.captureOffsetMinutes { frame.captureOffsetMin = Int32(offset) }
        if let latitude = begin.captureLatitude { frame.captureLatitude = latitude }
        if let longitude = begin.captureLongitude { frame.captureLongitude = longitude }
        frame.resumeOffset = begin.resumeOffset
        frame.resumePrefix = begin.resumeFirst64K
        frame.resumeBoundary = begin.resumeBoundary64K
        frame.forHash = raw(begin.forHash)
        frame.tier = begin.tier
        frame.heldHash = raw(begin.heldHash)
        frame.exportJobID = begin.exportJobID
        frame.exportPhotoID = begin.exportPhotoID
        frame.exportHash = raw(begin.exportHash)
        return frame
    }

    /// A file this app owns, streamed from its path. `progress` hears the bytes sent so far.
    static func stage(
        _ core: any ScreenCore,
        file path: String,
        mediaType: String,
        begin: Begin? = nil,
        progress: (@MainActor @Sendable (UInt64, UInt64) -> Void)? = nil
    ) async -> Outcome {
        guard let handle = FileHandle(forReadingAtPath: path) else { return .refused(nil) }
        defer { try? handle.close() }
        let size = ((try? FileManager.default.attributesOfItem(atPath: path)[.size]) as? NSNumber)?.uint64Value ?? 0
        var sent: UInt64 = 0
        var start = begin ?? Begin(mediaType: mediaType, byteSize: size)
        if start.exportJobID.isEmpty { start.byteSize = size }
        return await stage(core, start) { max in
            let slice = try handle.read(upToCount: max) ?? Data()
            sent += UInt64(slice.count)
            await progress?(sent, size)
            return slice
        }
    }

    /// Bytes already in memory (a rendered derivative), in the core's slices.
    static func stage(_ core: any ScreenCore, bytes: Data, _ begin: Begin) async -> Outcome {
        var begin = begin
        begin.byteSize = UInt64(bytes.count)
        var offset = 0
        return await stage(core, begin) { max in
            let end = min(offset + max, bytes.count)
            defer { offset = end }
            return bytes.subdata(in: offset ..< end)
        }
    }

    static func pause(_ core: any ScreenCore, owner: String, stagingID: String) async -> Bool {
        let frame = Centraid_Core_V1_StagePause.with { $0.stagingID = stagingID }
        if case .success(.chunked?) = await send(core, owner: owner, .pause(frame)) { return true }
        return false
    }

    static func failed(
        _ core: any ScreenCore,
        owner: String,
        sourceKey: String,
        versionToken: String,
        pairedRole: String,
        contentHash: String,
        cloudOnly: Bool
    ) async {
        guard !sourceKey.isEmpty || raw(contentHash).count == 32 else { return }
        let failure = Centraid_Core_V1_StageFailure.with {
            $0.sourceKey = sourceKey
            $0.versionToken = versionToken
            $0.pairedRole = pairedRole
            $0.reason = cloudOnly ? .cloudOnly : .unavailable
            $0.contentHash = raw(contentHash)
        }
        _ = await send(core, owner: owner, .failure(failure))
    }

    /// Drop a session this shell will not finish. The core answers nothing and forgives an unknown id.
    static func abort(_ core: any ScreenCore, _ stagingID: String, owner: String = "") async {
        var frame = Centraid_Core_V1_StageAbort()
        frame.stagingID = stagingID
        _ = await send(core, owner: owner, .abort(frame))
    }

    /// A `Result`'s failure must be an `Error`, and `nil` (no refusal on the wire) is a failure too.
    struct Refusal: Error {
        let error: Centraid_Core_V1_Error?
    }

    static func send(
        _ core: any ScreenCore,
        owner: String = "",
        _ kind: Centraid_Core_V1_StageRequest.OneOf_Kind
    ) async -> Result<Centraid_Core_V1_StageResponse.OneOf_Kind?, Refusal> {
        var stage = Centraid_Core_V1_StageRequest()
        stage.kind = kind
        stage.ownerVaultID = owner
        var request = Centraid_Core_V1_Request()
        request.kind = .stage(stage)
        do {
            let response = try await core.call(request, lane: .bulk)
            guard case let .stage(answer)? = response.kind else { return .failure(Refusal(error: nil)) }
            return .success(answer.kind)
        } catch let Core.Failure.refused(error) {
            return .failure(Refusal(error: error))
        } catch {
            return .failure(Refusal(error: nil))
        }
    }

    /// 64 hex characters as the 32 raw bytes the wire carries; empty for anything else.
    static func raw(_ hex: String) -> Data {
        guard hex.count == 64 else { return Data() }
        var bytes = Data(capacity: 32)
        var index = hex.startIndex
        while index < hex.endIndex {
            let next = hex.index(index, offsetBy: 2)
            guard let byte = UInt8(hex[index ..< next], radix: 16) else { return Data() }
            bytes.append(byte)
            index = next
        }
        return bytes
    }
}

/// The vault's name for each contact photo, under the SHA-256 of the same bytes. Apple has no
/// BLAKE3, so only the core can say it, once; a wrong or lost entry only costs one staging.
struct HeldContactPhotos {
    static let defaultsKey = "follow.contacts.photos"
    private let known: [String: String]
    private(set) var seen: [String: String] = [:]

    init(known: [String: String]) {
        self.known = known
    }

    mutating func stage(
        _ core: any ScreenCore,
        _ photo: Data,
        mediaType: String,
        isolation: isolated (any Actor)? = #isolation
    ) async -> Centraid_Core_V1_StageHandle? {
        let key = SHA256.hash(data: photo).map { String(format: "%02x", $0) }.joined()
        var begin = StageDoor.Begin(mediaType: mediaType)
        begin.heldHash = seen[key] ?? known[key] ?? ""
        guard case .staged(let handle) = await StageDoor.stage(core, bytes: photo, begin) else { return nil }
        seen[key] = handle.contentHash.lowercased()
        return handle
    }
}
