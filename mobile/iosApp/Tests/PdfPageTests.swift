import PDFKit
import SwiftUI
import XCTest
@testable import CentraidApp

final class PdfPageTests: XCTestCase {
    private let paper = CGSize(width: 400, height: 600)
    private let view = CGSize(width: 390, height: 500)

    private func page(_ lines: [(String, CGPoint)], turned: Int = 0) throws -> PDFPage {
        let bounds = CGRect(origin: .zero, size: paper)
        let font = try XCTUnwrap(UIFont(name: "Helvetica", size: 20))
        let bytes = UIGraphicsPDFRenderer(bounds: bounds).pdfData { context in
            context.beginPage()
            for (words, at) in lines {
                (words as NSString).draw(at: at, withAttributes: [.font: font])
            }
        }
        let document = try XCTUnwrap(PDFDocument(data: bytes))
        let page = try XCTUnwrap(document.page(at: 0))
        page.rotation = turned
        documents.append(document)
        return page
    }

    private var documents: [PDFDocument] = []

    func testFindsWordsWithCaseAccentsAndLineEndsAside() throws {
        let words = PdfPageWords(try page([
            ("The Café deposit", CGPoint(x: 40, y: 100)),
            ("is paid on signing", CGPoint(x: 40, y: 130)),
        ]))
        XCTAssertEqual(words.find("cafe").count, 1)
        let deposit = try XCTUnwrap(words.find("DEPOSIT").first?.first)
        XCTAssertEqual(deposit.midY, 111, accuracy: 6)
        XCTAssertGreaterThan(deposit.minX, 100)
        XCTAssertEqual(words.find("deposit is").first?.count, 2)
        XCTAssertTrue(words.find("landlord").isEmpty)
    }

    func testAFingerPicksAWordAndALineAndAScanGivesABand() throws {
        let words = PdfPageWords(try page([("Rent is due", CGPoint(x: 40, y: 100))]))
        let word = words.word(at: CGPoint(x: 50, y: 111))
        XCTAssertEqual(word.words.trimmingCharacters(in: .whitespaces), "Rent")
        let line = words.between(CGPoint(x: 41, y: 111), CGPoint(x: 160, y: 111))
        XCTAssertTrue(line.words.contains("is due"), line.words)
        XCTAssertEqual(words.lines().count, 1)
        XCTAssertEqual(words.between(CGPoint(x: 40, y: 400), CGPoint(x: 200, y: 420)), PdfWords())
        XCTAssertEqual(words.word(at: CGPoint(x: 50, y: 400)), PdfWords())
        let scan = PdfPageWords(try page([]))
        let band = try XCTUnwrap(scan.between(CGPoint(x: 90, y: 200), CGPoint(x: 30, y: 204)).washes.first)
        XCTAssertEqual(band, CGRect(x: 30, y: 195, width: 60, height: 14))
    }

    func testWordsOnATurnedPageStandWhereTheyAreSeen() throws {
        let found = PdfPageWords(try page([("Rent", CGPoint(x: 40, y: 100))], turned: 90)).find("rent")
        let wash = try XCTUnwrap(found.first?.first)
        XCTAssertGreaterThan(wash.height, wash.width)
        XCTAssertEqual(wash.midX, 600 - 111, accuracy: 6)
        XCTAssertEqual(wash.minY, 40, accuracy: 4)
    }

    func testAPlaceOnThePageSurvivesTheWayToTheScreenAndBack() {
        let near = PdfSight().pinched(from: CGPoint(x: 100, y: 100), to: CGPoint(x: 100, y: 100), by: 2, paper, in: view)
        let place = near.place(paper, in: view)
        let back = place.page(place.screen(CGPoint(x: 123, y: 45)))
        XCTAssertEqual(back.x, 123, accuracy: 0.01)
        XCTAssertEqual(back.y, 45, accuracy: 0.01)
        XCTAssertEqual(place.scale, 350.0 / 400 * 2, accuracy: 0.001)
    }

    func testThePageStaysInViewHoweverFarItIsPushedOrEnlarged() {
        let far = PdfSight(zoom: 3).moved(by: CGSize(width: 9000, height: 9000), paper, in: view).place(paper, in: view)
        XCTAssertEqual(far.origin, CGPoint(x: PdfSight.side, y: PdfSight.top))
        let large = PdfSight().pinched(from: .zero, to: .zero, by: 50, paper, in: view)
        XCTAssertEqual(large.zoom, PdfSight.nearest)
        let small = large.pinched(from: .zero, to: .zero, by: 0.001, paper, in: view)
        XCTAssertEqual(small.zoom, 1)
        XCTAssertEqual(small.place(paper, in: view).origin.x, 20, accuracy: 0.01)
    }

    func testAFieldBeingTypedInIsLargeEnoughToReadAndInView() {
        let field = CGRect(x: 40, y: 560, width: 120, height: 14)
        let sight = PdfSight().showing(field, size: 9, paper, in: view)
        let place = sight.place(paper, in: view)
        XCTAssertGreaterThanOrEqual(place.scale * 9, 15.9)
        XCTAssertTrue(CGRect(origin: .zero, size: view).contains(place.screen(field)))
    }

    @MainActor
    func testLateDocumentCannotReplaceTheCurrentPage() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        for name in ["prior", "current"] {
            let sheet = try page([(name, CGPoint(x: 40, y: 100))])
            try XCTUnwrap(sheet.dataRepresentation).write(to: directory.appendingPathComponent(name))
        }

        let (started, request) = AsyncStream<Void>.makeStream()
        var finish: CheckedContinuation<Void, Never>?
        let (results, report) = AsyncStream<Centraid_Core_V1_RoomPdfFound>.makeStream()
        var requests = started.makeAsyncIterator()
        var counts = results.makeAsyncIterator()
        let callbacks = RoomCallbacks(
            tap: { _ in }, send: { _, _, _ in }, change: { _, _, _ in },
            canvas: { report.yield($0.pdfFound) },
            photoPaths: nil, photoTilePaths: nil, videoSource: nil,
            documentFile: { hash in
                if hash == "prior" {
                    await withCheckedContinuation { continuation in
                        finish = continuation
                        request.yield()
                    }
                    request.yield()
                }
                return directory.appendingPathComponent(hash).path
            }, photoScope: ""
        )
        func canvas(_ file: String, _ query: String) -> PdfPageCanvasView {
            let page = PdfPageMessage.with {
                $0.file.contentHash = file
                $0.page = 1
                $0.width = paper.width
                $0.height = paper.height
                $0.find = query
            }
            return PdfPageCanvasView(page: page, callbacks: callbacks)
        }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        let host = UIHostingController(rootView: canvas("prior", ""))
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer {
            window.isHidden = true
            window.rootViewController = nil
        }
        _ = await requests.next()
        host.rootView = canvas("current", "current")
        let first = await counts.next()
        XCTAssertEqual(first?.find, "current")
        XCTAssertEqual(first?.count, 1)
        finish?.resume()
        _ = await requests.next()
        host.rootView = canvas("current", "prior")
        let second = await counts.next()
        XCTAssertEqual(second?.find, "prior")
        XCTAssertEqual(second?.count, 0)
    }
}
