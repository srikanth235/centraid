import Foundation
import Vision

/// On-device Vision OCR helper for photo attachments sent to Chat.
/// Runs off the main thread and returns top-to-bottom recognised lines
/// to populate `AssistAttachment.ocrLines` before sending a turn.
enum ChatImageOcr {
    static func recognizeLines(from imageData: Data) async -> [String] {
        guard !imageData.isEmpty else { return [] }
        return await Task.detached(priority: .userInitiated) {
            Self.recognizeLinesSync(from: imageData)
        }.value
    }

    static func makeImageAttachment(
        imageData: Data,
        mime: String,
        label: String
    ) async -> Centraid_Core_V1_AssistAttachment {
        let lines = await recognizeLines(from: imageData)
        var attachment = Centraid_Core_V1_AssistAttachment()
        var bytes = Centraid_Core_V1_AssistImageBytes()
        bytes.content = imageData
        bytes.mime = mime
        attachment.imageBytes = bytes
        attachment.label = label
        attachment.ocrLines = lines
        return attachment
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
