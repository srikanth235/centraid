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
            let side = (space.size.width - 2 * Self.gap) / 3
            grid(width: space.size.width, side: side)
        }
        .aspectRatio(shape, contentMode: .fit)
        .clipShape(RoundedRectangle(cornerRadius: 20, style: .continuous))
        .task(id: refs) {
            guard let resolve = photoPaths else { return }
            let found = await resolve(refs.filter(PhotoContentLocation.isOpaque))
            guard !Task.isCancelled else { return }
            places = found
        }
    }

    private var shape: CGFloat {
        switch ChatPhotoLayout.of(tiles.count) {
        case .one: 1.5
        case .halves(let rows): rows == 1 ? 2 : 1
        case .large(let under): under == 0 ? 1.5 : 1
        }
    }

    @ViewBuilder
    private func grid(width: CGFloat, side: CGFloat) -> some View {
        let half = (width - Self.gap) / 2
        switch ChatPhotoLayout.of(tiles.count) {
        case .one:
            if let only = tiles.first { cell(only, width, width / 1.5) }
        case .halves(let rows):
            VStack(spacing: Self.gap) {
                ForEach(0..<rows, id: \.self) { row in
                    line(Array(tiles[(row * 2)..<(row * 2 + 2)]), width: half, height: half)
                }
            }
        case .large(let under):
            let big = side * 2 + Self.gap
            VStack(spacing: Self.gap) {
                HStack(spacing: Self.gap) {
                    cell(tiles[0], big, big)
                    VStack(spacing: Self.gap) {
                        cell(tiles[1], side, side)
                        cell(tiles[2], side, side)
                    }
                }
                if under > 0 {
                    let wide = (width - Self.gap * CGFloat(under - 1)) / CGFloat(under)
                    line(Array(tiles[3..<(3 + under)]), width: wide, height: side)
                }
            }
        }
    }

    private func line(_ tiles: [Centraid_Core_V1_RoomPhotoTile], width: CGFloat, height: CGFloat) -> some View {
        HStack(spacing: Self.gap) {
            ForEach(tiles, id: \.selectorID) { cell($0, width, height) }
        }
    }

    private func cell(_ tile: Centraid_Core_V1_RoomPhotoTile, _ width: CGFloat, _ height: CGFloat) -> some View {
        Button { onTap(tile.selectorID) } label: {
            ZStack {
                Surface.fill
                if let place = places[tile.thumb.ref] {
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
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(tile.a11YLabel)
        .accessibilityIdentifier(tile.selectorID)
        .overlay(alignment: .bottomTrailing) {
            if photos.hasMore, tile.selectorID == tiles.last?.selectorID { more }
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
