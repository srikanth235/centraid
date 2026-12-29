import SwiftUI

/// The pages of a PDF as pictures: a tap picks one, a hold drags it to another place.
struct RoomPdfPagesBlock: View {
    let grid: Centraid_Core_V1_RoomPdfPages
    let callbacks: RoomCallbacks

    @State private var files = PdfFiles()
    @State private var seq: UInt64 = 0
    @Environment(\.dynamicTypeSize) private var typeSize

    private var columns: [GridItem] {
        Array(repeating: GridItem(.flexible(), spacing: 10), count: typeSize >= Theme.reflowSize ? 2 : 3)
    }

    var body: some View {
        VStack(spacing: 0) {
            LazyVGrid(columns: columns, spacing: 10) {
                ForEach(Array(grid.pages.enumerated()), id: \.element.selectorID) { index, tile in
                    PdfPageTile(tile: tile, files: files, callbacks: callbacks)
                        .draggable(tile.moveSelectorID)
                        .modifier(PdfPageDrop { moved, after in drop(moved, at: index + (after ? 1 : 0)) })
                }
                if grid.hasAdd {
                    addTile.modifier(PdfPageDrop { moved, _ in drop(moved, at: grid.pages.count) })
                }
            }
            .padding(16)
            if !grid.caption.isEmpty {
                Text(grid.caption)
                    .kitType(.meta)
                    .foregroundStyle(Surface.body)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 24)
                    .accessibilityIdentifier("pdf-pages-caption")
            }
        }
    }

    private func drop(_ moved: String, at place: Int) -> Bool {
        guard let from = grid.pages.firstIndex(where: { $0.moveSelectorID == moved }) else { return false }
        guard place != from, place != from + 1 else { return true }
        seq &+= 1
        callbacks.change(moved, seq, .option(place < grid.pages.count ? grid.pages[place].selectorID : ""))
        return true
    }

    private var addTile: some View {
        Button { callbacks.tap(grid.add.selectorID) } label: {
            VStack(spacing: 8) {
                CentraidIconView(iconKey: grid.add.icon, tint: Surface.ink, size: 22)
                Text(grid.add.label)
                    .kitType(.key)
                    .foregroundStyle(Surface.ink)
                    .multilineTextAlignment(.center)
            }
            .frame(maxWidth: .infinity, minHeight: PdfPageTile.height)
            .overlay {
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(Surface.meta, style: StrokeStyle(lineWidth: 1.5, dash: [5, 4]))
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(grid.add.label)
        .accessibilityIdentifier(grid.add.selectorID)
    }
}

/// A line where the dragged page would land: before this one or after it.
private struct PdfPageDrop: ViewModifier {
    let drop: (String, Bool) -> Bool

    @State private var over = false
    @State private var width: CGFloat = 0
    @Environment(\.layoutDirection) private var direction

    func body(content: Content) -> some View {
        content
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
            .overlay {
                if over {
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(Surface.ink, lineWidth: 2)
                }
            }
            .dropDestination(for: String.self) { dropped, location in
                guard let moved = dropped.first else { return false }
                let far = location.x > width / 2
                return drop(moved, direction == .leftToRight ? far : !far)
            } isTargeted: { over = $0 }
    }
}

private struct PdfPageTile: View {
    static let height: CGFloat = 146
    private static let picture: CGFloat = 104

    let tile: Centraid_Core_V1_RoomPdfPageTile
    let files: PdfFiles
    let callbacks: RoomCallbacks

    @State private var image: UIImage?
    @Environment(\.displayScale) private var displayScale

    private struct Source: Hashable {
        let ref: String
        let hash: String
        let page: UInt32
    }

    var body: some View {
        Button { callbacks.tap(tile.selectorID) } label: {
            VStack(spacing: 6) {
                Spacer(minLength: 0)
                picture
                Text(tile.label)
                    .centraidType(tile.picked ? "annotLabelOn" : "annotLabel")
                    .foregroundStyle(tile.picked ? Surface.ink : Surface.body)
            }
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: Self.height)
            .background {
                if tile.picked { RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Surface.fill) }
            }
            .overlay(alignment: .topTrailing) {
                if tile.picked {
                    CentraidIconView(iconKey: "Check", tint: AppAccent.shell.onFill, size: 14)
                        .frame(width: 24, height: 24)
                        .background(AppAccent.shell.fill, in: Circle())
                        .padding(6)
                        .accessibilityHidden(true)
                }
            }
            .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(tile.file.alt)
        .accessibilityAddTraits(tile.picked ? .isSelected : [])
        .accessibilityIdentifier(tile.selectorID)
        .accessibilityActions {
            ForEach(tile.moves, id: \.selectorID) { move in
                Button(move.label) { callbacks.tap(move.selectorID) }
            }
        }
        .task(id: Source(ref: tile.file.ref, hash: tile.file.contentHash, page: tile.page)) { image = await load() }
    }

    private var picture: some View {
        let turned = tile.quarters % 2 == 1
        let natural = image?.size ?? CGSize(width: 210, height: 297)
        let scale = Self.picture / max(natural.width, natural.height)
        let lying = CGSize(width: natural.width * scale, height: natural.height * scale)
        let shown = turned ? CGSize(width: lying.height, height: lying.width) : lying
        return Group {
            if let image {
                Image(uiImage: image).resizable()
            } else {
                Color.white
            }
        }
        .frame(width: lying.width, height: lying.height)
        .rotationEffect(.degrees(Double(tile.quarters) * 90))
        .frame(width: shown.width, height: shown.height)
        .clipShape(RoundedRectangle(cornerRadius: 3, style: .continuous))
        .shadow(color: .black.opacity(0.16), radius: 4, y: 2)
        .accessibilityHidden(true)
    }

    private func load() async -> UIImage? {
        let file = tile.file
        if !file.contentHash.isEmpty {
            guard let path = await callbacks.documentFile?(file.contentHash), !Task.isCancelled else { return nil }
            guard file.mediaType == "application/pdf" else { return await ImageCache.shared.image(at: path) }
            return await files.image(path: path, page: Int(tile.page), longest: Self.picture * displayScale)
        }
        guard RoomStore.isOpaquePhotoReference(file.ref), let resolve = callbacks.photoPaths,
              let found = await resolve([file.ref])[file.ref], !Task.isCancelled else { return nil }
        if let asset = found.assetIdentifier, !asset.isEmpty,
           let image = await ImageCache.shared.image(forAsset: asset, targetEdge: Self.picture * displayScale) {
            return image
        }
        guard let path = found.path else { return nil }
        return await ImageCache.shared.image(at: path)
    }
}
