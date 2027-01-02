import SwiftUI

/// A WRITE THAT WAITS FOR A TAP (`ChatCards`, `ChatCardsMore`): one thing with its details as keys, or
/// several that can each be left out, and one main button.
struct ChatChangeView: View {
    let change: Centraid_Core_V1_RoomChatChange
    let onTap: (String) -> Void

    var body: some View {
        if change.rows.count == 1 {
            single(change.rows[0])
        } else {
            several
        }
    }

    private func single(_ row: Centraid_Core_V1_RoomChatChangeRow) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .center, spacing: 12) {
                if row.hasMark { ChatChangeMark(mark: row.mark) }
                VStack(alignment: .leading, spacing: 3) {
                    Text(row.title)
                        .kitScaledFont(19, weight: .semibold)
                        .foregroundStyle(Surface.ink)
                    ChatMoves(row: row)
                    ForEach(row.details, id: \.self) { detail in
                        Text(detail).kitScaledFont(14).foregroundStyle(Surface.meta)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(row.a11YLabel)
                if change.hasDismiss { ChatDismissKey(action: change.dismiss, onTap: onTap) }
            }
            ending
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .chatCard(radius: 20)
    }

    private var several: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(change.rows.enumerated()), id: \.offset) { index, row in
                if index > 0 { KitHairline(inset: 14) }
                ChatChangeRowView(row: row, onTap: onTap)
            }
            KitHairline(inset: 0)
            VStack(alignment: .leading, spacing: 12) { ending }.padding(12)
        }
        .chatCard()
    }

    @ViewBuilder
    private var ending: some View {
        if !change.remaining.isEmpty {
            Text(change.remaining).kitScaledFont(14).foregroundStyle(Surface.meta)
        }
        if !change.fields.isEmpty {
            KitWrapLayout(spacing: 8, lineSpacing: 8, constrainToWidth: true) {
                ForEach(Array(change.fields.enumerated()), id: \.offset) { _, field in
                    ChatFieldKey(field: field, hueKey: hueKey, onTap: onTap)
                }
            }
        }
        if change.hasConfirm { confirm(change.confirm) }
    }

    private var hueKey: String {
        switch change.rows.first?.mark.kind {
        case .check(let mark)?: mark.hueKey
        case .glyph(let mark)?: mark.hueKey
        case .initials(let mark)?: mark.hueKey
        case .dot(let mark)?: mark.hueKey
        default: ""
        }
    }

    private func confirm(_ action: Centraid_Core_V1_RoomAction) -> some View {
        let shape = RoundedRectangle(cornerRadius: 25, style: .continuous)
        return Button { onTap(action.selectorID) } label: {
            Text(action.label)
                .kitScaledFont(16, weight: .semibold)
                .foregroundStyle(action.enabled ? AppAccent.shell.onFill : Surface.meta)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 16)
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity, minHeight: 50)
                .background(fill(action), in: shape)
                .contentShape(shape)
        }
        .buttonStyle(.plain)
        .disabled(!action.enabled)
        .accessibilityIdentifier(action.selectorID)
    }

    private func fill(_ action: Centraid_Core_V1_RoomAction) -> Color {
        guard action.enabled else { return Surface.border }
        return action.destructive ? StateColor.red.fill : AppAccent.shell.fill
    }
}

/// "Not now", as a cross: in the card of one change, beside the sentence over several.
struct ChatDismissKey: View {
    let action: Centraid_Core_V1_RoomAction
    let onTap: (String) -> Void

    var body: some View {
        Button { onTap(action.selectorID) } label: {
            CentraidIconView(iconKey: action.icon, tint: Surface.body, size: 18)
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!action.enabled)
        .padding(.vertical, -8)
        .padding(.trailing, -10)
        .accessibilityLabel(action.label)
        .accessibilityIdentifier(action.selectorID)
    }
}

/// The mark its app draws, which cannot be ticked before the change is made.
private struct ChatChangeMark: View {
    let mark: Centraid_Core_V1_RoomMark

    var body: some View {
        RoomMarkView(mark: mark, onTap: { _ in })
            .allowsHitTesting(false)
            .accessibilityHidden(true)
            .padding(.horizontal, isCheck ? KitCheckBox.columnInset : 0)
    }

    private var isCheck: Bool {
        if case .check? = mark.kind { return true }
        return false
    }
}

/// "Sun → Thu".
private struct ChatMoves: View {
    let row: Centraid_Core_V1_RoomChatChangeRow

    var body: some View {
        if !row.before.isEmpty || !row.after.isEmpty {
            HStack(spacing: 5) {
                if !row.before.isEmpty {
                    Text(row.before).kitScaledFont(14).foregroundStyle(Surface.meta)
                }
                if !row.before.isEmpty, !row.after.isEmpty {
                    CentraidIconView(iconKey: "ArrowRight", tint: Surface.meta, size: 13, grows: true)
                        .flipsForRightToLeftLayoutDirection(true)
                }
                if !row.after.isEmpty {
                    Text(row.after)
                        .kitScaledFont(14, weight: .semibold)
                        .foregroundStyle(row.leftOut ? Surface.meta : Surface.ink)
                }
            }
        }
    }
}

private struct ChatChangeRowView: View {
    let row: Centraid_Core_V1_RoomChatChangeRow
    let onTap: (String) -> Void

    var body: some View {
        if row.selectorID.isEmpty {
            content.accessibilityElement(children: .ignore).accessibilityLabel(row.a11YLabel)
        } else {
            Button { onTap(row.selectorID) } label: { content }
                .buttonStyle(KitRowPress())
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(row.a11YLabel)
                .accessibilityAddTraits(row.leftOut ? .isButton : [.isButton, .isSelected])
                .accessibilityIdentifier(row.selectorID)
                .accessibilityAction { onTap(row.selectorID) }
        }
    }

    private var content: some View {
        HStack(spacing: 12) {
            lead
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) {
                    words.frame(minWidth: 0, idealWidth: 120, maxWidth: .infinity, alignment: .leading)
                    ChatMoves(row: row).fixedSize()
                }
                VStack(alignment: .leading, spacing: 4) {
                    words
                    ChatMoves(row: row)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .frame(minHeight: ChatCard.row)
        .contentShape(Rectangle())
    }

    private var words: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(row.title)
                .kitScaledFont(16)
                .foregroundStyle(row.leftOut ? Surface.meta : Surface.ink)
            ForEach(row.details, id: \.self) { detail in
                Text(detail).kitScaledFont(13).foregroundStyle(Surface.meta)
            }
        }
        .multilineTextAlignment(.leading)
    }

    @ViewBuilder
    private var lead: some View {
        if !row.selectorID.isEmpty {
            ChatKeepMark(on: !row.leftOut)
        } else if row.hasMark {
            ChatChangeMark(mark: row.mark)
        }
    }
}

private struct ChatKeepMark: View {
    let on: Bool

    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    var body: some View {
        let side: CGFloat = 22 * min(max(scale, 1), 1.75)
        ZStack {
            if on {
                Circle().fill(Surface.ink)
                CentraidIconView(iconKey: "Check", tint: Surface.page, size: side * 0.6, strokeWidth: 2.6)
            } else {
                Circle().strokeBorder(Surface.stroke, lineWidth: 2)
            }
        }
        .frame(width: side, height: side)
    }
}

/// A detail as a key: it opens a menu, or the small sheet the core draws.
private struct ChatFieldKey: View {
    let field: Centraid_Core_V1_RoomChatChangeField
    let hueKey: String
    let onTap: (String) -> Void

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        if field.hasMenu {
            RoomMenuKey(menu: field.menu, onTap: onTap) { face(opens: true) }
                .accessibilityLabel(spoken)
                .accessibilityIdentifier(field.menu.selectorID)
        } else if !field.selectorID.isEmpty {
            Button { onTap(field.selectorID) } label: { face(opens: true) }
                .buttonStyle(.plain)
                .accessibilityLabel(spoken)
                .accessibilityIdentifier(field.selectorID)
        } else {
            face(opens: false)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(spoken)
        }
    }

    private var spoken: String {
        field.a11YLabel.isEmpty || field.a11YLabel == field.label ? field.label : "\(field.a11YLabel), \(field.label)"
    }

    private var tint: Color {
        if let app = KitHue.appId(hueKey) { return AppAccent(app).text }
        return KitHue.color(hueKey, scheme: scheme) ?? Surface.meta
    }

    private func face(opens: Bool) -> some View {
        let shape = RoundedRectangle(cornerRadius: 22, style: .continuous)
        return HStack(spacing: 7) {
            if !field.icon.isEmpty {
                CentraidIconView(iconKey: field.icon, tint: tint, size: 16, grows: true)
            }
            Text(field.label)
                .kitScaledFont(15, weight: .semibold)
                .foregroundStyle(field.missing ? StateColor.amber.text : Surface.ink)
                .multilineTextAlignment(.leading)
            if opens {
                CentraidIconView(iconKey: "ChevronDown", tint: Surface.meta, size: 13, grows: true)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 4)
        .frame(minHeight: CentraidGeometry.targetMinCoarse)
        .background(field.missing ? StateColor.amber.tint : Surface.page, in: shape)
        .contentShape(shape)
    }
}
