import SwiftUI

/// An item's tags as chips, then a dashed "Add a tag" chip, wrapping onto as many lines as they need.
struct RoomTagsBlock: View {
    let tags: Centraid_Core_V1_RoomTags
    let callbacks: RoomCallbacks
    var inset = true

    @Environment(\.rowInCard) private var inCard

    private var onTap: (String) -> Void { callbacks.tap }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if tags.hasInput, !tags.closeSelectorID.isEmpty, case .text(let text)? = tags.input.input {
                VStack(alignment: .leading, spacing: 8) {
                    chipRow(inline: tags.input, text: text)
                    if text.hasSuggest, KitSuggestionList.isOpen(text.suggest) {
                        KitSuggestionList(suggest: text.suggest, onTap: onTap)
                    }
                }
                .background(TagDismissal(selector: tags.closeSelectorID, onTap: onTap))
            } else {
                chipRow(inline: nil, text: nil)
                if tags.hasInput {
                    RoomTagInput(field: tags.input, closeSelectorID: tags.closeSelectorID, callbacks: callbacks)
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(tags.a11YLabel)
        .accessibilityIdentifier(tags.selectorID)
        .padding(.horizontal, inCard != .no ? 14 : inset ? CentraidGeometry.pageMargin : 0)
        .padding(.vertical, inCard != .no ? 8 : 4)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func chipRow(inline field: Centraid_Core_V1_RoomField?, text: Centraid_Core_V1_RoomText?) -> some View {
        // Removable chips already leave clear space at the end of the touch target.
        let separate = tags.chips.contains { $0.removeSelectorID.isEmpty }
        return KitWrapLayout(spacing: separate ? 4 : 0, lineSpacing: 0, constrainToWidth: true) {
            ForEach(Array(tags.chips.enumerated()), id: \.offset) { _, chip in
                tagChip(chip)
            }
            if let field, let text {
                RoomInlineTagField(field: field, text: text, callbacks: callbacks)
            }
            if tags.hasAdd, !tags.add.label.isEmpty {
                Button { onTap(tags.add.selectorID) } label: {
                    HStack(spacing: 4) {
                        CentraidIconView(iconKey: "Plus", tint: Surface.meta, size: 12)
                        Text(tags.add.label)
                            .kitType(.meta)
                            .foregroundStyle(Surface.meta)
                    }
                    .padding(.horizontal, 8)
                    .frame(minHeight: 32)
                    .overlay(
                        Capsule().strokeBorder(Surface.border, style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
                    )
                    .frame(minHeight: CentraidGeometry.targetMinCoarse)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(!tags.add.enabled)
                .accessibilityIdentifier(tags.add.selectorID)
            }
        }
    }

    private func tagChip(_ chip: Centraid_Core_V1_RoomChip) -> some View {
        RoomTagChip(chip: chip, onTap: onTap)
    }
}

/// A tag on its capsule: its word opens the tag, its X takes it off. A chip with a glyph and no X is an
/// offer to add.
struct RoomTagChip: View {
    let chip: Centraid_Core_V1_RoomChip
    let onTap: (String) -> Void

    private var opens: Bool { !chip.selectorID.isEmpty }
    private var comesOff: Bool { !chip.removeSelectorID.isEmpty }
    private var offered: Bool { !chip.icon.isEmpty && !comesOff }

    var body: some View {
        HStack(spacing: 0) {
            if opens {
                Button { onTap(chip.selectorID) } label: {
                    word
                        .frame(
                            minWidth: CentraidGeometry.targetMinCoarse,
                            minHeight: CentraidGeometry.targetMinCoarse,
                            alignment: comesOff ? .trailing : .center
                        )
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier(chip.selectorID)
            } else {
                word
            }
            if comesOff {
                Button { onTap(chip.removeSelectorID) } label: {
                    // Keep the glyph next to the word without shrinking either button.
                    CentraidIconView(iconKey: "X", tint: Surface.meta, size: 12)
                        .frame(width: 24)
                        .frame(
                            width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse,
                            alignment: .leading
                        )
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .fixedSize()
                .accessibilityLabel(chip.removeLabel.isEmpty ? KitWords.removeChip(label: chip.label) : chip.removeLabel)
                .accessibilityIdentifier(chip.removeSelectorID)
            }
        }
        .background {
            Group {
                if offered {
                    RoundedRectangle(cornerRadius: 16)
                        .strokeBorder(Surface.border, style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
                } else {
                    RoundedRectangle(cornerRadius: 16).fill(Surface.fill)
                }
            }
            .padding(.trailing, comesOff ? CentraidGeometry.targetMinCoarse - 32 : 0)
            .padding(.vertical, opens || comesOff ? (CentraidGeometry.targetMinCoarse - 32) / 2 : 0)
        }
    }

    private var word: some View {
        HStack(spacing: 4) {
            if !chip.icon.isEmpty {
                CentraidIconView(iconKey: chip.icon, tint: offered ? Surface.meta : Surface.ink, size: offered ? 12 : 15)
                    .accessibilityHidden(true)
            }
            Text(chip.label)
                .kitType(.meta)
                .foregroundStyle(offered ? Surface.meta : Surface.ink)
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.leading, comesOff ? 12 : 8)
        .padding(.trailing, comesOff ? 0 : 8)
        .padding(.vertical, opens ? 12 : 4)
        .frame(minHeight: 32)
    }
}

/// Lays its children out left to right, centred on each line, starting a new line when the next does not fit.
struct KitWrapLayout: Layout {
    var spacing: CGFloat = 8
    var lineSpacing: CGFloat = 8
    var baselineAligned = false
    var constrainToWidth = false

    private struct Item {
        let size: CGSize
        let baseline: CGFloat
    }

    private func item(_ subview: LayoutSubview, width: CGFloat) -> Item {
        var size = subview.sizeThatFits(.unspecified)
        if constrainToWidth, size.width > width {
            size = subview.sizeThatFits(ProposedViewSize(width: width, height: nil))
        }
        let baseline = baselineAligned ? subview.dimensions(in: ProposedViewSize(size))[.firstTextBaseline] : 0
        return Item(size: size, baseline: baseline)
    }

    private func lineSize(_ items: [Item]) -> (ascent: CGFloat, height: CGFloat) {
        guard baselineAligned else { return (0, items.map(\.size.height).max() ?? 0) }
        let ascent = items.map(\.baseline).max() ?? 0
        let descent = items.map { $0.size.height - $0.baseline }.max() ?? 0
        return (ascent, ascent + descent)
    }

    private func lines(_ subviews: Subviews, width: CGFloat) -> [[(index: Int, item: Item)]] {
        var rows: [[(index: Int, item: Item)]] = [[]]
        var x: CGFloat = 0
        for (index, subview) in subviews.enumerated() {
            let measured = item(subview, width: width)
            if x > 0, x + measured.size.width > width {
                rows.append([])
                x = 0
            }
            rows[rows.count - 1].append((index, measured))
            x += measured.size.width + spacing
        }
        return rows
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? .infinity
        var widest: CGFloat = 0, height: CGFloat = 0
        for (row, line) in lines(subviews, width: width).enumerated() {
            if line.isEmpty { continue }
            height += (row > 0 ? lineSpacing : 0) + lineSize(line.map(\.item)).height
            widest = max(widest, line.map(\.item.size.width).reduce(0, +) + spacing * CGFloat(line.count - 1))
        }
        return CGSize(width: proposal.width ?? widest, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for line in lines(subviews, width: bounds.width) {
            if line.isEmpty { continue }
            let measure = lineSize(line.map(\.item))
            var x = bounds.minX
            for (index, measured) in line {
                let top = baselineAligned ? measure.ascent - measured.baseline : (measure.height - measured.size.height) / 2
                subviews[index].place(at: CGPoint(x: x, y: y + top), proposal: ProposedViewSize(measured.size))
                x += measured.size.width + spacing
            }
            y += measure.height + lineSpacing
        }
    }
}

/// A notification as the phone shows it: Centraid's icon, the source line, the bold title and the body.
struct RoomNoticeBlock: View {
    let notice: Centraid_Core_V1_RoomNotice

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            CourtyardMark(size: 24)
                .frame(width: 36, height: 36)
                .background(
                    Surface.fill,
                    in: RoundedRectangle(cornerRadius: 36 * CentraidGeometry.iconChipRadiusRatio, style: .continuous)
                )
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                if !notice.source.isEmpty {
                    Text(notice.source)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                }
                Text(notice.title)
                    .kitType(.key)
                    .foregroundStyle(Surface.ink)
                if !notice.body.isEmpty {
                    Text(notice.body)
                        .kitType(.row)
                        .foregroundStyle(Surface.body)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(14)
        .background(Surface.card, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(Surface.border, lineWidth: 1))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(notice.selectorID)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 6)
    }
}

/// The field in the chips' own row: bare and focused; its suggestions drop under the row.
private struct RoomInlineTagField: View {
    let field: Centraid_Core_V1_RoomField
    let text: Centraid_Core_V1_RoomText
    let callbacks: RoomCallbacks
    @Environment(\.appAccent) private var accent

    var body: some View {
        RoomTextField(
            selectorID: field.selectorID,
            label: "",
            hint: field.hint,
            error: field.error,
            focusedOnAppear: field.focused,
            text: text,
            onEdit: { nextSeq, value in callbacks.change(field.selectorID, nextSeq, .text(value)) },
            bare: true,
            drawsSuggestions: false,
            onTap: callbacks.tap,
            onSend: { callbacks.send(text.submitSelectorID, field.selectorID, $0) }
        )
        .textInputAutocapitalization(.never)
        .autocorrectionDisabled(true)
        .frame(width: 168)
        .overlay(alignment: .bottom) { Rectangle().fill(accent.fill).frame(height: 1.5).accessibilityHidden(true) }
        .accessibilityIdentifier("tag-field-input")
    }
}

/// The field that stands where the add chip was: focused, its suggestion list under it, closing when focus leaves.
private struct RoomTagInput: View {
    let field: Centraid_Core_V1_RoomField
    let closeSelectorID: String
    let callbacks: RoomCallbacks

    var body: some View {
        RoomFieldView(field: field, callbacks: callbacks)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled(true)
            .padding(.horizontal, -CentraidGeometry.pageMargin)
            .accessibilityIdentifier("tag-field-input")
            .background(TagDismissal(selector: closeSelectorID, onTap: callbacks.tap))
    }
}

private struct TagDismissal: View {
    let selector: String
    let onTap: (String) -> Void
    @State private var armedFor: String?

    var body: some View {
        DismissOnTapOutside(armed: armedFor == selector) { onTap(selector) }
            .task(id: selector) {
                armedFor = nil
                guard !selector.isEmpty else { return }
                try? await Task.sleep(for: .milliseconds(600))
                guard !Task.isCancelled else { return }
                armedFor = selector
            }
    }
}
