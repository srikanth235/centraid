import CoreImage
import Foundation
import ImageIO
import Photos
import UIKit

/// Draws an edited copy (`ShellRenderEdit`): flip, turn, then crop in thousandths of the turned
/// frame, and a JPEG at 0.92. The local image decoder sniffs the file contents, not its extension.
enum PhotoEditRenderer {
    private static let maximumEditPixels: Int64 = 24_000_000
    private static let maximumOutputBytes: UInt64 = 500_000_000
    /// The longest side read for a picture saved small, enough for the least crop of it.
    private static let smallEdge = 4_096

    /// The image at `path` the right way up and no longer than `edge`, with none of its metadata.
    static func bounded(path: String, edge: Int) -> CGImage? {
        guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil) else { return nil }
        return CGImageSourceCreateThumbnailAtIndex(source, 0, [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: edge,
        ] as CFDictionary)
    }

    static func render(_ edit: Centraid_Core_V1_ShellRenderEdit) async -> Centraid_Core_V1_ShellPickedItem? {
        guard !Task.isCancelled, edit.path.isEmpty != edit.osRef.isEmpty else { return nil }
        let decoded: CIImage
        let small = edit.outWidth > 0 && edit.outHeight > 0
        if small, !edit.path.isEmpty {
            guard let local = bounded(path: edit.path, edge: smallEdge) else { return nil }
            decoded = CIImage(cgImage: local)
        } else if !edit.path.isEmpty {
            guard let local = CIImage(
                contentsOf: URL(fileURLWithPath: edit.path),
                options: [.applyOrientationProperty: true]
            ) else { return nil }
            decoded = local
        } else {
            guard let original = await localPhotoImage(ref: edit.osRef, edge: small ? smallEdge : nil), !Task.isCancelled,
                  let cgImage = original.cgImage else { return nil }
            decoded = CIImage(cgImage: cgImage).oriented(forExifOrientation: Self.exifOrientation(original.imageOrientation))
        }
        guard !Task.isCancelled,
              decoded.extent.width > 0, decoded.extent.height > 0,
              decoded.extent.width * decoded.extent.height <= CGFloat(maximumEditPixels) else { return nil }

        var image = decoded.transformed(
            by: CGAffineTransform(translationX: -decoded.extent.minX, y: -decoded.extent.minY)
        )
        let centre = CGPoint(x: image.extent.midX, y: image.extent.midY)
        func about(_ transform: CGAffineTransform) -> CGAffineTransform {
            CGAffineTransform(translationX: -centre.x, y: -centre.y)
                .concatenating(transform)
                .concatenating(CGAffineTransform(translationX: centre.x, y: centre.y))
        }
        if edit.flipHorizontal {
            image = image.transformed(by: about(CGAffineTransform(scaleX: -1, y: 1)))
        }
        let degrees = Int(edit.quarters % 4) * 90 + Int(edit.straighten)
        if degrees != 0 {
            // Core Image's y axis points up, so a clockwise turn is a negative angle.
            image = image.transformed(by: about(CGAffineTransform(rotationAngle: -CGFloat(degrees) * .pi / 180)))
        }
        // Rounded, not `integral`: integral grows the frame by a transparent pixel on each side.
        let extent = image.extent
        let frame = CGRect(
            x: extent.minX.rounded(),
            y: extent.minY.rounded(),
            width: extent.width.rounded(),
            height: extent.height.rounded()
        )
        let crop = cropPixels(edit, width: Int(frame.width), height: Int(frame.height))
        image = image.cropped(to: CGRect(
            x: frame.minX + CGFloat(crop.x),
            y: frame.maxY - CGFloat(crop.y + crop.h),
            width: CGFloat(crop.w),
            height: CGFloat(crop.h)
        ))
        if small {
            guard let sized = resized(image, width: CGFloat(edit.outWidth), height: CGFloat(edit.outHeight)) else { return nil }
            image = sized
        }

        let space = image.colorSpace ?? CGColorSpace(name: CGColorSpace.sRGB)!
        let quality = CIImageRepresentationOption(rawValue: kCGImageDestinationLossyCompressionQuality as String)
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("room-picks", isDirectory: true)
        let file = directory.appendingPathComponent("edit-\(UUID().uuidString).jpg")
        var keepOutput = false
        defer { if !keepOutput { try? FileManager.default.removeItem(at: file) } }
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            try CIContext().writeJPEGRepresentation(
                of: image,
                to: file,
                colorSpace: space,
                options: [quality: 0.92]
            )
        } catch {
            return nil
        }
        guard !Task.isCancelled,
              let size = try? FileManager.default.attributesOfItem(atPath: file.path)[.size] as? NSNumber,
              size.uint64Value > 0, size.uint64Value <= maximumOutputBytes else { return nil }
        keepOutput = true
        var item = Centraid_Core_V1_ShellPickedItem()
        item.path = file.path
        item.name = edit.name
        item.mediaType = "image/jpeg"
        item.size = size.uint64Value
        return item
    }

    private static func resized(_ image: CIImage, width: CGFloat, height: CGFloat) -> CIImage? {
        let from = image.extent
        guard from.width > 0, from.height > 0, let scale = CIFilter(name: "CILanczosScaleTransform") else { return nil }
        let ratio = height / from.height
        let origin = CGAffineTransform(translationX: -from.minX, y: -from.minY)
        scale.setValue(image.transformed(by: origin).clampedToExtent(), forKey: kCIInputImageKey)
        scale.setValue(ratio, forKey: kCIInputScaleKey)
        scale.setValue(width / (from.width * ratio), forKey: kCIInputAspectRatioKey)
        return scale.outputImage?.cropped(to: CGRect(x: 0, y: 0, width: width, height: height))
    }

    private static func localPhotoImage(ref: String, edge: Int?) async -> UIImage? {
        guard LibraryRefs.isKnown(ref) else { return nil }
        let status = PHPhotoLibrary.authorizationStatus(for: .readWrite)
        guard status == .authorized || status == .limited,
              let asset = PHAsset.fetchAssets(
                withLocalIdentifiers: [LibraryRefs.identifier(of: ref)], options: nil
              ).firstObject,
              edge != nil || Int64(asset.pixelWidth) * Int64(asset.pixelHeight) <= maximumEditPixels,
              LibraryRefs.witness(of: ref).map({ $0 == PhoneLibrary.modifiedMillis(of: asset) }) ?? true else {
            return nil
        }
        let options = PHImageRequestOptions()
        options.version = .original
        options.deliveryMode = .highQualityFormat
        options.resizeMode = edge == nil ? .none : .exact
        options.isNetworkAccessAllowed = false
        let manager = PHImageManager.default()
        let request = PhotoImageRequest()
        let image: UIImage? = await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                request.install(continuation)
                let id = manager.requestImage(
                    for: asset,
                    targetSize: edge.map { CGSize(width: $0, height: $0) }
                        ?? CGSize(width: asset.pixelWidth, height: asset.pixelHeight),
                    contentMode: .aspectFit,
                    options: options
                ) { image, info in
                    guard info?[PHImageResultIsDegradedKey] as? Bool != true else { return }
                    request.finish(image)
                }
                request.setRequestID(id) { requestID in
                    Task { @MainActor in PHImageManager.default().cancelImageRequest(requestID) }
                }
            }
        } onCancel: {
            request.cancel()
        }
        guard !Task.isCancelled,
              PHPhotoLibrary.authorizationStatus(for: .readWrite) == status,
              let current = PHAsset.fetchAssets(
                withLocalIdentifiers: [LibraryRefs.identifier(of: ref)], options: nil
              ).firstObject,
              LibraryRefs.witness(of: ref).map({ $0 == PhoneLibrary.modifiedMillis(of: current) }) ?? true else {
            return nil
        }
        return image
    }

    private static func exifOrientation(_ orientation: UIImage.Orientation) -> Int32 {
        switch orientation {
        case .up: 1
        case .upMirrored: 2
        case .down: 3
        case .downMirrored: 4
        case .leftMirrored: 5
        case .right: 6
        case .rightMirrored: 7
        case .left: 8
        @unknown default: 1
        }
    }

    /// Whole pixels, rounded half up and kept inside the frame, at least a tenth of each side.
    static func cropPixels(_ edit: Centraid_Core_V1_ShellRenderEdit, width: Int, height: Int)
        -> (x: Int, y: Int, w: Int, h: Int)
    {
        let cw = min(1, max(0.1, Double(edit.cropWMilli) / 1000))
        let ch = min(1, max(0.1, Double(edit.cropHMilli) / 1000))
        let cx = min(1 - cw, max(0, Double(edit.cropXMilli) / 1000))
        let cy = min(1 - ch, max(0, Double(edit.cropYMilli) / 1000))
        func halfUp(_ value: Double) -> Int { Int((value + 0.5).rounded(.down)) }
        let w = max(1, halfUp(cw * Double(width)))
        let h = max(1, halfUp(ch * Double(height)))
        let x = min(max(0, width - w), max(0, halfUp(cx * Double(width))))
        let y = min(max(0, height - h), max(0, halfUp(cy * Double(height))))
        return (x, y, min(w, width), min(h, height))
    }
}
