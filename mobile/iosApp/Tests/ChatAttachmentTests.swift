import UIKit
import XCTest
@testable import CentraidApp

final class ChatAttachmentTests: XCTestCase {
    @MainActor
    func testPreparedReceiptCarriesBoundedPixelsAndRecognizedTextAfterPickIsReleased() async throws {
        let rect = CGRect(x: 0, y: 0, width: 1000, height: 340)
        let renderer = UIGraphicsImageRenderer(bounds: rect)
        let receipt = renderer.image { ctx in
            UIColor.white.setFill()
            ctx.fill(rect)
            ("ORCHARD RECEIPT\nTOTAL 25.00" as NSString).draw(
                in: rect.insetBy(dx: 30, dy: 30),
                withAttributes: [.font: UIFont.systemFont(ofSize: 72), .foregroundColor: UIColor.black]
            )
        }
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".png")
        try XCTUnwrap(receipt.pngData()).write(to: url)
        defer { try? FileManager.default.removeItem(at: url) }
        var pick = Centraid_Core_V1_ShellPickedItem()
        pick.path = url.path
        pick.name = "receipt.png"
        let result = await ChatImageOcr.prepare(pick)
        let item = try XCTUnwrap(result)
        XCTAssertTrue(item.path.isEmpty)
        XCTAssertEqual(item.mediaType, "image/jpeg")
        let picture = try XCTUnwrap(UIImage(data: item.chatImage)?.cgImage)
        XCTAssertEqual(max(picture.width, picture.height), 448)
        XCTAssertTrue(item.ocrLines.joined(separator: " ").contains("25.00"))
    }

    func testRateLimitHonoursDeltaAndHttpDate() {
        XCTAssertEqual(ChatModelDownloader.retryDelay(header: "12", attempt: 0), 12)
        XCTAssertEqual(ChatModelDownloader.retryDelay(header: "Thu, 01 Jan 1970 00:00:04 GMT", attempt: 0,
                                                     now: Date(timeIntervalSince1970: 2)), 2)
        XCTAssertEqual(ChatModelDownloader.retryDelay(header: nil, attempt: 2), 4)
        XCTAssertNil(ChatModelDownloader.retryDelay(header: "3600", attempt: 0))
    }

    func testThePlusMenuOffersOnlyWhatIsAvailableAndDoesItDirectlyWhenAlone() {
        XCTAssertEqual(ChatPlusItem.items(attachSelectorID: "attach", voiceAvailable: true), [.photo, .voice])
        XCTAssertEqual(ChatPlusItem.items(attachSelectorID: "attach", voiceAvailable: false), [.photo])
        XCTAssertEqual(ChatPlusItem.items(attachSelectorID: "", voiceAvailable: true), [.voice])
        XCTAssertEqual(ChatPlusItem.items(attachSelectorID: "", voiceAvailable: false), [])
    }

    func testAPauseThatMetNoTransferStopsOnlyTheFileThatFollows() {
        var idle = PausedIdle()
        idle.note(directory: "/models", fileName: "first.gguf")
        XCTAssertTrue(idle.stops(directory: "/models", fileName: "second.gguf"))
        XCTAssertFalse(idle.stops(directory: "/models", fileName: "second.gguf"))
        idle.note(directory: "/models", fileName: "first.gguf")
        XCTAssertFalse(idle.stops(directory: "/models", fileName: "first.gguf"))
        XCTAssertFalse(idle.stops(directory: "/other", fileName: "second.gguf"))
    }
}
