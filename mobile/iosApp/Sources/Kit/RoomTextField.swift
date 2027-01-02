import SwiftUI

extension Binding where Value: Sendable {
    /// Hands over each keystroke as it is made. `onChange` runs at most once a frame, so the last letters
    /// of quick typing never reached the core.
    @MainActor
    func onTyping(_ act: @escaping @MainActor (Value) -> Void) -> Binding<Value> {
        Binding(get: { wrappedValue }, set: { next in
            wrappedValue = next
            act(next)
        })
    }
}

struct RoomTextSync: Equatable, Sendable {
    private(set) var lastSentSeq: UInt64 = 0
    /// The newest text the core was told or the field took from it.
    private(set) var sent: String?

    mutating func nextSeq() -> UInt64 {
        lastSentSeq &+= 1
        return lastSentSeq
    }

    mutating func send(_ text: String) -> UInt64 {
        sent = text
        return nextSeq()
    }

    mutating func adopted(_ remote: String) {
        sent = remote
    }

    /// What a field drawn on screen (again) shows. While its own edits are unanswered the core's value is an
    /// older one, so the typing stays and is said `again`: the page may have dropped it.
    mutating func appear(remoteValue: String, acceptedSeq: UInt64) -> (text: String, again: UInt64?) {
        if let sent, acceptedSeq < lastSentSeq { return (sent, send(sent)) }
        resume(after: acceptedSeq)
        sent = remoteValue
        return (remoteValue, nil)
    }

    mutating func take(_ remote: String, acceptedSeq: UInt64, shown: String) -> String? {
        guard acceptedSeq >= lastSentSeq else { return nil }
        resume(after: acceptedSeq)
        guard remote != shown else { return nil }
        sent = remote
        return remote
    }

    /// A field drawn again (a new view, the same field) carries on after the edits the core took,
    /// or the core reads each keystroke as stale until the count catches up and drops it.
    mutating func resume(after acceptedSeq: UInt64) {
        lastSentSeq = max(lastSentSeq, acceptedSeq)
    }

    /// The field now shows what the core holds and nothing is in flight: no edit to send.
    func isEcho(_ value: String, remoteValue: String, acceptedSeq: UInt64) -> Bool {
        value == remoteValue && acceptedSeq >= lastSentSeq
    }

    func shouldAdopt(remoteValue: String, acceptedSeq: UInt64, localText: String) -> Bool {
        remoteValue != localText && acceptedSeq >= lastSentSeq
    }
}

/// Each field's typing, held by the room so a view drawn anew carries on from what the member typed.
final class RoomTyping {
    var fields: [String: RoomTextSync] = [:]
    var search: RoomSearchDraft?
}

private struct RoomTypingKey: EnvironmentKey {
    static var defaultValue: RoomTyping? { nil }
}

/// Scrolls the page as little as it takes to show the view with this id.
struct RoomReveal: Sendable {
    let show: @MainActor @Sendable (String) -> Void
}

private struct RoomRevealKey: EnvironmentKey {
    static var defaultValue: RoomReveal? { nil }
}

private struct RoomPageHeightKey: EnvironmentKey {
    static let defaultValue: CGFloat = 0
}

extension EnvironmentValues {
    var roomPageHeight: CGFloat {
        get { self[RoomPageHeightKey.self] }
        set { self[RoomPageHeightKey.self] = newValue }
    }

    var roomReveal: RoomReveal? {
        get { self[RoomRevealKey.self] }
        set { self[RoomRevealKey.self] = newValue }
    }

    var roomTyping: RoomTyping? {
        get { self[RoomTypingKey.self] }
        set { self[RoomTypingKey.self] = newValue }
    }
}

extension Centraid_Core_V1_RoomInlineText {
    var canEdit: Bool {
        guard case .text? = field.input else { return false }
        return !field.selectorID.isEmpty && !finishSelectorID.isEmpty
    }
}

struct RoomInlineEditor<Label: View>: View {
    let edit: Centraid_Core_V1_RoomInlineText
    let type: KitType
    var inset: CGFloat = 0
    let onTap: (String) -> Void
    let onChange: RoomValueChange
    @ViewBuilder let label: () -> Label

    @State private var editing = false
    @State private var pending: UInt64?
    @State private var statusHeight: CGFloat = 0
    @Environment(\.scenePhase) private var phase
    @Environment(\.roomReveal) private var reveal
    @Environment(\.roomPageHeight) private var pageHeight

    var body: some View {
        let field = edit.field
        let statusID = "\(field.selectorID)-autosave"
        let showsStatus = editing && !edit.autosave.label.isEmpty
        VStack(alignment: .leading, spacing: 4) {
            if editing {
                RoomTextField(
                    selectorID: field.selectorID, label: field.label, hint: field.hint,
                    error: field.error, focusedOnAppear: true, text: field.text,
                    onEdit: { seq, text in
                        onChange(field.selectorID, seq, .text(text))
                        if !edit.autosaveSelectorID.isEmpty { pending = seq }
                    },
                    bare: true, onTap: onTap, onSend: { _ in },
                    inlineType: type, onFinish: finish
                )
                .environment(\.roomLabelHidden, true)
                .padding(.horizontal, inset)
                .id(field.selectorID)
            } else {
                Button { editing = true } label: {
                    label()
                        .padding(.horizontal, inset)
                        .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
                        .contentShape(Rectangle())
                }
                .buttonStyle(KitRowPress())
                .accessibilityIdentifier(field.selectorID)
                if !field.error.isEmpty {
                    Text(field.error).kitType(.meta).foregroundStyle(StateColor.red.text)
                        .padding(.horizontal, inset)
                }
            }
            if edit.hasAutosave {
                RoomAutosaveRow(autosave: edit.autosave, onTap: onTap, inset: inset)
                    .id(statusID)
            }
        }
        .onGeometryChange(for: CGFloat.self) { proxy in
            showsStatus ? proxy.size.height.rounded(.up) : 0
        } action: { height in
            defer { statusHeight = height }
            // Once the editor exceeds the viewport, let the text control follow the caret.
            guard height > statusHeight, pageHeight == 0 || height <= pageHeight else { return }
            reveal?.show(statusID)
        }
        .background {
            if editing {
                DismissOnTapOutside(armed: true) {
                    // Let a tapped Back button commit the field and carry its Undo to the list.
                    DispatchQueue.main.async { finish() }
                }
            }
        }
        .onChange(of: field.text.rev) { _, _ in
            // Picking a mention changes the text in the core without another keystroke.
            if editing, pending == nil, edit.autosave.phase == .dirty, !edit.autosaveSelectorID.isEmpty {
                pending = field.text.acceptedSeq
            }
        }
        .task(id: pending) {
            guard let seq = pending else { return }
            do { try await Task.sleep(for: .milliseconds(400)) } catch { return }
            guard editing, seq == pending, !edit.autosaveSelectorID.isEmpty else { return }
            pending = nil
            onTap(edit.autosaveSelectorID)
        }
        .onChange(of: phase) { _, now in
            if now == .background { finish() }
        }
    }

    private func finish() {
        guard editing else { return }
        pending = nil
        editing = false
        onTap(edit.finishSelectorID)
    }
}

struct RoomTextField: View {
    let selectorID: String
    let label: String
    let hint: String
    var note: String = ""
    var infoSelectorID: String = ""
    var infoLabel: String = ""
    let error: String
    let focusedOnAppear: Bool
    let text: Centraid_Core_V1_RoomText
    let onEdit: (UInt64, String) -> Void
    var suffix: String = ""
    var preview: Centraid_Core_V1_RoomGlyph?
    var prominent = false
    var bare = false
    var centred = false
    var quiet = false
    var drawsSuggestions = true
    let onTap: (String) -> Void
    let onSend: (UInt64) -> Void
    var inlineType: KitType?
    var onFinish: (() -> Void)?

    @State private var typed = ""
    @State private var sync = RoomTextSync()
    @State private var initialFocusConsumed = false
    @FocusState private var isFocused: Bool
    @Environment(\.roomCardField) private var inCard
    @Environment(\.roomLabelHidden) private var labelHidden
    @Environment(\.appAccent) private var accent
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.roomTyping) private var typing
    @Environment(\.roomReveal) private var reveal
    @Environment(\.accessibilityVoiceOverEnabled) private var voiceOver

    private var wrapsLine: Bool {
        guard dynamicTypeSize >= Theme.reflowSize else { return false }
        switch text.kind {
        case .line, .unspecified, .UNRECOGNIZED: return true
        default: return false
        }
    }

    private var hasUnit: Bool { !suffix.isEmpty }
    private var unitOnOneLine: Bool { hasUnit && dynamicTypeSize < Theme.reflowSize }
    private var unitWidth: CGFloat { dynamicTypeSize < Theme.reflowSize ? 72 : 160 }

    private var spokenLabel: String {
        let visibleLabel = label.trimmingCharacters(in: .whitespacesAndNewlines)
        if !visibleLabel.isEmpty { return visibleLabel }
        return hint.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var rung: KitType { inlineType ?? (quiet ? .meta : inCard && prominent ? .section : .row) }

    private var returnKey: SubmitLabel {
        if onFinish != nil && text.kind != .paragraph { return .done }
        if text.kind == .search { return .search }
        return text.submitSelectorID.isEmpty ? .return : .next
    }

    private var accessiblePrompt: Text {
        let face = Theme.face(for: CentraidTypeStyle(family: "sans", fontSize: rung.size, lineHeight: rung.lineHeight, weight: 400))
        return Text(hint)
            .font(.custom(face.fontName, size: rung.size, relativeTo: Theme.swiftUITextStyle(forPointSize: rung.size)))
            .foregroundColor(Surface.meta)
    }

    var body: some View {
        if inlineType != nil || (prominent && inCard && !bare) {
            // The caption and padding belong to the title. Keep the native field's
            // selection gestures, VoiceOver actions and any separate controls intact.
            let plainTitle = infoSelectorID.isEmpty && text.chips.isEmpty && !text.hasSuggest
            fieldBody
                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                .id(selectorID)
                .contentShape(Rectangle())
                .simultaneousGesture(
                    TapGesture().onEnded { if !isFocused { isFocused = true } },
                    including: plainTitle && !voiceOver ? .all : .subviews
                )
                .onChange(of: error) { _, message in
                    if !message.isEmpty { reveal?.show(selectorID) }
                }
        } else {
            fieldBody
        }
    }

    private var fieldBody: some View {
        VStack(alignment: .leading, spacing: inCard || !infoSelectorID.isEmpty ? 2 : 6) {
            if !label.isEmpty, !text.row, !unitOnOneLine, !labelHidden, !(inCard && preview != nil && infoSelectorID.isEmpty) {
                Text(label)
                    .kitType(.meta)
                    .foregroundStyle(inCard ? Surface.meta : Surface.body)
                    .accessibilityHidden(true)
            }
            HStack(spacing: infoSelectorID.isEmpty ? 8 : 12) {
            if let preview {
                if infoSelectorID.isEmpty {
                    let hue = KitHue.color(preview.hueKey, scheme: colorScheme) ?? accent.fill
                    ZStack {
                        if preview.icon.isEmpty {
                            Circle().fill(hue).frame(width: 14, height: 14)
                        } else {
                            CentraidIconView(iconKey: preview.icon, tint: hue, size: 22)
                        }
                    }
                    .frame(width: 44, height: 44)
                    .background(Surface.fill, in: Circle())
                    .accessibilityHidden(true)
                } else {
                    KitCheckBox(state: .off, label: "", round: true, tint: accent.fill, action: {})
                        .allowsHitTesting(false)
                        .padding(.vertical, -10)
                        .padding(.horizontal, KitCheckBox.columnInset)
                        .accessibilityHidden(true)
                }
            }
            if unitOnOneLine {
                Text(label).kitType(.row).foregroundStyle(Surface.ink).accessibilityHidden(true)
                Spacer(minLength: 0)
            }
            HStack(spacing: 8) {
                if text.kind == .search {
                    CentraidIconView(iconKey: "Search", tint: Surface.meta, size: 18)
                        .accessibilityHidden(true)
                }
                if text.row {
                    Text(label).kitType(.row).foregroundStyle(Surface.ink).fixedSize()
                }
                inputControl
                    .background(alignment: .leading) {
                        if !text.readWords.isEmpty {
                            RoomReadWords(line: typed, words: text.readWords, tint: accent.tint ?? accent.wash(dark: colorScheme == .dark))
                                .kitType(rung)
                        }
                    }
                    .multilineTextAlignment(text.row ? .trailing : hasUnit || centred ? .center : .leading)
                    .accessibilityIdentifier(selectorID)
                    .accessibilityLabel(spokenLabel)
                    .accessibilityHint(error)
                    .focused($isFocused)
                    .submitLabel(returnKey)
                    .onSubmit(submit)
                    .frame(minHeight: inlineType == nil ? nil : CentraidGeometry.targetMinCoarse)
                if !infoSelectorID.isEmpty {
                    Button {
                        onTap(infoSelectorID)
                    } label: {
                        CentraidIconView(iconKey: "Info", tint: accent.fill, size: 20)
                            .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
                            .contentShape(Rectangle())
                            .padding(.vertical, -10)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(infoLabel)
                    .accessibilityIdentifier(infoSelectorID)
                }
            }
                .kitType(rung)
                .foregroundStyle(quiet ? Surface.meta : Surface.ink)
                .padding(.horizontal, hasUnit ? 8 : inCard || bare ? 0 : 12)
                .padding(.vertical, inlineType != nil ? 0 : text.row ? 4 : inCard || bare ? 2 : 10)
                .frame(minHeight: text.row ? CentraidGeometry.targetMinCoarse : hasUnit ? 36 : inCard || quiet || !infoSelectorID.isEmpty ? 0 : CentraidGeometry.targetMinCoarse, alignment: .leading)
                .background {
                    if hasUnit {
                        RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Surface.fill)
                    } else if !inCard && !bare {
                        RoundedRectangle(cornerRadius: text.compact ? CentraidScale.cardRadius : 10, style: .continuous).fill(Surface.card)
                    }
                }
                .overlay {
                    if !hasUnit && !inCard && !bare && (!text.compact || !error.isEmpty) {
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(
                                error.isEmpty ? Surface.border : StateColor.red.text,
                                lineWidth: CentraidGeometry.hairline
                            )
                    }
                }
                .frame(maxWidth: hasUnit ? unitWidth : .infinity)
            if hasUnit {
                Text(suffix).kitType(.row).foregroundStyle(Surface.ink)
            }
            }
            .padding(.top, infoSelectorID.isEmpty ? 0 : 10)
            if !text.chips.isEmpty {
                KitWrapLayout(spacing: 0, lineSpacing: 0, constrainToWidth: true) {
                    ForEach(text.chips, id: \.removeSelectorID) { chip in
                        RoomTagChip(chip: chip, onTap: onTap)
                    }
                }
                .padding(.leading, infoSelectorID.isEmpty ? 0 : 32 + 12)
            }
            if drawsSuggestions, text.hasSuggest, KitSuggestionList.isOpen(text.suggest) {
                KitSuggestionList(suggest: text.suggest, onTap: onTap)
                    .id("\(selectorID)-suggest")
                    .onAppear { reveal?.show("\(selectorID)-suggest") }
            }
            if !error.isEmpty {
                Text(error)
                    .kitType(.meta)
                    .foregroundStyle(StateColor.red.text)
            } else if !note.isEmpty, !typed.isEmpty {
                Text(note)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .padding(.leading, infoSelectorID.isEmpty ? 0 : 32 + 12)
                    .accessibilityIdentifier("\(selectorID)-note")
            }
        }
        .frame(maxWidth: hasUnit && !unitOnOneLine ? .infinity : nil, alignment: .leading)
        .onAppear {
            if let held = typing?.fields[selectorID] { sync = held }
            let shown = sync.appear(remoteValue: text.value, acceptedSeq: text.acceptedSeq)
            typed = shown.text
            typing?.fields[selectorID] = sync
            if let again = shown.again { onEdit(again, shown.text) }
            if focusedOnAppear && !initialFocusConsumed {
                initialFocusConsumed = true
                isFocused = true
            }
        }
        .onChange(of: typed) { _, next in
            let kept = kept(next)
            if kept != next { typed = kept }
        }
        .onChange(of: text.value) { _, remote in take(remote) }
        .onChange(of: text.acceptedSeq) { _, _ in take(text.value) }
        .onChange(of: isFocused) { _, focused in
            guard let onFinish else { return }
            if focused { reveal?.show(selectorID) } else { onFinish() }
        }
        .onChange(of: focusedOnAppear) { _, now in
            if now {
                initialFocusConsumed = true
                isFocused = true
            }
        }
    }

    private func submit() {
        if let onFinish, text.kind != .paragraph {
            isFocused = false
            onFinish()
            return
        }
        guard !text.submitSelectorID.isEmpty else { return }
        let seq = sync.send("")
        typing?.fields[selectorID] = sync
        typed = ""
        onSend(seq)
        DispatchQueue.main.async { isFocused = true }
    }

    private func edited(_ next: String) {
        let kept = kept(next)
        if sync.sent?.utf8.elementsEqual(kept.utf8) != true {
            let seq = sync.send(kept)
            typing?.fields[selectorID] = sync
            onEdit(seq, kept)
        }
        if wrapsLine, next.contains("\n") { submit() }
    }

    private func take(_ remote: String) {
        let taken = sync.take(remote, acceptedSeq: text.acceptedSeq, shown: typed)
        typing?.fields[selectorID] = sync
        if let taken { typed = taken }
    }

    @ViewBuilder
    private var inputControl: some View {
        let entry = $typed.onTyping(edited)
        switch text.kind {
        case .paragraph:
            TextField("", text: entry, prompt: accessiblePrompt, axis: .vertical)
                .lineLimit(text.lines > 0 ? Int(text.lines)...Int(text.lines) : text.row || quiet || text.compact || inlineType != nil ? 1...Int.max : 3...Int.max)
        case .source:
            TextField("", text: entry, prompt: accessiblePrompt, axis: .vertical)
                .lineLimit(6...)
                .font(.system(.body, design: .monospaced))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled(true)
        case .email:
            TextField("", text: entry, prompt: accessiblePrompt)
                .keyboardType(.emailAddress)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled(true)
        case .phone:
            TextField("", text: entry, prompt: accessiblePrompt)
                .keyboardType(.phonePad)
        case .url:
            TextField("", text: entry, prompt: accessiblePrompt)
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled(true)
        case .number:
            TextField("", text: entry, prompt: accessiblePrompt)
                .keyboardType(.decimalPad)
        case .search:
            TextField("", text: entry, prompt: accessiblePrompt)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled(true)
        case .line, .unspecified, .UNRECOGNIZED:
            if wrapsLine {
                TextField("", text: entry, prompt: accessiblePrompt, axis: .vertical)
                    .lineLimit(1...6)
            } else {
                TextField("", text: entry, prompt: accessiblePrompt)
            }
        }
    }

    private func kept(_ typed: String) -> String {
        let line = wrapsLine ? typed.replacingOccurrences(of: "\n", with: "") : typed
        return Self.limited(line, to: text.maxChars)
    }

    static func limited(_ value: String, to maxChars: UInt32) -> String {
        guard maxChars > 0 else { return value }
        return String(value.unicodeScalars.prefix(Int(maxChars)))
    }
}

/// The tint behind the words the core read from a line, laid out as the field lays out its text. A line
/// longer than the field scrolls inside it, out of step with this, so it goes untinted.
private struct RoomReadWords: View {
    let line: String
    let words: [String]
    let tint: Color

    var body: some View {
        ViewThatFits(in: .horizontal) {
            Text(marked).lineLimit(1).fixedSize()
            Color.clear.frame(width: 0, height: 0)
        }
        .foregroundStyle(.clear)
        .accessibilityHidden(true)
        .allowsHitTesting(false)
    }

    private var marked: AttributedString {
        var marked = AttributedString(line)
        for word in words {
            if let range = marked.range(of: word, options: .backwards) {
                marked[range].backgroundColor = tint
            }
        }
        return marked
    }
}

struct RoomMoneyField: View {
    let selectorID: String
    let label: String
    let error: String
    let focusedOnAppear: Bool
    let money: Centraid_Core_V1_RoomMoney
    let onEntry: (UInt64, String) -> Void

    @State private var typed = ""
    @State private var sync = RoomTextSync()
    @FocusState private var isFocused: Bool
    @Environment(\.roomCardField) private var inCard
    @Environment(\.roomTyping) private var typing
    @Environment(\.roomStacked) private var stacked
    @Environment(\.roomOneLine) private var oneLine
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    private var figure: KitType { oneLine ? .row : stacked ? .title : .section }
    private var atLineEnd: Bool { oneLine && dynamicTypeSize < Theme.reflowSize }

    var body: some View {
        VStack(alignment: .leading, spacing: inCard ? 0 : 6) {
            if !label.isEmpty, !oneLine {
                Text(label)
                    .kitType(.meta)
                    .foregroundStyle(inCard ? Surface.meta : Surface.body)
                    .accessibilityHidden(true)
            }
            HStack(spacing: symbol.last?.isLetter == true ? 6 : 0) {
                Text(symbol)
                    .kitType(figure)
                    .kitStrong(oneLine)
                    .foregroundStyle(stacked ? Surface.ink : Surface.meta)
                    .accessibilityHidden(true)
                TextField("", text: $typed.onTyping(edited))
                    .keyboardType(.decimalPad)
                    .focused($isFocused)
                    .kitType(figure)
                    .kitStrong(oneLine)
                    .monospacedDigit()
                    .fixedSize(horizontal: atLineEnd, vertical: false)
                    .foregroundStyle(Surface.ink)
                    .accessibilityLabel(label.isEmpty ? money.currency : label)
                    .accessibilityIdentifier(selectorID)
            }
            .padding(.horizontal, inCard ? 0 : 12)
            .padding(.vertical, inCard ? 2 : 10)
            .frame(minWidth: atLineEnd ? 72 : nil, maxWidth: atLineEnd ? nil : .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: atLineEnd ? .trailing : .leading)
            .contentShape(Rectangle())
            .onTapGesture { isFocused = true }
            .background {
                if !inCard { RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Surface.card) }
            }
            .overlay {
                if !inCard {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(
                            error.isEmpty ? Surface.border : StateColor.red.text,
                            lineWidth: CentraidGeometry.hairline
                        )
                }
            }
            if !error.isEmpty {
                Text(error)
                    .kitType(.meta)
                    .foregroundStyle(StateColor.red.text)
            }
        }
        .onAppear {
            if let held = typing?.fields[selectorID] { sync = held }
            // The core counts no edits for an amount, so what was typed here is the newer of the two.
            typed = sync.sent ?? money.entry
            sync.adopted(typed)
            typing?.fields[selectorID] = sync
            if focusedOnAppear { isFocused = true }
        }
    }

    private func edited(_ next: String) {
        guard next != sync.sent else { return }
        let seq = sync.send(next)
        typing?.fields[selectorID] = sync
        onEntry(seq, next)
    }

    private var symbol: String {
        let found = money.display.filter { !$0.isNumber && !".,-−+ \u{00a0}\u{202f}".contains($0) }
        return found.isEmpty ? money.currency : found
    }
}
