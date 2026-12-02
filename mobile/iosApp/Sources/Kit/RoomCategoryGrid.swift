import SwiftUI

/// A grid of category tiles (`PartCategoryGrid.dc.html`): coloured tiles two to a row, each with its
/// icon, count and name, then the optional bar.
struct RoomCategoryGridBlock: View {
    let smart: Centraid_Core_V1_RoomCategoryGrid
    let onTap: (String) -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.appAccent) private var accent
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        let columns = Array(
            repeating: GridItem(.flexible(), spacing: 10),
            count: dynamicTypeSize >= Theme.reflowSize ? 1 : 2
        )
        VStack(spacing: 10) {
            LazyVGrid(columns: columns, spacing: 10) {
                ForEach(Array(smart.tiles.enumerated()), id: \.offset) { _, list in
                    tile(list)
                }
            }
            if smart.hasBar {
                bar(smart.bar)
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 4)
        .padding(.bottom, 12)
    }

    private func fill(_ list: Centraid_Core_V1_RoomCategoryTile) -> Color {
        CanvasHue.color(for: list.glyph.hueKey, scheme: scheme, accent: accent)
    }

    @ViewBuilder
    private func tile(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        if smart.card {
            cardTile(list)
        } else {
            solidTile(list)
        }
    }

    private func cardTile(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        Button { onTap(list.selectorID) } label: {
            VStack(alignment: .leading, spacing: 0) {
                HStack(alignment: .top) {
                    Circle()
                        .fill(fill(list))
                        .frame(width: 30, height: 30)
                        .overlay(CentraidIconView(iconKey: list.glyph.icon, tint: .white, size: 15))
                    Spacer(minLength: 4)
                    Text(list.countLabel)
                        .font(.system(size: 22, weight: .bold))
                        .monospacedDigit()
                        .foregroundStyle(Surface.ink)
                }
                Spacer(minLength: 4)
                Text(list.label)
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(Surface.ink)
                    .lineLimit(1)
            }
            .padding(12)
            .frame(maxWidth: .infinity, minHeight: 76, alignment: .leading)
            .background(Surface.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(list.a11YLabel.isEmpty ? list.label : list.a11YLabel)
        .accessibilityIdentifier(list.selectorID)
    }

    private func solidTile(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        Button { onTap(list.selectorID) } label: {
            VStack(alignment: .leading, spacing: 0) {
                HStack(alignment: .top) {
                    CentraidIconView(iconKey: list.glyph.icon, tint: .white, size: 22)
                    Spacer(minLength: 4)
                    Text(list.countLabel)
                        .font(.system(size: 28, weight: .bold))
                        .monospacedDigit()
                        .foregroundStyle(.white)
                }
                Spacer(minLength: 6)
                Text(list.label)
                    .kitType(.row)
                    .fontWeight(.semibold)
                    .foregroundStyle(.white)
                    .lineLimit(2)
            }
            .padding(14)
            .frame(maxWidth: .infinity, minHeight: 92, alignment: .leading)
            .background(fill(list), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(list.a11YLabel.isEmpty ? list.label : list.a11YLabel)
        .accessibilityIdentifier(list.selectorID)
    }

    private func bar(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        let stacked = dynamicTypeSize >= Theme.reflowSize
        let layout = stacked
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(spacing: 12))
        return Button { onTap(list.selectorID) } label: {
            layout {
                CentraidIconView(iconKey: list.glyph.icon, tint: .white, size: 20)
                Text(list.label)
                    .kitType(.row)
                    .fontWeight(.semibold)
                    .foregroundStyle(.white)
                    .fixedSize(horizontal: false, vertical: true)
                if !stacked { Spacer(minLength: 8) }
                Text(list.trailing)
                    .kitType(.meta)
                    .foregroundStyle(.white.opacity(0.85))
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, stacked ? 12 : 0)
            .frame(maxWidth: .infinity, minHeight: 64, alignment: .leading)
            .background(fill(list), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(list.a11YLabel.isEmpty ? list.label : list.a11YLabel)
        .accessibilityIdentifier(list.selectorID)
    }
}
