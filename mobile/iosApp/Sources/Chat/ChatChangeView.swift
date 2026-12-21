import SwiftUI

/// A write the chat proposed or made: a card to confirm while it waits, one receipt line once it is settled.
struct ChatChangeView: View {
    let change: Centraid_Core_V1_RoomChatChange
    let onTap: (String) -> Void

    var body: some View {
        switch ChatChangeDraw.of(change) {
        case .card: ChatProposalCard(change: change, onTap: onTap)
        case .receipts: ChatReceipts(change: change, onTap: onTap)
        case .nothing: EmptyView()
        }
    }
}

private struct ChatReceipts: View {
    let change: Centraid_Core_V1_RoomChatChange
    let onTap: (String) -> Void

    private var steps: [Centraid_Core_V1_RoomChatChangeStep] { change.steps.filter { !$0.receipt.isEmpty } }

    var body: some View {
        if steps.count == 1 {
            line(steps[0])
        } else {
            VStack(alignment: .leading, spacing: 10) {
                Text(change.heading).kitScaledFont(13).foregroundStyle(Surface.meta)
                ForEach(Array(steps.enumerated()), id: \.offset) { index, step in
                    if index > 0 { Rectangle().fill(Surface.line).frame(height: CentraidGeometry.hairline) }
                    line(step)
                }
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Surface.card, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).stroke(Surface.border, lineWidth: 1))
        }
    }

    private func line(_ step: Centraid_Core_V1_RoomChatChangeStep) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .top, spacing: 8) {
                glyph.padding(.top, 1).accessibilityHidden(true)
                Text("\(Text(verbatim: step.receipt).fontWeight(.semibold).foregroundColor(Surface.ink)) \(Text(verbatim: step.title).foregroundColor(Surface.meta))")
                    .kitScaledFont(15)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if step.hasUndo {
                    Button { onTap(step.undo.selectorID) } label: {
                        Text(step.undo.label)
                            .kitScaledFont(15, weight: .semibold)
                            .foregroundStyle(Surface.ink)
                            .frame(minWidth: 44, minHeight: 44)
                            .padding(.vertical, -13)
                    }
                    .buttonStyle(.plain)
                    .disabled(!step.undo.enabled)
                    .accessibilityIdentifier(step.undo.selectorID)
                }
            }
            if !step.note.isEmpty {
                Text(step.note)
                    .kitScaledFont(13)
                    .foregroundStyle(StateColor.red.text)
                    .padding(.leading, 26)
            }
        }
    }

    @ViewBuilder
    private var glyph: some View {
        switch change.state {
        case .done:
            Circle().fill(StateColor.green.fill)
                .frame(width: 18, height: 18)
                .overlay(CentraidIconView(iconKey: "Check", tint: AppAccent("").onFill, size: 11))
        case .undone:
            CentraidIconView(iconKey: "Reset", tint: Surface.meta, size: 18)
        default:
            CentraidIconView(iconKey: "AlertCircle", tint: StateColor.red.text, size: 18)
        }
    }
}

private struct ChatProposalCard: View {
    let change: Centraid_Core_V1_RoomChatChange
    let onTap: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(change.heading).kitScaledFont(13).foregroundStyle(Surface.meta)
            ForEach(Array(change.steps.enumerated()), id: \.offset) { _, step in
                stepRow(step).padding(.top, 10)
            }
            if !asked.isEmpty { fieldsSection.padding(.top, 10) }
            if !change.remaining.isEmpty {
                Text(change.remaining).kitType(.meta).foregroundStyle(Surface.meta).padding(.top, 8)
            }
            if !change.note.isEmpty {
                Text(change.note).kitScaledFont(13).foregroundStyle(Surface.meta).padding(.top, 10)
            }
            if !change.actions.isEmpty { actions.padding(.top, 14) }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Surface.card, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).stroke(Surface.border, lineWidth: 1))
    }

    private var actions: some View {
        HStack(spacing: 8) {
            ForEach(Array(change.actions.enumerated()), id: \.offset) { index, action in
                let primary = index == 0
                let quiet = !primary && index == change.actions.count - 1
                Button { onTap(action.selectorID) } label: {
                    Text(action.label)
                        .kitScaledFont(15, weight: quiet ? .medium : .semibold)
                        .foregroundStyle(primary ? primaryText(action) : quiet ? Surface.meta : Surface.ink)
                        .padding(.horizontal, quiet ? 8 : 12)
                        .frame(maxWidth: quiet ? nil : .infinity, minHeight: 44)
                        .background(Capsule().fill(primary ? primaryFill(action) : Color.clear))
                        .overlay(Capsule().stroke(primary || quiet ? Color.clear : Surface.border, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .disabled(!action.enabled)
                .accessibilityIdentifier(action.selectorID)
            }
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
        HStack(spacing: 12) {
            Circle().strokeBorder(Surface.meta, lineWidth: 1.6)
                .frame(width: 22, height: 22)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(step.title).kitScaledFont(16, weight: .semibold).foregroundStyle(Surface.ink)
                if !step.meta.isEmpty {
                    Text(step.meta).kitScaledFont(13).foregroundStyle(Surface.meta)
                }
                if !step.changes.isEmpty {
                    Text(step.changes).kitScaledFont(14).foregroundStyle(Surface.ink)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    /// The fields that need the member: missing, ambiguous, with a question or a way to change them.
    private var asked: [Centraid_Core_V1_RoomChatChangeField] {
        change.fields.filter { $0.missing || $0.ambiguous || $0.hasAction || !$0.question.isEmpty || !$0.choices.isEmpty }
    }

    private var fieldsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            KitWrapLayout(spacing: 6, lineSpacing: 6) {
                ForEach(Array(asked.enumerated()), id: \.offset) { _, field in fieldPill(field) }
            }
            ForEach(Array(asked.enumerated()), id: \.offset) { _, field in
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
                                            .frame(minHeight: 44)
                                            .background(Capsule().stroke(Surface.border, lineWidth: 1))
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
            Button { onTap(field.action.selectorID) } label: { pill.frame(minHeight: 44) }
                .buttonStyle(.plain)
                .disabled(!field.action.enabled)
                .accessibilityIdentifier(field.action.selectorID)
        } else {
            pill
        }
    }
}
