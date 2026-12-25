import SwiftUI
import XCTest
@testable import CentraidApp

@MainActor
final class MenuInCardTests: XCTestCase {
    override func setUp() {
        super.setUp()
        AccessibilityTree.turnOn()
    }

    private func menu(_ id: String, _ label: String) -> Centraid_Core_V1_RoomBlock {
        .with { block in
            block.choice.selectorID = id
            block.choice.label = label
            block.choice.style = .menu
            block.choice.options = [.with { $0.id = "a"; $0.label = "Travel"; $0.selected = true }]
        }
    }

    func testAMenuInACardStartsAndEndsWhereItsRowsDo() throws {
        let section = Centraid_Core_V1_RoomSection.with { section in
            section.heading = "File"
            section.style = .card
            section.blocks = [menu("csv/account", "Into"), menu("csv/date", "Date")]
        }
        let callbacks = RoomCallbacks(
            tap: { _ in }, send: { _, _, _ in }, change: { _, _, _ in }, canvas: { _ in },
            photoPaths: nil, photoTilePaths: nil, videoSource: nil, documentFile: nil, photoScope: ""
        )
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 402, height: 400))
        window.rootViewController = UIHostingController(rootView: RoomSectionBlock(section: section, callbacks: callbacks))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        let account = try XCTUnwrap(AccessibilityTree.element("csv/account", in: window)).accessibilityFrame
        XCTAssertEqual(account.minX, CentraidGeometry.pageMargin + 14, accuracy: 0.5)
        XCTAssertEqual(account.maxX, 402 - CentraidGeometry.pageMargin - 14, accuracy: 0.5)
    }

    func testAMenuInACardIsPartedFromTheNextRowAndASegmentedChoiceIsNot() {
        XCTAssertTrue(RoomSectionBlock.wantsLine(under: menu("csv/account", "Into")))
        var segmented = menu("csv/sign", "Amounts")
        segmented.choice.style = .segmented
        XCTAssertFalse(RoomSectionBlock.wantsLine(under: segmented))
    }
}
