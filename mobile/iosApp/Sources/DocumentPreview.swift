import Foundation
import PDFKit
import QuickLook
import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// THE DOCUMENT ITSELF, FULL SCREEN, inside Centraid: a PDF's pages, a picture, or the document's name
/// when it has nothing to draw. The store names a file by its digest, so the viewer is handed a hard
/// link under the document's own name (the same bytes, no copy), gone when the viewer closes. Sharing
/// offers that named link.
@MainActor
final class DocumentPreview: ObservableObject {
    static let shared = DocumentPreview()

    /// A file on the disk, or one kept in Locker, which is only ever in memory.
    enum Source {
        case file(URL)
        case sealed(Data)
    }

    struct Showing: Identifiable {
        let id = UUID()
        let instance: UInt64
        let source: Source
        let name: String
        let mediaType: String
        let kind: Centraid_Core_V1_ShellPreviewKind
        let playOnOpen: Bool
    }

    @Published var showing: Showing?

    private var folder: URL?
    private var completion: ((Centraid_Core_V1_ShellEffectResult.OneOf_Outcome) -> Void)?

    func show(
        _ file: Centraid_Core_V1_ShellPreviewFile,
        in instance: UInt64,
        _ done: @escaping (Centraid_Core_V1_ShellEffectResult.OneOf_Outcome) -> Void
    ) {
        if let showing { close(showing) }
        let root = FilePerformer.previewDirectory()
        try? FileManager.default.removeItem(at: root)
        guard let named = try? Self.link(file.path, as: file.name, mediaType: file.mediaType, in: root) else {
            done(.failed(.with {
                $0.grant = .unavailable
                $0.reason = EffectReason.unavailable
            }))
            return
        }
        folder = named.deletingLastPathComponent()
        showing = Showing(
            instance: instance, source: .file(named), name: file.name, mediaType: file.mediaType,
            kind: file.kind, playOnOpen: file.playOnOpen
        )
        if file.playOnOpen {
            completion = done
        } else {
            done(.done(.init()))
        }
    }

    func show(
        sealed file: Centraid_Core_V1_ShellShowSealedFile,
        in instance: UInt64,
        _ done: @escaping (Centraid_Core_V1_ShellEffectResult.OneOf_Outcome) -> Void
    ) {
        if let showing { close(showing) }
        completion = done
        showing = Showing(
            instance: instance, source: .sealed(file.data), name: file.name, mediaType: file.mediaType,
            kind: file.kind, playOnOpen: false
        )
    }

    func close(_ current: Showing, details: Bool = false) {
        guard showing?.id == current.id else { return }
        let done = completion
        completion = nil
        showing = nil
        if let folder {
            try? FileManager.default.removeItem(at: folder)
            self.folder = nil
        }
        done?(.previewClosed(.with { $0.openDetails = current.playOnOpen && details }))
    }

    func binding(for instance: UInt64) -> Binding<Showing?> {
        Binding(
            get: { self.showing?.instance == instance ? self.showing : nil },
            set: { next in
                guard next == nil, let current = self.showing, current.instance == instance else { return }
                self.close(current)
            }
        )
    }

    /// The app leaves the screen: nothing plays on, and nothing from Locker stays open.
    func leave() {
        guard let showing else { return }
        if showing.kind == .audio || showing.kind == .video || showing.isSealed { close(showing) }
    }

    func lock(_ instance: UInt64) {
        guard let showing, showing.isSealed, showing.instance == instance else { return }
        close(showing)
    }

    /// The bytes at `path` under their own name, in a folder of their own that the caller removes.
    nonisolated static func link(_ path: String, as name: String, mediaType: String, in root: URL) throws -> URL {
        let folder = root.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let named = folder.appendingPathComponent(previewName(name, mediaType: mediaType))
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try FileManager.default.linkItem(at: URL(fileURLWithPath: path), to: named)
        } catch {
            try? FileManager.default.removeItem(at: folder)
            throw error
        }
        return named
    }

    /// The document's own name, with the extension its media type reads by when the name has none.
    nonisolated static func previewName(_ name: String, mediaType: String) -> String {
        let safe = name.replacingOccurrences(of: "/", with: "-").trimmingCharacters(in: .whitespaces)
        let base = safe.isEmpty ? "Document" : safe
        let bare = mediaType.split(separator: ";").first.map(String.init) ?? mediaType
        guard let wanted = UTType(mimeType: bare.trimmingCharacters(in: .whitespaces)) else { return base }
        let current = UTType(filenameExtension: (base as NSString).pathExtension)
        if let current, current.conforms(to: wanted) { return base }
        guard let ext = wanted.preferredFilenameExtension else { return base }
        return "\(base).\(ext)"
    }
}

extension DocumentPreview.Showing {
    var isSealed: Bool {
        if case .sealed = source { return true }
        return false
    }

    var file: URL? {
        if case .file(let url) = source { return url }
        return nil
    }
}

struct DocumentViewer: View {
    private enum Content {
        case loading
        case pages(PDFDocument)
        case picture(UIImage)
        case media(MediaPlayback)
        case written(String, cut: Bool)
        case quickLook(URL)
        case message(String)
    }

    nonisolated static let writtenLimit = 256 * 1024

    let showing: DocumentPreview.Showing
    let close: (Bool) -> Void

    @State private var page = 1
    @State private var pages = 0
    @State private var content = Content.loading

    var body: some View {
        WordsShield(secure: showing.isSealed) { pageBody }
    }

    private var pageBody: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                KitIconKey(iconKey: "ChevronLeft", label: KitWords.BACK, identifier: "doc-preview-back") { close(false) }
                    .flipsForRightToLeftLayoutDirection(true)
                VStack(spacing: 2) {
                    Text(showing.name).kitType(.key).foregroundStyle(Surface.ink).lineLimit(1)
                    if pages > 1 {
                        Text(KitWords.pageOf(n: String(page), m: String(pages)))
                            .kitType(.meta).foregroundStyle(Surface.meta)
                            .accessibilityIdentifier("doc-preview-page")
                    }
                }
                .frame(maxWidth: .infinity)
                .accessibilityAddTraits(.isHeader)
                if showing.playOnOpen {
                    KitLink(label: KitWords.DETAILS, dense: true, identifier: "doc-preview-details") { close(true) }
                }
                if let url = showing.file {
                    share(url)
                } else {
                    Color.clear.frame(width: 44, height: 44)
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            Group {
                switch content {
                case .loading:
                    Color.clear
                case .pages(let document):
                    DocumentPDFView(document: document, copies: !showing.isSealed, page: $page)
                case .picture(let image):
                    ZoomableImage(image: image)
                case .media(let playback):
                    AttachmentPlayer(playback: playback)
                        .onReceive(playback.$failed) { failed in
                            if failed {
                                playback.teardown()
                                content = .message(KitWords.VIEWER_UNREADABLE)
                            }
                        }
                case .written(let text, let cut):
                    ScrollView {
                        if showing.isSealed {
                            written(text, cut: cut)
                        } else {
                            written(text, cut: cut).textSelection(.enabled)
                        }
                    }
                    .accessibilityIdentifier("doc-preview-text")
                case .quickLook(let url):
                    QuickLookPage(url: url)
                        .accessibilityIdentifier("doc-preview-quicklook")
                case .message(let words):
                    VStack(spacing: 12) {
                        CentraidIconView(iconKey: "FileText", tint: Surface.meta, size: 48)
                        Text(words).kitType(.row).foregroundStyle(Surface.body).multilineTextAlignment(.center)
                    }
                    .padding(32)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .accessibilityIdentifier("doc-preview-message")
                }
            }
        }
        .background(Surface.page.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("doc-preview")
        .task(id: showing.id) { await load() }
        .onDisappear {
            if case .media(let playback) = content { playback.teardown() }
        }
    }

    private func share(_ url: URL) -> some View {
        ShareLink(item: url) {
            CentraidIconView(iconKey: "Share", tint: Surface.ink, size: 18)
                .frame(width: 44, height: 44)
                .background(Circle().fill(Surface.card))
                .overlay(Circle().strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline))
        }
        .accessibilityLabel(KitWords.SHARE)
        .accessibilityIdentifier("doc-preview-share")
    }

    private func written(_ text: String, cut: Bool) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(text).kitType(.row).foregroundStyle(Surface.ink)
            if cut {
                Text(KitWords.VIEWER_CUT).kitType(.meta).foregroundStyle(Surface.meta)
                    .accessibilityIdentifier("doc-preview-cut")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(20)
        .background(RoundedRectangle(cornerRadius: 22).fill(Surface.card))
        .padding(16)
    }

    private func load() async {
        switch showing.source {
        case .file(let url): await load(url)
        case .sealed(let data): await load(sealed: data)
        }
    }

    private func load(sealed data: Data) async {
        switch showing.kind {
        case .pdf:
            open(PDFDocument(data: data))
        case .image:
            let side = Int(UIScreen.main.bounds.size.height * UIScreen.main.scale * 2)
            let image = await Task.detached(priority: .userInitiated) {
                CGImageSourceCreateWithData(data as CFData, nil).flatMap { Self.downsampled($0, side: side) }
            }.value
            content = image.map(Content.picture) ?? .message(KitWords.VIEWER_UNREADABLE)
        case .text:
            content = .written(String(decoding: data, as: UTF8.self), cut: false)
        default:
            content = .message(KitWords.VIEWER_CANT_DRAW)
        }
    }

    private func open(_ document: PDFDocument?) {
        guard let document, !document.isLocked, document.pageCount > 0 else {
            content = .message(KitWords.VIEWER_UNREADABLE)
            return
        }
        pages = document.pageCount
        content = .pages(document)
    }

    private func load(_ url: URL) async {
        switch showing.kind {
        case .pdf:
            open(PDFDocument(url: url))
        case .image:
            let side = await MainActor.run { Int(UIScreen.main.bounds.size.height * UIScreen.main.scale * 2) }
            let image = await Task.detached(priority: .userInitiated) {
                CGImageSourceCreateWithURL(url as CFURL, nil).flatMap { Self.downsampled($0, side: side) }
            }.value
            content = image.map(Content.picture) ?? .message(KitWords.VIEWER_UNREADABLE)
        case .text:
            let text = await Task.detached(priority: .userInitiated) { Self.written(url) }.value
            content = text.map { .written($0.text, cut: $0.cut) } ?? .message(KitWords.VIEWER_UNREADABLE)
        case .audio, .video:
            let playback = await MediaPlayback.attachment(at: url, mediaType: showing.mediaType)
            guard !Task.isCancelled else {
                playback?.teardown()
                return
            }
            content = playback.map(Content.media) ?? .message(KitWords.VIEWER_UNREADABLE)
            if showing.playOnOpen { playback?.toggle() }
        case .office, .unspecified:
            content = QLPreviewController.canPreview(url as QLPreviewItem)
                ? .quickLook(url) : .message(KitWords.VIEWER_CANT_DRAW)
        case .unsupported, .UNRECOGNIZED:
            content = .message(KitWords.VIEWER_CANT_DRAW)
        }
    }

    nonisolated private static func downsampled(_ source: CGImageSource, side: Int) -> UIImage? {
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: side,
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary).map { UIImage(cgImage: $0) }
    }

    nonisolated static func written(_ url: URL, limit: Int = writtenLimit) -> (text: String, cut: Bool)? {
        guard let handle = try? FileHandle(forReadingFrom: url) else { return nil }
        defer { try? handle.close() }
        guard var data = try? handle.read(upToCount: limit + 1) ?? Data() else { return nil }
        let cut = data.count > limit
        if cut { data = data.prefix(limit) }
        var trim = 0
        while cut, trim < 4, String(data: data.dropLast(trim), encoding: .utf8) == nil { trim += 1 }
        return (String(decoding: data.dropLast(cut ? trim : 0), as: UTF8.self), cut)
    }
}

private struct ZoomableImage: View {
    let image: UIImage
    @State private var zoom: CGFloat = 1
    @State private var settled: CGFloat = 1
    @State private var pan = CGSize.zero
    @State private var panned = CGSize.zero

    var body: some View {
        Image(uiImage: image)
            .resizable()
            .scaledToFit()
            .padding(16)
            .scaleEffect(zoom)
            .offset(pan)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .clipped()
            .accessibilityHidden(true)
            .gesture(
                MagnifyGesture()
                    .onChanged { zoom = min(max(settled * $0.magnification, 1), 6) }
                    .onEnded { _ in
                        settled = zoom
                        if zoom == 1 { pan = .zero; panned = .zero }
                    }
            )
            .simultaneousGesture(
                DragGesture()
                    .onChanged { if zoom > 1 { pan = CGSize(width: panned.width + $0.translation.width, height: panned.height + $0.translation.height) } }
                    .onEnded { _ in panned = pan }
            )
    }
}

private struct AttachmentPlayer: View {
    let playback: MediaPlayback

    var body: some View {
        VStack(spacing: 0) {
            if playback.showsVideo {
                ZStack {
                    Color.black
                    MediaVideoSurface(player: playback.player)
                        .accessibilityIdentifier("doc-preview-video")
                }
            }
            MediaTransport(playback: playback, identifier: "doc-preview")
                .padding(.vertical, 4)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }
}

private struct DocumentPDFView: UIViewRepresentable {
    let document: PDFDocument
    let copies: Bool
    @Binding var page: Int

    func makeCoordinator() -> Coordinator { Coordinator(page: $page) }

    func makeUIView(context: Context) -> PDFView {
        let view = copies ? PDFView() : UncopiedPDFView()
        view.autoScales = true
        view.displayMode = .singlePageContinuous
        view.displayDirection = .vertical
        view.backgroundColor = .clear
        view.document = document
        NotificationCenter.default.addObserver(
            context.coordinator,
            selector: #selector(Coordinator.pageChanged),
            name: .PDFViewPageChanged,
            object: view
        )
        context.coordinator.view = view
        return view
    }

    func updateUIView(_ view: PDFView, context: Context) {}

    final class Coordinator: NSObject {
        let page: Binding<Int>
        weak var view: PDFView?

        init(page: Binding<Int>) { self.page = page }

        @objc func pageChanged() {
            guard let view, let current = view.currentPage, let document = view.document else { return }
            page.wrappedValue = document.index(for: current) + 1
        }
    }
}

private final class UncopiedPDFView: PDFView {
    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool { false }

    override func addGestureRecognizer(_ recognizer: UIGestureRecognizer) {
        if recognizer is UILongPressGestureRecognizer { recognizer.isEnabled = false }
        super.addGestureRecognizer(recognizer)
    }
}

private struct QuickLookPage: UIViewControllerRepresentable {
    let url: URL

    func makeCoordinator() -> Source { Source(url: url) }

    func makeUIViewController(context: Context) -> QLPreviewController {
        let controller = QLPreviewController()
        controller.dataSource = context.coordinator
        return controller
    }

    func updateUIViewController(_ controller: QLPreviewController, context: Context) {}

    final class Source: NSObject, QLPreviewControllerDataSource {
        let url: URL
        init(url: URL) { self.url = url }
        func numberOfPreviewItems(in controller: QLPreviewController) -> Int { 1 }
        func previewController(_ controller: QLPreviewController, previewItemAt index: Int) -> QLPreviewItem { url as QLPreviewItem }
    }
}
