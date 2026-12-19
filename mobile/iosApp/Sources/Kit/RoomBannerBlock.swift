import SwiftUI

/// The violet band on an earlier version: the moment it shows, and that it is read only.
struct RoomBannerBlock: View {
    let banner: Centraid_Core_V1_RoomBanner
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(banner.title)
                .kitType(.key)
                .foregroundStyle(Surface.ink)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            if !banner.body.isEmpty {
                Text(banner.body)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            (KitHue.color("violet", scheme: scheme) ?? Surface.fill).opacity(0.14),
            in: RoundedRectangle(cornerRadius: 16, style: .continuous)
        )
        .accessibilityElement(children: .combine)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 6)
    }
}
