import Foundation
import ImageIO
import Photos

/// Makes the edited copy a `ShellRenderEdit` asks for, beside the original it never writes to.
enum PhotoEditRenderer {
    enum Failure: Error, Equatable {
        case cancelled
        case because(String)
    }

    private static let quality = 0.92

    /// The image at `path` the right way up and no longer than `edge`, with none of its metadata.
    static func bounded(path: String, edge: Int) -> CGImage? {
        guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil) else { return nil }
        return CGImageSourceCreateThumbnailAtIndex(source, 0, [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: edge,
        ] as CFDictionary)
    }

    /// The photo's upright pixels, without decoding it.
    static func measured(path: String) -> PhotoEditPlan.Pixels? {
        guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
              let looks = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = (looks[kCGImagePropertyPixelWidth] as? NSNumber)?.intValue,
              let height = (looks[kCGImagePropertyPixelHeight] as? NSNumber)?.intValue,
              width > 0, height > 0 else { return nil }
        let orientation = (looks[kCGImagePropertyOrientation] as? NSNumber)?.intValue ?? 1
        return PhotoEditPlan.upright(orientation, stored: PhotoEditPlan.Pixels(width: width, height: height)).photo
    }

    private static let mediaTypes = ["jpg": "image/jpeg", "mp4": "video/mp4", "mov": "video/quicktime"]

    static func render(
        _ edit: Centraid_Core_V1_ShellRenderEdit, progress: @escaping @Sendable (UInt32) -> Void
    ) async -> Result<Centraid_Core_V1_ShellPickedItem, Failure> {
        guard edit.path.isEmpty != edit.osRef.isEmpty else { return .failure(.because(EffectReason.unreadable)) }
        do {
            try Task.checkCancellation()
            let target = try newFile(edit.hasCut ? FilmRenderer.ending(edit) : "jpg")
            var kept = false
            defer { if !kept { try? FileManager.default.removeItem(at: target) } }
            if edit.hasCut {
                try await FilmRenderer.write(edit, to: target, progress: progress)
            } else {
                try await photo(edit, to: target)
            }
            try Task.checkCancellation()
            let size = try FileManager.default.attributesOfItem(atPath: target.path)[.size] as? NSNumber
            guard let size, size.uint64Value > 0 else { throw Failure.because(EffectReason.failed) }
            kept = true
            return .success(.with {
                $0.path = target.path
                $0.name = edit.name
                $0.mediaType = mediaTypes[target.pathExtension] ?? ""
                $0.size = size.uint64Value
            })
        } catch let failure as Failure {
            return .failure(failure)
        } catch FilmRenderer.Failure.unreadable {
            return .failure(.because(EffectReason.unreadable))
        } catch FilmRenderer.Failure.storageFull {
            return .failure(.because(EffectReason.storageFull))
        } catch PhotoPixels.Failure.cancelled {
            return .failure(.cancelled)
        } catch PhotoPixels.Failure.storageFull {
            return .failure(.because(EffectReason.storageFull))
        } catch PhotoPixels.Failure.unreadable {
            return .failure(.because(EffectReason.unreadable))
        } catch is CancellationError {
            return .failure(.cancelled)
        } catch {
            return .failure(.because(EffectReason.ofWrite(error, otherwise: EffectReason.failed)))
        }
    }

    private static func newFile(_ end: String) throws -> URL {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("room-picks", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return folder.appendingPathComponent("edit-\(UUID().uuidString).\(end)")
    }

    private static func photo(_ edit: Centraid_Core_V1_ShellRenderEdit, to target: URL) async throws {
        let held = edit.osRef.isEmpty ? nil : try await libraryOriginal(edit.osRef)
        defer { withExtendedLifetime(held) {} }
        let original = held?.fullSizeImageURL ?? URL(fileURLWithPath: edit.path)
        guard let source = CGImageSourceCreateWithURL(original as CFURL, nil) else {
            throw Failure.because(EffectReason.unreadable)
        }
        let colours = PhotoColours(edit.colours)
        let read = try PhotoPixels.read(source, keepsSpace: colours.unchanged, stopped: { Task.isCancelled })
        let upright = PhotoEditPlan.upright(read.orientation, stored: read.pixels.size)
        let plan = PhotoEditPlan(edit)
        let finished = edit.outWidth > 0 && edit.outHeight > 0
            ? PhotoEditPlan.Pixels(width: Int(edit.outWidth), height: Int(edit.outHeight))
            : plan.saved(upright.photo, video: false)
        let bands = PhotoBands(
            read.pixels,
            placed: upright.transform.concatenating(plan.placement(upright.photo, onto: finished)),
            finished: finished,
            colours: colours,
            marks: edit.drawing.marks.map(PhotoMark.init),
            stopped: { Task.isCancelled }
        )
        guard let bands, bands.write(to: target, quality: quality) else {
            try Task.checkCancellation()
            throw Failure.because(roomLeft(at: target) ? EffectReason.failed : EffectReason.storageFull)
        }
    }

    static let leastRoom: Int64 = 64 * 1_024 * 1_024

    private static func roomLeft(at file: URL) -> Bool {
        let folder = file.deletingLastPathComponent()
        let left = try? folder.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
        return (left?.volumeAvailableCapacityForImportantUsage ?? .max) > leastRoom
    }

    static func asset(_ ref: String) -> PHAsset? {
        guard LibraryRefs.isKnown(ref) else { return nil }
        let access = PHPhotoLibrary.authorizationStatus(for: .readWrite)
        guard access == .authorized || access == .limited,
              let asset = PHAsset.fetchAssets(
                withLocalIdentifiers: [LibraryRefs.identifier(of: ref)], options: nil
              ).firstObject,
              LibraryRefs.witness(of: ref).map({ $0 == PhoneLibrary.modifiedMillis(of: asset) }) ?? true
        else { return nil }
        return asset
    }

    /// The library's own file, readable for as long as the returned input is held.
    private static func libraryOriginal(_ ref: String) async throws -> PHContentEditingInput {
        guard let asset = asset(ref) else { throw Failure.because(EffectReason.unreadable) }
        let options = PHContentEditingInputRequestOptions()
        options.isNetworkAccessAllowed = false
        options.canHandleAdjustmentData = { _ in LibraryRefs.isCamera(ref) }
        let input: PHContentEditingInput? = await withCheckedContinuation { continuation in
            asset.requestContentEditingInput(with: options) { input, _ in
                nonisolated(unsafe) let input = input
                continuation.resume(returning: input)
            }
        }
        try Task.checkCancellation()
        guard let input, input.fullSizeImageURL != nil, self.asset(ref) != nil else {
            throw Failure.because(EffectReason.unreadable)
        }
        return input
    }
}

extension PhotoEditPlan {
    init(_ edit: Centraid_Core_V1_ShellRenderEdit) {
        self.init(
            quarters: Int(edit.quarters % 4),
            straighten: Int(edit.straighten),
            flipped: edit.flipHorizontal,
            crop: Crop(
                x: Int(edit.cropXMilli), y: Int(edit.cropYMilli), w: Int(edit.cropWMilli), h: Int(edit.cropHMilli)
            )
        )
    }

    init(_ stage: Centraid_Core_V1_RoomPhotoCrop, whole: Bool) {
        self.init(
            quarters: Int(stage.quarters % 4),
            straighten: Int(stage.straighten),
            flipped: stage.flipHorizontal,
            crop: whole ? Crop() : Crop(
                x: Int(stage.cropXMilli), y: Int(stage.cropYMilli), w: Int(stage.cropWMilli), h: Int(stage.cropHMilli)
            )
        )
    }
}

extension PhotoColours {
    init(_ sent: Centraid_Core_V1_RoomPhotoColours) {
        guard sent.matrix.count == 20, sent.curve.count == 256 else { return }
        matrix = sent.matrix
        curve = Array(sent.curve)
        unchanged = sent.unchanged
    }
}

extension PhotoMark {
    init(_ sent: Centraid_Core_V1_RoomPhotoMark) {
        rgb = sent.rgb
        opacity = CGFloat(sent.opacityPercent) / 100
        switch sent.kind {
        case .stroke(let stroke)?:
            let points = stride(from: 0, to: stroke.points.count - 1, by: 2).map {
                CGPoint(x: CGFloat(stroke.points[$0]), y: CGFloat(stroke.points[$0 + 1]))
            }
            kind = .stroke(points: points, width: CGFloat(stroke.width))
        case .words(let words)?:
            kind = .words(
                words.text, centre: CGPoint(x: CGFloat(words.x), y: CGFloat(words.y)), size: CGFloat(words.size)
            )
        case nil:
            kind = .stroke(points: [], width: 0)
        }
    }
}
