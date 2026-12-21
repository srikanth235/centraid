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
                chipRow(inline: tags.input, text: text)
                if text.hasSuggest, KitSuggestionList.isOpen(text.suggest) {
                    KitSuggestionList(suggest: text.suggest, onTap: onTap)
                }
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
        KitWrapLayout(spacing: 8, lineSpacing: 8) {
            ForEach(Array(tags.chips.enumerated()), id: \.offset) { _, chip in
                tagChip(chip)
            }
            if let field, let text {
                RoomInlineTagField(field: field, text: text, closeSelectorID: tags.closeSelectorID, callbacks: callbacks)
            }
            if tags.hasAdd, !tags.add.label.isEmpty {
                Button { onTap(tags.add.selectorID) } label: {
                    HStack(spacing: 4) {
                        CentraidIconView(iconKey: "Plus", tint: Surface.meta, size: 12)
                        Text(tags.add.label)
                            .kitType(.meta)
                            .foregroundStyle(Surface.meta)
                    }
                    .padding(.horizontal, 12)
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

/// A tag on its capsule, with its remove key; a chip that is itself a key ("Add a tag") is pressed.
struct RoomTagChip: View {
    let chip: Centraid_Core_V1_RoomChip
    let onTap: (String) -> Void

    var body: some View {
        if chip.selectorID.isEmpty {
            capsule
        } else {
            Button { onTap(chip.selectorID) } label: { capsule }
                .buttonStyle(.plain)
                .accessibilityIdentifier(chip.selectorID)
        }
    }

    private var capsule: some View {
        HStack(spacing: 4) {
            Text(chip.label)
                .kitType(.meta)
                .foregroundStyle(chip.selectorID.isEmpty ? Surface.ink : Surface.meta)
                .lineLimit(1)
            if !chip.removeSelectorID.isEmpty {
                Button { onTap(chip.removeSelectorID) } label: {
                    CentraidIconView(iconKey: "X", tint: Surface.meta, size: 10)
                        .frame(width: 24, height: 24)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(KitWords.removeChip(label: chip.label))
                .accessibilityIdentifier(chip.removeSelectorID)
            }
        }
        .padding(.leading, 12)
        .padding(.trailing, chip.removeSelectorID.isEmpty ? 12 : 4)
        .frame(minHeight: 32)
        .background { if chip.selectorID.isEmpty { Capsule().fill(Surface.fill) } }
        .overlay {
            if !chip.selectorID.isEmpty {
                Capsule().strokeBorder(Surface.border, style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
            }
        }
    }
}

/// Lays its children out left to right, starting a new line when the next does not fit.
struct KitWrapLayout: Layout {
    var spacing: CGFloat = 8
    var lineSpacing: CGFloat = 8
    var baselineAligned = false

    private struct Item {
        let size: CGSize
        let baseline: CGFloat
    }

    private func item(_ subview: LayoutSubview) -> Item {
        let size = subview.sizeThatFits(.unspecified)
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
            let measured = item(subview)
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
                let top = baselineAligned ? measure.ascent - measured.baseline : 0
                subviews[index].place(at: CGPoint(x: x, y: y + top), proposal: ProposedViewSize(measured.size))
                x += measured.size.width + spacing
            }
            y += measure.height + lineSpacing
        }
    }
}

/// A notification as the phone shows it: the app's tile, the source line, the bold title and the body.
struct RoomNoticeBlock: View {
    let notice: Centraid_Core_V1_RoomNotice

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Group {
                if notice.icon.isEmpty {
                    Color.clear
                } else {
                    CentraidIconView(iconKey: notice.icon, tint: .white, size: 18)
                }
            }
            .frame(width: 36, height: 36)
            .background(
                AppAccent(notice.appID).fill,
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

/// The field in the chips' own row: bare, focused, closing when focus leaves; its suggestions drop under the row.
private struct RoomInlineTagField: View {
    let field: Centraid_Core_V1_RoomField
    let text: Centraid_Core_V1_RoomText
    let closeSelectorID: String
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
            onTap: callbacks.tap
        )
        .textInputAutocapitalization(.never)
        .autocorrectionDisabled(true)
        .frame(width: 168)
        .overlay(alignment: .bottom) { Rectangle().fill(accent.fill).frame(height: 1.5).accessibilityHidden(true) }
        .accessibilityIdentifier("tag-field-input")
        .background(TagDismissal(selector: closeSelectorID, onTap: callbacks.tap))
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

private struct DismissOnTapOutside: UIViewRepresentable {
    let armed: Bool
    let onClose: () -> Void

    func makeUIView(context: Context) -> UIView { UIView() }

    func updateUIView(_ view: UIView, context: Context) {
        context.coordinator.onClose = onClose
        context.coordinator.armed = armed
        context.coordinator.attach(to: view)
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        var onClose: () -> Void = {}
        var armed = false
        private weak var window: UIWindow?
        private weak var host: UIView?
        private var recognizer: UITapGestureRecognizer?

        func attach(to view: UIView) {
            host = view
            guard recognizer == nil, let window = view.window else { return }
            let tap = UITapGestureRecognizer(target: self, action: #selector(tapped))
            tap.cancelsTouchesInView = false
            tap.delegate = self
            window.addGestureRecognizer(tap)
            self.window = window
            recognizer = tap
        }

        @objc private func tapped() { if armed { onClose() } }

        func gestureRecognizer(_ gesture: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
            guard armed, let host else { return false }
            return !host.convert(host.bounds, to: nil).contains(touch.location(in: nil))
        }

        func gestureRecognizer(
            _ gesture: UIGestureRecognizer,
            shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer
        ) -> Bool { true }

        deinit { if let recognizer { window?.removeGestureRecognizer(recognizer) } }
    }
}
