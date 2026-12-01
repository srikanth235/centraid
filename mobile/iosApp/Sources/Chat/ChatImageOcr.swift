import Foundation
import Vision

/// A picked photo's text, read on the phone with Vision for Chat: nothing leaves the phone.
enum ChatImageOcr {
    static func withLines(_ items: [Centraid_Core_V1_ShellPickedItem]) async -> [Centraid_Core_V1_ShellPickedItem] {
        var read: [Centraid_Core_V1_ShellPickedItem] = []
        for var item in items {
            if item.mediaType.hasPrefix("image/"), let data = try? Data(contentsOf: URL(fileURLWithPath: item.path)) {
                item.ocrLines = await recognizeLines(from: data)
            }
            read.append(item)
        }
        return read
    }

    static func recognizeLines(from imageData: Data) async -> [String] {
        guard !imageData.isEmpty else { return [] }
        return await Task.detached(priority: .userInitiated) {
            Self.recognizeLinesSync(from: imageData)
        }.value
    }

    private static func recognizeLinesSync(from imageData: Data) -> [String] {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.usesLanguageCorrection = true
        let handler = VNImageRequestHandler(data: imageData, options: [:])
        do {
            try handler.perform([request])
        } catch {
            return []
        }
        let observations = request.results ?? []
        return observations.compactMap { observation in
            let text = observation.topCandidates(1).first?.string
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            return text.isEmpty ? nil : text
        }
    }
}
