import Foundation
import QuickLook
import SwiftUI
import UniformTypeIdentifiers

/// THE DOCUMENT ITSELF, FULL SCREEN: Quick Look over the file the vault keeps.
///
/// The store names a file by its digest and Quick Look chooses a reader by the name's extension,
/// so the viewer is handed a hard link under the document's own name: the same bytes, no copy,
/// gone when the viewer closes. SwiftUI presents it (`quickLookPreview` at the app's root): a
/// controller presented from UIKit beside the root's own sheet is dismissed when that sheet updates.
@MainActor
final class DocumentPreview: ObservableObject {
    static let shared = DocumentPreview()

    @Published var url: URL?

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
        let named = folder.appendingPathComponent(Self.previewName(file.name, mediaType: file.mediaType))
        do {
            try manager.createDirectory(at: folder, withIntermediateDirectories: true)
            try manager.linkItem(at: URL(fileURLWithPath: file.path), to: named)
        } catch {
            try? manager.removeItem(at: folder)
            done(.failed(ScreenStore.failure(EffectReason.unavailable)))
            return
        }
        self.folder = folder
        url = named
        done(.done(Centraid_Core_V1_EffectDone()))
    }

    /// The viewer's binding: Quick Look closing sets it to nil, and the link goes with it.
    var binding: Binding<URL?> {
        Binding(
            get: { self.url },
            set: { next in
                self.url = next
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
