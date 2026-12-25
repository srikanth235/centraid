import XCTest

final class ListTests: XCTestCase {
    @MainActor private func open(_ room: String) -> XCUIApplication {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["CENTRAID_DEV_SEED"] = ProcessInfo.processInfo.environment["CENTRAID_DEV_SEED"]
        app.launchEnvironment["CENTRAID_DEV_ROOM"] = room
        app.launch()
        return app
    }

    @MainActor private func rows(_ app: XCUIApplication) -> XCUIElementQuery {
        app.buttons.matching(NSPredicate(format: "label CONTAINS ', Edited '"))
    }

    @MainActor private func drag(_ row: XCUIElement, dx: CGFloat, dy: CGFloat) {
        let start = row.coordinate(withNormalizedOffset: CGVector(dx: 0.7, dy: 0.5))
        start.press(
            forDuration: 0.01, thenDragTo: start.withOffset(CGVector(dx: dx, dy: dy)),
            withVelocity: 300, thenHoldForDuration: 0.1
        )
    }

    @MainActor func testAListScrollsSwipesAndKeepsItsPlace() {
        let app = open("notes")
        XCTAssertTrue(rows(app).firstMatch.waitForExistence(timeout: 40))
        let row = app.buttons[rows(app).element(boundBy: 5).label].firstMatch
        let trash = app.buttons["Move to trash"].firstMatch
        let top = row.frame.minY
        drag(rows(app).element(boundBy: 3), dx: -20, dy: -260)
        XCTAssertFalse(trash.exists, "a scroll opens no row")
        XCTAssertLessThan(row.frame.minY, top - 100, "a drag that starts on a row scrolls")

        let place = row.frame.minY
        row.tap()
        let back = app.buttons["Back to Notes"].firstMatch
        XCTAssertTrue(back.waitForExistence(timeout: 10))
        back.tap()
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        XCTAssertEqual(row.frame.minY, place, accuracy: 1, "back shows the list where it was")

        drag(row, dx: -120, dy: 4)
        XCTAssertTrue(trash.waitForExistence(timeout: 5))
        trash.coordinate(withNormalizedOffset: CGVector(dx: 0.1, dy: 0.15)).tap()
        XCTAssertTrue(row.waitForNonExistence(timeout: 10), "the whole key takes the tap")
        app.buttons["Undo"].firstMatch.tap()
        XCTAssertTrue(row.waitForExistence(timeout: 10))
    }
}
