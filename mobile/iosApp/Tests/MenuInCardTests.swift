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

    private var callbacks: RoomCallbacks {
        RoomCallbacks(
            tap: { _ in }, send: { _, _, _ in }, change: { _, _, _ in }, canvas: { _ in },
            photoPaths: nil, photoTilePaths: nil, videoSource: nil, documentFile: nil, photoScope: ""
        )
    }

    func testDocumentCardAnnouncesSelectionOnTheButtonWithTheFileName() throws {
        let cards = Centraid_Core_V1_RoomDocCards.with { group in
            group.cards = ["a", "b"].map { id in
                .with { card in
                    card.selectorID = "doc/\(id)"
                    card.title = "Ticket.pdf"
                    card.a11YLabel = card.title
                    card.picking = true
                    card.selected = id == "b"
                }
            }
        }
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 402, height: 400))
        window.rootViewController = UIHostingController(rootView: RoomDocCardsBlock(cards: cards, callbacks: callbacks))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        for card in cards.cards {
            let button = try XCTUnwrap(AccessibilityTree.element(card.selectorID, in: window))
            XCTAssertEqual(button.accessibilityLabel, card.title)
            XCTAssertTrue(button.accessibilityTraits.contains(.button))
            XCTAssertEqual(button.accessibilityTraits.contains(.selected), card.selected, card.selectorID)
        }
    }

    private func assertCardWidth(_ ids: [String], in content: some View) throws {
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 402, height: 400))
        window.rootViewController = UIHostingController(rootView: content)
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        for id in ids {
            let frame = try XCTUnwrap(AccessibilityTree.element(id, in: window), id).accessibilityFrame
            XCTAssertEqual(frame.minX, CentraidGeometry.pageMargin, accuracy: 0.5, id)
            XCTAssertEqual(frame.maxX, window.bounds.width - CentraidGeometry.pageMargin, accuracy: 0.5, id)
        }
    }

    func testAMenuInACardStartsAndEndsWhereItsRowsDo() throws {
        let section = Centraid_Core_V1_RoomSection.with { section in
            section.heading = "File"
            section.style = .card
            section.blocks = [menu("csv/account", "Into"), menu("csv/date", "Date")]
        }
        try assertCardWidth(["csv/account", "csv/date"], in: RoomSectionBlock(section: section, callbacks: callbacks))
    }

    func testSingleActionFieldsIncludeTheCardInsetsWithAndWithoutAnIcon() throws {
        let ids = ["field/list", "field/more", "field/category", "field/file"]
        var form = Centraid_Core_V1_RoomForm()
        form.fields = ids.map { name in
            .with { field in
                field.selectorID = name
                field.label = name
            }
        }
        form.fields[0].choice = menu(ids[0], "List").choice
        form.fields[1].toggle.disclosure = true
        form.fields[2].item.display = "Travel"
        form.fields[3].file.display = "Receipt"
        try assertCardWidth(ids, in: RoomFormBlock(form: form, callbacks: callbacks))
        for i in form.fields.indices { form.fields[i].icon.icon = "Calendar" }
        try assertCardWidth(ids, in: RoomFormBlock(form: form, callbacks: callbacks))
    }

    func testAMenuInACardIsPartedFromTheNextRowAndASegmentedChoiceIsNot() {
        XCTAssertTrue(RoomSectionBlock.wantsLine(under: menu("csv/account", "Into")))
        var segmented = menu("csv/sign", "Amounts")
        segmented.choice.style = .segmented
        XCTAssertFalse(RoomSectionBlock.wantsLine(under: segmented))
    }
}
