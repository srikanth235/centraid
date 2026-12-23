import SwiftUI

/// A grid of category tiles (`PartCategoryGrid.dc.html`): white card tiles two to a row, each with its
/// icon, count and name; or, for choices, an app's mark over one word, four to a row.
struct RoomCategoryGridBlock: View {
    let smart: Centraid_Core_V1_RoomCategoryGrid
    let onTap: (String) -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.appAccent) private var accent
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        Group {
            if smart.choices && reflow {
                choiceList
            } else {
                grid
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, smart.choices ? 0 : 4)
        .padding(.bottom, 12)
    }

    @ScaledMetric(relativeTo: .subheadline) private var chip: CGFloat = 30

    private var reflow: Bool { dynamicTypeSize >= Theme.reflowSize }

    private var spacing: CGFloat { smart.choices ? 8 : 10 }

    private var grid: some View {
        LazyVGrid(
            columns: Array(
                repeating: GridItem(.flexible(), spacing: spacing, alignment: .top),
                count: smart.choices ? 4 : reflow ? 1 : 2
            ),
            spacing: spacing
        ) {
            ForEach(Array(smart.tiles.enumerated()), id: \.offset) { _, list in
                key(list) {
                    Group {
                        if smart.choices {
                            choiceFace(list)
                        } else if reflow {
                            rowFace(list).padding(12)
                        } else {
                            gridFace(list).padding(12)
                        }
                    }
                    .frame(maxWidth: .infinity, minHeight: smart.choices ? 72 : 76, alignment: smart.choices ? .center : .leading)
                    .kitCard()
                }
            }
        }
    }

    private var choiceList: some View {
        VStack(spacing: 0) {
            ForEach(Array(smart.tiles.enumerated()), id: \.offset) { index, list in
                key(list) {
                    rowFace(list)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .frame(maxWidth: .infinity, minHeight: 64, alignment: .leading)
                }
                if index < smart.tiles.count - 1 { KitHairline(inset: 14) }
            }
        }
        .kitCard()
    }

    private func key(_ list: Centraid_Core_V1_RoomCategoryTile, @ViewBuilder face: () -> some View) -> some View {
        Button { onTap(list.selectorID) } label: {
            face().contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(list.a11YLabel.isEmpty ? list.label : list.a11YLabel)
        .accessibilityIdentifier(list.selectorID)
    }

    private func chipView(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        let side = min(chip, reflow ? 44 : 60)
        return RoundedRectangle(cornerRadius: side * CentraidGeometry.iconChipRadiusRatio, style: .continuous)
            .fill(CanvasHue.color(for: list.glyph.hueKey, scheme: scheme, accent: accent))
            .frame(width: side, height: side)
            .overlay(CentraidIconView(iconKey: list.glyph.icon, tint: .white, size: (side / 2).rounded()))
    }

    private func choiceFace(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        VStack(spacing: 6) {
            chipView(list)
            Text(list.label)
                .kitType(.meta)
                .foregroundStyle(Surface.ink)
                .lineLimit(1)
                .minimumScaleFactor(0.75)
        }
        .padding(.horizontal, 3)
        .padding(.vertical, 8)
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
                .kitType(.action)
                .foregroundStyle(Surface.ink)
                .lineLimit(1)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func rowFace(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        HStack(spacing: 12) {
            chipView(list)
            Text(list.label)
                .kitType(smart.choices ? .row : .key)
                .foregroundStyle(Surface.ink)
                .lineLimit(1)
                .minimumScaleFactor(0.5)
            Spacer(minLength: 4)
            if !list.countLabel.isEmpty { countText(list) }
        }
    }

    private func countText(_ list: Centraid_Core_V1_RoomCategoryTile) -> some View {
        Text(list.countLabel)
            .kitType(.hero)
            .lineLimit(1)
            .minimumScaleFactor(0.5)
            .monospacedDigit()
            .foregroundStyle(Surface.ink)
            .dynamicTypeSize(...Theme.reflowSize)
    }
}
