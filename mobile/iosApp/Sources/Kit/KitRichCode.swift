import SwiftUI
import UIKit

enum NoteCodeType {
    static let size: CGFloat = 14
    static let radius: CGFloat = 12
    static let inset = EdgeInsets(top: 12, leading: 14, bottom: 12, trailing: 14)

    static func resolve(_ typeSize: DynamicTypeSize) -> CentraidResolvedType {
        let traits = UITraitCollection(preferredContentSizeCategory: min(typeSize, Theme.textSizeCap).contentSizeCategory)
        let scaled = UIFontMetrics(forTextStyle: .subheadline).scaledValue(for: size, compatibleWith: traits)
        return CentraidResolvedType(font: .monospacedSystemFont(ofSize: scaled, weight: .regular), lineHeight: scaled * 1.5)
    }
}

struct KitRichCode<Words: View>: View {
    let code: Centraid_Core_V1_RoomRichCode
    let onTap: (String) -> Void
    @ViewBuilder let words: () -> Words

    @State private var room: CGFloat = 0

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: NoteCodeType.radius, style: .continuous) }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Text(code.label).kitType(.meta).foregroundStyle(Surface.meta)
                Spacer(minLength: 8)
                if !code.copy.selectorID.isEmpty { copy }
            }
            .padding(.leading, NoteCodeType.inset.leading)
            .frame(minHeight: CentraidGeometry.targetMinCoarse)
            Rectangle().fill(Surface.line).frame(height: 1)
            ScrollView(.horizontal, showsIndicators: false) {
                words()
                    .frame(minWidth: max(room - NoteCodeType.inset.leading - NoteCodeType.inset.trailing, 0), alignment: .leading)
                    .padding(NoteCodeType.inset)
            }
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { room = $0 }
        }
        .background(Surface.card, in: shape)
        .overlay { shape.strokeBorder(Surface.border, lineWidth: 1).allowsHitTesting(false) }
        .clipShape(shape)
        .environment(\.layoutDirection, .leftToRight)
        .accessibilityElement(children: .contain)
    }

    private var copy: some View {
        Button { onTap(code.copy.selectorID) } label: {
            HStack(spacing: 6) {
                CentraidIconView(iconKey: code.copy.icon.isEmpty ? "Copy" : code.copy.icon, tint: Surface.ink, size: 15, grows: true)
                Text(code.copy.label).kitType(.group).foregroundStyle(Surface.ink)
            }
            .padding(.horizontal, 14)
            .frame(minHeight: CentraidGeometry.targetMinCoarse)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(code.copy.selectorID)
    }
}

struct KitCodeWords: View {
    let text: String
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let type = NoteCodeType.resolve(typeSize)
        let delta = max(0, type.lineHeight - type.font.lineHeight)
        Text(text)
            .font(.system(size: type.font.pointSize, design: .monospaced))
            .lineSpacing(delta)
            .padding(.vertical, delta / 2)
            .foregroundStyle(Surface.ink)
            .fixedSize()
    }
}
