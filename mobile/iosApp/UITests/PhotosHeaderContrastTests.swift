import XCTest

final class PhotosHeaderContrastTests: XCTestCase {
    override func setUpWithError() throws { continueAfterFailure = true }

    @MainActor func testHeaderContrastAndSelectionAcrossAppearances() throws {
        for mode in ["light", "dark", "largest"] {
            let app = XCUIApplication()
            app.launchEnvironment["CENTRAID_DEV_SEED"] = ProcessInfo.processInfo.environment["CENTRAID_DEV_SEED"]
            app.launchEnvironment["CENTRAID_UI_APPEARANCE"] = mode == "dark" ? "dark" : "light"
            if mode == "largest" { app.launchArguments = ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXXXL"] }
            app.launch()
            XCTAssertTrue(app.el("tile/people").waitForExistence(timeout: 40))
            let tile = app.el("tile/photos")
            var opened = false
            for _ in 0..<10 {
                if tile.exists {
                    let title = tile.staticTexts.firstMatch
                    let frame = title.exists ? title.frame : tile.frame
                    if frame.minY > 80 && frame.maxY < app.frame.maxY - 115 {
                        app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: frame.midX, dy: frame.midY)).tap()
                        opened = true
                        break
                    }
                    if frame.minY <= 80 { app.swipeDown(); continue }
                }
                app.swipeUp()
            }
            XCTAssertTrue(opened)
            let select = app.buttons.matching(identifier: "header/select").firstMatch
            XCTAssertTrue(select.waitForExistence(timeout: 10))
            guard select.exists else { app.terminate(); continue }
            let subtitle = app.staticTexts.matching(identifier: "photo-subtitle").firstMatch
            XCTAssertTrue(subtitle.exists)
            if subtitle.exists {
                XCTAssertLessThan(subtitle.frame.height, 80, "Subtitle bounds exclude the decorative header and fade")
            }
            let image = app.screenshot()
            let attachment = XCTAttachment(screenshot: image)
            attachment.name = "photos-header-\(mode)"
            attachment.lifetime = .keepAlways
            add(attachment)
            if let directory = ProcessInfo.processInfo.environment["CENTRAID_UI_PROOF_DIR"] {
                try image.pngRepresentation.write(to: URL(fileURLWithPath: directory).appendingPathComponent("photos-header-\(mode).png"))
                try app.debugDescription.write(toFile: "\(directory)/photos-header-\(mode).txt", atomically: true, encoding: .utf8)
            }
            var headerIssues: [String] = []
            try app.performAccessibilityAudit(for: .contrast) { issue in
                if let snapshot = try? issue.element?.snapshot(),
                   ["header/select", "photos-filter-menu", "photo-subtitle"].contains(snapshot.identifier) {
                    headerIssues.append("\(snapshot.identifier)|\(snapshot.label)|\(snapshot.frame)")
                }
                return true
            }
            XCTAssertTrue(headerIssues.isEmpty, "\(mode) header contrast: \(headerIssues)")
            let filter = app.buttons.matching(identifier: "photos-filter-menu").firstMatch
            XCTAssertTrue(filter.exists)
            filter.tap()
            let allPhotos = app.el("filter/all")
            XCTAssertTrue(allPhotos.waitForExistence(timeout: 10), "\(mode) filter menu opens")
            if allPhotos.exists { allPhotos.tap() }
            select.tap()
            let done = app.buttons.matching(NSPredicate(format: "label == %@", "Done")).firstMatch
            XCTAssertTrue(done.waitForExistence(timeout: 10))
            if done.exists { done.tap() }
            XCTAssertTrue(select.waitForExistence(timeout: 10))
            app.terminate()
        }
    }
}
