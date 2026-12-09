import SwiftUI

/// HOME'S HEADER: the vault's mark and name, one status line under it that says where the vault
/// stands (one verb when it needs one), and the room's tool keys as round glass circles.
struct RoomLockupBar: View {
    let header: Centraid_Core_V1_RoomHeader
    let onTap: (String) -> Void

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.isLargestText) private var largestText
    @ScaledMetric(relativeTo: .footnote) private var dotSize: CGFloat = 4.5
    @ScaledMetric(relativeTo: .footnote) private var dotLift: CGFloat = 4.5
    @ScaledMetric(relativeTo: .footnote) private var markSide: CGFloat = 36

    private var lockup: Centraid_Core_V1_RoomLockup { header.lockup }

    /// The vault's mark is a white tile with the letter in ink, as the boards draw it; it wears no hue.
    private var mark: (ground: Color, ink: Color) { (Surface.card, Surface.ink) }

    private var dot: Color {
        switch lockup.statusTone {
        case .warning: return StateColor.red.fill
        case .seam: return StateColor.amber.fill
        default: return StateColor.green.fill
        }
    }

    /// The dot and the sentence as one run of text, read as the sentence alone: the dot is a mark, not a word.
    private var statusText: some View {
        (Text(Image(systemName: "circle.fill")).font(.system(size: dotSize)).foregroundColor(dot).baselineOffset(dotLift) + Text("  ") + Text(lockup.status).foregroundColor(Surface.meta)).centraidType("mono").accessibilityLabel(lockup.status)
    }

    private var statusLine: some View {
        let stacked = dynamicTypeSize.isAccessibilitySize
        let layout = stacked
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2))
            : AnyLayout(HStackLayout(spacing: 6))
        return Button {
            if !lockup.statusSelectorID.isEmpty { onTap(lockup.statusSelectorID) }
        } label: {
            layout {
                statusText
                    .fixedSize(horizontal: false, vertical: true)
                if !lockup.statusVerb.isEmpty {
                    if !stacked {
                        Text("·")
                            .centraidType("mono")
                            .foregroundStyle(Surface.meta)
                            .accessibilityHidden(true)
                            .accessibilityIdentifier("home-status-separator")
                    }
                    Text(lockup.statusVerb)
                        .centraidType("mono")
                        .fontWeight(.bold)
                        .lineLimit(1)
                        .fixedSize()
                        .foregroundStyle(Surface.ink)
                }
            }
            .frame(minHeight: 24)
            .hitArea()
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(lockup.statusSelectorID)
    }

    private var text: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(header.title)
                .centraidType("sheetKey")
                .foregroundStyle(Surface.ink)
                .lineLimit(largestText ? nil : 1)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("kit-header-title")
            if !lockup.status.isEmpty { statusLine }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var markView: some View {
        Text(lockup.initial)
            .centraidType("smallStrong", scales: !largestText)
            .foregroundStyle(mark.ink)
            .lineLimit(1)
            .minimumScaleFactor(0.5)
            .frame(width: largestText ? 36 : markSide, height: largestText ? 36 : markSide)
            .background(mark.ground, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .accessibilityHidden(true)
            .accessibilityIdentifier("home-vault-mark")
    }

    private var keys: some View {
        HStack(spacing: 6) {
            ForEach(header.keys, id: \.selectorID) { key in
                if key.role == .tool {
                    KitIconKey(
                        iconKey: key.icon,
                        label: key.label,
                        glass: true,
                        flat: true,
                        identifier: key.selectorID
                    ) { onTap(key.selectorID) }
                    .disabled(!key.enabled)
                } else {
                    RoomHeaderKeyView(key: key, onTap: onTap)
                }
            }
        }
    }

    var body: some View {
        RoomLockupLayout(stacked: largestText) {
            markView
            text.accessibilitySortPriority(largestText ? 0 : 1)
            keys.accessibilitySortPriority(largestText ? 1 : 0)
        }
        .padding(.horizontal, CentraidGeometry.widgetInset)
        .padding(.top, 12)
        .padding(.bottom, 8)
    }
}

private struct RoomLockupLayout: Layout {
    let stacked: Bool

    private func arrangement(width: CGFloat?, subviews: Subviews) -> (size: CGSize, frames: [CGRect]) {
        guard subviews.count == 3 else { return (.zero, []) }
        let mark = subviews[0].sizeThatFits(.unspecified)
        let keys = subviews[2].sizeThatFits(.unspecified)
        let total: CGFloat
        if let width, width.isFinite {
            total = max(0, width)
        } else {
            let text = subviews[1].sizeThatFits(.unspecified)
            total = stacked ? max(mark.width + 10 + keys.width, text.width) : mark.width + text.width + keys.width + 20
        }
        let textWidth = stacked ? total : max(0, total - mark.width - keys.width - 20)
        let text = subviews[1].sizeThatFits(ProposedViewSize(width: textWidth, height: nil))
        if stacked {
            let top = max(mark.height, keys.height)
            return (
                CGSize(width: total, height: top + 6 + text.height),
                [
                    CGRect(x: 0, y: (top - mark.height) / 2, width: mark.width, height: mark.height),
                    CGRect(x: 0, y: top + 6, width: textWidth, height: text.height),
                    CGRect(x: total - keys.width, y: (top - keys.height) / 2, width: keys.width, height: keys.height),
                ]
            )
        }
        let height = max(mark.height, max(text.height, keys.height))
        return (
            CGSize(width: total, height: height),
            [
                CGRect(x: 0, y: (height - mark.height) / 2, width: mark.width, height: mark.height),
                CGRect(x: mark.width + 10, y: (height - text.height) / 2, width: textWidth, height: text.height),
                CGRect(x: total - keys.width, y: (height - keys.height) / 2, width: keys.width, height: keys.height),
            ]
        )
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        arrangement(width: proposal.width, subviews: subviews).size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let frames = arrangement(width: bounds.width, subviews: subviews).frames
        for (index, frame) in frames.enumerated() {
            subviews[index].place(
                at: CGPoint(x: bounds.minX + frame.minX, y: bounds.minY + frame.minY),
                anchor: .topLeading,
                proposal: ProposedViewSize(width: frame.width, height: frame.height)
            )
        }
    }
}
