import XCTest
@testable import CentraidApp

final class RoomSwipeTests: XCTestCase {
    private let key = RoomSwipeMath.minKeyWidth

    func testAShortSwipeCloses() {
        XCTAssertFalse(RoomSwipeMath.restsOpen(translation: -30, wasOpen: false, key: key))
    }

    func testASwipePastHalfTheKeyRestsOpenOnTheKey() {
        XCTAssertTrue(RoomSwipeMath.restsOpen(translation: -50, wasOpen: false, key: key))
    }

    func testAFullSwipeOnlyRevealsTheKey() {
        XCTAssertEqual(RoomSwipeMath.reach(translation: -400, wasOpen: false, key: key), key)
        XCTAssertTrue(RoomSwipeMath.restsOpen(translation: -400, wasOpen: false, key: key))
    }

    func testAnOpenRowSwipedBackCloses() {
        XCTAssertFalse(RoomSwipeMath.restsOpen(translation: 60, wasOpen: true, key: key))
    }

    func testTheRowNeverSlidesTowardItsTrailingEdge() {
        XCTAssertEqual(RoomSwipeMath.reach(translation: 50, wasOpen: false, key: key), 0)
    }

    func testTheKeyWidensToItsLabelButNeverNarrowsBelowAThumb() {
        XCTAssertEqual(RoomSwipeMath.keyWidth(label: 40), RoomSwipeMath.minKeyWidth)
        XCTAssertEqual(RoomSwipeMath.keyWidth(label: 112.3), 113)
        XCTAssertEqual(RoomSwipeMath.reach(translation: -400, wasOpen: false, key: 113), 113)
    }

    func testASwipeMostOfTheWayAcrossPerformsTheKey() {
        XCTAssertTrue(RoomSwipeMath.performs(translation: -300, wasOpen: false, key: key, row: 390))
        XCTAssertFalse(RoomSwipeMath.performs(translation: -120, wasOpen: false, key: key, row: 390))
        XCTAssertFalse(RoomSwipeMath.performs(translation: -400, wasOpen: false, key: key, row: 0))
    }

    @MainActor func testOnlyAClearlySidewaysDragBelongsToTheRow() {
        XCTAssertTrue(SidewaysPan.isSideways(CGPoint(x: -300, y: 40)))
        XCTAssertFalse(SidewaysPan.isSideways(CGPoint(x: -300, y: 260)))
        XCTAssertFalse(SidewaysPan.isSideways(CGPoint(x: 20, y: -300)))
        XCTAssertFalse(SidewaysPan.isSideways(.zero))
    }

    @MainActor func testOnlyTheLeadingMarginIsReservedForHome() {
        let page = CGRect(x: 10, y: 0, width: 402, height: 850)
        let width = EdgeSwipeHome.width
        XCTAssertFalse(SidewaysPan.acceptsStart(x: 14, in: page, reserved: width, rightToLeft: false))
        XCTAssertTrue(SidewaysPan.acceptsStart(x: 26, in: page, reserved: width, rightToLeft: false))
        XCTAssertTrue(SidewaysPan.acceptsStart(x: 408, in: page, reserved: width, rightToLeft: false))
        XCTAssertFalse(SidewaysPan.acceptsStart(x: 408, in: page, reserved: width, rightToLeft: true))
        XCTAssertTrue(SidewaysPan.acceptsStart(x: 396, in: page, reserved: width, rightToLeft: true))
        XCTAssertTrue(SidewaysPan.acceptsStart(x: 14, in: page, reserved: width, rightToLeft: true))
        XCTAssertTrue(SidewaysPan.acceptsStart(x: 14, in: page, reserved: 0, rightToLeft: false))
    }

    func testADropNamesTheMovableRowItNowStandsBefore() {
        let rows = ["a", "b", "", "c"].map { id in
            Centraid_Core_V1_RoomRow.with { $0.selectorID = id; $0.moveSelectorID = id.isEmpty ? "" : "\(id)/move" }
        }
        XCTAssertEqual(RoomReorder.before(rows: rows, over: 0, lowerHalf: false), "a")
        XCTAssertEqual(RoomReorder.before(rows: rows, over: 1, lowerHalf: true), "c")
        XCTAssertEqual(RoomReorder.before(rows: rows, over: 3, lowerHalf: true), "")
    }
}
