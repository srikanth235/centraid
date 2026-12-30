#if os(iOS)
import CoreLocation
import Foundation
import ImageIO
import Photos
import UIKit
import UniformTypeIdentifiers

/// THE CAMERA ROLL'S PHOTOKIT HALF (#1025 S6; #1080, the walker; #1135).
///
/// The core decides everything (the cursor the vault keeps, what may cross which link, an edit
/// beside its original, what to render); this file only performs what it asks, as effects:
///
/// - `RollPage` lists the assets after a cursor this file minted ([page]);
/// - `LibraryStage` streams one resource straight out of Photos into the stage door, with no
///   second copy ([stage]);
/// - `LibraryDerivatives` renders the tiers the core lacks from the CURRENT edit and stages them
///   against the original ([derivatives]).
struct RollResourceRecord {
    enum Role { case cameraOriginal, original, pairedVideo, companion }
    let ref: String
    let role: Role
    var mediaType = ""
}

enum RollExifValue: Equatable, Sendable {
    case string(String)
    case int(Int)
    case double(Double)

    var jsonValue: Any {
        switch self {
        case .string(let value): return value
        case .int(let value): return value
        case .double(let value): return value
        }
    }
}

struct RollAssetRecord {
    var localIdentifier = ""
    var after = ""
    var video = false
    var versionToken = ""
    var capturedAt = ""
    var offsetMinutes: Int?
    var captureGroup = ""
    var burstIdentifier = ""
    var width = 0
    var height = 0
    var durationSeconds = 0.0
    var latitude: Double?
    var longitude: Double?
    var starred = false
    var hidden = false
    var albums: [String] = []
    var caption = ""
    var exif: [String: RollExifValue] = [:]
    var resources: [RollResourceRecord] = []

    init(
        localIdentifier: String = "",
        after: String = "",
        video: Bool = false,
        versionToken: String = "",
        capturedAt: String = "",
        offsetMinutes: Int? = nil,
        captureGroup: String = "",
        burstIdentifier: String = "",
        width: Int = 0,
        height: Int = 0,
        durationSeconds: Double = 0.0,
        latitude: Double? = nil,
        longitude: Double? = nil,
        starred: Bool = false,
        hidden: Bool = false,
        albums: [String] = [],
        caption: String = "",
        exif: [String: RollExifValue] = [:],
        resources: [RollResourceRecord] = []
    ) {
        self.localIdentifier = localIdentifier
        self.after = after
        self.video = video
        self.versionToken = versionToken
        self.capturedAt = capturedAt
        self.offsetMinutes = offsetMinutes
        self.captureGroup = captureGroup
        self.burstIdentifier = burstIdentifier
        self.width = width
        self.height = height
        self.durationSeconds = durationSeconds
        self.latitude = latitude
        self.longitude = longitude
        self.starred = starred
        self.hidden = hidden
        self.albums = albums
        self.caption = caption
        self.exif = exif
        self.resources = resources
    }
}

struct RollPageResult {
    var assets: [RollAssetRecord] = []
    var exhausted = false
    var nextCursor = ""
}

struct LibraryStageOutcome {
    enum Outcome { case ready, gone, inCloud, failed }
    var outcome = Outcome.failed
    var mediaType = ""
    var contentHash = ""
    var byteSize: UInt64 = 0
    var alreadyHeld = false
    var derivativesHeld: [String] = []
    var handle: Centraid_Core_V1_StageHandle?
    var yielded = false
    var progressedBytes: UInt64 = 0
}

struct LibraryHashOutcome: Sendable {
    enum Outcome: Equatable, Sendable { case ready, gone, inCloud, failed, cancelled }
    var outcome = Outcome.failed
    var contentHash = ""
    var byteSize: UInt64 = 0
    var assetIdentifier = ""
    var modifiedMillis: Int64 = 0
}

enum PhoneLibrary {
    enum ArchiveStageResult { case unavailable, staged(String), unreadable }

    // MARK: One page

    /// ONE PAGE OF THE CAMERA ROLL. Two walks, one cursor: **the first walk is a keyset on
    /// `creationDate`**, from the oldest photograph up, carrying the change token taken when it
    /// STARTED (`k|<token>|<millis>|<localIdentifier>`); **every walk after it is that token's**,
    /// the assets ADDED or UPDATED since (`t|<token>|<offered>`). A keyset alone misses an asset
    /// that arrives with an old capture date (an AirDropped photograph from last year), and the
    /// token is what Photos keeps for exactly that question; an update is offered only when the
    /// member edited the asset. A token Photos no longer answers for starts the first walk again,
    /// which the core's `already_held` makes cheap. No cursor, and one this build did not write, is
    /// that first walk: the cursor lives in the vault and is trusted for the install that wrote it.
    static func page(cursor: String, limit: Int) async -> RollPageResult {
        let fields = cursor.components(separatedBy: field)
        if fields.first == tokenWalk, fields.count == 3 {
            let offered = Int(fields[2]) ?? 0
            if let page = await changedPage(token: fields[1], offered: offered, limit: limit) { return page }
            return await keysetPage(from: nil, token: ChangeTokens.current(), limit: limit)
        }
        if fields.first == keysetWalk, fields.count >= 4 {
            let rest = fields.dropFirst(2).joined(separator: field)
            return await keysetPage(from: KeysetCursor.parse(rest), token: fields[1].isEmpty ? nil : fields[1], limit: limit)
        }
        return await keysetPage(from: nil, token: ChangeTokens.current(), limit: limit)
    }

    /// The first walk: `creationDate` keyset. **The predicate is `>=`, and the overlap is skipped
    /// here**, because `localIdentifier` is no key `NSPredicate` over `PHAsset` accepts; an asset
    /// with NO `creationDate` reads as the floor, where Photos' ascending sort puts it too.
    private static func keysetPage(from: KeysetCursor?, token: String?, limit: Int) async -> RollPageResult {
        let options = PHFetchOptions()
        options.includeHiddenAssets = true
        options.sortDescriptors = [NSSortDescriptor(key: "creationDate", ascending: true)]
        if let from {
            options.predicate = NSPredicate(
                format: "creationDate >= %@",
                Date(timeIntervalSince1970: Double(from.epochMillis) / 1000) as NSDate
            )
        }
        // A LAZY, SNAPSHOT-BACKED FETCH: reading `limit` of them costs `limit` reads.
        let fetched = PHAsset.fetchAssets(with: options)
        var taken: [(asset: PHAsset, cursor: KeysetCursor, after: String)] = []
        var index = 0
        let boundary = from.flatMap {
            PHAsset.fetchAssets(withLocalIdentifiers: [$0.localID], options: nil).firstObject
        }
        var passed = from == nil || boundary == nil
            || boundary.map { epochMillis(of: $0) != from?.epochMillis } == true
        while index < fetched.count, taken.count < limit {
            let asset = fetched.object(at: index)
            index += 1
            let cursor = KeysetCursor(epochMillis: epochMillis(of: asset), localID: asset.localIdentifier)
            if !passed {
                // Everything up to AND INCLUDING the cursor's own identifier was offered.
                if cursor.localID == from?.localID { passed = true }
                continue
            }
            let after = token.map { "\(keysetWalk)\(field)\($0)\(field)\(cursor.encoded)" } ?? cursor.encoded
            taken.append((asset, cursor, after))
        }
        let assets = await described(taken)
        var paged = RollPageResult()
        paged.assets = assets
        paged.exhausted = index >= fetched.count
        // THE END OF THE FIRST WALK HANDS OVER TO ITS TOKEN, taken when it started, so nothing
        // added during the walk is missed.
        if paged.exhausted, let next = token ?? ChangeTokens.current() {
            paged.nextCursor = "\(tokenWalk)\(field)\(next)\(field)0"
        } else {
            paged.nextCursor = assets.last?.after ?? ""
        }
        return paged
    }

    /// Every walk after the first: the assets added or edited since `token`, `offered` of them
    /// already offered. Nil when Photos will not answer for the token.
    private static func changedPage(token: String, offered: Int, limit: Int) async -> RollPageResult? {
        guard let changes = changeWalk.changes(since: token, offered: offered) else { return nil }
        let window = Array(changes.identifiers.dropFirst(offered).prefix(limit))
        let found = PHAsset.fetchAssets(withLocalIdentifiers: window, options: nil)
        var byID: [String: PHAsset] = [:]
        found.enumerateObjects { asset, _, _ in byID[asset.localIdentifier] = asset }
        var taken: [(asset: PHAsset, cursor: KeysetCursor, after: String)] = []
        for (at, id) in window.enumerated() {
            // ADDED OR EDITED, THEN DELETED inside the window: nothing to offer. A deletion is
            // never mirrored (R-1127-4): the vault is the backup.
            guard let asset = byID[id] else { continue }
            let after = "\(tokenWalk)\(field)\(token)\(field)\(offered + at + 1)"
            taken.append((asset, KeysetCursor(epochMillis: epochMillis(of: asset), localID: id), after))
        }
        let assets = await described(taken)
        var paged = RollPageResult()
        paged.assets = assets
        paged.exhausted = offered + window.count >= changes.identifiers.count
        if paged.exhausted { changeWalk.done() }
        // CAUGHT UP: the next walk is from the newest change seen.
        paged.nextCursor = paged.exhausted
            ? "\(tokenWalk)\(field)\(changes.newest ?? token)\(field)0"
            : "\(tokenWalk)\(field)\(token)\(field)\(offered + window.count)"
        return paged
    }

    private static func described(_ taken: [(asset: PHAsset, cursor: KeysetCursor, after: String)]) async -> [RollAssetRecord] {
        let albums = albumTitles(of: taken.map(\.asset))
        var assets: [RollAssetRecord] = []
        for item in taken {
            assets.append(await describe(item.asset, cursor: item.cursor, after: item.after,
                albums: albums[item.asset.localIdentifier] ?? []))
        }
        return assets
    }

    /// One `PHAsset` and its resources. A Live Photo is one capture of a still and its paired
    /// movie; an edit is a render beside what the camera wrote (A20), its ref naming the
    /// `modificationDate` it is read at. Burst members and RAW pairs get no group: grouping on
    /// `burstIdentifier` would invent a relationship the owner never made.
    private static func describe(_ asset: PHAsset, cursor: KeysetCursor, after: String, albums: [String]) async -> RollAssetRecord {
        let live = asset.mediaSubtypes.contains(.photoLive)
        let identifier = asset.localIdentifier
        let resources = PHAssetResource.assetResources(for: asset)
        // `hasAdjustments` alone does not make the camera's bytes a second file: an adjustment
        // Photos never rendered leaves the camera's file as the only one, and it is then both.
        let edited = asset.hasAdjustments
        let camera = edited && resources.contains(where: isRender) && cameraOf(resources) != nil
        var rolled = RollAssetRecord()
        rolled.localIdentifier = identifier
        rolled.after = after
        rolled.video = asset.mediaType == .video
        rolled.capturedAt = iso(epochMillis: cursor.epochMillis)
        rolled.versionToken = metadataVersion(of: asset)
        rolled.burstIdentifier = asset.burstIdentifier ?? ""
        rolled.captureGroup = rolled.burstIdentifier
        rolled.starred = asset.isFavorite
        rolled.hidden = asset.isHidden
        rolled.albums = albums
        if asset.mediaType == .image, let meta = await imageMetadata(of: asset) {
            discovered.note(meta.offsetMinutes, of: identifier, version: rolled.versionToken)
            rolled.offsetMinutes = meta.offsetMinutes
            rolled.caption = meta.caption
            rolled.exif = meta.exif
        }
        // WHAT THE LIBRARY KNOWS (#1146 D5): the pixel box, a movie's length and where it was taken,
        // each only when Photos has it (a coordinate pair or nothing).
        rolled.width = max(asset.pixelWidth, 0)
        rolled.height = max(asset.pixelHeight, 0)
        if asset.mediaType == .video { rolled.durationSeconds = max(asset.duration, 0) }
        if let coordinate = asset.location?.coordinate, CLLocationCoordinate2DIsValid(coordinate) {
            rolled.latitude = coordinate.latitude
            rolled.longitude = coordinate.longitude
        }
        if camera {
            if let original = cameraOf(resources) {
                rolled.resources.append(resource(LibraryRefs.camera(identifier), .cameraOriginal, original))
            }
        }
        rolled.resources.append(RollResourceRecord(
            ref: edited ? LibraryRefs.rendition(identifier, modifiedMillis: modifiedMillis(of: asset)) : identifier,
            role: .original,
            mediaType: originalOf(resources).map { mime(of: $0.uniformTypeIdentifier) }
                ?? (rolled.video ? "video/quicktime" : "image/heic")
        ))
        if live {
            rolled.resources.append(RollResourceRecord(
                ref: LibraryRefs.pairedVideo(identifier), role: .pairedVideo,
                mediaType: pairedVideoOf(resources).map { mime(of: $0.uniformTypeIdentifier) } ?? "video/quicktime"
            ))
        }
        if let companion = companionOf(resources) {
            rolled.resources.append(resource(LibraryRefs.companion(identifier), .companion, companion))
        }
        return rolled
    }

    private static func resource(_ ref: String, _ role: RollResourceRecord.Role, _ resource: PHAssetResource) -> RollResourceRecord {
        RollResourceRecord(ref: ref, role: role, mediaType: mime(of: resource.uniformTypeIdentifier))
    }

    // MARK: One resource, into the stage door

    /// OPEN ONE RESOURCE AND STREAM IT THROUGH THE STAGE DOOR (#1080 ruling 6): `source =
    /// OS_LIBRARY` with the ref as `os_ref`, and nothing copied. An original only in iCloud is
    /// downloaded only when Rust allowed it (`allow_network`).
    static func stage(_ asked: Centraid_Core_V1_LibraryStage, core: any ScreenCore, ownerVaultID: String = "") async -> LibraryStageOutcome {
        var staged = LibraryStageOutcome()
        guard let resource = resource(for: asked.ref) else {
            staged.outcome = .gone
            return staged
        }
        let mediaType = asked.mediaType.isEmpty ? mime(of: resource.uniformTypeIdentifier) : asked.mediaType
        guard let sourceAsset = asset(for: asked.ref) else { staged.outcome = .gone; return staged }
        let sourceVersion = metadataVersion(of: sourceAsset)
        guard asked.versionToken.isEmpty || asked.versionToken == sourceVersion else { return staged }
        let captureOffset = asked.pairedRole == "original" ? await captureOffset(of: sourceAsset) : nil
        let stream = libraryStream(resource: resource, allowNetwork: asked.allowNetwork)
        defer { stream.close() }
        switch await stream.first() {
        case .inCloud:
            staged.outcome = .inCloud
            return staged
        case .nothing:
            staged.outcome = .gone
            return staged
        case .failed, .cancelled:
            staged.outcome = .failed
            return staged
        case .data:
            break
        }
        var begin = StageDoor.Begin(mediaType: mediaType, byteSize: asked.byteSize)
        begin.osRef = asked.ref
        begin.sourceKey = asked.sourceKey
        begin.versionToken = asked.versionToken
        begin.pairedRole = asked.pairedRole
        begin.captureOffsetMinutes = captureOffset
        begin.captureLatitude = sourceAsset.location?.coordinate.latitude
        begin.captureLongitude = sourceAsset.location?.coordinate.longitude
        begin.ownerVaultID = ownerVaultID
        let stageOutcome = await withTaskCancellationHandler {
            await StageDoor.stage(core, begin, read: { max in
                try Task.checkCancellation()
                let slice = try await stream.read(max: max)
                if slice.isEmpty {
                    guard let current = asset(for: asked.ref), metadataVersion(of: current) == sourceVersion else {
                        throw CocoaError(.fileReadUnknown)
                    }
                }
                return slice
            })
        } onCancel: {
            stream.close()
        }
        switch stageOutcome {
        case let .staged(handle):
            staged.outcome = .ready
            staged.mediaType = mediaType
            staged.contentHash = handle.contentHash
            staged.byteSize = handle.byteSize
            staged.alreadyHeld = handle.alreadyHeld
            staged.derivativesHeld = handle.derivativesHeld
            staged.handle = handle
        case .refused:
            // The sentence is Rust's to word.
            staged.outcome = .failed
        }
        return staged
    }

    @MainActor
    static func retainedStage(
        _ asked: Centraid_Core_V1_LibraryStage,
        core: any ScreenCore,
        ownerVaultID: String,
        expectedHash: String,
        cursors: LibraryCursors
    ) async -> LibraryStageOutcome {
        var openingFailure = LibraryStageOutcome.Outcome.failed
        let step = await cursors.advance(lane: asked.streamLane,
            key: LibraryCursors.key(owner: ownerVaultID, source: asked.sourceKey, ref: asked.ref,
                version: asked.versionToken, role: asked.pairedRole, expectedHash: expectedHash), quantumBytes: asked.quantumBytes) {
            let opened = await retainedCursor(asked, core: core, ownerVaultID: ownerVaultID, cursors: cursors)
            if let cursor = opened.cursor { return cursor }
            openingFailure = opened.failure
            return nil
        }
        var result = LibraryStageOutcome()
        switch step {
        case .paused(let bytes):
            result.yielded = true
            result.progressedBytes = bytes
        case let .finished(handle, bytes):
            result.outcome = .ready
            result.progressedBytes = bytes
            result.mediaType = asked.mediaType
            result.contentHash = handle.contentHash
            result.byteSize = handle.byteSize
            result.alreadyHeld = handle.alreadyHeld
            result.derivativesHeld = handle.derivativesHeld
            result.handle = handle
        case .refused:
            result.outcome = openingFailure
        }
        return result
    }

    @MainActor
    private static func retainedCursor(
        _ asked: Centraid_Core_V1_LibraryStage,
        core: any ScreenCore,
        ownerVaultID: String,
        cursors: LibraryCursors
    ) async -> (cursor: StageCursor?, failure: LibraryStageOutcome.Outcome) {
        guard let resource = resource(for: asked.ref), let sourceAsset = asset(for: asked.ref) else { return (nil, .gone) }
        let version = metadataVersion(of: sourceAsset)
        guard asked.versionToken.isEmpty || asked.versionToken == version else { return (nil, .failed) }
        // PhotoKit can wait for its resource buffer to drain before answering a metadata request.
        let offset = asked.pairedRole == "original" ? await captureOffset(of: sourceAsset) : nil
        let stream = libraryStream(resource: resource, allowNetwork: asked.allowNetwork)
        cursors.opening { stream.close() }
        defer { cursors.opening(nil) }
        switch await stream.first() {
        case .data: break
        case .inCloud: stream.close(); return (nil, .inCloud)
        case .nothing: stream.close(); return (nil, .gone)
        case .failed, .cancelled: stream.close(); return (nil, .failed)
        }
        var begin = StageDoor.Begin(mediaType: asked.mediaType.isEmpty ? mime(of: resource.uniformTypeIdentifier) : asked.mediaType,
            byteSize: asked.byteSize)
        begin.ownerVaultID = ownerVaultID
        begin.osRef = asked.ref
        begin.sourceKey = asked.sourceKey
        begin.versionToken = asked.versionToken
        begin.pairedRole = asked.pairedRole
        begin.quantumBytes = asked.quantumBytes
        begin.streamLane = asked.streamLane
        begin.captureOffsetMinutes = offset
        begin.captureLatitude = sourceAsset.location?.coordinate.latitude
        begin.captureLongitude = sourceAsset.location?.coordinate.longitude
        let cursor = await StageCursor.open(core: core, begin: begin,
            read: { max in try await stream.read(max: max) }, closeSource: { stream.close() },
            current: {
                guard let current = asset(for: asked.ref) else { return false }
                return metadataVersion(of: current) == version
            }, yieldStage: { stagingID in await StageDoor.pause(core, owner: ownerVaultID, stagingID: stagingID) })
        return (cursor, .failed)
    }

    /// Hash one current PhotoKit resource through the non-mutating StageDoor path. This deliberately
    /// avoids the OS-library source, which can update the backup ledger while a delete is still
    /// being preflighted.
    static func deletionResourcesMatch(_ asset: PHAsset, requested: Set<String>) -> Bool {
        requiredDeletionRefs(
            identifier: asset.localIdentifier,
            edited: asset.hasAdjustments,
            video: asset.mediaType == .video,
            live: asset.mediaSubtypes.contains(.photoLive),
            resources: PHAssetResource.assetResources(for: asset).map(\.type)
        ) == requested
    }

    static func requiredDeletionRefs(
        identifier: String,
        edited: Bool,
        video: Bool,
        live: Bool,
        resources: [PHAssetResourceType]
    ) -> Set<String>? {
        guard !edited else { return nil }
        let primary: PHAssetResourceType = video ? .video : .photo
        guard resources.filter({ $0 == primary }).count == 1,
              resources.allSatisfy({ $0 == primary || $0 == .pairedVideo }) else { return nil }
        var required: Set<String> = [identifier]
        if live {
            guard resources.filter({ $0 == .pairedVideo }).count == 1 else { return nil }
            required.insert(LibraryRefs.pairedVideo(identifier))
        } else if resources.contains(.pairedVideo) { return nil }
        return required
    }

    static func hashOnly(ref: String, core: any ScreenCore) async -> LibraryHashOutcome {
        var result = LibraryHashOutcome()
        guard LibraryRefs.isKnown(ref) else { return result }
        guard let asset = Self.asset(for: ref) else {
            result.outcome = .gone
            return result
        }
        let identifier = asset.localIdentifier
        let version = modifiedMillis(of: asset)
        if let witness = LibraryRefs.witness(of: ref), witness != version { return result }
        guard let resource = Self.resource(for: ref) else {
            result.outcome = .failed
            return result
        }

        let stream = libraryStream(resource: resource, allowNetwork: false)
        defer { stream.close() }
        switch await stream.first() {
        case .inCloud:
            result.outcome = .inCloud
            return result
        case .nothing:
            result.outcome = .failed
            return result
        case .failed:
            result.outcome = .failed
            return result
        case .cancelled:
            result.outcome = .cancelled
            return result
        case .data:
            break
        }

        var begin = StageDoor.Begin(mediaType: mime(of: resource.uniformTypeIdentifier))
        begin.hashOnly = true
        let staged = await withTaskCancellationHandler {
            await StageDoor.stage(core, begin) { max in
                try Task.checkCancellation()
                return try await stream.read(max: max)
            }
        } onCancel: {
            stream.close()
        }
        if Task.isCancelled {
            result.outcome = .cancelled
            return result
        }
        guard case let .staged(handle) = staged else {
            result.outcome = .failed
            return result
        }
        guard let current = Self.asset(for: ref),
              current.localIdentifier == identifier,
              modifiedMillis(of: current) == version,
              LibraryRefs.witness(of: ref).map({ $0 == version }) ?? true
        else {
            result.outcome = .failed
            return result
        }
        result.outcome = .ready
        result.contentHash = handle.contentHash
        result.byteSize = handle.byteSize
        result.assetIdentifier = identifier
        result.modifiedMillis = version
        return result
    }

    /// THE ARCHIVE'S ONE OS ORIGINAL, STREAMED DIRECTLY THROUGH THE STAGE DOOR.
    /// The snapshot descriptor is Rust's; this resolves the existing Photos ref with network
    /// access disabled. No native temp copy is made before the core's bounded staging file.
    static func stageArchiveOriginal(
        ref: String,
        jobID: String,
        photoID: String,
        hash: String,
        byteSize: UInt64,
        mediaType: String,
        core: any ScreenCore
    ) async -> ArchiveStageResult {
        // An incomplete archive descriptor must never fall through StageDoor's normal OS-library path.
        guard !jobID.isEmpty, !photoID.isEmpty, StageDoor.raw(hash).count == 32 else { return .unreadable }
        guard let resource = resource(for: ref) else { return .unavailable }
        let stream = libraryStream(resource: resource, allowNetwork: false)
        defer { stream.close() }
        return await withTaskCancellationHandler {
            switch await stream.first() {
            case .inCloud, .nothing:
                return .unavailable
            case .failed, .cancelled:
                return .unreadable
            case .data:
                break
            }
            var begin = StageDoor.Begin(mediaType: mediaType, byteSize: byteSize)
            begin.exportJobID = jobID
            begin.exportPhotoID = photoID
            begin.exportHash = hash
            let staged = await StageDoor.stage(core, begin, read: { max in
                try Task.checkCancellation()
                return try await stream.read(max: max)
            })
            switch staged {
            case let .staged(handle):
                guard handle.exportDisposition == .staged, !handle.exportStageID.isEmpty else { return .unreadable }
                return .staged(handle.exportStageID)
            case .refused:
                return .unreadable
            }
        } onCancel: {
            stream.close()
        }
    }

    /// One Photos resource stream. Original export and ordinary library staging share the same
    /// stored-ref resolution and back-pressured callback path.
    private static func libraryStream(resource: PHAssetResource, allowNetwork: Bool) -> LibraryStream {
        let stream = LibraryStream()
        let options = PHAssetResourceRequestOptions()
        options.isNetworkAccessAllowed = allowNetwork
        let manager = PHAssetResourceManager.default()
        let request = manager.requestData(for: resource,
            options: options,
            dataReceivedHandler: { stream.deliver($0) },
            completionHandler: { stream.finish($0) }
        )
        stream.cancel = { manager.cancelDataRequest(request) }
        return stream
    }

    private static let longestClip = 32 * 1024 * 1024

    /// A Live Photo's clip, a few seconds long, read into memory to play.
    static func clip(ref: String) async -> Data? {
        guard let resource = resource(for: ref) else { return nil }
        let stream = libraryStream(resource: resource, allowNetwork: false)
        defer { stream.close() }
        return await withTaskCancellationHandler {
            guard case .data = await stream.first() else { return nil }
            var bytes = Data()
            while let slice = try? await stream.read(max: LibraryStream.sliceBytes), !Task.isCancelled {
                if slice.isEmpty { return bytes }
                bytes.append(slice)
                guard bytes.count <= longestClip else { return nil }
            }
            return nil
        } onCancel: {
            stream.close()
        }
    }

    private static let exportPrefix = "library-"
    private static let exportSuffix = ".bin"

    static func isTemporaryExport(_ name: String) -> Bool {
        guard name.hasPrefix(exportPrefix), name.hasSuffix(exportSuffix) else { return false }
        let token = name.dropFirst(exportPrefix.count).dropLast(exportSuffix.count)
        return UUID(uuidString: String(token)) != nil
    }

    /// THE ORIGINAL OF A LIBRARY REF, AS A FILE (#1135): a photograph whose bytes the operating
    /// system's library holds has no path in the store, so a copy to send streams the resource into
    /// one temporary file. Nil when the library no longer answers for it. Nothing is downloaded from
    /// iCloud. The walker's staging never goes through here.
    static func exportOriginal(ref: String) async -> URL? {
        guard let resource = resource(for: ref) else { return nil }
        let options = PHAssetResourceRequestOptions()
        options.isNetworkAccessAllowed = false
        let stream = LibraryStream()
        let manager = PHAssetResourceManager.default()
        let request = manager.requestData(for: resource,
            options: options,
            dataReceivedHandler: { stream.deliver($0) },
            completionHandler: { stream.finish($0) }
        )
        stream.cancel = { manager.cancelDataRequest(request) }
        let target = FileManager.default.temporaryDirectory
            .appendingPathComponent(exportPrefix + UUID().uuidString + exportSuffix)
        guard FileManager.default.createFile(atPath: target.path, contents: nil) else {
            stream.close()
            return nil
        }
        guard let file = try? FileHandle(forWritingTo: target) else {
            stream.close()
            try? FileManager.default.removeItem(at: target)
            return nil
        }
        defer { stream.close() }
        return await withTaskCancellationHandler {
            do {
                guard case .data = await stream.first(), !Task.isCancelled else {
                    try? file.close()
                    try? FileManager.default.removeItem(at: target)
                    return nil
                }
                while true {
                    try Task.checkCancellation()
                    let slice = try await stream.read(max: 64 * 1024)
                    if slice.isEmpty { break }
                    try file.write(contentsOf: slice)
                }
                try file.synchronize()
                try file.close()
                guard !Task.isCancelled else {
                    try? FileManager.default.removeItem(at: target)
                    return nil
                }
                return target
            } catch {
                try? file.close()
                try? FileManager.default.removeItem(at: target)
                return nil
            }
        } onCancel: {
            stream.close()
        }
    }

    static func previewsOwed(sourceKey: String, pairedRole: String, held: [String]) -> Bool {
        !sourceKey.isEmpty && pairedRole == "original" && !["thumb", "preview"].allSatisfy(held.contains)
    }

    /// RENDER the tiers the core lacks, drawn by Photos from the current edit, and stage each as
    /// a derivative of the original. A tier that fails costs nothing but itself.
    @discardableResult
    static func derivatives(
        _ asked: Centraid_Core_V1_LibraryDerivatives,
        core: any ScreenCore,
        ownerVaultID: String = "",
        version: String = ""
    ) async -> Bool {
        guard let asset = asset(for: asked.ref), version.isEmpty || metadataVersion(of: asset) == version else { return false }
        var staged = false
        let drawn = await renderTiers(asked.tiers) { edge in await render(asset, edge: edge) }
        for tier in asked.tiers {
            guard let bytes = drawn[tier] else { continue }
            guard !Task.isCancelled, let current = Self.asset(for: asked.ref),
                  version.isEmpty || metadataVersion(of: current) == version else { return staged }
            var begin = StageDoor.Begin(mediaType: "image/jpeg")
            begin.ownerVaultID = ownerVaultID
            begin.forHash = asked.forHash
            begin.tier = tier
            if case .staged = await StageDoor.stage(core, bytes: bytes, begin) { staged = true }
        }
        return staged
    }

    /// The long edge of each tier, as the core's own renditions draw them.
    private static let tierEdges: [String: CGFloat] = ["thumb": 360, "preview": 2048]

    /// `crates/media/src/renditions.rs`' JPEG quality.
    private static let jpegQuality: CGFloat = 0.8

    /// Each asked tier's JPEG, the original decoded once: the thumbnail is scaled from the preview.
    /// An original only in iCloud may have no preview to give, or one smaller than a thumbnail;
    /// the thumbnail is then drawn on its own.
    static func renderTiers(_ tiers: [String], draw: (CGFloat) async -> UIImage?) async -> [String: Data] {
        var made: [String: Data] = [:]
        var preview: UIImage?
        if tiers.contains("preview"), let edge = tierEdges["preview"] {
            preview = await draw(edge)
            made["preview"] = preview?.jpegData(compressionQuality: jpegQuality)
        }
        if tiers.contains("thumb"), let edge = tierEdges["thumb"] {
            var thumb = preview.flatMap { downscaled($0, to: edge) }
            if thumb == nil { thumb = await draw(edge) }
            made["thumb"] = thumb?.jpegData(compressionQuality: jpegQuality)
        }
        return made
    }

    private static func downscaled(_ image: UIImage, to edge: CGFloat) -> UIImage? {
        let width = image.size.width * image.scale
        let height = image.size.height * image.scale
        let longest = max(width, height)
        guard longest >= edge else { return nil }
        let ratio = edge / longest
        let size = CGSize(width: max((width * ratio).rounded(), 1), height: max((height * ratio).rounded(), 1))
        // The image's own format keeps a wide-gamut picture wide.
        let format = image.imageRendererFormat
        format.scale = 1
        return UIGraphicsImageRenderer(size: size, format: format).image { context in
            context.cgContext.interpolationQuality = .high
            image.draw(in: CGRect(origin: .zero, size: size))
        }
    }

    /// Aspect-fit inside a square of `edge`, upright. **No download**: an original only in
    /// iCloud still has a local thumbnail to draw from. `jpegData` encodes pixels and no GPS.
    private static func render(_ asset: PHAsset, edge: CGFloat) async -> UIImage? {
        let options = PHImageRequestOptions()
        options.deliveryMode = .highQualityFormat
        options.resizeMode = .exact
        options.isNetworkAccessAllowed = false
        return await withCheckedContinuation { continuation in
            PHImageManager.default().requestImage(for: asset,
                targetSize: CGSize(width: edge, height: edge),
                contentMode: .aspectFit,
                options: options
            ) { drawn, _ in continuation.resume(returning: drawn) }
        }
    }

    /// Asks the person, then deletes. The library runs its change block on a queue of its own.
    static func delete(_ identifiers: [String]) async throws {
        try await PHPhotoLibrary.shared().performChanges {
            PHAssetChangeRequest.deleteAssets(PHAsset.fetchAssets(withLocalIdentifiers: identifiers, options: nil))
        }
    }

    // MARK: Refs and resources

    private static func asset(for ref: String) -> PHAsset? {
        PHAsset.fetchAssets(withLocalIdentifiers: [LibraryRefs.identifier(of: ref)], options: nil).firstObject
    }

    /// THE REF'S VERSION IS EVIDENCE, NOT A REQUEST: a rendition ref reads the rendition as it is
    /// now, and the core's hash check keeps a later edit's bytes out of the old name.
    private static func resource(for ref: String) -> PHAssetResource? {
        guard let asset = asset(for: ref) else { return nil }
        let resources = PHAssetResource.assetResources(for: asset)
        if LibraryRefs.isPairedVideo(ref) { return pairedVideoOf(resources) }
        if LibraryRefs.isCamera(ref) { return cameraOf(resources) }
        if LibraryRefs.isCompanion(ref) { return companionOf(resources) }
        return originalOf(resources)
    }

    private static func isRender(_ resource: PHAssetResource) -> Bool {
        resource.type == .fullSizePhoto || resource.type == .fullSizeVideo
    }

    /// What the camera wrote, which Photos keeps beside an edit's render.
    private static func cameraOf(_ resources: [PHAssetResource]) -> PHAssetResource? {
        resources.first { $0.type == .photo || $0.type == .video }
    }

    /// The current rendition: an edit's render when there is one, else what the camera wrote.
    private static func originalOf(_ resources: [PHAssetResource]) -> PHAssetResource? {
        resources.first(where: isRender) ?? cameraOf(resources)
    }

    private static func pairedVideoOf(_ resources: [PHAssetResource]) -> PHAssetResource? {
        resources.first { $0.type == .fullSizePairedVideo } ?? resources.first { $0.type == .pairedVideo }
    }

    private static func companionOf(_ resources: [PHAssetResource]) -> PHAssetResource? {
        resources.first { $0.type == .alternatePhoto }
    }

    /// A resource's uniform type as a MIME type.
    static func mime(of identifier: String) -> String {
        if let mime = UTType(identifier)?.preferredMIMEType { return mime }
        switch identifier {
        case "public.heic", "public.heif": return "image/heic"
        case "public.jpeg": return "image/jpeg"
        case "public.png": return "image/png"
        case "com.compuserve.gif": return "image/gif"
        case "com.apple.quicktime-movie": return "video/quicktime"
        case "public.mpeg-4": return "video/mp4"
        default: return "application/octet-stream"
        }
    }

    // MARK: Times

    /// `creationDate` as epoch milliseconds; nil reads as the floor. Negative is real (a scanned
    /// photograph from 1965) and still orders correctly.
    private static func epochMillis(of asset: PHAsset) -> Int64 {
        guard let date = asset.creationDate else { return 0 }
        return Int64((date.timeIntervalSince1970 * 1000).rounded(.down))
    }

    private static func metadataVersion(of asset: PHAsset) -> String {
        "\(modifiedMillis(of: asset)):\(asset.pixelWidth):\(asset.pixelHeight)"
    }

    static func modifiedMillis(of asset: PHAsset) -> Int64 {
        guard let date = asset.modificationDate else { return 0 }
        return Int64((date.timeIntervalSince1970 * 1000).rounded(.down))
    }

    /// RFC 3339 in UTC, in the POSIX locale: a phone set to a Buddhist calendar formats `yyyy`
    /// as 2568.
    private static func iso(epochMillis: Int64) -> String {
        let formatter = DateFormatter()
        formatter.dateFormat = "yyyy-MM-dd'T'HH:mm:ss'Z'"
        formatter.timeZone = TimeZone(secondsFromGMT: 0)
        formatter.locale = Locale(identifier: "en_US_POSIX")
        return formatter.string(from: Date(timeIntervalSince1970: Double(epochMillis) / 1000))
    }

    private static func albumTitles(of assets: [PHAsset]) -> [String: [String]] {
        let fetched = PHAssetCollection.fetchAssetCollections(with: .album, subtype: .any, options: nil)
        var albums: [PHAssetCollection] = []
        fetched.enumerateObjects { collection, _, _ in albums.append(collection) }
        let everything = PHFetchOptions()
        everything.includeHiddenAssets = true
        everything.includeAllBurstAssets = true
        everything.includeAssetSourceTypes = [.typeUserLibrary, .typeCloudShared, .typeiTunesSynced]
        let byID = Dictionary(assets.map { ($0.localIdentifier, $0) }, uniquingKeysWith: { first, _ in first })
        return albumTitles(
            for: assets.map(\.localIdentifier),
            albums: albums.map { album in
                (title: album.localizedTitle ?? "", members: {
                    var members: [String] = []
                    PHAsset.fetchAssets(in: album, options: everything).enumerateObjects { asset, _, _ in
                        members.append(asset.localIdentifier)
                    }
                    return members
                })
            },
            containing: { id in
                guard let asset = byID[id] else { return [] }
                var titles: [String] = []
                PHAssetCollection.fetchAssetCollectionsContaining(asset, with: .album, options: nil)
                    .enumerateObjects { collection, _, _ in titles.append(collection.localizedTitle ?? "") }
                return titles
            })
    }

    /// A page's asset-to-albums map, asked whichever way takes fewer library fetches: each album
    /// for its members, or each asset for its albums.
    static func albumTitles(
        for ids: [String],
        albums: [(title: String, members: () -> [String])],
        containing: (String) -> [String]
    ) -> [String: [String]] {
        var found: [String: [String]] = [:]
        if albums.count < ids.count {
            let wanted = Set(ids)
            for album in albums {
                for id in album.members() where wanted.contains(id) { found[id, default: []].append(album.title) }
            }
        } else {
            for id in ids { found[id] = containing(id) }
        }
        return found.mapValues { titles in
            var seen = Set<String>()
            return titles
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty && seen.insert($0.lowercased()).inserted }
                .sorted { $0.localizedCaseInsensitiveCompare($1) == .orderedAscending }
        }
    }

    private static let discovered = DiscoveredOffsets()

    private static func captureOffset(of asset: PHAsset) async -> Int? {
        guard asset.mediaType == .image else { return nil }
        return await discovered.offset(of: asset.localIdentifier, version: metadataVersion(of: asset)) {
            await imageMetadata(of: asset)?.offsetMinutes
        }
    }

    private static func imageMetadata(of asset: PHAsset) async -> (offsetMinutes: Int?, caption: String, exif: [String: RollExifValue])? {
        let options = PHContentEditingInputRequestOptions()
        options.isNetworkAccessAllowed = false
        return await withCheckedContinuation { continuation in
            asset.requestContentEditingInput(with: options) { input, _ in
                guard let url = input?.fullSizeImageURL,
                      let source = CGImageSourceCreateWithURL(url as CFURL, nil),
                      let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any] else {
                    continuation.resume(returning: nil)
                    return
                }
                continuation.resume(returning: extractExifMetadata(from: properties))
            }
        }
    }

    static func extractExifMetadata(from properties: [CFString: Any]) -> (offsetMinutes: Int?, caption: String, exif: [String: RollExifValue]) {
        let exifDict = properties[kCGImagePropertyExifDictionary] as? [CFString: Any]
        let tiffDict = properties[kCGImagePropertyTIFFDictionary] as? [CFString: Any]
        let iptcDict = properties[kCGImagePropertyIPTCDictionary] as? [CFString: Any]
        let offset = (exifDict?[kCGImagePropertyExifOffsetTimeOriginal] as? String).flatMap(offsetMinutes)
        let rawCaption = (iptcDict?[kCGImagePropertyIPTCCaptionAbstract] as? String)
            ?? (tiffDict?[kCGImagePropertyTIFFImageDescription] as? String)
            ?? ""
        let caption = rawCaption.trimmingCharacters(in: .whitespacesAndNewlines)

        var parsed: [String: RollExifValue] = [:]
        func putString(_ key: String, _ value: Any?) {
            guard let text = (value as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty else { return }
            parsed[key] = .string(text)
        }
        func putDouble(_ key: String, _ value: Any?) {
            if let number = value as? NSNumber {
                let d = number.doubleValue
                if d.isFinite { parsed[key] = .double(d) }
            }
        }
        putString("make", tiffDict?[kCGImagePropertyTIFFMake])
        putString("model", tiffDict?[kCGImagePropertyTIFFModel])
        putString("lens", exifDict?[kCGImagePropertyExifLensModel])
        putDouble("f_number", exifDict?[kCGImagePropertyExifFNumber])
        putDouble("exposure_s", exifDict?[kCGImagePropertyExifExposureTime])
        putDouble("focal_length_mm", exifDict?[kCGImagePropertyExifFocalLength])
        if let isos = exifDict?[kCGImagePropertyExifISOSpeedRatings] as? [NSNumber], let iso = isos.first {
            parsed["iso"] = .int(iso.intValue)
        } else if let iso = exifDict?[kCGImagePropertyExifISOSpeedRatings] as? NSNumber {
            parsed["iso"] = .int(iso.intValue)
        }
        putString("taken", exifDict?[kCGImagePropertyExifDateTimeOriginal])
        putString("offset", exifDict?[kCGImagePropertyExifOffsetTimeOriginal])
        return (offset, caption, parsed)
    }

    /// `+05:30`, `-0800`, `+09` or `Z` as minutes; nil for anything else, or past the vault's
    /// bound of eighteen hours.
    static func offsetMinutes(_ text: String) -> Int? {
        let tag = text.trimmingCharacters(in: CharacterSet.whitespaces.union(CharacterSet(charactersIn: "\u{0}")))
        if tag == "Z" || tag == "z" { return 0 }
        guard let first = tag.first, first == "+" || first == "-" else { return nil }
        let digits = Array(tag.dropFirst())
        let hours: String
        let minutes: String
        switch digits.count {
        case 5 where digits[2] == ":":
            hours = String(digits[0 ..< 2])
            minutes = String(digits[3 ..< 5])
        case 4:
            hours = String(digits[0 ..< 2])
            minutes = String(digits[2 ..< 4])
        case 2:
            hours = String(digits)
            minutes = "00"
        default:
            return nil
        }
        let ascii = { (part: String) in part.allSatisfy { ("0" ... "9").contains($0) } }
        guard ascii(hours), ascii(minutes), let h = Int(hours), let m = Int(minutes), m <= 59 else { return nil }
        let total = (first == "-" ? -1 : 1) * (h * 60 + m)
        return abs(total) <= 1080 ? total : nil
    }

    // MARK: Cursors

    private static let changeWalk = ChangeWalk { ChangeTokens.changed(since: $0) }
    private static let field = "|"
    private static let keysetWalk = "k"
    private static let tokenWalk = "t"

    /// `<epoch millis>|<localIdentifier>`.
    private struct KeysetCursor: Equatable {
        let epochMillis: Int64
        let localID: String

        var encoded: String { "\(epochMillis)|\(localID)" }

        /// A cursor this file did not write starts the walk again rather than being guessed at:
        /// starting again re-offers what the core holds, which is cheap; a guessed date skips.
        static func parse(_ text: String) -> KeysetCursor? {
            guard let at = text.firstIndex(of: "|"), let millis = Int64(text[..<at]) else { return nil }
            return KeysetCursor(epochMillis: millis, localID: String(text[text.index(after: at)...]))
        }
    }
}

/// THE CAPTURE OFFSETS DISCOVERY ALREADY OPENED A PHOTOGRAPH FOR, at the version it read, so
/// staging does not open it again. A photograph discovery could not read is not held.
final class DiscoveredOffsets: @unchecked Sendable {
    private let lock = NSLock()
    private var held: [String: (version: String, offset: Int?)] = [:]

    func note(_ offset: Int?, of identifier: String, version: String) {
        lock.lock()
        defer { lock.unlock() }
        held[identifier] = (version, offset)
    }

    func offset(of identifier: String, version: String, open: () async -> Int?) async -> Int? {
        if let known = known(identifier), known.version == version { return known.offset }
        return await open()
    }

    private func known(_ identifier: String) -> (version: String, offset: Int?)? {
        lock.lock()
        defer { lock.unlock() }
        return held[identifier]
    }
}

/// THE REFS OF A PHOTO LIBRARY ASSET (#1127, A20): what the core keeps as a stage's `os_ref` and
/// a deleter later gets back. The core reads only the part before the first `#`, so every ref of
/// one asset is one library item, offered for deletion whole or not at all. `#` cannot occur in a
/// `PHAsset` identifier (`<UUID>/L0/001`).
///
/// ```
///   <identifier>                a plain asset's original
///   <identifier>#pairedVideo    a Live Photo's movie
///   <identifier>#camera         what the camera wrote under an edit
///   <identifier>#r<millis>      an edited asset's render, read at that `modificationDate`
/// ```
enum LibraryRefs {
    static let pairedVideoSuffix = "#pairedVideo"
    static let cameraSuffix = "#camera"
    static let companionSuffix = "#companion"
    static let renditionMark = "#r"

    static func rendition(_ identifier: String, modifiedMillis: Int64) -> String {
        "\(identifier)\(renditionMark)\(modifiedMillis)"
    }

    static func camera(_ identifier: String) -> String { identifier + cameraSuffix }

    static func pairedVideo(_ identifier: String) -> String { identifier + pairedVideoSuffix }

    static func companion(_ identifier: String) -> String { identifier + companionSuffix }

    /// The asset a ref names: everything before the first `#`.
    static func identifier(of ref: String) -> String {
        ref.firstIndex(of: "#").map { String(ref[..<$0]) } ?? ref
    }

    /// The version a rendition's ref was read at, or nil for any other ref.
    static func witness(of ref: String) -> Int64? {
        guard let range = ref.range(of: renditionMark) else { return nil }
        return Int64(ref[range.upperBound...])
    }

    static func isRendition(_ ref: String) -> Bool { witness(of: ref) != nil }

    static func isCamera(_ ref: String) -> Bool { ref.hasSuffix(cameraSuffix) }

    static func isPairedVideo(_ ref: String) -> Bool { ref.hasSuffix(pairedVideoSuffix) }

    static func isCompanion(_ ref: String) -> Bool { ref.hasSuffix(companionSuffix) }

    static func isKnown(_ ref: String) -> Bool {
        let identifier = identifier(of: ref)
        guard !identifier.isEmpty else { return false }
        if isCamera(ref) { return ref == identifier + cameraSuffix }
        if isPairedVideo(ref) { return ref == identifier + pairedVideoSuffix }
        if isCompanion(ref) { return ref == identifier + companionSuffix }
        if let version = witness(of: ref) {
            return ref == rendition(identifier, modifiedMillis: version)
        }
        return !ref.isEmpty && !ref.contains("#")
    }
}

/// ONE WALK'S CHANGE LIST, kept between its pages. Its `newest` comes from the same read as its
/// identifiers, so a change recorded since is found by the walk after this one.
final class ChangeWalk: @unchecked Sendable {
    private let lock = NSLock()
    private let fetch: (String) -> ChangeTokens.Changes?
    private var held: (token: String, changes: ChangeTokens.Changes)?

    init(fetch: @escaping (String) -> ChangeTokens.Changes?) {
        self.fetch = fetch
    }

    func changes(since token: String, offered: Int) -> ChangeTokens.Changes? {
        lock.lock()
        defer { lock.unlock() }
        if offered > 0, let held, held.token == token { return held.changes }
        let fetched = fetch(token)
        held = fetched.map { (token, $0) }
        return fetched
    }

    func done() {
        lock.lock()
        defer { lock.unlock() }
        held = nil
    }
}

/// THE PERSISTENT CHANGE TOKEN, KEPT AS TEXT: archived and base64'd, since
/// `PHPersistentChangeToken` is opaque and `NSSecureCoding`.
enum ChangeTokens {
    struct Changes {
        /// Every asset the changes named, in the order Photos recorded them (additions first
        /// within one change), each where it was FIRST named, so a longer walk only appends.
        let identifiers: [String]
        let inserted: Set<String>
        let newest: String?
    }

    static func current() -> String? {
        encode(PHPhotoLibrary.shared().currentChangeToken)
    }

    static func encode(_ token: PHPersistentChangeToken) -> String? {
        (try? NSKeyedArchiver.archivedData(withRootObject: token, requiringSecureCoding: true))?.base64EncodedString()
    }

    static func decode(_ text: String) -> PHPersistentChangeToken? {
        guard let data = Data(base64Encoded: text) else { return nil }
        return try? NSKeyedUnarchiver.unarchivedObject(ofClass: PHPersistentChangeToken.self, from: data)
    }

    /// Nil when Photos will not answer: an expired token, which restarts the walk.
    static func changed(since text: String) -> Changes? {
        guard let token = decode(text),
              let changes = try? PHPhotoLibrary.shared().fetchPersistentChanges(since: token)
        else { return nil }
        var seen: [String] = []
        var known: Set<String> = []
        var inserted: Set<String> = []
        var newest: PHPersistentChangeToken?
        for change in changes {
            if let details = try? change.changeDetails(for: .asset) {
                // ONE CHANGE'S SET HAS NO ORDER; sorted, so a resumed page is the same page.
                for id in details.insertedLocalIdentifiers.sorted() {
                    inserted.insert(id)
                    if known.insert(id).inserted { seen.append(id) }
                }
                for id in details.updatedLocalIdentifiers.sorted() where known.insert(id).inserted {
                    seen.append(id)
                }
            }
            newest = change.changeToken
        }
        return Changes(identifiers: seen, inserted: inserted, newest: newest.flatMap(encode))
    }
}

/// Photos owns the callback queue, so blocking until its one queued slice is read keeps
/// backpressure off Swift's cooperative executor.
final class LibraryStream: @unchecked Sendable {
    enum First: Sendable {
        case data
        case inCloud
        case nothing
        case failed
        case cancelled
    }

    /// `PHPhotosError.networkAccessRequired`: the original is only in iCloud and the request said
    /// not to download it.
    private static let networkAccessRequired = 3164
    private static let buffered = 1
    static let sliceBytes = 512 * 1024

    var cancel: () -> Void = {}

    private let condition = NSCondition()
    private var chunks: [Data] = []
    private var peakBytes = 0

    var peakQueuedBytes: Int {
        condition.lock()
        defer { condition.unlock() }
        return peakBytes
    }
    private var first: First?
    private var ended = false
    private var broken = false
    private var closed = false
    private var pending = Data()

    /// Photos' data handler, on Photos' own queue. The data is COPIED: Photos may reuse it.
    func deliver(_ data: Data) {
        guard !data.isEmpty else { return }
        condition.lock()
        defer { condition.unlock() }
        if first == nil { first = .data }
        var offset = 0
        while offset < data.count {
            while chunks.count >= Self.buffered, !closed { condition.wait() }
            guard !closed else { return }
            let end = min(offset + Self.sliceBytes, data.count)
            chunks.append(data.subdata(in: offset..<end))
            peakBytes = max(peakBytes, chunks.reduce(0) { $0 + $1.count })
            offset = end
            condition.broadcast()
        }
    }

    /// Photos' completion handler: the end, or why there is no more. A read that BROKE fails the
    /// stage: a truncated original staged whole would be committed under the truncation's hash.
    func finish(_ error: Error?) {
        condition.lock()
        defer { condition.unlock() }
        if first == nil {
            let code = (error as NSError?)?.code
            // Only an empty, successful resource is absent; a provider error is unreadable.
            if code == Self.networkAccessRequired {
                first = .inCloud
            } else if error != nil {
                first = .failed
            } else {
                first = .nothing
            }
        }
        if error != nil { broken = true }
        ended = true
        condition.broadcast()
    }

    /// The first thing that happened: a chunk, the end, or an original only in iCloud.
    func first() async -> First {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .utility).async {
                self.condition.lock()
                while self.first == nil, !self.closed { self.condition.wait() }
                let first = self.first ?? (self.closed ? .cancelled : .nothing)
                self.condition.unlock()
                continuation.resume(returning: first)
            }
        }
    }

    /// At most `max` bytes, empty at the end; throws when Photos broke off the read.
    func read(max: Int) async throws -> Data {
        if pending.isEmpty {
            pending = try await next()
            if pending.isEmpty { return Data() }
        }
        if pending.count <= max {
            defer { pending = Data() }
            return pending
        }
        let slice = Data(pending.prefix(max))
        pending = pending.dropFirst(max)
        return slice
    }

    private func next() async throws -> Data {
        let result: Result<Data, Error> = await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .utility).async {
                self.condition.lock()
                while self.chunks.isEmpty, !self.ended, !self.closed { self.condition.wait() }
                let outcome: Result<Data, Error>
                if !self.chunks.isEmpty {
                    outcome = .success(self.chunks.removeFirst())
                    self.condition.broadcast()
                } else if self.broken || self.closed {
                    outcome = .failure(CocoaError(.fileReadUnknown))
                } else {
                    outcome = .success(Data())
                }
                self.condition.unlock()
                continuation.resume(returning: outcome)
            }
        }
        return try result.get()
    }

    /// Cannot fail: it runs on every path out of a stage.
    func close() {
        condition.lock()
        let wasClosed = closed
        closed = true
        chunks.removeAll()
        condition.broadcast()
        let shouldCancel = !wasClosed && !ended
        condition.unlock()
        if shouldCancel { cancel() }
    }
}
#endif
