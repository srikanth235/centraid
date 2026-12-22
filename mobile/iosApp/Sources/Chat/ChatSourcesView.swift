import SwiftUI

/// What the answer drew on, under it: the vault items in one card, each in its app's colour.
struct ChatSourcesView: View {
    let items: [Centraid_Core_V1_RoomChatItem]
    let onTap: (String) -> Void

    var body: some View {
        VStack(spacing: 0) {
            ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                if index > 0 { KitHairline(inset: 12) }
                row(item)
            }
        }
        .background(Surface.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Surface.line, lineWidth: 1))
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
    }

    @ViewBuilder
    private func row(_ item: Centraid_Core_V1_RoomChatItem) -> some View {
        let content = VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 12) {
                tile(item)
                VStack(alignment: .leading, spacing: 1) {
                    Text(item.title)
                        .kitScaledFont(15, weight: .semibold)
                        .foregroundStyle(item.gone ? Surface.meta : Surface.ink)
                    if !item.meta.isEmpty {
                        Text(item.meta).kitScaledFont(13).foregroundStyle(Surface.meta).lineLimit(2)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if !item.selectorID.isEmpty {
                    CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta.opacity(0.7), size: 16)
                        .accessibilityHidden(true)
                }
            }
            if item.hasSecret {
                RoomFactsBlock(facts: .with { $0.facts = [item.secret]; $0.revealLabel = item.revealLabel; $0.hideLabel = item.hideLabel; $0.copyLabel = item.copyLabel }, onTap: onTap)
            }
        }
        .padding(12)
        .frame(minHeight: 44)
        .opacity(item.gone ? 0.6 : 1)
        if item.selectorID.isEmpty {
            content
        } else {
            Button { onTap(item.selectorID) } label: { content.contentShape(Rectangle()) }
                .buttonStyle(.plain)
                .accessibilityIdentifier(item.selectorID)
        }
    }

    private func tile(_ item: Centraid_Core_V1_RoomChatItem) -> some View {
        let accent = AppAccent(item.appKey)
        return RoundedRectangle(cornerRadius: 9, style: .continuous)
            .fill(accent.tint ?? Surface.fill)
            .frame(width: 32, height: 32)
            .overlay {
                if item.appKey == "people" {
                    Text(Self.initials(item.title))
                        .kitScaledFont(12, weight: .semibold)
                        .foregroundStyle(accent.text)
                } else {
                    CentraidIconView(iconKey: Self.glyph(item.appKey), tint: accent.text, size: 16)
                }
            }
            .accessibilityHidden(true)
    }

    static func glyph(_ appKey: String) -> String {
        switch appKey {
        case "calendar": "Calendar"
        case "reminders": "Todo"
        case "money": "Coin"
        case "notes", "docs": "FileText"
        case "health": "Heart"
        case "photos": "Image"
        case "locker": "Lock"
        case "people": "Users"
        default: "Layers"
        }
    }

    static func initials(_ name: String) -> String {
        String(name.split(separator: " ").prefix(2).compactMap(\.first)).uppercased()
    }
}
