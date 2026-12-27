import AVFoundation
import Foundation
import ImageIO
import UniformTypeIdentifiers

/// AN ORIGINAL ON ITS WAY OUT OF THE VAULT (#1135): one file for the archive of everything, or a copy for
/// the share sheet. Rust says which file and whether it may carry its location; this does what only the
/// platform can: copy the original out of the phone's library, and take the place out of the bytes.
///
/// **THE LOCATION IS TAKEN OUT OF THE BYTES, OR NOTHING IS SENT** (#816). A place left out of the words
/// while the file still carries its coordinates discloses it anyway. A photograph is COPIED through ImageIO,
/// the encoded image and not a re-encode (a PNG is written again without loss), and is handed its own metadata
/// less the place: `kCGImageMetadataShouldExcludeGPS` alone drops every tag of a JPEG and none of a HEIC. A
/// video is re-muxed with the sharing metadata filter. A file that holds no location goes as it is, and one
/// that still holds it after that is refused.
///
/// Android's twin is `screens/PhotoShelfCopies.kt`.
enum ShelfCopyExport {
    enum Failure: Swift.Error, Equatable {
        case unreadable, location, storageFull

        var reason: String {
            switch self {
            case .unreadable: EffectReason.unreadable
            case .location: EffectReason.location
            case .storageFull: EffectReason.storageFull
            }
        }
    }

    /// One item of a share as a file under its own name in `folder`, which the caller removes.
    static func copy(_ item: Centraid_Core_V1_ShellShareItem, in folder: URL) async throws -> URL {
        var source = item.path
        if !item.osRef.isEmpty {
            guard let file = await PhoneLibrary.exportOriginal(ref: item.osRef) else { throw Failure.unreadable }
            source = file.path
        }
        defer { if !item.osRef.isEmpty { try? FileManager.default.removeItem(atPath: source) } }
        let named: URL
        do {
            named = try DocumentPreview.link(source, as: item.name, mediaType: item.mediaType, in: folder)
        } catch {
            throw EffectReason.ofWrite(error, otherwise: "") == EffectReason.storageFull ? Failure.storageFull : .unreadable
        }
        return item.stripLocation ? try await withoutLocation(named, mediaType: item.mediaType) : named
    }

    /// `file` itself when it holds no location, else a copy of it without one under the same name.
    static func withoutLocation(_ file: URL, mediaType: String) async throws -> URL {
        let video = mediaType.hasPrefix("video/")
        let locates = video ? await videoHasLocation(file, mediaType: mediaType) : imageHasLocation(file)
        guard let locates else { throw Failure.location }
        guard locates else { return file }
        let folder = file.deletingLastPathComponent().appendingPathComponent("clean", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let clean = folder.appendingPathComponent(file.lastPathComponent)
        let copied = video
            ? await copyVideoWithoutLocation(from: file, to: clean, mediaType: mediaType)
            : copyImageWithoutLocation(from: file, to: clean)
        let left = video ? await videoHasLocation(clean, mediaType: mediaType) : imageHasLocation(clean)
        guard copied, left == false else { throw lacksRoom(for: file) ? Failure.storageFull : .location }
        try? FileManager.default.removeItem(at: file)
        return clean
    }

    /// Stream one immutable library original into the Rust-owned stage receipt.
    static func archiveOriginal(
        _ export: Centraid_Core_V1_ExportOriginals,
        core: any ScreenCore
    ) async -> Centraid_Core_V1_EffectResult.OneOf_Outcome {
        switch await PhoneLibrary.stageArchiveOriginal(
            ref: export.exportOsRef,
            jobID: export.exportJobID,
            photoID: export.exportPhotoID,
            hash: export.exportContentHash,
            byteSize: export.exportByteSize,
            mediaType: export.exportMediaType,
            core: core
        ) {
        case .unavailable:
            return archiveOutcome(.unavailable)
        case let .staged(stageID):
            return archiveOutcome(.staged, stageID: stageID)
        case .unreadable:
            return archiveOutcome(.unreadable)
        }
    }

    private static func archiveOutcome(
        _ disposition: Centraid_Core_V1_OriginalsExported.ArchiveDisposition,
        stageID: String = ""
    ) -> Centraid_Core_V1_EffectResult.OneOf_Outcome {
        .originalsExported(.with {
            $0.archiveDisposition = disposition
            $0.archiveStageID = stageID
        })
    }

    /// Whether a photograph's own metadata says where it was taken; nil when it does not open.
    static func imageHasLocation(_ file: URL) -> Bool? {
        guard let image = CGImageSourceCreateWithURL(file as CFURL, nil), CGImageSourceGetCount(image) > 0 else { return nil }
        for index in 0..<CGImageSourceGetCount(image) {
            guard let properties = CGImageSourceCopyPropertiesAtIndex(image, index, nil) as? [CFString: Any] else { return nil }
            if let gps = properties[kCGImagePropertyGPSDictionary] as? [CFString: Any], !gps.isEmpty { return true }
            if let iptc = properties[kCGImagePropertyIPTCDictionary] as? [String: Any],
               iptc.keys.contains(where: isLocationField) { return true }
            if let metadata = CGImageSourceCopyMetadataAtIndex(image, index, nil), !locationPaths(in: metadata).isEmpty { return true }
        }
        return false
    }

    private static func copyImageWithoutLocation(from source: URL, to target: URL) -> Bool {
        guard
            let image = CGImageSourceCreateWithURL(source as CFURL, nil),
            let type = CGImageSourceGetType(image),
            let destination = CGImageDestinationCreateWithURL(target as CFURL, type, 1, nil)
        else { return false }
        if type as String == UTType.png.identifier {
            CGImageDestinationAddImageFromSource(destination, image, 0, [kCGImagePropertyGPSDictionary: kCFNull as Any] as CFDictionary)
            return CGImageDestinationFinalize(destination)
        }
        guard let kept = metadataWithoutLocation(image) else { return false }
        let options = [kCGImageDestinationMetadata: kept, kCGImageMetadataShouldExcludeGPS: true] as CFDictionary
        return CGImageDestinationCopyImageSource(destination, image, options, nil)
    }

    private static func metadataWithoutLocation(_ image: CGImageSource) -> CGImageMetadata? {
        guard let whole = CGImageSourceCopyMetadataAtIndex(image, 0, nil),
              let kept = CGImageMetadataCreateMutableCopy(whole) else { return nil }
        for place in locationPaths(in: whole) { CGImageMetadataRemoveTagWithPath(kept, nil, place) }
        return kept
    }

    private static func isLocationField(_ name: String) -> Bool {
        switch name.lowercased() {
        case "city", "state", "provincestate", "province/state", "country", "countrycode", "countryname",
             "countryprimarylocationcode", "countryprimarylocationname", "worldregion", "sublocation",
             "location", "locationcreated", "locationshown", "locationid", "locationname",
             "contentlocationcode", "contentlocationname":
            return true
        default:
            return name.hasPrefix("GPS")
        }
    }

    private static func locationPaths(in metadata: CGImageMetadata) -> [CFString] {
        var places: [CFString] = []
        CGImageMetadataEnumerateTagsUsingBlock(metadata, nil, nil) { path, tag in
            if let name = CGImageMetadataTagCopyName(tag), isLocationField(name as String) { places.append(path) }
            return true
        }
        return places
    }

    private static func asset(_ file: URL, mediaType: String) -> AVURLAsset {
        AVURLAsset(url: file, options: mediaType.isEmpty ? [:] : [AVURLAssetOverrideMIMETypeKey: mediaType])
    }

    private static let places: Set<AVMetadataIdentifier> = [
        .commonIdentifierLocation, .quickTimeMetadataLocationISO6709, .quickTimeUserDataLocationISO6709,
        .identifier3GPUserDataLocation,
    ]

    /// Whether a video's own metadata says where it was taken; nil when it does not open.
    static func videoHasLocation(_ file: URL, mediaType: String) async -> Bool? {
        let asset = asset(file, mediaType: mediaType)
        guard let formats = try? await asset.load(.availableMetadataFormats) else { return nil }
        for format in formats {
            guard let items = try? await asset.loadMetadata(for: format) else { return nil }
            if items.contains(where: { $0.identifier.map(places.contains) ?? false }) { return true }
        }
        return false
    }

    /// A video, re-muxed (never re-encoded) with the sharing filter, which drops location and the
    /// device's own identifiers.
    private static func copyVideoWithoutLocation(from source: URL, to target: URL, mediaType: String) async -> Bool {
        guard let session = AVAssetExportSession(
            asset: asset(source, mediaType: mediaType),
            presetName: AVAssetExportPresetPassthrough
        ) else { return false }
        session.outputURL = target
        session.outputFileType = ["mp4", "m4v"].contains(target.pathExtension.lowercased()) ? .mp4 : .mov
        session.metadataItemFilter = AVMetadataItemFilter.forSharing()
        await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in
            session.exportAsynchronously { done.resume() }
        }
        return session.status == .completed
    }

    private static func lacksRoom(for source: URL) -> Bool {
        let free = try? FileManager.default.temporaryDirectory
            .resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
            .volumeAvailableCapacityForImportantUsage
        let size = (try? source.resourceValues(forKeys: [.fileSizeKey]))?.fileSize
        guard let free, let size else { return false }
        return free < Int64(size)
    }
}
