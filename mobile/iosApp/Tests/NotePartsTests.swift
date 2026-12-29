import SwiftUI
import UIKit
import XCTest
@testable import CentraidApp

private typealias Editor = Centraid_Core_V1_RoomNoteEditor
private typealias Part = Centraid_Core_V1_RoomNotePart

private enum Trip {
    static let body = """
    Before

    | Cost | Who |
    | --- | ---: |
    | Tram | Ana |
    |  | Me |

    Between

    ```sh
    ls
    ```

    After
    """

    static let words = NoteSpot(part: 0)
    static let heading = NoteSpot(part: 1)
    static let tram = NoteSpot(part: 1, row: 1)
    static let ana = NoteSpot(part: 1, row: 1, column: 1)
    static let empty = NoteSpot(part: 1, row: 2)
    static let me = NoteSpot(part: 1, row: 2, column: 1)
    static let between = NoteSpot(part: 2)
    static let code = NoteSpot(part: 3)
    static let after = NoteSpot(part: 4)
    static let all = [words, heading, tram, ana, empty, me, between, code, after]

    static func range(_ words: String) -> (UInt32, UInt32) {
        let range = (body as NSString).range(of: words)
        return (UInt32(range.location), UInt32(NSMaxRange(range)))
    }

    static func text(_ words: String) -> Part {
        .with { $0.kind = .text; ($0.start, $0.end) = range(words) }
    }

    static func cell(_ words: String) -> Centraid_Core_V1_RoomRichCell {
        .with {
            $0.text = words
            if !words.isEmpty { $0.spans = [.with { $0.text = words }] }
            ($0.start, $0.end) = words.isEmpty ? (range("|  |").0 + 2, range("|  |").0 + 2) : range(words)
        }
    }

    static let parts: [Part] = [
        text("Before\n"),
        .with {
            $0.kind = .table
            ($0.start, $0.end) = (range("| Cost").0, range("| Me |").1)
            $0.table.aligns = [.start, .end]
            $0.table.rows = [["Cost", "Who"], ["Tram", "Ana"], ["", "Me"]].map { row in .with { $0.cells = row.map(cell) } }
        },
        text("\nBetween\n"),
        .with {
            $0.kind = .code
            ($0.start, $0.end) = range("```sh\nls\n```")
            $0.code.label = "Shell"
            $0.code.text = "ls"
            ($0.code.start, $0.code.end) = range("ls")
        },
        text("\nAfter"),
    ]

    static let rich: [Centraid_Core_V1_RoomRichLine] = [
        line("Before", 0), blank(1),
        .with { $0.kind = .table; $0.sourceLine = 2; $0.table = parts[1].table },
        blank(6), line("Between", 7), blank(8),
        .with { $0.kind = .code; $0.sourceLine = 9; $0.code = parts[3].code },
        blank(12), line("After", 13),
    ]

    static func line(_ words: String, _ source: UInt32) -> Centraid_Core_V1_RoomRichLine {
        .with { $0.kind = .paragraph; $0.sourceLine = source; $0.spans = [.with { $0.text = words }] }
    }

    static func blank(_ source: UInt32) -> Centraid_Core_V1_RoomRichLine {
        .with { $0.kind = .blank; $0.sourceLine = source }
    }

    static let keys: [Centraid_Core_V1_RoomNoteKeys] = [
        .with { $0.place = .text; $0.keys = [key("Checklist", .checklist)] },
        .with { $0.place = .list; $0.keys = [key("Indent less", .outdent), key("Indent more", .indent)] },
        .with { $0.place = .table; $0.keys = [key("Row", .rowBelow)] },
        .with { $0.place = .code; $0.keys = [key("Indent more", .indent)] },
    ]

    static func key(_ label: String, _ format: Centraid_Core_V1_RoomNoteFormat) -> Centraid_Core_V1_RoomNoteKey {
        .with {
            $0.action.selectorID = "editor/\(label)"
            $0.action.label = label
            $0.action.enabled = true
            $0.format = format
        }
    }

    static let editor = Editor.with {
        $0.selectorID = "editor"
        $0.title = "Trip"
        $0.body = body
        $0.parts = parts
        $0.rich = rich
        $0.keys = keys
        $0.focused = true
        $0.acceptedSeq = 4
    }
}

final class NotePartsTests: XCTestCase {
    private let page = NotePage(Trip.editor)

    private func caret(_ location: Int) -> NSRange { NSRange(location: location, length: 0) }

    func testAnEditInOnePartMovesTheLaterOnesAndLeavesTheirWordsAlone() {
        for (spot, typed) in [
            (Trip.words, "Before\nleaving"), (Trip.words, ""), (Trip.heading, "Cost, €"), (Trip.empty, "Flat"),
            (Trip.me, ""), (Trip.code, "ls -la\npwd"), (Trip.after, "After all"),
        ] {
            var page = page
            page.write(typed, at: spot)
            XCTAssertEqual(page.words(spot), typed)
            for other in Trip.all where other != spot {
                XCTAssertEqual(page.words(other), self.page.words(other), "\(other) after \(typed)")
                let range = page.range(other).map { (page.body as NSString).substring(with: $0) }
                XCTAssertEqual(range, self.page.words(other), "\(other) after \(typed)")
            }
            let old = Trip.body as NSString
            XCTAssertEqual(page.body, old.replacingCharacters(in: self.page.range(spot)!, with: typed))
        }
    }

    func testABarInACellIsWrittenEscapedAndReadBack() {
        var page = page
        page.write("a|b", at: Trip.tram)
        XCTAssertTrue(page.body.contains("| a\\|b | Ana |"))
        XCTAssertEqual(page.words(Trip.tram), "a|b")
        for place in 0 ... 3 {
            let body = page.place(caret(place), in: Trip.tram)
            XCTAssertEqual(body.location, page.range(Trip.tram)!.location + (place < 2 ? place : place + 1))
            XCTAssertEqual(page.words(body, in: Trip.tram), caret(place))
        }
        XCTAssertEqual(page.words(Trip.ana), "Ana")
        page.write("two\nlines", at: Trip.tram)
        XCTAssertTrue(page.body.contains("| two lines | Ana |"))
    }

    func testASpaceJustTypedInACellStaysWhenTheCoreReadsTheRow() {
        var page = page
        page.write("Tram ", at: Trip.tram)
        var read = page.parts
        read[1].table.rows[1].cells[0].text = "Tram"
        read[1].table.rows[1].cells[0].end -= 1
        page.read(read, writing: Trip.tram)
        XCTAssertEqual(page.words(Trip.tram), "Tram ")
        page.write("Tram p", at: Trip.tram)
        XCTAssertTrue(page.body.contains("| Tram p | Ana |"))
        page.read(read, writing: Trip.ana)
        XCTAssertEqual(page.words(Trip.tram), "Tram")
    }

    func testACellARowWasWrittenWithoutIsWrittenBehindTheBarsItLacks() {
        func typed(_ row: String, in column: Int) -> (body: String, caret: Int) {
            let body = "| a | b | c |\n| - | - | - |\n\(row)"
            let end = UInt32(body.utf16.count)
            let short = Centraid_Core_V1_RoomRichRow.with {
                $0.cells = [.with { $0.text = "x"; $0.start = 30; $0.end = 31 }, .with { ($0.start, $0.end) = (end, end) },
                            .with { ($0.start, $0.end) = (end, end) }]
            }
            var page = NotePage(body: body, parts: [.with {
                $0.kind = .table; $0.end = end; $0.table.aligns = [.start, .start, .start]
                $0.table.rows = [.with { $0.cells = [.init(), .init(), .init()] }, short]
            }])
            let spot = NoteSpot(part: 0, row: 1, column: column)
            page.write("y", at: spot)
            XCTAssertEqual(page.words(spot), "y")
            return (page.body.components(separatedBy: "\n")[2], page.place(NSRange(location: 1, length: 0), in: spot).location)
        }
        XCTAssertTrue(typed("| x |", in: 1) == ("| x |y", 34))
        XCTAssertTrue(typed("| x |", in: 2) == ("| x | | y", 37))
        XCTAssertTrue(typed("| x", in: 1) == ("| x | y", 35))
        XCTAssertTrue(typed("| x", in: 2) == ("| x |  | y", 38))
    }

    func testAnAnswerToAnOlderKeyNeverReplacesNewerWords() throws {
        var sync = NoteEditorSync(Trip.editor)
        XCTAssertFalse(sync.takes(Trip.editor, writing: true))
        let key = sync.format(.bold, selection: NSRange(location: 2, length: 3))
        XCTAssertEqual([UInt64(key.start), UInt64(key.end), key.seq], [2, 5, 5])
        let typed = try XCTUnwrap(sync.edit(title: "Trip", body: Trip.body + "!", selection: caret(1)))
        XCTAssertEqual(typed.seq, 6)
        var answer = Trip.editor
        answer.body = "**bold**"
        answer.acceptedSeq = 5
        XCTAssertFalse(sync.takes(answer, writing: true))
        XCTAssertFalse(sync.takes(answer, writing: false))
        answer.body = typed.body
        answer.acceptedSeq = 6
        XCTAssertFalse(sync.takes(answer, writing: true))

        _ = sync.format(.nextCell, selection: caret(1))
        XCTAssertFalse(sync.takes(answer, writing: true))
        answer.acceptedSeq = 7
        XCTAssertTrue(sync.takes(answer, writing: true), "the same words, the caret in the next cell")
        XCTAssertFalse(sync.takes(answer, writing: true))
    }

    func testTheKeysFollowTheCaretFromWordsToAListAndIntoATableAndCode() {
        var page = page
        page.write("Before\n- one\n  - two", at: Trip.words)
        func at(_ words: String, _ spot: NoteSpot) -> NSRange {
            page.place(caret((page.words(spot) as NSString).range(of: words).location), in: spot)
        }
        let places: [(NoteSpot, NSRange, Centraid_Core_V1_RoomNotePlace, Set<Centraid_Core_V1_RoomNoteFormat>)] = [
            (Trip.words, at("fore", Trip.words), .text, [.indent, .outdent]),
            (Trip.words, at("one", Trip.words), .list, [.indent, .outdent]),
            (Trip.words, at("two", Trip.words), .list, [.indent]),
            (Trip.ana, at("Ana", Trip.ana), .table, [.indent, .outdent]),
            (Trip.code, at("ls", Trip.code), .code, [.outdent]),
        ]
        for (spot, selection, place, idle) in places {
            XCTAssertEqual(NoteMarkdownFormat.place(page, spot, selection), place)
            XCTAssertEqual(NoteMarkdownFormat.idle(page, spot, selection), idle, "\(place)")
        }
        XCTAssertEqual(NoteMarkdownFormat.inForce(page, Trip.ana, at("Ana", Trip.ana)), [.alignEnd])
        page.write("**Ana**", at: Trip.ana)
        XCTAssertTrue(NoteMarkdownFormat.inForce(page, Trip.ana, at("An", Trip.ana)).contains(.bold))
    }

    func testADrawnLineAfterATableIsFoundInTheSource() throws {
        func place(_ line: Int, _ row: Int = 0, _ column: Int = 0) throws -> (spot: NoteSpot, line: Int, end: Int) {
            let tap = ProseTap(line: line, row: row, column: column, words: "", point: .zero, top: 0)
            return try XCTUnwrap(page.place(tap, on: Trip.rich[line]))
        }
        let end = { (words: String) in Int(Trip.range(words).1) }
        XCTAssertEqual(try place(4).spot, Trip.between)
        XCTAssertEqual(try place(4).end, end("Between"))
        XCTAssertEqual(try place(8).spot, Trip.after)
        XCTAssertEqual(try place(8).end, end("After"))
        XCTAssertEqual(try place(2, 1, 1).spot, Trip.ana)
        XCTAssertEqual(try place(2, 1, 1).end, end("Ana"))
        XCTAssertEqual(try place(6).spot, Trip.code)

        let body = "One\ntwo\n\n| a |\n| - |\n\nthree\nfour"
        let whole = body as NSString
        let short = NotePage(body: body, parts: [
            .with { $0.kind = .text; $0.end = 7 },
            .with { $0.kind = .table; $0.start = 9; $0.end = 20 },
            .with { $0.kind = .text; $0.start = UInt32(whole.range(of: "three").location); $0.end = UInt32(whole.length) },
        ])
        let four = try XCTUnwrap(short.place(ProseTap(line: 0, words: "four", point: .zero, top: 0), on: Trip.line("four", 7)))
        XCTAssertEqual(four.spot, NoteSpot(part: 2))
        XCTAssertEqual(four.line, 1)
        XCTAssertNil(short.place(ProseTap(line: 0, words: "", point: .zero, top: 0), on: Trip.line("", 40)))
    }

    func testStrikeHighlightAndLinksAreReadByTheCoresRules() {
        func read(_ text: String) -> [String] {
            NoteInlineReader.tokens(in: text).sorted { $0.range.location < $1.range.location }.map {
                "\($0.kind) \((text as NSString).substring(with: $0.range))"
            }
        }
        XCTAssertEqual(read("~~gone~~ ==kept== **both *in* one**"), [
            "strike ~~gone~~", "highlight ==kept==", "bold **both *in* one**", "italic *in*",
        ])
        XCTAssertEqual(read("a~~b~~ ~~ c~~ 2*3*4 a == b == c"), [])
        XCTAssertEqual(read("==**nested**=="), ["highlight ==**nested**==", "bold **nested**"])
        XCTAssertEqual(read("See [the map](https://example.org/a_(b)), or www.example.org."), [
            "link [the map](https://example.org/a_(b))", "address www.example.org",
        ])
        XCTAssertEqual(read("[words](notes.txt) [ ](notes) xhttps://a.example www.a https://"), [])
        XCTAssertEqual(read("[[Plan]] `==code==` (https://a.example/b)"), [
            "wiki [[Plan]]", "code `==code==`", "address https://a.example/b",
        ])
        XCTAssertEqual(read("*one\ntwo*"), [])
        XCTAssertEqual(NoteMarkup.drawn("==**nested**== [map](tel:1)", caret: nil), "nested map")
        XCTAssertEqual(NoteMarkup.drawn("~~a~~ **b**", caret: caret(1)), "~~a~~ b")
    }

    func testColumnsFillThePageSqueezeAndThenScroll() {
        XCTAssertEqual(NoteTableWidths.fit(ideal: [50, 100], least: [40, 60], in: 200), [75, 125])
        let squeezed = NoteTableWidths.fit(ideal: [50, 150, 120], least: [40, 60, 110], in: 260)
        XCTAssertEqual(squeezed[0], 50)
        XCTAssertEqual(squeezed[1], 100, accuracy: 0.01)
        XCTAssertEqual(squeezed[2], 110)
        XCTAssertEqual(NoteTableWidths.fit(ideal: [150, 150, 150], least: [100, 100, 100], in: 200), [150, 150, 150])
        XCTAssertEqual(NoteTableWidths.fit(ideal: [], least: [], in: 200), [])
    }

    @MainActor func testAKeystrokeMeasuresTheOneCellItChanged() {
        let measure = NoteCellMeasure()
        let table = page.parts[1].table
        _ = measure.columns(table, writing: nil, "", .large)
        let first = measure.measured
        XCTAssertEqual(first, 6)
        _ = measure.columns(table, writing: Trip.tram, "Tram p", .large)
        XCTAssertEqual(measure.measured, first + 1)
        _ = measure.columns(table, writing: Trip.tram, "Tram p", .large)
        XCTAssertEqual(measure.measured, first + 1)
    }
}

@MainActor
private final class NoteCore: ObservableObject {
    @Published var editor = Trip.editor
    @Published var asks = false
    var history: NoteHistoryKeys.Shown?
    var formats: [Centraid_Core_V1_RoomNoteFormatted] = []
    var edits: [Centraid_Core_V1_RoomNoteEdited] = []
}

private struct NoteScreen: View {
    @ObservedObject var core: NoteCore

    var body: some View {
        NoteEditorCanvasView(editor: core.editor, onTap: { _ in }, onCanvas: { event in
            switch event.kind {
            case .noteEdit(let edit): core.edits.append(edit)
            case .noteFormat(let format): core.formats.append(format)
            default: break
            }
        })
        .environment(\.pageAsks, core.asks)
        .onPreferenceChange(NoteHistoryShown.self) { core.history = $0 }
    }
}

@MainActor
final class NoteWritingTests: XCTestCase {
    private func host(_ core: NoteCore) throws -> UIWindow {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIHostingController(rootView: NoteScreen(core: core))
        window.makeKeyAndVisible()
        return window
    }

    private func turn(_ seconds: TimeInterval = 0.05) {
        RunLoop.main.run(until: Date(timeIntervalSinceNow: seconds))
    }

    private func editors(in view: UIView) -> [NoteTextView] {
        (view as? NoteTextView).map { [$0] } ?? view.subviews.flatMap(editors)
    }

    private func drawings(_ view: NoteTextView) -> Int {
        (view.delegate as? NoteBodyTextEditor.Coordinator)?.drawings ?? -1
    }

    private func drawn<T>(_ value: () -> T?) throws -> T {
        for _ in 0 ..< 200 where value() == nil { turn() }
        return try XCTUnwrap(value())
    }

    private func editor(_ identifier: String, in window: UIWindow) throws -> NoteTextView {
        try drawn { editors(in: window).first { $0.accessibilityIdentifier == identifier } }
    }

    private func open(at caret: NSRange) throws -> (NoteCore, UIWindow) {
        let core = NoteCore()
        core.editor.caret = UInt32(caret.location)
        let window = try host(core)
        _ = try drawn { editors(in: window).first { $0.isFirstResponder } }
        return (core, window)
    }

    func testWritingInOnePartLeavesTheOthersAsTheyWereDrawn() throws {
        let (core, window) = try open(at: NSRange(location: 6, length: 0))
        defer { window.isHidden = true }
        let first = try editor("editor-body", in: window)
        XCTAssertTrue(first.isFirstResponder)
        XCTAssertEqual(editors(in: window).count, 6, "one editor for the title, each run of words, the code and the table")
        turn()
        let others = editors(in: window).filter { $0 !== first }
        let before = others.map(drawings)
        let own = drawings(first)
        let heights = others.map(\.frame.height)
        let line = NoteWords.text.type(.large, .light).lineHeight
        let between = try editor("editor-body-2", in: window)
        XCTAssertEqual(
            between.frame.height, line + 2 * (NoteChecklistMetrics.separator + NoteChecklistMetrics.stackGap), accuracy: 1,
            "the empty lines beside a block are low while the caret is elsewhere"
        )
        for letter in " we" { first.insertText(String(letter)); turn() }
        XCTAssertEqual(others.map(\.frame.height), heights)
        XCTAssertEqual(core.edits.last?.body, Trip.body.replacingOccurrences(of: "Before", with: "Before we"))
        XCTAssertEqual(others.map(drawings), before)
        XCTAssertEqual(drawings(first), own + 3)
    }

    func testReturnGoesToTheNextCellWithTheSameEditorHoldingTheKeyboard() throws {
        let page = NotePage(Trip.editor)
        let tram = try XCTUnwrap(page.range(Trip.tram))
        let (core, window) = try open(at: NSRange(location: NSMaxRange(tram), length: 0))
        defer { window.isHidden = true }
        let cell = try drawn { editors(in: window).first { $0.isFirstResponder } }
        XCTAssertEqual(cell.text, "Tram")
        cell.insertText("s")
        XCTAssertEqual(core.edits.last?.body, Trip.body.replacingOccurrences(of: "Tram", with: "Trams"))
        XCTAssertEqual(cell.delegate?.textView?(cell, shouldChangeTextIn: cell.selectedRange, replacementText: "\n"), false)
        let key = try XCTUnwrap(core.formats.last)
        XCTAssertEqual(key.format, .nextCell)
        XCTAssertEqual(Int(key.start), NSMaxRange(tram) + 1)
        XCTAssertEqual(key.seq, 6)

        var written = page
        written.write("Trams", at: Trip.tram)
        var dropped = false
        let hidden = NotificationCenter.default.addObserver(
            forName: UITextView.textDidEndEditingNotification, object: nil, queue: nil
        ) { _ in MainActor.assumeIsolated { dropped = true } }
        defer { NotificationCenter.default.removeObserver(hidden) }
        core.editor.body = written.body
        core.editor.parts = written.parts
        core.editor.acceptedSeq = 6
        core.editor.caret = UInt32(NSMaxRange(try XCTUnwrap(written.range(Trip.ana))))
        _ = try drawn { cell.text == "Ana" ? true : nil }
        turn()
        XCTAssertTrue(cell.isFirstResponder)
        XCTAssertFalse(dropped)
        XCTAssertEqual(cell.selectedRange, NSRange(location: 3, length: 0))
    }

    func testLettersTypedBeforeTheCoreAnswersAReturnGoIntoTheNextCell() throws {
        let page = NotePage(Trip.editor)
        let tram = try XCTUnwrap(page.range(Trip.tram))
        let (core, window) = try open(at: NSRange(location: NSMaxRange(tram), length: 0))
        defer { window.isHidden = true }
        let cell = try drawn { editors(in: window).first { $0.isFirstResponder } }
        func type(_ letter: String) {
            if cell.delegate?.textView?(cell, shouldChangeTextIn: cell.selectedRange, replacementText: letter) != false {
                cell.insertText(letter)
            }
        }
        for letter in ["\n", " ", "x", "y"] { type(letter) }
        cell.deleteBackward()
        type("z")
        turn()
        XCTAssertEqual(cell.text, "Tram")
        XCTAssertTrue(core.edits.isEmpty)
        XCTAssertEqual(core.formats.map(\.format), [.nextCell])

        core.editor.acceptedSeq = try XCTUnwrap(core.formats.last).seq
        core.editor.caret = UInt32(NSMaxRange(try XCTUnwrap(page.range(Trip.ana))))
        _ = try drawn { cell.text == "Ana xz" ? true : nil }
        XCTAssertEqual(core.edits.last?.body, Trip.body.replacingOccurrences(of: "Ana", with: "Ana xz"))
    }

    private func askForALink(_ core: NoteCore, in window: UIWindow) throws {
        core.editor.keys = [.with { $0.place = .text; $0.keys = [Trip.key("Link", .link)] }]
        AccessibilityTree.turnOn()
        turn()
        let link = try drawn { AccessibilityTree.element("editor/Link", in: window) }
        XCTAssertTrue(link.accessibilityActivate())
        XCTAssertEqual(core.formats.last?.format, .link)
        core.editor.acceptedSeq = try XCTUnwrap(core.formats.last).seq
        core.asks = true
        window.endEditing(true)
        turn()
        _ = try drawn { editors(in: window).contains { $0.isFirstResponder } ? nil : true }
    }

    private func answerWithALink(_ core: NoteCore) {
        core.editor.body = Trip.body.replacingOccurrences(of: "Before", with: "Before [a](https://a.org)")
        core.editor.parts = []
        core.editor.caret = 25
    }

    func testALinkFromTheSheetGoesBackToWritingAfterIt() throws {
        let (core, window) = try open(at: NSRange(location: 6, length: 0))
        defer { window.isHidden = true }
        try askForALink(core, in: window)
        answerWithALink(core)
        core.asks = false
        let words = try drawn { editors(in: window).first { $0.isFirstResponder } }
        XCTAssertEqual(words.selectedRange, NSRange(location: 25, length: 0))
    }

    func testAChangeAfterACancelledSheetDoesNotOpenTheKeyboard() throws {
        let (core, window) = try open(at: NSRange(location: 6, length: 0))
        defer { window.isHidden = true }
        try askForALink(core, in: window)
        core.asks = false
        turn()
        answerWithALink(core)
        turn(0.5)
        XCTAssertFalse(editors(in: window).contains { $0.isFirstResponder })
    }

    func testAPageDrawnForAnEarlierLetterIsNotWrittenOverTheLaterOnes() throws {
        let typing = NoteTyping()
        func page(_ text: String, turn: Int) -> some View {
            NoteBodyTextEditor(
                text: text, selection: nil, onEdit: { _, _ in }, onSelect: { _ in }, isFocused: .constant(false),
                accessibilityID: "words", caret: .constant(nil), typing: typing, turn: turn
            )
        }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        let host = UIHostingController(rootView: page("O", turn: 0))
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let words = try drawn { editors(in: window).first }
        words.insertText("ne")
        XCTAssertEqual(typing.next(), 1)
        host.rootView = page("On", turn: 0)
        turn()
        XCTAssertEqual(words.text, "One")
        host.rootView = page("One pair", turn: 1)
        turn()
        XCTAssertEqual(words.text, "One pair")
    }

    func testLettersTypedWhileThePageDrawsAreKept() throws {
        let (core, window) = try open(at: NSRange(location: 6, length: 0))
        defer { window.isHidden = true }
        let first = try editor("editor-body", in: window)
        turn()
        let coordinator = try XCTUnwrap(first.delegate as? NoteBodyTextEditor.Coordinator)
        coordinator.updating = true
        for letter in " wex" {
            XCTAssertFalse(coordinator.textView(first, shouldChangeTextIn: first.selectedRange, replacementText: String(letter)))
        }
        first.deleteBackward()
        XCTAssertFalse(coordinator.textView(first, shouldChangeTextIn: NSRange(location: 0, length: 6), replacementText: "Beefier"))
        coordinator.updating = false
        core.editor.autosave.label = "Saving"
        _ = try drawn { first.text == "Before we\n" ? true : nil }
        XCTAssertEqual(core.edits.last?.body, Trip.body.replacingOccurrences(of: "Before", with: "Before we"))
    }

    private func writeWithHistory(at caret: Int) throws -> (NoteCore, UIWindow, NoteTextView) {
        let (core, window) = try open(at: NSRange(location: caret, length: 0))
        core.editor.title = "Trip"
        core.editor.undo = Trip.key("Undo", .undo)
        core.editor.redo = Trip.key("Redo", .redo)
        core.editor.redo.action.enabled = false
        turn()
        return (core, window, try drawn { editors(in: window).first { $0.isFirstResponder } })
    }

    func testThePhonesOwnUndoAsksTheCoreFromEveryPartOfTheNote() throws {
        let (core, window, words) = try writeWithHistory(at: 6)
        defer { window.isHidden = true }
        words.insertText(" we")
        turn()
        for part in editors(in: window) {
            let history = try XCTUnwrap(part.undoManager as? NoteHistory, part.accessibilityIdentifier ?? "")
            XCTAssertTrue(history.canUndo)
            XCTAssertFalse(history.canRedo)
        }
        words.undoManager?.redo()
        XCTAssertTrue(core.formats.isEmpty)

        words.undoManager?.undo()
        let asked = try XCTUnwrap(core.formats.last)
        XCTAssertEqual(asked.format, .undo)
        XCTAssertGreaterThan(asked.seq, try XCTUnwrap(core.edits.last).seq)
        XCTAssertEqual(words.delegate?.textView?(words, shouldChangeTextIn: words.selectedRange, replacementText: "!"), false)
        XCTAssertEqual(words.text, "Before we\n")

        core.editor.acceptedSeq = asked.seq
        core.editor.caret = 6
        core.editor.undo.action.enabled = false
        core.editor.redo.action.enabled = true
        _ = try drawn { words.text == "Before!\n" ? true : nil }
        XCTAssertEqual(words.undoManager?.canUndo, false)
        XCTAssertEqual(words.undoManager?.canRedo, true)
    }

    func testAStepBackInTheTitleTakesTheCaretThere() throws {
        let (core, window, _) = try writeWithHistory(at: 6)
        defer { window.isHidden = true }
        let title = try editor("editor-title", in: window)
        title.undoManager?.undo()
        core.editor.acceptedSeq = try XCTUnwrap(core.formats.last).seq
        core.editor.title = "Trip to Lisbon"
        _ = try drawn { title.isFirstResponder && title.text == "Trip to Lisbon" ? true : nil }
        XCTAssertEqual(title.selectedRange, NSRange(location: 14, length: 0))

        title.undoManager?.undo()
        core.editor.acceptedSeq = try XCTUnwrap(core.formats.last).seq
        core.editor.body = Trip.body.replacingOccurrences(of: "Before", with: "Then")
        core.editor.parts = []
        core.editor.caret = 4
        let words = try drawn { editors(in: window).first { $0.isFirstResponder && $0 !== title } }
        XCTAssertEqual(words.selectedRange, NSRange(location: 4, length: 0))
    }

    func testAStepAskedForWithTheKeyboardAwayGoesOnWriting() throws {
        let (core, window, words) = try writeWithHistory(at: 6)
        defer { window.isHidden = true }
        let history = try XCTUnwrap(words.undoManager)
        window.endEditing(true)
        _ = try drawn { core.history == nil ? true : nil }
        history.undo()
        XCTAssertEqual(core.formats.last?.format, .undo)
        _ = try drawn { editors(in: window).first { $0.isFirstResponder } }
        XCTAssertNotNil(core.history)
    }

    func testTheHistoryIsInTheBarOnlyWhileTheNoteIsWrittenIn() throws {
        let (core, window, _) = try writeWithHistory(at: 6)
        defer { window.isHidden = true }
        XCTAssertEqual(core.history?.undo.format, .undo)
        XCTAssertEqual(core.history?.redo.action.enabled, false)
        window.endEditing(true)
        _ = try drawn { core.history == nil ? true : nil }
    }

    func testAnEmptyTitlesWordsWrapAtTheLargestText() throws {
        let (core, window) = try open(at: NSRange(location: 6, length: 0))
        defer { window.isHidden = true }
        window.traitOverrides.preferredContentSizeCategory = .accessibilityExtraExtraExtraLarge
        core.editor.title = ""
        let title = try editor("editor-title", in: window)
        let body = try editor("editor-body", in: window)
        func below() -> CGFloat { body.convert(body.bounds, to: window).minY - title.convert(title.bounds, to: window).minY }
        let line = NoteWords.title.type(.accessibility5, .light).lineHeight
        _ = try drawn { title.text.isEmpty && title.frame.height > line - 1 ? true : nil }
        turn()
        let empty = below()
        core.editor.title = "Trip"
        _ = try drawn { title.text == "Trip" ? true : nil }
        turn()
        XCTAssertGreaterThanOrEqual(empty - below(), line)
    }

    func testCodeIsAsTallAsItsLinesWhileItIsWritten() throws {
        let (_, window) = try open(at: NSRange(location: Int(Trip.range("ls").1), length: 0))
        defer { window.isHidden = true }
        let code = try editor("editor-body-3", in: window)
        turn()
        let line = NoteWords.code.type(.large, .light).lineHeight
        XCTAssertEqual(code.frame.height, line, accuracy: 1)
        code.insertText("\nrsync --archive --verbose photos/ backup:/volume/photos/2026")
        turn()
        code.insertText("\n")
        turn()
        XCTAssertEqual(code.frame.height, 3 * line, accuracy: 1)
        XCTAssertGreaterThan(code.frame.width, window.bounds.width)
        let caret = code.caretRect(for: code.endOfDocument)
        XCTAssertGreaterThan(caret.height, line / 2)
        XCTAssertGreaterThan(caret.minY, 2 * line - 2)
    }

    func testBackspaceAtTheStartOfTheWordsAfterATableIsAKey() throws {
        let start = Int(Trip.range("Between").0)
        let (core, window) = try open(at: NSRange(location: start, length: 0))
        defer { window.isHidden = true }
        let words = try drawn { editors(in: window).first { $0.isFirstResponder } }
        XCTAssertEqual(words.text, "\nBetween\n")
        words.deleteBackward()
        XCTAssertEqual(core.formats.map(\.format), [.back])
        XCTAssertEqual(core.formats.first.map { Int($0.start) }, start - 1)
        XCTAssertTrue(core.edits.isEmpty)
        core.editor.acceptedSeq = try XCTUnwrap(core.formats.last).seq
        turn()
        words.selectedRange = NSRange(location: 2, length: 0)
        words.deleteBackward()
        XCTAssertEqual(core.formats.count, 1)
        XCTAssertEqual(core.edits.last?.body, Trip.body.replacingOccurrences(of: "Between", with: "etween"))
    }
}
