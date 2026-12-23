import SwiftUI

/// The band on a page's head: violet on an earlier version, amber (with its glyph) on a warning, and a
/// plain card with one sentence and its key when the phone keeps something from the page.
struct RoomBannerBlock: View {
    let banner: Centraid_Core_V1_RoomBanner
    let onTap: (String) -> Void
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    private var warning: Bool { banner.tone == .warning }

    var body: some View {
        if banner.tone == .neutral {
            line
        } else {
            band
        }
    }

    private var line: some View {
        let layout = dynamicTypeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0))
            : AnyLayout(HStackLayout(spacing: 12))
        return layout {
            Text(banner.title)
                .kitType(.meta)
                .foregroundStyle(Surface.ink)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.vertical, 8)
            if banner.hasAction {
                Button(banner.action.label) { onTap(banner.action.selectorID) }
                    .kitType(.key)
                    .foregroundStyle(Surface.ink)
                    .buttonStyle(.plain)
                    .fixedSize(horizontal: !dynamicTypeSize.isAccessibilitySize, vertical: true)
                    .frame(minHeight: CentraidGeometry.targetMinCoarse)
                    .contentShape(Rectangle())
                    .accessibilityIdentifier(banner.action.selectorID)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Surface.card, in: RoundedRectangle(cornerRadius: CentraidScale.cardRadius, style: .continuous))
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 6)
    }

    private var band: some View {
        HStack(alignment: .top, spacing: 10) {
            if warning, !banner.icon.isEmpty {
                CentraidIconView(iconKey: banner.icon, tint: StateColor.amber.fill, size: 18)
                    .padding(.top, 2)
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(banner.title)
                    .kitType(warning ? .row : .key)
                    .foregroundStyle(Theme.color(warning ? "textDeepAmber" : "textDeepViolet", scheme))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                if !banner.body.isEmpty {
                    Text(banner.body)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            warning ? StateColor.amber.tint : (KitHue.color("violet", scheme: scheme) ?? Surface.fill).opacity(0.14),
            in: RoundedRectangle(cornerRadius: CentraidScale.cardRadius, style: .continuous)
        )
        .accessibilityElement(children: .combine)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 6)
    }
}
