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
    private struct Source: Hashable {
        let hash: String
        let mediaType: String
        let picturesOnly: Bool
        let text: String
    }

    private enum Preview {
        case picture(String)
        case lines(String)
    }

    private static let files = BlockingIO("document-previews")
    @State private var loaded: (source: Source, preview: Preview)?

    var body: some View {
        let source = Source(hash: thumb.contentHash, mediaType: thumb.mediaType, picturesOnly: picturesOnly, text: thumb.text)
        let current = loaded?.source == source ? loaded?.preview : nil
        let preview = source.text.isEmpty ? current : Preview.lines(source.text)
        Group {
            if case let .picture(path) = preview {
                ContentImage(path: path, fit: fitPicture, edged: fitPicture)
                    .padding(fitPicture ? 10 : 0)
                    .background(fitPicture ? Surface.card : Color.clear)
            } else if typeSize < Theme.reflowSize, !picturesOnly, case let .lines(text) = preview {
                DocPreviewTextImage(text: text, bottomInset: textBottomInset)
            } else {
                Color.clear.allowsHitTesting(false)
            }
        }
        .id(source)
        .task(id: source) {
            guard !Task.isCancelled else { return }
            loaded = nil
            guard source.text.isEmpty, !source.hash.isEmpty, let documentFile else { return }
            let image = source.mediaType.hasPrefix("image/")
            guard image || !picturesOnly else { return }
            guard let path = await documentFile(source.hash), !Task.isCancelled else { return }
            if image || source.mediaType == "application/pdf" {
                loaded = (source, .picture(path))
            } else if source.mediaType.hasPrefix("text/"), let lines = await Self.head(of: path), !Task.isCancelled {
                loaded = (source, .lines(lines))
            }
        }
    }

    static func pageCount(of path: String) async -> Int {
        await files.run {
            guard !Task.isCancelled, let pdf = CGPDFDocument(URL(fileURLWithPath: path) as CFURL),
                  pdf.isUnlocked else { return 0 }
            return pdf.numberOfPages
        }
    }

    static func head(of path: String) async -> String? {
        await files.run {
            guard !Task.isCancelled, let handle = FileHandle(forReadingAtPath: path) else { return nil }
            defer { try? handle.close() }
            guard let head = try? handle.read(upToCount: 1024) else { return nil }
            return String(decoding: head, as: UTF8.self)
                .split(separator: "\n", omittingEmptySubsequences: false).prefix(8).joined(separator: "\n")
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
