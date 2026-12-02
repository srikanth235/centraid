import XCTest

@testable import CentraidApp

final class HealthGlanceSnapshotTests: XCTestCase {
    private let sample = """
        {"v":1,"owner_vault_id":"vault-a","title":"Health","day":"2026-11-11",
         "summary":"8,412 steps · 1 workout",
         "metrics":[{"metric":"steps","value":8412,"unit":"count","label":"8,412 steps"}],
         "lines":[{"text":"Morning walk","url":"centraid://open/workout/w1","kind":"workout"}],
         "open":"centraid://open/health","refresh_after_ms":1794438000000,
         "stale_title":"Not updated today","stale_sentence":"Open Centraid to refresh","future_key":true}
        """

    func testDecodesRustOwnedSnapshotShape() throws {
        let snapshot = try XCTUnwrap(HealthGlanceSnapshot.decode(Data(sample.utf8)))
        XCTAssertEqual(snapshot.v, 1)
        XCTAssertEqual(snapshot.ownerVaultId, "vault-a")
        XCTAssertEqual(snapshot.title, "Health")
        XCTAssertEqual(snapshot.day, "2026-11-11")
        XCTAssertEqual(snapshot.summary, "8,412 steps · 1 workout")
        XCTAssertEqual(snapshot.metrics.map(\.metric), ["steps"])
        XCTAssertEqual(snapshot.metrics[0].value, 8_412)
        XCTAssertEqual(snapshot.metrics[0].label, "8,412 steps")
        XCTAssertEqual(snapshot.lines.first?.text, "Morning walk")
        XCTAssertEqual(snapshot.open, "centraid://open/health")
        XCTAssertEqual(snapshot.staleTitle, "Not updated today")
    }

    func testUnknownVersionAndMalformedJSONAreRejected() {
        XCTAssertNil(HealthGlanceSnapshot.decode(Data(sample.replacingOccurrences(of: "\"v\":1", with: "\"v\":2").utf8)))
        XCTAssertNil(HealthGlanceSnapshot.decode(Data("{".utf8)))
        XCTAssertNil(HealthGlanceSnapshot.decode(Data(#"{"version":1}"#.utf8)))
    }

    func testStaleEntryBeginsAtCoreSuppliedEpochDeadline() throws {
        let snapshot = try XCTUnwrap(HealthGlanceSnapshot.decode(Data(sample.utf8)))
        let deadline = try XCTUnwrap(snapshot.refreshDate)
        XCTAssertFalse(snapshot.isStale(now: deadline.addingTimeInterval(-0.001)))
        XCTAssertTrue(snapshot.isStale(now: deadline))
        XCTAssertEqual(deadline.timeIntervalSince1970, 1_794_438_000)
    }

    func testWidgetURLUsesOnlyRustCanonicalCentraidOpenLink() throws {
        let url = try XCTUnwrap(HealthGlanceSnapshot.appURL("centraid://open/health"))
        XCTAssertEqual(url.absoluteString, "centraid://open/health")
        XCTAssertNil(HealthGlanceSnapshot.appURL("https://example.com/health"))
        XCTAssertNil(HealthGlanceSnapshot.appURL("centraid://health?open=home"))
    }
}
