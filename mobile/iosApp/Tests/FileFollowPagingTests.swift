import XCTest

@testable import CentraidApp

final class FileFollowPagingTests: XCTestCase {
    func testCursorRoundTripsProgressAndDeferredIDsWithinWireBound() throws {
        var cursor = FileFollowCursor(afterExternalID: "receipts/2026/a.pdf", fingerprint: String(repeating: "a", count: 64))
        XCTAssertTrue(cursor.deferItem("receipts/2026/cloud-only.pdf"))
        let encoded = try XCTUnwrap(cursor.encoded)
        XCTAssertLessThanOrEqual(encoded.utf8.count, FileFollowCursor.maxEncodedBytes)
        XCTAssertEqual(FileFollowCursor.decode(encoded), cursor)

        cursor.resolve("receipts/2026/cloud-only.pdf")
        XCTAssertTrue(cursor.deferredExternalIDs.isEmpty)
    }

    func testCursorRejectsMalformedAndOversizedDebt() {
        XCTAssertNil(FileFollowCursor.decode("iosfiles1:%%%"))
        var cursor = FileFollowCursor()
        for index in 0..<FileFollowCursor.deferredLimit {
            XCTAssertTrue(cursor.deferItem("file-\(index)"))
        }
        XCTAssertFalse(cursor.deferItem("one-too-many"))
    }

    func testCursorRefusesDebtThatWouldExceedEncodedLimitWithoutCorruptingToken() throws {
        var cursor = FileFollowCursor()
        var refused = false
        for index in 0..<FileFollowCursor.deferredLimit {
            let id = "folder/\(index)/" + String(repeating: "a", count: 116)
            if !cursor.deferItem(id) {
                refused = true
                break
            }
        }
        XCTAssertTrue(refused)
        let token = try XCTUnwrap(cursor.encoded)
        XCTAssertLessThanOrEqual(token.utf8.count, FileFollowCursor.maxEncodedBytes)
        XCTAssertEqual(FileFollowCursor.decode(token), cursor)
    }

    func testPageBudgetAllowsOneLargeFileButStopsBeforeExceedingBound() {
        let large = UInt64(400 * 1024 * 1024)
        XCTAssertEqual(FileFollowPaging.nextTotal(current: 0, adding: large), large)
        XCTAssertNil(FileFollowPaging.nextTotal(current: large, adding: 50 * 1024 * 1024))
        XCTAssertNil(FileFollowPaging.nextTotal(current: 0, adding: FileFollowPaging.perFileLimit + 1))
    }

    func testWalkFingerprintIsStableAndChangesWithMetadata() {
        let first = FileFollowEntry(
            externalID: "a.txt", path: "/root/a.txt", title: "a.txt",
            mediaType: "text/plain", size: 3, modified: "3:1795910400000",
            folderPath: "receipts/2026", fileCreatedAt: "2026-11-28T00:00:00Z", tags: ["tax"]
        )
        let same = FileFollowEntry(
            externalID: "a.txt", path: "/root/a.txt", title: "a.txt",
            mediaType: "text/plain", size: 3, modified: "3:1795910400000",
            folderPath: "receipts/2026", fileCreatedAt: "2026-11-28T00:00:00Z", tags: ["tax"]
        )
        let changed = FileFollowEntry(
            externalID: "a.txt", path: "/root/a.txt", title: "a.txt",
            mediaType: "text/plain", size: 4, modified: "4:1795910400000",
            folderPath: "receipts/2026", fileCreatedAt: "2026-11-28T00:00:00Z", tags: ["tax"]
        )
        XCTAssertEqual(FileFollowWalk.fingerprint([first]), FileFollowWalk.fingerprint([same]))
        XCTAssertNotEqual(FileFollowWalk.fingerprint([first]), FileFollowWalk.fingerprint([changed]))
    }

    func testMagicByteMimeSniffingHandlesBinaryAndSpoofedTypes() {
        XCTAssertEqual(
            FileFollowMime.resolve(prefix: Data("%PDF-1.7\n".utf8), declared: "application/octet-stream"),
            "application/pdf"
        )
        XCTAssertEqual(
            FileFollowMime.resolve(prefix: Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]), declared: "image/jpeg"),
            "image/png"
        )
        XCTAssertEqual(
            FileFollowMime.resolve(prefix: Data([0xFF, 0xD8, 0xFF, 0xE0]), declared: "application/octet-stream"),
            "image/jpeg"
        )
        XCTAssertEqual(
            FileFollowMime.resolve(prefix: Data("<html><body>hi</body></html>".utf8), declared: "text/plain"),
            "text/html"
        )
        XCTAssertEqual(
            FileFollowMime.resolve(prefix: Data("<svg></svg>".utf8), declared: "image/png"),
            "image/svg+xml"
        )
        XCTAssertEqual(
            FileFollowMime.resolve(
                prefix: Data([0x50, 0x4B, 0x03, 0x04]),
                declared: "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            ),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        )
        XCTAssertEqual(
            FileFollowMime.resolve(prefix: Data("hello world\n".utf8), declared: "application/octet-stream"),
            "text/plain"
        )
    }
}
