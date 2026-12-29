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
    /// A key the core has not answered yet. It may move the caret and leave the words as they were.
    private var formatting = false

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
        formatting = false
        lastSentSeq &+= 1
        var edited = Centraid_Core_V1_RoomNoteEdited()
        edited.title = title
        edited.body = body
        edited.seq = lastSentSeq
        edited.rev = rev
        edited.caret = UInt32(clamping: selection.location)
        return edited
    }

    mutating func format(_ format: Centraid_Core_V1_RoomNoteFormat, selection: NSRange) -> Centraid_Core_V1_RoomNoteFormatted {
        formatting = true
        lastSentSeq &+= 1
        return .with {
            $0.format = format
            $0.start = UInt32(clamping: selection.location)
            $0.end = UInt32(clamping: NSMaxRange(selection))
            $0.seq = lastSentSeq
            $0.rev = rev
        }
    }

    /// Whether the page now shows the core's words: never an answer to an earlier edit, and never a change
    /// from outside while the member is writing.
    mutating func takes(_ editor: Centraid_Core_V1_RoomNoteEditor, writing: Bool) -> Bool {
        guard editor.acceptedSeq >= lastSentSeq, editor.rev == rev || !writing else { return false }
        guard formatting || editor.rev != rev || editor.title != title || editor.body != body else { return false }
        self = NoteEditorSync(editor)
        return true
    }
}

extension Centraid_Core_V1_RoomNoteEditor {
    func showsSuggestions(bodyFocused: Bool) -> Bool {
        bodyFocused && !readOnly && hasSuggest && (!suggest.candidates.isEmpty || !suggest.unavailable.isEmpty)
    }

    var selection: NSRange? {
        guard hasCaret else { return nil }
        let length = body.utf16.count
        let start = min(Int(caret), length)
        return NSRange(location: start, length: hasCaretEnd ? max(min(Int(caretEnd), length) - start, 0) : 0)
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

    @State private var localTitle: String
    @State private var page: NotePage
    @State private var spot: NoteSpot
    @State private var selection: NSRange
    @State private var sync: NoteEditorSync
    @State private var lastTrigger: NoteTriggerDetector.Match?
    @State private var caretRect: CGRect?
    @State private var titleSelection = NSRange(location: 0, length: 0)
    @State private var titleEditing = false
    @State private var bodyEditing = false
    @State private var steps = false
    @State private var history = NoteHistory()
    @State private var writesOnAfterSheet = false
    @State private var keyboardUp = false
    @State private var places = ProsePlaces()
    @State private var typing = NoteTyping()
    @State private var turn = 0
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.pageAsks) private var asks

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
        let page = NotePage(editor)
        let selection = editor.selection ?? NSRange(location: page.end, length: 0)
        _page = State(initialValue: page)
        _selection = State(initialValue: selection)
        _spot = State(initialValue: page.spot(at: selection.location))
        _sync = State(initialValue: NoteEditorSync(editor))
    }

    private var chipStyles: [String: NoteChipStyle] { NoteChipStyle.map(editor.rich) }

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
            caret: selection.location, mentionOpen: mentionListOpen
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
            .environment(\.tableBleed, CentraidGeometry.pageMargin)
            .readableColumn()
            .keepsPlace()
        }
        .modifier(OptionalIdentifier(identifier: editor.selectorID))
        .pageFades()
        .scrollDismissesKeyboard(.interactively)
        .onTapGesture(coordinateSpace: .global) { point in
            if !editor.readOnly, point.y > places.frame.maxY { writeBelow() }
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
        .onChange(of: selection) { _, _ in
            emitTriggerIfNeeded(afterEdit: false)
        }
        .onChange(of: editor, initial: true) { _, _ in
            history.show(undo: editor.undo, redo: editor.redo, press: step)
            takeFromCore()
        }
        .preference(key: NoteHistoryShown.self, value: historyShown)
        .onChange(of: writing) { _, _ in takeFromCore() }
        .onChange(of: asks) { _, asks in
            guard !asks else { return }
            takeFromCore()
            writesOnAfterSheet = false
        }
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
            } else if !page.body.isEmpty {
                Text(page.body)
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
                ZStack(alignment: .topLeading) {
                    if localTitle.isEmpty {
                        Text(KitWords.NOTE_EDITOR_TITLE)
                            .kitType(.hero)
                            .foregroundStyle(Surface.meta)
                            .onTapGesture {
                                bodyEditing = false
                                titleEditing = true
                            }
                            .accessibilityHidden(true)
                    }
                    titleWords.accessibilityLabel(KitWords.NOTE_EDITOR_TITLE)
                }
            }

            tagChipsView(titleGap: 10)
            if !bodyEditing && !page.body.isEmpty && !editor.rich.isEmpty && page.body == editor.body {
                KitRichText(lines: editor.rich, places: places, onTap: onTap)
                    .frame(maxWidth: .infinity, minHeight: Self.leastHeight, alignment: .topLeading)
                    .modifier(KitEditProse(lines: editor.rich, label: bodyLabel, places: places) { tap in
                        if let tap { write(at: tap) } else { writeBelow() }
                    })
                    .accessibilityIdentifier("\(editor.selectorID)-rendered")
            } else {
                writtenParts
            }
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { places.frame = $0 }
        .padding(.horizontal, CentraidGeometry.pageMargin)
    }

    private var titleWords: NoteBodyTextEditor {
        NoteBodyTextEditor(
            text: localTitle,
            selection: titleEditing ? titleSelection : nil,
            onEdit: { typed, place in
                localTitle = typed
                titleSelection = place
                turn = typing.next()
                sendEdit()
            },
            onSelect: { place in
                guard place != titleSelection else { return }
                titleSelection = place
                turn = typing.next()
            },
            onNext: { write(at: 0) },
            isFocused: Binding(get: { titleEditing }, set: { on in
                titleEditing = on
                if on { bodyEditing = false }
            }),
            elsewhere: bodyEditing,
            accessibilityID: "\(editor.selectorID)-title",
            caret: .constant(nil),
            words: .title,
            typing: typing,
            turn: turn,
            answered: editor.acceptedSeq,
            history: history
        )
    }

    private func write(at place: Int) {
        spot = page.spot(at: place)
        selection = NSRange(location: place, length: 0)
        bodyEditing = true
    }

    private func write(at tap: ProseTap) {
        guard let place = page.place(tap, on: editor.rich[tap.line]) else { return writeBelow() }
        places.tap = ProseTap(line: place.line, words: tap.words, point: tap.point, top: tap.top)
        spot = place.spot
        selection = NSRange(location: place.end, length: 0)
        bodyEditing = true
    }

    private func write(in cell: NoteSpot, at point: CGPoint) {
        places.tap = ProseTap(line: 0, words: "", point: point, top: nil)
        spot = cell
        selection = page.place(NSRange(location: page.words(cell).utf16.count, length: 0), in: cell)
        bodyEditing = true
    }

    private func writeBelow() {
        if page.endsInWords { write(at: page.length) } else { format(.writeBelow) }
    }

    private static let leastHeight: CGFloat = 220

    private var bodyLabel: String { editor.bodyOnly ? KitWords.DOC_EDITOR_BODY : KitWords.NOTE_EDITOR_BODY }

    private var writtenParts: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(page.parts.indices, id: \.self) { index in
                part(index)
                    .padding(.top, index == 0 ? 0 : KitRichText.blockGap(apart: page.apart(before: index)))
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    @ViewBuilder
    private func part(_ index: Int) -> some View {
        let part = page.parts[index]
        switch part.kind {
        case .table:
            let cell = spot.part == index ? spot : NoteSpot(part: index)
            let writes = bodyEditing && spot.part == index
            KitRichTable(
                table: part.table, spot: cell, writes: writes,
                written: writes ? NoteMarkup.drawn(page.words(cell), caret: page.words(selection, in: cell)) : "",
                onTap: onTap, onCell: write(in:at:)
            ) {
                words(cell, .cell(
                    heading: cell.row == 0, align: part.table.aligns.indices.contains(cell.column) ? part.table.aligns[cell.column] : .start
                ))
                .accessibilityLabel(page.heading(cell).isEmpty ? bodyLabel : page.heading(cell))
            }
        case .code:
            KitRichCode(code: part.code, onTap: onTap) {
                words(NoteSpot(part: index), .code).accessibilityLabel(part.code.label)
            }
        case .picture:
            KitRichPicture(picture: part.picture, onTap: onTap)
        default:
            words(NoteSpot(part: index), .text)
                .overlay(alignment: .topLeading) {
                    if page.body.isEmpty {
                        Text(KitWords.NOTE_EDITOR_BODY_HINT)
                            .kitType(.row)
                            .foregroundStyle(Surface.meta)
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                    }
                }
                .accessibilityLabel(bodyLabel)
        }
    }

    private func words(_ here: NoteSpot, _ kind: NoteWords) -> NoteBodyTextEditor {
        let part = page.kind(here)
        return NoteBodyTextEditor(
            text: page.words(here),
            selection: spot == here ? page.words(selection, in: here) : nil,
            onEdit: { write($0, $1, in: here) },
            onSelect: {
                let place = page.place($0, in: here)
                if spot == here, place != selection { select(place) }
            },
            onNext: { format(.nextCell) },
            onBack: { back(from: here, at: $0) },
            isFocused: Binding(get: { bodyEditing && spot == here }, set: { on in
                if on {
                    spot = here
                    bodyEditing = true
                    titleEditing = false
                } else if spot == here, page.kind(here) == part {
                    bodyEditing = false
                }
            }),
            elsewhere: titleEditing || (bodyEditing && spot != here),
            accessibilityID: here.part == 0 && kind == .text ? "\(editor.selectorID)-body" : "\(editor.selectorID)-body-\(here.part)",
            caret: $caretRect,
            words: kind,
            chipStyles: chipStyles,
            places: places,
            continuesLists: !editor.bodyOnly,
            minHeight: page.parts.count == 1 && kind == .text ? Self.leastHeight : 0,
            typing: typing,
            turn: turn,
            answered: editor.acceptedSeq,
            history: history
        )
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
                            titleEditing = false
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

    private var acting: (spot: NoteSpot, selection: NSRange) {
        if bodyEditing || page.kind(spot) == .text { return (spot, selection) }
        return (page.spot(at: page.end), NSRange(location: page.end, length: 0))
    }

    private var formattingBar: some View {
        let (spot, selection) = acting
        let place = NoteMarkdownFormat.place(page, spot, selection)
        return NoteToolbar(
            keys: editor.keys.first { $0.place == place }?.keys ?? [],
            inForce: NoteMarkdownFormat.inForce(page, spot, selection),
            idle: NoteMarkdownFormat.idle(page, spot, selection),
            hides: keyboardUp,
            press: format
        )
        .equatable()
    }

    private func format(_ format: Centraid_Core_V1_RoomNoteFormat) {
        self.format(format, at: acting)
    }

    private func format(_ format: Centraid_Core_V1_RoomNoteFormat, at place: (spot: NoteSpot, selection: NSRange)) {
        guard !editor.readOnly, !editor.selectorID.isEmpty else { return }
        let (spot, selection) = place
        typing.finishComposing()
        let asked = sync.format(format, selection: selection)
        send(.noteFormat(asked))
        guard format != .link, format != .insertPhoto else {
            writesOnAfterSheet = true
            return
        }
        typing.wait(for: asked.seq)
        self.spot = spot
        self.selection = selection
        bodyEditing = true
    }

    private func back(from spot: NoteSpot, at place: Int) -> Bool {
        switch page.kind(spot) {
        case .text where page.joinsAbove(spot, from: place): break
        case .code where page.words(spot).isEmpty: break
        default: return false
        }
        format(.back, at: (spot, page.place(NSRange(location: 0, length: 0), in: spot)))
        return true
    }

    private var writing: Bool { bodyEditing || titleEditing }

    private var historyShown: NoteHistoryKeys.Shown? {
        guard writing, !editor.readOnly, editor.hasUndo, editor.hasRedo else { return nil }
        return NoteHistoryKeys.Shown(undo: editor.undo, redo: editor.redo, history: history)
    }

    private func step(_ key: NoteHistory.Key) {
        guard !editor.readOnly, !editor.selectorID.isEmpty else { return }
        typing.finishComposing()
        let asked = sync.format(key.format, selection: selection)
        send(.noteFormat(asked))
        steps = true
        typing.wait(for: asked.seq)
        // Shake asks first, and the question takes the keyboard.
        if !writing { bodyEditing = true }
    }

    /// The caret goes to the words a step brought back.
    private func follow(from title: String, _ body: String) {
        guard steps else { return }
        steps = false
        let bodyChanged = body != page.body
        let titleChanged = title != localTitle
        if titleChanged {
            let end = NoteCaret.after(replacing: title, with: localTitle)
            titleSelection = NSRange(location: end, length: 0)
        }
        guard bodyChanged || titleChanged else { return }
        bodyEditing = bodyChanged
        titleEditing = !bodyChanged
    }

    private func takeFromCore() {
        if sync.takes(editor, writing: writing) {
            let old = page.body
            let title = localTitle
            page = NotePage(editor)
            localTitle = editor.title
            if let taken = editor.selection {
                selection = taken
            } else if old != editor.body {
                selection = NSRange(location: NoteCaret.after(replacing: old, with: editor.body), length: 0)
            }
            spot = page.spot(at: selection.location)
            follow(from: title, old)
            if writesOnAfterSheet, editor.hasCaret, old != editor.body {
                writesOnAfterSheet = false
                bodyEditing = true
            }
        } else if page.body == editor.body {
            page.read(editor.parts, writing: spot)
            spot = page.spot(at: selection.location, near: spot)
        }
    }

    private func write(_ words: String, _ place: NSRange, in spot: NoteSpot) {
        let old = page
        page.write(words, at: spot)
        self.spot = spot
        select(page.place(place, in: spot))
        guard page.body != old.body else { return }
        let seq = sendEdit()
        if let seq, page.opensOrLeavesCode(spot, words: old.words(spot), caret: place.location) { typing.wait(for: seq) }
        emitTriggerIfNeeded(afterEdit: true)
    }

    private func select(_ place: NSRange) {
        selection = place
        turn = typing.next()
    }

    @discardableResult
    private func sendEdit() -> UInt64? {
        guard !editor.readOnly, !editor.selectorID.isEmpty,
              let edited = sync.edit(
                  title: NoteTitle.oneParagraph(localTitle), body: page.body, selection: selection
              ) else { return nil }
        send(.noteEdit(edited))
        return edited.seq
    }

    private func send(_ kind: Centraid_Core_V1_RoomCanvasEvent.OneOf_Kind) {
        onCanvas(.with {
            $0.selectorID = editor.selectorID
            $0.kind = kind
        })
    }

    private func emitTriggerIfNeeded(afterEdit: Bool) {
        guard !editor.readOnly, !editor.selectorID.isEmpty else { return }
        let next = page.kind(spot) == .code ? nil
            : NoteTriggerDetector.detect(in: page.words(spot), cursor: page.words(selection, in: spot).location)
        // An edit closes the core's sheet, so an open trigger is sent again after every edit.
        guard next != lastTrigger || (afterEdit && next != nil) else { return }
        lastTrigger = next
        var triggered = Centraid_Core_V1_RoomNoteTriggered()
        triggered.trigger = next?.trigger ?? ""
        triggered.query = next?.query ?? ""
        send(.noteTrigger(triggered))
    }
}
