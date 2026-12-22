import SwiftUI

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

    /// What a field drawn on screen (again) takes from the core: nil while its own edits are unanswered, when
    /// the core's value is an older one and would overwrite, then be sent back over, the newer typing.
    mutating func appear(remoteValue: String, acceptedSeq: UInt64) -> String? {
        guard acceptedSeq >= lastSentSeq else { return nil }
        resume(after: acceptedSeq)
        sent = remoteValue
        return remoteValue
    }

    /// A keystroke the field shows but has not sent yet outranks any answer.
    func shouldTake(remoteValue: String, acceptedSeq: UInt64, localText: String) -> Bool {
        (sent == nil || localText == sent)
            && shouldAdopt(remoteValue: remoteValue, acceptedSeq: acceptedSeq, localText: localText)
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

    func shouldAdoptSecret(
        remoteValue: String,
        acceptedSeq: UInt64,
        localText: String,
        masked: Bool
    ) -> Bool {
        !masked && shouldAdopt(remoteValue: remoteValue, acceptedSeq: acceptedSeq, localText: localText)
    }
}

/// Each field's typing, held by the room so a view drawn anew carries on from what the member typed.
final class RoomTyping {
    var fields: [String: RoomTextSync] = [:]
}

private struct RoomTypingKey: EnvironmentKey {
    static var defaultValue: RoomTyping? { nil }
}

extension EnvironmentValues {
    var roomTyping: RoomTyping? {
        get { self[RoomTypingKey.self] }
        set { self[RoomTypingKey.self] = newValue }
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
    var quiet = false
    let onTap: (String) -> Void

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

    private var wrapsLine: Bool {
        guard dynamicTypeSize >= Theme.reflowSize else { return false }
        switch text.kind {
        case .line, .unspecified, .UNRECOGNIZED: return true
        default: return false
        }
    }

    private var spokenLabel: String {
        let visibleLabel = label.trimmingCharacters(in: .whitespacesAndNewlines)
        if !visibleLabel.isEmpty { return visibleLabel }
        return hint.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var accessiblePrompt: Text {
        Text(hint).foregroundColor(text.row || quiet ? Surface.meta : Surface.body)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: inCard || !infoSelectorID.isEmpty ? 2 : 6) {
            if !label.isEmpty, !text.row, !labelHidden, !(inCard && preview != nil && infoSelectorID.isEmpty) {
                Text(label)
                    .kitType(.meta)
                    .foregroundStyle(inCard ? Surface.meta : Surface.body)
                    .accessibilityHidden(true)
            }
            if !text.chips.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(Array(text.chips.enumerated()), id: \.offset) { _, chip in
                            RoomChipView(chip: chip, onTap: onTap)
                        }
                    }
                }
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
                        .accessibilityHidden(true)
                }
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
                    .multilineTextAlignment(text.row ? .trailing : .leading)
                    .accessibilityIdentifier(selectorID)
                    .accessibilityLabel(spokenLabel)
                    .accessibilityHint(error)
                    .focused($isFocused)
                    .submitLabel(text.kind == .search ? .search : text.submitSelectorID.isEmpty ? .return : .next)
                    .onSubmit(submit)
                if !infoSelectorID.isEmpty {
                    Button {
                        sendShown()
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
                .kitType(quiet ? .meta : inCard && prominent ? .section : .row)
                .foregroundStyle(quiet ? Surface.meta : Surface.ink)
                .padding(.horizontal, inCard || bare ? 0 : 12)
                .padding(.vertical, text.row ? 4 : inCard || bare ? 2 : 10)
                .frame(minHeight: text.row ? CentraidGeometry.targetMinCoarse : inCard || quiet || !infoSelectorID.isEmpty ? 0 : CentraidGeometry.targetMinCoarse, alignment: .leading)
                .background {
                    if !inCard && !bare {
                        RoundedRectangle(cornerRadius: text.compact ? CentraidScale.cardRadius : 10, style: .continuous).fill(Surface.card)
                    }
                }
                .overlay {
                    if !inCard && !bare && (!text.compact || !error.isEmpty) {
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(
                                error.isEmpty ? Surface.border : StateColor.red.text,
                                lineWidth: CentraidGeometry.hairline
                            )
                    }
                }
                .frame(maxWidth: suffix.isEmpty ? .infinity : 88)
            if !suffix.isEmpty {
                Text(suffix).kitType(.row).foregroundStyle(Surface.ink)
            }
            }
            .padding(.top, infoSelectorID.isEmpty ? 0 : 10)
            if !bare, text.hasSuggest, KitSuggestionList.isOpen(text.suggest) {
                KitSuggestionList(suggest: text.suggest, onTap: onTap)
            }
            if !error.isEmpty {
                Text(error)
                    .kitType(.meta)
                    .foregroundStyle(StateColor.red.text)
            } else if !note.isEmpty, !typed.isEmpty {
                Text(note)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .padding(.leading, infoSelectorID.isEmpty ? 0 : 44 + 12)
                    .accessibilityIdentifier("\(selectorID)-note")
            }
        }
        .onAppear {
            if let held = typing?.fields[selectorID] { sync = held }
            if let next = sync.appear(remoteValue: text.value, acceptedSeq: text.acceptedSeq) {
                typed = next
            } else if typed.isEmpty, let sent = sync.sent {
                typed = sent
            }
            typing?.fields[selectorID] = sync
            if focusedOnAppear && !initialFocusConsumed {
                initialFocusConsumed = true
                isFocused = true
            }
        }
        .onChange(of: typed) { _, next in
            if wrapsLine, next.contains("\n") {
                typed = next.replacingOccurrences(of: "\n", with: "")
                submit()
                return
            }
            let limited = applyLimit(next)
            if limited != next {
                typed = limited
                return
            }
            if limited == sync.sent { return }
            if sync.isEcho(limited, remoteValue: text.value, acceptedSeq: text.acceptedSeq) {
                sync.adopted(limited)
                typing?.fields[selectorID] = sync
                return
            }
            send(limited)
        }
        .onChange(of: text.value) { _, remote in take(remote) }
        .onChange(of: text.acceptedSeq) { _, _ in take(text.value) }
        .onChange(of: focusedOnAppear) { _, now in
            if now {
                initialFocusConsumed = true
                isFocused = true
            }
        }
    }

    /// Return adds what was typed and keeps the keyboard up for the next one.
    private func submit() {
        guard !text.submitSelectorID.isEmpty else { return }
        sendShown()
        onTap(text.submitSelectorID)
        DispatchQueue.main.async { isFocused = true }
    }

    /// A key that acts on the text sends what the field shows first, so a keystroke whose change
    /// has not gone out yet is not left behind.
    private func sendShown() {
        guard typed != sync.sent, typed != text.value else { return }
        send(typed)
    }

    private func send(_ value: String) {
        let seq = sync.send(value)
        typing?.fields[selectorID] = sync
        onEdit(seq, value)
    }

    private func take(_ remote: String) {
        guard sync.shouldTake(remoteValue: remote, acceptedSeq: text.acceptedSeq, localText: typed) else { return }
        sync.adopted(remote)
        typing?.fields[selectorID] = sync
        typed = remote
    }

    @ViewBuilder
    private var inputControl: some View {
        switch text.kind {
        case .paragraph:
            TextField("", text: $typed, prompt: accessiblePrompt, axis: .vertical)
                .lineLimit(text.row || quiet || text.compact ? 1... : 3...)
        case .source:
            TextField("", text: $typed, prompt: accessiblePrompt, axis: .vertical)
                .lineLimit(6...)
                .font(.system(.body, design: .monospaced))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled(true)
        case .email:
            TextField("", text: $typed, prompt: accessiblePrompt)
                .keyboardType(.emailAddress)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled(true)
        case .phone:
            TextField("", text: $typed, prompt: accessiblePrompt)
                .keyboardType(.phonePad)
        case .url:
            TextField("", text: $typed, prompt: accessiblePrompt)
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled(true)
        case .number:
            TextField("", text: $typed, prompt: accessiblePrompt)
                .keyboardType(.decimalPad)
        case .search:
            TextField("", text: $typed, prompt: accessiblePrompt)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled(true)
        case .line, .unspecified, .UNRECOGNIZED:
            if wrapsLine {
                TextField("", text: $typed, prompt: accessiblePrompt, axis: .vertical)
                    .lineLimit(1...6)
            } else {
                TextField("", text: $typed, prompt: accessiblePrompt)
            }
        }
    }

    private func applyLimit(_ value: String) -> String {
        guard text.maxChars > 0, value.count > Int(text.maxChars) else { return value }
        return String(value.prefix(Int(text.maxChars)))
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

    var body: some View {
        VStack(alignment: .leading, spacing: inCard ? 0 : 6) {
            if !label.isEmpty {
                Text(label)
                    .kitType(.meta)
                    .foregroundStyle(inCard ? Surface.meta : Surface.body)
                    .accessibilityHidden(true)
            }
            HStack(spacing: 8) {
                Text(symbol)
                    .kitType(stacked ? .title : .section)
                    .foregroundStyle(stacked ? Surface.ink : Surface.meta)
                    .accessibilityHidden(true)
                TextField("", text: $typed)
                    .keyboardType(.decimalPad)
                    .focused($isFocused)
                    .kitType(stacked ? .title : .section)
                    .monospacedDigit()
                    .foregroundStyle(Surface.ink)
                    .accessibilityLabel(label.isEmpty ? money.currency : label)
                    .accessibilityIdentifier(selectorID)
            }
            .padding(.horizontal, inCard ? 0 : 12)
            .padding(.vertical, inCard ? 2 : 10)
            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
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
        .onChange(of: typed) { _, next in
            guard next != sync.sent else { return }
            let seq = sync.send(next)
            typing?.fields[selectorID] = sync
            onEntry(seq, next)
        }
    }

    private var symbol: String {
        let found = money.display.filter { !$0.isNumber && !".,-−+ \u{00a0}\u{202f}".contains($0) }
        return found.isEmpty ? money.currency : found
    }
}
