import SwiftUI

/// HOME'S HEADER: the vault's mark and name, one status line under it that says where the vault
/// stands (one verb when it needs one), and the room's tool keys as round glass circles.
struct RoomLockupBar: View {
    let header: Centraid_Core_V1_RoomHeader
    let onTap: (String) -> Void

    private let dotSize: CGFloat = 4.5
    private let dotLift: CGFloat = 4.5
    @ScaledMetric(relativeTo: .body) private var markSide: CGFloat = 36
    @Environment(\.dynamicTypeSize) private var typeSize

    @Environment(\.courtyardPull) private var pull
    @Environment(\.launchHandoff) private var handoff
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @Environment(\.courtyardBackedUp) private var backedUp

    private var lockup: Centraid_Core_V1_RoomLockup { header.lockup }

    /// The courtyard mark Rust sends; the first backup's landing fills room B before Rust says so.
    private var face: CourtyardFace {
        var face = CourtyardFace(lockup.courtyard)
        if backedUp {
            face.lit |= CourtyardRoom.backups.bit
            face.half &= ~CourtyardRoom.backups.bit
            face.coming &= ~CourtyardRoom.backups.bit
        }
        return face
    }

    private var dot: Color {
        switch lockup.statusTone {
        case .warning: return StateColor.red.fill
        case .seam: return StateColor.amber.fill
        case .pending: return Surface.meta
        default: return StateColor.green.fill
        }
    }

    /// The dot and the sentence as one run of text, read as the sentence alone: the dot is a mark, not a word.
    private var statusText: some View {
        (Text(Image(systemName: "circle.fill")).font(.system(size: dotSize)).foregroundColor(dot).baselineOffset(dotLift) + Text("  ") + Text(lockup.status).foregroundColor(Surface.meta)).centraidType("mono").accessibilityLabel(lockup.status)
    }

    @ViewBuilder
    private var statusVerb: some View {
        if !lockup.statusVerb.isEmpty {
            Text(lockup.statusVerb)
                .centraidType("mono")
                .kitStrong()
                .fixedSize(horizontal: false, vertical: true)
                .foregroundStyle(Surface.ink)
        }
    }

    private var statusLine: some View {
        Button {
            if !lockup.statusSelectorID.isEmpty { onTap(lockup.statusSelectorID) }
        } label: {
            Group {
                if typeSize.isAccessibilitySize {
                    VStack(alignment: .leading, spacing: 2) {
                        statusText.fixedSize(horizontal: false, vertical: true)
                        statusVerb
                    }
                } else {
                    HStack(spacing: 6) {
                        statusText.fixedSize(horizontal: false, vertical: true)
                        if !lockup.statusVerb.isEmpty {
                            Circle()
                                .fill(Surface.ink)
                                .frame(width: 2, height: 2)
                                .accessibilityHidden(true)
                                .accessibilityIdentifier("home-status-separator")
                        }
                        statusVerb
                    }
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
                .kitType(.sheetTitle)
                .foregroundStyle(Surface.ink)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("kit-header-title")
            if !lockup.status.isEmpty { statusLine }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var markView: some View {
        Button {
            if !lockup.courtyardSelectorID.isEmpty { onTap(lockup.courtyardSelectorID) }
        } label: {
            CourtyardMark(face: face, size: markSide)
                .frame(width: markSide, height: markSide)
                .hitArea()
        }
        .buttonStyle(.plain)
            .rotationEffect(.degrees(reduceMotion ? 0 : CourtyardChoreography.pullAngle(pull: pull)))
            .animation(.easeOut(duration: CourtyardTiming.snapBack), value: pull == 0)
            .opacity(handoff.hidesTarget ? 0 : 1)
            .animation(.easeIn(duration: 0.2), value: handoff.hidesTarget)
            .launchTarget(isMark: true)
            .accessibilityLabel(lockup.courtyardLabel)
            .accessibilityAddTraits(.isButton)
            .accessibilityIdentifier(lockup.courtyardSelectorID.isEmpty ? "home-vault-mark" : lockup.courtyardSelectorID)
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
                    RoomHeaderKeyView(key: key, grows: true, onTap: onTap)
                }
            }
        }
    }

    var body: some View {
        RoomLockupLayout(stacked: typeSize.isAccessibilitySize) {
            markView
            text.accessibilitySortPriority(1)
            keys.accessibilitySortPriority(0)
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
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
            total = mark.width + text.width + keys.width + 20
        }
        if stacked {
            let top = max(mark.height, keys.height)
            let text = subviews[1].sizeThatFits(ProposedViewSize(width: total, height: nil))
            return (
                CGSize(width: total, height: top + 8 + text.height),
                [
                    CGRect(x: 0, y: (top - mark.height) / 2, width: mark.width, height: mark.height),
                    CGRect(x: 0, y: top + 8, width: total, height: text.height),
                    CGRect(x: total - keys.width, y: (top - keys.height) / 2, width: keys.width, height: keys.height),
                ]
            )
        }
        let textWidth = max(0, total - mark.width - keys.width - 20)
        let text = subviews[1].sizeThatFits(ProposedViewSize(width: textWidth, height: nil))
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
