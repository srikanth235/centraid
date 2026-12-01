import CoreImage
import Foundation
import ImageIO

/// Draws an edited copy (`ShellRenderEdit`): flip, turn, then crop in thousandths of the turned
/// frame, and a JPEG at 0.92. Decoded from the bytes, not the path: a held file is named by its
/// digest and has no extension, so only ImageIO's sniffing can tell its type.
enum PhotoEditRenderer {
    static func render(_ edit: Centraid_Core_V1_ShellRenderEdit) -> Centraid_Core_V1_ShellPickedItem? {
        guard let bytes = try? Data(contentsOf: URL(fileURLWithPath: edit.path)),
              let decoded = CIImage(data: bytes, options: [.applyOrientationProperty: true])
        else { return nil }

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

        let space = image.colorSpace ?? CGColorSpace(name: CGColorSpace.sRGB)!
        let quality = CIImageRepresentationOption(rawValue: kCGImageDestinationLossyCompressionQuality as String)
        guard let jpeg = CIContext().jpegRepresentation(of: image, colorSpace: space, options: [quality: 0.92])
        else { return nil }
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("room-picks", isDirectory: true)
        let file = directory.appendingPathComponent("edit-\(UUID().uuidString).jpg")
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            try jpeg.write(to: file, options: .atomic)
        } catch {
            return nil
        }
        var item = Centraid_Core_V1_ShellPickedItem()
        item.path = file.path
        item.name = edit.name
        item.mediaType = "image/jpeg"
        item.size = UInt64(jpeg.count)
        return item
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
