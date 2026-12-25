import XCTest

@testable import CentraidApp

/// THE FIELD'S TYPING AGAINST THE MACHINE'S ECHOES (#1047 walk, B1): a value
/// the machine says replaces what the member typed only when it is not an echo
/// of the field's own typing. Both shells' text fields ask `TypedText`. The ten
/// cases of the shared module's `TypedTextSpec`, kept with the type it became
/// (#1135).
final class TypedTextTests: XCTestCase {
    private func typed(_ initial: String, _ keys: String...) -> TypedText {
        let text = TypedText(initial: initial)
        for key in keys { _ = text.edited(next: key) }
        return text
    }

    func testASaveThatLandsMidTypingDoesNotTakeBackTheKeystrokesTypedSince() {
        let t = typed("", "Body of the w", "Body of the wa", "Body of the wal")
        XCTAssertNil(t.answer(value: "Body of the w", shown: "Body of the wal", open: false))
        // The save of "Body of the w" lands: CLEAN, a new baseline, the reload gate opens.
        XCTAssertNil(t.answer(value: "Body of the w", shown: "Body of the wal", open: true))
        XCTAssertNil(t.answer(value: "Body of the wa", shown: "Body of the wal", open: false))
        XCTAssertNil(t.answer(value: "Body of the wal", shown: "Body of the wal", open: true))
    }

    func testTheFirstSaveThatMintsTheIdDoesNotTakeBackWhatWasTypedAfterIt() {
        let t = typed("", "W", "Wa", "Wal")
        XCTAssertNil(t.answer(value: "W", shown: "Wal", open: false))
        XCTAssertNil(t.answer(value: "W", shown: "Wal", open: true))
    }

    func testALateEchoWhileTypingIsNeverAdopted() {
        let t = typed("", "a", "ab", "abc")
        XCTAssertNil(t.answer(value: "a", shown: "abc"))
        XCTAssertNil(t.answer(value: "ab", shown: "abc"))
    }

    func testAnEchoOfAnEmptiedFieldIsNotAClear() {
        // Typed x, erased it, typed y.
        let t = typed("", "x", "", "y")
        XCTAssertNil(t.answer(value: "x", shown: "y"))
        XCTAssertNil(t.answer(value: "", shown: "y"))
        XCTAssertNil(t.answer(value: "y", shown: "y"))
    }

    func testAClearAfterSubmitLandsEvenToAValueTheMemberOnceTyped() {
        let t = typed("", "W", "", "Work")
        XCTAssertNil(t.answer(value: "Work", shown: "Work"))
        XCTAssertEqual(t.answer(value: "", shown: "Work"), "")
    }

    func testAClearLandsWhenTheStatesBetweenWereConflatedAway() {
        let t = typed("", "a", "ab", "a")
        // The view only ever saw the final echo: every keystroke is heard.
        XCTAssertNil(t.answer(value: "a", shown: "a"))
        XCTAssertEqual(t.answer(value: "", shown: "a"), "")
    }

    func testAValueTheMemberDidNotTypeLands() {
        // A splice, a remote load, a generated value.
        let t = typed("abc", "abcd")
        XCTAssertNil(t.answer(value: "abcd", shown: "abcd"))
        XCTAssertEqual(t.answer(value: "abcd [[Plan]]", shown: "abcd"), "abcd [[Plan]]")
    }

    func testAClosedGateHoldsAValueTheMemberDidNotType() {
        let t = typed("abc")
        XCTAssertNil(t.answer(value: "xyz", shown: "abc", open: false))
        XCTAssertEqual(t.answer(value: "xyz", shown: "abc", open: true), "xyz")
    }

    func testTypingBackToTheMachinesStaleValueIsStillSent() {
        let t = TypedText(initial: "a")
        XCTAssertTrue(t.edited(next: "ab"))
        XCTAssertTrue(t.edited(next: "a"))
        XCTAssertFalse(t.edited(next: "a"))
        XCTAssertNil(t.answer(value: "ab", shown: "a"))
        XCTAssertNil(t.answer(value: "a", shown: "a"))
    }

    func testAcknowledgedTitleAdoptsRestoredVersion() {
        let title = typed("A", "B")
        XCTAssertNil(title.answer(value: "B", shown: "B"), "the saved title is an echo")
        XCTAssertEqual(title.answer(value: "A", shown: "B"), "A", "a committed restore replaces the mounted title")
        XCTAssertFalse(title.edited(next: "A"), "the adopted restore is not resent as typing")
    }

    func testRestoredTitleDoesNotReplaceNewerTitleTypingWithAStaleFrame() {
        let title = typed("B", "Be")
        XCTAssertNil(title.answer(value: "B", shown: "Be"), "the stale base title is not adopted over new typing")
        XCTAssertNil(title.answer(value: "Be", shown: "Be"), "the current typed title echo settles normally")
        XCTAssertEqual(title.answer(value: "A", shown: "Be"), "A", "a later committed restore is adopted once typing is acknowledged")
    }

    func testAfterAnAdoptionTheAdoptedValueIsNotResent() {
        let t = typed("", "a")
        XCTAssertNil(t.answer(value: "a", shown: "a"))
        XCTAssertEqual(t.answer(value: "loaded", shown: "a"), "loaded")
        XCTAssertFalse(t.edited(next: "loaded"))
        XCTAssertTrue(t.edited(next: "loaded!"))
    }

    func testACodeStaysAsTypedWhileItsAnswersComeIn() {
        let t = TypedText(initial: "")
        for code in ["k", "k7", "k7q", "k7qm", "k7qm4"] { XCTAssertTrue(t.edited(next: code)) }
        XCTAssertNil(t.answerCode(value: "K7", shown: "k7qm4", slots: 8))
        XCTAssertNil(t.answerCode(value: "K7QM-4", shown: "k7qm4", slots: 8))
        XCTAssertTrue(t.edited(next: "k7qm"))
        XCTAssertNil(t.answerCode(value: "K7QM-4", shown: "k7qm", slots: 8))
        XCTAssertNil(t.answerCode(value: "K7QM", shown: "k7qm", slots: 8))
        XCTAssertNil(t.answerCode(value: "K01M-1", shown: "koim1", slots: 8))
    }

    func testAFastDeleteIsNotUndoneByAnEarlierAnswer() {
        let t = TypedText(initial: "")
        XCTAssertTrue(t.edited(next: "k7qm4xpd"))
        XCTAssertNil(t.answerCode(value: "K7QM-4XPD", shown: "k7qm4xpd", slots: 8))
        for code in ["k7qm4xp", "k7qm4x", "k7qm4"] { XCTAssertTrue(t.edited(next: code)) }
        XCTAssertNil(t.answerCode(value: "K7QM-4XP", shown: "k7qm4", slots: 8))
        XCTAssertNil(t.answerCode(value: "K7QM-4", shown: "k7qm4", slots: 8))
    }

    func testWhatRunsPastAFullCodeGoes() {
        let t = TypedText(initial: "")
        XCTAssertTrue(t.edited(next: "k7qm4xpd99"))
        XCTAssertEqual(t.answerCode(value: "K7QM-4XPD", shown: "k7qm4xpd99", slots: 8), "K7QM-4XPD")
        XCTAssertFalse(t.edited(next: "K7QM-4XPD"))
    }

    func testACodeClearedByTheMachineIsCleared() {
        let t = TypedText(initial: "")
        XCTAssertTrue(t.edited(next: "k7qm4xpd"))
        XCTAssertNil(t.answerCode(value: "K7QM-4XPD", shown: "k7qm4xpd", slots: 8))
        XCTAssertEqual(t.answerCode(value: "", shown: "k7qm4xpd", slots: 8), "")
    }
}
