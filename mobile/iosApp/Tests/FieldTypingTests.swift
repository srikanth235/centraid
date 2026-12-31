import SwiftUI
import UIKit
import XCTest
@testable import CentraidApp

@MainActor
final class FieldTypingTests: XCTestCase {
    private final class Core: ObservableObject {
        @Published var text = Centraid_Core_V1_RoomText.with { $0.kind = .line }
        @Published var editor = Centraid_Core_V1_RoomInlineText()
        var heard: [String] = []
        var sent: [UInt64] = []
    }

    private struct StatusEditor: View {
        @ObservedObject var core: Core
        let reveal: RoomReveal

        var body: some View {
            let hero = Centraid_Core_V1_RoomHero.with { $0.title = "Plan"; $0.bodyEdit = core.editor }
            RoomHeroBlock(hero: hero, onTap: { _ in }) { _, _, _ in }
                .environment(\.roomReveal, reveal)
        }
    }

    private struct Field: View {
        @ObservedObject var core: Core

        var body: some View {
            RoomTextField(
                selectorID: "field/name", label: "Name", hint: "", error: "", focusedOnAppear: true, text: core.text,
                onEdit: { seq, value in
                    core.heard.append(value)
                    DispatchQueue.main.async {
                        core.text.value = value
                        core.text.acceptedSeq = seq
                    }
                },
                onTap: { _ in },
                onSend: { core.sent.append($0) }
            )
        }
    }

    private func host(_ view: some View) throws -> UIWindow {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIHostingController(rootView: view)
        window.makeKeyAndVisible()
        return window
    }

    private func turn(_ seconds: TimeInterval = 0.05) {
        RunLoop.main.run(until: Date(timeIntervalSinceNow: seconds))
    }

    private func drawn<T>(_ value: () -> T?) throws -> T {
        for _ in 0..<200 where value() == nil { turn() }
        return try XCTUnwrap(value())
    }

    private func find<T: UIView>(_ type: T.Type, _ identifier: String? = nil, in view: UIView) -> T? {
        if let found = view as? T, identifier == nil || found.accessibilityIdentifier == identifier { return found }
        for child in view.subviews { if let found = find(type, identifier, in: child) { return found } }
        return nil
    }

    private func tap(_ identifier: String, in window: UIWindow) throws {
        AccessibilityTree.turnOn()
        turn()
        let key = try drawn { AccessibilityTree.element(identifier, in: window) }
        XCTAssertTrue(key.accessibilityActivate(), identifier)
    }

    private func inline(_ value: String, words: Bool = false) -> Centraid_Core_V1_RoomInlineText {
        .with {
            $0.field.selectorID = "field/inline/value/7"
            $0.field.label = words ? "Notes" : "Title"
            $0.field.hint = words ? "Add notes" : ""
            $0.field.text.kind = words ? .paragraph : .line
            $0.field.text.value = value
            $0.field.text.acceptedSeq = 12
            $0.finishSelectorID = "inline/finish/value/7"
            if words { $0.autosaveSelectorID = "inline/autosave/value/7" }
        }
    }

    func testRoomTextLimitsCountUnicodeScalarsIncludingJoinersAndCombiningMarks() {
        let source = "🚀e\u{301}👩‍💻手🪴"
        let scalars = Array(source.unicodeScalars)
        XCTAssertEqual(scalars.count, 8)
        for limit in 0...10 {
            let kept = RoomTextField.limited(source, to: UInt32(limit))
            XCTAssertEqual(Array(kept.unicodeScalars), Array(scalars.prefix(limit == 0 ? scalars.count : limit)))
        }
        XCTAssertEqual(RoomTextField.limited("🚀X", to: 1), "🚀")
        XCTAssertEqual(RoomTextField.limited("éX", to: 2), "éX")
        XCTAssertEqual(RoomTextField.limited("e\u{301}X", to: 2).unicodeScalars.count, 2)
    }

    func testInlineHeadingKeepsStarAndFinishesOnceOnDone() throws {
        let edit = inline("Post letter")
        let hero = Centraid_Core_V1_RoomHero.with {
            $0.title = edit.field.text.value
            $0.titleEdit = edit
            $0.mark.check.selectorID = "task/done"
            $0.bodyEdit = inline("Collect stamps first", words: true)
            $0.bodyEdit.field.selectorID = "field/inline/body/7"
            $0.starred = "Star"
            $0.leading = true
        }
        var sent = [String]()
        let window = try host(RoomHeroBlock(hero: hero, onTap: { sent.append($0) }) { id, seq, value in
            guard case .text(let next) = value else { return XCTFail("Expected text") }
            sent.append("\(id) \(seq) \(next)")
        })
        defer { window.isHidden = true }
        AccessibilityTree.turnOn()
        let key = try drawn { AccessibilityTree.element(edit.field.selectorID, in: window) }
        XCTAssertTrue(key.accessibilityTraits.contains(.button))
        XCTAssertEqual(key.accessibilityLabel, "Post letter, Star")
        XCTAssertGreaterThanOrEqual(key.accessibilityFrame.height, 43.9)
        let check = try drawn { AccessibilityTree.element("task/done", in: window) }
        XCTAssertEqual(check.accessibilityFrame.midY, key.accessibilityFrame.midY, accuracy: 1)
        XCTAssertTrue(key.accessibilityActivate())
        let input = try drawn { find(UITextField.self, in: window).flatMap { $0.isFirstResponder ? $0 : nil } }
        let editingCheck = try drawn { AccessibilityTree.element("task/done", in: window) }
        XCTAssertEqual(editingCheck.accessibilityFrame.midY, input.convert(input.bounds, to: window).midY, accuracy: 1)
        XCTAssertTrue(input.isFirstResponder)
        XCTAssertEqual(input.returnKeyType, .done)
        input.selectedTextRange = input.textRange(from: input.endOfDocument, to: input.endOfDocument)
        input.insertText("!")
        input.insertText("\n")
        turn(0.55)
        XCTAssertEqual(sent, ["field/inline/value/7 13 Post letter!", edit.finishSelectorID])
    }

    func testInlineOutsideTapLetsNavigationHandleTheEditFirst() throws {
        let edit = inline("Post letter")
        let hero = Centraid_Core_V1_RoomHero.with { $0.title = edit.field.text.value; $0.titleEdit = edit }
        var taps = [String]()
        let window = try host(RoomHeroBlock(hero: hero, onTap: { taps.append($0) }) { _, _, _ in })
        defer { window.isHidden = true }
        try tap(edit.field.selectorID, in: window)
        let input = try drawn { find(UITextField.self, in: window) }
        let outside = try drawn { find(DismissOnTapOutside.Host.self, in: window) }
        turn()
        input.insertText("!")
        outside.onClose()
        XCTAssertTrue(taps.isEmpty)
        _ = try drawn { taps.first }
        XCTAssertEqual(taps, [edit.finishSelectorID])
    }

    func testInlineWordsDebounceWithoutReplacingTheSelectionAndFlushOnBlur() throws {
        let edit = inline("", words: true)
        var sent = [String]()
        var letters = [String]()
        func block(_ edit: Centraid_Core_V1_RoomInlineText) -> RoomFactsBlock {
            let facts = Centraid_Core_V1_RoomFacts.with {
                $0.inline = true
                $0.facts = [.with { $0.label = "Add notes"; $0.edit = edit }]
            }
            return RoomFactsBlock(facts: facts, onTap: { sent.append($0) }) { id, seq, value in
                guard case .text(let next) = value else { return XCTFail("Expected text") }
                XCTAssertEqual(id, edit.field.selectorID)
                letters.append("\(seq) \(next)")
            }
        }
        let window = try host(block(edit))
        defer { window.isHidden = true }
        AccessibilityTree.turnOn()
        let key = try drawn { AccessibilityTree.element(edit.field.selectorID, in: window) }
        XCTAssertEqual(key.accessibilityLabel, "Add notes")
        XCTAssertTrue(key.accessibilityTraits.contains(.button))
        XCTAssertFalse(key.accessibilityTraits.contains(.link))
        XCTAssertTrue(key.accessibilityActivate())
        let input = try drawn { find(UITextView.self, in: window).flatMap { $0.isFirstResponder ? $0 : nil } }
        XCTAssertTrue(input.isFirstResponder)
        input.insertText("ab")
        turn(0.2)
        input.insertText("cd")
        input.selectedRange = NSRange(location: 1, length: 2)
        turn(0.25)
        XCTAssertTrue(sent.isEmpty)
        var reply = edit
        reply.field.text.value = "ab"
        reply.field.text.acceptedSeq = 13
        let controller = try XCTUnwrap(window.rootViewController as? UIHostingController<RoomFactsBlock>)
        controller.rootView = block(reply)
        _ = try drawn { sent.isEmpty ? nil : true }
        XCTAssertEqual(sent, [edit.autosaveSelectorID])
        XCTAssertEqual(input.text, "abcd")
        reply.field.text.value = "abcd"
        reply.field.text.acceptedSeq = 14
        reply.autosave.phase = .saved
        reply.autosave.label = "Saved"
        controller.rootView = block(reply)
        turn()
        XCTAssertTrue(find(UITextView.self, in: window) === input)
        XCTAssertTrue(input.isFirstResponder)
        XCTAssertEqual(input.selectedRange, NSRange(location: 1, length: 2))
        input.insertText("Z")
        input.resignFirstResponder()
        _ = try drawn { sent.count >= 2 ? sent.last : nil }
        turn(0.65)
        XCTAssertEqual(letters, ["13 ab", "14 abcd", "15 aZd"])
        XCTAssertEqual(sent, [edit.autosaveSelectorID, edit.finishSelectorID])
    }

    func testInlineSaveStatusRevealsOnceWithoutTakingFocusFromTheEditor() throws {
        let core = Core()
        let reveal = RoomReveal { core.heard.append($0) }
        var edit = inline("Prep", words: true)
        edit.autosave.phase = .clean
        core.editor = edit
        let window = try host(StatusEditor(core: core, reveal: reveal))
        defer { window.isHidden = true }
        try tap(edit.field.selectorID, in: window)
        let input = try drawn { find(UITextView.self, in: window) }
        turn()
        core.heard.removeAll()
        edit.autosave.phase = .dirty
        edit.autosave.label = "Edited"
        core.editor = edit
        _ = try drawn { core.heard.first }
        XCTAssertEqual(core.heard, [edit.field.selectorID + "-autosave"])
        edit.autosave.phase = .saved
        edit.autosave.label = "Saved"
        core.editor = edit
        turn()
        XCTAssertEqual(core.heard, [edit.field.selectorID + "-autosave"])
        XCTAssertTrue(input.isFirstResponder)
    }

    func testInlineSaveStatusRevealsOnLineGrowthButNotOrdinaryEdits() throws {
        let core = Core()
        let reveal = RoomReveal { core.heard.append($0) }
        var edit = inline("Prep", words: true)
        edit.autosave.phase = .clean
        core.editor = edit
        let window = try host(StatusEditor(core: core, reveal: reveal))
        defer { window.isHidden = true }
        try tap(edit.field.selectorID, in: window)
        let input = try drawn { find(UITextView.self, in: window) }
        turn()
        core.heard.removeAll()
        edit.autosave.phase = .dirty
        edit.autosave.label = "Edited"
        core.editor = edit
        let statusID = edit.field.selectorID + "-autosave"
        _ = try drawn { core.heard.first }
        XCTAssertEqual(core.heard, [statusID])
        let firstHeight = input.bounds.height
        input.insertText("!")
        turn(0.15)
        XCTAssertEqual(core.heard, [statusID])
        input.insertText(String(repeating: " garden path", count: 18))
        _ = try drawn { core.heard.count >= 2 ? core.heard.last : nil }
        turn()
        XCTAssertGreaterThan(input.bounds.height, firstHeight)
        XCTAssertEqual(core.heard, [statusID, statusID])
        XCTAssertTrue(input.isFirstResponder)
    }

    func testInlineMentionPickedAfterAQuietSaveRestartsTheTimer() throws {
        var edit = inline("See @Blue", words: true)
        edit.autosave.phase = .saved
        var sent = [String]()
        func view(_ edit: Centraid_Core_V1_RoomInlineText) -> RoomHeroBlock {
            let hero = Centraid_Core_V1_RoomHero.with { $0.title = "Plan"; $0.bodyEdit = edit }
            return RoomHeroBlock(hero: hero, onTap: { sent.append($0) }) { _, _, _ in }
        }
        let window = try host(view(edit))
        defer { window.isHidden = true }
        try tap(edit.field.selectorID, in: window)
        let input = try drawn { find(UITextView.self, in: window) }
        let controller = try XCTUnwrap(window.rootViewController as? UIHostingController<RoomHeroBlock>)
        turn()
        edit.field.text.value = "See [[Bluehaze]]"
        edit.field.text.rev += 1
        edit.autosave.phase = .dirty
        controller.rootView = view(edit)
        _ = try drawn { sent.first }
        XCTAssertEqual(input.text, edit.field.text.value)
        XCTAssertTrue(input.isFirstResponder)
        XCTAssertEqual(sent, [edit.autosaveSelectorID])
        edit.field.text.value = "See [[Bluehaze]] and [[Ticket]]"
        edit.field.text.rev += 1
        controller.rootView = view(edit)
        turn()
        input.resignFirstResponder()
        _ = try drawn { sent.count >= 2 ? sent.last : nil }
        turn(0.6)
        XCTAssertEqual(sent, [edit.autosaveSelectorID, edit.finishSelectorID])
    }

    func testInlineRefusalShowsTheDraftAndActivatesRetryOnlyWhenSupplied() throws {
        var edit = inline("Unsaved lines", words: true)
        edit.autosave.phase = .refused
        edit.autosave.refused = true
        edit.autosave.label = "Not saved"
        edit.autosave.reloadLabel = "Try again"
        edit.autosave.reloadSelectorID = "inline/retry/value/7"
        let hero = Centraid_Core_V1_RoomHero.with { $0.title = "A title"; $0.bodyEdit = edit }
        var sent = [String]()
        let window = try host(RoomHeroBlock(hero: hero, onTap: { sent.append($0) }) { _, _, _ in XCTFail("No change") })
        defer { window.isHidden = true }
        AccessibilityTree.turnOn()
        let draft = try drawn { AccessibilityTree.element(edit.field.selectorID, in: window) }
        XCTAssertEqual(draft.accessibilityLabel, "Unsaved lines")
        try tap(edit.autosave.reloadSelectorID, in: window)
        XCTAssertEqual(sent, [edit.autosave.reloadSelectorID])
        var incomplete = edit
        incomplete.finishSelectorID = ""
        XCTAssertFalse(incomplete.canEdit)
        incomplete = edit
        incomplete.field.selectorID = ""
        XCTAssertFalse(incomplete.canEdit)
        incomplete = edit
        incomplete.field.input = nil
        XCTAssertFalse(incomplete.canEdit)
    }

    func testMissingInlineValueDisplaysItsFallbackButStartsTypingEmpty() throws {
        let edit = inline("")
        var taps = [String]()
        let facts = Centraid_Core_V1_RoomFacts.with {
            $0.inline = true
            $0.facts = [.with { $0.label = "Nickname"; $0.value = "Not set"; $0.edit = edit }]
        }
        var text = ""
        let window = try host(RoomFactsBlock(facts: facts, onTap: { taps.append($0) }) { _, _, value in
            guard case .text(let next) = value else { return XCTFail("Expected text") }
            text = next
        })
        defer { window.isHidden = true }
        AccessibilityTree.turnOn()
        let action = try drawn { AccessibilityTree.element(edit.field.selectorID, in: window) }
        XCTAssertEqual(action.accessibilityLabel, "Nickname, Not set")
        XCTAssertTrue(action.accessibilityActivate())
        let input = try drawn { find(UITextField.self, in: window) }
        turn()
        XCTAssertTrue(input.text?.isEmpty == true)
        input.insertText("Jun")
        XCTAssertEqual(text, "Jun")
        let outside = try drawn { find(DismissOnTapOutside.Host.self, in: window) }
        XCTAssertFalse(outside.recognizer.cancelsTouchesInView)
        outside.onClose()
        input.resignFirstResponder()
        turn()
        XCTAssertEqual(taps, [edit.finishSelectorID])
    }

    func testInlineFactFlushesBeforeDebounceOnBackgroundOnlyOnce() throws {
        let edit = inline("Initial", words: true)
        var sent = [String]()
        func view(_ phase: ScenePhase) -> some View {
            let facts = Centraid_Core_V1_RoomFacts.with {
                $0.facts = [.with { $0.label = "Memo"; $0.value = "Initial"; $0.edit = edit }]
            }
            return RoomFactsBlock(facts: facts, onTap: { sent.append($0) }) { _, _, _ in }
                .environment(\.scenePhase, phase)
        }
        let window = try host(view(.active))
        defer { window.isHidden = true }
        try tap(edit.field.selectorID, in: window)
        let input = try drawn { find(UITextView.self, in: window) }
        turn()
        input.insertText("x")
        func update<Content: View>(_ content: Content) throws {
            let host = try XCTUnwrap(window.rootViewController as? UIHostingController<Content>)
            host.rootView = content
            turn()
        }
        try update(view(.background))
        try update(view(.active))
        turn(0.55)
        XCTAssertEqual(sent, [edit.finishSelectorID])
    }

    func testTagRemovalGlyphStaysCloseToTheWordInBothDirections() throws {
        let chip = Centraid_Core_V1_RoomChip.with {
            $0.label = "#commute"
            $0.selectorID = "tag/open"
            $0.removeSelectorID = "tag/remove"
        }
        for rtl in [false, true] {
            let view = RoomTagChip(chip: chip, onTap: { _ in })
                .fixedSize()
                .environment(\.layoutDirection, rtl ? .rightToLeft : .leftToRight)
                .environment(\.colorScheme, .light)
                .background(Color.white)
            let image = try XCTUnwrap(ImageRenderer(content: view).cgImage)
            let w = image.width, h = image.height
            let gray = try XCTUnwrap(CGContext(
                data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w,
                space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue
            ))
            gray.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
            let pixels = try XCTUnwrap(gray.data).assumingMemoryBound(to: UInt8.self)
            // Look for the first foreground pixel on each side of the button boundary.
            let boundary = w - Int(CentraidGeometry.targetMinCoarse)
            let ink = (0..<w).filter { x in
                let column = rtl ? w - 1 - x : x
                return (0..<h).contains { y in pixels[y * w + column] < 180 }
            }
            let label = try XCTUnwrap(ink.last { $0 < boundary })
            let glyph = try XCTUnwrap(ink.first { $0 >= boundary })
            XCTAssertTrue((4...13).contains(glyph - label), "Label to remove distance was \(glyph - label) pt")
        }
    }

    func testTagWordsAndRemovalHaveSeparateFullSizeTargets() throws {
        AccessibilityTree.turnOn()
        let chip = Centraid_Core_V1_RoomChip.with {
            $0.label = "A"
            $0.selectorID = "tag/open"
            $0.removeSelectorID = "tag/remove"
        }
        for rtl in [false, true] {
            var taps = [String]()
            let window = try host(
                RoomTagChip(chip: chip, onTap: { taps.append($0) })
                    .environment(\.layoutDirection, rtl ? .rightToLeft : .leftToRight)
            )
            defer { window.isHidden = true }
            let word = try drawn { AccessibilityTree.element(chip.selectorID, in: window) }
            let remove = try drawn { AccessibilityTree.element(chip.removeSelectorID, in: window) }
            for item in [word, remove] {
                XCTAssertGreaterThanOrEqual(item.accessibilityFrame.width, 43.9)
                XCTAssertGreaterThanOrEqual(item.accessibilityFrame.height, 43.9)
                XCTAssertTrue(item.accessibilityActivate())
            }
            XCTAssertEqual(taps, [chip.selectorID, chip.removeSelectorID])
            XCTAssertLessThanOrEqual(word.accessibilityFrame.intersection(remove.accessibilityFrame).width, 0.1)
        }
    }

    func testFactActionsAreFullHeightButtonsButCommunicationsRemainLinks() throws {
        AccessibilityTree.turnOn()
        for inline in [true, false] {
            var taps = [String]()
            let facts = Centraid_Core_V1_RoomFacts.with { facts in
                facts.inline = inline
                facts.facts = [
                    .with { $0.label = "Due"; $0.value = "None"; $0.kind = .date; $0.openSelectorID = "due" },
                    .with { $0.label = "List"; $0.value = "Home"; $0.kind = .text; $0.openSelectorID = "list" },
                    .with { $0.label = "Priority"; $0.value = "None"; $0.openSelectorID = "priority" },
                    .with { $0.label = "Website"; $0.value = "example.test"; $0.kind = .link; $0.openSelectorID = "site" },
                    .with { $0.label = "Call"; $0.value = "123"; $0.kind = .phone; $0.openSelectorID = "call" },
                    .with { $0.label = "Mail"; $0.value = "a@example.test"; $0.kind = .email; $0.openSelectorID = "mail" },
                    .with { $0.label = "Address"; $0.value = "Here"; $0.kind = .address; $0.openSelectorID = "map" },
                ]
            }
            let window = try host(RoomFactsBlock(facts: facts, onTap: { taps.append($0) }))
            defer { window.isHidden = true }
            for id in ["due", "list", "priority", "site", "call", "mail", "map"] {
                let item = try drawn { AccessibilityTree.element(id, in: window) }
                let link = ["site", "call", "mail", "map"].contains(id)
                XCTAssertEqual(item.accessibilityTraits.contains(.link), link, id)
                XCTAssertEqual(item.accessibilityTraits.contains(.button), !link, id)
                XCTAssertGreaterThanOrEqual(item.accessibilityFrame.height, 43.9, id)
                if id == "due" { XCTAssertEqual(item.accessibilityLabel, "Due, None") }
                XCTAssertTrue(item.accessibilityActivate(), id)
                XCTAssertEqual(taps.last, id)
            }
        }
    }

    func testDayChoiceSendsOnlyTheChosenDayAcrossTimeZonesAndDST() {
        let chosen = DateComponents(year: 2026, month: 11, day: 2)
        for zone in ["", "America/New_York", "Pacific/Kiritimati"] {
            let day = RoomFactDay(fact: .with {
                $0.moment.zone = zone
                $0.moment.kind = .dayTime
                $0.moment.value = "2026-10-31T23:30"
            })
            XCTAssertEqual(day.selected?.day, 31)
            XCTAssertEqual(day.value(for: chosen), "2026-11-02")
            XCTAssertNil(day.value(for: day.selected))
            XCTAssertNil(day.value(for: nil))
            XCTAssertNil(day.value(for: DateComponents(year: 2026, month: 11)))
        }
    }

    private func visibleCalendar(in window: UIWindow) throws -> UICalendarView {
        try drawn {
            guard let sheet = window.rootViewController?.presentedViewController,
                  !sheet.isBeingPresented, !sheet.isBeingDismissed else { return nil }
            return find(UICalendarView.self, in: sheet.view)
        }
    }

    private func waitForDismissal(in window: UIWindow) throws {
        _ = try drawn { window.rootViewController?.presentedViewController == nil ? true : nil }
    }

    func testUnsetDueCanPickADayOnceAndDismissWithoutAChange() throws {
        var sent = [String]()
        let facts = Centraid_Core_V1_RoomFacts.with {
            $0.inline = true
            $0.facts = [.with {
                $0.label = "Due"
                $0.openSelectorID = "fact/due/42"
                $0.moment.kind = .day
                $0.moment.display = "None"
            }]
        }
        let view = RoomFactsBlock(facts: facts, onTap: { _ in XCTFail("Date should use a picker") }) { id, _, change in
            guard case .moment(let date) = change else { return XCTFail("Expected a moment") }
            sent.append(id + "=" + date)
        }
        let window = try host(view)
        defer { window.isHidden = true }
        AccessibilityTree.turnOn()
        let title = try drawn { AccessibilityTree.element("fact/due/42", in: window) }
        XCTAssertEqual(title.accessibilityLabel, "Due, None")
        XCTAssertTrue(title.accessibilityActivate())
        let picker = try visibleCalendar(in: window)
        let selection = try XCTUnwrap(picker.selectionBehavior as? UICalendarSelectionSingleDate)
        XCTAssertNil(selection.selectedDate)
        let delegate = try XCTUnwrap(selection.delegate)
        delegate.dateSelection(selection, didSelectDate: nil)
        XCTAssertTrue(sent.isEmpty)
        try waitForDismissal(in: window)
        try tap("fact/due/42", in: window)
        let second = try visibleCalendar(in: window)
        XCTAssertFalse(second === picker)
        let secondSelection = try XCTUnwrap(second.selectionBehavior as? UICalendarSelectionSingleDate)
        let choose = try XCTUnwrap(secondSelection.delegate)
        let day = DateComponents(year: 2026, month: 11, day: 3)
        choose.dateSelection(secondSelection, didSelectDate: day)
        choose.dateSelection(secondSelection, didSelectDate: day)
        XCTAssertEqual(sent, ["fact/due/42=2026-11-03"])
    }

    func testDuePickerKeepsTheOpenedRevisionAndClearsOnlyOnRequest() throws {
        var sent = [String]()
        func block(_ revision: Int) -> RoomFactsBlock {
            let facts = Centraid_Core_V1_RoomFacts.with {
                $0.facts = [.with {
                    $0.label = "Due"
                    $0.openSelectorID = "fact/due/\(revision)"
                    $0.moment.kind = .dayTime
                    $0.moment.value = "2026-10-31T23:30"
                    $0.moment.zone = "America/New_York"
                    $0.moment.display = "31 October 2026, 11:30 PM"
                    $0.moment.clearable = true
                }]
            }
            return RoomFactsBlock(facts: facts, onTap: { _ in XCTFail("Expected a picker") }) { id, _, change in
                guard case .moment(let date) = change else { return XCTFail("Expected a moment") }
                sent.append(id + "=" + date)
            }
        }
        let window = try host(block(42))
        defer { window.isHidden = true }
        let host = try XCTUnwrap(window.rootViewController as? UIHostingController<RoomFactsBlock>)
        try tap("fact/due/42", in: window)
        let picker = try visibleCalendar(in: window)
        let selection = try XCTUnwrap(picker.selectionBehavior as? UICalendarSelectionSingleDate)
        XCTAssertEqual(selection.selectedDate?.day, 31)
        let change = try XCTUnwrap(selection.delegate)
        host.rootView = block(43)
        turn(0.5)
        XCTAssertTrue(sent.isEmpty)
        change.dateSelection(selection, didSelectDate: DateComponents(year: 2026, month: 11, day: 2))
        XCTAssertEqual(sent, ["fact/due/42=2026-11-02"])
        try waitForDismissal(in: window)
        try tap("fact/due/43", in: window)
        _ = try visibleCalendar(in: window)
        try tap("fact/calendar/clear", in: window)
        XCTAssertEqual(sent, ["fact/due/42=2026-11-02", "fact/due/43="])
    }

    func testFocusedMomentOrChoiceRevealsTheFieldWithoutMakingAChange() throws {
        let core = Core()
        for choice in [false, true] {
            let field = Centraid_Core_V1_RoomField.with {
                $0.selectorID = choice ? "field/repeat" : "field/due"
                $0.focused = true
                if choice { $0.choice.style = .menu } else { $0.moment.kind = .day }
            }
            let view = RoomFieldView(field: field, callbacks: .typing { _, _ in XCTFail("Unexpected edit") })
                .environment(\.roomReveal, RoomReveal { core.heard.append($0) })
            let window = try host(view)
            defer { window.isHidden = true }
            _ = try drawn { core.heard.last == field.selectorID ? core.heard.last : nil }
            XCTAssertNil(window.rootViewController?.presentedViewController)
        }
        XCTAssertEqual(core.heard, ["field/due", "field/repeat"])
    }

    func testCardTitleKeepsItsTargetAtSmallTextEvenWithoutTheCaption() {
        for hidden in [false, true] {
            let title = RoomTextField(
                selectorID: "title", label: "Title", hint: "", error: "", focusedOnAppear: false,
                text: .with { $0.kind = .line }, onEdit: { _, _ in }, prominent: true,
                onTap: { _ in }, onSend: { _ in }
            )
            .environment(\.roomCardField, true)
            .environment(\.roomLabelHidden, hidden)
            .dynamicTypeSize(.xSmall)
            let host = UIHostingController(rootView: title)
            let size = host.sizeThatFits(in: CGSize(width: 300, height: 300))
            XCTAssertGreaterThanOrEqual(size.height, 44)
        }
    }

    func testCardTitleLeavesItsChipAndInfoButtonIndependentlyAccessible() throws {
        var actions = [String]()
        let title = RoomTextField(
            selectorID: "title", label: "Title", hint: "", infoSelectorID: "info", infoLabel: "Details",
            error: "", focusedOnAppear: false, text: .with { text in
                text.kind = .line
                text.chips = [.with { $0.selectorID = "date"; $0.label = "Tomorrow" }]
            }, onEdit: { _, _ in }, prominent: true, onTap: { actions.append($0) }, onSend: { _ in }
        )
        .environment(\.roomCardField, true)
        let window = try host(title)
        defer { window.isHidden = true }
        let input = try drawn { find(UITextField.self, in: window) }
        try tap("date", in: window)
        try tap("info", in: window)
        XCTAssertEqual(actions, ["date", "info"])
        XCTAssertFalse(input.isFirstResponder)
    }

    func testAReplacementFieldDoesNotInheritTypingFocusOrUnacknowledgedText() throws {
        var edits: [String] = []
        func field(_ id: String, focused: Bool) -> RoomFieldView {
            let row = Centraid_Core_V1_RoomField.with {
                $0.selectorID = id
                $0.focused = focused
                $0.text.kind = .line
                $0.text.row = true
            }
            return RoomFieldView(field: row, callbacks: .typing { seq, text in
                edits.append("\(id) \(seq) \(text)")
            })
        }
        let window = try host(field("field/org", focused: true))
        defer { window.isHidden = true }
        let input = try drawn { find(UITextField.self, in: window).flatMap { $0.isFirstResponder ? $0 : nil } }
        input.insertText("K")
        let controller = try XCTUnwrap(window.rootViewController as? UIHostingController<RoomFieldView>)
        controller.rootView = field("field/role", focused: false)
        let replacement = try drawn { find(UITextField.self, in: window).flatMap { $0 === input ? nil : $0 } }
        XCTAssertFalse(replacement.isFirstResponder)
        XCTAssertEqual(replacement.text, "")
        replacement.becomeFirstResponder()
        replacement.insertText("Pilot")
        XCTAssertEqual(edits, ["field/org 1 K", "field/role 1 Pilot"])
    }

    func testEveryLetterTypedReachesTheCoreAtOnce() throws {
        let core = Core()
        let window = try host(Field(core: core))
        let input = try drawn { find(UITextField.self, in: window) }
        var typed = ""
        for letter in "Trip qwerty" {
            input.insertText(String(letter))
            typed.append(letter)
            XCTAssertEqual(core.heard.last, typed)
        }
        XCTAssertEqual(core.heard.count, typed.count)
        turn(0.5)
        XCTAssertEqual(input.text, typed)
        input.setMarkedText("ka", selectedRange: NSRange(location: 2, length: 0))
        XCTAssertEqual(core.heard.last, typed + "ka")
    }

    func testASearchDrawnAgainKeepsTheLettersOnTheirWay() throws {
        let page = SearchPage()
        let window = try host(SearchHost(page: page))
        let input = try drawn { find(UITextField.self, in: window) }
        for letter in "cof" { input.insertText(String(letter)) }
        page.answer(page.heard[2])
        turn()
        for letter in "ee" { input.insertText(String(letter)) }
        XCTAssertEqual(page.heard.map(\.text), ["c", "co", "cof", "cofe", "cofee"])

        page.drawing += 1
        let again = try drawn { find(UITextField.self, in: window).flatMap { $0 === input ? nil : $0 } }
        turn()
        XCTAssertEqual(again.text, "cofee")
        XCTAssertEqual(page.heard.count, 6)
        XCTAssertEqual(page.heard.last, SearchPage.Edit(seq: 6, text: "cofee"), "the page may have dropped it")
        for edit in page.heard[3...] {
            page.answer(edit)
            turn(0.02)
            XCTAssertEqual(again.text, "cofee")
        }
        XCTAssertEqual(page.heard.count, 6)
    }

    func testAPlateThatChangesItsGroundKeepsItsField() throws {
        let page = SearchPage()
        let window = try host(SearchHost(page: page))
        let input = try drawn { find(UITextField.self, in: window) }
        input.becomeFirstResponder()
        input.insertText("b")
        page.overPhotos = true
        turn()
        XCTAssertTrue(find(UITextField.self, in: window) === input)
        XCTAssertTrue(input.isFirstResponder)
        input.insertText("e")
        XCTAssertEqual(page.heard.last?.text, "be")
    }

    func testASentQuestionLeavesTheFieldAndStaysOut() throws {
        let page = ChatPage()
        let window = try host(ChatHost(page: page))
        let input = try drawn { find(UITextView.self, in: window) }
        input.becomeFirstResponder()
        for letter in "Lunch?" { input.insertText(String(letter)) }
        XCTAssertEqual(page.heard.last, SearchPage.Edit(seq: 6, text: "Lunch?"))
        try tap("chat-send", in: window)
        turn()
        XCTAssertEqual(page.sent, [7])
        XCTAssertEqual(input.text, "")

        page.answer("Lunch?", seq: 6)
        turn()
        XCTAssertEqual(input.text, "", "an answer to its letters does not bring a sent question back")
        input.insertText("A")
        page.answer("", seq: 7)
        page.ask("Lunch?")
        turn()
        XCTAssertTrue(find(UITextView.self, in: window) === input, "the first question keeps the field")
        XCTAssertTrue(input.isFirstResponder)
        XCTAssertEqual(input.text, "A")
        XCTAssertEqual(page.heard.map(\.seq), [1, 2, 3, 4, 5, 6, 8])

        page.answer("A", seq: 8)
        try tap("chat-send", in: window)
        page.answer("A", seq: 9)
        turn()
        XCTAssertEqual(page.sent, [7, 9])
        XCTAssertEqual(input.text, "A", "a question the core did not take comes back")
    }

    func testAnEntryAddedWithReturnLeavesTheField() throws {
        let core = Core()
        core.text.submitSelectorID = "add"
        let window = try host(Field(core: core))
        let input = try drawn { find(UITextField.self, in: window) }
        for letter in "Milk" { input.insertText(String(letter)) }
        input.sendActions(for: .editingDidEndOnExit)
        turn()
        XCTAssertEqual(core.sent, [5])
        XCTAssertEqual(input.text, "")
        XCTAssertEqual(core.heard.count, 4)
    }

    func testANoteKeepsWhatIsTypedWhileOlderAnswersArrive() throws {
        let page = NotePage()
        let window = try host(NoteHost(page: page))
        let input = try drawn { find(UITextView.self, "editor-body", in: window) }
        input.becomeFirstResponder()
        var typed = ""
        for letter in "rake the bed" {
            input.insertText(String(letter))
            typed.append(letter)
            XCTAssertEqual(page.heard.last?.body, typed)
        }
        XCTAssertEqual(page.heard.map(\.seq), Array(1...UInt64(typed.count)))

        for edit in page.heard {
            page.answer(edit)
            turn(0.02)
            XCTAssertEqual(input.text, typed)
        }
        XCTAssertEqual(input.selectedRange, NSRange(location: typed.count, length: 0))
    }

    func testNoteReturnContinuesBeforeTheNextKeystroke() throws {
        let page = NotePage()
        page.draw(["- [ ] "])
        let window = try host(NoteHost(page: page))
        defer { window.isHidden = true }
        let input = try drawn { find(UITextView.self, "editor-body", in: window) }
        input.becomeFirstResponder()
        input.selectedRange = NSRange(location: 6, length: 0)
        // Programmatic insertText skips the keyboard's delegate check. Let the installed
        // delegate handle each key first, without waiting for a redraw or a core reply.
        func typeKeys(_ keys: String) throws {
            for character in keys {
                let key = String(character)
                let insert = try XCTUnwrap(input.delegate?.textView?(
                    input, shouldChangeTextIn: input.selectedRange, replacementText: key
                ))
                if insert { input.insertText(key) }
            }
        }
        try typeKeys("Tea\n")
        XCTAssertEqual(page.heard.last?.body, "- [ ] Tea\n- [ ] ")
        try typeKeys("Coffee\nMilk")
        let list = "- [ ] Tea\n- [ ] Coffee\n- [ ] Milk"
        XCTAssertEqual(input.text, list)
        XCTAssertEqual(page.heard.last?.body, list)
        XCTAssertEqual(input.selectedRange, NSRange(location: list.utf16.count, length: 0))
        try typeKeys("\n\n")
        XCTAssertEqual(page.heard.last?.body, list + "\n")
        try typeKeys("Plain")
        XCTAssertEqual(page.heard.last?.body, list + "\nPlain")
        for edit in page.heard {
            page.answer(edit)
            turn(0.02)
            XCTAssertEqual(input.text, list + "\nPlain")
            XCTAssertEqual(input.selectedRange, NSRange(location: (list + "\nPlain").utf16.count, length: 0))
        }
    }

    func testNextGoesFromTheTitleToTheStartOfTheText() throws {
        let page = NotePage()
        page.editor.focused = false
        page.draw(["Rake the bed"])
        let window = try host(NoteHost(page: page))
        let title = try drawn { find(UITextView.self, "editor-title", in: window) }
        title.becomeFirstResponder()
        title.insertText(" plan")
        XCTAssertEqual(page.heard.last?.title, "Garden plan")
        XCTAssertEqual(title.delegate?.textView?(title, shouldChangeTextIn: title.selectedRange, replacementText: "\n"), false)

        let input = try drawn { find(UITextView.self, "editor-body", in: window).flatMap { $0.isFirstResponder ? $0 : nil } }
        XCTAssertEqual(input.selectedRange, NSRange(location: 0, length: 0))
        XCTAssertEqual(title.text, "Garden plan")
        XCTAssertFalse(page.heard.contains { $0.title.contains("\n") })
    }

    func testAPastedLineBreakInATitleIsASpace() {
        XCTAssertEqual(NoteTitle.oneParagraph("Garden\r\n\nplan"), "Garden plan")
    }

    func testATapFindsTheDrawnLineAndNothingBelowTheLastOne() throws {
        let page = NotePage()
        page.draw(["Rake the bed", "Plant six melons"])
        let places = ProsePlaces()
        let window = try host(KitRichText(lines: page.editor.rich, places: places, onTap: { _ in })
            .coordinateSpace(.named(ProsePlaces.space)))
        defer { window.isHidden = true }
        let row = try drawn { places.frames[1] }
        let tap = try XCTUnwrap(places.hit(CGPoint(x: row.minX + 4, y: row.midY), page.editor.rich))
        XCTAssertEqual(tap.line, 1)
        XCTAssertEqual(tap.words, "Plant six melons")
        XCTAssertEqual(tap.point.x, 4, accuracy: 0.5)
        XCTAssertNil(places.hit(CGPoint(x: 0, y: row.maxY + 1), page.editor.rich))
    }

    func testATapFindsThePlaceInTheWordsAlsoOnTheirSecondLine() {
        let font = UIFont.systemFont(ofSize: 16)
        let width = { (words: String) in (words as NSString).size(withAttributes: [.font: font]).width }
        let line = font.lineHeight
        func place(_ words: String, _ x: CGFloat, _ y: CGFloat, in size: CGSize) -> Int {
            ProseTap(line: 0, words: words, point: CGPoint(x: x, y: y), top: 0, size: size).offset(in: words, font: font)
        }
        let one = "Plant six melons"
        let wide = CGSize(width: 300, height: line)
        XCTAssertEqual(place(one, 0, line / 2, in: wide), 0)
        XCTAssertEqual(place(one, width("Plant ") + 1, line / 2, in: wide), 6)
        XCTAssertEqual(place(one, 290, line / 2, in: wide), one.utf16.count)
        let two = CGSize(width: width("Plant six ") + 2, height: line * 2 + 12)
        XCTAssertEqual(place(one, 1, two.height - 4, in: two), 10)
        XCTAssertEqual(place("", 0, 0, in: wide), 0)
    }

    func testASheetOfChoicesIsAsTallAsItsContent() {
        var room = Centraid_Core_V1_Room()
        room.kind = .sheet
        var item = Centraid_Core_V1_RoomMenuItem()
        item.label = "Choose file"
        var section = Centraid_Core_V1_RoomMenuSection()
        section.items = [item]
        var block = Centraid_Core_V1_RoomBlock()
        block.menu.sections = [section]
        room.ready.blocks = [block]
        XCTAssertTrue(room.isCompactSheet)
    }

    func testFourChoiceRowsFitTheirSheetWithoutChangingPagedOrLongLists() {
        var room = Centraid_Core_V1_Room()
        room.kind = .sheet
        var section = Centraid_Core_V1_RoomBlock()
        section.section.blocks = ["None", "Low", "Medium", "High"].map { title in .with { $0.row.title = title } }
        room.ready.blocks = [section]
        XCTAssertTrue(room.isCompactSheet)
        room.ready.blocks[0].section.nextPageSelectorID = "page/more"
        XCTAssertFalse(room.isCompactSheet)
        section.section.blocks.append(.with { $0.row.title = "Fifth row" })
        room.ready.blocks = [section]
        XCTAssertFalse(room.isCompactSheet)
    }

    func testSheetRowsAndDismissKeyKeepTheirHitAreaAtSmallType() throws {
        AccessibilityTree.turnOn()
        let view = VStack(spacing: 0) {
            RoomSheetHeader(title: "Priority", save: .init(), cancelFallback: "back", onTap: { _ in })
            RoomRowBlock(row: .with { $0.title = "Low"; $0.selectorID = "pick/7" }, onTap: { _ in })
        }
        .environment(\.dynamicTypeSize, .xSmall)
        .environment(\.roomSheetTarget, sheetButtonHeight)
        let window = try host(view)
        defer { window.isHidden = true }
        for id in ["back", "pick/7"] {
            let item = try drawn { AccessibilityTree.element(id, in: window) }
            XCTAssertGreaterThanOrEqual(item.accessibilityFrame.width, sheetButtonHeight - 0.1, id)
            XCTAssertGreaterThanOrEqual(item.accessibilityFrame.height, sheetButtonHeight - 0.1, id)
            XCTAssertTrue(item.accessibilityActivate(), id)
        }
    }

    func testASheetOfOneNameIsAsTallAsItsContent() {
        var room = Centraid_Core_V1_Room()
        room.kind = .sheet
        var field = Centraid_Core_V1_RoomField()
        field.text.kind = .line
        var block = Centraid_Core_V1_RoomBlock()
        block.form.fields = [field]
        room.ready.blocks = [block]
        XCTAssertTrue(room.isCompactSheet)
        block.form.fields[0].text.kind = .paragraph
        room.ready.blocks = [block]
        XCTAssertFalse(room.isCompactSheet, "a paragraph grows as it is written")
    }

    func testAPickerKeepsTheSearchFieldWhenResultsShrinkAndEmpty() {
        var room = Centraid_Core_V1_Room()
        room.kind = .sheet
        var field = Centraid_Core_V1_RoomField()
        field.text.kind = .search
        var search = Centraid_Core_V1_RoomBlock()
        search.form.fields = [field]
        var result = Centraid_Core_V1_RoomBlock()
        result.row.title = "A result"
        var empty = Centraid_Core_V1_RoomBlock()
        empty.empty.title = "No matches"
        for rows in [[result, result, result], [result], [empty], []] {
            room.ready.blocks = [search] + rows
            XCTAssertFalse(room.isCompactSheet)
        }
    }

    func testASheetWithAFieldAndKeysKeepsItsShapeWhileTyping() {
        var room = Centraid_Core_V1_Room()
        room.kind = .sheet
        var keys = Centraid_Core_V1_RoomBlock()
        keys.actions.stacked = true
        var question = Centraid_Core_V1_RoomBlock()
        question.hero.title = "Move which days to trash?"
        room.ready.blocks = [question, keys]
        XCTAssertTrue(room.isCompactSheet)

        var field = Centraid_Core_V1_RoomField()
        field.text.kind = .line
        var form = Centraid_Core_V1_RoomBlock()
        form.form.fields = [field]
        var preview = Centraid_Core_V1_RoomBlock()
        preview.row.title = "Tea with Zoe"
        let empty = [form, keys]
        let typed = [form, preview, form, keys]
        for blocks in [empty, typed] {
            room.ready.blocks = blocks
            XCTAssertFalse(room.isCompactSheet, "a change of shape rebuilds the field and drops letters")
        }
    }

    func testTheEditorOpensAtTheTappedPlace() throws {
        let page = NotePage()
        page.editor.body = "Rake the bed\nPlant six melons"
        page.editor.bodyOnly = true
        page.editor.focused = true
        page.editor.caret = 19
        let window = try host(NoteEditorCanvasView(editor: page.editor, onTap: { _ in }, onCanvas: { _ in }))
        defer { window.isHidden = true }
        let input = try drawn { find(UITextView.self, in: window).flatMap { $0.isFirstResponder ? $0 : nil } }
        XCTAssertEqual(input.selectedRange, NSRange(location: 19, length: 0))
    }

    func testTheCursorGoesToTheTappedLineAndThatLineStaysWhereItWas() throws {
        let places = ProsePlaces()
        let focus = Focus()
        let window = try host(LongText(places: places, focus: focus))
        let input = try drawn { find(UITextView.self, "long-body", in: window) }
        let line = try XCTUnwrap(NoteCaret.line(30, in: LongText.words as NSString))
        places.tap = ProseTap(line: 30, words: "Row 31", point: CGPoint(x: 0, y: 6), top: 300)
        focus.on = true
        _ = try drawn { input.isFirstResponder ? input : nil }
        turn(0.5)
        XCTAssertEqual(input.selectedRange, NSRange(location: line.location + 2, length: 0))
        let start = try XCTUnwrap(input.position(from: input.beginningOfDocument, offset: line.location + 2))
        XCTAssertEqual(input.convert(input.caretRect(for: start), to: nil).minY, 300, accuracy: 2)
    }
}

@MainActor
private final class Focus: ObservableObject {
    @Published var on = false
}

private struct LongText: View {
    static let words = (1...60).map { "- Row \($0) of the plan" }.joined(separator: "\n")

    let places: ProsePlaces
    @ObservedObject var focus: Focus
    @State private var caret: CGRect?
    @State private var selection = NSRange(location: 0, length: 0)

    var body: some View {
        ScrollView {
            NoteBodyTextEditor(
                text: Self.words, selection: selection, onEdit: { _, _ in }, onSelect: { selection = $0 },
                isFocused: $focus.on, accessibilityID: "long-body", caret: $caret, places: places
            )
        }
    }
}

@MainActor
private final class NotePage: ObservableObject {
    @Published var editor = Centraid_Core_V1_RoomNoteEditor.with {
        $0.selectorID = "editor"
        $0.title = "Garden"
        $0.focused = true
    }
    var heard: [Centraid_Core_V1_RoomNoteEdited] = []

    func draw(_ lines: [String]) {
        editor.body = lines.joined(separator: "\n")
        editor.rich = lines.map { words in
            .with { $0.spans = [.with { $0.text = words }] }
        }
    }

    func answer(_ edit: Centraid_Core_V1_RoomNoteEdited) {
        editor.title = edit.title
        editor.body = edit.body
        editor.acceptedSeq = edit.seq
    }
}

private struct NoteHost: View {
    @ObservedObject var page: NotePage

    var body: some View {
        NoteEditorCanvasView(editor: page.editor, onTap: { _ in }, onCanvas: { event in
            if case .noteEdit(let edit)? = event.kind { page.heard.append(edit) }
        })
    }
}

@MainActor
private final class SearchPage: ObservableObject {
    struct Edit: Equatable {
        let seq: UInt64
        let text: String
    }

    @Published var search = Centraid_Core_V1_RoomSearch.with {
        $0.open = true
        $0.selectorID = "search/input/1"
    }
    @Published var drawing = 0
    @Published var overPhotos = false
    var heard: [Edit] = []

    func answer(_ edit: Edit) {
        search.term = edit.text
        search.acceptedSeq = edit.seq
    }
}

private struct SearchHost: View {
    @ObservedObject var page: SearchPage
    @State private var typing = RoomTyping()
    @FocusState private var focused: Bool

    var body: some View {
        HStack {
            RoomSearchInput(search: page.search, callbacks: .typing { page.heard.append(.init(seq: $0, text: $1)) }, focused: $focused)
                .id(page.drawing)
        }
        .bandGround(Capsule())
        .environment(\.platesOverPhotos, page.overPhotos)
        .environment(\.roomTyping, typing)
    }
}

@MainActor
private final class ChatPage: ObservableObject {
    @Published var thread = Centraid_Core_V1_RoomChatThread.with {
        $0.composer.enabled = true
        $0.composer.textSelectorID = "chat/text"
        $0.composer.sendSelectorID = "chat/send"
    }
    var heard: [SearchPage.Edit] = []
    var sent: [UInt64] = []

    func answer(_ text: String, seq: UInt64) {
        thread.composer.draft.value = text
        thread.composer.draft.acceptedSeq = seq
        thread.composer.draft.rev += 1
    }

    func ask(_ words: String) {
        thread.messages = [.with { $0.key = "q/1"; $0.mine = true; $0.text = words }]
    }
}

private struct ChatHost: View {
    @ObservedObject var page: ChatPage

    var body: some View {
        RoomChatThreadBlock(
            thread: page.thread,
            callbacks: .typing({ page.heard.append(.init(seq: $0, text: $1)) }, send: { page.sent.append($0) })
        )
    }
}

private extension RoomCallbacks {
    static func typing(_ change: @escaping (UInt64, String) -> Void, send: @escaping (UInt64) -> Void = { _ in }) -> RoomCallbacks {
        RoomCallbacks(
            tap: { _ in }, send: { _, _, seq in send(seq) },
            change: { _, seq, value in if case .text(let text) = value { change(seq, text) } }, canvas: { _ in },
            photoPaths: nil, photoTilePaths: nil, videoSource: nil, documentFile: nil, photoScope: ""
        )
    }
}
