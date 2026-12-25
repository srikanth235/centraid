import SwiftUI

/// A whole first page (`PartIntro`): the mark, a title, a sentence, the points, and the primary pill
/// with its quiet verb pinned to the foot of the screen.
struct RoomIntroBlock: View {
    let intro: Centraid_Core_V1_RoomIntro
    let onTap: (String) -> Void

    private struct Spacing {
        let mark: CGFloat
        let top: CGFloat
        let title: CGFloat
        let body: CGFloat
        let card: CGFloat
        let point: CGFloat

        static let roomy = Spacing(mark: 72, top: 24, title: 22, body: 10, card: 30, point: 13)
        static let compact = Spacing(mark: 56, top: 16, title: 16, body: 8, card: 20, point: 9)
    }

    @Environment(\.launchHandoff) private var handoff
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        ViewThatFits(in: .vertical) {
            still(.roomy)
            still(.compact)
            VStack(spacing: 0) {
                ScrollView { explanation(.compact) }
                foot
            }
        }
    }

    private func still(_ spacing: Spacing) -> some View {
        VStack(spacing: 0) {
            explanation(spacing)
            Spacer(minLength: 0)
            foot
        }
    }

    private var foot: some View {
        VStack(spacing: 8) {
            if intro.hasPrimary {
                KitInkButton(label: intro.primary.label, identifier: intro.primary.selectorID) {
                    onTap(intro.primary.selectorID)
                }
            }
            if intro.hasSecondary {
                Button { onTap(intro.secondary.selectorID) } label: {
                    Text(intro.secondary.label)
                        .kitType(.key)
                        .foregroundStyle(Surface.ink)
                        .frame(maxWidth: .infinity, minHeight: 48)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier(intro.secondary.selectorID)
            }
        }
        .padding(.horizontal, 24)
        .padding(.vertical, 12)
    }

    private func explanation(_ spacing: Spacing) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            mark(size: spacing.mark)
            Text(intro.title)
                .kitType(.title)
                .foregroundStyle(Surface.ink)
                .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 1)
                .minimumScaleFactor(0.85)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("kit-header-title")
                .padding(.top, spacing.title)
            if !intro.body.isEmpty {
                Text(intro.body)
                    .kitType(.row)
                    .foregroundStyle(Surface.body)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, spacing.body)
            }
            VStack(spacing: 0) {
                ForEach(Array(intro.points.enumerated()), id: \.offset) { index, point in
                    if index > 0 {
                        Rectangle()
                            .fill(Surface.line)
                            .frame(height: CentraidGeometry.hairline)
                            .padding(.leading, 60)
                    }
                    pointRow(point, vertical: spacing.point)
                        .modifier(CourtyardRise(index: index))
                }
            }
            .kitBorderedCard()
            .padding(.top, spacing.card)
        }
        .padding(.horizontal, 24)
        .padding(.top, spacing.top)
        .padding(.bottom, 16)
    }

    private func mark(size: CGFloat) -> some View {
        CentraidMark(size: size)
            .opacity(handoff.hidesTarget ? 0 : 1)
            .launchTarget(isMark: true)
            .accessibilityElement()
            .accessibilityLabel("Centraid")
    }

    private func pointRow(_ point: Centraid_Core_V1_RoomIntroPoint, vertical: CGFloat) -> some View {
        HStack(spacing: 14) {
            if point.glyph.hasMark {
                CourtyardMark(point.glyph.mark, size: 30)
            } else {
                CentraidIconView(iconKey: point.glyph.icon, tint: Surface.ink, size: 20)
                    .frame(width: 30, height: 30)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(point.title)
                    .kitType(.key)
                    .foregroundStyle(Surface.ink)
                    .fixedSize(horizontal: false, vertical: true)
                Text(point.body)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, vertical)
        .accessibilityElement(children: .combine)
    }
}
