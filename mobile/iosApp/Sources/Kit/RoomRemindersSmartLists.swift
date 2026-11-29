import SwiftUI

/// Reminders' smart lists (`EmptyReminders.dc.html`): four list-coloured tiles two to a row, each
/// with its icon, count and name, then the Completed bar.
struct RoomRemindersSmartListsBlock: View {
    let smart: Centraid_Core_V1_RoomRemindersSmartLists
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
                ForEach(Array(smart.lists.enumerated()), id: \.offset) { _, list in
                    tile(list)
                }
            }
            if smart.hasCompleted {
                bar(smart.completed)
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 4)
        .padding(.bottom, 12)
    }

    private func fill(_ list: Centraid_Core_V1_RoomRemindersSmartList) -> Color {
        CanvasHue.color(for: list.glyph.hueKey, scheme: scheme, accent: accent)
    }

    private func tile(_ list: Centraid_Core_V1_RoomRemindersSmartList) -> some View {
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
                    .lineLimit(1)
            }
            .padding(14)
            .frame(maxWidth: .infinity, minHeight: 92, alignment: .leading)
            .background(fill(list), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(list.a11YLabel.isEmpty ? list.label : list.a11YLabel)
        .accessibilityIdentifier(list.selectorID)
    }

    private func bar(_ list: Centraid_Core_V1_RoomRemindersSmartList) -> some View {
        Button { onTap(list.selectorID) } label: {
            HStack(spacing: 12) {
                CentraidIconView(iconKey: list.glyph.icon, tint: .white, size: 20)
                Text(list.label)
                    .kitType(.row)
                    .fontWeight(.semibold)
                    .foregroundStyle(.white)
                Spacer(minLength: 8)
                Text(list.trailing)
                    .kitType(.meta)
                    .foregroundStyle(.white.opacity(0.85))
            }
            .padding(.horizontal, 14)
            .frame(maxWidth: .infinity, minHeight: 64, alignment: .leading)
            .background(fill(list), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(list.a11YLabel.isEmpty ? list.label : list.a11YLabel)
        .accessibilityIdentifier(list.selectorID)
    }
}
