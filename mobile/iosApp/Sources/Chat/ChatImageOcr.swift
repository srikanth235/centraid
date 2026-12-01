import Foundation
import ImageIO
import UniformTypeIdentifiers
import Vision

enum ChatImageOcr {
    static func prepare(_ pick: Centraid_Core_V1_ShellPickedItem) async -> Centraid_Core_V1_ShellPickedItem? {
        guard !pick.path.isEmpty else { return nil }
        return await Task.detached(priority: .userInitiated) {
            let url = URL(fileURLWithPath: pick.path) as CFURL
            guard let source = CGImageSourceCreateWithURL(url, nil),
                  let image = thumbnail(source, edge: 2048),
                  let preview = thumbnail(source, edge: 448) else { return nil }
            let data = NSMutableData()
            guard let output = CGImageDestinationCreateWithData(data, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
            CGImageDestinationAddImage(output, preview, [kCGImageDestinationLossyCompressionQuality: 0.9] as CFDictionary)
            guard CGImageDestinationFinalize(output) else { return nil }
            var item = Centraid_Core_V1_ShellPickedItem()
            item.name = pick.name
            item.mediaType = "image/jpeg"
            item.chatImage = data as Data
            item.size = UInt64(data.length)
            item.ocrLines = recognize(image)
            return item
        }.value
    }

    private static func thumbnail(_ source: CGImageSource, edge: Int) -> CGImage? {
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: edge,
            kCGImageSourceCreateThumbnailWithTransform: true,
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    }

    private static func recognize(_ image: CGImage) -> [String] {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        do { try VNImageRequestHandler(cgImage: image).perform([request]) } catch { return [] }
        return (request.results ?? []).compactMap {
            let text = $0.topCandidates(1).first?.string.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            return text.isEmpty ? nil : text
        }
    }
}
