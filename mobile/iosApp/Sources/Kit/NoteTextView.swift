import SwiftUI
import UIKit

extension NSAttributedString.Key {
    static let centraidChipFill = NSAttributedString.Key("centraid.chipFill")
    static let centraidChipGlyph = NSAttributedString.Key("centraid.chipGlyph")
    static let centraidChipTail = NSAttributedString.Key("centraid.chipTail")
    static let centraidHighlight = NSAttributedString.Key("centraid.highlight")
    static let centraidLinkMark = NSAttributedString.Key("centraid.linkMark")
    static let centraidListMark = NSAttributedString.Key("centraid.listMark")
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

enum NoteLinkGlyph {
    static let icon = "OpenExternal"
    static let size: CGFloat = 12
    static let gap: CGFloat = 2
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

enum NoteListMetrics {
    static let mark: CGFloat = 10
    static let gap: CGFloat = 8
    static let step: CGFloat = 20

    static func path(depth: Int, center: CGPoint, scale: CGFloat) -> (path: CGPath, ring: CGFloat?) {
        let side = (depth > 1 ? 5 : 6) * scale
        let box = CGRect(x: center.x - side / 2, y: center.y - side / 2, width: side, height: side)
        switch depth {
        case 0: return (CGPath(ellipseIn: box, transform: nil), nil)
        case 1:
            let line = 1.5 * scale
            return (CGPath(ellipseIn: box.insetBy(dx: line / 2, dy: line / 2), transform: nil), line)
        default: return (CGPath(rect: box, transform: nil), nil)
        }
    }

    static func scale(_ size: DynamicTypeSize) -> CGFloat {
        let traits = UITraitCollection(preferredContentSizeCategory: min(size, Theme.textSizeCap).contentSizeCategory)
        return min(max(UIFontMetrics(forTextStyle: .body).scaledValue(for: 1, compatibleWith: traits), 1), 2)
    }
}

struct NoteListMark: View {
    let depth: Int
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let scale = NoteListMetrics.scale(typeSize)
        Canvas { context, size in
            let mark = NoteListMetrics.path(depth: depth, center: CGPoint(x: size.width / 2, y: size.height / 2), scale: scale)
            if let ring = mark.ring {
                context.stroke(Path(mark.path), with: .color(Surface.meta), lineWidth: ring)
            } else {
                context.fill(Path(mark.path), with: .color(Surface.meta))
            }
        }
        .frame(width: NoteListMetrics.mark * scale, height: NoteListMetrics.mark * scale)
        .accessibilityHidden(true)
    }
}

final class NoteLayoutManager: NSLayoutManager {
    override func drawBackground(forGlyphRange glyphsToShow: NSRange, at origin: CGPoint) {
        super.drawBackground(forGlyphRange: glyphsToShow, at: origin)
        guard let storage = textStorage else { return }
        let characters = characterRange(forGlyphRange: glyphsToShow, actualGlyphRange: nil)
        drawHighlights(storage, characters, origin)
        drawPills(storage, characters, origin)
        drawMarks(storage, characters, origin)
    }

    private func rects(_ range: NSRange, _ origin: CGPoint, _ body: @escaping (CGRect) -> Void) {
        let glyphs = glyphRange(forCharacterRange: range, actualCharacterRange: nil)
        guard glyphs.length > 0, let container = textContainer(forGlyphAt: glyphs.location, effectiveRange: nil) else { return }
        enumerateEnclosingRects(
            forGlyphRange: glyphs, withinSelectedGlyphRange: NSRange(location: NSNotFound, length: 0), in: container
        ) { rect, _ in body(rect.offsetBy(dx: origin.x, dy: origin.y)) }
    }

    private func baseline(_ character: Int, _ origin: CGPoint) -> CGPoint {
        let glyph = glyphIndexForCharacter(at: character)
        let line = lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
        let at = location(forGlyphAt: glyph)
        return CGPoint(x: line.minX + at.x + origin.x, y: line.minY + at.y + origin.y)
    }

    private func drawHighlights(_ storage: NSTextStorage, _ characters: NSRange, _ origin: CGPoint) {
        storage.enumerateAttribute(.centraidHighlight, in: characters) { value, range, _ in
            guard let fill = value as? UIColor else { return }
            let font = storage.attribute(.font, at: NSMaxRange(range) - 1, effectiveRange: nil) as? UIFont
            let tall = (font?.pointSize ?? CentraidScale.rowSize) * 1.32
            rects(range, origin) { rect in
                fill.setFill()
                let ground = CGRect(x: rect.minX, y: rect.maxY - tall, width: rect.width, height: tall)
                UIBezierPath(roundedRect: ground, cornerRadius: 3).fill()
            }
        }
    }

    private func drawPills(_ storage: NSTextStorage, _ characters: NSRange, _ origin: CGPoint) {
        storage.enumerateAttribute(.centraidChipFill, in: characters) { value, range, _ in
            guard let fill = value as? UIColor else { return }
            let glyph = storage.attribute(.centraidChipGlyph, at: range.location, effectiveRange: nil) as? UIImage
            let tail = storage.attribute(.centraidChipTail, at: range.location, effectiveRange: nil) as? CGFloat ?? NoteChipGlyph.pad
            var first = true
            rects(range, origin) { rect in
                var pill = rect.insetBy(dx: 0, dy: -1)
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

    private func drawMarks(_ storage: NSTextStorage, _ characters: NSRange, _ origin: CGPoint) {
        storage.enumerateAttribute(.centraidLinkMark, in: characters) { value, range, _ in
            guard let glyph = value as? UIImage else { return }
            var last: CGRect?
            rects(NSRange(location: NSMaxRange(range) - 1, length: 1), origin) { last = $0 }
            guard let last else { return }
            let y = baseline(NSMaxRange(range) - 1, origin).y
            glyph.draw(in: CGRect(origin: CGPoint(x: last.maxX - glyph.size.width, y: y - glyph.size.height + 1), size: glyph.size))
        }
        storage.enumerateAttribute(.centraidListMark, in: characters) { value, range, _ in
            guard let mark = value as? NoteListMarkValue else { return }
            let at = baseline(range.location, origin)
            let center = CGPoint(x: at.x + NoteListMetrics.mark * mark.scale / 2, y: at.y - mark.rise)
            let drawn = NoteListMetrics.path(depth: mark.depth, center: center, scale: mark.scale)
            let path = UIBezierPath(cgPath: drawn.path)
            if let ring = drawn.ring {
                path.lineWidth = ring
                mark.color.setStroke()
                path.stroke()
            } else {
                mark.color.setFill()
                path.fill()
            }
        }
    }
}

private final class NoteListMarkValue: NSObject {
    let depth: Int
    let scale: CGFloat
    let rise: CGFloat
    let color: UIColor

    init(depth: Int, scale: CGFloat, rise: CGFloat, color: UIColor) {
        self.depth = depth
        self.scale = scale
        self.rise = rise
        self.color = color
    }
}

struct NoteChipStyle: Equatable {
    let kind: Centraid_Core_V1_RoomRichSpanKind
    let hueKey: String

    static func map(_ lines: [Centraid_Core_V1_RoomRichLine]) -> [String: NoteChipStyle] {
        var styles: [String: NoteChipStyle] = [:]
        func add(_ spans: [Centraid_Core_V1_RoomRichSpan]) {
            for span in spans where KitRichText.isChip(span.kind) {
                styles[span.text] = NoteChipStyle(kind: span.kind, hueKey: span.hueKey)
            }
        }
        for line in lines {
            add(line.spans)
            for row in line.table.rows { row.cells.forEach { add($0.spans) } }
        }
        return styles
    }
}

enum NoteWords: Equatable {
    case title
    case text
    case cell(heading: Bool, align: Centraid_Core_V1_RoomRichAlign)
    case code

    var isPlain: Bool { self == .title || self == .code }

    func type(_ size: DynamicTypeSize, _ scheme: ColorScheme) -> CentraidResolvedType {
        switch self {
        case .title: Theme.resolve("kitHero", scheme, size)
        case .text: Theme.resolve("kitRow", scheme, size)
        case .cell(let heading, _): NoteTableType.resolve(heading: heading, size)
        case .code: NoteCodeType.resolve(size)
        }
    }
}

/// Letters typed before the core has said where a key put the caret, or while the page writes to the editor,
/// wait here and are then written at the caret. A core that never answers holds them no longer than `patience`.
@MainActor
final class NoteTyping {
    private static let patience: TimeInterval = 2

    /// Counts what the member did. SwiftUI may still draw the page as it was some letters ago.
    private(set) var turn = 0
    private var seq: UInt64?
    private var until = Date.distantPast
    private(set) var letters = ""
    weak var writer: UITextView?

    static let backspace: Character = "\u{8}"

    var waits: Bool { seq != nil && Date.now < until }
    var holds: Bool { waits || !letters.isEmpty }

    func next() -> Int {
        turn += 1
        return turn
    }

    func wait(for seq: UInt64) {
        self.seq = seq
        until = .now + Self.patience
    }

    func answer(_ seq: UInt64) {
        if let asked = self.seq, seq >= asked { self.seq = nil }
    }

    func finishComposing() {
        if writer?.markedTextRange != nil { writer?.unmarkText() }
    }

    func take(_ typed: String) { letters += typed }

    func takeBack() {
        if letters.isEmpty || letters.last == Self.backspace { letters.append(Self.backspace) } else { letters.removeLast() }
    }

    /// Each Return and Backspace alone, the letters between them a word at a time.
    func release() -> [String] {
        defer { letters = "" }
        return letters.reduce(into: []) { runs, letter in
            let alone = letter.isNewline || letter == Self.backspace
            let last = runs.last?.last ?? "\n"
            let ended = last.isNewline || last == Self.backspace || (last == " " && letter != " ")
            if alone || ended {
                runs.append(String(letter))
            } else {
                runs[runs.count - 1].append(letter)
            }
        }
    }
}

/// A line of code is never wrapped. A text view that does not scroll sets its container to its own size.
final class NoteCodeContainer: NSTextContainer {
    override var size: CGSize {
        get { CGSize(width: CGFloat.greatestFiniteMagnitude, height: .greatestFiniteMagnitude) }
        set { _ = newValue }
    }
}

final class NoteTextView: UITextView {
    var back: (NSRange) -> Bool = { _ in false }
    var rewrapped: () -> Void = {}
    var history: NoteHistory? {
        didSet { if history != nil { super.undoManager?.disableUndoRegistration() } }
    }
    override var undoManager: UndoManager? { history ?? super.undoManager }
    private var wrapped: CGFloat = 0

    override func layoutSubviews() {
        super.layoutSubviews()
        guard wrapped != bounds.width else { return }
        wrapped = bounds.width
        rewrapped()
    }

    override func deleteBackward() {
        if back(selectedRange) { return }
        super.deleteBackward()
    }
}

@MainActor
struct NoteBodyTextEditor: UIViewRepresentable {
    let text: String
    /// Nil while the caret stands in another editor.
    let selection: NSRange?
    let onEdit: (String, NSRange) -> Void
    let onSelect: (NSRange) -> Void
    var onNext: () -> Void = {}
    var onBack: (Int) -> Bool = { _ in false }
    @Binding var isFocused: Bool
    /// The keyboard writes in another editor of the same page, which takes it from this one.
    var elsewhere = false
    let accessibilityID: String
    @Binding var caret: CGRect?
    var words = NoteWords.text
    var chipStyles: [String: NoteChipStyle] = [:]
    var places: ProsePlaces?
    var continuesLists = true
    var minHeight: CGFloat = 0
    var typing = NoteTyping()
    /// The turn of `typing` this page was drawn for.
    var turn = 0
    var answered: UInt64 = 0
    var history: NoteHistory?

    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var typeSize

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeUIView(context: Context) -> NoteTextView {
        let storage = NSTextStorage()
        let layoutManager = NoteLayoutManager()
        storage.addLayoutManager(layoutManager)
        let container = words == .code ? NoteCodeContainer(size: .zero) : NSTextContainer(size: .zero)
        container.widthTracksTextView = words != .code
        layoutManager.addTextContainer(container)
        let view = NoteTextView(frame: .zero, textContainer: container)
        view.backgroundColor = .clear
        view.isScrollEnabled = false
        view.textContainerInset = .zero
        view.textContainer.lineFragmentPadding = 0
        view.adjustsFontForContentSizeCategory = true
        view.clipsToBounds = false
        if words == .code {
            view.autocorrectionType = .no
            view.autocapitalizationType = .none
            view.smartQuotesType = .no
            view.smartDashesType = .no
            view.spellCheckingType = .no
            view.semanticContentAttribute = .forceLeftToRight
        }
        view.text = text
        if let selection { view.selectedRange = selection }
        if words == .title { view.returnKeyType = .next }
        view.history = history
        view.delegate = context.coordinator
        return view
    }

    func updateUIView(_ view: NoteTextView, context: Context) {
        let coordinator = context.coordinator
        coordinator.parent = self
        guard turn == typing.turn else { return }
        coordinator.updating = true
        defer { coordinator.updating = false }
        view.accessibilityIdentifier = accessibilityID
        view.back = { [weak coordinator] in
            guard let coordinator else { return false }
            guard coordinator.holds else { return $0.length == 0 && coordinator.parent.onBack($0.location) }
            coordinator.parent.typing.takeBack()
            return true
        }
        view.rewrapped = { [weak coordinator, weak view] in view.map { coordinator?.placeBoxes(in: $0) } }
        let length = (text as NSString).length
        if view.text != text { view.text = text }
        if let selection {
            let start = min(selection.location, length)
            let safe = NSRange(location: start, length: min(selection.length, length - start))
            if view.selectedRange != safe { view.selectedRange = safe }
        }
        coordinator.draw(view, scheme, typeSize)
        coordinator.settleFocus(view)
        typing.answer(answered)
        coordinator.writeHeld(in: view)
        coordinator.publishCaret(view)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: NoteTextView, context: Context) -> CGSize? {
        if words == .code {
            uiView.layoutManager.ensureLayout(for: uiView.textContainer)
            let used = uiView.layoutManager.usedRect(for: uiView.textContainer)
            let line = words.type(typeSize, scheme).lineHeight
            return CGSize(width: max(ceil(used.width) + 2, proposal.width ?? 0), height: max(ceil(used.height), line))
        }
        let width = proposal.width ?? 300
        guard width.isFinite else { return nil }
        var height = uiView.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height
        // An empty last line is as low as the others until the caret is on it.
        let words = uiView.textStorage.string
        if self.words == .text, words.isEmpty || words.hasSuffix("\n"), uiView.textStorage.length != selection?.location {
            height -= self.words.type(typeSize, scheme).lineHeight - NoteChecklistMetrics.separator
        }
        return CGSize(width: width, height: max(minHeight, height))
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

    static func checklistParagraphStyle(lineHeight: CGFloat, lead: CGFloat = 0) -> NSParagraphStyle {
        let style = NSMutableParagraphStyle()
        style.firstLineHeadIndent = lead + NoteChecklistMetrics.indent
        style.headIndent = lead + NoteChecklistMetrics.indent
        style.minimumLineHeight = lineHeight
        style.paragraphSpacingBefore = NoteChecklistMetrics.rowPad(lineHeight)
        style.paragraphSpacing = NoteChecklistMetrics.rowPad(lineHeight) + NoteChecklistMetrics.stackGap
        return style
    }

    final class Coordinator: NSObject, UITextViewDelegate {
        private struct Drawn: Equatable {
            let text: String
            let caret: NSRange?
            let words: NoteWords
            let chips: [String: NoteChipStyle]
            let scheme: ColorScheme
            let typeSize: DynamicTypeSize
        }

        var parent: NoteBodyTextEditor
        /// The page is writing to the view: its own changes are not the member's.
        var updating = false
        var holds: Bool { updating || parent.typing.holds }
        private(set) var drawings = 0
        private var drawn: Drawn?
        private var focusAsked = false
        private var scrollObservations: [NSKeyValueObservation] = []
        private var checks: [NoteMarkupPlan.Check] = []
        private var boxes: [UIHostingController<NoteEditCheck>] = []
        private weak var writing: UITextView?

        init(_ parent: NoteBodyTextEditor) {
            self.parent = parent
            super.init()
            NotificationCenter.default.addObserver(
                self, selector: #selector(keyboardShown), name: UIResponder.keyboardDidShowNotification, object: nil
            )
        }

        @objc private func keyboardShown() {
            if let writing { Self.revealCaret(in: writing) }
        }

        func draw(_ view: NoteTextView, _ scheme: ColorScheme, _ typeSize: DynamicTypeSize) {
            let next = Drawn(
                text: parent.text, caret: parent.isFocused || parent.elsewhere ? parent.selection : nil, words: parent.words,
                chips: parent.chipStyles, scheme: scheme, typeSize: typeSize
            )
            guard next != drawn else { return }
            drawn = next
            drawings += 1
            checks = NoteTextStyler(words: parent.words, chips: parent.chipStyles, scheme: scheme, typeSize: typeSize)
                .style(view, caret: next.caret)
            placeBoxes(in: view)
        }

        func placeBoxes(in view: UITextView) {
            guard !checks.isEmpty || !boxes.isEmpty, let drawn else { return }
            let lineHeight = drawn.words.type(drawn.typeSize, drawn.scheme).lineHeight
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
                host.view.frame = frame.offsetBy(dx: CGFloat(check.indent / 2) * NoteListMetrics.step, dy: 0)
                let at = check.prefix.location + check.indent
                host.rootView = NoteEditCheck(
                    done: check.checked,
                    label: KitWords.DONE,
                    identifier: "note-check/\(check.line.location)",
                    markOffset: CGSize(width: NoteChecklistMetrics.circle / 2 - frame.midX, height: centers[index] - frame.midY),
                    action: { [weak self, weak view] in
                        guard let self, let view, let next = NoteMarkup.toggled(view.text ?? "", prefixAt: at) else { return }
                        let selection = view.selectedRange
                        self.updating = true
                        view.text = next
                        view.selectedRange = selection
                        self.updating = false
                        self.parent.onEdit(next, selection)
                    }
                )
            }
        }

        /// Taking or leaving the keyboard changes SwiftUI state, and inside an update that starts the
        /// update again without end, so it waits for the next turn of the run loop. An editor whose
        /// neighbour takes the keyboard only waits: leaving it first would drop the keyboard and raise it again.
        func settleFocus(_ view: UITextView) {
            guard !focusAsked, unsettled(view) else { return }
            focusAsked = true
            DispatchQueue.main.async { [weak self, weak view] in
                guard let self else { return }
                focusAsked = false
                guard let view, unsettled(view) else { return }
                guard parent.isFocused else {
                    view.resignFirstResponder()
                    return
                }
                if let tap = parent.places?.tap {
                    parent.places?.tap = nil
                    place(tap, in: view)
                }
                if !view.isFirstResponder { view.becomeFirstResponder() }
            }
        }

        private func unsettled(_ view: UITextView) -> Bool {
            if parent.isFocused { return !view.isFirstResponder || parent.places?.tap != nil }
            return !parent.elsewhere && view.isFirstResponder
        }

        private func place(_ tap: ProseTap, in view: UITextView) {
            view.layoutIfNeeded()
            let text = view.text as NSString
            let lines = parent.words == .text
            guard let line = lines ? NoteCaret.line(tap.line, in: text) : NSRange(location: 0, length: text.length) else { return }
            let lead = lines ? text.range(of: tap.words, options: [], range: line) : line
            let start = lead.length > 0 ? lead.location : line.location
            guard let from = view.position(from: view.beginningOfDocument, offset: start),
                  let to = view.position(from: view.beginningOfDocument, offset: NSMaxRange(line)),
                  let words = view.textRange(from: from, to: to) else { return }
            let origin = lines ? view.caretRect(for: from).origin : .zero
            let point = CGPoint(x: origin.x + tap.point.x, y: origin.y + tap.point.y)
            guard let position = view.closestPosition(to: point, within: words) else { return }
            view.selectedRange = NSRange(location: view.offset(from: view.beginningOfDocument, to: position), length: 0)
            guard let top = tap.top, let page = Self.pages(of: view).last else { return }
            let moved = view.convert(origin, to: nil).y - top
            let least = -page.adjustedContentInset.top
            let most = max(least, page.contentSize.height + page.adjustedContentInset.bottom - page.bounds.height)
            page.contentOffset.y = min(max(page.contentOffset.y + moved, least), most)
        }

        /// The scroll views the words stand in, the page's own last: a table or code scrolls sideways inside it.
        private static func pages(of textView: UITextView) -> [UIScrollView] {
            sequence(first: textView.superview, next: { $0?.superview }).prefix { $0 != nil }.compactMap { $0 as? UIScrollView }
        }

        static func revealCaret(in textView: UITextView) {
            DispatchQueue.main.async { [weak textView] in
                guard let textView, textView.isFirstResponder, let end = textView.selectedTextRange?.end else { return }
                for scrollView in pages(of: textView) {
                    let rect = textView.convert(textView.caretRect(for: end), to: scrollView).insetBy(dx: -12, dy: -12)
                    scrollView.scrollRectToVisible(rect, animated: false)
                }
            }
        }

        func textView(_ textView: UITextView, shouldChangeTextIn range: NSRange, replacementText text: String) -> Bool {
            if textView.markedTextRange == nil, holds {
                // Autocorrect puts its word in the place of one that is written already: that word stays.
                if range == textView.selectedRange { parent.typing.take(text) }
                writeHeld(in: textView)
                return false
            }
            guard !updating else { return true }
            guard text.contains(where: \.isNewline) else { return true }
            switch parent.words {
            case .code: return true
            case .text: return !continuesList(textView, range, text)
            case .title, .cell:
                if text.allSatisfy(\.isNewline) {
                    parent.onNext()
                } else {
                    textView.selectedRange = range
                    textView.insertText(NoteTitle.oneParagraph(text))
                }
                return false
            }
        }

        func writeHeld(in view: UITextView) {
            guard parent.isFocused, !parent.typing.waits, !parent.typing.letters.isEmpty else { return }
            DispatchQueue.main.async { [weak self, weak view] in
                guard let self, let view, parent.isFocused, view.isFirstResponder, !parent.typing.waits else { return }
                for run in parent.typing.release() {
                    if run.last == NoteTyping.backspace {
                        view.deleteBackward()
                    } else if textView(view, shouldChangeTextIn: view.selectedRange, replacementText: run) {
                        view.insertText(run)
                    }
                }
            }
        }

        private func continuesList(_ view: UITextView, _ range: NSRange, _ text: String) -> Bool {
            guard parent.continuesLists, view.markedTextRange == nil,
                  let change = NoteMarkdownFormat.listReturn(in: view.text, range: range, replacement: text),
                  let start = view.position(from: view.beginningOfDocument, offset: change.range.location),
                  let end = view.position(from: start, offset: change.range.length),
                  let target = view.textRange(from: start, to: end) else { return false }
            updating = true
            view.replace(target, withText: change.text)
            view.selectedRange = NSRange(location: change.range.location + change.text.utf16.count, length: 0)
            updating = false
            textViewDidChange(view)
            return true
        }

        func textViewDidChange(_ textView: UITextView) {
            guard !updating else { return }
            parent.onEdit(textView.text ?? "", textView.selectedRange)
            Self.revealCaret(in: textView)
            publishCaret(textView)
        }

        func textViewDidChangeSelection(_ textView: UITextView) {
            guard !updating, textView.isFirstResponder || parent.isFocused else { return }
            parent.onSelect(textView.selectedRange)
            Self.revealCaret(in: textView)
            publishCaret(textView)
        }

        func textViewDidBeginEditing(_ textView: UITextView) {
            parent.isFocused = true
            parent.onSelect(textView.selectedRange)
            writing = textView
            parent.typing.writer = textView
            observeScroll(of: textView)
            Self.revealCaret(in: textView)
            publishCaret(textView)
        }

        func textViewDidEndEditing(_ textView: UITextView) { parent.isFocused = false }

        func publishCaret(_ textView: UITextView) {
            guard textView.window != nil, parent.isFocused, let end = textView.selectedTextRange?.end else { return }
            let rect = textView.convert(textView.caretRect(for: end), to: nil)
            guard parent.caret != rect else { return }
            DispatchQueue.main.async { [weak self] in self?.parent.caret = rect }
        }

        private func observeScroll(of textView: UITextView) {
            guard scrollObservations.isEmpty else { return }
            scrollObservations = Self.pages(of: textView).map { scrollView in
                scrollView.observe(\.contentOffset, options: []) { [weak self, weak textView] _, _ in
                    MainActor.assumeIsolated {
                        guard let self, let textView else { return }
                        self.publishCaret(textView)
                    }
                }
            }
        }
    }
}

@MainActor
private struct NoteTextStyler {
    let words: NoteWords
    let chips: [String: NoteChipStyle]
    let scheme: ColorScheme
    let typeSize: DynamicTypeSize

    private let ink = UIColor(named: "CentraidTextInk") ?? .label
    private let metaInk = UIColor(Surface.meta)

    init(words: NoteWords, chips: [String: NoteChipStyle], scheme: ColorScheme, typeSize: DynamicTypeSize) {
        self.words = words
        self.chips = chips
        self.scheme = scheme
        self.typeSize = typeSize
    }

    private func face(_ weight: Int, _ size: CGFloat) -> UIFont? {
        centraidTypeFaces["sans"]?[weight].flatMap { UIFont(name: $0, size: size) }
    }

    func style(_ view: UITextView, caret: NSRange?) -> [NoteMarkupPlan.Check] {
        let type = words.type(typeSize, scheme)
        let storage = view.textStorage
        view.font = type.font
        view.textColor = ink
        let plain: [NSAttributedString.Key: Any] = [
            .font: type.font, .foregroundColor: ink, .paragraphStyle: paragraphStyle(type),
        ]
        storage.beginEditing()
        storage.setAttributes(plain, range: NSRange(location: 0, length: storage.length))
        let checks = words.isPlain ? [] : mark(storage, caret, type)
        storage.endEditing()
        view.typingAttributes = plain

        // TextKit drops the room before the first line and after the last, which reading keeps.
        let pad = NoteChecklistMetrics.rowPad(type.lineHeight)
        let ends = checks.last.map { NSMaxRange($0.line) == storage.length && !storage.string.hasSuffix("\n") } ?? false
        let inset = UIEdgeInsets(top: checks.first?.line.location == 0 ? pad : 0, left: 0, bottom: ends ? pad : 0, right: 0)
        if view.textContainerInset != inset { view.textContainerInset = inset }
        return checks
    }

    private func mark(_ storage: NSTextStorage, _ caret: NSRange?, _ type: CentraidResolvedType) -> [NoteMarkupPlan.Check] {
        let plan = NoteMarkup.plan(for: storage.string, caret: caret, lines: words == .text)
        if words == .text { separators(storage, caret) }
        plan.chips.forEach { chip(storage, $0, plan, type.font) }
        inline(storage, plan, type.font)
        if words == .text { lists(storage, plan, type) }
        let tiny = UIFont.systemFont(ofSize: 0.01)
        for range in plan.hidden where range.length > 0 {
            storage.addAttributes([.font: tiny, .foregroundColor: UIColor.clear], range: range)
            [NSAttributedString.Key.centraidChipFill, .centraidHighlight, .underlineStyle].forEach { storage.removeAttribute($0, range: range) }
        }
        return plan.checks
    }

    private func paragraphStyle(_ type: CentraidResolvedType) -> NSParagraphStyle {
        guard words != .text else { return NoteBodyTextEditor.ordinaryParagraphStyle(lineHeight: type.lineHeight) }
        let style = NSMutableParagraphStyle()
        style.minimumLineHeight = type.lineHeight
        switch words {
        case .cell(_, .center): style.alignment = .center
        case .cell(_, .end): style.alignment = .right
        case .code:
            style.alignment = .left
            style.baseWritingDirection = .leftToRight
        default: break
        }
        return style
    }

    private func separators(_ storage: NSTextStorage, _ caret: NSRange?) {
        let separator = NoteBodyTextEditor.separatorParagraphStyle()
        let source = storage.string as NSString
        var cursor = 0
        while cursor < source.length {
            let line = source.paragraphRange(for: NSRange(location: cursor, length: 0))
            let holdsCaret = caret.map { $0.length == 0 && $0.location == line.location } ?? false
            if line.length > 0, !holdsCaret, source.substring(with: line).allSatisfy(\.isNewline) {
                storage.addAttribute(.paragraphStyle, value: separator, range: line)
            }
            cursor = NSMaxRange(line)
        }
    }

    private func inline(_ storage: NSTextStorage, _ plan: NoteMarkupPlan, _ base: UIFont) {
        func set(_ ranges: [NSRange], _ font: (UIFont) -> UIFont?) {
            for range in ranges {
                storage.enumerateAttribute(.font, in: range) { value, run, _ in
                    if let font = font(value as? UIFont ?? base) { storage.addAttribute(.font, value: font, range: run) }
                }
            }
        }
        set(plan.bold + plan.links.map(\.range)) { face(600, $0.pointSize) }
        set(plan.italic) { font in
            font.fontDescriptor.withSymbolicTraits(font.fontDescriptor.symbolicTraits.union(.traitItalic))
                .map { UIFont(descriptor: $0, size: font.pointSize) }
        }
        set(plan.code) { UIFont.monospacedSystemFont(ofSize: $0.pointSize * 0.92, weight: .regular) }
        set(plan.headings) { face(600, $0.pointSize * 1.25) }
        let struck: [NSAttributedString.Key: Any] = [
            .foregroundColor: metaInk, .strikethroughColor: metaInk, .strikethroughStyle: NSUnderlineStyle.single.rawValue,
        ]
        plan.strike.forEach { storage.addAttributes(struck, range: $0) }
        let highlight = UIColor(Theme.color("noteHighlight", scheme))
        plan.highlight.forEach { storage.addAttribute(.centraidHighlight, value: highlight, range: $0) }
        for check in plan.checks where check.checked {
            storage.addAttributes(struck, range: NSRange(
                location: NSMaxRange(check.prefix), length: max(NSMaxRange(check.line) - NSMaxRange(check.prefix), 0)
            ))
        }
        for link in plan.links {
            storage.addAttributes([
                .underlineStyle: NSUnderlineStyle.single.rawValue, .underlineColor: UIColor(Surface.stroke),
            ], range: link.range)
            guard let last = link.lastDrawn, let mark = icon(NoteLinkGlyph.icon, metaInk, NoteLinkGlyph.size) else { continue }
            storage.addAttributes(
                [.centraidLinkMark: mark, .kern: NoteLinkGlyph.size + NoteLinkGlyph.gap], range: NSRange(location: last, length: 1)
            )
        }
    }

    private func lists(_ storage: NSTextStorage, _ plan: NoteMarkupPlan, _ type: CentraidResolvedType) {
        let source = storage.string as NSString
        let width: (String) -> CGFloat = { ($0 as NSString).size(withAttributes: [.font: type.font]).width }
        let space = width(" ")
        let scale = NoteListMetrics.scale(typeSize)
        for item in plan.lists {
            let marker = source.substring(with: item.marker)
            let dotted = marker.first?.isNumber != true
            let drawn = dotted ? NoteListMetrics.mark * scale : width(marker)
            let depth = item.indent.length / 2
            let lead = CGFloat(depth) * NoteListMetrics.step
            let style = NSMutableParagraphStyle()
            style.setParagraphStyle(NoteBodyTextEditor.ordinaryParagraphStyle(lineHeight: type.lineHeight))
            style.firstLineHeadIndent = max(0, lead - CGFloat(item.indent.length) * space)
            style.headIndent = lead + drawn + NoteListMetrics.gap
            storage.addAttribute(.paragraphStyle, value: style, range: item.line)
            storage.addAttribute(.foregroundColor, value: dotted ? .clear : metaInk, range: item.marker)
            if dotted {
                let mark = NoteListMarkValue(depth: depth, scale: scale, rise: type.font.xHeight / 2, color: metaInk)
                storage.addAttribute(.centraidListMark, value: mark, range: item.marker)
            }
            storage.addAttribute(
                .kern, value: drawn + NoteListMetrics.gap - width(marker) - space,
                range: NSRange(location: NSMaxRange(item.marker), length: 1)
            )
        }
        for check in plan.checks {
            let style = NoteBodyTextEditor.checklistParagraphStyle(
                lineHeight: type.lineHeight, lead: CGFloat(check.indent / 2) * NoteListMetrics.step
            )
            storage.addAttribute(.paragraphStyle, value: style, range: check.line)
        }
    }

    private func chip(_ storage: NSTextStorage, _ range: NSRange, _ plan: NoteMarkupPlan, _ base: UIFont) {
        let source = storage.string as NSString
        var title = source.substring(with: range)
        let bracketed = title.hasPrefix("[[") && range.length > 4
        if title.hasPrefix("[["), title.hasSuffix("]]") { title = String(title.dropFirst(2).dropLast(2)) }
        let style = chips[title]
        let pill = colors(style)
        storage.addAttribute(.foregroundColor, value: pill.text, range: range)
        if let font = face(600, base.pointSize) { storage.addAttribute(.font, value: font, range: range) }
        let prefixHidden = bracketed && plan.hidden.contains {
            NSIntersectionRange($0, NSRange(location: range.location, length: 2)).length == 2
        }
        let kernAt: (Int, CGFloat) -> Void = { index, width in
            storage.addAttribute(.kern, value: width, range: NSRange(location: index, length: 1))
        }
        let tail = NSMaxRange(range) < source.length
            && source.substring(with: NSRange(location: NSMaxRange(range), length: 1)).first.map(NoteChipGlyph.closers.contains) == true
            ? NoteChipGlyph.tightPad : NoteChipGlyph.pad
        storage.addAttribute(.centraidChipTail, value: tail, range: range)
        kernAt(NSMaxRange(range) - 1, tail)
        let glyphKey = style.flatMap { $0.kind == .mention ? "User" : CentraidCatalog.byID[$0.hueKey]?.iconKey }
        if prefixHidden, style?.kind != .missing, style?.kind != .trashed, let glyphKey,
           let image = icon(glyphKey, pill.text, NoteChipGlyph.size) {
            let inner = NSRange(location: range.location + 2, length: range.length - 4)
            storage.addAttribute(.centraidChipFill, value: pill.fill, range: inner)
            storage.addAttribute(.centraidChipGlyph, value: image, range: inner)
            kernAt(range.location + 1, NoteChipGlyph.pad + NoteChipGlyph.room)
        } else {
            storage.addAttribute(.centraidChipFill, value: pill.fill, range: range)
            if range.location > 0, source.character(at: range.location - 1) == 0x20 {
                kernAt(range.location - 1, NoteChipGlyph.pad)
            }
        }
    }

    private func icon(_ key: String, _ tint: UIColor, _ size: CGFloat) -> UIImage? {
        let renderer = ImageRenderer(content: CentraidIconView(iconKey: key, tint: Color(tint), size: size).environment(\.colorScheme, scheme))
        renderer.scale = UITraitCollection.current.displayScale
        return renderer.uiImage
    }

    private func colors(_ style: NoteChipStyle?) -> (text: UIColor, fill: UIColor) {
        let people = AppAccent("people")
        guard let style else { return (UIColor(people.text), people.tint.map { UIColor($0) } ?? UIColor(Surface.fill)) }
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
}
