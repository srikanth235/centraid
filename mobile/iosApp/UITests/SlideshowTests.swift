import XCTest

final class SlideshowTests: XCTestCase {
    @MainActor func testTheCloseKeyAndASwipeDownBothCloseTheSlideshow() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["CENTRAID_DEV_SEED"] = ProcessInfo.processInfo.environment["CENTRAID_DEV_SEED"]
        app.launchEnvironment["CENTRAID_DEV_ROOM"] = "photos"
        app.launch()
        let photo = app.buttons["Neem tree"].firstMatch
        XCTAssertTrue(photo.waitForExistence(timeout: 40))
        photo.tap()

        let slides = app.images.matching(identifier: "viewer/media")
        for bySwipe in [false, true] {
            XCTAssertTrue(app.buttons["Info"].firstMatch.waitForExistence(timeout: 10))
            XCTAssertEqual(slides.count, 1, "the photo alone")
            let back = app.buttons["back"].firstMatch.frame
            app.buttons["More"].firstMatch.tap()
            app.buttons["Slideshow"].firstMatch.tap()
            XCTAssertTrue(slides.element(boundBy: 1).waitForExistence(timeout: 10))
            if bySwipe {
                app.swipeDown()
            } else {
                app.coordinate(withNormalizedOffset: .zero)
                    .withOffset(CGVector(dx: app.frame.maxX - back.midX, dy: back.midY)).tap()
            }
            XCTAssertTrue(slides.element(boundBy: 1).waitForNonExistence(timeout: 10), bySwipe ? "swipe" : "key")
        }
    }
}
