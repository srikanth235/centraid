import SwiftUI
import UIKit

enum NoteCaret {
    /// Where the caret goes when the core's words replace the shown ones: right after the run that
    /// changed, so a picked `[[Title]]` leaves it past the `]]` and no trigger reads open.
    static func after(replacing old: String, with new: String) -> Int {
        let a = Array(old.utf16)
        let b = Array(new.utf16)
        var prefix = 0
        while prefix < a.count, prefix < b.count, a[prefix] == b[prefix] { prefix += 1 }
        var suffix = 0
        while suffix < a.count - prefix, suffix < b.count - prefix,
              a[a.count - 1 - suffix] == b[b.count - 1 - suffix] { suffix += 1 }
        return b.count - suffix
    }

    static func line(_ index: Int, in text: NSString) -> NSRange? {
        var start = 0
        for _ in 0 ..< index {
            let end = text.range(of: "\n", options: .literal, range: NSRange(location: start, length: text.length - start))
            guard end.length > 0 else { return nil }
            start = NSMaxRange(end)
        }
        let end = text.range(of: "\n", options: .literal, range: NSRange(location: start, length: text.length - start))
        return NSRange(location: start, length: (end.length > 0 ? end.location : text.length) - start)
    }
}

/// A title is one paragraph: Return goes on to the text, and a pasted line break is a space.
enum NoteTitle {
    static func asksForTheText(_ typed: String, after title: String) -> Bool {
        typed.filter(\.isNewline).count == 1 && typed.filter { !$0.isNewline } == title
    }

    static func oneParagraph(_ typed: String) -> String {
        guard typed.contains(where: \.isNewline) else { return typed }
        return typed.split(whereSeparator: \.isNewline).joined(separator: " ")
    }
}

enum NoteMissingLink {
    /// The missing-link bar stands only while the caret is inside that link and no suggestion list is up.
    static func shown(start: Int, end: Int, caret: Int, mentionOpen: Bool) -> Bool {
        !mentionOpen && end > start && caret >= start && caret <= end
    }
}

struct NoteEditorSync: Equatable, Sendable {
    private var lastSentSeq: UInt64
    private var rev: UInt64
    private var title: String
    private var body: String

    init(_ editor: Centraid_Core_V1_RoomNoteEditor) {
        lastSentSeq = editor.acceptedSeq
        rev = editor.rev
        title = editor.title
        body = editor.body
    }

    mutating func edit(title: String, body: String, selection: NSRange) -> Centraid_Core_V1_RoomNoteEdited? {
        guard title != self.title || body != self.body else { return nil }
        self.title = title
        self.body = body
        lastSentSeq &+= 1
        var edited = Centraid_Core_V1_RoomNoteEdited()
        edited.title = title
        edited.body = body
        edited.seq = lastSentSeq
        edited.rev = rev
        edited.caret = UInt32(clamping: selection.location)
        return edited
    }

    /// Whether the page now shows the core's words: never an answer to an earlier edit, and never a change
    /// from outside while the member is writing.
    mutating func takes(_ editor: Centraid_Core_V1_RoomNoteEditor, writing: Bool) -> Bool {
        guard editor.acceptedSeq >= lastSentSeq, editor.rev == rev || !writing else { return false }
        guard editor.rev != rev || editor.title != title || editor.body != body else { return false }
        self = NoteEditorSync(editor)
        return true
    }
}

/// Where a mention (`[[Title]]`, `@name`) stands in a note. A `#tag` typed in the words stays words: its
/// one chip is in the note's row of tags.
enum NoteMentionSpans {
    private static let patterns: [NSRegularExpression] = [
        #"\[\[[^\]]+\]\]"#,
        #"(?<=^|\s)@[\p{L}\p{N}_.-]+"#,
    ].compactMap { try? NSRegularExpression(pattern: $0, options: [.anchorsMatchLines]) }

    static func ranges(in text: String) -> [NSRange] {
        let whole = NSRange(location: 0, length: (text as NSString).length)
        return patterns.flatMap { $0.matches(in: text, range: whole).map(\.range) }
    }
}

/// What the editor draws over the markdown it holds: the vault text stays markdown, and the markup
/// of each token is hidden until the caret is inside that token.
struct NoteMarkupPlan: Equatable {
    struct Check: Equatable {
        let line: NSRange
        let prefix: NSRange
        let checked: Bool
    }

    struct ListItem: Equatable {
        let line: NSRange
        let indent: NSRange
        let marker: NSRange
    }

    var hidden: [NSRange] = []
    var chips: [NSRange] = []
    var bold: [NSRange] = []
    var italic: [NSRange] = []
    var code: [NSRange] = []
    var headings: [NSRange] = []
    var checks: [Check] = []
    var lists: [ListItem] = []
}

enum NoteMarkup {
    private static func regex(_ pattern: String) -> NSRegularExpression {
        // swiftlint:disable:next force_try
        try! NSRegularExpression(pattern: pattern, options: [.anchorsMatchLines])
    }

    fileprivate static let wiki = regex(#"\[\[[^\]\n]+\]\]"#)
    fileprivate static let bold = regex(#"\*\*[^*\n]+\*\*"#)
    fileprivate static let italic = regex(#"(?<![*\w])\*[^*\n]+\*(?![*\w])"#)
    private static let code = regex(#"`[^`\n]+`"#)
    fileprivate static let heading = regex(#"^(#{1,3} )[^\n]*"#)
    fileprivate static let check = regex(#"^- \[( |x|X)\] "#)
    fileprivate static let list = regex(#"^( *)([-*]|\d+\.) (?!\[[ xX]\] )"#)

    static func plan(for text: String, caret: NSRange) -> NoteMarkupPlan {
        let whole = NSRange(location: 0, length: (text as NSString).length)
        var hidden: [NSRange] = []
        let reaches: (NSRange) -> Bool = { caret.location <= NSMaxRange($0) && NSMaxRange(caret) >= $0.location }

        func inline(_ expression: NSRegularExpression, mark: Int) -> [NSRange] {
            expression.matches(in: text, range: whole).map { match in
                let range = match.range
                if !reaches(range) {
                    hidden.append(NSRange(location: range.location, length: mark))
                    hidden.append(NSRange(location: NSMaxRange(range) - mark, length: mark))
                }
                return range
            }
        }
        var plan = NoteMarkupPlan()
        let chips = inline(wiki, mark: 2)
        plan.bold = inline(bold, mark: 2)
        plan.italic = inline(italic, mark: 1)
        plan.code = inline(code, mark: 1)
        plan.chips = chips + NoteMentionSpans.ranges(in: text).filter { range in
            !chips.contains { NSIntersectionRange($0, range).length > 0 }
        }

        let source = text as NSString
        for match in heading.matches(in: text, range: whole) {
            let line = source.lineRange(for: match.range)
            plan.headings.append(line)
            if !reaches(match.range) { hidden.append(match.range(at: 1)) }
        }
        for match in check.matches(in: text, range: whole) {
            let line = source.lineRange(for: match.range)
            let mark = source.substring(with: NSRange(location: match.range.location + 3, length: 1))
            let revealed = caret.location > match.range.location && caret.location < NSMaxRange(match.range)
            if revealed { continue }
            hidden.append(match.range)
            plan.checks.append(.init(line: line, prefix: match.range, checked: mark != " "))
        }
        plan.lists = list.matches(in: text, range: whole).map {
            .init(line: source.lineRange(for: $0.range), indent: $0.range(at: 1), marker: $0.range(at: 2))
        }
        plan.hidden = hidden
        return plan
    }

    /// The text with the box on `line` flipped, `- [ ] ` to `- [x] ` and back.
    static func toggled(_ text: String, prefixAt location: Int) -> String? {
        let source = text as NSString
        let box = NSRange(location: location + 3, length: 1)
        guard NSMaxRange(box) <= source.length else { return nil }
        let now = source.substring(with: box)
        guard ["", " ", "x", "X"].contains(now), now != "" else { return nil }
        return source.replacingCharacters(in: box, with: now == " " ? "x" : " ")
    }
}

enum NoteTriggerDetector {
    struct Match: Equatable, Sendable {
        let trigger: String
        let query: String
    }

    static func detect(in text: String, cursor: Int? = nil) -> Match? {
        let utf16 = text.utf16
        let offset = min(max(cursor ?? utf16.count, 0), utf16.count)
        let end = String.Index(utf16Offset: offset, in: text)
        let prefix = text[..<end]
        let line: Substring
        if let nl = prefix.lastIndex(of: "\n") {
            line = prefix[prefix.index(after: nl)...]
        } else {
            line = prefix
        }

        if let openRange = line.range(of: "[[", options: .backwards) {
            let after = line[openRange.upperBound...]
            if !after.contains("]") && !after.contains("[") && after.utf16.count <= 64 {
                // A pick replaces only the typed prefix. Do not open suggestions inside a complete link.
                let rest = text[end...].prefix { !$0.isNewline && $0 != "[" }
                if !rest.contains("]]") { return Match(trigger: "[[", query: String(after)) }
            }
        }

        if let hashIndex = line.lastIndex(of: "#") {
            let atBoundary = hashIndex == line.startIndex
                || line[line.index(before: hashIndex)].isWhitespace
                || "(,".contains(line[line.index(before: hashIndex)])
            let after = line[line.index(after: hashIndex)...]
            if atBoundary, after.utf16.count <= 60, after.allSatisfy({ $0.isLetter || $0.isNumber || "_-/".contains($0) }),
               after.first.map({ $0.isLetter || $0 == "_" }) ?? true {
                return Match(trigger: "#", query: String(after))
            }
        }

        if let atIndex = line.lastIndex(of: "@") {
            let validBoundary: Bool
            if atIndex == line.startIndex {
                validBoundary = true
            } else {
                let before = line[line.index(before: atIndex)]
                validBoundary = before.isWhitespace
            }
            if validBoundary {
                let after = line[line.index(after: atIndex)...]
                let invalidChars = ".,;:[]@"
                if after.utf16.count <= 32 && after.allSatisfy({ !invalidChars.contains($0) }) {
                    return Match(trigger: "@", query: String(after))
                }
            }
        }

        return nil
    }
}

enum NoteMarkdownFormat {
    enum Action: String, CaseIterable, Sendable, Identifiable {
        case heading
        case checklist
        case bullet
        case number
        case bold
        case italic
        case wikilink
        case mention
        case tag

        var id: String { rawValue }
    }

    struct Edit: Equatable {
        let text: String
        let selection: NSRange
    }

    static func apply(_ action: Action, to body: String) -> String {
        apply(action, to: body, selection: NSRange(location: (body as NSString).length, length: 0)).text
    }

    static func apply(_ action: Action, to body: String, selection: NSRange) -> Edit {
        let source = body as NSString
        let selectedRange = clamped(selection, in: source)
        let location = selectedRange.location
        switch action {
        case .heading, .checklist, .bullet, .number: return markLines(action, in: source, selection: selectedRange)
        case .bold, .italic, .wikilink:
            let (open, placeholder, close) = marks(action)
            if let token = token(action, in: body, around: selectedRange) {
                return unwrap(token, mark: (open as NSString).length, in: source, selection: selectedRange)
            }
            return wrap(open, around: source, selection: selectedRange, placeholder: placeholder, suffix: close)
        case .mention, .tag:
            let mark = action == .tag ? "#" : "@"
            let before = source.substring(to: location).last
            let insertion = before.map { $0.isWhitespace ? mark : " " + mark } ?? mark
            let next = source.replacingCharacters(in: NSRange(location: location, length: 0), with: insertion)
            let insertedLength = (insertion as NSString).length
            return Edit(text: next, selection: NSRange(location: location + insertedLength, length: 0))
        }
    }

    /// The styles the caret or the whole selection stands in.
    static func styles(in body: String, selection: NSRange) -> Set<Action> {
        let source = body as NSString
        let selection = clamped(selection, in: source)
        var on: Set<Action> = []
        let lines = Set(lines(in: source, selection: selection).map { lineMark(source, $0).action })
        if lines.count == 1, let line = lines.first ?? nil { on.insert(line) }
        for action in [Action.bold, .italic, .wikilink] where token(action, in: body, around: selection) != nil {
            on.insert(action)
        }
        return on
    }

    private static func clamped(_ selection: NSRange, in source: NSString) -> NSRange {
        let location = min(max(selection.location, 0), source.length)
        return NSRange(location: location, length: min(max(selection.length, 0), source.length - location))
    }

    private static func marks(_ action: Action) -> (open: String, placeholder: String, close: String) {
        switch action {
        case .bold: ("**", "text", "**")
        case .italic: ("*", "text", "*")
        default: ("[[", "link", "]]")
        }
    }

    private static func token(_ action: Action, in body: String, around selection: NSRange) -> NSRange? {
        let expression = switch action {
        case .bold: NoteMarkup.bold
        case .italic: NoteMarkup.italic
        default: NoteMarkup.wiki
        }
        return expression.matches(in: body, range: NSRange(location: 0, length: (body as NSString).length))
            .map(\.range)
            .first { $0.location <= selection.location && NSMaxRange(selection) <= NSMaxRange($0) }
    }

    private static func unwrap(_ token: NSRange, mark: Int, in source: NSString, selection: NSRange) -> Edit {
        let inner = source.substring(with: NSRange(location: token.location + mark, length: token.length - 2 * mark))
        let end = token.location + (inner as NSString).length
        func moved(_ at: Int) -> Int { at <= token.location ? at : min(max(at - mark, token.location), end) }
        let start = moved(selection.location)
        return Edit(
            text: source.replacingCharacters(in: token, with: inner),
            selection: NSRange(location: start, length: moved(NSMaxRange(selection)) - start)
        )
    }

    private static func wrap(
        _ marker: String,
        around source: NSString,
        selection: NSRange,
        placeholder: String,
        suffix: String
    ) -> Edit {
        let selected = selection.length > 0 ? source.substring(with: selection) : placeholder
        let needsTrailingSpace = selection.length == 0
            && selection.location < source.length
            && source.substring(from: selection.location).first.map { !$0.isWhitespace } == true
        let replacement = marker + selected + suffix + (needsTrailingSpace ? " " : "")
        let text = source.replacingCharacters(in: selection, with: replacement)
        let innerStart = selection.location + (marker as NSString).length
        let innerLength = (selected as NSString).length
        return Edit(text: text, selection: NSRange(location: innerStart, length: innerLength))
    }

    // swiftlint:disable:next force_try
    private static let lineStart = try! NSRegularExpression(pattern: #"^( *)(#{1,3} |[-*+] \[[ xX]\](?: |$)|[-*+] |[0-9]{1,9}\. )?"#)

    private static func lineMark(_ source: NSString, _ line: NSRange) -> (action: Action?, range: NSRange) {
        let words = source.substring(with: line)
        guard let found = lineStart.firstMatch(in: words, range: NSRange(location: 0, length: line.length)) else {
            return (nil, NSRange(location: line.location, length: 0))
        }
        let mark = found.range(at: 2)
        guard mark.length > 0 else { return (nil, NSRange(location: line.location + found.range(at: 1).length, length: 0)) }
        let text = (words as NSString).substring(with: mark)
        let action: Action = text.hasPrefix("#") ? .heading
            : text.contains("[") ? .checklist
            : text.first?.isNumber == true ? .number : .bullet
        return (action, NSRange(location: line.location + mark.location, length: mark.length))
    }

    /// Replace a single Return before the next keystroke can outrun the core's list continuation.
    static func listReturn(in body: String, range: NSRange, replacement: String) -> (range: NSRange, text: String)? {
        guard replacement == "\n", range.length == 0 else { return nil }
        let source = body as NSString
        guard range.location <= source.length else { return nil }
        let line = source.lineRange(for: range)
        let head = NSRange(location: line.location, length: range.location - line.location)
        let mark = lineMark(source, head)
        let next: String
        switch mark.action {
        case .checklist: next = String(source.substring(with: mark.range).prefix(2)) + "[ ] "
        case .bullet: next = source.substring(with: mark.range)
        case .number:
            guard let number = Int(source.substring(with: mark.range).dropLast(2)) else { return nil }
            next = prefix(.number, number + 1)
        default: return nil
        }
        let words = NSRange(location: NSMaxRange(mark.range), length: NSMaxRange(line) - NSMaxRange(mark.range))
        if source.substring(with: words).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return (head, "")
        }
        let indent = NSRange(location: line.location, length: mark.range.location - line.location)
        return (range, "\n" + source.substring(with: indent) + next)
    }

    private static func lines(in source: NSString, selection: NSRange) -> [NSRange] {
        var lines: [NSRange] = []
        var start = source.lineRange(for: NSRange(location: selection.location, length: 0)).location
        repeat {
            let line = source.lineRange(for: NSRange(location: start, length: 0))
            lines.append(line)
            start = NSMaxRange(line)
        } while start < NSMaxRange(selection)
        return lines
    }

    /// Puts one mark on every line of the selection in place of the one each had, or takes it off
    /// when every line has it.
    private static func markLines(_ action: Action, in source: NSString, selection: NSRange) -> Edit {
        let lines = lines(in: source, selection: selection)
        let marks = lines.map { lineMark(source, $0) }
        let off = action != .checklist && marks.allSatisfy { $0.action == action }
        var number = 0
        if action == .number, let first = lines.first, first.location > 0 {
            let above = source.lineRange(for: NSRange(location: first.location - 1, length: 0))
            let mark = lineMark(source, above)
            if mark.action == .number { number = Int(source.substring(with: mark.range).dropLast(2)) ?? 0 }
        }
        var text = source as String
        var start = selection.location
        var end = NSMaxRange(selection)
        var grown = 0
        for mark in marks {
            number += 1
            if !off, mark.action == action, action != .number { continue }
            let next = off ? "" : prefix(action, number)
            let length = (next as NSString).length
            text = (text as NSString).replacingCharacters(
                in: NSRange(location: mark.range.location + grown, length: mark.range.length), with: next
            )
            func moved(_ at: Int, _ original: Int) -> Int {
                if original >= NSMaxRange(mark.range) { return at + length - mark.range.length }
                return original > mark.range.location ? mark.range.location + grown + length : at
            }
            start = moved(start, selection.location)
            end = moved(end, NSMaxRange(selection))
            grown += length - mark.range.length
        }
        return Edit(text: text, selection: NSRange(location: start, length: end - start))
    }

    private static func prefix(_ action: Action, _ number: Int) -> String {
        switch action {
        case .heading: "# "
        case .checklist: "- [ ] "
        case .number: "\(number). "
        default: "- "
        }
    }
}

extension NSAttributedString.Key {
    static let centraidChipFill = NSAttributedString.Key("centraid.chipFill")
    static let centraidChipGlyph = NSAttributedString.Key("centraid.chipGlyph")
    static let centraidChipTail = NSAttributedString.Key("centraid.chipTail")
}

/// A chip in a note's words. Its ground barely shows on a light page, so the full stop after it
/// stands close: the room beside the words would read as a gap.
enum NoteChipGlyph {
    static let size: CGFloat = 16
    static let room: CGFloat = 20
    static let pad: CGFloat = 4
    static let tightPad: CGFloat = 1
    static let closers = Set(".,;:!?)")
}

/// Draws the rounded pill behind each run carrying `centraidChipFill`, as the boards draw a mention.
final class NoteChipLayoutManager: NSLayoutManager {
    override func drawBackground(forGlyphRange glyphsToShow: NSRange, at origin: CGPoint) {
        super.drawBackground(forGlyphRange: glyphsToShow, at: origin)
        guard let storage = textStorage else { return }
        let characters = characterRange(forGlyphRange: glyphsToShow, actualGlyphRange: nil)
        storage.enumerateAttribute(.centraidChipFill, in: characters) { value, range, _ in
            guard let fill = value as? UIColor else { return }
            let glyphs = glyphRange(forCharacterRange: range, actualCharacterRange: nil)
            guard let container = textContainer(forGlyphAt: glyphs.location, effectiveRange: nil) else { return }
            let glyph = storage.attribute(.centraidChipGlyph, at: range.location, effectiveRange: nil) as? UIImage
            let tail = storage.attribute(.centraidChipTail, at: range.location, effectiveRange: nil) as? CGFloat ?? NoteChipGlyph.pad
            var first = true
            enumerateEnclosingRects(
                forGlyphRange: glyphs,
                withinSelectedGlyphRange: NSRange(location: NSNotFound, length: 0),
                in: container
            ) { rect, _ in
                var pill = rect.offsetBy(dx: origin.x, dy: origin.y).insetBy(dx: 0, dy: -1)
                pill.origin.x -= NoteChipGlyph.pad
                pill.size.width += NoteChipGlyph.pad + tail
                let lead = first && glyph != nil
                if lead {
                    pill.origin.x -= NoteChipGlyph.room
                    pill.size.width += NoteChipGlyph.room
                }
                first = false
                fill.setFill()
                UIBezierPath(roundedRect: pill, cornerRadius: min(10, pill.height / 2)).fill()
                if lead, let glyph {
                    glyph.draw(in: CGRect(
                        x: pill.minX + NoteChipGlyph.pad,
                        y: pill.midY - NoteChipGlyph.size / 2,
                        width: NoteChipGlyph.size,
                        height: NoteChipGlyph.size
                    ))
                }
            }
        }
    }
}

enum NoteChecklistMetrics {
    static let circle: CGFloat = 18
    static let gap: CGFloat = 10
    static let indent: CGFloat = circle + gap
    static let stackGap: CGFloat = 4
    static let separator: CGFloat = 6

    static func rowHeight(_ lineHeight: CGFloat) -> CGFloat {
        max(lineHeight, CentraidGeometry.targetMinFine - stackGap)
    }

    static func rowPad(_ lineHeight: CGFloat) -> CGFloat {
        (rowHeight(lineHeight) - lineHeight) / 2
    }

    /// Keep the full hit area unless the next item or the start of the text is closer.
    static func hitFrame(at index: Int, centers: [CGFloat]) -> CGRect {
        let side = CentraidGeometry.targetMinCoarse
        let center = centers[index]
        let top = center - side / 2
        let bottom = center + side / 2
        let start = index == 0 ? top : max(top, (centers[index - 1] + center) / 2)
        let end = index == centers.count - 1 ? bottom : min(bottom, (center + centers[index + 1]) / 2)
        return CGRect(x: indent - side, y: start, width: side, height: end - start)
    }
}

/// How far a list's mark stands before its words, the same while reading and while writing.
enum NoteListMetrics {
    static let gap: CGFloat = 8
    static let step: CGFloat = 20
}

struct NoteChipStyle: Equatable {
    let kind: Centraid_Core_V1_RoomRichSpanKind
    let hueKey: String

    static func map(_ lines: [Centraid_Core_V1_RoomRichLine]) -> [String: NoteChipStyle] {
        var styles: [String: NoteChipStyle] = [:]
        for span in lines.flatMap(\.spans) {
            switch span.kind {
            case .link, .mention, .missing, .trashed:
                styles[span.text] = NoteChipStyle(kind: span.kind, hueKey: span.hueKey)
            default:
                break
            }
        }
        return styles
    }
}

@MainActor
struct NoteBodyTextEditor: UIViewRepresentable {
    let text: String
    let selection: NSRange
    let onEdit: (String, NSRange) -> Void
    let onSelect: (NSRange) -> Void
    @Binding var isFocused: Bool
    let accessibilityID: String
    @Binding var caret: CGRect?
    var chipStyles: [String: NoteChipStyle] = [:]
    var places: ProsePlaces?
    var continuesLists = true

    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var typeSize

    private var rowType: CentraidResolvedType { Theme.resolve("kitRow", scheme, typeSize) }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeUIView(context: Context) -> UITextView {
        let storage = NSTextStorage()
        let layoutManager = NoteChipLayoutManager()
        storage.addLayoutManager(layoutManager)
        let container = NSTextContainer(size: .zero)
        container.widthTracksTextView = true
        layoutManager.addTextContainer(container)
        let view = UITextView(frame: .zero, textContainer: container)
        view.backgroundColor = .clear
        view.isScrollEnabled = false
        view.textContainerInset = .zero
        view.textContainer.lineFragmentPadding = 0
        view.adjustsFontForContentSizeCategory = true
        view.accessibilityIdentifier = accessibilityID
        view.clipsToBounds = false
        applyStyle(to: view)
        view.text = text
        view.selectedRange = selection
        view.delegate = context.coordinator
        return view
    }

    func updateUIView(_ view: UITextView, context: Context) {
        context.coordinator.parent = self
        context.coordinator.updating = true
        defer { context.coordinator.updating = false }
        applyStyle(to: view)
        if view.text != text { view.text = text }
        let length = (text as NSString).length
        let safeSelection = NSRange(
            location: min(selection.location, length),
            length: min(selection.length, max(length - min(selection.location, length), 0))
        )
        if view.selectedRange != safeSelection { view.selectedRange = safeSelection }
        applyMention(to: view, coordinator: context.coordinator)
        context.coordinator.settleFocus(view)
        context.coordinator.publishCaret(view)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: UITextView, context: Context) -> CGSize? {
        let width = proposal.width ?? 300
        let size = uiView.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude))
        return CGSize(width: width, height: max(220, size.height))
    }

    private func applyMention(to view: UITextView, coordinator: Coordinator) {
        let storage = view.textStorage
        let whole = NSRange(location: 0, length: storage.length)
        let ink = UIColor(named: "CentraidTextInk") ?? .label
        let metaInk = UIColor(Surface.meta)
        let mentionInk = UIColor(AppAccent("people").text)
        let size = view.font?.pointSize ?? CentraidScale.rowSize
        let plan = NoteMarkup.plan(for: storage.string, caret: view.selectedRange)
        let face: (Int) -> UIFont? = { weight in
            centraidTypeFaces["sans"]?[weight].flatMap { UIFont(name: $0, size: size) }
        }
        let clip: (NSRange) -> NSRange = { NSIntersectionRange($0, whole) }
        storage.beginEditing()
        storage.setAttributes([:], range: whole)
        storage.addAttribute(.foregroundColor, value: ink, range: whole)
        if let font = view.font { storage.addAttribute(.font, value: font, range: whole) }
        let lineHeight = rowType.lineHeight
        let ordinary = NoteBodyTextEditor.ordinaryParagraphStyle(lineHeight: lineHeight)
        storage.addAttribute(.paragraphStyle, value: ordinary, range: whole)
        let separator = NoteBodyTextEditor.separatorParagraphStyle()
        let source = storage.string as NSString
        var cursor = 0
        while cursor < source.length {
            let line = source.paragraphRange(for: NSRange(location: cursor, length: 0))
            let body = source.substring(with: line).trimmingCharacters(in: .newlines)
            let holdsCaret = view.selectedRange.length == 0 && view.selectedRange.location == line.location
            if body.isEmpty, line.length > 0, !holdsCaret {
                storage.addAttribute(.paragraphStyle, value: separator, range: line)
            }
            cursor = NSMaxRange(line)
        }
        for range in plan.chips.map(clip) where range.length > 0 {
            let spoken = storage.string as NSString
            var title = spoken.substring(with: range)
            if title.hasPrefix("[["), title.hasSuffix("]]") { title = String(title.dropFirst(2).dropLast(2)) }
            let pill = chipColors(for: chipStyles[title], default: mentionInk)
            storage.addAttribute(.foregroundColor, value: pill.text, range: range)
            if let font = face(600) { storage.addAttribute(.font, value: font, range: range) }
            let bracketed = spoken.substring(with: range).hasPrefix("[[") && range.length > 4
            let prefixHidden = bracketed && plan.hidden.contains {
                NSIntersectionRange($0, NSRange(location: range.location, length: 2)).length == 2
            }
            let kernAt: (Int, CGFloat) -> Void = { index, width in
                guard index >= 0, index < whole.length else { return }
                storage.addAttribute(.kern, value: width, range: NSRange(location: index, length: 1))
            }
            let tail = NSMaxRange(range) < whole.length
                && spoken.substring(with: NSRange(location: NSMaxRange(range), length: 1)).first.map(NoteChipGlyph.closers.contains) == true
                ? NoteChipGlyph.tightPad : NoteChipGlyph.pad
            storage.addAttribute(.centraidChipTail, value: tail, range: range)
            kernAt(NSMaxRange(range) - 1, tail)
            let style = chipStyles[title]
            let glyphKey = style.flatMap { $0.kind == .mention ? "User" : CentraidCatalog.byID[$0.hueKey]?.iconKey }
            if prefixHidden, style?.kind != .missing, style?.kind != .trashed, let glyphKey,
               let image = chipGlyphImage(glyphKey, tint: pill.text) {
                let inner = NSRange(location: range.location + 2, length: range.length - 4)
                storage.addAttribute(.centraidChipFill, value: pill.fill, range: inner)
                storage.addAttribute(.centraidChipGlyph, value: image, range: inner)
                kernAt(range.location + 1, NoteChipGlyph.pad + NoteChipGlyph.room)
            } else {
                storage.addAttribute(.centraidChipFill, value: pill.fill, range: range)
                if range.location > 0, spoken.character(at: range.location - 1) == 0x20 {
                    kernAt(range.location - 1, NoteChipGlyph.pad)
                }
            }
        }
        for range in plan.bold.map(clip) {
            if let font = face(600) { storage.addAttribute(.font, value: font, range: range) }
        }
        for range in plan.italic.map(clip) {
            let base = (storage.attribute(.font, at: range.location, effectiveRange: nil) as? UIFont) ?? view.font
            if let base, let slanted = base.fontDescriptor.withSymbolicTraits(.traitItalic) {
                storage.addAttribute(.font, value: UIFont(descriptor: slanted, size: size), range: range)
            }
        }
        for range in plan.code.map(clip) {
            storage.addAttribute(.font, value: UIFont.monospacedSystemFont(ofSize: size * 0.92, weight: .regular), range: range)
        }
        for line in plan.headings.map(clip) {
            if let font = face(600).map({ UIFont(descriptor: $0.fontDescriptor, size: size * 1.25) }) {
                storage.addAttribute(.font, value: font, range: line)
            }
        }
        if let font = view.font {
            let width: (String) -> CGFloat = { ($0 as NSString).size(withAttributes: [.font: font]).width }
            let space = width(" ")
            for item in plan.lists {
                let marker = source.substring(with: item.marker)
                let drawn = width(marker == "-" || marker == "*" ? "•" : marker)
                let lead = CGFloat(item.indent.length / 2) * NoteListMetrics.step
                let style = NSMutableParagraphStyle()
                style.setParagraphStyle(ordinary)
                style.firstLineHeadIndent = max(0, lead - CGFloat(item.indent.length) * space)
                style.headIndent = lead + drawn + NoteListMetrics.gap
                storage.addAttribute(.paragraphStyle, value: style, range: clip(item.line))
                storage.addAttribute(.foregroundColor, value: metaInk, range: clip(item.marker))
                storage.addAttribute(
                    .kern, value: drawn + NoteListMetrics.gap - width(marker) - space,
                    range: clip(NSRange(location: NSMaxRange(item.marker), length: 1))
                )
            }
        }
        for check in plan.checks {
            let style = Self.checklistParagraphStyle(lineHeight: lineHeight)
            storage.addAttribute(.paragraphStyle, value: style, range: clip(check.line))
            if check.checked {
                let rest = NSRange(location: NSMaxRange(check.prefix), length: max(NSMaxRange(check.line) - NSMaxRange(check.prefix), 0))
                storage.addAttribute(.foregroundColor, value: metaInk, range: clip(rest))
                storage.addAttribute(.strikethroughStyle, value: NSUnderlineStyle.single.rawValue, range: clip(rest))
                storage.addAttribute(.strikethroughColor, value: metaInk, range: clip(rest))
            }
        }
        let tiny = UIFont.systemFont(ofSize: 0.01)
        for range in plan.hidden.map(clip) where range.length > 0 {
            storage.addAttributes([.font: tiny, .foregroundColor: UIColor.clear, .backgroundColor: UIColor.clear], range: range)
            storage.removeAttribute(.centraidChipFill, range: range)
        }
        storage.endEditing()
        view.typingAttributes[.foregroundColor] = ink
        if let font = view.font { view.typingAttributes[.font] = font }
        coordinator.placeBoxes(plan.checks, in: view, lineHeight: lineHeight)
    }

    static func ordinaryParagraphStyle(lineHeight: CGFloat) -> NSParagraphStyle {
        let style = NSMutableParagraphStyle()
        style.minimumLineHeight = lineHeight
        style.paragraphSpacing = NoteChecklistMetrics.stackGap
        return style
    }

    static func separatorParagraphStyle() -> NSParagraphStyle {
        let style = NSMutableParagraphStyle()
        style.minimumLineHeight = NoteChecklistMetrics.separator
        style.maximumLineHeight = NoteChecklistMetrics.separator
        style.paragraphSpacing = NoteChecklistMetrics.stackGap
        return style
    }

    static func checklistParagraphStyle(lineHeight: CGFloat) -> NSParagraphStyle {
        let style = NSMutableParagraphStyle()
        style.firstLineHeadIndent = NoteChecklistMetrics.indent
        style.headIndent = NoteChecklistMetrics.indent
        style.minimumLineHeight = lineHeight
        style.paragraphSpacingBefore = NoteChecklistMetrics.rowPad(lineHeight)
        style.paragraphSpacing = NoteChecklistMetrics.rowPad(lineHeight) + NoteChecklistMetrics.stackGap
        return style
    }

    private func chipGlyphImage(_ key: String, tint: UIColor) -> UIImage? {
        let renderer = ImageRenderer(content: CentraidIconView(iconKey: key, tint: Color(tint), size: NoteChipGlyph.size))
        renderer.scale = UITraitCollection.current.displayScale
        return renderer.uiImage
    }

    private func chipColors(for style: NoteChipStyle?, default mention: UIColor) -> (text: UIColor, fill: UIColor) {
        let mentionFill = AppAccent("people").tint.map { UIColor($0) } ?? UIColor(Surface.fill)
        guard let style else { return (mention, mentionFill) }
        switch style.kind {
        case .missing:
            return (UIColor(StateColor.red.text), UIColor(StateColor.red.tint))
        case .trashed:
            return (UIColor(Surface.meta), UIColor(Surface.fill))
        default:
            guard !style.hueKey.isEmpty else { return (UIColor(Surface.ink), UIColor(Surface.fill)) }
            let accent = AppAccent(style.hueKey)
            return (UIColor(accent.text), accent.tint.map { UIColor($0) } ?? UIColor(Surface.fill))
        }
    }

    private func applyStyle(to view: UITextView) {
        view.font = rowType.font
        view.textColor = UIColor(named: "CentraidTextInk") ?? .label
        view.accessibilityIdentifier = accessibilityID
    }

    final class Coordinator: NSObject, UITextViewDelegate {
        var parent: NoteBodyTextEditor
        /// The page is writing to the view: its own changes are not the member's.
        var updating = false
        private var focusAsked = false
        private var scrollObservation: NSKeyValueObservation?

        private var boxes: [UIHostingController<NoteEditCheck>] = []

        init(_ parent: NoteBodyTextEditor) { self.parent = parent }

        func placeBoxes(_ checks: [NoteMarkupPlan.Check], in view: UITextView, lineHeight: CGFloat) {
            let layout = view.layoutManager
            layout.ensureLayout(for: view.textContainer)
            let centers = checks.map { check in
                let glyph = layout.glyphIndexForCharacter(at: check.line.location)
                let rect = layout.lineFragmentUsedRect(forGlyphAt: glyph, effectiveRange: nil)
                return rect.minY + lineHeight / 2 + view.textContainerInset.top
            }
            while boxes.count < checks.count {
                let host = UIHostingController(rootView: NoteEditCheck(done: false, label: "", identifier: "", action: {}))
                host.view.backgroundColor = .clear
                view.addSubview(host.view)
                boxes.append(host)
            }
            for (index, host) in boxes.enumerated() {
                guard index < checks.count else { host.view.isHidden = true; continue }
                let check = checks[index]
                let frame = NoteChecklistMetrics.hitFrame(at: index, centers: centers)
                host.view.isHidden = false
                host.view.frame = frame
                let at = check.prefix.location
                host.rootView = NoteEditCheck(
                    done: check.checked,
                    label: KitWords.DONE,
                    identifier: "note-check/\(check.line.location)",
                    markOffset: CGSize(width: NoteChecklistMetrics.circle / 2 - frame.midX, height: centers[index] - frame.midY),
                    action: { [weak self, weak view] in
                        guard let self, let view, let next = NoteMarkup.toggled(view.text ?? "", prefixAt: at) else { return }
                        let selection = view.selectedRange
                        view.text = next
                        view.selectedRange = selection
                        self.parent.onEdit(next, selection)
                    }
                )
            }
        }

        /// Taking or leaving the keyboard changes SwiftUI state, and inside an update that starts the
        /// update again without end, so it waits for the next turn of the run loop.
        func settleFocus(_ view: UITextView) {
            guard !focusAsked, view.isFirstResponder != parent.isFocused else { return }
            focusAsked = true
            DispatchQueue.main.async { [weak self, weak view] in
                guard let self else { return }
                focusAsked = false
                guard let view, view.isFirstResponder != parent.isFocused else { return }
                guard parent.isFocused else {
                    view.resignFirstResponder()
                    return
                }
                if let tap = parent.places?.tap {
                    parent.places?.tap = nil
                    place(tap, in: view)
                }
                view.becomeFirstResponder()
            }
        }

        private func place(_ tap: ProseTap, in view: UITextView) {
            view.layoutIfNeeded()
            let text = view.text as NSString
            guard let line = NoteCaret.line(tap.line, in: text) else { return }
            let lead = text.range(of: tap.words, options: [], range: line)
            let start = lead.length > 0 ? lead.location : line.location
            guard let from = view.position(from: view.beginningOfDocument, offset: start),
                  let to = view.position(from: view.beginningOfDocument, offset: NSMaxRange(line)),
                  let words = view.textRange(from: from, to: to) else { return }
            let first = view.caretRect(for: from)
            let point = CGPoint(x: first.minX + tap.point.x, y: first.minY + tap.point.y)
            guard let position = view.closestPosition(to: point, within: words) else { return }
            view.selectedRange = NSRange(location: view.offset(from: view.beginningOfDocument, to: position), length: 0)
            guard let page = Self.page(of: view) else { return }
            let moved = view.convert(view.caretRect(for: from), to: nil).minY - tap.top
            let least = -page.adjustedContentInset.top
            let most = max(least, page.contentSize.height + page.adjustedContentInset.bottom - page.bounds.height)
            page.contentOffset.y = min(max(page.contentOffset.y + moved, least), most)
        }

        private static func page(of textView: UITextView) -> UIScrollView? {
            var ancestor = textView.superview
            while let candidate = ancestor, !(candidate is UIScrollView) { ancestor = candidate.superview }
            return ancestor as? UIScrollView
        }

        static func revealCaret(in textView: UITextView) {
            DispatchQueue.main.async { [weak textView] in
                guard let textView, textView.isFirstResponder,
                      let end = textView.selectedTextRange?.end,
                      let scrollView = page(of: textView) else { return }
                let caret = textView.caretRect(for: end)
                let rect = textView.convert(caret, to: scrollView).insetBy(dx: 0, dy: -12)
                scrollView.scrollRectToVisible(rect, animated: false)
            }
        }

        func textView(_ view: UITextView, shouldChangeTextIn range: NSRange, replacementText text: String) -> Bool {
            guard !updating, parent.continuesLists, text == "\n", view.markedTextRange == nil,
                  view.undoManager?.isUndoing != true, view.undoManager?.isRedoing != true,
                  let change = NoteMarkdownFormat.listReturn(in: view.text, range: range, replacement: text),
                  let start = view.position(from: view.beginningOfDocument, offset: change.range.location),
                  let end = view.position(from: start, offset: change.range.length),
                  let target = view.textRange(from: start, to: end) else { return true }
            // A single UIKit edit keeps the Return and its marker together in keyboard Undo.
            updating = true
            view.replace(target, withText: change.text)
            view.selectedRange = NSRange(location: change.range.location + change.text.utf16.count, length: 0)
            updating = false
            textViewDidChange(view)
            return false
        }

        func textViewDidChange(_ textView: UITextView) {
            guard !updating else { return }
            parent.onEdit(textView.text ?? "", textView.selectedRange)
            Self.revealCaret(in: textView)
            publishCaret(textView)
        }

        func textViewDidChangeSelection(_ textView: UITextView) {
            guard !updating else { return }
            parent.onSelect(textView.selectedRange)
            Self.revealCaret(in: textView)
            publishCaret(textView)
        }

        func textViewDidBeginEditing(_ textView: UITextView) {
            parent.isFocused = true
            observeScroll(of: textView)
            publishCaret(textView)
        }

        func textViewDidEndEditing(_ textView: UITextView) { parent.isFocused = false }

        func publishCaret(_ textView: UITextView) {
            guard textView.window != nil, let end = textView.selectedTextRange?.end else { return }
            let rect = textView.convert(textView.caretRect(for: end), to: nil)
            guard parent.caret != rect else { return }
            DispatchQueue.main.async { [weak self] in self?.parent.caret = rect }
        }

        private func observeScroll(of textView: UITextView) {
            guard scrollObservation == nil, let scrollView = Self.page(of: textView) else { return }
            scrollObservation = scrollView.observe(\.contentOffset, options: []) { [weak self, weak textView] _, _ in
                guard let self, let textView else { return }
                self.publishCaret(textView)
            }
        }
    }
}

extension Centraid_Core_V1_RoomNoteEditor {
    func showsSuggestions(bodyFocused: Bool) -> Bool {
        bodyFocused && !readOnly && hasSuggest && (!suggest.candidates.isEmpty || !suggest.unavailable.isEmpty)
    }

    func autosaveWordsInBar(reflowed: Bool) -> String? {
        guard hasAutosave, !readOnly, !reflowed, !autosave.refused, autosave.reloadLabel.isEmpty,
              !autosave.label.isEmpty else { return nil }
        return autosave.label
    }
}

struct NoteEditorCanvasView: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let editor: Centraid_Core_V1_RoomNoteEditor
    let onTap: (String) -> Void
    let onCanvas: (Centraid_Core_V1_RoomCanvasEvent) -> Void
    let callbacks: RoomCallbacks?

    private enum Field: Hashable {
        case title
        case body
    }

    @State private var localTitle: String
    @State private var localBody: String
    @State private var bodySelection: NSRange
    @State private var sync: NoteEditorSync
    @State private var lastTrigger: NoteTriggerDetector.Match?
    @State private var caretRect: CGRect?
    @FocusState private var focusedField: Field?
    @State private var bodyEditing = false
    @State private var keyboardUp = false
    @State private var places = ProsePlaces()
    @Environment(\.colorScheme) private var colorScheme

    init(
        editor: Centraid_Core_V1_RoomNoteEditor,
        onTap: @escaping (String) -> Void,
        onCanvas: @escaping (Centraid_Core_V1_RoomCanvasEvent) -> Void,
        callbacks: RoomCallbacks? = nil
    ) {
        self.editor = editor
        self.onTap = onTap
        self.onCanvas = onCanvas
        self.callbacks = callbacks
        _localTitle = State(initialValue: editor.title)
        _localBody = State(initialValue: editor.body)
        let end = editor.body.utf16.count
        _bodySelection = State(initialValue: NSRange(location: editor.hasCaret ? min(Int(editor.caret), end) : end, length: 0))
        _sync = State(initialValue: NoteEditorSync(editor))
    }

    private var mentionListOpen: Bool {
        editor.showsSuggestions(bodyFocused: bodyEditing)
    }

    private static let formattingBarHeight: CGFloat = 56

    @ViewBuilder
    private var suggestionOverlay: some View {
        if mentionListOpen, let caret = caretRect {
            GeometryReader { geo in
                let frame = geo.frame(in: .global)
                let list = KitSuggestionList(suggest: editor.suggest, onTap: onTap)
                let below = caret.maxY - frame.minY + 6
                let room = geo.size.height - Self.formattingBarHeight
                let y = below + list.height <= room ? below : max(caret.minY - frame.minY - 6 - list.height, 0)
                list
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .readableColumn()
                    .offset(y: y)
            }
        }
    }

    private var missingShown: Bool {
        editor.hasMissingAction && !editor.missingLabel.isEmpty && NoteMissingLink.shown(
            start: Int(editor.missingStart), end: Int(editor.missingEnd),
            caret: bodySelection.location, mentionOpen: mentionListOpen
        )
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if !contextChips.isEmpty {
                    KitWrapLayout(spacing: 8, lineSpacing: 8) {
                        ForEach(Array(contextChips.enumerated()), id: \.offset) { _, chip in
                            RoomChipView(chip: chip, onTap: onTap)
                                .environment(\.appAccent, AppAccent("locker"))
                        }
                    }
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                }

                if editor.hasAutosave, editor.autosaveWordsInBar(reflowed: typeSize >= Theme.reflowSize) == nil {
                    autosaveStrip(editor.autosave)
                }

                if editor.readOnly {
                    readOnlyContent
                } else {
                    editableContent
                }

                if !editor.assets.isEmpty {
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(Array(editor.assets.enumerated()), id: \.offset) { _, asset in
                            RoomMediaBlock(media: asset, onTap: onTap)
                        }
                    }
                    .padding(.top, 8)
                }
            }
            .padding(.vertical, 12)
            .readableColumn()
            .keepsPlace()
        }
        .modifier(OptionalIdentifier(identifier: editor.selectorID))
        .pageFades()
        .scrollDismissesKeyboard(.interactively)
        .onTapGesture(coordinateSpace: .global) { point in
            if !editor.readOnly, point.y > places.frame.maxY { write(at: (localBody as NSString).length) }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if !editor.readOnly {
                VStack(spacing: 0) {
                    if missingShown {
                        missingBar
                    }
                    formattingBar
                }
                .readableColumn()
                .pageToolbar()
            }
        }
        .overlay(alignment: .topLeading) { suggestionOverlay }
        .onAppear {
            if editor.focused && !editor.readOnly {
                bodyEditing = true
            }
        }
        .onChange(of: bodySelection) { _, _ in
            emitTriggerIfNeeded(afterEdit: false)
        }
        .onChange(of: editor) { _, _ in takeFromCore() }
        .onChange(of: writing) { _, _ in takeFromCore() }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in keyboardUp = true }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in keyboardUp = false }
    }

    private var readOnlyContent: some View {
        VStack(alignment: .leading, spacing: 12) {
            if !localTitle.isEmpty && !editor.bodyOnly {
                Text(localTitle)
                    .kitType(.hero)
                    .foregroundStyle(Surface.ink)
                    .textSelection(.enabled)
                    .accessibilityAddTraits(.isHeader)
            }
            tagChipsView(titleGap: 12)
            if !editor.rich.isEmpty {
                KitRichText(lines: editor.rich, onTap: onTap)
            } else if !localBody.isEmpty {
                Text(localBody)
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, CentraidGeometry.pageMargin)
    }

    private var contextChips: [Centraid_Core_V1_RoomChip] { editor.chips }

    @ViewBuilder
    private var bylineView: some View {
        if !editor.byline.isEmpty {
            HStack(spacing: 4) {
                if editor.starred {
                    CentraidIconView(iconKey: "Star", tint: AppAccent("notes").text, size: 14, grows: true)
                }
                Text(editor.byline).kitType(.meta).foregroundStyle(Surface.meta)
                Spacer(minLength: 0)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("note-byline")
        }
    }

    @ViewBuilder
    private func tagChipsView(titleGap: CGFloat) -> some View {
        bylineView
            .padding(.top, editor.byline.isEmpty ? 0 : 4 - titleGap)
        if let callbacks {
            if editor.hasTags {
                RoomTagsBlock(tags: editor.tags, callbacks: callbacks, inset: false)
                    .accessibilityIdentifier("note-editor-tags")
            }
            ForEach(Array(editor.details.enumerated()), id: \.offset) { _, block in
                RoomBlockView(block: block, callbacks: callbacks)
                    .padding(.horizontal, -CentraidGeometry.pageMargin)
            }
        }
    }

    private var editableContent: some View {
        VStack(alignment: .leading, spacing: 10) {
            if !editor.bodyOnly {
                TextField(
                    "", text: titleText,
                    prompt: Text(KitWords.NOTE_EDITOR_TITLE).foregroundStyle(Surface.meta), axis: .vertical
                )
                    .focused($focusedField, equals: .title)
                    .kitType(.hero)
                    .foregroundStyle(Surface.ink)
                    .submitLabel(.next)
                    .onSubmit { write(at: 0) }
                    .onChange(of: localTitle) { title, typed in
                        guard typed.contains(where: \.isNewline) else { return }
                        localTitle = NoteTitle.asksForTheText(typed, after: title) ? title : NoteTitle.oneParagraph(typed)
                    }
                    .accessibilityLabel(KitWords.NOTE_EDITOR_TITLE)
                    .accessibilityIdentifier("\(editor.selectorID)-title")
            }

            tagChipsView(titleGap: 10)
            if !bodyEditing && !localBody.isEmpty && !editor.rich.isEmpty && localBody == editor.body {
                KitRichText(lines: editor.rich, places: places, onTap: onTap)
                    .frame(maxWidth: .infinity, minHeight: 220, alignment: .topLeading)
                    .modifier(KitEditProse(
                        lines: editor.rich,
                        label: editor.bodyOnly ? KitWords.DOC_EDITOR_BODY : KitWords.NOTE_EDITOR_BODY,
                        places: places
                    ) { tap in
                        places.tap = tap
                        write(at: (localBody as NSString).length)
                    })
                    .accessibilityIdentifier("\(editor.selectorID)-rendered")
            } else {
                NoteBodyTextEditor(
                    text: localBody,
                    selection: bodySelection,
                    onEdit: { writeBody($0, selection: $1) },
                    onSelect: { bodySelection = $0 },
                    isFocused: $bodyEditing,
                    accessibilityID: "\(editor.selectorID)-body",
                    caret: $caretRect,
                    chipStyles: NoteChipStyle.map(editor.rich),
                    places: places,
                    continuesLists: !editor.bodyOnly
                )
                    .frame(maxWidth: .infinity, minHeight: 220, alignment: .topLeading)
                    .overlay(alignment: .topLeading) {
                        if localBody.isEmpty {
                            Text(KitWords.NOTE_EDITOR_BODY_HINT)
                                .kitType(.row)
                                .foregroundStyle(Surface.meta)
                                .allowsHitTesting(false)
                                .accessibilityHidden(true)
                        }
                    }
                    .accessibilityLabel(editor.bodyOnly ? KitWords.DOC_EDITOR_BODY : KitWords.NOTE_EDITOR_BODY)
            }
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { places.frame = $0 }
        .padding(.horizontal, CentraidGeometry.pageMargin)
    }

    private var titleText: Binding<String> {
        Binding(get: { localTitle }, set: { typed in
            let next = NoteTitle.asksForTheText(typed, after: localTitle)
            localTitle = typed
            if next { write(at: 0) } else { sendEdit() }
        })
    }

    private func write(at place: Int) {
        bodySelection = NSRange(location: place, length: 0)
        bodyEditing = true
    }

    @ViewBuilder
    private func autosaveStrip(_ autosave: Centraid_Core_V1_RoomAutosave) -> some View {
        if !autosave.label.isEmpty || !autosave.reloadLabel.isEmpty {
            HStack(spacing: 8) {
                if !autosave.label.isEmpty {
                    Text(autosave.label)
                        .kitType(.meta)
                        .foregroundStyle(autosave.refused ? StateColor.red.text : Surface.meta)
                        .accessibilityIdentifier("note-autosave-status")
                }
                Spacer(minLength: 0)
                if !autosave.reloadLabel.isEmpty, !autosave.reloadSelectorID.isEmpty {
                    KitLink(
                        label: autosave.reloadLabel,
                        dense: true,
                        identifier: autosave.reloadSelectorID,
                        action: {
                            focusedField = nil
                            bodyEditing = false
                            onTap(autosave.reloadSelectorID)
                        }
                    )
                }
            }
            .padding(.horizontal, CentraidGeometry.pageMargin)
        }
    }

    private var missingBar: some View {
        HStack(spacing: 10) {
            CentraidIconView(iconKey: "Info", tint: Surface.meta, size: 16)
            Text(editor.missingLabel)
                .kitType(.row)
                .foregroundStyle(Surface.ink)
                .lineLimit(1)
            Spacer(minLength: 8)
            Button { onTap(editor.missingAction.selectorID) } label: {
                Text(editor.missingAction.label)
                    .kitType(.key)
                    .foregroundStyle(Surface.ink)
                    .frame(minHeight: CentraidGeometry.targetMinCoarse)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier(editor.missingAction.selectorID)
        }
        .padding(.horizontal, 16)
        .background(Surface.card, in: Capsule())
        .overlay(Capsule().strokeBorder(Surface.border, lineWidth: 1))
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 6)
        .accessibilityElement(children: .contain)
    }

    private var formattingBar: some View {
        KitKeyboardToolbar(actions: Array(editor.toolbar), hideIdentifier: "note-format-hide", hides: keyboardUp) { action in
            let kind = action.selectorID.split(separator: "/").last.map(String.init) ?? ""
            if kind == "style" {
                Menu {
                    let on = NoteMarkdownFormat.styles(in: localBody, selection: bodySelection)
                    styleItem(.heading, "Heading", KitWords.NOTE_FORMAT_HEADING, on)
                    styleItem(.bold, "Bold", KitWords.NOTE_FORMAT_BOLD, on)
                    styleItem(.italic, "Italic", KitWords.NOTE_FORMAT_ITALIC, on)
                    styleItem(.bullet, "ListDots", KitWords.NOTE_FORMAT_BULLET_LIST, on)
                    styleItem(.number, "ListNumbers", KitWords.NOTE_FORMAT_NUMBER_LIST, on)
                    styleItem(.wikilink, "Link", KitWords.NOTE_FORMAT_LINK, on)
                } label: {
                    NoteStyleKeyGlyph()
                }
                .menuOrder(.fixed)
                .accessibilityLabel(action.label)
                .accessibilityIdentifier("note-format-style")
            } else if let format = NoteMarkdownFormat.Action(rawValue: kind) {
                KitKeyboardKey(iconKey: action.icon, label: action.label, identifier: "note-format-\(format.rawValue)") {
                    applyFormat(format)
                }
            }
        }
    }

    private func styleItem(
        _ action: NoteMarkdownFormat.Action, _ icon: String, _ label: String, _ on: Set<NoteMarkdownFormat.Action>
    ) -> some View {
        Toggle(isOn: Binding(get: { on.contains(action) }, set: { _ in applyFormat(action) })) {
            if let image = RoomMenuContent.menuIcon(icon) {
                Label { Text(label) } icon: {
                    Image(uiImage: image.withTintColor(UIColor(Surface.ink), renderingMode: .alwaysOriginal))
                }
            } else {
                Text(label)
            }
        }
        .accessibilityIdentifier("note-format-\(action.rawValue)")
    }

    private func applyFormat(_ action: NoteMarkdownFormat.Action) {
        guard !editor.readOnly else { return }
        let edit = NoteMarkdownFormat.apply(action, to: localBody, selection: bodySelection)
        writeBody(edit.text, selection: edit.selection)
        bodyEditing = true
    }

    private var writing: Bool { bodyEditing || focusedField == .title }

    private func takeFromCore() {
        guard sync.takes(editor, writing: writing) else { return }
        bodySelection = NSRange(location: NoteCaret.after(replacing: localBody, with: editor.body), length: 0)
        localTitle = editor.title
        localBody = editor.body
    }

    private func writeBody(_ text: String, selection: NSRange) {
        bodySelection = selection
        guard text != localBody else { return }
        localBody = text
        sendEdit()
        emitTriggerIfNeeded(afterEdit: true)
    }

    private func sendEdit() {
        guard !editor.readOnly, !editor.selectorID.isEmpty,
              let edited = sync.edit(
                  title: NoteTitle.oneParagraph(localTitle), body: localBody, selection: bodySelection
              ) else { return }
        var event = Centraid_Core_V1_RoomCanvasEvent()
        event.selectorID = editor.selectorID
        event.kind = .noteEdit(edited)
        onCanvas(event)
    }

    private func emitTriggerIfNeeded(afterEdit: Bool) {
        guard !editor.readOnly, !editor.selectorID.isEmpty else { return }
        let next = NoteTriggerDetector.detect(in: localBody, cursor: bodySelection.location)
        // An edit closes the core's sheet, so an open trigger is sent again after every edit.
        guard next != lastTrigger || (afterEdit && next != nil) else { return }
        lastTrigger = next
        var triggered = Centraid_Core_V1_RoomNoteTriggered()
        triggered.trigger = next?.trigger ?? ""
        triggered.query = next?.query ?? ""
        var event = Centraid_Core_V1_RoomCanvasEvent()
        event.selectorID = editor.selectorID
        event.kind = .noteTrigger(triggered)
        onCanvas(event)
    }
}

struct NoteStyleKeyGlyph: View {
    var body: some View {
        Text("Aa")
            .kitType(.key, scales: false)
            .lineLimit(1)
            .fixedSize()
            .foregroundStyle(Surface.ink)
            .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
            .contentShape(Rectangle())
    }
}
