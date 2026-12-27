import XCTest

@testable import CentraidApp

final class PhotoVideoTests: XCTestCase {
    func testTheScrubberStaysInsideTheTrack() {
        XCTAssertEqual(MediaPlaybackMath.progress(position: 10, duration: 0), 0)
        XCTAssertEqual(MediaPlaybackMath.progress(position: 25, duration: 60), 25.0 / 60.0, accuracy: 0.0001)
        XCTAssertEqual(MediaPlaybackMath.progress(position: 70, duration: 60), 1)
        XCTAssertEqual(MediaPlaybackMath.progress(position: -5, duration: 60), 0)
        XCTAssertEqual(MediaPlaybackMath.progress(position: .nan, duration: 60), 0)
    }

    func testTheBarsGoBlackOnlyWhileTheControlsAreHiddenAndNothingElseIsOpen() {
        XCTAssertTrue(PhotoGridMath.barsHidden(chromeHidden: true, detailsOpen: false, slideshow: false))
        XCTAssertFalse(PhotoGridMath.barsHidden(chromeHidden: false, detailsOpen: false, slideshow: false))
        XCTAssertFalse(PhotoGridMath.barsHidden(chromeHidden: true, detailsOpen: true, slideshow: false))
        XCTAssertFalse(PhotoGridMath.barsHidden(chromeHidden: true, detailsOpen: false, slideshow: true))
    }

    func testTheStripStandsUnderEveryKindWhileTheControlsShow() {
        XCTAssertTrue(PhotoGridMath.showsStrip(chromeHidden: false, detailsOpen: false, slideshow: false, neighbours: 5))
        XCTAssertFalse(PhotoGridMath.showsStrip(chromeHidden: true, detailsOpen: false, slideshow: false, neighbours: 5))
        XCTAssertFalse(PhotoGridMath.showsStrip(chromeHidden: false, detailsOpen: true, slideshow: false, neighbours: 5))
        XCTAssertFalse(PhotoGridMath.showsStrip(chromeHidden: false, detailsOpen: false, slideshow: true, neighbours: 5))
        XCTAssertFalse(PhotoGridMath.showsStrip(chromeHidden: false, detailsOpen: false, slideshow: false, neighbours: 1))
    }

    func testAPickerTileIsFadedChosenOrOpen() {
        XCTAssertEqual(PhotoGridMath.pickMark(selecting: true, selected: true, existing: true), .existing)
        XCTAssertEqual(PhotoGridMath.pickMark(selecting: true, selected: true, existing: false), .chosen)
        XCTAssertEqual(PhotoGridMath.pickMark(selecting: true, selected: false, existing: false), .open)
        XCTAssertEqual(PhotoGridMath.pickMark(selecting: false, selected: true, existing: false), .none)
    }
}
