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

    func testSheetRowsShareSelectionAndDispatchOnlyLeafActions() {
        var item = Centraid_Core_V1_RoomMenuItem.with {
            $0.label = "Attachments"
            $0.value = "2"
            $0.selectorID = "docs/attachments"
            $0.enabled = true
            $0.checked = true
        }
        var calls: [String] = []
        let leaf = SheetRow(menuItem: item) { calls.append($0) }
        XCTAssertEqual(leaf.value, "2")
        XCTAssertTrue(leaf.selected)
        XCTAssertFalse(leaf.chevron)
        leaf.onTap()
        item.submenu = [.with { $0.selectorID = "docs/add" }]
        let parent = SheetRow(menuItem: item) { calls.append($0) }
        XCTAssertEqual(parent.identifier, item.selectorID)
        XCTAssertTrue(parent.chevron)
        XCTAssertTrue(parent.value.isEmpty)
        parent.onTap()
        XCTAssertEqual(calls, ["docs/attachments"])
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
