import SwiftUI
import UIKit
import XCTest
@testable import CentraidApp

@MainActor
final class FieldTypingTests: XCTestCase {
    private final class Core: ObservableObject {
        @Published var text = Centraid_Core_V1_RoomText.with { $0.kind = .line }
        var heard: [String] = []
        var sent: [UInt64] = []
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

    func testNextGoesFromTheTitleToTheStartOfTheText() throws {
        let page = NotePage()
        page.editor.focused = false
        page.draw(["Rake the bed"])
        let window = try host(NoteHost(page: page))
        let title = try drawn { find(UITextView.self, in: window) }
        title.becomeFirstResponder()
        title.insertText(" plan")
        XCTAssertEqual(page.heard.last?.title, "Garden plan")
        title.insertText("\n")

        let input = try drawn { find(UITextView.self, "editor-body", in: window).flatMap { $0.isFirstResponder ? $0 : nil } }
        XCTAssertEqual(input.selectedRange, NSRange(location: 0, length: 0))
        XCTAssertEqual(title.text, "Garden plan")
        XCTAssertFalse(page.heard.contains { $0.title.contains("\n") })
    }

    func testAPastedLineBreakInATitleIsASpace() {
        XCTAssertEqual(NoteTitle.oneParagraph("Garden\r\n\nplan"), "Garden plan")
        XCTAssertFalse(NoteTitle.asksForTheText("Garden\nplan", after: "Garden"))
        XCTAssertTrue(NoteTitle.asksForTheText("Garden\n", after: "Garden"))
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
