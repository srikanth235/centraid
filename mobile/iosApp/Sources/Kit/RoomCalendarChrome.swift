import SwiftUI

/// The header's leading chip ("‹ November" on Calendar's Day and Week): drawn in place of the title.
struct RoomLeadChip: ToolbarContent {
    let key: Centraid_Core_V1_RoomKey
    let onTap: (String) -> Void
    var accessibilityHidden = false

    var body: some ToolbarContent {
        ToolbarItem(placement: .topBarLeading) {
            Button { onTap(key.selectorID) } label: {
                HStack(spacing: 4) {
                    if !key.icon.isEmpty {
                        CentraidIconView(iconKey: key.icon, tint: Surface.ink, size: 16)
                    }
                    Text(key.label)
                        .kitType(.row)
                        .kitStrong()
                        .foregroundStyle(Surface.ink)
                        .lineLimit(1)
                        .fixedSize()
                }
                .padding(.horizontal, 6)
            }
            .accessibilityLabel(key.label)
            .accessibilityIdentifier(key.selectorID)
            .accessibilityHidden(accessibilityHidden)
        }
    }
}
