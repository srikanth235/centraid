import SwiftUI

/// A KEY THAT OPENS A ROOM MENU: the platform's own popover menu, or, when Rust marks the menu a
/// sheet (`RoomMenu.sheet`), the icon sheet the boards draw for a detail page's "…" (NoteMenu,
/// PersonMenu): the item's name as the title, a tile on every row, the trash row last.
struct RoomMenuKey<Face: View>: View {
    let menu: Centraid_Core_V1_RoomMenu
    var underKey = false
    let onTap: (String) -> Void
    @ViewBuilder let face: () -> Face

    @State private var presented = false

    var body: some View {
        if menu.sheet {
            Button { presented = true } label: { face() }
                .buttonStyle(.plain)
                .sheet(isPresented: $presented) {
                    OptionSheet(title: menu.title) {
                        RoomMenuBlock(menu: menu) { selector in
                            presented = false
                            onTap(selector)
                        }
                    }
                }
        } else if underKey {
            Button { presented = true } label: { face() }
                .buttonStyle(.plain)
                .kitMenu(menu, isPresented: $presented) { onTap($0.selectorID) }
        } else {
            Menu {
                RoomMenuContent(menu: menu, onTap: onTap)
            } label: {
                face()
            }
            .menuStyle(.button)
            .buttonStyle(.plain)
        }
    }
}
