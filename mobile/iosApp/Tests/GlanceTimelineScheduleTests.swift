import XCTest

@testable import CentraidApp

final class GlanceTimelineScheduleTests: XCTestCase {
    func testWidgetSchedulesAStaleNeutralEntryAtRustRefreshDeadline() {
        let now = Date(timeIntervalSince1970: 1_795_651_100)
        let refresh = Date(timeIntervalSince1970: 1_795_651_200)

        XCTAssertEqual(
            GlanceTimelineSchedule.dates(now: now, refreshDate: refresh),
            [now, refresh]
        )
        XCTAssertEqual(GlanceTimelineSchedule.dates(now: now, refreshDate: now), [now])
        XCTAssertEqual(GlanceTimelineSchedule.dates(now: now, refreshDate: nil), [now])
    }
}
