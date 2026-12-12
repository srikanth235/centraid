import SwiftUI

/// The one suggestion list: what `@`, `[[` and `#` offer in a note, a Reminders field or Chat.
/// One card, one row (icon on its app's tint, title, noun); the caller places it.
struct KitSuggestionList: View {
    static let rowHeight: CGFloat = 48

    let suggest: Centraid_Core_V1_RoomNoteMentionSuggest
    var horizontalInset: CGFloat = 0
    let onTap: (String) -> Void
    @Environment(\.colorScheme) private var colorScheme

    static func isOpen(_ suggest: Centraid_Core_V1_RoomNoteMentionSuggest?) -> Bool {
        guard let suggest else { return false }
        return !suggest.candidates.isEmpty || !suggest.unavailable.isEmpty
    }

    static func height(rows: Int) -> CGFloat {
        min(CGFloat(max(rows, 1)) * rowHeight, rowHeight * 3 + 24)
    }

    var height: CGFloat { Self.height(rows: suggest.candidates.count) }

    var body: some View {
        let list = VStack(spacing: 0) {
            if !suggest.unavailable.isEmpty {
                Text(suggest.unavailable).kitType(.meta).foregroundStyle(Surface.meta).padding(12)
            }
            ForEach(suggest.candidates, id: \.selectorID) { candidate in
                row(candidate)
            }
        }
        Group {
            if CGFloat(suggest.candidates.count) * Self.rowHeight > Self.rowHeight * 3 + 24 {
                ScrollView(.vertical, showsIndicators: false) { list }
            } else {
                list
            }
        }
        .frame(height: height)
        .background(Surface.card, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(Surface.border, lineWidth: 1))
        .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
        .shadow(color: .black.opacity(0.10), radius: 12, y: 3)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(KitWords.NOTE_FORMAT_MENTION)
    }

    private func row(_ candidate: Centraid_Core_V1_RoomNoteMentionCandidate) -> some View {
        let accent = AppAccent(candidate.appKey)
        return Button { onTap(candidate.selectorID) } label: {
            HStack(spacing: 12) {
                CentraidIconView(iconKey: candidate.icon, tint: accent.fill, size: 15)
                    .frame(width: 30, height: 30)
                    .background(
                        accent.tint ?? accent.wash(dark: colorScheme == .dark),
                        in: RoundedRectangle(cornerRadius: 11, style: .continuous)
                    )
                Text(candidate.title)
                    .kitType(.row)
                    .fontWeight(.medium)
                    .foregroundStyle(Surface.ink)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if !candidate.noun.isEmpty {
                    Text(candidate.noun)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .lineLimit(1)
                }
            }
            .padding(.horizontal, 16)
            .frame(minHeight: Self.rowHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(candidate.selectorID)
    }
}
