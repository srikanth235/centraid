import SwiftUI

/// A grid of category tiles (`PartCategoryGrid.dc.html`): white card tiles two to a row, each with its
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
                    cardTile(list)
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

    @ScaledMetric(relativeTo: .subheadline) private var chip: CGFloat = 30

    private func fill(_ list: Centraid_Core_V1_RoomCategoryTile) -> Color {
        CanvasHue.color(for: list.glyph.hueKey, scheme: scheme, accent: accent)
    }

    private var reflow: Bool { dynamicTypeSize >= Theme.reflowSize }

    private func cardTile(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        Button { onTap(list.selectorID) } label: {
            Group {
                if reflow { rowFace(list) } else { gridFace(list) }
            }
            .padding(12)
            .frame(maxWidth: .infinity, minHeight: 76, alignment: .leading)
            .background(Surface.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(list.a11YLabel.isEmpty ? list.label : list.a11YLabel)
        .accessibilityIdentifier(list.selectorID)
    }

    private func chipView(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        let side = min(chip, reflow ? 44 : 60)
        return Circle()
            .fill(fill(list))
            .frame(width: side, height: side)
            .overlay(CentraidIconView(iconKey: list.glyph.icon, tint: .white, size: (side / 2).rounded()))
    }

    private func gridFace(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top) {
                chipView(list)
                Spacer(minLength: 4)
                countText(list)
            }
            Spacer(minLength: 4)
            Text(list.label)
                .font(.system(.subheadline, design: .default).weight(.semibold))
                .foregroundStyle(Surface.ink)
                .lineLimit(1)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func rowFace(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        HStack(spacing: 12) {
            chipView(list)
            Text(list.label)
                .font(.system(.title3, design: .default).weight(.semibold))
                .foregroundStyle(Surface.ink)
                .dynamicTypeSize(...Theme.reflowSize)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 4)
            countText(list)
        }
    }

    private func countText(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        Text(list.countLabel)
            .font(.system(.title2, design: .default).weight(.bold))
            .lineLimit(1)
            .minimumScaleFactor(0.5)
            .monospacedDigit()
            .foregroundStyle(Surface.ink)
            .dynamicTypeSize(...Theme.reflowSize)
    }

    private func bar(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        let stacked = dynamicTypeSize >= Theme.reflowSize
        let words = VStack(alignment: .leading, spacing: 2) {
            Text(list.label)
                .kitType(.row)
                .kitStrong()
                .foregroundStyle(.white)
                .fixedSize(horizontal: false, vertical: true)
            if stacked, !list.trailing.isEmpty {
                trailingText(list)
            }
        }
        return Button { onTap(list.selectorID) } label: {
            HStack(spacing: 12) {
                CentraidIconView(iconKey: list.glyph.icon, tint: .white, size: 20)
                words
                if !stacked {
                    Spacer(minLength: 8)
                    trailingText(list)
                }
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

    private func trailingText(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        Text(list.trailing)
            .kitType(.meta)
            .foregroundStyle(.white)
            .fixedSize(horizontal: false, vertical: true)
    }
}
