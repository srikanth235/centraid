import XCTest

extension XCUIApplication {
    /// The Photos tile opens On this day when a past year has photos, and the Library otherwise.
    func goOnToPhotoLibrary() {
        let filter = buttons["photos-filter-menu"].firstMatch
        let all = buttons["header/library"].firstMatch
        let either = XCTNSPredicateExpectation(
            predicate: NSPredicate { _, _ in filter.exists || all.exists }, object: nil
        )
        _ = XCTWaiter().wait(for: [either], timeout: 10)
        if all.exists {
            XCTAssertEqual(all.label, "All photos")
            all.tap()
        }
        XCTAssertTrue(filter.waitForExistence(timeout: 10))
    }

    func openPhotoLibrary() {
        launchEnvironment["CENTRAID_DEV_SEED"] = ProcessInfo.processInfo.environment["CENTRAID_DEV_SEED"]
        launch()
        XCTAssertTrue(el("tile/people").waitForExistence(timeout: 40))
        let tile = el("tile/photos")
        for _ in 0..<10 {
            if tile.exists {
                let title = tile.staticTexts.firstMatch
                let target = title.exists ? title.frame : tile.frame
                if target.minY > 80 && target.maxY < frame.maxY - 115 {
                    coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: target.midX, dy: target.midY)).tap()
                    goOnToPhotoLibrary()
                    return
                }
                if target.minY <= 80 { swipeDown(); continue }
            }
            swipeUp()
        }
        XCTFail("Could not reach Photos")
    }
}

final class PhotosSelectTests: XCTestCase {
    @MainActor private func library(at zoom: String) -> XCUIApplication {
        let app = XCUIApplication()
        app.openPhotoLibrary()
        app.swipeDown()
        let segment = app.buttons["photo-grid-zoom-\(zoom)"].firstMatch
        XCTAssertTrue(segment.waitForExistence(timeout: 5))
        if !segment.isSelected { segment.tap() }
        return app
    }

    @MainActor func testLongPressSelectsOnlyTheHeldPhotoAndTapStillOpensIt() throws {
        continueAfterFailure = false
        for zoom in ["all", "months"] {
            let app = library(at: zoom)
            app.swipeUp()
            let tiles = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'tile/'"))
            let id = try XCTUnwrap(tiles.allElementsBoundByIndex.first {
                $0.frame.minY > 180 && $0.frame.maxY < app.frame.maxY - 150 && app.hittable($0)
            }?.identifier)
            let tile = app.buttons[id].firstMatch
            tile.press(forDuration: 0.8)
            XCTAssertTrue(app.staticTexts["1 selected"].firstMatch.waitForExistence(timeout: 5), zoom)
            XCTAssertEqual(tiles.allElementsBoundByIndex.filter(\.isSelected).map(\.identifier), [id], zoom)
            XCTAssertFalse(app.el("viewer/media").exists)
            app.buttons["selection/done"].firstMatch.tap()
            XCTAssertTrue(app.buttons["photos-filter-menu"].firstMatch.waitForExistence(timeout: 5))
            tile.tap()
            XCTAssertTrue(app.el("viewer/media").waitForExistence(timeout: 5), zoom)
            app.terminate()
        }
    }

    @MainActor func testADragMarksThePhotosUnderTheFinger() throws {
        continueAfterFailure = false
        for zoom in ["all", "months"] {
            let app = library(at: zoom)
            app.swipeDown()
            app.buttons["photos-filter-menu"].firstMatch.tap()
            app.buttons["filter/select"].firstMatch.tap()
            XCTAssertTrue(app.buttons["selection/done"].firstMatch.waitForExistence(timeout: 5))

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
        app.openPhotoLibrary()
        let add = app.buttons["header/add"].firstMatch
        XCTAssertTrue(add.waitForExistence(timeout: 40))
        add.tap()
        XCTAssertTrue(app.buttons["Choose a file"].firstMatch.waitForExistence(timeout: 5))
    }
}
