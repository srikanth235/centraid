import Foundation
import PDFKit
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

    struct Showing: Identifiable {
        let id = UUID()
        let url: URL
        let name: String
        let mediaType: String
    }

    @Published var showing: Showing?

    private var folder: URL?

    private static var root: URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("Preview", isDirectory: true)
    }

    func show(
        _ file: Centraid_Core_V1_ShellPreviewFile,
        _ done: @escaping (Centraid_Core_V1_EffectResult.OneOf_Outcome) -> Void
    ) {
        let manager = FileManager.default
        try? manager.removeItem(at: Self.root)
        let folder = Self.root.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let name = Self.previewName(file.name, mediaType: file.mediaType)
        let named = folder.appendingPathComponent(name)
        do {
            try manager.createDirectory(at: folder, withIntermediateDirectories: true)
            try manager.linkItem(at: URL(fileURLWithPath: file.path), to: named)
        } catch {
            try? manager.removeItem(at: folder)
            done(.failed(ScreenStore.failure(EffectReason.unavailable)))
            return
        }
        self.folder = folder
        showing = Showing(url: named, name: file.name, mediaType: file.mediaType)
        done(.done(Centraid_Core_V1_EffectDone()))
    }

    var binding: Binding<Showing?> {
        Binding(
            get: { self.showing },
            set: { next in
                self.showing = next
                if next == nil, let folder = self.folder {
                    try? FileManager.default.removeItem(at: folder)
                    self.folder = nil
                }
            }
        )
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

struct DocumentViewer: View {
    let showing: DocumentPreview.Showing
    let close: () -> Void

    @State private var page = 1
    @State private var pages = 0

    private var isPDF: Bool { showing.mediaType.lowercased().hasPrefix("application/pdf") }
    private var isImage: Bool { showing.mediaType.lowercased().hasPrefix("image/") }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                ToolbarVerb(label: KitWords.DONE, identifier: "doc-preview-done", action: close)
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
                ShareLink(item: showing.url) {
                    CentraidIconView(iconKey: "Share", tint: Surface.ink, size: 18)
                        .frame(width: 44, height: 44)
                        .background(Circle().fill(Surface.card))
                        .overlay(Circle().strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline))
                }
                .accessibilityLabel(KitWords.SHARE)
                .accessibilityIdentifier("doc-preview-share")
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            Group {
                if isPDF {
                    DocumentPDFView(url: showing.url, page: $page, pages: $pages)
                } else if isImage, let image = UIImage(contentsOfFile: showing.url.path) {
                    ScrollView([.horizontal, .vertical]) {
                        Image(uiImage: image).resizable().scaledToFit().padding(16)
                            .accessibilityHidden(true)
                    }
                } else {
                    VStack(spacing: 12) {
                        CentraidIconView(iconKey: "FileText", tint: Surface.meta, size: 48)
                        Text(showing.name).kitType(.row).foregroundStyle(Surface.ink)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        }
        .background(Surface.page.ignoresSafeArea())
        .accessibilityIdentifier("doc-preview")
    }
}

private struct DocumentPDFView: UIViewRepresentable {
    let url: URL
    @Binding var page: Int
    @Binding var pages: Int

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeUIView(context: Context) -> PDFView {
        let view = PDFView()
        view.autoScales = true
        view.displayMode = .singlePageContinuous
        view.displayDirection = .vertical
        view.backgroundColor = .clear
        view.document = PDFDocument(url: url)
        NotificationCenter.default.addObserver(
            context.coordinator,
            selector: #selector(Coordinator.pageChanged),
            name: .PDFViewPageChanged,
            object: view
        )
        context.coordinator.view = view
        DispatchQueue.main.async {
            pages = view.document?.pageCount ?? 0
            page = 1
        }
        return view
    }

    func updateUIView(_ view: PDFView, context: Context) {}

    final class Coordinator: NSObject {
        var parent: DocumentPDFView
        weak var view: PDFView?

        init(_ parent: DocumentPDFView) { self.parent = parent }

        @objc func pageChanged() {
            guard let view, let current = view.currentPage, let document = view.document else { return }
            parent.page = document.index(for: current) + 1
        }
    }
}
