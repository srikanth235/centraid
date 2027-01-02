import SwiftUI
import XCTest

@testable import CentraidApp

@MainActor
final class RoomRowLayoutTests: XCTestCase {
    func testRoundActionsGroupAtTheCenterAndShrinkToFit() throws {
        AccessibilityTree.turnOn()
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 375, height: 480))
        defer { window.isHidden = true }
        for count in 1...4 {
            var pills = Centraid_Core_V1_RoomActions()
            pills.round = true
            pills.actions = (0..<count).map { index in
                .with { action in
                    action.selectorID = "action/\(index)"
                    action.label = index == 1 ? "Log interaction" : "Mail"
                    action.icon = "Mail"
                    action.enabled = true
                }
            }
            let host = UIHostingController(rootView: RoomActionsBlock(pills: pills) { _ in }
                .dynamicTypeSize(.large))
            window.rootViewController = host
            window.isHidden = false
            window.layoutIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.1))
            let frames = try pills.actions.map { action in
                try XCTUnwrap(AccessibilityTree.element(action.selectorID, in: host.view)).accessibilityFrame
            }
            let center = (frames[0].midX + frames[count - 1].midX) / 2
            XCTAssertEqual(center, window.bounds.midX, accuracy: 1)
            for frame in frames {
                XCTAssertGreaterThanOrEqual(frame.width, 52)
                XCTAssertLessThanOrEqual(frame.width, 85)
            }
            if count == 2 { XCTAssertEqual(frames[1].midX - frames[0].midX, 92, accuracy: 1) }
            if count == 4 { XCTAssertLessThan(frames[0].width, 84) }
        }
    }

    func testRoomActionsCarryDisabledStateAndQuietEmptyKeysKeepTheirTargets() throws {
        AccessibilityTree.turnOn()
        let action = Centraid_Core_V1_RoomAction.with {
            $0.selectorID = "notes/link"
            $0.label = "Link note"
            $0.link = true
            $0.enabled = false
        }
        let empty = Centraid_Core_V1_RoomEmpty.with {
            $0.title = "No matches"
            $0.action.label = "Clear filters"
            $0.action.selectorID = "clear"
            $0.action.enabled = true
            $0.action.quiet = true
        }
        let host = UIHostingController(rootView: VStack {
            RoomActionsBlock(pills: .with { $0.actions = [action] }, onTap: { _ in })
            RoomEmptyBlock(empty: empty, onTap: { _ in })
        })
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 375, height: 600))
        defer { window.isHidden = true }
        window.rootViewController = host
        window.makeKeyAndVisible()
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.1))
        let link = try XCTUnwrap(AccessibilityTree.element("notes/link", in: window))
        XCTAssertEqual(link.accessibilityLabel, "Link note")
        XCTAssertTrue(link.accessibilityTraits.contains(.notEnabled))
        let clear = try XCTUnwrap(AccessibilityTree.element("clear", in: window))
        XCTAssertEqual(clear.accessibilityLabel, "Clear filters")
        XCTAssertGreaterThanOrEqual(clear.accessibilityFrame.height, CentraidGeometry.targetMinCoarse)
    }

    func testADividerStartsWhereTheWordsOfItsRowDo() {
        XCTAssertEqual(KitRowDivider.start(inset: 14, marks: []), 14)
        XCTAssertEqual(KitRowDivider.start(inset: 14, marks: [32]), 58)
        XCTAssertEqual(KitRowDivider.start(inset: 14, marks: [28, 32]), 98)
    }

    func testDetailPartsThatFitStandOnOneLine() {
        XCTAssertEqual(height(meta: "Friend · London · yesterday"), height(meta: "Friend"), accuracy: 0.5)
    }

    func testTheEightChoicesStandInTwoRowsAndBecomeAListAtTheLargestText() {
        XCTAssertLessThan(choicesHeight(.large), 200)
        XCTAssertGreaterThan(choicesHeight(.accessibility3), 8 * 64)
    }

    func testAHeadlineAmountKeepsItsFractionOnTheSameLineAtLargeText() {
        let amount = "₹9,74,410.04"
        XCTAssertEqual(figureHeight(amount, .large), figureHeight("₹9", .large), accuracy: 1)
        XCTAssertLessThanOrEqual(figureHeight(amount, .accessibility5), figureHeight("₹9", .accessibility5) + 1)
        XCTAssertGreaterThan(figureHeight("A longer message that wraps naturally", .accessibility5),
                             figureHeight("One", .accessibility5))
    }

    private func figureHeight(_ value: String, _ size: DynamicTypeSize) -> CGFloat {
        var figure = Centraid_Core_V1_RoomFigure()
        figure.value = value
        let host = UIHostingController(
            rootView: RoomFigureBlock(figure: figure, onTap: { _ in })
                .environment(\.dynamicTypeSize, size)
        )
        return host.sizeThatFits(in: CGSize(width: 390, height: CGFloat.greatestFiniteMagnitude)).height
    }

    private func choicesHeight(_ size: DynamicTypeSize) -> CGFloat {
        var grid = Centraid_Core_V1_RoomCategoryGrid()
        grid.choices = true
        grid.tiles = ["Reminder", "Event", "Transaction", "Person", "Photo", "Document", "Health entry", "Locker item"].map { name in
            var tile = Centraid_Core_V1_RoomCategoryTile()
            tile.label = name
            tile.glyph.icon = "Check"
            return tile
        }
        let host = UIHostingController(
            rootView: RoomCategoryGridBlock(smart: grid, onTap: { _ in }).environment(\.dynamicTypeSize, size)
        )
        return host.sizeThatFits(in: CGSize(width: 390, height: CGFloat.greatestFiniteMagnitude)).height
    }

    func testTrailingWordsLeaveTheMetaLineItsWholeWidth() {
        let meta = "Edited 12 Nov · Lisbon trip notebook"
        XCTAssertEqual(height(meta: meta, trailing: "1 of 3 done"), height(meta: meta), accuracy: 4)
    }

    private func height(meta: String, trailing: String = "") -> CGFloat {
        var row = Centraid_Core_V1_RoomRow()
        row.title = "Ada Lindell"
        row.meta = meta
        row.trailing = trailing
        let host = UIHostingController(
            rootView: RoomRowBlock(row: row, onTap: { _ in })
                .environment(\.dynamicTypeSize, .large)
        )
        return host.sizeThatFits(in: CGSize(width: 320, height: CGFloat.greatestFiniteMagnitude)).height
    }
}
