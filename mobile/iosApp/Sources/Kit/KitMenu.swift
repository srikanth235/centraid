import SwiftUI

/// THE FUNNEL'S MENU, drawn by the kit inside a popover anchored under its key (`FilterMenu.dc.html`,
/// `PartFilter`): the sections Rust finished, rows 44 tall, a check column only in a section that holds a
/// choice, and the Filter item's chevron with the filters that are on under its word.
struct KitMenuList: View {
    let menu: Centraid_Core_V1_RoomMenu
    let onTap: (Centraid_Core_V1_RoomMenuItem) -> Void

    static let width: CGFloat = 262

    var body: some View {
        let choice = menu.sections.contains { $0.items.contains(where: \.checked) }
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(menu.sections.enumerated()), id: \.offset) { index, section in
                    if index > 0 {
                        Rectangle().fill(Surface.border).frame(height: CentraidGeometry.hairline).padding(.vertical, 4).accessibilityHidden(true)
                    }
                    if !section.heading.isEmpty {
                        Text(section.heading)
                            .kitType(.meta)
                            .foregroundStyle(Surface.meta)
                            .padding(.leading, choice ? 40 : 16)
                            .padding(.top, 4)
                            .padding(.bottom, 2)
                            .accessibilityAddTraits(.isHeader)
                    }
                    ForEach(Array(section.items.enumerated()), id: \.element.selectorID) { position, item in
                        if position > 0, !choice {
                            Rectangle().fill(Surface.line).frame(height: CentraidGeometry.hairline).accessibilityHidden(true)
                        }
                        row(item, choice: choice)
                    }
                }
            }
            .padding(.vertical, 4)
        }
        .scrollBounceBehavior(.basedOnSize)
        .frame(width: Self.width)
        .frame(maxHeight: 520)
        .accessibilityIdentifier(menu.selectorID)
    }

    private func row(_ item: Centraid_Core_V1_RoomMenuItem, choice: Bool) -> some View {
        let ink = !item.enabled ? Surface.meta : (item.destructive ? StateColor.red.text : Surface.ink)
        return Button { onTap(item) } label: {
            HStack(spacing: 10) {
                if choice {
                    CentraidIconView(iconKey: "Check", tint: Surface.ink, size: 16)
                        .opacity(item.checked ? 1 : 0)
                        .frame(width: 16)
                        .accessibilityHidden(true)
                }
                VStack(alignment: .leading, spacing: 1) {
                    Text(item.label).kitType(.row).foregroundStyle(ink)
                    if !item.secondary.isEmpty {
                        Text(item.secondary).kitType(.meta).foregroundStyle(Surface.meta)
                    }
                }
                Spacer(minLength: 0)
                if item.chevron {
                    CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 14)
                        .accessibilityHidden(true)
                } else if !item.icon.isEmpty {
                    CentraidIconView(iconKey: item.icon, tint: ink, size: 18)
                        .accessibilityHidden(true)
                }
            }
            .padding(.horizontal, choice ? 14 : 16)
            .padding(.vertical, 4)
            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(KitRowPress())
        .disabled(!item.enabled)
        .accessibilityAddTraits(item.checked ? .isSelected : [])
        .accessibilityIdentifier(item.selectorID.isEmpty ? "kit-menu-row" : item.selectorID)
    }
}

extension View {
    /// The header's menus use the kit's list: a system menu takes the bar's scheme, which is dark over photographs.
    func kitMenu(
        _ menu: Centraid_Core_V1_RoomMenu,
        isPresented: Binding<Bool>,
        onPick: @escaping (Centraid_Core_V1_RoomMenuItem) -> Void
    ) -> some View {
        popover(isPresented: isPresented, attachmentAnchor: .rect(.bounds), arrowEdge: .top) {
            KitMenuList(menu: menu) { item in
                isPresented.wrappedValue = false
                onPick(item)
            }
            .presentationCompactAdaptation(.popover)
        }
    }
}
