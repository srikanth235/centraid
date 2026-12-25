import SwiftUI
import XCTest

@testable import CentraidApp

/// THE ONE FORM RULE: values under labels share one card, a control with a track of its own stands
/// bare, and the largest text gives each field its own card.
@MainActor
final class RoomFormRunsTests: XCTestCase {
    private func text() -> Centraid_Core_V1_RoomField {
        var field = Centraid_Core_V1_RoomField()
        field.text = Centraid_Core_V1_RoomText()
        return field
    }

    private func choice(_ style: Centraid_Core_V1_RoomChoiceStyle) -> Centraid_Core_V1_RoomField {
        var field = Centraid_Core_V1_RoomField()
        var pick = Centraid_Core_V1_RoomChoice()
        pick.style = style
        field.choice = pick
        return field
    }

    private func toggle() -> Centraid_Core_V1_RoomField {
        var field = Centraid_Core_V1_RoomField()
        field.toggle = Centraid_Core_V1_RoomToggle()
        return field
    }

    func testValuesShareACardAndATrackedControlStandsBare() {
        let fields = [text(), text(), choice(.menu), choice(.segmented), text(), choice(.swatches)]
        let runs = RoomFormBlock.runs(fields, in: fields.indices, split: false)
        XCTAssertEqual(runs.map(\.indices), [[0, 1, 2], [3], [4], [5]])
        XCTAssertEqual(runs.map(\.carded), [true, false, true, false])
    }

    func testTheLargestTextGivesEveryFieldItsOwnCard() {
        let fields = [text(), toggle(), text()]
        let runs = RoomFormBlock.runs(fields, in: fields.indices, split: true)
        XCTAssertEqual(runs.map(\.indices), [[0], [1], [2]])
    }

    func testASearchBoxIsNotCarded() {
        var search = text()
        search.text.kind = .search
        XCTAssertFalse(RoomFormBlock.isCardable(search))
        XCTAssertTrue(RoomFormBlock.isCardable(toggle()))
    }
}
