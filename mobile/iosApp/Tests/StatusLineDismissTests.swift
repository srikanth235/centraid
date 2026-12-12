import XCTest

@testable import CentraidApp

final class StatusLineDismissTests: XCTestCase {
    func testASwipeDownOrSidewaysDismissesADoneLine() {
        XCTAssertTrue(StatusLineDismiss.dismisses(CGSize(width: 0, height: 40)))
        XCTAssertTrue(StatusLineDismiss.dismisses(CGSize(width: -70, height: 4)))
        XCTAssertTrue(StatusLineDismiss.dismisses(CGSize(width: 60, height: 0)))
    }

    func testANudgeOrAnUpwardDragDoesNot() {
        XCTAssertFalse(StatusLineDismiss.dismisses(CGSize(width: 10, height: 12)))
        XCTAssertFalse(StatusLineDismiss.dismisses(CGSize(width: 0, height: -60)))
    }
}
