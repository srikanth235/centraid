import SwiftUI

/// HOME'S HEADER: the vault's mark and name, one status line under it that says where the vault
/// stands (one verb when it needs one), and the room's tool keys as round glass circles.
struct RoomLockupBar: View {
    let header: Centraid_Core_V1_RoomHeader
    let onTap: (String) -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.isLargestText) private var largestText

    private var lockup: Centraid_Core_V1_RoomLockup { header.lockup }

    private var mark: (ground: Color, ink: Color) {
        guard let role = KitHue.role(lockup.hueKey) else {
            return (Surface.card, Surface.ink)
        }
        let hue = Theme.color(role, scheme)
        return (hue.opacity(scheme == .dark ? CentraidGeometry.iconChipTintDark : CentraidGeometry.iconChipTintLight), hue)
    }

    private var dot: Color {
        switch lockup.statusTone {
        case .warning: return StateColor.red.fill
        case .seam: return StateColor.amber.fill
        default: return StateColor.green.fill
        }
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
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Circle().fill(dot).frame(width: 7, height: 7)
                    Text(lockup.status)
                        .centraidType("mono")
                        .foregroundStyle(Surface.meta)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if !lockup.statusVerb.isEmpty {
                    if !stacked {
                        Text("·")
                            .centraidType("mono")
                            .foregroundStyle(Surface.meta)
                    }
                    Text(lockup.statusVerb)
                        .centraidType("mono")
                        .foregroundStyle(Theme.color("link", scheme))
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
                VStack(alignment: .leading, spacing: 8) {
                    HStack(alignment: .top, spacing: 10) {
                        markView
                        text
                    }
                    HStack(spacing: 0) {
                        Spacer(minLength: 0)
                        keys
                    }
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
