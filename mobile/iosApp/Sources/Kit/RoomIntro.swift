import SwiftUI

/// A whole first page (`PartIntro`): the mark, a title, a sentence, the points, and the primary pill
/// with its quiet verb pinned to the foot of the screen.
struct RoomIntroBlock: View {
    let intro: Centraid_Core_V1_RoomIntro
    let onTap: (String) -> Void

    private static let markSize: CGFloat = 72

    @Environment(\.launchHandoff) private var handoff
    @State private var pageHeight: CGFloat = 0

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            mark
            Text(intro.title)
                .kitType(.title)
                .foregroundStyle(Surface.ink)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("kit-header-title")
                .padding(.top, 22)
            if !intro.body.isEmpty {
                Text(intro.body)
                    .kitType(.row)
                    .foregroundStyle(Surface.body)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 10)
            }
            VStack(spacing: 0) {
                ForEach(Array(intro.points.enumerated()), id: \.offset) { index, point in
                    if index > 0 {
                        Rectangle()
                            .fill(Surface.line)
                            .frame(height: CentraidGeometry.hairline)
                            .padding(.leading, 60)
                    }
                    pointRow(point)
                        .modifier(CourtyardRise(index: index))
                }
            }
            .kitBorderedCard()
            .padding(.top, 30)
            Spacer(minLength: 32)
            VStack(spacing: 8) {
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
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier(intro.secondary.selectorID)
                }
            }
        }
        .padding(.horizontal, 24)
        .padding(.top, 40)
        .padding(.bottom, 24)
        .frame(minHeight: pageHeight, alignment: .top)
        .background {
            Color.clear
                .containerRelativeFrame(.vertical)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { pageHeight = $0 }
        }
    }

    private var mark: some View {
        CentraidMark(size: Self.markSize)
            .opacity(handoff.hidesTarget ? 0 : 1)
            .launchTarget(isMark: true)
            .accessibilityElement()
            .accessibilityLabel("Centraid")
    }

    private func pointRow(_ point: Centraid_Core_V1_RoomIntroPoint) -> some View {
        HStack(spacing: 14) {
            if point.glyph.hasMark {
                CourtyardMark(point.glyph.mark, size: 30)
            } else {
                CentraidIconView(iconKey: point.glyph.icon, tint: Surface.ink, size: 20)
                    .frame(width: 30, height: 30)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(point.title)
                    .centraidType("sheetKey")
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
        .padding(.vertical, 13)
        .accessibilityElement(children: .combine)
    }
}
