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
                DocPreviewTextImage(text: lines, bottomInset: textBottomInset)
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

private struct DocPreviewTextImage: View {
    let text: String
    let bottomInset: CGFloat

    @Environment(\.displayScale) private var displayScale
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var preview: CGImage?

    private var boundedText: String {
        String(text.prefix(1_024))
            .split(separator: "\n", omittingEmptySubsequences: false)
            .prefix(8)
            .joined(separator: "\n")
    }

    var body: some View {
        GeometryReader { geometry in
            Group {
                if let preview {
                    Image(decorative: preview, scale: displayScale)
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                        .frame(width: geometry.size.width, height: geometry.size.height, alignment: .topLeading)
                } else {
                    Color.clear
                }
            }
            .task(id: "\(boundedText)|\(geometry.size.width)|\(geometry.size.height)|\(displayScale)|\(colorScheme)|\(dynamicTypeSize)") {
                guard geometry.size.width > 0, geometry.size.height > 0 else { return }
                preview = nil
                let page = Text(boundedText)
                    .kitType(.badge)
                    .foregroundStyle(Surface.body)
                    .environment(\.colorScheme, colorScheme)
                    .environment(\.dynamicTypeSize, dynamicTypeSize)
                    .frame(width: geometry.size.width, alignment: .topLeading)
                    .fixedSize(horizontal: false, vertical: true)
                let renderer = ImageRenderer(content: page)
                renderer.scale = displayScale
                guard let image = renderer.cgImage, !Task.isCancelled else { return }
                preview = image
            }
        }
        .padding(10)
        .padding(.bottom, bottomInset)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Surface.card)
        .accessibilityHidden(true)
    }
}
