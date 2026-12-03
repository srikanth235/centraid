import XCTest
@testable import CentraidApp

final class RoomSwipeTests: XCTestCase {
    func testAShortSwipeCloses() {
        XCTAssertFalse(RoomSwipeMath.restsOpen(translation: -30, wasOpen: false))
    }

    func testASwipePastHalfTheKeyRestsOpenOnTheKey() {
        XCTAssertTrue(RoomSwipeMath.restsOpen(translation: -50, wasOpen: false))
    }

    func testAFullSwipeOnlyRevealsTheKey() {
        XCTAssertEqual(RoomSwipeMath.reach(translation: -400, wasOpen: false), RoomSwipeMath.keyWidth)
        XCTAssertTrue(RoomSwipeMath.restsOpen(translation: -400, wasOpen: false))
    }

    func testAnOpenRowSwipedBackCloses() {
        XCTAssertFalse(RoomSwipeMath.restsOpen(translation: 60, wasOpen: true))
    }

    func testTheRowNeverSlidesTowardItsTrailingEdge() {
        XCTAssertEqual(RoomSwipeMath.reach(translation: 50, wasOpen: false), 0)
    }
}
