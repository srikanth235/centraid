import SwiftUI
import UIKit
import XCTest
@testable import CentraidApp

@MainActor
final class FieldTypingTests: XCTestCase {
    private final class Core: ObservableObject {
        @Published var text = Centraid_Core_V1_RoomText.with { $0.kind = .line }
        var heard: [String] = []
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
                onTap: { _ in }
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
