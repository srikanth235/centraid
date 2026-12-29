import SwiftUI

struct KitRichPicture: View {
    let picture: Centraid_Core_V1_RoomRichPicture
    let onTap: (String) -> Void

    private let shape = RoundedRectangle(cornerRadius: 12, style: .continuous)

    private var spoken: String { picture.caption.isEmpty ? picture.media.thumb.alt : picture.caption }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if picture.media.selectorID.isEmpty {
                image.accessibilityElement(children: .ignore).accessibilityLabel(spoken).accessibilityAddTraits(.isImage)
            } else {
                Button { onTap(picture.media.selectorID) } label: { image.contentShape(shape) }
                    .buttonStyle(.plain)
                    .accessibilityLabel(spoken)
                    .accessibilityAddTraits(.isImage)
                    .accessibilityIdentifier(picture.media.selectorID)
                    .modifier(KitHoldMenu(menu: picture.hasMenu ? picture.menu : nil, onTap: onTap))
            }
            if !picture.caption.isEmpty {
                Text(picture.caption)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .accessibilityHidden(true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var image: some View {
        RoomMediaPicture(media: picture.media).clipShape(shape)
    }
}

struct KitHoldMenu: ViewModifier {
    let menu: Centraid_Core_V1_RoomMenu?
    let onTap: (String) -> Void

    func body(content: Content) -> some View {
        if let menu, !menu.sections.isEmpty {
            content.contextMenu {
                if menu.title.isEmpty {
                    RoomMenuContent(menu: menu, onTap: onTap)
                } else {
                    Section(menu.title) { RoomMenuContent(menu: menu, onTap: onTap) }
                }
            }
        } else {
            content
        }
    }
}
