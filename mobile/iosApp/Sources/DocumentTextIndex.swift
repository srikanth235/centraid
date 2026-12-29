import Foundation
import ImageIO
import PDFKit

@MainActor
final class DocumentTextIndex {
    private var task: Task<Void, Never>?
    private var pending = false

    func refresh(core: any ScreenCore, switched: Bool = false) {
        if switched { stop() }
        pending = true
        guard task == nil else { return }
        task = Task.detached(priority: .utility) { [weak self] in
            repeat {
                do { try await Task.sleep(for: .milliseconds(700)) } catch { return }
                guard !Task.isCancelled, let self else { return }
                await self.begin()
                await Self.backfill(core: core)
            } while await self?.again() == true
        }
    }

    func stop() {
        pending = false
        task?.cancel()
        task = nil
    }

    private func begin() {
        if !Task.isCancelled { pending = false }
    }

    private func again() -> Bool {
        guard !Task.isCancelled else { return false }
        if !pending { task = nil }
        return pending
    }

    nonisolated private static func backfill(core: any ScreenCore) async {
        var owner = ""
        var cursor: Int64 = 0
        repeat {
            var request = Centraid_Core_V1_DocumentTextRequest()
            request.ownerVaultID = owner
            request.beforeRow = cursor
            guard !Task.isCancelled,
                  let response = try? await core.call(.with { $0.kind = .documentText(request) }, lane: .bulk),
                  case .documentText(let page)? = response.kind,
                  !page.ownerVaultID.isEmpty else { return }
            owner = page.ownerVaultID
            for file in page.files {
                guard !Task.isCancelled else { return }
                guard let text = autoreleasepool(invoking: { extract(file) }) else { continue }
                var result = Centraid_Core_V1_DocumentTextRequest()
                result.ownerVaultID = owner
                result.result.contentID = file.contentID
                result.result.text = text
                guard !Task.isCancelled,
                      let answer = try? await core.call(.with { $0.kind = .documentText(result) }, lane: .bulk),
                      answer.documentText.ownerVaultID == owner else { return }
            }
            cursor = page.nextBeforeRow
            if cursor > 0 { try? await Task.sleep(for: .milliseconds(20)) }
        } while cursor > 0
    }

    nonisolated static func extract(_ file: Centraid_Core_V1_DocumentTextFile) -> String? {
        let url = URL(fileURLWithPath: file.path)
        var words = ""
        var remaining = 240_000
        func appendPage(_ text: String) {
            for scalar in text.unicodeScalars.prefix(remaining) {
                words.unicodeScalars.append(scalar.value == 0 || scalar.value == 12 ? " " : scalar)
                remaining -= 1
            }
        }
        if !file.pdf {
            guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
                  let image = ChatImageOcr.thumbnail(source, edge: 2048),
                  let lines = try? ChatImageOcr.recognize(image) else { return nil }
            appendPage(lines.joined(separator: "\n"))
            return words
        }
        guard let pdf = PDFDocument(url: url), !pdf.isLocked, pdf.allowsCopying, pdf.pageCount > 0 else { return nil }
        for index in 0..<min(pdf.pageCount, 512) {
            if Task.isCancelled { return nil }
            if remaining == 0 { break }
            if index > 0 {
                words.append("\u{c}")
                remaining -= 1
            }
            let ok = autoreleasepool {
                guard let page = pdf.page(at: index) else { return false }
                if let layer = page.string, !layer.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    appendPage(layer)
                    return true
                }
                guard let ref = page.pageRef, let image = raster(ref),
                      let lines = try? ChatImageOcr.recognize(image) else { return false }
                appendPage(lines.joined(separator: "\n"))
                return true
            }
            if !ok { return nil }
        }
        return words
    }

    nonisolated private static func raster(_ page: CGPDFPage) -> CGImage? {
        let box = page.getBoxRect(.cropBox)
        guard box.width.isFinite, box.height.isFinite, box.width > 0, box.height > 0 else { return nil }
        let side = max(box.width, box.height)
        let rotated = page.rotationAngle % 180 != 0
        let width = max(1, Int((rotated ? box.height : box.width) / side * 2048))
        let height = max(1, Int((rotated ? box.width : box.height) / side * 2048))
        guard let context = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
        ) else { return nil }
        let bounds = CGRect(x: 0, y: 0, width: width, height: height)
        context.setFillColor(gray: 1, alpha: 1)
        context.fill(bounds)
        context.concatenate(page.getDrawingTransform(.cropBox, rect: bounds, rotate: 0, preserveAspectRatio: true))
        context.drawPDFPage(page)
        return context.makeImage()
    }
}
