import SwiftUI
import XCTest

@testable import CentraidApp

@MainActor
final class RoomRowLayoutTests: XCTestCase {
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
