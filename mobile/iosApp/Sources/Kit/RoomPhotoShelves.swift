import SwiftUI

/// A strip of shelf cards that scrolls sideways (`PartPhotoShelves`): each card its cover, or its
/// glyph on a quiet tile, then its name and how many it holds. At the largest text sizes the strip
/// stacks. The GRID layout (Places) draws the cards two to a row, the shelf's action a link under
/// its count.
struct RoomPhotoShelvesBlock: View {
    let shelves: Centraid_Core_V1_RoomPhotoShelves
    let callbacks: RoomCallbacks

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var paths: [String: PhotoContentLocation] = [:]

    private static let side: CGFloat = 150

    private var refs: [String] {
        shelves.shelves.compactMap { $0.hasCover ? $0.cover.ref : nil }.filter(RoomStore.isOpaquePhotoReference)
    }

    var body: some View {
        Group {
            if shelves.layout == .grid {
                LazyVGrid(
                    columns: Array(
                        repeating: GridItem(.flexible(), spacing: 12, alignment: .top),
                        count: dynamicTypeSize >= Theme.reflowSize ? 1 : 2
                    ),
                    alignment: .leading,
                    spacing: 16
                ) {
                    ForEach(Array(shelves.shelves.enumerated()), id: \.offset) { _, shelf in
                        card(shelf, side: nil)
                    }
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)
            } else if dynamicTypeSize >= Theme.reflowSize {
                VStack(alignment: .leading, spacing: 20) {
                    ForEach(Array(shelves.shelves.enumerated()), id: \.offset) { _, shelf in
                        card(shelf, side: Self.side, wordsFill: true)
                    }
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)
            } else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(alignment: .top, spacing: 12) {
                        ForEach(Array(shelves.shelves.enumerated()), id: \.offset) { _, shelf in card(shelf, side: Self.side) }
                    }
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                }
            }
        }
        .task(id: "\(callbacks.photoScope)|\(refs.joined(separator: "|"))") {
            guard let resolve = callbacks.photoTilePaths ?? callbacks.photoPaths, !refs.isEmpty else { return }
            let loaded = await resolve(refs)
            guard !Task.isCancelled else { return }
            paths = loaded
        }
    }

    private func card(_ shelf: Centraid_Core_V1_RoomPhotoShelf, side: CGFloat?, wordsFill: Bool = false) -> some View {
        let location: PhotoContentLocation? = shelf.hasCover ? paths[shelf.cover.ref] : nil
        return VStack(alignment: .leading, spacing: 0) {
            RoomPhotoShelfCard(shelf: shelf, location: location, side: side, wordsFill: wordsFill) {
                callbacks.tap(shelf.selectorID)
            }
            if shelf.hasAction, !shelf.action.label.isEmpty {
                if side == nil {
                    Button { callbacks.tap(shelf.action.selectorID) } label: {
                        Text(shelf.action.label)
                            .kitType(.key)
                            .foregroundStyle(Surface.ink)
                            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(!shelf.action.enabled)
                    .accessibilityIdentifier(shelf.action.selectorID)
                    .padding(.horizontal, 14)
                } else {
                    KitLink(label: shelf.action.label, dense: true, identifier: shelf.action.selectorID) {
                        callbacks.tap(shelf.action.selectorID)
                    }
                    .disabled(!shelf.action.enabled)
                }
            }
        }
        .padding(.bottom, side == nil ? 8 : 0)
        .background {
            if side == nil { RoundedRectangle(cornerRadius: 20, style: .continuous).fill(Surface.card) }
        }
        .clipShape(RoundedRectangle(cornerRadius: side == nil ? 20 : 0, style: .continuous))
    }
}

private struct RoomPhotoShelfCard: View {
    let shelf: Centraid_Core_V1_RoomPhotoShelf
    let location: PhotoContentLocation?
    /// The card's width; nil fills its column (the grid), the cover kept square.
    let side: CGFloat?
    /// The words take the column's width though the cover keeps `side` (the stacked strip).
    var wordsFill = false
    let action: () -> Void

    private var shape: RoundedRectangle {
        RoundedRectangle(cornerRadius: CentraidScale.cardRadius, style: .continuous)
    }

    @ViewBuilder private var face: some View {
        if let location {
            ContentImage(path: location.path, assetIdentifier: location.assetIdentifier, videoMediaType: location.videoMediaType, targetEdge: side ?? 360)
        } else {
            CentraidIconView(iconKey: shelf.glyph.icon, tint: AppAccent(shelf.glyph.hueKey).text, size: 28)
        }
    }

    private var words: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(shelf.title)
                .kitType(.key)
                .foregroundStyle(Surface.ink)
                .kitLineLimit()
                .fixedSize(horizontal: false, vertical: true)
            Text(shelf.countLabel)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
        }
        .frame(width: wordsFill ? nil : side, alignment: .leading)
        .frame(maxWidth: side == nil || wordsFill ? .infinity : nil, alignment: .leading)
    }

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: side == nil ? 8 : 6) {
                shape
                    .fill(Surface.fill)
                    .frame(width: side, height: side)
                    .aspectRatio(side == nil ? 1.82 : 1, contentMode: .fit)
                    .overlay { face }
                    .clipShape(side == nil ? AnyShape(Rectangle()) : AnyShape(shape))
                words
                    .padding(.horizontal, side == nil ? 14 : 0)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(shelf.a11YLabel)
        .accessibilityIdentifier(shelf.selectorID)
    }
}
