import SwiftUI

/// The photos an answer found: the first large, the rest beside and under it, "18 more" over the last.
struct ChatPhotosView: View {
    let photos: Centraid_Core_V1_RoomChatPhotos
    let onTap: (String) -> Void

    @Environment(\.roomPhotoPaths) private var photoPaths
    @State private var places: [String: PhotoContentLocation] = [:]

    private static let gap: CGFloat = 3

    private var tiles: [Centraid_Core_V1_RoomPhotoTile] { photos.tiles }
    private var refs: [String] { tiles.map(\.thumb.ref) }

    var body: some View {
        GeometryReader { space in
            let side: CGFloat = (space.size.width - 2 * Self.gap) / 3
            grid(width: space.size.width, side: side)
        }
        .aspectRatio(layout.under > 0 ? 1 : 1.5, contentMode: .fit)
        .clipShape(RoundedRectangle(cornerRadius: 20, style: .continuous))
        .task(id: refs) {
            guard let resolve = photoPaths else { return }
            let found = await resolve(refs.filter(PhotoContentLocation.isOpaque))
            guard !Task.isCancelled else { return }
            places = found
        }
    }

    private var layout: ChatPhotoLayout { ChatPhotoLayout(count: tiles.count) }

    private func grid(width: CGFloat, side: CGFloat) -> some View {
        let big: CGFloat = side * 2 + Self.gap
        let beside = layout.beside
        let under = layout.under
        let first: CGFloat = beside == 0 ? width : big
        let next: CGFloat = beside == 1 ? big : side
        return VStack(spacing: Self.gap) {
            HStack(spacing: Self.gap) {
                ForEach(tiles.prefix(1), id: \.selectorID) { cell($0, first, big) }
                if beside > 0 {
                    VStack(spacing: Self.gap) {
                        ForEach(tiles.dropFirst().prefix(beside), id: \.selectorID) { cell($0, side, next) }
                    }
                }
            }
            if under > 0 {
                let gaps: CGFloat = Self.gap * CGFloat(under - 1)
                let each: CGFloat = (width - gaps) / CGFloat(under)
                line(Array(tiles.suffix(under)), width: each, height: side)
            }
        }
    }

    private func line(_ tiles: [Centraid_Core_V1_RoomPhotoTile], width: CGFloat, height: CGFloat) -> some View {
        HStack(spacing: Self.gap) {
            ForEach(tiles, id: \.selectorID) { cell($0, width, height) }
        }
    }

    private func cell(_ tile: Centraid_Core_V1_RoomPhotoTile, _ width: CGFloat, _ height: CGFloat) -> some View {
        let place = places[tile.thumb.ref]
        let last = photos.hasMore && tile.selectorID == tiles.last?.selectorID
        return Button { onTap(tile.selectorID) } label: {
            ZStack {
                Surface.fill
                if let place {
                    ContentImage(
                        path: place.path,
                        assetIdentifier: place.assetIdentifier,
                        videoMediaType: place.videoMediaType,
                        targetEdge: max(width, height)
                    )
                    .frame(width: width, height: height)
                }
            }
            .frame(width: width, height: height)
            .clipped()
            .photoTileMarks(tile, duration: last ? "" : tile.durationLabel, drawn: place != nil)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(tile.a11YLabel)
        .accessibilityIdentifier(tile.selectorID)
        .overlay(alignment: .bottomTrailing) {
            if last { more }
        }
    }

    private var more: some View {
        Button { onTap(photos.more.selectorID) } label: {
            Text(photos.more.label)
                .kitScaledFont(14, weight: .semibold)
                .kitHeld()
                .foregroundStyle(Surface.page)
                .lineLimit(1)
                .padding(.horizontal, 10)
                .frame(minHeight: 28)
                .background(Surface.ink, in: Capsule())
                .padding(8)
                .frame(minHeight: CentraidGeometry.targetMinCoarse, alignment: .bottom)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(photos.more.selectorID)
    }
}
