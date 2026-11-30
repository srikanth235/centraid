import SwiftUI

/// A strip of shelf cards that scrolls sideways (`PartPhotoShelves`): each card its cover, or its
/// glyph on a quiet tile, then its name and how many it holds. At the largest text sizes the strip
/// stacks.
struct RoomPhotoShelvesBlock: View {
    let shelves: Centraid_Core_V1_RoomPhotoShelves
    let callbacks: RoomCallbacks

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var paths: [String: String] = [:]

    private static let side: CGFloat = 150

    private var refs: [String] {
        shelves.shelves.compactMap { $0.hasCover ? $0.cover.ref : nil }.filter(RoomStore.isOpaquePhotoReference)
    }

    var body: some View {
        Group {
            if dynamicTypeSize >= Theme.reflowSize {
                VStack(alignment: .leading, spacing: 20) {
                    ForEach(Array(shelves.shelves.enumerated()), id: \.offset) { _, shelf in card(shelf) }
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)
            } else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(alignment: .top, spacing: 12) {
                        ForEach(Array(shelves.shelves.enumerated()), id: \.offset) { _, shelf in card(shelf) }
                    }
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                }
            }
        }
        .task(id: "\(callbacks.photoScope)|\(refs.joined(separator: "|"))") {
            guard let resolve = callbacks.photoPaths, !refs.isEmpty else { return }
            let loaded = await resolve(refs)
            guard !Task.isCancelled else { return }
            paths = loaded
        }
    }

    private func card(_ shelf: Centraid_Core_V1_RoomPhotoShelf) -> some View {
        let path: String? = shelf.hasCover ? paths[shelf.cover.ref] : nil
        return RoomPhotoShelfCard(shelf: shelf, path: path, side: Self.side) {
            callbacks.tap(shelf.selectorID)
        }
    }
}

private struct RoomPhotoShelfCard: View {
    let shelf: Centraid_Core_V1_RoomPhotoShelf
    let path: String?
    let side: CGFloat
    let action: () -> Void

    private var shape: RoundedRectangle {
        RoundedRectangle(cornerRadius: CentraidScale.cardRadius, style: .continuous)
    }

    @ViewBuilder private var face: some View {
        if let path {
            ContentImage(path: path)
        } else {
            CentraidIconView(iconKey: shelf.glyph.icon, tint: AppAccent(shelf.glyph.hueKey).text, size: 28)
        }
    }

    private var words: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(shelf.title)
                .kitType(.row)
                .fontWeight(.semibold)
                .foregroundStyle(Surface.ink)
                .lineLimit(1)
            Text(shelf.countLabel)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
        }
        .frame(width: side, alignment: .leading)
    }

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 6) {
                shape
                    .fill(Surface.fill)
                    .frame(width: side, height: side)
                    .overlay { face }
                    .clipShape(shape)
                words
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(shelf.a11YLabel)
        .accessibilityIdentifier(shelf.selectorID)
    }
}
