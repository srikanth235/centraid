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
                    }
                    Text(lockup.statusVerb)
                        .centraidType("mono")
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
            .centraidType("smallStrong")
            .foregroundStyle(mark.ink)
            .kitScaledSquare(36, relativeTo: .footnote)
            .background(mark.ground, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .accessibilityHidden(true)
    }

    private var fixedMark: some View {
        Text(lockup.initial)
            .centraidType("smallStrong", scales: false)
            .foregroundStyle(mark.ink)
            .frame(width: 36, height: 36)
            .background(mark.ground, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .accessibilityHidden(true)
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
        Group {
            if largestText {
                // At the largest sizes the mark keeps its size and shares the top row with the keys,
                // and the name and status take the full width under them, so the header stays short.
                VStack(alignment: .leading, spacing: 6) {
                    HStack(alignment: .center, spacing: 10) {
                        fixedMark
                        Spacer(minLength: 0)
                        keys
                    }
                    text
                }
            } else {
                HStack(spacing: 10) {
                    markView
                    text
                    keys
                }
            }
        }
        .padding(.horizontal, CentraidGeometry.widgetInset)
        .padding(.top, 12)
        .padding(.bottom, 8)
    }
}
