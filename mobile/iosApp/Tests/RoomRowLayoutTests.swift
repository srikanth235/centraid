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
