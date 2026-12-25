import UIKit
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
            for y in [9, select.frame.midY] {
                XCTAssertLessThan(
                    try Self.sampleLuminance(image, screenWidth: app.frame.width, x: 6, y: y), 0.4,
                    "\(mode): photographs under the bar lie below a dark ground, to the top of the screen"
                )
            }
            XCTAssertGreaterThan(
                try Self.contrast(image, screenWidth: app.frame.width, in: CGRect(x: 50, y: 22, width: 50, height: 24)), 4.5,
                "\(mode): the clock reads over photographs"
            )
            try expectPageKey(select, in: image, app: app, mode: mode)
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
            let starred = app.el("filter/starred")
            XCTAssertTrue(starred.waitForExistence(timeout: 10), "\(mode) filter menu opens")
            if starred.exists { starred.tap() }
            XCTAssertTrue(app.staticTexts["4 photos"].firstMatch.waitForExistence(timeout: 10))
            let few = app.screenshot()
            XCTAssertEqual(
                try Self.sampleLuminance(few, screenWidth: app.frame.width, x: 6, y: select.frame.midY) < 0.4,
                mode == "dark",
                "\(mode): a bar with no photograph under it stands on the page"
            )
            try expectPageKey(select, in: few, app: app, mode: mode)
            select.tap()
            let done = app.buttons.matching(NSPredicate(format: "label == %@", "Done")).firstMatch
            XCTAssertTrue(done.waitForExistence(timeout: 10))
            if done.exists { done.tap() }
            XCTAssertTrue(select.waitForExistence(timeout: 10))
            app.terminate()
        }
    }

    @MainActor private func expectPageKey(
        _ key: XCUIElement, in image: XCUIScreenshot, app: XCUIApplication, mode: String
    ) throws {
        XCTAssertEqual(
            try Self.sampleLuminance(image, screenWidth: app.frame.width, x: key.frame.minX + 8, y: key.frame.midY) < 0.5,
            mode == "dark",
            "\(mode): the plate and the word on it are of one appearance"
        )
        XCTAssertGreaterThan(
            try Self.contrast(
                image, screenWidth: app.frame.width, in: key.frame.insetBy(dx: 12, dy: key.frame.height * 0.3)
            ), 4.5,
            "\(mode): the word reads on its plate"
        )
    }

    private static func contrast(_ screenshot: XCUIScreenshot, screenWidth: CGFloat, in area: CGRect) throws -> Double {
        let image = try XCTUnwrap(screenshot.image.cgImage)
        let scale = CGFloat(image.width) / max(screenWidth, 1)
        let region = try XCTUnwrap(image.cropping(to: area.applying(.init(scaleX: scale, y: scale))))
        let context = try XCTUnwrap(CGContext(
            data: nil, width: region.width, height: region.height, bitsPerComponent: 8, bytesPerRow: region.width * 4,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ))
        context.draw(region, in: CGRect(x: 0, y: 0, width: region.width, height: region.height))
        let bytes = try XCTUnwrap(context.data).assumingMemoryBound(to: UInt8.self)
        let luminances = stride(from: 0, to: region.width * region.height * 4, by: 4).map { pixel in
            zip([0.2126, 0.7152, 0.0722], 0..<3).reduce(0.0) { sum, channel in
                let value = Double(bytes[pixel + channel.1]) / 255
                return sum + channel.0 * (value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4))
            }
        }
        return (try XCTUnwrap(luminances.max()) + 0.05) / (try XCTUnwrap(luminances.min()) + 0.05)
    }

    private static func sampleLuminance(_ screenshot: XCUIScreenshot, screenWidth: CGFloat, x: CGFloat, y: CGFloat) throws -> Double {
        let image = try XCTUnwrap(screenshot.image.cgImage)
        let scale = CGFloat(image.width) / max(screenWidth, 1)
        let sample = CGRect(x: x * scale, y: y * scale, width: 4 * scale, height: 4 * scale)
        let region = try XCTUnwrap(image.cropping(to: sample))
        let context = try XCTUnwrap(CGContext(
            data: nil, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ))
        context.draw(region, in: CGRect(x: 0, y: 0, width: 1, height: 1))
        let bytes = try XCTUnwrap(context.data).assumingMemoryBound(to: UInt8.self)
        return (Double(bytes[0]) + Double(bytes[1]) + Double(bytes[2])) / 765
    }
}
