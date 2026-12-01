import SwiftUI

/// CHAT'S CONVERSATION (`PartChatThread.dc.html`): the member's words in ink bubbles on the right,
/// answers as unframed prose, the items an answer named as cards with their app's bar and name,
/// and the composer. Rust states every word and whether sending works.
struct RoomChatThreadBlock: View {
    let thread: Centraid_Core_V1_RoomChatThread
    let onTap: (String) -> Void

    @Environment(\.colorScheme) private var scheme

    /// The composer sits at the foot of the page, above the band, as on main's board: the
    /// conversation is at least the screen less the header and the band.
    private var footHeight: CGFloat {
        max(0, (UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first?.screen.bounds.height ?? 844) - 240)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(Array(thread.messages.enumerated()), id: \.offset) { _, message in
                messageView(message)
            }
            if thread.hasComposer {
                Spacer(minLength: 12)
                composer(thread.composer)
            }
        }
        .frame(maxWidth: .infinity, minHeight: footHeight, alignment: .topLeading)
        .padding(.horizontal, CentraidGeometry.pageMargin)
    }

    @ViewBuilder
    private func messageView(_ message: Centraid_Core_V1_RoomChatMessage) -> some View {
        let shell = AppAccent("")
        if message.mine {
            Text(message.text)
                .font(.system(size: 16))
                .foregroundStyle(shell.onFill)
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .background(
                    UnevenRoundedRectangle(
                        topLeadingRadius: 20, bottomLeadingRadius: 20,
                        bottomTrailingRadius: 6, topTrailingRadius: 20,
                        style: .continuous
                    )
                    .fill(shell.fill)
                )
                .frame(maxWidth: .infinity, alignment: .trailing)
                .padding(.leading, 64)
        } else if !message.text.isEmpty {
            Text(message.text)
                .font(.system(size: 16))
                .lineSpacing(6)
                .foregroundStyle(Surface.ink)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        if !message.chips.isEmpty {
            HStack(spacing: 6) {
                ForEach(Array(message.chips.enumerated()), id: \.offset) { _, chip in
                    RoomChipView(chip: chip, onTap: onTap)
                }
            }
            .frame(maxWidth: .infinity, alignment: message.mine ? .trailing : .leading)
        }
        ForEach(Array(message.items.enumerated()), id: \.offset) { _, item in
            itemCard(item)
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
                        .font(.system(size: 15, weight: .semibold))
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
                        .font(.system(size: 12, weight: .semibold))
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

    private func composer(_ composer: Centraid_Core_V1_RoomChatComposer) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Circle()
                    .fill(Surface.fill)
                    .frame(width: 44, height: 44)
                    .overlay(CentraidIconView(iconKey: "Plus", tint: Surface.ink, size: 18))
                    .accessibilityLabel(composer.attachLabel)
                Text(composer.placeholder)
                    .font(.system(size: 16))
                    .foregroundStyle(Surface.meta)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(composer.scopeLabel)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(Surface.ink)
                    .padding(.horizontal, 10)
                    .frame(height: 32)
                    .background(Surface.card, in: Capsule())
                    .overlay(Capsule().stroke(Surface.border, lineWidth: 1))
                Circle()
                    .fill(composer.enabled ? AppAccent("").fill : Surface.border)
                    .frame(width: 44, height: 44)
                    .overlay(CentraidIconView(iconKey: "ArrowUp", tint: composer.enabled ? AppAccent("").onFill : Surface.meta, size: 18))
                    .accessibilityLabel(composer.sendLabel)
            }
            .padding(6)
            .background(Surface.card, in: Capsule())
            .overlay(Capsule().stroke(Surface.border, lineWidth: 1))
            .opacity(composer.enabled ? 1 : 0.7)
            .accessibilityElement(children: .combine)
            if !composer.note.isEmpty {
                Text(composer.note)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .padding(.horizontal, 8)
            }
        }
    }
}

/// Quick-tap chips (`AssistAnswer.chips`) and deep-link guide card (`AssistAnswer.guide`)
/// rendered beneath an assistant reply.
struct AssistQuickTapBar: View {
    let chips: [Centraid_Core_V1_AssistChip]
    let guide: Centraid_Core_V1_AssistGuide?
    let onChipTap: (Centraid_Core_V1_AssistChip) -> Void
    let onOpenRoute: (String) -> Void

    init(
        chips: [Centraid_Core_V1_AssistChip],
        guide: Centraid_Core_V1_AssistGuide?,
        onChipTap: @escaping (Centraid_Core_V1_AssistChip) -> Void,
        onOpenRoute: @escaping (String) -> Void
    ) {
        self.chips = chips
        self.guide = guide
        self.onChipTap = onChipTap
        self.onOpenRoute = onOpenRoute
    }

    init(
        answer: Centraid_Core_V1_AssistAnswer,
        onChipTap: @escaping (Centraid_Core_V1_AssistChip) -> Void,
        onOpenRoute: @escaping (String) -> Void
    ) {
        self.chips = answer.chips
        self.guide = answer.hasGuide ? answer.guide : nil
        self.onChipTap = onChipTap
        self.onOpenRoute = onOpenRoute
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let guide, !guide.route.isEmpty {
                Button {
                    onOpenRoute(guide.route)
                } label: {
                    HStack(spacing: 8) {
                        Text(guide.title)
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundStyle(Surface.ink)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 16)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .background(Surface.card, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Surface.line, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("assist-guide-\(guide.id)")
            }
            if !chips.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(chips, id: \.id) { chip in
                            Button {
                                if chip.kind == .openRoute, !chip.payload.isEmpty {
                                    onOpenRoute(chip.payload)
                                } else {
                                    onChipTap(chip)
                                }
                            } label: {
                                Text(chip.label)
                                    .font(.system(size: 14, weight: .semibold))
                                    .foregroundStyle(Surface.ink)
                                    .padding(.horizontal, 12)
                                    .padding(.vertical, 8)
                                    .background(Surface.card, in: Capsule())
                                    .overlay(Capsule().stroke(Surface.border, lineWidth: 1))
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("assist-chip-\(chip.id)")
                        }
                    }
                }
            }
        }
    }
}

enum AssistChipActions {
    static func chipTapRequest(
        sessionID: UInt64,
        turnID: UInt64,
        chip: Centraid_Core_V1_AssistChip,
        timeZone: String = TimeZone.current.identifier
    ) -> Centraid_Core_V1_Request {
        var tap = Centraid_Core_V1_AssistChipTapRequest()
        tap.sessionID = sessionID
        tap.turnID = turnID
        tap.chipID = chip.id
        tap.tz = timeZone
        var assist = Centraid_Core_V1_AssistRequest()
        assist.kind = .chipTap(tap)
        var request = Centraid_Core_V1_Request()
        request.kind = .assist(assist)
        return request
    }
}

