import AVFoundation
import Observation
import SwiftUI

@MainActor
@Observable
private final class ChatReader: NSObject, AVSpeechSynthesizerDelegate {
    private let speaker = AVSpeechSynthesizer()
    private var active: AVSpeechUtterance?
    private(set) var key: String?

    override init() {
        super.init()
        speaker.delegate = self
    }

    func toggle(_ message: Centraid_Core_V1_RoomChatMessage) {
        let wasReading = key == message.key
        stop()
        guard !wasReading else { return }
        let utterance = AVSpeechUtterance(string: message.text)
        key = message.key
        active = utterance
        speaker.speak(utterance)
    }

    func stop() {
        key = nil
        active = nil
        speaker.stopSpeaking(at: .immediate)
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        finished(ObjectIdentifier(utterance))
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        finished(ObjectIdentifier(utterance))
    }

    private nonisolated func finished(_ id: ObjectIdentifier) {
        Task { @MainActor [weak self] in
            guard let self, let current = self.active, ObjectIdentifier(current) == id else { return }
            self.active = nil
            self.key = nil
        }
    }
}


/// Chat's conversation (`PartChatThread`, `Chat*` boards): the member's words in ink bubbles, the
/// answers as prose that grows while it streams, item and change cards, the model's setup while it
/// cannot answer yet, and the composer pinned at the foot. Rust states every word and selector.
struct RoomChatThreadBlock: View {
    let thread: Centraid_Core_V1_RoomChatThread
    let callbacks: RoomCallbacks

    @Environment(\.colorScheme) private var scheme
    @State private var draft = ""
    @State private var sync = RoomTextSync()
    @State private var atBottom = true
    @State private var viewportHeight: CGFloat = 0
    @State private var dictation = ChatDictation()
    @State private var reader = ChatReader()
    @Environment(\.scenePhase) private var phase

    private static let bottomID = "chat-bottom"
    private static let scrollSpace = "chat-scroll"

    private var onTap: (String) -> Void { callbacks.tap }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                // Lazy, so the bottom marker's appear and disappear follow scrolling: that is what
                // shows Latest and stops streaming text dragging a reader who scrolled up.
                LazyVStack(alignment: .leading, spacing: 12) {
                    if dictation.listening {
                        ChatListeningView(label: thread.composer.listeningLabel, level: dictation.level, transcript: dictation.transcript)
                    } else if thread.hasSetup, thread.messages.isEmpty {
                        ChatSetupView(setup: thread.setup, onTap: onTap)
                    }
                    if !thread.intro.isEmpty {
                        Text(thread.intro)
                            .kitScaledFont(15)
                            .foregroundStyle(Surface.meta)
                    }
                    if thread.hasEarlier {
                        replyChips([thread.earlier])
                    }
                    ForEach(thread.messages, id: \.key) { message in
                        messageView(message)
                    }
                    Color.clear
                        .frame(height: 1)
                        .id(Self.bottomID)
                        .background(GeometryReader { geometry in
                            Color.clear.preference(
                                key: ChatBottomEdgeKey.self,
                                value: geometry.frame(in: .named(Self.scrollSpace)).maxY
                            )
                        })
                        .onDisappear { atBottom = false }
                }
                .padding(.horizontal, 16)
                .padding(.top, 10)
                .frame(maxWidth: .infinity, alignment: .topLeading)
            }
            .coordinateSpace(name: Self.scrollSpace)
            .background(GeometryReader { geometry in
                Color.clear.onAppear { viewportHeight = geometry.size.height }
                    .onChange(of: geometry.size.height) { _, height in viewportHeight = height }
            })
            .onPreferenceChange(ChatBottomEdgeKey.self) { edge in
                atBottom = edge <= viewportHeight + 40
            }
            .scrollDismissesKeyboard(.interactively)
            .onAppear { proxy.scrollTo(Self.bottomID, anchor: .bottom) }
            .onChange(of: thread.messages.last?.text) { _, _ in
                if atBottom { proxy.scrollTo(Self.bottomID, anchor: .bottom) }
            }
            .onChange(of: thread.messages.last?.key) { _, _ in
                withAnimation { proxy.scrollTo(Self.bottomID, anchor: .bottom) }
            }
            .onChange(of: thread.messages.first?.key) { previous, _ in
                if let previous, thread.messages.contains(where: { $0.key == previous }) {
                    proxy.scrollTo(previous, anchor: .top)
                }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                foot(proxy)
            }
        }
        .onDisappear { reader.stop() }
        .onChange(of: phase) { _, phase in if phase != .active { reader.stop() } }
        .onChange(of: dictation.listening) { _, listening in if listening { reader.stop() } }
        .onAppear { draft = thread.composer.draft.value }
        .onChange(of: thread.composer.draft.value) { _, remote in adoptDraft(remote) }
        .onChange(of: thread.composer.draft.acceptedSeq) { _, _ in adoptDraft(thread.composer.draft.value) }
    }

    private func adoptDraft(_ remote: String) {
        if sync.shouldAdopt(remoteValue: remote, acceptedSeq: thread.composer.draft.acceptedSeq, localText: draft) {
            draft = remote
        }
    }

    @ViewBuilder
    private func foot(_ proxy: ScrollViewProxy) -> some View {
        VStack(spacing: 8) {
            if thread.hasBanner {
                banner(thread.banner)
            }
            if thread.hasSetup, !thread.messages.isEmpty, !dictation.listening {
                ChatSetupView(setup: thread.setup, onTap: onTap, compactTop: true)
            }
            if thread.hasComposer {
                composerArea(thread.composer)
            }
        }
        .padding(.horizontal, 16)
        .padding(.bottom, 8)
        .padding(.top, 4)
        .background(
            LinearGradient(
                colors: [Surface.page.opacity(0), Surface.page],
                startPoint: .top,
                endPoint: UnitPoint(x: 0.5, y: 0.22)
            )
        )
        .overlay(alignment: .top) {
            latestPill(proxy).offset(y: -48)
        }
    }

    @ViewBuilder
    private func latestPill(_ proxy: ScrollViewProxy) -> some View {
        if !atBottom, !thread.latestLabel.isEmpty, !thread.messages.isEmpty {
            Button {
                withAnimation { proxy.scrollTo(Self.bottomID, anchor: .bottom) }
            } label: {
                CentraidIconView(iconKey: "ArrowDown", tint: Surface.ink, size: 18)
                    .frame(width: 40, height: 40)
                    .background(Surface.card, in: Circle())
                    .overlay(Circle().stroke(Surface.border, lineWidth: 1))
                .shadow(color: .black.opacity(0.12), radius: 7, y: 4)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(thread.latestLabel)
            .accessibilityIdentifier("chat-latest")
        }
    }

    private func banner(_ banner: Centraid_Core_V1_RoomChatBanner) -> some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(banner.title).kitScaledFont(15, weight: .semibold).foregroundStyle(Surface.ink)
                if !banner.meta.isEmpty {
                    Text(banner.meta).kitType(.meta).foregroundStyle(Surface.meta)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if banner.hasAction {
                ChatPillButton(action: banner.action, onTap: onTap)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .background(Surface.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Surface.border, lineWidth: 1))
    }

    @ViewBuilder
    private func replyChips(_ choices: [Centraid_Core_V1_RoomAction]) -> some View {
        if !choices.isEmpty {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(choices, id: \.selectorID) { suggestion in
                        Button { onTap(suggestion.selectorID) } label: {
                            Text(suggestion.label)
                                .kitScaledFont(13)
                                .foregroundStyle(Surface.ink)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 7)
                                .frame(minHeight: 44)
                                .background(Surface.card, in: Capsule())
                                .overlay(Capsule().stroke(Surface.border, lineWidth: 1))
                        }
                        .buttonStyle(.plain)
                        .disabled(!suggestion.enabled)
                        .accessibilityIdentifier(suggestion.selectorID)
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func composerArea(_ composer: Centraid_Core_V1_RoomChatComposer) -> some View {
        replyChips(composer.suggestions)
        if composer.hasEditing {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(composer.editing.title).kitScaledFont(13, weight: .semibold).foregroundStyle(Surface.ink)
                    if !composer.editing.body.isEmpty {
                        Text(composer.editing.body).kitType(.meta).foregroundStyle(Surface.meta)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Button(composer.editing.cancelLabel) { onTap(composer.editing.cancelSelectorID) }
                    .kitScaledFont(14, weight: .semibold)
                    .foregroundStyle(Surface.ink)
                    .accessibilityIdentifier(composer.editing.cancelSelectorID)
            }
            .padding(.horizontal, 8)
        }
        if !composer.attachments.isEmpty {
            HStack(spacing: 6) {
                ForEach(Array(composer.attachments.enumerated()), id: \.offset) { _, chip in
                    RoomChipView(chip: chip, onTap: onTap)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        let edit: @MainActor (String) -> Void = { next in
            guard next != draft else { return }
            draft = next
            callbacks.change(composer.textSelectorID, sync.nextSeq(), .text(next))
        }
        ChatComposerView(
            text: Binding(get: { draft }, set: { edit($0) }),
            words: .init(
                placeholder: composer.placeholder,
                attach: composer.attachLabel,
                send: composer.sendLabel,
                stop: composer.stopLabel,
                dictate: composer.dictateLabel
            ),
            enabled: composer.enabled,
            hasAttachment: !composer.attachments.isEmpty,
            streaming: composer.streaming || dictation.listening,
            note: composer.note,
            onSend: { onTap(composer.sendSelectorID) },
            onStop: {
                if dictation.listening {
                    dictation.stop()
                } else if !composer.stopSelectorID.isEmpty {
                    onTap(composer.stopSelectorID)
                }
            },
            onAttach: composer.attachSelectorID.isEmpty ? nil : { onTap(composer.attachSelectorID) },
            onDictate: composer.dictateLabel.isEmpty ? nil : {
                if dictation.listening { dictation.stop() } else { dictation.start(onText: edit) }
            }
        )
    }

    @ViewBuilder
    private func messageView(_ message: Centraid_Core_V1_RoomChatMessage) -> some View {
        if message.streaming {
            HStack(spacing: 8) {
                ThinkingMark(size: 22, thinking: true).accessibilityHidden(true)
                Text(message.activity).kitScaledFont(13).foregroundStyle(Surface.meta)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityIdentifier("chat-thinking")
        } else if !message.activitySteps.isEmpty {
            DisclosureGroup {
                ForEach(Array(message.activitySteps.enumerated()), id: \.offset) { _, step in
                    Text(step).kitScaledFont(14).frame(maxWidth: .infinity, alignment: .leading)
                }
            } label: {
                Text(message.activityLabel).kitScaledFont(13).frame(minHeight: 44)
            }
            .foregroundStyle(Surface.meta)
            .tint(Surface.meta)
            .accessibilityIdentifier("chat-activity")
        }
        if message.mine {
            Text(message.text)
                .kitScaledFont(16)
                .foregroundStyle(Color.white)
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .background(
                    UnevenRoundedRectangle(
                        topLeadingRadius: 20, bottomLeadingRadius: 20,
                        bottomTrailingRadius: 6, topTrailingRadius: 20,
                        style: .continuous
                    )
                    .fill(scheme == .dark ? Surface.border : Surface.tile)
                )
                .frame(maxWidth: .infinity, alignment: .trailing)
                .padding(.leading, 64)
                .contextMenu { holdMenu(message) }
        } else if !message.text.isEmpty || message.streaming {
            if !message.parts.isEmpty {
                ForEach(Array(message.parts.enumerated()), id: \.offset) { _, part in
                    if part.hasCopyCode {
                        VStack(alignment: .leading, spacing: 4) {
                            ScrollView(.horizontal) {
                                Text(verbatim: part.code)
                                    .font(.system(.body, design: .monospaced))
                                    .textSelection(.enabled)
                            }
                            Button(part.copyCode.label) { onTap(part.copyCode.selectorID) }
                                .frame(minHeight: 44)
                                .accessibilityIdentifier(part.copyCode.selectorID)
                        }
                        .padding(12)
                        .background(Surface.fill, in: RoundedRectangle(cornerRadius: 12))
                    } else if !part.rows.isEmpty {
                        ScrollView(.horizontal) {
                            Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 10) {
                                ForEach(Array(part.rows.enumerated()), id: \.offset) { index, row in
                                    GridRow {
                                        ForEach(Array(row.cells.enumerated()), id: \.offset) { _, cell in
                                            Text(verbatim: cell)
                                                .kitScaledFont(15, weight: index == 0 ? .semibold : .regular)
                                                .frame(maxWidth: 200, alignment: .leading)
                                        }
                                    }
                                }
                            }
                            .padding(12)
                            .textSelection(.enabled)
                        }
                        .background(Surface.fill, in: RoundedRectangle(cornerRadius: 12))
                    } else {
                        KitRichText(lines: part.prose, onTap: onTap)
                            .textSelection(.enabled)
                    }
                }
            } else if !message.text.isEmpty {
                Text(message.text)
                    .kitScaledFont(16)
                    .lineSpacing(6)
                    .foregroundStyle(Surface.ink)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.trailing, 24)
                    .textSelection(.enabled)
            }
        }
        if !message.chips.isEmpty {
            HStack(spacing: 6) {
                ForEach(Array(message.chips.enumerated()), id: \.offset) { _, chip in
                    if chip.icon.isEmpty {
                        RoomChipView(chip: chip, onTap: onTap)
                    } else {
                        let color = chip.tone == .warning ? StateColor.red.text : Surface.meta
                        HStack(spacing: 8) {
                            CentraidIconView(iconKey: chip.icon, tint: color, size: 14)
                            Text(chip.label).kitScaledFont(15).foregroundStyle(color)
                        }
                        .padding(.vertical, 4)
                        .accessibilityElement(children: .combine)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: message.mine ? .trailing : .leading)
        }
        ForEach(Array(message.items.enumerated()), id: \.offset) { _, item in
            itemCard(item)
        }
        if message.hasChange {
            ChatChangeCard(change: message.change, onTap: onTap)
        }
        replyChips(message.replyChips)
        if !message.notice.isEmpty {
            Text(message.notice)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
                .frame(maxWidth: .infinity, alignment: message.mine ? .trailing : .leading)
        }
        if !message.actions.isEmpty {
            HStack(spacing: 4) {
                ForEach(message.actions, id: \.selectorID) { action in
                    Button { onTap(action.selectorID) } label: {
                        CentraidIconView(iconKey: action.icon, tint: Surface.meta, size: 18)
                            .frame(width: 44, height: 44)
                    }
                    .buttonStyle(.plain)
                    .disabled(!action.enabled)
                    .accessibilityLabel(action.label)
                    .accessibilityIdentifier(action.selectorID)
                }
                if !message.readAloudLabel.isEmpty && !dictation.listening {
                    let reading = reader.key == message.key
                    Button { reader.toggle(message) } label: {
                        CentraidIconView(iconKey: reading ? "Stop" : "Play", tint: Surface.meta, size: 18)
                            .frame(width: 44, height: 44)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(reading ? message.stopReadingLabel : message.readAloudLabel)
                }
            }
            .padding(message.mine ? .trailing : .leading, -12)
            .frame(maxWidth: .infinity, alignment: message.mine ? .trailing : .leading)
        }
    }


    private func holdMenu(_ message: Centraid_Core_V1_RoomChatMessage) -> some View {
        ForEach(message.actions, id: \.selectorID) { action in
            Button { onTap(action.selectorID) } label: {
                Label(action.label, systemImage: action.icon == "Pencil" ? "pencil" : action.icon == "Refresh" ? "arrow.clockwise" : "doc.on.doc")
            }
            .disabled(!action.enabled)
        }
    }

    private func itemCard(_ item: Centraid_Core_V1_RoomChatItem) -> some View {
        let accent = AppAccent(item.appKey)
        let card = VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                RoundedRectangle(cornerRadius: 2)
                    .fill(item.appKey.isEmpty ? Surface.line : accent.fill)
                    .frame(width: 4)
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.title)
                        .kitScaledFont(15, weight: .semibold)
                        .foregroundStyle(item.gone ? Surface.meta : Surface.ink)
                    if !item.meta.isEmpty {
                        Text(item.meta)
                            .kitType(.meta)
                            .foregroundStyle(Surface.meta)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if !item.appLabel.isEmpty {
                    Text(item.appLabel)
                        .kitScaledFont(12, weight: .semibold)
                        .foregroundStyle(accent.text)
                }
            }
            .fixedSize(horizontal: false, vertical: true)
            if item.hasSecret {
                RoomFactsBlock(facts: .with { $0.facts = [item.secret] }, onTap: onTap)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(Surface.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Surface.line, lineWidth: 1))
        .opacity(item.gone ? 0.6 : 1)
        return Group {
            if item.selectorID.isEmpty {
                card
            } else {
                Button { onTap(item.selectorID) } label: { card }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier(item.selectorID)
            }
        }
    }
}

/// "Listening on this phone", the microphone's level as bars, and the words so far.
struct ChatListeningView: View {
    let label: String
    let level: Float
    let transcript: String

    private static let shape: [CGFloat] = [0.25, 0.55, 0.85, 0.4, 0.7, 0.95, 0.5, 0.3, 0.65, 0.45]

    var body: some View {
        VStack(spacing: 14) {
            Text(label).kitScaledFont(15).foregroundStyle(Surface.meta)
            HStack(spacing: 4) {
                ForEach(Array(Self.shape.enumerated()), id: \.offset) { _, height in
                    RoundedRectangle(cornerRadius: 2)
                        .fill(AppAccent("").fill)
                        .frame(width: 4, height: max(6, 40 * height * CGFloat(max(0.15, level))))
                }
            }
            .frame(height: 40)
            .animation(.easeOut(duration: 0.1), value: level)
            .accessibilityHidden(true)
            if !transcript.isEmpty {
                Text(transcript).kitScaledFont(20).lineSpacing(4).foregroundStyle(Surface.ink).multilineTextAlignment(.center)
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.top, 160)
        .padding(.horizontal, 12)
        .accessibilityElement(children: .combine)
    }
}

/// A change the chat proposed or made (`ChatCards`, `ChatCardsMore`): its steps, Add / Not now while
/// proposed, and Undo on each step that can still be taken back.
struct ChatChangeCard: View {
    let change: Centraid_Core_V1_RoomChatChange
    let onTap: (String) -> Void

    private var done: Bool { change.state == .done }
    private var interactive: Bool { change.state == .proposed || change.state == .needsInput }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(change.heading.uppercased())
                .kitScaledFont(12, weight: .semibold)
                .tracking(0.4)
                .foregroundStyle(Surface.meta)
            ForEach(Array(change.steps.enumerated()), id: \.offset) { _, step in
                stepRow(step).padding(.top, 8)
            }
            if !change.fields.isEmpty {
                fieldsSection.padding(.top, 10)
            }
            if !change.remaining.isEmpty {
                Text(change.remaining).kitType(.meta).foregroundStyle(Surface.meta)
            }
            if interactive, !change.actions.isEmpty {
                HStack(spacing: 8) {
                    ForEach(Array(change.actions.enumerated()), id: \.offset) { index, action in
                        Button { onTap(action.selectorID) } label: {
                            Text(action.label)
                                .kitScaledFont(15, weight: .semibold)
                                .foregroundStyle(index == 0 ? primaryText(action) : Surface.ink)
                                .frame(maxWidth: .infinity, minHeight: 40)
                                .background(index == 0 ? primaryFill(action) : Surface.card, in: Capsule())
                                .overlay(Capsule().stroke(index == 0 ? .clear : Surface.border, lineWidth: 1))
                        }
                        .buttonStyle(.plain)
                        .disabled(!action.enabled)
                        .accessibilityIdentifier(action.selectorID)
                    }
                }
                .padding(.top, 12)
            }
            if interactive, change.hasOpenEditor, !change.openEditor.label.isEmpty {
                Button { onTap(change.openEditor.selectorID) } label: {
                    Text(change.openEditor.label)
                        .kitScaledFont(14, weight: .semibold)
                        .foregroundStyle(Surface.ink)
                        .frame(maxWidth: .infinity, minHeight: 36)
                        .background(Surface.card, in: Capsule())
                        .overlay(Capsule().stroke(Surface.border, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .disabled(!change.openEditor.enabled)
                .accessibilityIdentifier(change.openEditor.selectorID)
                .padding(.top, 8)
            }
            if !change.note.isEmpty {
                Text(change.note)
                    .kitScaledFont(13)
                    .foregroundStyle(change.state == .notDone ? StateColor.red.text : Surface.meta)
                    .padding(.top, 10)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Surface.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Surface.border, lineWidth: 1))
    }

    private var fieldsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            KitWrapLayout(spacing: 6, lineSpacing: 6) {
                ForEach(Array(change.fields.enumerated()), id: \.offset) { _, field in
                    fieldPill(field)
                }
            }
            ForEach(Array(change.fields.enumerated()), id: \.offset) { _, field in
                if !field.question.isEmpty || !field.choices.isEmpty {
                    let attention = field.missing || field.ambiguous
                    VStack(alignment: .leading, spacing: 6) {
                        if !field.question.isEmpty {
                            Text(field.question)
                                .kitScaledFont(13)
                                .foregroundStyle(attention ? StateColor.amber.text : Surface.meta)
                        }
                        if !field.choices.isEmpty {
                            KitWrapLayout(spacing: 6, lineSpacing: 6) {
                                ForEach(field.choices, id: \.selectorID) { choice in
                                    Button { onTap(choice.selectorID) } label: {
                                        Text(choice.label)
                                            .kitScaledFont(13, weight: .semibold)
                                            .foregroundStyle(Surface.ink)
                                            .padding(.horizontal, 12)
                                            .padding(.vertical, 6)
                                            .frame(minHeight: 36)
                                            .background(Surface.card, in: Capsule())
                                            .overlay(Capsule().stroke(Surface.border, lineWidth: 1))
                                    }
                                    .buttonStyle(.plain)
                                    .disabled(!choice.enabled)
                                    .accessibilityIdentifier(choice.selectorID)
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func fieldPill(_ field: Centraid_Core_V1_RoomChatChangeField) -> some View {
        let attention = field.missing || field.ambiguous
        let text = if !field.label.isEmpty && !field.value.isEmpty {
            "\(field.label): \(field.value)"
        } else if !field.label.isEmpty {
            field.label
        } else {
            field.value
        }
        let pill = Text(text)
            .kitScaledFont(13, weight: attention ? .semibold : .regular)
            .foregroundStyle(attention ? StateColor.amber.text : Surface.ink)
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(attention ? StateColor.amber.tint : Surface.fill, in: Capsule())
            .overlay(Capsule().stroke(attention ? StateColor.amber.fill : Surface.line, lineWidth: 1))
        if field.hasAction {
            Button { onTap(field.action.selectorID) } label: { pill }
                .buttonStyle(.plain)
                .disabled(!field.action.enabled)
                .accessibilityIdentifier(field.action.selectorID)
        } else {
            pill
        }
    }

    private func primaryFill(_ action: Centraid_Core_V1_RoomAction) -> Color {
        if !action.enabled { return Surface.border }
        return change.destructive || action.destructive ? StateColor.red.fill : AppAccent("").fill
    }

    private func primaryText(_ action: Centraid_Core_V1_RoomAction) -> Color {
        action.enabled ? AppAccent("").onFill : Surface.meta
    }

    private func stepRow(_ step: Centraid_Core_V1_RoomChatChangeStep) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 10) {
                Group {
                    if done {
                        Circle().fill(StateColor.green.fill)
                            .overlay(CentraidIconView(iconKey: "Check", tint: AppAccent("").onFill, size: 12))
                    } else {
                        Circle().strokeBorder(Surface.meta, lineWidth: 1.6)
                    }
                }
                .frame(width: 20, height: 20)
                VStack(alignment: .leading, spacing: 2) {
                    Text(step.title).kitScaledFont(15, weight: .semibold).foregroundStyle(Surface.ink)
                    if !step.meta.isEmpty {
                        Text(step.meta).kitScaledFont(13).foregroundStyle(Surface.meta)
                    }
                    if !step.changes.isEmpty {
                        Text(step.changes).kitScaledFont(14).foregroundStyle(Surface.ink)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if step.hasUndo {
                    ChatPillButton(action: step.undo, onTap: onTap)
                }
            }
            if !step.note.isEmpty {
                Text(step.note).kitScaledFont(13).foregroundStyle(StateColor.red.text)
            }
        }
    }
}

private struct ChatBottomEdgeKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
}

/// The model's lifecycle while Chat cannot answer (`ChatChecking` … `ChatUnavailable`).
struct ChatSetupView: View {
    let setup: Centraid_Core_V1_RoomChatSetup
    let onTap: (String) -> Void
    var compactTop = false

    private var progressPhase: Bool {
        setup.phase == .downloading || setup.phase == .paused || setup.phase == .waitingWifi
    }

    var body: some View {
        VStack(alignment: progressPhase ? .leading : .center, spacing: 12) {
            if !setup.icon.isEmpty {
                let warn = setup.icon == "AlertTriangle"
                Circle().fill(warn ? StateColor.amber.tint : Surface.fill)
                    .frame(width: 56, height: 56)
                    .overlay(CentraidIconView(iconKey: setup.icon, tint: warn ? StateColor.amber.text : Surface.ink, size: 24))
            }
            if setup.phase == .checking {
                KitSpinner(size: 36)
            }
            Text(setup.title)
                .kitScaledFont(22, weight: .bold)
                .tracking(-0.3)
                .foregroundStyle(Surface.ink)
                .frame(maxWidth: .infinity, alignment: .center)
                .multilineTextAlignment(.center)
            if setup.hasProgress {
                progress(setup.progress)
            }
            if !setup.body.isEmpty {
                Text(setup.body)
                    .kitScaledFont(progressPhase ? 13 : 15)
                    .lineSpacing(3)
                    .foregroundStyle(Surface.meta)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: .infinity)
            }
            if !setup.note.isEmpty {
                Text(setup.note)
                    .kitScaledFont(13)
                    .foregroundStyle(Surface.meta)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: .infinity)
            }
            actions
        }
        .padding(.horizontal, 12)
        .padding(.top, compactTop ? 8 : 72)
        .frame(maxWidth: .infinity)
        .accessibilityIdentifier("chat-setup")
        .sheet(isPresented: .constant(setup.hasAsk)) {
            ask(setup.ask)
                .presentationDetents([.height(300)])
                .presentationDragIndicator(.visible)
                .interactiveDismissDisabled()
        }
    }

    private func progress(_ progress: Centraid_Core_V1_RoomChatProgress) -> some View {
        VStack(spacing: 6) {
            if progress.courtyard {
                CourtyardLoader(size: 56)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 8)
                    .accessibilityHidden(true)
            } else {
                GeometryReader { geometry in
                    ZStack(alignment: .leading) {
                        Capsule().fill(Surface.line)
                        Capsule().fill(Surface.ink)
                            .frame(width: geometry.size.width * CGFloat(min(progress.fractionMilli, 1000)) / 1000)
                    }
                }
                .frame(height: 4)
            }
            HStack {
                Text(progress.label)
                Spacer()
                Text(progress.percentLabel)
            }
            .kitScaledFont(13)
            .foregroundStyle(Surface.meta)
        }
        .accessibilityElement(children: .combine)
    }

    private func ask(_ ask: Centraid_Core_V1_RoomChatAsk) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(ask.title).kitScaledFont(22, weight: .bold).foregroundStyle(Surface.ink)
            if !ask.body.isEmpty {
                Text(ask.body).kitScaledFont(15).foregroundStyle(Surface.meta)
                    .padding(.bottom, 8)
            }
            ForEach(Array(ask.actions.enumerated()), id: \.offset) { index, action in
                setupButton(action, primary: index == 0, outlined: true)
            }
        }
        .padding(.horizontal, 20)
        .padding(.top, 24)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Surface.page)
    }

    @ViewBuilder
    private var actions: some View {
        if progressPhase {
            HStack {
                ForEach(setup.actions, id: \.selectorID) { action in
                    Button { onTap(action.selectorID) } label: {
                        if setup.phase == .waitingWifi {
                            Text(action.label)
                                .kitScaledFont(15, weight: .semibold)
                                .foregroundStyle(AppAccent("calendar").text)
                                .frame(minHeight: 44)
                                .padding(.horizontal, 8)
                        } else {
                            Text(action.label)
                                .kitScaledFont(15, weight: .semibold)
                                .foregroundStyle(Surface.ink)
                                .padding(.horizontal, 16)
                                .frame(minWidth: 160, minHeight: 44)
                                .background(Surface.card, in: Capsule())
                                .overlay(Capsule().stroke(Surface.border, lineWidth: 1))
                        }
                    }
                    .buttonStyle(.plain)
                    .disabled(!action.enabled)
                    .accessibilityIdentifier(action.selectorID)
                }
            }
            .frame(maxWidth: .infinity)
            .padding(.top, 8)
        } else {
            VStack(spacing: 4) {
                ForEach(Array(setup.actions.enumerated()), id: \.offset) { index, action in
                    setupButton(action, primary: index == 0)
                }
            }
            .padding(.top, 8)
        }
    }

    @ViewBuilder
    private func setupButton(_ action: Centraid_Core_V1_RoomAction, primary: Bool, outlined: Bool = false) -> some View {
        Button { onTap(action.selectorID) } label: {
            if primary {
                Text(action.label)
                    .kitScaledFont(15, weight: .semibold)
                    .foregroundStyle(AppAccent("").onFill)
                    .frame(maxWidth: .infinity, minHeight: 48)
                    .background(AppAccent("").fill, in: Capsule())
            } else if outlined {
                Text(action.label)
                    .kitScaledFont(15, weight: .semibold)
                    .foregroundStyle(Surface.ink)
                    .frame(maxWidth: .infinity, minHeight: 48)
                    .background(Surface.card, in: Capsule())
                    .overlay(Capsule().stroke(Surface.border, lineWidth: 1))
            } else {
                Text(action.label)
                    .kitScaledFont(15, weight: .semibold)
                    .foregroundStyle(AppAccent("calendar").text)
                    .frame(minHeight: 44)
                    .padding(.horizontal, 8)
            }
        }
        .buttonStyle(.plain)
        .disabled(!action.enabled)
        .accessibilityLabel(action.label)
        .accessibilityIdentifier(action.selectorID)
    }
}

/// The small outlined key on a card: Undo, Update.
struct ChatPillButton: View {
    let action: Centraid_Core_V1_RoomAction
    let onTap: (String) -> Void

    var body: some View {
        Button { onTap(action.selectorID) } label: {
            HStack(spacing: 6) {
                if !action.icon.isEmpty {
                    CentraidIconView(iconKey: action.icon, tint: Surface.ink, size: 16)
                } else {
                    Text(action.label).kitScaledFont(14, weight: .semibold)
                }
            }
            .foregroundStyle(Surface.ink)
            .padding(.horizontal, action.icon.isEmpty ? 14 : 12)
            .padding(.vertical, 4)
            .frame(minHeight: 36)
            .background(Surface.card, in: Capsule())
            .overlay(Capsule().stroke(Surface.border, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .disabled(!action.enabled)
        .accessibilityIdentifier(action.selectorID)
    }
}
