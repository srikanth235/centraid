import UIKit
import XCTest
@testable import CentraidApp

final class DocumentPreviewTests: XCTestCase {
    func testQuickLookIsHandedTheDocumentsOwnNameWithAnExtensionItReadsBy() {
        XCTAssertEqual(DocumentPreview.previewName("W-2 Form.pdf", mediaType: "application/pdf"), "W-2 Form.pdf")
        XCTAssertEqual(DocumentPreview.previewName("Lease", mediaType: "application/pdf"), "Lease.pdf")
        XCTAssertEqual(DocumentPreview.previewName("Receipt.JPG", mediaType: "image/jpeg"), "Receipt.JPG")
        XCTAssertEqual(DocumentPreview.previewName("Taxes/2025", mediaType: "application/pdf; charset=binary"), "Taxes-2025.pdf")
        XCTAssertEqual(DocumentPreview.previewName("", mediaType: "application/pdf"), "Document.pdf")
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
