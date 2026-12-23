import SwiftUI

/// The band on a page's head: violet on an earlier version, amber (with its glyph) on a warning.
struct RoomBannerBlock: View {
    let banner: Centraid_Core_V1_RoomBanner
    @Environment(\.colorScheme) private var scheme

    private var warning: Bool { banner.tone == .warning }

    var body: some View {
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
