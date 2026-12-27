import XCTest

@testable import CentraidApp

@MainActor
final class TodayGlanceWriterTests: XCTestCase {
    func testGlanceSelectsTheNextTimedItemAndKeepsRemindersSeparate() throws {
        let data = Data("""
        {
          "v":1,"day":"2026-11-26","title":"Up next","summary":"Today","refresh_after_ms":3000,
          "lines":[
            {"kind":"event","text":"Holiday","url":"a","all_day":true,"at_ms":0},
            {"kind":"event","text":"Ended","url":"b","at_ms":1000},
            {"kind":"event","text":"Meeting","url":"c","at_ms":2000,"time":"12:00"}
          ],
          "tomorrow_label":"Tomorrow","tomorrow":[{"kind":"task","text":"Call","url":"d"}],
          "owner_vault_id":"one/two","quick_add_url":"centraid://open/task/new?owner_vault_id=one%2Ftwo",
          "reminder_count":6,"reminder_summary":"6 today","reminders":[{"kind":"task","text":"Read","url":"e"}]
        }
        """.utf8)
        var snapshot = try XCTUnwrap(TodayGlanceSnapshot.decode(data))
        XCTAssertEqual(snapshot.next(now: Date(timeIntervalSince1970: 1))?.time, "12:00")
        XCTAssertEqual(snapshot.next(now: Date(timeIntervalSince1970: 2))?.text, "Holiday")
        XCTAssertNil(snapshot.next(now: Date(timeIntervalSince1970: 3)))
        XCTAssertEqual(snapshot.tomorrow?.first?.text, "Call")
        XCTAssertEqual(snapshot.reminderCount, 6)
        XCTAssertEqual(snapshot.reminders?.first?.text, "Read")
        XCTAssertNotNil(snapshot.quickAdd)
        snapshot.ownerVaultId = "other"
        XCTAssertNil(snapshot.quickAdd)
    }

    func testWhatsNextDoesNotReadExpiredCountsOrPastAppointments() throws {
        let data = Data("""
        {
          "v":1,"day":"2026-11-26","title":"Up next","summary":"1 event","refresh_after_ms":3000,
          "lines":[{"kind":"event","text":"Dentist","url":"a","at_ms":2000}],
          "nothing_else":"Nothing else today","stale_sentence":"Open Centraid to refresh"
        }
        """.utf8)
        var snapshot = try XCTUnwrap(TodayGlanceSnapshot.decode(data))
        let stale = Date(timeIntervalSince1970: 3)
        XCTAssertEqual(WhatsNextIntent.answer(for: snapshot, now: Date(timeIntervalSince1970: 1)), "Dentist")
        XCTAssertEqual(WhatsNextIntent.answer(for: snapshot, now: Date(timeIntervalSince1970: 2)), "Nothing else today")
        XCTAssertEqual(WhatsNextIntent.answer(for: snapshot, now: stale), "Open Centraid to refresh")
        snapshot.staleSentence = nil
        XCTAssertEqual(WhatsNextIntent.answer(for: snapshot, now: stale), KitWords.OPEN_DAY_PROMPT)
        XCTAssertEqual(WhatsNextIntent.answer(for: nil, now: stale), KitWords.OPEN_DAY_PROMPT)
        snapshot.lines = []
        snapshot.summary = "Nothing today"
        XCTAssertEqual(WhatsNextIntent.answer(for: snapshot, now: Date(timeIntervalSince1970: 1)), "Nothing today")
    }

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

    func testKeepSkipsWriteAndReloadWhenBytesAreUnchanged() throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("centraid-glance-dedup-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }

        let first = Data(#"{"v":1,"title":"Today","day":"2026-11-28","summary":"One event","lines":[]}"#.utf8)
        let second = Data(#"{"v":1,"title":"Today","day":"2026-11-28","summary":"Two events","lines":[]}"#.utf8)
        var reloads = 0

        try TodayGlanceWriter.keep(first, in: directory) { reloads += 1 }
        try TodayGlanceWriter.keep(first, in: directory) { reloads += 1 }
        XCTAssertEqual(reloads, 1)

        try TodayGlanceWriter.keep(second, in: directory) { reloads += 1 }
        XCTAssertEqual(reloads, 2)
    }

    func testHealthKeepSkipsReloadWhenBytesAreUnchanged() throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("centraid-health-glance-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }

        let first = Data(#"{"v":1,"title":"Health","day":"2026-11-28","summary":"On track","metrics":[],"lines":[]}"#.utf8)
        let second = Data(#"{"v":1,"title":"Health","day":"2026-11-28","summary":"Updated","metrics":[],"lines":[]}"#.utf8)
        var reloads = 0

        try HealthGlanceWriter.keep(document: first, in: directory) { reloads += 1 }
        try HealthGlanceWriter.keep(document: first, in: directory) { reloads += 1 }
        XCTAssertEqual(reloads, 1)

        try HealthGlanceWriter.keep(document: second, in: directory) { reloads += 1 }
        XCTAssertEqual(reloads, 2)
    }

    func testKeepFailsWithoutAContainerInsteadOfClaimingAWrite() {
        var reloaded = false
        XCTAssertThrowsError(try TodayGlanceWriter.keep(Data(), in: nil) { reloaded = true })
        XCTAssertFalse(reloaded)
    }
}
