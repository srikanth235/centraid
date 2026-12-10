import SwiftUI

/// A document's own bytes drawn over its glyph: the picture or PDF first page, or the first lines of its text.
/// Nothing draws while it loads or when it cannot be read, so the glyph underneath stays.
struct DocPreviewView: View {
    let thumb: Centraid_Core_V1_RoomThumb
    var picturesOnly = false
    var textBottomInset: CGFloat = 0
    var fitPicture = false

    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.roomDocumentFile) private var documentFile
    @State private var picture: String?
    @State private var lines: String?

    var body: some View {
        Group {
            if let picture {
                ContentImage(path: picture, fit: fitPicture)
                    .padding(fitPicture ? 10 : 0)
                    .background(fitPicture ? Surface.card : Color.clear)
            } else if typeSize < Theme.reflowSize, !picturesOnly, let lines = lines ?? (thumb.text.isEmpty ? nil : thumb.text) {
                Text(lines)
                    .kitType(.badge)
                    .foregroundStyle(Surface.body)
                    .lineLimit(4)
                    .minimumScaleFactor(0.85)
                    .padding(10)
                    .padding(.bottom, textBottomInset)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                    .background(Surface.card)
            }
        }
        .task(id: thumb.contentHash) {
            guard thumb.text.isEmpty, !thumb.contentHash.isEmpty, let documentFile else { return }
            guard !picturesOnly || thumb.mediaType.hasPrefix("image/") else { return }
            guard let path = await documentFile(thumb.contentHash), !Task.isCancelled else { return }
            let type = thumb.mediaType
            if type.hasPrefix("image/") || type == "application/pdf" {
                picture = path
            } else if type.hasPrefix("text/"), let handle = FileHandle(forReadingAtPath: path) {
                defer { try? handle.close() }
                let head = handle.readData(ofLength: 1024)
                lines = String(decoding: head, as: UTF8.self).split(separator: "\n", omittingEmptySubsequences: false).prefix(8).joined(separator: "\n")
            }
        }
    }
}
