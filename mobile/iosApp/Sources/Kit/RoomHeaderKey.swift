import SwiftUI

struct RoomHeaderKeyView: View {
    let key: Centraid_Core_V1_RoomKey
    var grows = false
    let onTap: (String) -> Void

    var body: some View {
        switch key.role {
        case .add where key.hasMenu:
            RoomMenuKey(menu: key.menu, underKey: true, onTap: onTap) {
                KitAccentFace(iconKey: key.icon.isEmpty ? "Plus" : key.icon, grows: grows)
            }
            .disabled(!key.enabled)
            .accessibilityLabel(key.label)
            .accessibilityIdentifier(key.selectorID)
        case .add:
            KitAccentKey(
                iconKey: key.icon.isEmpty ? "Plus" : key.icon,
                label: key.label,
                identifier: key.selectorID,
                enabled: key.enabled,
                grows: grows,
                action: { onTap(key.selectorID) }
            )
        case .menu:
            if key.hasMenu, !key.menu.sections.isEmpty {
                RoomMenuKey(menu: key.menu, onTap: onTap) {
                    ToolbarIconFace(iconKey: key.icon.isEmpty ? "MoreHoriz" : key.icon)
                        .headerKeyPlate()
                }
                .disabled(!key.enabled)
                .accessibilityLabel(key.label)
                .accessibilityIdentifier(key.selectorID)
            } else {
                ToolbarIcon(
                    iconKey: key.icon.isEmpty ? "MoreHoriz" : key.icon,
                    label: key.label,
                    identifier: key.selectorID,
                    action: { onTap(key.selectorID) }
                )
                .disabled(!key.enabled)
            }
        case .verb, .word:
            ToolbarVerb(label: key.label, identifier: key.selectorID) {
                onTap(key.selectorID)
            }
            .disabled(!key.enabled)
        case .tool, .leading, .unspecified, .UNRECOGNIZED:
            ToolbarIcon(
                iconKey: key.icon,
                label: key.label,
                identifier: key.selectorID,
                action: { onTap(key.selectorID) }
            )
            .disabled(!key.enabled)
        }
    }
}
