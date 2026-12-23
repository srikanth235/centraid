import SwiftUI

/// The pure parts of the Photos grid's touch behaviours, so they are tested without a screen.
enum PhotoIndicatorMath {
    /// The section under the top of the view: the last built section whose top is at or above `inset`,
    /// else the first one built.
    static func sectionAtTop(tops: [(Int, CGFloat)], inset: CGFloat) -> Int? {
        let sorted = tops.sorted { $0.0 < $1.0 }
        return sorted.last { $0.1 <= inset }?.0 ?? sorted.first?.0
    }

    /// How far down a section the top of the view is, 0 to 1.
    static func within(top: CGFloat, inset: CGFloat, height: CGFloat) -> CGFloat {
        guard height > 0 else { return 0 }
        return min(max((inset - top) / height, 0), 1)
    }

    /// The photo, counted from the oldest of the whole library, a finger `fraction` of the way down
    /// the indicator stands for.
    static func libraryIndex(fraction: CGFloat, total: Int) -> Int {
        guard total > 0 else { return 0 }
        return min(max(Int((fraction * CGFloat(total)).rounded(.down)), 0), total - 1)
    }

    /// The thumb's top and height as fractions of the track, for a view that starts at library photo
    /// `topIndex` and shows `visible` photos.
    static func thumb(topIndex: Int, visible: Int, total: Int, unloaded: Int) -> (top: CGFloat, height: CGFloat) {
        guard total > 0 else { return (0, 1) }
        let height = min(max(CGFloat(visible) / CGFloat(total), 0.02), 1)
        let top = min(CGFloat(unloaded + topIndex) / CGFloat(total), 1 - height)
        return (max(top, 0), height)
    }
}

enum PhotoRunMath {
    /// The tiles a drag has crossed from where it began to where it is, either way round.
    static func run(ids: [String], from start: Int, to current: Int) -> [String] {
        guard ids.indices.contains(start), ids.indices.contains(current) else { return [] }
        return Array(ids[min(start, current)...max(start, current)])
    }
}

/// Which photo is drawn at a point, asked of the views themselves. A lazy stack first lays its rows out
/// far from where it draws them and does not always say so again, so a place it told is not to be kept.
@MainActor
final class PhotoTilePlaces {
    fileprivate weak var ground: UIView?
    fileprivate let tiles = NSHashTable<PhotoPlaceView>.weakObjects()

    /// `point` is in the grid's own frame.
    func photo(at point: CGPoint) -> String? {
        guard let ground else { return nil }
        return tiles.allObjects.first {
            $0.window != nil && $0.bounds.contains(ground.convert(point, to: $0))
        }?.ref
    }
}

final class PhotoPlaceView: UIView {
    fileprivate(set) var ref = ""

    struct Tile: UIViewRepresentable {
        let ref: String
        let places: PhotoTilePlaces

        func makeUIView(context: Context) -> PhotoPlaceView {
            let view = PhotoPlaceView()
            view.isUserInteractionEnabled = false
            places.tiles.add(view)
            return view
        }

        func updateUIView(_ view: PhotoPlaceView, context: Context) { view.ref = ref }
    }

    struct Ground: UIViewRepresentable {
        let places: PhotoTilePlaces

        func makeUIView(context: Context) -> UIView {
            let view = UIView()
            view.isUserInteractionEnabled = false
            places.ground = view
            return view
        }

        func updateUIView(_ view: UIView, context: Context) {}
    }
}

/// A drag across tiles in Select mode: the first tile decides whether the run picks or unpicks,
/// and dragging back over a tile puts it as it was.
struct PhotoRunDrag {
    let ids: [String]
    let start: Int
    let target: Bool
    private(set) var original: [String: Bool] = [:]
    private(set) var applied: Set<String> = []

    init(ids: [String], start: Int, target: Bool) {
        self.ids = ids
        self.start = start
        self.target = target
    }

    /// The picks to send now that the finger is over `current`: tiles newly in the run take the
    /// run's state, tiles it has left return to the state they had.
    mutating func advance(to current: Int, selected: (String) -> Bool) -> [(ids: [String], picked: Bool)] {
        let now = Set(PhotoRunMath.run(ids: ids, from: start, to: current))
        let added = ids.filter { now.contains($0) && !applied.contains($0) }
        let removed = ids.filter { applied.contains($0) && !now.contains($0) }
        for id in added { original[id] = selected(id) }
        applied = now
        var sends: [(ids: [String], picked: Bool)] = []
        let toTarget = added.filter { original[$0] != target }
        if !toTarget.isEmpty { sends.append((toTarget, target)) }
        for restore in [true, false] {
            let back = removed.filter { (original[$0] ?? !target) == restore }
            if !back.isEmpty { sends.append((back, restore)) }
        }
        return sends
    }
}

/// The scroll indicator at the trailing edge of the Library: a thin thumb for the view's place in the
/// whole library, which can be dragged. The core says how many photos there are; this reports where
/// the finger is.
struct PhotoScrollIndicator: View {
    @ObservedObject var model: PhotoIndicatorModel
    let total: Int
    let loaded: Int
    let a11yLabel: String
    let onDragging: (Bool) -> Void
    let onPosition: (Int) -> Void

    @State private var held = false

    private let minThumb: CGFloat = 28

    var body: some View {
        GeometryReader { geo in
            let unloaded = max(total - loaded, 0)
            let thumb = PhotoIndicatorMath.thumb(
                topIndex: model.topIndex,
                visible: model.visible,
                total: total,
                unloaded: unloaded
            )
            let height = max(thumb.height * geo.size.height, minThumb)
            let top = min(thumb.top * geo.size.height, geo.size.height - height)
            ZStack(alignment: .trailing) {
                Color.clear
                    .frame(width: CentraidGeometry.targetMinCoarse, height: geo.size.height)
                    .overlay(alignment: .topTrailing) {
                        Capsule()
                            .fill(Surface.ink.opacity(held ? 0.6 : 0.35))
                            .frame(width: held ? 8 : 4, height: height)
                            .padding(.trailing, 3)
                            .offset(y: top)
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                    }
                    .contentShape(Rectangle())
                    .gesture(
                        DragGesture(minimumDistance: 0)
                            .onChanged { value in
                                if !held {
                                    held = true
                                    onDragging(true)
                                }
                                let fraction = (value.location.y - height / 2) / max(geo.size.height - height, 1)
                                let clamped = min(max(fraction, 0), 1)
                                onPosition(PhotoIndicatorMath.libraryIndex(fraction: clamped, total: total))
                            }
                            .onEnded { _ in
                                held = false
                                onDragging(false)
                            }
                    )
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(a11yLabel)
                    .accessibilityAdjustableAction { direction in
                        let step = max(total / 20, 1) * (direction == .increment ? 1 : -1)
                        onPosition(min(max(unloaded + model.topIndex + step, 0), max(total - 1, 0)))
                    }
                    .accessibilityIdentifier("photo-scrubber")
            }
            .frame(width: geo.size.width, height: geo.size.height, alignment: .trailing)
        }
    }
}

/// The viewer's strip of neighbours: the current photo larger and ringed. Tap jumps; dragging along
/// it scrubs.
struct PhotoStrip: View {
    let items: [Centraid_Core_V1_RoomPhotoStripItem]
    let contentPaths: [String: PhotoContentLocation]
    let onPage: (UInt32) -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.appAccent) private var accent

    private let small: CGFloat = 22
    private let smallHeight: CGFloat = 50
    private let large: CGFloat = 56
    private let largeHeight: CGFloat = 62
    private let gap: CGFloat = 4

    var body: some View {
        GeometryReader { geo in
            let width = stripWidth
            HStack(spacing: gap) {
                ForEach(items, id: \.index) { item in
                    thumb(item)
                }
            }
            .frame(width: width, height: largeHeight, alignment: .leading)
            .offset(x: centeringOffset(viewport: geo.size.width))
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 6)
                    .onChanged { value in
                        let x = value.location.x - centeringOffset(viewport: geo.size.width)
                        if let item = item(atX: x), !item.current { onPage(item.index) }
                    }
            )
        }
        .frame(height: largeHeight)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("photo-viewer-strip")
    }

    private var stripWidth: CGFloat {
        items.reduce(0) { $0 + ($1.current ? large : small) } + gap * CGFloat(max(items.count - 1, 0))
    }

    private func centeringOffset(viewport: CGFloat) -> CGFloat {
        guard let at = items.firstIndex(where: \.current) else { return 0 }
        let before = items.prefix(at).reduce(CGFloat(0)) { total, _ in total + small + gap }
        return viewport / 2 - before - large / 2
    }

    private func item(atX x: CGFloat) -> Centraid_Core_V1_RoomPhotoStripItem? {
        var left: CGFloat = 0
        for item in items {
            let w = item.current ? large : small
            if x >= left && x < left + w + gap { return item }
            left += w + gap
        }
        return nil
    }

    private func thumb(_ item: Centraid_Core_V1_RoomPhotoStripItem) -> some View {
        let side = item.current ? large : small
        let ref = item.thumb.ref
        let location = contentPaths[ref] ?? PhotoGridCanvasView.localFilePath(ref).map {
            PhotoContentLocation(path: $0, assetIdentifier: nil)
        }
        return Button {
            if !item.current { onPage(item.index) }
        } label: {
            ZStack {
                Surface.fill
                if let location {
                    ContentImage(path: location.path, assetIdentifier: location.assetIdentifier, targetEdge: largeHeight)
                }
            }
            .frame(width: side, height: item.current ? largeHeight : smallHeight)
            .frame(height: largeHeight)
            .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
            .overlay {
                if item.current {
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .strokeBorder(AppAccent("photos").fill, lineWidth: 2.5)
                }
            }
        }
        .buttonStyle(.plain)
        .accessibilityLabel(item.thumb.alt)
        .accessibilityAddTraits(item.current ? .isSelected : [])
    }
}
