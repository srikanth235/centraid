import SwiftUI

struct RoomTextSync: Equatable, Sendable {
    private(set) var lastSentSeq: UInt64 = 0

    mutating func nextSeq() -> UInt64 {
        lastSentSeq &+= 1
        return lastSentSeq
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
    let onTap: (String) -> Void

    @State private var typed = ""
    @State private var sync = RoomTextSync()
    @State private var initialFocusConsumed = false
    @FocusState private var isFocused: Bool
    @Environment(\.roomCardField) private var inCard
    @Environment(\.appAccent) private var accent
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var lastSent = ""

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
        Text(hint).foregroundColor(Surface.body)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: inCard ? 2 : 6) {
            if !label.isEmpty {
                Text(label)
                    .kitType(.meta)
                    .foregroundStyle(inCard ? Surface.meta : Surface.body)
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
            HStack(spacing: 8) {
            if let preview {
                CentraidIconView(iconKey: preview.icon, tint: .white, size: 20)
                    .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                    .background(KitHue.color(preview.hueKey, scheme: colorScheme) ?? accent.fill, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                    .accessibilityHidden(true)
            }
            HStack(spacing: 8) {
                if text.kind == .search {
                    CentraidIconView(iconKey: "Search", tint: Surface.meta, size: 18)
                        .accessibilityHidden(true)
                }
                inputControl
                    .accessibilityIdentifier(selectorID)
                    .accessibilityLabel(spokenLabel)
                    .focused($isFocused)
                    .submitLabel(text.kind == .search ? .search : text.submitSelectorID.isEmpty ? .return : .next)
                    .onSubmit(submit)
                if !infoSelectorID.isEmpty {
                    Button {
                        sendShown()
                        onTap(infoSelectorID)
                    } label: {
                        CentraidIconView(iconKey: "Info", tint: accent.fill, size: 20)
                            .frame(minWidth: 32, minHeight: 32)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(infoLabel)
                    .accessibilityIdentifier(infoSelectorID)
                }
            }
                .kitType(inCard && prominent ? .section : .row)
                .fontWeight(inCard && prominent ? .bold : nil)
                .foregroundStyle(Surface.ink)
                .padding(.horizontal, inCard ? 0 : 12)
                .padding(.vertical, inCard ? 2 : 10)
                .frame(minHeight: inCard ? 0 : CentraidGeometry.targetMinCoarse, alignment: .leading)
                .background {
                    if !inCard {
                        RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Surface.card)
                    }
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
                .frame(maxWidth: suffix.isEmpty ? .infinity : 88)
            if !suffix.isEmpty {
                Text(suffix).kitType(.row).foregroundStyle(Surface.ink)
            }
            }
            if text.hasSuggest, (!text.suggest.candidates.isEmpty || !text.suggest.unavailable.isEmpty) {
                mentionSheet(text.suggest)
            }
            if !error.isEmpty {
                Text(error)
                    .kitType(.meta)
                    .foregroundStyle(StateColor.red.text)
            } else if !note.isEmpty, !typed.isEmpty {
                Text(note)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .accessibilityIdentifier("\(selectorID)-note")
            }
        }
        .onAppear {
            sync.resume(after: text.acceptedSeq)
            typed = text.value
            lastSent = text.value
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
            if sync.isEcho(limited, remoteValue: text.value, acceptedSeq: text.acceptedSeq) { return }
            lastSent = limited
            onEdit(sync.nextSeq(), limited)
        }
        .onChange(of: text.value) { _, remote in
            if sync.shouldAdopt(remoteValue: remote, acceptedSeq: text.acceptedSeq, localText: typed) {
                typed = remote
            }
        }
        .onChange(of: text.acceptedSeq) { _, _ in
            if sync.shouldAdopt(remoteValue: text.value, acceptedSeq: text.acceptedSeq, localText: typed) {
                typed = text.value
            }
        }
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
        guard typed != lastSent, typed != text.value else { return }
        lastSent = typed
        onEdit(sync.nextSeq(), typed)
    }

    private func mentionSheet(_ suggest: Centraid_Core_V1_RoomNoteMentionSuggest) -> some View {
        VStack(spacing: 0) {
            if !suggest.unavailable.isEmpty { Text(suggest.unavailable).kitType(.meta).foregroundStyle(Surface.meta).padding(12) }
            ForEach(suggest.candidates, id: \.selectorID) { candidate in
                let tint = AppAccent(candidate.appKey)
                Button { onTap(candidate.selectorID) } label: {
                    HStack(spacing: 12) {
                        CentraidIconView(iconKey: candidate.icon, tint: tint.fill, size: 15)
                            .frame(width: 30, height: 30)
                            .background(
                                tint.tint ?? tint.wash(dark: colorScheme == .dark),
                                in: RoundedRectangle(cornerRadius: 11, style: .continuous)
                            )
                        Text(candidate.title)
                            .kitType(.row)
                            .fontWeight(.medium)
                            .foregroundStyle(Surface.ink)
                            .lineLimit(1)
                        Spacer(minLength: 0)
                        if !candidate.noun.isEmpty {
                            Text(candidate.noun)
                                .kitType(.meta)
                                .foregroundStyle(Surface.meta)
                                .lineLimit(1)
                        }
                    }
                    .padding(.horizontal, 12)
                    .frame(minHeight: CentraidGeometry.targetMinCoarse)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier(candidate.selectorID)
            }
        }
        .background(Surface.card, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline)
        )
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder
    private var inputControl: some View {
        switch text.kind {
        case .paragraph:
            TextField("", text: $typed, prompt: accessiblePrompt, axis: .vertical)
                .lineLimit(3...)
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
    @State private var lastSent = ""
    @State private var sync = RoomTextSync()
    @FocusState private var isFocused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if !label.isEmpty {
                Text(label)
                    .kitType(.meta)
                    .foregroundStyle(Surface.body)
            }
            HStack(spacing: 8) {
                Text(symbol)
                    .kitType(.section)
                    .foregroundStyle(Surface.meta)
                    .accessibilityHidden(true)
                TextField("", text: $typed)
                    .keyboardType(.decimalPad)
                    .focused($isFocused)
                    .kitType(.section)
                    .monospacedDigit()
                    .foregroundStyle(Surface.ink)
                    .accessibilityLabel(label.isEmpty ? money.currency : label)
                    .accessibilityIdentifier(selectorID)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
            .background(Surface.card, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .strokeBorder(
                        error.isEmpty ? Surface.border : StateColor.red.text,
                        lineWidth: CentraidGeometry.hairline
                    )
            )
            if !error.isEmpty {
                Text(error)
                    .kitType(.meta)
                    .foregroundStyle(StateColor.red.text)
            }
        }
        .onAppear {
            typed = money.entry
            lastSent = money.entry
            if focusedOnAppear { isFocused = true }
        }
        .onChange(of: typed) { _, next in
            let cleaned = String(next.enumerated().filter { index, character in
                character.isNumber || character == "." || character == "," || (character == "-" && index == 0)
            }.map(\.element))
            if cleaned != next {
                typed = cleaned
                return
            }
            guard cleaned != lastSent else { return }
            lastSent = cleaned
            onEntry(sync.nextSeq(), cleaned)
        }
    }

    private var symbol: String {
        let found = money.display.filter { !$0.isNumber && !".,-−+ \u{00a0}\u{202f}".contains($0) }
        return found.isEmpty ? money.currency : found
    }
}
