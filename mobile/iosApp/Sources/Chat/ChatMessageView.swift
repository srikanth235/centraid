import SwiftUI

/// What a message needs from the thread: Rust's taps and edits, the reader, and the two native entries
/// of the long-press menu.
struct ChatMessageEnvironment {
    let callbacks: RoomCallbacks
    let reader: ChatReader
    let dictating: Bool
    let selectText: (String) -> Void
    let share: (String) -> Void
}

/// ONE MESSAGE, AS THE PARTS SAY (`ChatMessageParts`): the member's question in a tinted bubble, or the
/// answer: a sentence, at most one thing under it, then its keys.
struct ChatMessageView: View, Equatable {
    let message: Centraid_Core_V1_RoomChatMessage
    let env: ChatMessageEnvironment

    /// Every message stays laid out, so one that did not change is not drawn again for each word of an answer.
    nonisolated static func == (one: Self, other: Self) -> Bool {
        one.message == other.message && one.env.dictating == other.env.dictating
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(ChatMessageParts.of(message), id: \.self) { part in
                partView(part)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .opacity(message.dimmed ? 0.4 : 1)
        .allowsHitTesting(!message.dimmed)
    }

    private var onTap: (String) -> Void { env.callbacks.tap }

    @ViewBuilder
    private func partView(_ part: ChatMessagePart) -> some View {
        switch part {
        case .question:
            ChatQuestionBubble(text: message.text).modifier(ChatHold(message: message, env: env))
        case .editField:
            ChatEditField(edit: message.edit, callbacks: env.callbacks)
        case .versions:
            ChatVersionsRow(versions: message.versions, onTap: onTap)
        case .looking:
            ChatLookingLine(text: message.looking)
        case .talk:
            ChatTalk(message: message, onTap: onTap).modifier(ChatHold(message: message, env: env))
        case .items:
            ChatSourcesView(items: message.items, onTap: onTap)
        case .change:
            ChatChangeView(change: message.change, onTap: onTap)
        case .status:
            KitWrapLayout(spacing: 6, lineSpacing: 4) {
                ForEach(Array(message.chips.enumerated()), id: \.offset) { _, chip in
                    RoomChipView(chip: chip, onTap: onTap)
                }
            }
        case .ended:
            ChatEndedLine(ended: message.ended, onTap: onTap)
        default:
            replyPart(part)
        }
    }

    /// The rows, "Show more" and "Add something" are one card, drawn with the first of them.
    @ViewBuilder
    private func replyPart(_ part: ChatMessagePart) -> some View {
        let reply = message.reply
        switch part {
        case .lead:
            lead
        case .graph:
            ChatGraphView(graph: reply.graph, onTap: onTap)
        case .rows:
            ChatRowsCard(reply: reply, onTap: onTap)
        case .more where reply.rows.isEmpty:
            ChatRowsCard(reply: reply, onTap: onTap)
        case .add where reply.rows.isEmpty && !reply.hasMore:
            ChatRowsCard(reply: reply, onTap: onTap)
        case .photos:
            ChatPhotosView(photos: reply.photos, onTap: onTap)
        case .faces:
            ChatFacesView(faces: reply.faces, onTap: onTap)
        case .source:
            ChatSourceLine(source: reply.source, onTap: onTap)
        case .note:
            ChatNoteLine(text: reply.note)
        case .buttons:
            ChatButtons(buttons: reply.buttons, onTap: onTap)
        default:
            EmptyView()
        }
    }

    private var lead: some View {
        let several = message.hasChange && message.change.rows.count > 1 && message.change.hasDismiss
        let face = message.reply.hasFace ? message.reply.face : nil
        return HStack(alignment: .top, spacing: 8) {
            ChatLeadView(line: message.reply.lead, face: face, onTap: onTap)
                .modifier(ChatHold(message: message, env: env))
            if several { ChatDismissKey(action: message.change.dismiss, onTap: onTap) }
        }
    }
}

/// Copy, Read aloud, Try again and Share: on a long press, and as actions of the words for a screen reader.
private struct ChatHold: ViewModifier {
    let message: Centraid_Core_V1_RoomChatMessage
    let env: ChatMessageEnvironment

    func body(content: Content) -> some View {
        if message.streaming || ChatMenu.entries(message).isEmpty {
            content
        } else {
            content
                .contentShape(Rectangle())
                .contextMenu { ChatMessageMenu(message: message, env: env) }
                .accessibilityActions { ChatMessageMenu(message: message, env: env, icons: false) }
        }
    }
}

private struct TrailingMaxWidth: Layout {
    var fraction: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let child = subviews.first else { return .zero }
        let width = proposal.width ?? .infinity
        let size = child.sizeThatFits(ProposedViewSize(width: width.isFinite ? width * fraction : nil, height: proposal.height))
        return CGSize(width: width.isFinite ? width : size.width, height: size.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard let child = subviews.first else { return }
        let size = child.sizeThatFits(ProposedViewSize(width: bounds.width * fraction, height: nil))
        child.place(
            at: CGPoint(x: bounds.maxX - size.width, y: bounds.minY),
            anchor: .topLeading,
            proposal: ProposedViewSize(width: size.width, height: size.height)
        )
    }
}

struct ChatQuestionBubble: View {
    let text: String

    var body: some View {
        TrailingMaxWidth(fraction: 0.78) {
            Text(text)
                .kitScaledFont(16)
                .lineSpacing(3)
                .foregroundStyle(Surface.ink)
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .background(
                    UnevenRoundedRectangle(
                        topLeadingRadius: 20, bottomLeadingRadius: 20,
                        bottomTrailingRadius: 6, topTrailingRadius: 20,
                        style: .continuous
                    )
                    .fill(Surface.fill)
                )
        }
    }
}

/// The model's own words: prose and code, no bubble and no card. A growing answer is read once when it
/// ends, not word by word.
private struct ChatTalk: View {
    let message: Centraid_Core_V1_RoomChatMessage
    let onTap: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(Array(message.parts.enumerated()), id: \.offset) { _, part in
                partView(part)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: message.streaming ? .ignore : .contain)
        .accessibilityLabel(message.streaming ? "" : message.text)
        .accessibilityHidden(message.streaming)
    }

    @ViewBuilder
    private func partView(_ part: Centraid_Core_V1_RoomChatPart) -> some View {
        if part.hasCopyCode {
            VStack(alignment: .leading, spacing: 0) {
                HStack {
                    Spacer(minLength: 0)
                    Button { onTap(part.copyCode.selectorID) } label: {
                        HStack(spacing: 6) {
                            if !part.copyCode.icon.isEmpty {
                                CentraidIconView(iconKey: part.copyCode.icon, tint: Surface.meta, size: 14)
                            }
                            Text(part.copyCode.label).kitScaledFont(14).foregroundStyle(Surface.meta)
                        }
                        .frame(minHeight: 44)
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier(part.copyCode.selectorID)
                }
                ScrollView(.horizontal) {
                    Text(verbatim: part.code).font(.system(.footnote, design: .monospaced)).lineSpacing(3)
                }
            }
            .padding(.horizontal, 12)
            .padding(.bottom, 12)
            .background(Surface.fill, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        } else {
            KitRichText(lines: part.prose, face: .talk, onTap: onTap)
        }
    }
}

/// "Stopped" or "Didn't finish." with its one retry.
struct ChatEndedLine: View {
    let ended: Centraid_Core_V1_RoomChatEnded
    let onTap: (String) -> Void

    var body: some View {
        HStack(spacing: 8) {
            if ended.failed {
                CentraidIconView(iconKey: "AlertCircle", tint: StateColor.red.text, size: 16).accessibilityHidden(true)
            }
            Text(ended.label)
                .kitScaledFont(14)
                .foregroundStyle(ended.failed ? StateColor.red.text : Surface.meta)
            if ended.hasRetry {
                Button { onTap(ended.retry.selectorID) } label: {
                    Text(ended.retry.label)
                        .kitScaledFont(14, weight: .semibold)
                        .foregroundStyle(Surface.ink)
                        .padding(.horizontal, 16)
                        .frame(minHeight: 44)
                        .background(Capsule().stroke(Surface.border, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .disabled(!ended.retry.enabled)
                .accessibilityIdentifier(ended.retry.selectorID)
            }
        }
        .accessibilityElement(children: .contain)
    }
}

/// "‹ 2 / 2 ›" under a question that was edited or tried again.
struct ChatVersionsRow: View {
    let versions: Centraid_Core_V1_RoomChatVersions
    let onTap: (String) -> Void

    var body: some View {
        HStack(spacing: 0) {
            Spacer(minLength: 0)
            step(versions.hasEarlier ? versions.earlier : nil, icon: "ChevronLeft")
            Text(versions.label).kitScaledFont(13).foregroundStyle(Surface.meta)
            step(versions.hasLater ? versions.later : nil, icon: "ChevronRight")
        }
        .accessibilityElement(children: .contain)
    }

    private func step(_ action: Centraid_Core_V1_RoomAction?, icon: String) -> some View {
        let live = action.map { $0.enabled && !$0.selectorID.isEmpty } ?? false
        return Button { if let action { onTap(action.selectorID) } } label: {
            CentraidIconView(iconKey: icon, tint: Surface.meta.opacity(live ? 1 : 0.35), size: 16)
                .frame(width: 44, height: 44)
        }
        .buttonStyle(.plain)
        .disabled(!live)
        .accessibilityLabel(action?.label ?? "")
        .accessibilityHidden(action == nil)
        .accessibilityIdentifier(action?.selectorID ?? "")
    }
}

/// The question being edited, drawn as a field where it stood.
struct ChatEditField: View {
    let edit: Centraid_Core_V1_RoomChatEdit
    let callbacks: RoomCallbacks

    @State private var text = ""
    @State private var sync = RoomTextSync()
    @FocusState private var focused: Bool
    @Environment(\.roomTyping) private var typing

    var body: some View {
        VStack(alignment: .trailing, spacing: 4) {
            TextField("", text: $text.onTyping(edited), axis: .vertical)
                .kitScaledFont(16)
                .foregroundStyle(Surface.ink)
                .lineLimit(1...8)
                .focused($focused)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, 4)
                .accessibilityLabel(edit.send.label)
                .accessibilityIdentifier("chat-edit-field")
            HStack(spacing: 4) {
                key(edit.cancel, primary: false)
                key(edit.send, primary: true)
            }
        }
        .padding(.horizontal, 14)
        .padding(.top, 10)
        .padding(.bottom, 8)
        .background(Surface.page, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).stroke(Surface.ink, lineWidth: 1.5))
        .onAppear {
            if let held = typing?.fields[edit.textSelectorID] { sync = held }
            let shown = sync.appear(remoteValue: edit.draft.value, acceptedSeq: edit.draft.acceptedSeq)
            text = shown.text
            typing?.fields[edit.textSelectorID] = sync
            if let again = shown.again { callbacks.change(edit.textSelectorID, again, .text(shown.text)) }
            focused = true
        }
        .onChange(of: edit.draft) { _, remote in
            if let taken = sync.take(remote.value, acceptedSeq: remote.acceptedSeq, shown: text) { text = taken }
            typing?.fields[edit.textSelectorID] = sync
        }
    }

    private func edited(_ next: String) {
        guard next != sync.sent else { return }
        let seq = sync.send(next)
        typing?.fields[edit.textSelectorID] = sync
        callbacks.change(edit.textSelectorID, seq, .text(next))
    }

    private func key(_ action: Centraid_Core_V1_RoomAction, primary: Bool) -> some View {
        Button { callbacks.tap(action.selectorID) } label: {
            Text(action.label)
                .kitScaledFont(15, weight: .semibold)
                .foregroundStyle(primary ? AppAccent("").onFill : Surface.meta)
                .padding(.horizontal, 16)
                .frame(minHeight: 36)
                .background(Capsule().fill(primary ? AppAccent("").fill : Color.clear))
                .frame(minHeight: 44)
        }
        .buttonStyle(.plain)
        .disabled(!action.enabled)
        .accessibilityIdentifier(action.selectorID)
    }
}

/// The long-press menu, in `ChatMenu`'s order; Rust's entries tap its selectors, the others run here.
struct ChatMessageMenu: View {
    let message: Centraid_Core_V1_RoomChatMessage
    let env: ChatMessageEnvironment
    var icons = true

    var body: some View {
        ForEach(Array(ChatMenu.entries(message).enumerated()), id: \.offset) { _, entry in
            switch entry {
            case .core(let selector):
                if let action = message.menu.first(where: { $0.selectorID == selector }) {
                    Button { env.callbacks.tap(selector) } label: {
                        item(action.label, icon: action.icon)
                    }
                    .disabled(!action.enabled)
                }
            case .selectText:
                Button { env.selectText(message.text) } label: { item(message.selectTextLabel, icon: "TextStyle") }
            case .readAloud where env.dictating:
                EmptyView()
            case .readAloud:
                Button { env.reader.toggle(message) } label: {
                    item(env.reader.key == message.key ? message.stopReadingLabel : message.readAloudLabel,
                         icon: env.reader.key == message.key ? "Stop" : "Volume")
                }
            case .share:
                Button { env.share(message.text) } label: { item(message.shareLabel, icon: "Share") }
            }
        }
    }

    @ViewBuilder
    private func item(_ label: String, icon: String) -> some View {
        if icons, let image = RoomMenuContent.menuIcon(icon) {
            Label { Text(label) } icon: { Image(uiImage: image) }
        } else {
            Text(label)
        }
    }
}
