import XCTest

@testable import CentraidApp

@MainActor
final class TodayGlanceWriterTests: XCTestCase {
    func testKeepWritesTheSharedSnapshotAndReloadsItsWidgetTimelines() throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("centraid-glance-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }

        let document = Data(#"{"v":1,"title":"Today","day":"2026-11-28","summary":"One event","lines":[]}"#.utf8)
        var reloads = 0
        try TodayGlanceWriter.keep(document, in: directory) { reloads += 1 }

        let file = directory.appendingPathComponent(TodayGlanceSnapshot.fileName)
        let stored = try Data(contentsOf: file)
        XCTAssertEqual(TodayGlanceSnapshot.decode(stored)?.summary, "One event")
        XCTAssertEqual(
            try file.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup,
            true
        )
        XCTAssertEqual(reloads, 1)
    }

    func testKeepFailsWithoutAContainerInsteadOfClaimingAWrite() {
        var reloaded = false
        XCTAssertThrowsError(try TodayGlanceWriter.keep(Data(), in: nil) { reloaded = true })
        XCTAssertFalse(reloaded)
    }
}
