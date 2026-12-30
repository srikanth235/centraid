import AVFoundation
import Observation
import SwiftUI

typealias PhotoSlideshowSleep = @MainActor (Duration) async throws -> Void

struct PhotoSquareItem: Equatable, Sendable, Identifiable {
    let id: String
    let tile: Centraid_Core_V1_RoomPhotoTile
    let side: CGFloat
}

struct PhotoSquareRow: Equatable, Sendable, Identifiable {
    let id: String
    let items: [PhotoSquareItem]
}

struct PhotoSectionLayout: Equatable, Sendable, Identifiable {
    let id: String
    let heading: String
    var note = false
    let date: String
    let rows: [PhotoSquareRow]
}

/// Where the Library grid stands, for the chrome around it: whether it is scrolled away from the
/// newest photo at the foot (the band folds to one key and the zoom switch shows), and the date at the
/// scroll position, which the header's subtitle reads in place of the count.
@Observable
final class PhotoScrollState {
    var away = false
    var date = ""
    var dragging = false
    var underBar = false
    @ObservationIgnored var switchHeight: CGFloat = 0

    func subtitle(fallback: String) -> String {
        (away || dragging) && !date.isEmpty ? date : fallback
    }
}

/// Where the thumb of the scroll indicator stands; read by the indicator alone, so a scroll redraws
/// nothing else.
final class PhotoIndicatorModel: ObservableObject {
    @Published var topIndex = 0
    @Published var visible = 0
    var foot: CGFloat?
    var request = PhotoWindowRequest()
    var anchor: PhotoGridWindow.Row?
    var restoring = PhotoViewportRestore.initial
}

private struct PhotoScrollStateKey: EnvironmentKey {
    static var defaultValue: PhotoScrollState? { nil }
}

private struct PhotoLibraryFilteredKey: EnvironmentKey {
    static let defaultValue = false
}

private struct PhotoHeaderInsetKey: EnvironmentKey {
    static let defaultValue = PhotoGridMath.headerInset
}

private struct PlatesOverPhotosKey: EnvironmentKey {
    static var defaultValue: Bool { false }
}

private struct OverMediaKey: EnvironmentKey {
    static var defaultValue: ColorScheme? { nil }
}

extension EnvironmentValues {
    var photoLibraryFiltered: Bool {
        get { self[PhotoLibraryFilteredKey.self] }
        set { self[PhotoLibraryFilteredKey.self] = newValue }
    }

    var photoHeaderInset: CGFloat {
        get { self[PhotoHeaderInsetKey.self] }
        set { self[PhotoHeaderInsetKey.self] = newValue }
    }

    var photoScroll: PhotoScrollState? {
        get { self[PhotoScrollStateKey.self] }
        set { self[PhotoScrollStateKey.self] = newValue }
    }

    /// The page is photographs, so every plate over it is solid and its words read on any of them.
    var platesOverPhotos: Bool {
        get { self[PlatesOverPhotosKey.self] }
        set { self[PlatesOverPhotosKey.self] = newValue }
    }

    /// The page's own scheme while photographs are under its header. The bar is dark then and hands its
    /// scheme to the inside of every button in it, so a key takes the page's from here.
    var overMedia: ColorScheme? {
        get { self[OverMediaKey.self] }
        set { self[OverMediaKey.self] = newValue }
    }
}

/// Each section's top edge in the scroll's own space; a section the lazy stack has not built is absent.
struct PhotoSectionTopsKey: PreferenceKey {
    static var defaultValue: [String: CGFloat] { [:] }
    static func reduce(value: inout [String: CGFloat], nextValue: () -> [String: CGFloat]) {
        value.merge(nextValue()) { _, new in new }
    }
}

enum PickMark { case none, open, chosen, existing }

enum PhotoGridMath {
    static func away(foot: CGFloat?, viewport: CGFloat, switchHeight: CGFloat) -> Bool {
        guard let foot else { return true }
        return foot > viewport + switchHeight + 40
    }

    static func pickMark(selecting: Bool, selected: Bool, existing: Bool) -> PickMark {
        if existing { return .existing }
        if !selecting { return .none }
        return selected ? .chosen : .open
    }

    static func barsHidden(chromeHidden: Bool, detailsOpen: Bool, slideshow: Bool) -> Bool {
        chromeHidden && !detailsOpen && !slideshow
    }

    static func showsStrip(chromeHidden: Bool, detailsOpen: Bool, slideshow: Bool, neighbours: Int) -> Bool {
        !slideshow && !chromeHidden && !detailsOpen && neighbours > 1
    }

    static let tileGap: CGFloat = 2
    static let minZoomScale: CGFloat = 1
    static let maxZoomScale: CGFloat = 4
    static let doubleTapZoomScale: CGFloat = 2.5
    static let dismissPull: CGFloat = 120
    /// The room left for the subtitle line the grid scrolls under at its first row.
    static let headerInset: CGFloat = 30

    /// A heading leaves before it reaches the title and count drawn over the grid.
    static func headingOpacity(top: CGFloat, under inset: CGFloat) -> Double {
        min(max((top - inset + 12) / 12, 0), 1)
    }

    /// Equal squares: the zoom level only changes how many fit across.
    static func columns(for zoom: Centraid_Core_V1_RoomPhotoZoom) -> Int {
        switch zoom {
        case .years: return 7
        case .months: return 5
        case .all, .unspecified, .UNRECOGNIZED: return 4
        }
    }

    static func aspectRatio(for aspectMilli: UInt32) -> CGFloat {
        guard aspectMilli > 0 else { return 1 }
        return min(max(CGFloat(aspectMilli) / 1000, 0.45), 2.5)
    }

    static func side(containerWidth: CGFloat, columns: Int) -> CGFloat {
        (containerWidth - tileGap * CGFloat(columns - 1)) / CGFloat(columns)
    }

    static func squareRows(
        tiles: [Centraid_Core_V1_RoomPhotoTile],
        containerWidth: CGFloat,
        zoom: Centraid_Core_V1_RoomPhotoZoom,
        sectionIndex: Int = 0
    ) -> [PhotoSquareRow] {
        guard containerWidth > 0, !tiles.isEmpty else { return [] }
        let columns = columns(for: zoom)
        let side = side(containerWidth: containerWidth, columns: columns)
        return stride(from: 0, to: tiles.count, by: columns).map { start in
            let items = tiles[start..<min(start + columns, tiles.count)].enumerated().map { offset, tile in
                let index = start + offset
                return PhotoSquareItem(
                    id: tile.selectorID.isEmpty ? "tile-\(sectionIndex)-\(index)" : tile.selectorID,
                    tile: tile,
                    side: side
                )
            }
            return PhotoSquareRow(id: "row-\(sectionIndex)-\(start / columns)", items: items)
        }
    }

    /// At All there are no headings, so the whole grid is one run of full rows, one layout per row so
    /// the scroll can still read each row's date. In a Library taller than `viewport`, which opens at its
    /// foot, the partial row is the oldest, at the top; a shorter one starts with a full row.
    static func continuousRows(
        _ sections: [Centraid_Core_V1_RoomPhotoSection],
        containerWidth: CGFloat,
        zoom: Centraid_Core_V1_RoomPhotoZoom,
        library: Bool,
        viewport: CGFloat
    ) -> [PhotoSectionLayout] {
        let columns = columns(for: zoom)
        let side = side(containerWidth: containerWidth, columns: columns)
        let flat = sections.flatMap { section in section.tiles.map { (tile: $0, date: section.date) } }
        var ranges: [Range<Int>] = []
        var start = 0
        let lines = (flat.count + columns - 1) / columns
        let lead = library && CGFloat(lines) * (side + tileGap) > viewport ? flat.count % columns : 0
        if lead > 0 {
            ranges.append(0..<lead)
            start = lead
        }
        while start < flat.count {
            ranges.append(start..<min(start + columns, flat.count))
            start += columns
        }
        return ranges.map { range in
            let first = flat[range.lowerBound]
            let id = "photo-row-" + (first.tile.selectorID.isEmpty ? "\(range.lowerBound)" : first.tile.selectorID)
            let items = range.map { index in
                PhotoSquareItem(
                    id: flat[index].tile.selectorID.isEmpty ? "tile-\(index)" : flat[index].tile.selectorID,
                    tile: flat[index].tile,
                    side: side
                )
            }
            return PhotoSectionLayout(
                id: id,
                heading: "",
                date: first.date,
                rows: [PhotoSquareRow(id: id, items: items)]
            )
        }
    }

    static func packingSize(previous: CGSize, measured: CGSize, selecting: Bool) -> CGSize {
        selecting && previous.width == measured.width && previous.height > 0 ? previous : measured
    }

    static func buildSections(
        _ sections: [Centraid_Core_V1_RoomPhotoSection],
        containerWidth: CGFloat,
        zoom: Centraid_Core_V1_RoomPhotoZoom,
        library: Bool = false,
        viewport: CGFloat = 0
    ) -> [PhotoSectionLayout] {
        guard containerWidth > 0 else { return [] }
        if zoom == .all || zoom == .unspecified {
            return continuousRows(sections, containerWidth: containerWidth, zoom: zoom, library: library, viewport: viewport)
        }
        return sections.enumerated().map { index, section in
            PhotoSectionLayout(
                id: section.date.isEmpty ? "photo-section-\(index)" : "photo-section-\(section.date)",
                heading: section.heading,
                note: section.note,
                date: section.date,
                rows: squareRows(tiles: section.tiles, containerWidth: containerWidth, zoom: zoom, sectionIndex: index)
            )
        }
    }

    static func clampZoomScale(_ scale: CGFloat) -> CGFloat {
        min(max(scale, minZoomScale), maxZoomScale)
    }

    static func clampPanOffset(_ offset: CGSize, scale: CGFloat, viewport: CGSize) -> CGSize {
        guard scale > 1.01, viewport.width > 0, viewport.height > 0 else { return .zero }
        let maxX = viewport.width * (scale - 1) / 2
        let maxY = viewport.height * (scale - 1) / 2
        return CGSize(
            width: min(max(offset.width, -maxX), maxX),
            height: min(max(offset.height, -maxY), maxY)
        )
    }

    static func nextPageIndex(current: UInt32, delta: Int, count: UInt32) -> UInt32? {
        guard count > 0 else { return nil }
        let candidate = Int(current) + delta
        guard candidate >= 0, candidate < Int(count) else { return nil }
        let next = UInt32(candidate)
        return next == current ? nil : next
    }

    static func slideshowNextIndex(current: UInt32, count: UInt32) -> UInt32? {
        guard count > 1 else { return nil }
        return (current + 1) % count
    }

    static func slideshowTaskID(_ viewer: Centraid_Core_V1_RoomPhotoViewer) -> String {
        "\(viewer.tileSelectorID)-\(viewer.index)-\(viewer.count)-\(viewer.slideshow)-\(viewer.slideshowIntervalMs)"
    }

    static func unresolvedPhotoReferences(_ references: [String], resolved: Set<String>) -> [String] {
        var seen = Set<String>()
        return references.filter { ref in
            !resolved.contains(ref) && seen.insert(ref).inserted && PhotoContentLocation.isOpaque(ref)
        }
    }
}

struct PhotoGridReferences: Equatable {
    let scope: String
    let inViewer: Bool
    let ids: [String]
    let coming: Set<String>

    init(grid: Centraid_Core_V1_RoomPhotoGrid, scope: String) {
        self.scope = scope
        inViewer = grid.hasViewer
        if grid.hasViewer {
            let current = grid.viewer.current
            ids = (current.hasThumb ? [current.thumb.ref] : []) + grid.viewer.strip.map(\.thumb.ref)
            coming = !grid.viewer.originalNote.isEmpty && current.hasThumb ? [current.thumb.ref] : []
        } else {
            var refs = [String]()
            var placeholders = Set<String>()
            for section in grid.sections {
                for tile in section.tiles where tile.hasThumb {
                    refs.append(tile.thumb.ref)
                    if tile.originalComing { placeholders.insert(tile.thumb.ref) }
                }
            }
            ids = refs
            coming = placeholders
        }
    }

    func reusablePaths(
        _ paths: [String: PhotoContentLocation],
        from previous: Self?
    ) -> [String: PhotoContentLocation] {
        guard let previous, scope == previous.scope, inViewer == previous.inViewer, !paths.isEmpty else { return [:] }
        let invalid = previous.coming.symmetricDifference(coming)
        let keep = Set(ids).subtracting(invalid)
        return paths.filter { keep.contains($0.key) }
    }

    @MainActor
    func load(
        resolved: Set<String>,
        startingAt index: Int,
        resolve: @MainActor ([String]) async -> [String: PhotoContentLocation],
        publish: ([String: PhotoContentLocation]) -> Void
    ) async {
        let size = PhotoContentLocation.batchSize
        let start = max(0, min(index, ids.count - size))
        let ordered = start == 0 ? ids : Array(ids[start...] + ids[..<start])
        let missing = PhotoGridMath.unresolvedPhotoReferences(ordered, resolved: resolved)
        for offset in stride(from: 0, to: missing.count, by: size) {
            guard !Task.isCancelled else { return }
            let loaded = await resolve(Array(missing[offset..<min(offset + size, missing.count)]))
            guard !Task.isCancelled else { return }
            if !loaded.isEmpty { publish(loaded) }
        }
    }
}

struct PhotoGridCanvasView: View {
    @Environment(\.photoScroll) private var scrollState
    let grid: Centraid_Core_V1_RoomPhotoGrid
    let callbacks: RoomCallbacks
    let slideshowSleep: PhotoSlideshowSleep
    private let contentLoadID: PhotoGridReferences
    private let place: String

    init(
        grid: Centraid_Core_V1_RoomPhotoGrid,
        callbacks: RoomCallbacks,
        place: String = "",
        slideshowSleep: @escaping PhotoSlideshowSleep = { duration in
            try await Task.sleep(for: duration)
        }
    ) {
        self.grid = grid
        self.callbacks = callbacks
        self.place = place
        self.slideshowSleep = slideshowSleep
        contentLoadID = PhotoGridReferences(grid: grid, scope: callbacks.photoScope)
    }

    @State private var packingSize: CGSize = .zero
    @State private var window = PhotoGridWindow()
    @State private var loadedPaths: [String: PhotoContentLocation] = [:]
    @State private var resolvedFor: PhotoGridReferences?
    @State private var pendingIndex: Int?
    @State private var pagedFor = ""
    @State private var returning = false
    @State private var indicator = PhotoIndicatorModel()
    @State private var needsScrubber = false
    @State private var places = PhotoTilePlaces()
    @GestureState private var holding = false
    @State private var run: PhotoRunDrag?
    @State private var runDeclined = false

    private var activeZoom: Centraid_Core_V1_RoomPhotoZoom {
        grid.zoom == .unspecified ? .all : grid.zoom
    }

    var body: some View {
        Group {
            if grid.hasViewer {
                PhotoViewerView(
                    viewer: grid.viewer,
                    callbacks: callbacks,
                    contentPaths: contentPaths,
                    slideshowSleep: slideshowSleep
                )
            } else {
                Group {
                    if grid.inPage {
                        inlineGrid
                    } else {
                        gridContent
                    }
                }
                .simultaneousGesture(runGesture, including: grid.selecting ? .all : .subviews)
                .coordinateSpace(name: "photo-grid")
                .background { if grid.selecting || holding { PhotoPlaceView.Ground(places: places) } }
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("photo-grid")
            }
        }
        .frame(maxWidth: .infinity, maxHeight: grid.inPage ? nil : .infinity)
        .task(id: contentLoadID) {
            guard !Task.isCancelled,
                  let resolve = grid.hasViewer ? callbacks.photoPaths : callbacks.photoTilePaths ?? callbacks.photoPaths
            else { return }
            loadedPaths = contentLoadID.reusablePaths(loadedPaths, from: resolvedFor)
            resolvedFor = contentLoadID
            await contentLoadID.load(resolved: Set(loadedPaths.keys), startingAt: firstReference, resolve: resolve) { batch in
                guard resolvedFor == contentLoadID else { return }
                loadedPaths.merge(batch) { _, new in new }
            }
        }
    }

    private var inlineGrid: some View {
        let columns = PhotoGridMath.columns(for: activeZoom)
        let tiles = grid.sections.flatMap(\.tiles).count
        let lines = max((tiles + columns - 1) / columns, 1)
        return GeometryReader { geo in
            VStack(alignment: .leading, spacing: PhotoGridMath.tileGap) {
                ForEach(
                    PhotoGridMath.buildSections(grid.sections, containerWidth: geo.size.width, zoom: activeZoom)
                        .flatMap(\.rows)
                ) { row in
                    photoTiles(row.items)
                }
            }
        }
        .aspectRatio(CGFloat(columns) / CGFloat(lines), contentMode: .fit)
        .padding(.bottom, 8)
    }

    private var firstReference: Int {
        guard grid.library, !grid.hasViewer else { return 0 }
        let count = contentLoadID.ids.count
        let older = max(0, Int(grid.scrubber.total) - Int(grid.newerCount) - count)
        if let pendingIndex { return pendingIndex - older }
        return grid.newerCount == 0 ? count : indicator.topIndex - older
    }

    private var contentPaths: [String: PhotoContentLocation] {
        guard let resolvedFor, resolvedFor.scope == contentLoadID.scope,
              resolvedFor.inViewer == contentLoadID.inViewer else { return [:] }
        return loadedPaths
    }

    private func imageLocation(for reference: String) -> PhotoContentLocation? {
        contentPaths[reference] ?? Self.localFilePath(reference).map {
            PhotoContentLocation(path: $0, assetIdentifier: nil)
        }
    }

    static func localFilePath(_ reference: String) -> String? {
        guard !reference.isEmpty, UUID(uuidString: reference) == nil else { return nil }
        let url: URL
        if let candidate = URL(string: reference), candidate.isFileURL {
            url = candidate
        } else if reference.hasPrefix("/") {
            url = URL(fileURLWithPath: reference)
        } else if FileManager.default.fileExists(atPath: reference) {
            url = URL(fileURLWithPath: reference)
        } else {
            return nil
        }
        return FileManager.default.fileExists(atPath: url.path) ? url.path : nil
    }

    private func stepZoom(by magnification: CGFloat) {
        let order: [Centraid_Core_V1_RoomPhotoZoom] = [.years, .months, .all]
        guard let at = order.firstIndex(of: activeZoom), !grid.selecting else { return }
        let next = magnification < 0.8 ? at - 1 : (magnification > 1.25 ? at + 1 : at)
        guard order.indices.contains(next), next != at else { return }
        emitZoom(order[next])
    }

    @Environment(\.pagePlace) private var pagePlace
    @Environment(\.photoHeaderInset) private var measuredHeaderInset
    private var headerInset: CGFloat { grid.library ? measuredHeaderInset : 0 }

    private func photoTiles(_ items: [PhotoSquareItem]) -> some View {
        return HStack(spacing: PhotoGridMath.tileGap) {
            ForEach(items) { item in
                PhotoTileView(
                    item: item,
                    imageLocation: imageLocation(for: item.tile.thumb.ref),
                    places: grid.selecting || holding ? places : nil,
                    selecting: grid.selecting,
                    holding: $holding,
                    onTap: callbacks.tap,
                    onSelect: selectAction(for: item.tile)
                )
            }
        }
    }

    private func photoRow(_ row: PhotoGridWindow.Row) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if !row.heading.isEmpty {
                Text(row.heading)
                    .kitType(row.note ? .meta : .section)
                    .foregroundStyle(row.note ? Surface.meta : Surface.ink)
                    .lineLimit(row.note ? 2 : 1)
                    .minimumScaleFactor(row.note ? 1 : 0.5)
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .visualEffect { [library = grid.library, headerInset] content, place in
                        content.opacity(library
                            ? PhotoGridMath.headingOpacity(top: place.frame(in: .named("photo-scroll")).minY, under: headerInset)
                            : 1)
                    }
                    .padding(.top, row.note ? 0 : 24)
                    .accessibilityAddTraits(.isHeader)
            }
            photoTiles(row.items)
                .frame(maxWidth: .infinity, alignment: .leading)
            .background {
                if grid.library && !window.uniform {
                    GeometryReader { marker in
                        Color.clear.preference(
                            key: PhotoSectionTopsKey.self,
                            value: [row.id: marker.frame(in: .named("photo-scroll")).minY]
                        )
                    }
                }
            }
        }
        .padding(.top, row.heading.isEmpty ? PhotoGridMath.tileGap : 0)
        .id(row.id)
    }

    @ViewBuilder private var gridRows: some View {
        if grid.library, !grid.nextPageFailed.isEmpty {
            NextPageFailed(selectorID: grid.nextPageSelectorID, failed: grid.nextPageFailed, onTap: callbacks.tap)
        }
        ForEach(window.rows) { row in
            photoRow(row)
        }
        if !grid.library {
            NextPageFoot(selectorID: grid.nextPageSelectorID, failed: grid.nextPageFailed, onTap: callbacks.tap)
        }
    }

    private func scrollContent(height: CGFloat) -> some View {
        Group {
            if grid.library, window.zoom == .months || window.zoom == .years,
               !window.windowed, grid.nextPageSelectorID.isEmpty, window.loaded.count <= 50 {
                VStack(alignment: .leading, spacing: 0) { gridRows }
            } else {
                LazyVStack(alignment: .leading, spacing: 0) { gridRows }
            }
        }
        .padding(.top, window.leadingHeight)
        .padding(.bottom, grid.library ? window.trailingHeight : 72)
        .keepsPlace(place, underBar: grid.library)
        .onGeometryChange(for: CGFloat.self) { content in
            content.frame(in: .named("photo-scroll")).maxY
        } action: { foot in
            guard grid.library else { return }
            indicator.foot = foot
            let away = PhotoGridMath.away(
                foot: foot,
                viewport: height,
                switchHeight: scrollState?.away == true ? scrollState?.switchHeight ?? 0 : 0
            )
            if scrollState?.away != away { scrollState?.away = away }
        }
        .onGeometryChange(for: Bool.self) { [window, headerInset] content in
            window.needsScrubber(contentHeight: content.size.height, viewport: height - headerInset)
        } action: { needed in
            needsScrubber = needed
        }
        .onGeometryChange(for: Bool.self) { [headerInset] content in
            content.frame(in: .named("photo-scroll")).minY < headerInset - 1
        } action: { under in
            guard grid.library else { return }
            scrollState?.underBar = under
        }
        .onGeometryChange(for: Range<Int>?.self) { [window, headerInset] content in
            window.visibleRange(top: content.frame(in: .named("photo-scroll")).minY, inset: headerInset, height: height)
        } action: { range in
            if let range { followScroll(range) }
        }
    }

    private var gridContent: some View {
        GeometryReader { geo in
            ScrollViewReader { proxy in
                ZStack(alignment: .bottom) {
                    ScrollView {
                        scrollContent(height: geo.size.height)
                    }
                    .coordinateSpace(name: "photo-scroll")
                    .scrollIndicators(grid.library && grid.hasScrubber && !grid.selecting ? .hidden : .automatic)
                    .modifier(PhotoLibraryScroll(library: grid.library, inset: headerInset, fromFoot: !returning))
                    .onPreferenceChange(PhotoSectionTopsKey.self) { tops in
                        guard grid.library, !window.uniform,
                              let range = window.visibleRange(tops: tops, inset: headerInset, height: geo.size.height)
                        else { return }
                        followScroll(range)
                    }
                    .onDisappear {
                        scrollState?.away = false
                        scrollState?.underBar = false
                        scrollState?.date = ""
                        scrollState?.dragging = false
                        indicator.request = PhotoWindowRequest()
                        indicator.anchor = nil
                        indicator.restoring = .initial
                        pendingIndex = nil
                    }
                    .simultaneousGesture(
                        MagnifyGesture().onEnded { stepZoom(by: $0.magnification) }
                    )
                    .scrollDisabled(run != nil || holding)
                    .modifier(PhotoFootEdge(library: grid.library))

                    if grid.library, grid.hasScrubber, !grid.selecting, needsScrubber {
                        PhotoScrollIndicator(
                            model: indicator,
                            total: window.total,
                            a11yLabel: grid.scrubber.a11YLabel,
                            onDragging: { scrollState?.dragging = $0 },
                            onPosition: { index in scrub(to: index, proxy: proxy) }
                        )
                        .padding(.top, headerInset + 8)
                        .padding(.bottom, 8)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .trailing)
                    }
                }
                .onChange(of: geo.size.height) { old, _ in
                    if grid.library, window.loaded.upperBound == window.total, let newest = window.rows.last,
                       let foot = indicator.foot, foot <= old + 1 {
                        proxy.scrollTo(newest.id, anchor: .bottom)
                    }
                }
                .onChange(of: headerInset) { old, new in
                    if grid.library, window.loaded.upperBound == window.total, let newest = window.rows.last,
                       let foot = indicator.foot, foot <= geo.size.height + abs(new - old) + 1 {
                        proxy.scrollTo(newest.id, anchor: .bottom)
                    }
                }
                .onChange(of: window) { old, _ in
                    windowChanged(from: old, proxy: proxy)
                }
            }
            .onAppear {
                returning = pagePlace?.kept(place) != nil
                updateLayout(geo.size)
            }
            .onChange(of: geo.size) { _, size in
                updateLayout(size)
            }
            .onChange(of: grid) { _, _ in
                updateLayout(geo.size)
            }
        }
    }

    private func followScroll(_ visible: Range<Int>) {
        guard grid.library, !visible.isEmpty, indicator.anchor == nil else { return }
        let tracking = indicator.restoring.trackingScroll
        guard indicator.restoring.accepts(visible, loaded: window.loaded) else { return }
        let index = visible.lowerBound
        if indicator.topIndex != index { indicator.topIndex = index }
        if indicator.visible != visible.count { indicator.visible = visible.count }
        if let row = window.row(containing: index), scrollState?.date != row.date { scrollState?.date = row.date }
        // The grouped stack measures its headings after the first layout of the target row.
        if !tracking, window.windowed, !window.uniform { return }
        guard pendingIndex == nil, run == nil, !holding, scrollState?.dragging != true, grid.nextPageFailed.isEmpty else { return }
        indicator.request.observe(visible)
        if let target = window.request(for: visible) {
            requestWindow(at: target)
        } else if !grid.hasScrubber, !grid.nextPageSelectorID.isEmpty,
                  index == 0, pagedFor != grid.nextPageSelectorID {
            pagedFor = grid.nextPageSelectorID
            callbacks.tap(grid.nextPageSelectorID)
        }
    }

    private func windowChanged(from old: PhotoGridWindow, proxy: ScrollViewProxy) {
        guard grid.library else { return }
        let replay = indicator.request.finish(from: old, to: window)
        let anchor = indicator.anchor
        indicator.anchor = nil
        if !grid.hasScrubber {
            pendingIndex = nil
            indicator.request = PhotoWindowRequest()
        } else if !window.windowed, !grid.nextPageSelectorID.isEmpty, grid.nextPageFailed.isEmpty {
            if pendingIndex == nil {
                pendingIndex = window.total - 1
                if let newest = window.rows.last { proxy.scrollTo(newest.id, anchor: .bottom) }
            }
            requestWindow(at: pendingIndex ?? 0)
            return
        }
        if let target = pendingIndex {
            scrub(to: target, proxy: proxy)
        } else if old.rows.isEmpty {
            if !returning, let newest = window.rows.last { proxy.scrollTo(newest.id, anchor: .bottom) }
        } else if let anchor, let row = window.restoring(anchor) {
            indicator.restoring = .row(row.indices)
            proxy.scrollTo(row.id, anchor: old.zoom == window.zoom ? .top : .center)
        } else if let replay {
            followScroll(replay)
        } else if let row = window.row(containing: indicator.topIndex), scrollState?.date != row.date {
            scrollState?.date = row.date
        }
    }

    private func updateLayout(_ size: CGSize) {
        let width = size.width > 0 ? size.width : packingSize.width
        guard width > 0 else { return }
        let measured = CGSize(width: width, height: size.height - headerInset)
        let packing = PhotoGridMath.packingSize(previous: packingSize, measured: measured, selecting: grid.selecting)
        packingSize = packing
        let sections = PhotoGridMath.buildSections(
            grid.sections,
            containerWidth: width,
            zoom: activeZoom,
            library: grid.library,
            viewport: grid.nextPageSelectorID.isEmpty ? packing.height : 0
        )
        let next = PhotoGridWindow(
            sections: sections,
            total: grid.hasScrubber ? Int(grid.scrubber.total) : 0,
            newer: grid.hasNewerCount ? Int(grid.newerCount) : nil,
            zoom: activeZoom
        )
        if grid.library, indicator.anchor == nil,
           next.zoom != window.zoom || (!next.uniform && next.rows.first?.id != window.rows.first?.id) {
            let offset = next.zoom == window.zoom ? 0 : indicator.visible / 2
            indicator.anchor = window.row(containing: indicator.topIndex + offset)
                ?? window.row(containing: indicator.topIndex)
        }
        window = next
    }

    private func scrub(to index: Int, proxy: ScrollViewProxy) {
        guard window.total > 0 else { return }
        let target = min(max(index, 0), window.total - 1)
        guard !indicator.request.inFlight, let row = window.row(containing: target) else {
            pendingIndex = target
            requestWindow(at: target)
            return
        }
        pendingIndex = nil
        indicator.restoring = window.uniform ? .initial : .row(row.indices)
        if target == window.total - 1 {
            proxy.scrollTo(row.id, anchor: .bottom)
        } else {
            proxy.scrollTo(row.id, anchor: target == 0 ? .top : .center)
        }
    }

    private func requestWindow(at index: Int) {
        guard grid.hasScrubber, indicator.request.begin() else { return }
        var event = Centraid_Core_V1_RoomCanvasEvent()
        event.selectorID = "photo-grid-scrub"
        event.kind = .photoScrub(window.scrub(to: index))
        callbacks.canvas(event)
    }

    private var runGesture: some Gesture {
        let selected: Set<String> = grid.selecting
            ? Set(grid.sections.lazy.flatMap(\.tiles).filter(\.selected).map(\.thumb.ref))
            : []
        return DragGesture(minimumDistance: 10)
            .onChanged { value in
                if run == nil {
                    guard !runDeclined else { return }
                    guard abs(value.translation.width) >= abs(value.translation.height),
                          let startID = places.photo(at: value.startLocation),
                          let start = contentLoadID.ids.firstIndex(of: startID)
                    else {
                        runDeclined = true
                        return
                    }
                    run = PhotoRunDrag(
                        ids: contentLoadID.ids,
                        start: start,
                        target: !selected.contains(startID)
                    )
                }
                guard var current = run,
                      let id = places.photo(at: value.location),
                      let index = current.ids.firstIndex(of: id)
                else { return }
                let sends = current.advance(to: index) { selected.contains($0) }
                run = current
                for send in sends { emitRun(send.ids, picked: send.picked) }
            }
            .onEnded { _ in
                run = nil
                runDeclined = false
            }
    }

    private func selectAction(for tile: Centraid_Core_V1_RoomPhotoTile) -> ((DragGesture.Value?) -> Void)? {
        guard !grid.selecting, !grid.selectSelectorID.isEmpty,
              !tile.existing, !tile.selectorID.isEmpty, !tile.thumb.ref.isEmpty
        else { return nil }
        return { drag in
            let ids = PhotoRunMath.held(
                ids: contentLoadID.ids,
                tile: tile.thumb.ref,
                start: drag.flatMap { places.photo(at: $0.startLocation) },
                end: drag.flatMap { places.photo(at: $0.location) },
                translation: drag?.translation ?? .zero
            )
            if !ids.isEmpty { emitRun(ids, picked: true, selector: grid.selectSelectorID) }
        }
    }

    private func emitRun(_ ids: [String], picked: Bool, selector: String = "photo-grid-run") {
        var picks = Centraid_Core_V1_RoomPhotoRunPicked()
        picks.photoIds = ids
        picks.picked = picked
        var event = Centraid_Core_V1_RoomCanvasEvent()
        event.selectorID = selector
        event.kind = .photoRun(picks)
        callbacks.canvas(event)
    }

    private func emitZoom(_ zoom: Centraid_Core_V1_RoomPhotoZoom) {
        var zoomed = Centraid_Core_V1_RoomPhotoZoomed()
        zoomed.zoom = zoom
        var event = Centraid_Core_V1_RoomCanvasEvent()
        event.selectorID = "photo-grid-zoom"
        event.kind = .photoZoom(zoomed)
        callbacks.canvas(event)
    }
}

private struct PhotoTileView: View {
    let item: PhotoSquareItem
    let imageLocation: PhotoContentLocation?
    let places: PhotoTilePlaces?
    let selecting: Bool
    let holding: GestureState<Bool>
    let onTap: (String) -> Void
    let onSelect: ((DragGesture.Value?) -> Void)?

    @Environment(\.colorScheme) private var scheme
    @Environment(\.appAccent) private var accent
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @State private var movieClock = ""
    private var tile: Centraid_Core_V1_RoomPhotoTile { item.tile }

    private var mark: PickMark { PhotoGridMath.pickMark(selecting: selecting, selected: tile.selected, existing: tile.existing) }

    private func activate() {
        if !tile.selectorID.isEmpty, !tile.existing {
            onTap(tile.selectorID)
        }
    }

    var body: some View {
        let drag = DragGesture(minimumDistance: 0, coordinateSpace: .named("photo-grid"))
        let hold = onSelect == nil ? nil : LongPressGesture()
            .sequenced(before: drag.updating(holding) { _, active, _ in active = true })
        ZStack {
            Surface.fill
            if let imageLocation {
                ContentImage(
                    path: imageLocation.path,
                    assetIdentifier: imageLocation.assetIdentifier,
                    videoMediaType: imageLocation.videoMediaType,
                    onVideoDuration: { movieClock = $0 },
                    targetEdge: item.side
                )
                    .frame(width: item.side, height: item.side)
                    .transition(.opacity)
            }
        }
        .animation(reduceMotion ? nil : .easeOut(duration: 0.15), value: imageLocation != nil)
        .frame(width: item.side, height: item.side)
        .clipped()
        .overlay { if tile.existing { Surface.page.opacity(0.55) } }
        .photoTileMarks(
            tile,
            duration: tile.durationLabel.isEmpty && tile.kind == .video ? movieClock : tile.durationLabel,
            drawn: imageLocation != nil
        )
        .overlay(alignment: .topTrailing) {
            if mark == .existing {
                CentraidIconView(iconKey: "Check", tint: Surface.meta, size: 12)
                    .frame(width: 22, height: 22)
                    .background(Color.white, in: Circle())
                    .padding(6)
            } else if mark == .chosen {
                CentraidIconView(iconKey: "Check", tint: accent.onFill, size: 12)
                    .frame(width: 22, height: 22)
                    .background(accent.fill, in: Circle())
                    .overlay(Circle().strokeBorder(Color.white, lineWidth: 1.5))
                    .padding(6)
            } else if mark == .open {
                Circle().strokeBorder(Color.white, lineWidth: 2)
                    .frame(width: 22, height: 22)
                    .padding(6)
            }
        }
        .overlay {
            if mark == .chosen {
                Rectangle().strokeBorder(accent.fill, lineWidth: 4)
            }
        }
        .contentShape(Rectangle())
        // Not a button: one also fires when a drag that began on it ends near it, which took the first
        // photo of a run out again.
        .gesture(hold.exclusively(before: TapGesture()).onEnded { gesture in
            switch gesture {
            case .first(.second(true, let drag)): onSelect?(drag)
            case .first: onSelect?(nil)
            case .second: activate()
            }
        })
        .background {
            if let places { PhotoPlaceView.Tile(ref: tile.thumb.ref, places: places) }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(spokenLabel)
        .accessibilityAddTraits(tile.selected ? [.isButton, .isSelected] : [.isButton])
        .accessibilityAction(.default, activate)
        .accessibilityActions {
            if let onSelect { Button(KitWords.SELECT) { onSelect(nil) } }
        }
        .modifier(OptionalIdentifier(identifier: tile.selectorID))
    }

    private var spokenLabel: String {
        if !tile.a11YLabel.isEmpty { return tile.a11YLabel }
        if tile.hasThumb, !tile.thumb.alt.isEmpty { return tile.thumb.alt }
        switch tile.kind {
        case .video: return KitWords.PHOTO_KIND_VIDEO
        case .scan: return KitWords.PHOTO_KIND_SCAN
        case .photo, .unspecified, .UNRECOGNIZED: return KitWords.PHOTO_KIND_PHOTO
        }
    }
}

private struct PhotoViewerView: View {
    let viewer: Centraid_Core_V1_RoomPhotoViewer
    let callbacks: RoomCallbacks
    let contentPaths: [String: PhotoContentLocation]
    let slideshowSleep: PhotoSlideshowSleep

    @Environment(\.colorScheme) private var scheme
    @Environment(\.appAccent) private var accent
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    @State private var zoomScale: CGFloat = 1
    @GestureState private var gestureScale: CGFloat = 1
    @State private var panOffset: CGSize = .zero
    @State private var dragStartOffset: CGSize = .zero
    @State private var dismissDrag: CGFloat = 0
    @State private var chromeHidden = false
    @State private var video: MediaPlayback?
    @StateObject private var live = LivePhotoPlayback()
    @GestureState private var holdsClip = false
    @State private var heldClip = false
    @State private var barFoot: CGFloat = 0

    @State private var slideshowPaused = false
    @State private var slideshowHeld = false

    private var currentRef: String {
        viewer.hasCurrent && viewer.current.hasThumb ? viewer.current.thumb.ref : ""
    }

    private var showsTransport: Bool {
        video != nil && !viewer.slideshow && (!chromeHidden || detailsOpen)
    }

    private var effectiveScale: CGFloat {
        PhotoGridMath.clampZoomScale(zoomScale * gestureScale)
    }

    private var viewerSelectorID: String {
        viewer.tileSelectorID.isEmpty ? "photo-viewer" : viewer.tileSelectorID
    }

    private var detailsOpen: Bool { viewer.detailsOpen && viewer.hasInfo }

    private var barsHidden: Bool {
        PhotoGridMath.barsHidden(chromeHidden: chromeHidden, detailsOpen: detailsOpen, slideshow: viewer.slideshow)
    }

    private var isVideo: Bool { viewer.hasCurrent && viewer.current.kind == .video }

    private func toggleDetails() {
        callbacks.tap(viewer.current.selectorID)
    }

    var body: some View {
        GeometryReader { geo in
            let ground = viewer.slideshow ? Theme.color("stage", scheme) : barsHidden ? Color.black : Surface.page
            ZStack {
                ground.ignoresSafeArea()

                if !detailsOpen {
                    mediaStage(in: wholeScreen(geo))
                        .ignoresSafeArea()
                        .offset(y: dismissDrag)
                        .opacity(pulledOpacity)
                }
                VStack(spacing: 0) {
                    if !viewer.slideshow, !viewer.title.isEmpty, !chromeHidden {
                        viewerBar
                            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { barFoot = $0 }
                    }
                    if viewer.hasLive, !viewer.slideshow, !chromeHidden, !detailsOpen {
                        LivePhotoBar(live: viewer.live, ready: live.ready, onTap: callbacks.tap)
                            .padding(.top, livePhotoTop(geo))
                    }
                    if detailsOpen {
                        ScrollView {
                            VStack(spacing: 0) {
                                mediaStage(in: geo.size)
                                    .frame(height: geo.size.height * 0.4)
                                videoTransport
                                PhotoViewerInfoPanel(viewer: viewer, callbacks: callbacks)
                            }
                        }
                    } else {
                        Spacer(minLength: 0)
                    }
                    VStack(spacing: 8) {
                        if !detailsOpen {
                            videoTransport
                                .bandGround(Capsule(), solid: "bgElev")
                                .padding(.horizontal, CentraidGeometry.pageMargin)
                            if PhotoGridMath.showsStrip(chromeHidden: chromeHidden, detailsOpen: detailsOpen, slideshow: viewer.slideshow, neighbours: viewer.strip.count) {
                                PhotoStrip(
                                    items: viewer.strip,
                                    contentPaths: contentPaths,
                                    onPage: emitPage
                                )
                            }
                        }
                        if !viewer.slideshow, !chromeHidden {
                            if viewer.hasLive, live.ready, !detailsOpen, !viewer.live.holdHint.isEmpty {
                                Text(viewer.live.holdHint)
                                    .multilineTextAlignment(.center)
                                    .kitType(.meta)
                                    .foregroundStyle(Surface.meta)
                                    .padding(.horizontal, 14)
                                    .padding(.vertical, 6)
                                    .bandGround(Capsule(), solid: "bgElev")
                                    .accessibilityHidden(true)
                            }
                            viewerFooter
                        }
                    }
                    .pageToolbar()
                }
                .opacity(pulledOpacity)
            }
            .environment(\.colorScheme, viewer.slideshow ? .dark : scheme)
            .statusBarHidden(barsHidden)
            .animation(reduceMotion ? nil : .easeInOut(duration: 0.25), value: detailsOpen)
            .onChange(of: viewer.index) { _, _ in
                resetZoom()
            }
            .onChange(of: detailsOpen) { _, open in
                if open { chromeHidden = false }
            }
            .task(id: "\(callbacks.photoScope)|\(viewer.hasCurrent && viewer.current.kind == .video)|\(currentRef)") {
                releaseVideo()
                guard viewer.hasCurrent, viewer.current.kind == .video, !currentRef.isEmpty,
                      let resolve = callbacks.videoSource
                else { return }
                let location = await resolve(currentRef)
                let item = if let location { await MediaPlayback.playerItem(for: location) } else { nil as AVPlayerItem? }
                guard !Task.isCancelled else { return }
                guard let item else {
                    callbacks.tap("viewer/original-unavailable")
                    return
                }
                video = MediaPlayback(item: item)
            }
            .task(id: liveClipRef) {
                live.close()
                guard !liveClipRef.isEmpty, let find = callbacks.liveClip else { return }
                let clip = await find(viewer.live.motionRef)
                guard !Task.isCancelled else { return }
                live.load(clip)
                live.setSound(viewer.live.soundOn)
                live.show(plays: viewer.live.plays)
            }
            .onChange(of: viewer.live.plays) { _, plays in live.show(plays: plays) }
            .onChange(of: viewer.live.soundOn) { _, on in live.setSound(on) }
            .onChange(of: holdsClip) { _, on in holdClip(on) }
            .onDisappear {
                releaseVideo()
                live.close()
            }
            .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in
                slideshowPaused = true
            }
            .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in
                slideshowPaused = false
            }
            .task(id: slideshowPaused || slideshowHeld ? nil : PhotoGridMath.slideshowTaskID(viewer)) {
                guard viewer.slideshow, viewer.slideshowIntervalMs > 0, !slideshowPaused, !slideshowHeld, viewer.count > 1 else { return }
                while !Task.isCancelled {
                    try? await slideshowSleep(.milliseconds(Int64(viewer.slideshowIntervalMs)))
                    if Task.isCancelled { break }
                    if let next = PhotoGridMath.slideshowNextIndex(current: viewer.index, count: viewer.count) {
                        emitPage(next)
                    }
                }
            }
        }
    }

    @ViewBuilder
    private var videoTransport: some View {
        if let video, showsTransport {
            MediaTransport(playback: video, identifier: "photo-video")
                .padding(.vertical, 4)
        }
    }

    private var pulledOpacity: Double { 1 - min(dismissDrag / 600, 0.4) }

    private func wholeScreen(_ geo: GeometryProxy) -> CGSize {
        let edges = geo.safeAreaInsets
        return CGSize(
            width: geo.size.width + edges.leading + edges.trailing,
            height: geo.size.height + edges.top + edges.bottom
        )
    }

    private var liveClipRef: String {
        viewer.hasLive && !viewer.slideshow && !viewer.live.motionRef.isEmpty ? "\(currentRef)|\(viewer.live.motionRef)" : ""
    }

    /// On the photo's own top edge, or under the bar when the photo reaches behind it.
    private func livePhotoTop(_ geo: GeometryProxy) -> CGFloat {
        let screen = wholeScreen(geo)
        let aspect = PhotoGridMath.aspectRatio(for: viewer.current.aspectMilli)
        let photoTop = (screen.height - min(screen.height, screen.width / aspect)) / 2
        return max(0, photoTop + 8 - geo.safeAreaInsets.top - barFoot)
    }

    private func holdClip(_ on: Bool) {
        if on {
            heldClip = true
            live.hold(true)
            return
        }
        live.hold(false)
        // The finger that lets go also ends a tap, which would hide the bars.
        Task {
            try? await Task.sleep(for: .milliseconds(250))
            heldClip = false
        }
    }

    private func releaseVideo() {
        video?.teardown()
        video = nil
    }

    private func mediaStage(in size: CGSize) -> some View {
        let aspect = viewer.hasCurrent
            ? PhotoGridMath.aspectRatio(for: viewer.current.aspectMilli)
            : 1.0
        let ref = viewer.hasCurrent && viewer.current.hasThumb ? viewer.current.thumb.ref : ""
        let imageLocation = contentPaths[ref] ?? PhotoGridCanvasView.localFilePath(ref).map {
            PhotoContentLocation(path: $0, assetIdentifier: nil)
        }
        let alt = viewer.hasCurrent && viewer.current.hasThumb ? viewer.current.thumb.alt : ""
        let position = viewer.count > 0
            ? KitWords.photoCounter(index: "\(viewer.index + 1)", count: "\(viewer.count)")
            : ""

        return ZStack {
            ZStack {
                if isVideo { Color.black } else { Surface.fill }
                if let video {
                    MediaVideoSurface(player: video.player)
                } else if let imageLocation {
                    ContentImage(
                        path: imageLocation.path,
                        assetIdentifier: imageLocation.assetIdentifier,
                        videoMediaType: imageLocation.videoMediaType,
                        targetEdge: max(size.width, size.height),
                        fit: true
                    )
                } else if viewer.hasCurrent {
                    CentraidIconView(iconKey: viewer.current.kind.placeholderIcon, tint: Surface.meta, size: 36)
                }
                if viewer.hasLive, live.ready {
                    MediaVideoSurface(player: live.player, gravity: .resizeAspectFill)
                        .opacity(live.moving ? 1 : 0)
                        .animation(reduceMotion ? nil : .easeOut(duration: 0.15), value: live.moving)
                        .accessibilityHidden(true)
                }
            }
            .aspectRatio(aspect, contentMode: .fit)
            .clipped()
            .scaleEffect(effectiveScale)
            .offset(panOffset)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .clipped()
            .contentShape(Rectangle())
            .accessibilityLabel(alt.isEmpty ? (isVideo ? KitWords.PHOTO_KIND_VIDEO : KitWords.PHOTO_KIND_PHOTO) : alt)
            .accessibilityValue(position)
            .accessibilityIdentifier("viewer/media")
            .accessibilityActions {
                if viewer.slideshow {
                    Button(slideshowHeld ? KitWords.PLAY : KitWords.PAUSE) { slideshowHeld.toggle() }
                } else if viewer.hasLive, viewer.live.hasPlay, live.ready {
                    Button(viewer.live.play.label) { callbacks.tap(viewer.live.play.selectorID) }
                }
            }
            .onTapGesture(count: 2) {
                toggleDoubleTapZoom()
            }
            .onTapGesture {
                if viewer.slideshow {
                    slideshowHeld.toggle()
                    return
                }
                guard !detailsOpen, !heldClip else { return }
                withAnimation(.easeInOut(duration: 0.2)) { chromeHidden.toggle() }
            }
            .gesture(
                MagnifyGesture()
                    .updating($gestureScale) { value, state, _ in
                        state = value.magnification
                    }
                    .onEnded { value in
                        let next = PhotoGridMath.clampZoomScale(zoomScale * value.magnification)
                        zoomScale = next
                        panOffset = PhotoGridMath.clampPanOffset(panOffset, scale: next, viewport: size)
                        dragStartOffset = panOffset
                    }
            )
            .simultaneousGesture(
                LongPressGesture(minimumDuration: 0.3, maximumDistance: 12)
                    .sequenced(before: DragGesture(minimumDistance: 0))
                    .updating($holdsClip) { value, held, _ in
                        if case .second(true, _) = value { held = true }
                    },
                including: live.ready && !detailsOpen && !viewer.slideshow ? .all : .subviews
            )
            .simultaneousGesture(
                DragGesture(minimumDistance: 16)
                    .onChanged { value in
                        guard !heldClip else { return }
                        if zoomScale <= 1.01, !viewer.slideshow, !detailsOpen,
                           value.translation.height > 0,
                           value.translation.height > abs(value.translation.width) {
                            dismissDrag = value.translation.height
                        }
                        if zoomScale > 1.01 {
                            let proposed = CGSize(
                                width: dragStartOffset.width + value.translation.width,
                                height: dragStartOffset.height + value.translation.height
                            )
                            panOffset = PhotoGridMath.clampPanOffset(proposed, scale: zoomScale, viewport: size)
                        }
                    }
                    .onEnded { value in
                        guard !heldClip else { return }
                        let pulled = dismissDrag
                        if reduceMotion {
                            dismissDrag = 0
                        } else {
                            withAnimation(.easeOut(duration: 0.2)) { dismissDrag = 0 }
                        }
                        if zoomScale > 1.01 {
                            dragStartOffset = panOffset
                            return
                        }
                        let dx = value.translation.width
                        let dy = value.translation.height
                        if pulled > PhotoGridMath.dismissPull, !viewer.slideshow, !viewer.closeSelectorID.isEmpty {
                            callbacks.tap(viewer.closeSelectorID)
                            return
                        }
                        if abs(dx) > abs(dy), abs(dx) > 48 {
                            let delta = dx < 0 ? 1 : -1
                            if let next = PhotoGridMath.nextPageIndex(current: viewer.index, delta: delta, count: viewer.count) {
                                emitPage(next)
                            }
                        } else if dy < -60, viewer.hasInfo, !detailsOpen {
                            toggleDetails()
                        } else if dy > 60, detailsOpen {
                            toggleDetails()
                        }
                    }
            )
            if viewer.slideshow, slideshowHeld {
                MediaPlayKey(identifier: "photo-slideshow-play") { slideshowHeld = false }
            }
        }
    }

    /// The toolbar in three groups, as iOS Photos draws it: the first verb alone in a circle at the
    /// leading edge, the ones between in one pill, the last alone in a circle at the trailing edge.
    /// Paging is by swipe and by the strip, so there are no previous or next keys.
    private var viewerFooter: some View {
        let verbs = viewer.toolbar
        let middle = verbs.count > 2 ? Array(verbs.dropFirst().dropLast()) : []
        return VStack(spacing: 8) {
            if showsNotes, detailsOpen {
                viewerNotes.padding(.horizontal, CentraidGeometry.pageMargin)
            } else if showsNotes {
                viewerNotes
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .bandGround(RoundedRectangle(cornerRadius: 16, style: .continuous), solid: "bgElev")
                    .padding(.horizontal, CentraidGeometry.pageMargin)
            }
            HStack(spacing: 12) {
                if let lead = verbs.first {
                    toolbarCircle(lead)
                }
                Spacer(minLength: 0)
                if !middle.isEmpty {
                    HStack(spacing: 0) {
                        ForEach(Array(middle.enumerated()), id: \.offset) { _, verb in
                            toolbarKey(verb)
                        }
                    }
                    .padding(.horizontal, 8)
                    .frame(minHeight: 56)
                    .bandGround(Capsule(), solid: "bgElev")
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("photo-viewer-toolbar-pill")
                }
                Spacer(minLength: 0)
                if verbs.count > 1, let trail = verbs.last {
                    toolbarCircle(trail)
                }
            }
            .padding(.horizontal, 16)
            .padding(.bottom, 8)
        }
    }

    private var caption: String {
        !detailsOpen && viewer.hasCurrent ? viewer.current.caption : ""
    }

    private var showsNotes: Bool {
        !caption.isEmpty || !viewer.originalNote.isEmpty || !viewer.originalError.isEmpty
            || (viewer.hasLive && !viewer.live.note.isEmpty)
    }

    private var viewerNotes: some View {
        VStack(alignment: .leading, spacing: 6) {
            if !caption.isEmpty {
                Text(caption)
                    .kitType(.meta)
                    .foregroundStyle(Surface.ink)
                    .lineLimit(2)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            if !viewer.originalNote.isEmpty {
                awayNote(viewer.originalNote, get: viewer.hasOriginalLoad ? viewer.originalLoad : nil)
            }
            if !viewer.originalError.isEmpty {
                Text(viewer.originalError)
                    .kitType(.meta)
                    .foregroundStyle(StateColor.red.text)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityIdentifier("photo-viewer-original-error")
            }
            if viewer.hasLive, !viewer.live.note.isEmpty {
                awayNote(viewer.live.note, get: viewer.live.hasGet ? viewer.live.get : nil)
            }
            if viewer.hasLive, !viewer.live.error.isEmpty {
                Text(viewer.live.error)
                    .kitType(.meta)
                    .foregroundStyle(StateColor.red.text)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    /// What is not on this phone, with the key that brings it.
    private func awayNote(_ note: String, get: Centraid_Core_V1_RoomAction?) -> some View {
        let layout = dynamicTypeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0))
            : AnyLayout(HStackLayout(spacing: 12))
        return layout {
            Text(note)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            if let get {
                Button { callbacks.tap(get.selectorID) } label: {
                    Text(get.label)
                        .kitType(.meta)
                        .kitStrong()
                        .foregroundStyle(Surface.ink)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(minHeight: CentraidGeometry.targetMinCoarse)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier(get.selectorID)
            }
        }
    }

    private func toolbarCircle(_ verb: Centraid_Core_V1_RoomPhotoVerb) -> some View {
        toolbarKey(verb)
            .frame(width: 56, height: 56)
            .bandGround(Circle(), solid: "bgElev", interactive: true)
    }

    private func barKey(_ icon: String) -> some View {
        CentraidIconView(iconKey: icon, tint: Surface.ink, size: 18)
            .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
            .contentShape(Circle())
            .bandGround(Circle(), solid: "bg", interactive: true)
    }

    /// PhotoViewer's own bar: Back at the leading edge, the day and "07:48 · place" centred, the menu
    /// at the trailing edge.
    private var viewerBar: some View {
        HStack(spacing: 8) {
            Button { callbacks.tap(viewer.closeSelectorID) } label: { barKey("ChevronLeft") }
                .buttonStyle(.plain)
                .accessibilityLabel(KitWords.BACK)
                .accessibilityIdentifier(viewer.closeSelectorID.isEmpty ? "photo-viewer-close" : viewer.closeSelectorID)
            Spacer(minLength: 0)
            if !detailsOpen { datePill }
            Spacer(minLength: 0)
            if viewer.hasMenu, !viewer.menu.sections.isEmpty {
                Menu {
                    RoomMenuContent(menu: viewer.menu, onTap: callbacks.tap)
                } label: {
                    barKey("MoreHoriz")
                }
                .accessibilityLabel(KitWords.BAND_MORE)
                .accessibilityIdentifier(viewer.menu.selectorID.isEmpty ? "photo-viewer-menu" : viewer.menu.selectorID)
            } else {
                Color.clear.frame(width: CentraidGeometry.targetMinCoarse, height: 1)
            }
        }
        .dynamicTypeSize(...Theme.reflowSize)
        .padding(.horizontal, 20)
        .padding(.top, 8)
        .padding(.bottom, 8)
    }

    private var datePill: some View {
        VStack(spacing: 1) {
            Text(viewer.title)
                .kitType(.key)
                .foregroundStyle(Surface.ink)
                .kitLineLimit()
                .minimumScaleFactor(0.7)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            if !viewer.subtitle.isEmpty {
                Text(viewer.subtitle)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .lineLimit(1)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 6)
        // The corner stays shallow enough for the top line when the date wraps.
        .bandGround(RoundedRectangle(cornerRadius: 24, style: .continuous), solid: "bgElev")
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("photo-viewer-date")
    }

    private func toolbarKey(_ verb: Centraid_Core_V1_RoomPhotoVerb) -> some View {
        let tint: Color = verb.action.destructive
            ? StateColor.red.text
            : (verb.on ? AppAccent("photos").text : Surface.ink)
        return Button { callbacks.tap(verb.action.selectorID) } label: {
            CentraidIconView(
                iconKey: verb.action.icon,
                tint: verb.action.enabled ? tint : Theme.color("textDisabled", scheme),
                size: 22,
                solid: verb.on && verb.action.icon == "Star"
            )
                .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!verb.action.enabled)
        .accessibilityLabel(verb.action.label)
        .accessibilityAddTraits(verb.on ? .isSelected : [])
        .accessibilityIdentifier(verb.action.selectorID)
    }

    private func toggleDoubleTapZoom() {
        let apply = {
            if zoomScale > 1.01 {
                zoomScale = 1
                panOffset = .zero
                dragStartOffset = .zero
            } else {
                zoomScale = PhotoGridMath.doubleTapZoomScale
            }
        }
        if reduceMotion {
            apply()
        } else {
            withAnimation(.easeInOut(duration: 0.2), apply)
        }
    }

    private func resetZoom() {
        zoomScale = 1
        panOffset = .zero
        dragStartOffset = .zero
    }

    private func emitPage(_ index: UInt32) {
        var paged = Centraid_Core_V1_RoomPhotoPaged()
        paged.index = index
        var event = Centraid_Core_V1_RoomCanvasEvent()
        event.selectorID = viewerSelectorID
        event.kind = .photoPage(paged)
        callbacks.canvas(event)
    }
}

/// The Library's scroll: it opens at the foot where the newest photo is, scrolls under the header,
/// and keeps a first row clear of the subtitle line.
private struct PhotoLibraryScroll: ViewModifier {
    let library: Bool
    let inset: CGFloat
    let fromFoot: Bool

    func body(content: Content) -> some View {
        if library {
            anchored(content)
                .contentMargins(.top, inset, for: .scrollContent)
                .scrollClipDisabled(inset > 0)
        } else {
            content
        }
    }

    /// A SHORT LIBRARY (a filter that keeps four photos) starts under the header, not at the foot: only the
    /// opening offset is the newest photo.
    @ViewBuilder
    private func anchored(_ content: Content) -> some View {
        if #available(iOS 18.0, *) {
            content.defaultScrollAnchor(fromFoot ? .bottom : .top, for: .initialOffset)
        } else {
            content.defaultScrollAnchor(fromFoot ? .bottom : .top)
        }
    }
}

/// THE LIBRARY RUNS TO THE FOOT (#1284): the soft edge would lay the page's colour under the band as a
/// strip across the photographs, so the Library keeps none and the other grids keep the soft fade.
private struct PhotoFootEdge: ViewModifier {
    let library: Bool

    func body(content: Content) -> some View {
        if library {
            content.clearBottomScrollEdge()
        } else {
            content.softBottomScrollEdge()
        }
    }
}

extension View {
    /// The star, a video's length and what else a photo's tile says in its lower corners.
    func photoTileMarks(_ tile: Centraid_Core_V1_RoomPhotoTile, duration: String, drawn: Bool) -> some View {
        overlay(alignment: .bottomLeading) {
            if tile.starred {
                CentraidIconView(iconKey: "Star", tint: Color.white, size: 14, solid: true)
                    .shadow(color: .black.opacity(0.45), radius: 2, y: 1)
                    .padding(6)
            }
        }
        .overlay(alignment: .bottomTrailing) {
            HStack(spacing: 4) {
                if !duration.isEmpty {
                    Text(duration)
                        .kitType(.badge)
                        .kitHeld()
                        .kitStrong()
                        .foregroundStyle(drawn ? Color.white : Surface.meta)
                        .shadow(color: .black.opacity(drawn ? 0.5 : 0), radius: 2, y: 1)
                }
                if !tile.badge.isEmpty {
                    Text(tile.badge)
                        .kitType(.badge)
                        .kitHeld()
                        .kitStrong()
                        .foregroundStyle(Surface.ink)
                        .lineLimit(1)
                        .minimumScaleFactor(0.6)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Surface.card, in: Capsule())
                }
                if tile.originalComing {
                    CentraidIconView(iconKey: "ArrowDown", tint: Surface.ink, size: 12)
                        .frame(width: 22, height: 22)
                        .background(Surface.card.opacity(0.8), in: Circle())
                }
            }
            .padding(6)
        }
    }
}
