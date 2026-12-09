import SwiftUI

/// A whole first page (`PartIntro`): the mark, a title, a sentence, the points, and the primary pill
/// with its quiet verb pinned to the foot of the screen.
struct RoomIntroBlock: View {
    let intro: Centraid_Core_V1_RoomIntro
    let onTap: (String) -> Void
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @ScaledMetric private var pointTile: CGFloat = 40

    private static let markSize: CGFloat = 104

    var body: some View {
        VStack(spacing: 0) {
            mark
            Text(intro.title)
                .kitType(.title)
                .foregroundStyle(Surface.ink)
                .multilineTextAlignment(.center)
                .kitLineLimit(1)
                .minimumScaleFactor(0.6)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("kit-header-title")
                .padding(.top, 28)
                .padding(.bottom, 8)
            if !intro.body.isEmpty {
                Text(intro.body)
                    .kitType(.row)
                    .foregroundStyle(Surface.meta)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
            }
            VStack(alignment: .leading, spacing: 22) {
                ForEach(Array(intro.points.enumerated()), id: \.offset) { _, point in
                    pointRow(point)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, 36)
            Spacer(minLength: 32)
            VStack(spacing: 10) {
                if intro.hasPrimary {
                    KitInkButton(label: intro.primary.label, identifier: intro.primary.selectorID) {
                        onTap(intro.primary.selectorID)
                    }
                }
                if intro.hasSecondary {
                    Button { onTap(intro.secondary.selectorID) } label: {
                        Text(intro.secondary.label)
                            .centraidType("sheetKey")
                            .foregroundStyle(Surface.ink)
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier(intro.secondary.selectorID)
                }
            }
        }
        .padding(.horizontal, 32)
        .padding(.top, 40)
        .padding(.bottom, 24)
        .modifier(IntroFill(pinned: dynamicTypeSize < Theme.reflowSize))
    }

    private var mark: some View {
        ZStack {
            RoundedRectangle(cornerRadius: Self.markSize * 27 / 120)
                .fill(Surface.card)
            RoundedRectangle(cornerRadius: Self.markSize * 27 / 120)
                .strokeBorder(Surface.border, lineWidth: 1.5)
            CentraidMark(size: Self.markSize * 92 / 120)
        }
        .frame(width: Self.markSize, height: Self.markSize)
        .accessibilityElement()
        .accessibilityLabel("Centraid")
    }

    private func pointRow(_ point: Centraid_Core_V1_RoomIntroPoint) -> some View {
        HStack(alignment: .top, spacing: 16) {
            CentraidIconView(iconKey: point.glyph.icon, tint: Surface.ink, size: (min(pointTile, 72) / 2).rounded())
                .frame(width: min(pointTile, 72), height: min(pointTile, 72))
                .background(Surface.fill, in: RoundedRectangle(cornerRadius: min(pointTile, 72) * 0.3))
            VStack(alignment: .leading, spacing: 2) {
                Text(point.title)
                    .centraidType("sheetKey")
                    .foregroundStyle(Surface.ink)
                    .fixedSize(horizontal: false, vertical: true)
                Text(point.body)
                    .kitType(.row)
                    .foregroundStyle(Surface.meta)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

private struct IntroFill: ViewModifier {
    let pinned: Bool

    func body(content: Content) -> some View {
        if pinned {
            content.containerRelativeFrame(.vertical, alignment: .top) { height, _ in height }
        } else {
            content
        }
    }
}
