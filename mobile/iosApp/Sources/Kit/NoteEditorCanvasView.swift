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
}

enum NoteMissingLink {
    /// The missing-link bar stands only while the caret is inside that link and no suggestion list is up.
    static func shown(start: Int, end: Int, caret: Int, mentionOpen: Bool) -> Bool {
        !mentionOpen && end > start && caret >= start && caret <= end
    }
}

struct NoteEditorSync: Equatable, Sendable {
    private(set) var lastSentSeq: UInt64 = 0

    mutating func nextSeq(after revision: UInt64 = 0) -> UInt64 {
        lastSentSeq = max(lastSentSeq, revision) &+ 1
        return lastSentSeq
    }

    func shouldAdopt(
        remoteTitle: String,
        remoteBody: String,
        remoteRev: UInt64,
        localTitle: String,
        localBody: String
    ) -> Bool {
        (remoteTitle != localTitle || remoteBody != localBody) && remoteRev >= lastSentSeq
    }
}

/// Where a mention (`[[Title]]`, `@name`) or a `#tag` stands in a note: one chip style for all.
enum NoteMentionSpans {
    private static let patterns: [NSRegularExpression] = [
        #"\[\[[^\]]+\]\]"#,
        #"(?<=^|\s)@[\p{L}\p{N}_.-]+"#,
        #"(?<=^|[\s(,])#[\p{L}_][\p{L}\p{N}_/-]*"#,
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

    var hidden: [NSRange] = []
    var chips: [NSRange] = []
    var bold: [NSRange] = []
    var italic: [NSRange] = []
    var code: [NSRange] = []
    var headings: [NSRange] = []
    var checks: [Check] = []
}

enum NoteMarkup {
    private static func regex(_ pattern: String) -> NSRegularExpression {
        // swiftlint:disable:next force_try
        try! NSRegularExpression(pattern: pattern, options: [.anchorsMatchLines])
    }

    private static let wiki = regex(#"\[\[[^\]\n]+\]\]"#)
    private static let bold = regex(#"\*\*[^*\n]+\*\*"#)
    private static let italic = regex(#"(?<![*\w])\*[^*\n]+\*(?![*\w])"#)
    private static let code = regex(#"`[^`\n]+`"#)
    private static let heading = regex(#"^#{1,3} "#)
    private static let check = regex(#"^- \[( |x|X)\] "#)

    static func plan(for text: String, caret: NSRange) -> NoteMarkupPlan {
        let whole = NSRange(location: 0, length: (text as NSString).length)
        var plan = NoteMarkupPlan()
        let reaches: (NSRange) -> Bool = { caret.location <= NSMaxRange($0) && NSMaxRange(caret) >= $0.location }

        func inline(_ expression: NSRegularExpression, mark: Int, _ into: inout [NSRange]) {
            for match in expression.matches(in: text, range: whole) {
                let range = match.range
                into.append(range)
                if !reaches(range) {
                    plan.hidden.append(NSRange(location: range.location, length: mark))
                    plan.hidden.append(NSRange(location: NSMaxRange(range) - mark, length: mark))
                }
            }
        }
        var chips: [NSRange] = []
        inline(wiki, mark: 2, &chips)
        inline(bold, mark: 2, &plan.bold)
        inline(italic, mark: 1, &plan.italic)
        inline(code, mark: 1, &plan.code)
        plan.chips = chips + NoteMentionSpans.ranges(in: text).filter { range in
            !chips.contains { NSIntersectionRange($0, range).length > 0 }
        }

        let source = text as NSString
        for match in heading.matches(in: text, range: whole) {
            let line = source.lineRange(for: match.range)
            plan.headings.append(line)
            let reveal = caret.location >= match.range.location && caret.location <= NSMaxRange(match.range)
            if !reveal { plan.hidden.append(match.range) }
        }
        for match in check.matches(in: text, range: whole) {
            let line = source.lineRange(for: match.range)
            let mark = source.substring(with: NSRange(location: match.range.location + 3, length: 1))
            let revealed = caret.location > match.range.location && caret.location < NSMaxRange(match.range)
            if revealed { continue }
            plan.hidden.append(match.range)
            plan.checks.append(.init(line: line, prefix: match.range, checked: mark != " "))
        }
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
            if !after.contains("]") && !after.contains("[") && after.count <= 64 {
                return Match(trigger: "[[", query: String(after))
            }
        }

        if let hashIndex = line.lastIndex(of: "#") {
            let atBoundary = hashIndex == line.startIndex
                || line[line.index(before: hashIndex)].isWhitespace
                || "(,".contains(line[line.index(before: hashIndex)])
            let after = line[line.index(after: hashIndex)...]
            if atBoundary, after.count <= 60, after.allSatisfy({ $0.isLetter || $0.isNumber || "_-/".contains($0) }),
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
                if after.count <= 32 && after.allSatisfy({ !invalidChars.contains($0) }) {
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
        case bold
        case italic
        case code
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
        let location = min(max(selection.location, 0), source.length)
        let length = min(max(selection.length, 0), source.length - location)
        let selectedRange = NSRange(location: location, length: length)
        switch action {
        case .heading: return prefixLines("# ", in: body, selection: selectedRange)
        case .checklist: return prefixLines("- [ ] ", in: body, selection: selectedRange)
        case .bullet: return prefixLines("- ", in: body, selection: selectedRange)
        case .bold: return wrap("**", around: source, selection: selectedRange, placeholder: "text")
        case .italic: return wrap("*", around: source, selection: selectedRange, placeholder: "text")
        case .code: return wrap("`", around: source, selection: selectedRange, placeholder: "code")
        case .wikilink: return wrap("[[", around: source, selection: selectedRange, placeholder: "link", suffix: "]]" )
        case .mention, .tag:
            let mark = action == .tag ? "#" : "@"
            let before = source.substring(to: location).last
            let insertion = before.map { $0.isWhitespace ? mark : " " + mark } ?? mark
            let next = source.replacingCharacters(in: NSRange(location: location, length: 0), with: insertion)
            let insertedLength = (insertion as NSString).length
            return Edit(text: next, selection: NSRange(location: location + insertedLength, length: 0))
        }
    }

    private static func wrap(
        _ marker: String,
        around source: NSString,
        selection: NSRange,
        placeholder: String,
        suffix: String? = nil
    ) -> Edit {
        let close = suffix ?? marker
        let selected = selection.length > 0 ? source.substring(with: selection) : placeholder
        let needsTrailingSpace = selection.length == 0
            && selection.location < source.length
            && source.substring(from: selection.location).first.map { !$0.isWhitespace } == true
        let replacement = marker + selected + close + (needsTrailingSpace ? " " : "")
        let text = source.replacingCharacters(in: selection, with: replacement)
        let innerStart = selection.location + (marker as NSString).length
        let innerLength = (selected as NSString).length
        return Edit(text: text, selection: NSRange(location: innerStart, length: innerLength))
    }

    private static func prefixLines(_ prefix: String, in body: String, selection: NSRange) -> Edit {
        let source = body as NSString
        var starts: [Int] = []
        let selectedEnd = selection.location + selection.length
        var cursor = selection.location
        while true {
            let line = source.lineRange(for: NSRange(location: cursor, length: 0))
            if starts.last != line.location { starts.append(line.location) }
            if line.location + line.length >= selectedEnd || line.length == 0 { break }
            cursor = line.location + line.length
        }
        var result = body
        var insertedStarts: [Int] = []
        for start in starts.reversed() {
            let current = result as NSString
            let prefixLength = (prefix as NSString).length
            if current.length - start >= prefixLength,
               current.substring(with: NSRange(location: start, length: prefixLength)) == prefix { continue }
            result = current.replacingCharacters(in: NSRange(location: start, length: 0), with: prefix)
            insertedStarts.append(start)
        }
        let insertedBefore = insertedStarts.filter { $0 <= selection.location }.count * (prefix as NSString).length
        let insertedInSelection = insertedStarts.filter { $0 > selection.location && $0 < selectedEnd }.count * (prefix as NSString).length
        return Edit(
            text: result,
            selection: NSRange(
                location: selection.location + insertedBefore,
                length: selection.length + insertedInSelection
            )
        )
    }
}

@MainActor
struct NoteBodyTextEditor: UIViewRepresentable {
    @Binding var text: String
    @Binding var selection: NSRange
    @Binding var isFocused: Bool
    let accessibilityID: String
    @Binding var caret: CGRect?

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeUIView(context: Context) -> UITextView {
        let view = UITextView()
        view.delegate = context.coordinator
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
        return view
    }

    func updateUIView(_ view: UITextView, context: Context) {
        context.coordinator.parent = self
        applyStyle(to: view)
        if view.text != text { view.text = text }
        let length = (text as NSString).length
        let safeSelection = NSRange(
            location: min(selection.location, length),
            length: min(selection.length, max(length - min(selection.location, length), 0))
        )
        if view.selectedRange != safeSelection { view.selectedRange = safeSelection }
        if isFocused && !view.isFirstResponder { view.becomeFirstResponder() }
        if !isFocused && view.isFirstResponder { view.resignFirstResponder() }
        applyMention(to: view, coordinator: context.coordinator)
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
        let indent: CGFloat = 32
        storage.beginEditing()
        storage.setAttributes([:], range: whole)
        storage.addAttribute(.foregroundColor, value: ink, range: whole)
        if let font = view.font { storage.addAttribute(.font, value: font, range: whole) }
        let mentionTint = AppAccent("people").tint.map { UIColor($0) }
        for range in plan.chips.map(clip) where range.length > 0 {
            storage.addAttribute(.foregroundColor, value: mentionInk, range: range)
            if let mentionTint { storage.addAttribute(.backgroundColor, value: mentionTint, range: range) }
            if let font = face(600) { storage.addAttribute(.font, value: font, range: range) }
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
        for check in plan.checks {
            let style = NSMutableParagraphStyle()
            style.firstLineHeadIndent = indent
            style.headIndent = indent
            storage.addAttribute(.paragraphStyle, value: style, range: clip(check.line))
            if check.checked {
                let rest = NSRange(location: NSMaxRange(check.prefix), length: max(NSMaxRange(check.line) - NSMaxRange(check.prefix), 0))
                storage.addAttribute(.foregroundColor, value: metaInk, range: clip(rest))
            }
        }
        let tiny = UIFont.systemFont(ofSize: 0.01)
        for range in plan.hidden.map(clip) where range.length > 0 {
            storage.addAttributes([.font: tiny, .foregroundColor: UIColor.clear, .backgroundColor: UIColor.clear], range: range)
        }
        storage.endEditing()
        view.typingAttributes[.foregroundColor] = ink
        if let font = view.font { view.typingAttributes[.font] = font }
        coordinator.placeBoxes(plan.checks, in: view)
    }

    private func applyStyle(to view: UITextView) {
        let face = centraidTypeFaces["sans"]?[400] ?? "InstrumentSans-Book"
        let base = UIFont(name: face, size: CentraidScale.rowSize) ?? UIFont.preferredFont(forTextStyle: .body)
        view.font = UIFontMetrics(forTextStyle: .body).scaledFont(for: base)
        view.textColor = UIColor(named: "CentraidTextInk") ?? .label
        view.accessibilityIdentifier = accessibilityID
    }

    final class Coordinator: NSObject, UITextViewDelegate {
        var parent: NoteBodyTextEditor
        private var scrollObservation: NSKeyValueObservation?

        private var boxes: [UIHostingController<KitCheckBox>] = []

        init(_ parent: NoteBodyTextEditor) { self.parent = parent }

        func placeBoxes(_ checks: [NoteMarkupPlan.Check], in view: UITextView) {
            let layout = view.layoutManager
            layout.ensureLayout(for: view.textContainer)
            while boxes.count < checks.count {
                let host = UIHostingController(rootView: KitCheckBox(state: .off, label: "", round: true, action: {}))
                host.view.backgroundColor = .clear
                host.view.frame.size = CGSize(width: 44, height: 44)
                view.addSubview(host.view)
                boxes.append(host)
            }
            for (index, host) in boxes.enumerated() {
                guard index < checks.count else { host.view.isHidden = true; continue }
                let check = checks[index]
                let glyph = layout.glyphIndexForCharacter(at: check.line.location)
                let rect = layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
                host.view.isHidden = false
                host.view.frame.origin = CGPoint(x: -12, y: rect.midY - 22 + view.textContainerInset.top)
                let at = check.prefix.location
                host.rootView = KitCheckBox(
                    state: check.checked ? .on : .off,
                    label: KitWords.DONE,
                    identifier: "note-check/\(check.line.location)",
                    round: true,
                    tint: KitHue.color("app.notes", scheme: view.traitCollection.userInterfaceStyle == .dark ? .dark : .light),
                    action: { [weak self, weak view] in
                        guard let self, let view, let next = NoteMarkup.toggled(view.text ?? "", prefixAt: at) else { return }
                        view.text = next
                        self.parent.text = next
                        self.parent.selection = view.selectedRange
                    }
                )
            }
        }

        static func revealCaret(in textView: UITextView) {
            DispatchQueue.main.async { [weak textView] in
                guard let textView, textView.isFirstResponder,
                      let end = textView.selectedTextRange?.end else { return }
                var ancestor = textView.superview
                while let candidate = ancestor, !(candidate is UIScrollView) { ancestor = candidate.superview }
                guard let scrollView = ancestor as? UIScrollView else { return }
                let caret = textView.caretRect(for: end)
                let rect = textView.convert(caret, to: scrollView).insetBy(dx: 0, dy: -12)
                scrollView.scrollRectToVisible(rect, animated: false)
            }
        }

        func textViewDidChange(_ textView: UITextView) {
            parent.text = textView.text ?? ""
            parent.selection = textView.selectedRange
            Self.revealCaret(in: textView)
            publishCaret(textView)
        }

        func textViewDidChangeSelection(_ textView: UITextView) {
            parent.selection = textView.selectedRange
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
            guard scrollObservation == nil else { return }
            var ancestor = textView.superview
            while let candidate = ancestor, !(candidate is UIScrollView) { ancestor = candidate.superview }
            guard let scrollView = ancestor as? UIScrollView else { return }
            scrollObservation = scrollView.observe(\.contentOffset, options: []) { [weak self, weak textView] _, _ in
                guard let self, let textView else { return }
                self.publishCaret(textView)
            }
        }
    }
}

struct NoteEditorCanvasView: View {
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
    @State private var bodySelection = NSRange(location: 0, length: 0)
    @State private var lastEmittedTitle: String
    @State private var lastEmittedBody: String
    @State private var sync = NoteEditorSync()
    @State private var lastTrigger: NoteTriggerDetector.Match?
    @State private var caretRect: CGRect?
    @FocusState private var focusedField: Field?
    @State private var bodyEditing = false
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
        _lastEmittedTitle = State(initialValue: editor.title)
        _lastEmittedBody = State(initialValue: editor.body)
    }

    private var mentionListOpen: Bool {
        editor.hasSuggest && (!editor.suggest.candidates.isEmpty || !editor.suggest.unavailable.isEmpty)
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

                if editor.hasAutosave {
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
        }
        .scrollDismissesKeyboard(.interactively)
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if !editor.readOnly {
                VStack(spacing: 0) {
                    if missingShown {
                        missingBar
                    }
                    formattingBar
                }
                .readableColumn()
            }
        }
        .overlay(alignment: .topLeading) { suggestionOverlay }
        .modifier(OptionalIdentifier(identifier: editor.selectorID))
        .onAppear {
            if editor.focused && !editor.readOnly {
                if localTitle.isEmpty && !editor.bodyOnly {
                    focusedField = .title
                } else {
                    if editor.bodyOnly { bodySelection = NSRange(location: (localBody as NSString).length, length: 0) }
                    bodyEditing = true
                }
            }
        }
        .onChange(of: localTitle) { _, _ in
            emitEditIfNeeded()
        }
        .onChange(of: localBody) { _, _ in
            let edited = emitEditIfNeeded()
            emitTriggerIfNeeded(afterEdit: edited)
        }
        .onChange(of: bodySelection) { _, _ in
            emitTriggerIfNeeded(afterEdit: false)
        }
        .onChange(of: editor.rev) { _, _ in
            adoptRemoteIfNeeded()
        }
        .onChange(of: editor.title) { _, _ in
            adoptRemoteIfNeeded()
        }
        .onChange(of: editor.body) { _, _ in
            adoptRemoteIfNeeded()
        }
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
            tagChipsView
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
    private var tagChipsView: some View {
        if editor.hasTags, let callbacks {
            RoomTagsBlock(tags: editor.tags, callbacks: callbacks, inset: false)
                .accessibilityIdentifier("note-editor-tags")
        }
    }

    private var editableContent: some View {
        VStack(alignment: .leading, spacing: 10) {
            if !editor.bodyOnly {
                TextField("", text: $localTitle, axis: .vertical)
                    .focused($focusedField, equals: .title)
                    .kitType(.hero)
                    .foregroundStyle(Surface.ink)
                    .submitLabel(.next)
                    .onSubmit { bodyEditing = true }
                    .accessibilityLabel(KitWords.NOTE_EDITOR_TITLE)
                    .accessibilityIdentifier("\(editor.selectorID)-title")
            }

            tagChipsView
            if !bodyEditing && !localBody.isEmpty && !editor.rich.isEmpty && localBody == editor.body {
                KitRichText(lines: editor.rich, onTap: onTap)
                    .frame(maxWidth: .infinity, minHeight: 220, alignment: .topLeading)
                    .contentShape(Rectangle())
                    .onTapGesture {
                        bodySelection = NSRange(location: (localBody as NSString).length, length: 0)
                        bodyEditing = true
                    }
                    .accessibilityIdentifier("\(editor.selectorID)-rendered")
            } else {
                NoteBodyTextEditor(
                    text: $localBody,
                    selection: $bodySelection,
                    isFocused: $bodyEditing,
                    accessibilityID: "\(editor.selectorID)-body",
                    caret: $caretRect
                )
                    .frame(maxWidth: .infinity, minHeight: 220, alignment: .topLeading)
                    .accessibilityLabel(editor.bodyOnly ? KitWords.DOC_EDITOR_BODY : KitWords.NOTE_EDITOR_BODY)
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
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
                        action: { onTap(autosave.reloadSelectorID) }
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
                    .kitType(.row)
                    .fontWeight(.semibold)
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
        HStack(spacing: 0) {
            formatButton(action: .checklist, iconKey: "ListChecks", label: KitWords.NOTE_FORMAT_CHECKLIST)
            Spacer()
            Menu {
                styleItem(.heading, KitWords.NOTE_FORMAT_HEADING)
                styleItem(.bullet, KitWords.NOTE_FORMAT_BULLET_LIST)
                styleItem(.bold, KitWords.NOTE_FORMAT_BOLD)
                styleItem(.italic, KitWords.NOTE_FORMAT_ITALIC)
                styleItem(.code, KitWords.NOTE_FORMAT_CODE)
                styleItem(.wikilink, KitWords.NOTE_FORMAT_LINK)
            } label: {
                Text("Aa")
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                    .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
            }
            .accessibilityLabel(KitWords.NOTE_FORMAT_STYLE)
            .accessibilityIdentifier("note-format-style")
            Spacer()
            textKey("@", KitWords.NOTE_FORMAT_MENTION, "note-format-\(NoteMarkdownFormat.Action.mention.rawValue)") {
                applyFormat(.mention)
            }
            Spacer()
            textKey("#", KitWords.NOTE_ADD_TAG, "note-format-tag") { applyFormat(.tag) }
            Spacer()
            barKey("ChevronDown", KitWords.NOTE_HIDE_KEYBOARD, "note-format-hide") {
                UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 2)
        .background(Surface.card, in: Capsule())
        .overlay(Capsule().strokeBorder(Surface.border, lineWidth: 1))
        .shadow(color: .black.opacity(0.08), radius: 8, y: 2)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 6)
    }

    private func textKey(_ glyph: String, _ label: String, _ identifier: String, press: @escaping () -> Void) -> some View {
        Button(action: press) {
            Text(glyph)
                .kitType(.row)
                .fontWeight(.semibold)
                .foregroundStyle(Surface.ink)
                .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier(identifier)
    }

    private func styleItem(_ action: NoteMarkdownFormat.Action, _ label: String) -> some View {
        Button(label) { applyFormat(action) }
            .accessibilityIdentifier("note-format-\(action.rawValue)")
    }

    private func barKey(_ iconKey: String, _ label: String, _ identifier: String, press: @escaping () -> Void) -> some View {
        Button(action: press) {
            CentraidIconView(iconKey: iconKey, tint: Surface.ink, size: 17)
                .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier(identifier)
    }

    private func formatButton(
        action: NoteMarkdownFormat.Action,
        iconKey: String,
        label: String
    ) -> some View {
        Button { applyFormat(action) } label: {
            CentraidIconView(iconKey: iconKey, tint: Surface.ink, size: 17)
                .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier("note-format-\(action.rawValue)")
    }


    private func applyFormat(_ action: NoteMarkdownFormat.Action) {
        guard !editor.readOnly else { return }
        let edit = NoteMarkdownFormat.apply(action, to: localBody, selection: bodySelection)
        localBody = edit.text
        bodySelection = edit.selection
        bodyEditing = true
    }

    private func adoptRemoteIfNeeded() {
        guard sync.shouldAdopt(
            remoteTitle: editor.title,
            remoteBody: editor.body,
            remoteRev: editor.rev,
            localTitle: localTitle,
            localBody: localBody
        ) else { return }
        let caret = NoteCaret.after(replacing: localBody, with: editor.body)
        lastEmittedTitle = editor.title
        lastEmittedBody = editor.body
        localTitle = editor.title
        bodySelection = NSRange(location: caret, length: 0)
        localBody = editor.body
    }

    @discardableResult
    private func emitEditIfNeeded() -> Bool {
        guard !editor.readOnly else { return false }
        guard localTitle != lastEmittedTitle || localBody != lastEmittedBody else { return false }
        lastEmittedTitle = localTitle
        lastEmittedBody = localBody
        let seq = sync.nextSeq(after: editor.rev)
        guard !editor.selectorID.isEmpty else { return false }
        var edited = Centraid_Core_V1_RoomNoteEdited()
        edited.title = localTitle
        edited.body = localBody
        edited.seq = seq
        edited.baseRevisionID = editor.baseRevisionID
        edited.caret = UInt32(clamping: bodySelection.location)
        var event = Centraid_Core_V1_RoomCanvasEvent()
        event.selectorID = editor.selectorID
        event.kind = .noteEdit(edited)
        onCanvas(event)
        return true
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
