import UIKit
import XCTest
@testable import CentraidApp

final class DocumentPreviewTests: XCTestCase {
    @MainActor
    func testOnlyTheRoomRequestingThePreviewCanPresentOrDismissIt() {
        let preview = DocumentPreview()
        let editor = preview.binding(for: 1)
        let sheet = preview.binding(for: 2)
        let file = DocumentPreview.Showing(
            instance: 2, url: URL(fileURLWithPath: "/example.txt"), name: "example.txt", mediaType: "text/plain"
        )
        preview.showing = file
        XCTAssertNil(editor.wrappedValue)
        XCTAssertEqual(sheet.wrappedValue?.id, file.id)
        editor.wrappedValue = nil
        XCTAssertEqual(sheet.wrappedValue?.id, file.id)
        sheet.wrappedValue = nil
        XCTAssertNil(preview.showing)
    }

    func testQuickLookIsHandedTheDocumentsOwnNameWithAnExtensionItReadsBy() {
        XCTAssertEqual(DocumentPreview.previewName("W-2 Form.pdf", mediaType: "application/pdf"), "W-2 Form.pdf")
        XCTAssertEqual(DocumentPreview.previewName("Lease", mediaType: "application/pdf"), "Lease.pdf")
        XCTAssertEqual(DocumentPreview.previewName("Receipt.JPG", mediaType: "image/jpeg"), "Receipt.JPG")
        XCTAssertEqual(DocumentPreview.previewName("Taxes/2025", mediaType: "application/pdf; charset=binary"), "Taxes-2025.pdf")
        XCTAssertEqual(DocumentPreview.previewName("", mediaType: "application/pdf"), "Document.pdf")
    }

    @MainActor
    func testTextPreviewBoundsReadsAndLeavesMissingDocumentsEmpty() async throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        let missing = await DocPreviewView.head(of: file.path)
        XCTAssertNil(missing)
        try Data(String(repeating: "a", count: 2048).utf8).write(to: file)
        let bytes = await DocPreviewView.head(of: file.path)
        XCTAssertEqual(bytes?.utf8.count, 1024)
        let lines = (1...12).map { String($0) }
        try Data(lines.joined(separator: "\n").utf8).write(to: file)
        let text = await DocPreviewView.head(of: file.path)
        XCTAssertEqual(text, lines.prefix(8).joined(separator: "\n"))
    }

    func testAShortTextIsWholeAndALongOneIsCutOnACharacter() throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        try Data("Café\nbread".utf8).write(to: file)
        let whole = DocumentViewer.written(file)
        XCTAssertEqual(whole?.text, "Café\nbread")
        XCTAssertEqual(whole?.cut, false)
        try Data(String(repeating: "é", count: 100).utf8).write(to: file)
        let part = DocumentViewer.written(file, limit: 101)
        XCTAssertEqual(part?.cut, true)
        XCTAssertEqual(part?.text.count, 50)
        XCTAssertFalse(part?.text.contains("\u{FFFD}") ?? true)
    }

    func testAnEmptyTextFileReadsAsEmptyNotUnreadable() throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        try Data().write(to: file)
        let empty = DocumentViewer.written(file)
        XCTAssertEqual(empty?.text, "")
        XCTAssertEqual(empty?.cut, false)
    }

    func testAPDFsFirstPageIsDrawnAsItsFace() {
        let bounds = CGRect(x: 0, y: 0, width: 612, height: 792)
        let pdf = UIGraphicsPDFRenderer(bounds: bounds).pdfData { context in
            context.beginPage()
            UIColor.black.setFill()
            UIRectFill(CGRect(x: 0, y: 0, width: 612, height: 100))
        }
        let face = ImageCache.firstPage(ofPDF: pdf, longest: 600)
        XCTAssertEqual(face?.size, CGSize(width: 464, height: 600))
        XCTAssertNil(ImageCache.firstPage(ofPDF: Data("not a pdf".utf8)))
    }
}
