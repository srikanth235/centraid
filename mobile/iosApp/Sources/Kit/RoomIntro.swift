import SwiftUI

/// A whole first page (`PartIntro`): the mark, a title, a sentence, the points, and the primary pill
/// with its quiet verb pinned to the foot of the screen.
struct RoomIntroBlock: View {
    let intro: Centraid_Core_V1_RoomIntro
    let onTap: (String) -> Void

    private static let markSize: CGFloat = 104

    var body: some View {
        VStack(spacing: 0) {
            headCard {
            mark
            Text(intro.title)
                .kitType(.title)
                .foregroundStyle(Surface.ink)
                .multilineTextAlignment(.center)
                .lineLimit(1)
                .minimumScaleFactor(0.6)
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
            }
            if intro.carded, !intro.pointsHeading.isEmpty {
                Text(intro.pointsHeading)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.top, 24)
                    .padding(.bottom, 6)
                    .padding(.leading, 4)
            }
            VStack(alignment: .leading, spacing: 22) {
                ForEach(Array(intro.points.enumerated()), id: \.offset) { _, point in
                    pointRow(point)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .modifier(IntroPointsCard(carded: intro.carded))
            .padding(.top, intro.carded ? 0 : 36)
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
        .padding(.horizontal, intro.carded ? CentraidGeometry.pageMargin : 32)
        .padding(.top, 40)
        .padding(.bottom, 24)
        .containerRelativeFrame(.vertical, alignment: .top) { height, _ in height }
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
            CentraidIconView(iconKey: point.glyph.icon, tint: Surface.ink, size: 20)
                .frame(width: 40, height: 40)
                .background(Surface.fill, in: RoundedRectangle(cornerRadius: 12))
            VStack(alignment: .leading, spacing: 2) {
                Text(point.title)
                    .centraidType("sheetKey")
                    .foregroundStyle(Surface.ink)
                Text(point.body)
                    .kitType(.row)
                    .foregroundStyle(Surface.meta)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

private extension RoomIntroBlock {
    @ViewBuilder
    func headCard<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        if intro.carded {
            VStack(spacing: 0) { content() }
                .frame(maxWidth: .infinity)
                .padding(20)
                .kitCard()
        } else {
            content()
        }
    }
}

private struct IntroPointsCard: ViewModifier {
    let carded: Bool

    @ViewBuilder
    func body(content: Content) -> some View {
        if carded {
            content.padding(16).kitCard()
        } else {
            content
        }
    }
}
