import XCTest

final class PhotosSelectTests: XCTestCase {
    @MainActor func testADragMarksThePhotosUnderTheFinger() throws {
        continueAfterFailure = false
        for zoom in ["All", "Months"] {
            let app = XCUIApplication()
            app.launchEnvironment["CENTRAID_DEV_SEED"] = ProcessInfo.processInfo.environment["CENTRAID_DEV_SEED"]
            app.launchEnvironment["CENTRAID_DEV_ROOM"] = "photos"
            app.launch()
            let select = app.buttons["header/select"].firstMatch
            XCTAssertTrue(select.waitForExistence(timeout: 40))
            app.swipeDown()
            if zoom != "All" {
                app.buttons[zoom].firstMatch.tap()
                app.swipeDown()
            }
            select.tap()

            let photos = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'tile/'"))
            let middle = photos.allElementsBoundByIndex
                .map { (id: $0.identifier, frame: $0.frame) }
                .filter { $0.frame.minY > 250 && $0.frame.maxY < app.frame.maxY - 150 }
            let row = try XCTUnwrap(
                Dictionary(grouping: middle, by: \.frame.minY).values.first { $0.count > 3 }
            ).sorted { $0.frame.minX < $1.frame.minX }
            func press(_ from: CGRect, to: CGRect) {
                let origin = app.coordinate(withNormalizedOffset: .zero)
                origin.withOffset(CGVector(dx: from.midX, dy: from.midY)).press(
                    forDuration: 0.01, thenDragTo: origin.withOffset(CGVector(dx: to.midX, dy: to.midY)),
                    withVelocity: 300, thenHoldForDuration: 0.1
                )
            }
            func expectMarked(_ ids: [String]) {
                XCTAssertTrue(app.staticTexts["\(ids.count) selected"].firstMatch.waitForExistence(timeout: 5), zoom)
                XCTAssertEqual(photos.allElementsBoundByIndex.filter(\.isSelected).map(\.identifier).sorted(), ids.sorted(), zoom)
            }

            press(row[0].frame, to: row[2].frame)
            expectMarked(row[0...2].map(\.id))
            press(row[2].frame, to: row[1].frame)
            expectMarked([row[0].id])
            app.terminate()
        }
    }

    @MainActor func testTheAddKeyOffersAFile() throws {
        let app = XCUIApplication()
        app.launchEnvironment["CENTRAID_DEV_SEED"] = ProcessInfo.processInfo.environment["CENTRAID_DEV_SEED"]
        app.launchEnvironment["CENTRAID_DEV_ROOM"] = "photos"
        app.launch()
        let add = app.buttons["header/add"].firstMatch
        XCTAssertTrue(add.waitForExistence(timeout: 40))
        add.tap()
        XCTAssertTrue(app.buttons["Choose a file"].firstMatch.waitForExistence(timeout: 5))
    }
}
