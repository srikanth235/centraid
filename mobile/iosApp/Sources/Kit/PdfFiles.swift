import PDFKit
import SwiftUI

/// The PDFs a page is drawing from, each opened once. PDFKit is touched only on this file's own queue.
@MainActor
final class PdfFiles {
    private static let work = BlockingIO("pdf-pages")
    private var paths: [String: Task<String?, Never>] = [:]
    private var open: [String: OpenPdf] = [:]
    private let images = NSCache<NSString, UIImage>()

    init() {
        images.totalCostLimit = 48 << 20
    }

    func path(for hash: String, using resolve: (@MainActor (String) async -> String?)?) async -> String? {
        guard !Task.isCancelled, let resolve else { return nil }
        let request = paths[hash] ?? Task { await resolve(hash) }
        paths[hash] = request
        let path = await request.value
        if path == nil, paths[hash] == request { paths[hash] = nil }
        return Task.isCancelled ? nil : path
    }

    func image(path: String, page: Int, longest: CGFloat) async -> UIImage? {
        let key = "\(page)\u{0}\(Int(longest))\u{0}\(path)" as NSString
        if let held = images.object(forKey: key) { return held }
        let image = await read(path) { $0.page(at: page - 1).flatMap { Self.drawn($0, longest: longest) } }
        if let image, let drawn = image.cgImage {
            images.setObject(image, forKey: key, cost: drawn.bytesPerRow * drawn.height)
        }
        return image
    }

    func read<T: Sendable>(_ path: String, _ use: @Sendable (PDFDocument) -> T?) async -> T? {
        let file = open[path] ?? OpenPdf(path: path)
        open[path] = file
        return await Self.work.run {
            guard !Task.isCancelled, let document = file.document else { return nil }
            return use(document)
        }
    }

    /// The size a page shows at, turned as the file says.
    nonisolated static func size(of page: PDFPage) -> CGSize {
        let box = page.bounds(for: .cropBox)
        return page.rotation % 180 == 0 ? box.size : CGSize(width: box.height, height: box.width)
    }

    nonisolated static func drawn(_ page: PDFPage, longest: CGFloat) -> UIImage? {
        let shown = size(of: page)
        guard shown.width > 0, shown.height > 0 else { return nil }
        let scale = longest / max(shown.width, shown.height)
        let size = CGSize(width: max(1, (shown.width * scale).rounded()), height: max(1, (shown.height * scale).rounded()))
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = true
        return UIGraphicsImageRenderer(size: size, format: format).image { context in
            UIColor.white.setFill()
            context.fill(CGRect(origin: .zero, size: size))
            let cg = context.cgContext
            cg.translateBy(x: 0, y: size.height)
            cg.scaleBy(x: size.width / shown.width, y: -size.height / shown.height)
            page.draw(with: .cropBox, to: cg)
        }
    }
}

/// Opened and read on `PdfFiles.work` alone, which is what makes passing it there safe.
private final class OpenPdf: @unchecked Sendable {
    let path: String
    lazy var document: PDFDocument? = PDFDocument(url: URL(fileURLWithPath: path))

    init(path: String) {
        self.path = path
    }
}
