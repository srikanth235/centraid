import CoreGraphics
import SwiftUI
import UIKit
import XCTest
@testable import CentraidApp

final class PhotoGridTests: XCTestCase {
    @MainActor func testUnreadableWholePageKeepsItsPreviewTarget() {
        let preview = ContentImage(fit: true, placeholderIcon: Centraid_Core_V1_RoomMediaKind.file.placeholderIcon)
        let host = UIHostingController(rootView: preview)
        let size = host.sizeThatFits(in: CGSize(width: 360, height: CGFloat.greatestFiniteMagnitude))
        XCTAssertGreaterThanOrEqual(size.height, CentraidGeometry.targetMinCoarse)
    }

    @MainActor func testEveryMediaPlaceholderHasArtwork() {
        let kinds: [Centraid_Core_V1_RoomMediaKind] = [.image, .video, .scan, .file, .unspecified, .UNRECOGNIZED(99)]
        for kind in kinds {
            XCTAssertFalse(CentraidCatalog.icons[kind.placeholderIcon, default: []].isEmpty, kind.placeholderIcon)
        }
    }

    func testCancelledPhotoLibraryRequestIgnoresLateImage() async {
        let request = PhotoImageRequest()
        let result = await withCheckedContinuation { continuation in
            request.install(continuation)
            request.cancel()
            request.finish(UIImage())
        }
        XCTAssertNil(result)
    }

    func testAMonthHeadingIsGoneBeforeItStandsUnderTheTitleAndCount() {
        XCTAssertEqual(PhotoGridMath.headingOpacity(top: 30, under: 30), 1)
        XCTAssertEqual(PhotoGridMath.headingOpacity(top: 24, under: 30), 0.5)
        XCTAssertEqual(PhotoGridMath.headingOpacity(top: 6, under: 30), 0)
    }

    func testAspectRatioClampsAndDefaults() {
        XCTAssertEqual(PhotoGridMath.aspectRatio(for: 0), 1.0, accuracy: 0.001)
        XCTAssertEqual(PhotoGridMath.aspectRatio(for: 1333), 1.333, accuracy: 0.001)
        XCTAssertEqual(PhotoGridMath.aspectRatio(for: 100), 0.45, accuracy: 0.001)
        XCTAssertEqual(PhotoGridMath.aspectRatio(for: 6000), 2.5, accuracy: 0.001)
    }

    private func tiles(_ count: Int) -> [Centraid_Core_V1_RoomPhotoTile] {
        (0..<count).map { index in
            Centraid_Core_V1_RoomPhotoTile.with { $0.selectorID = "photo-\(index)" }
        }
    }

    func testEveryTileIsTheSameSquare() {
        let rows = PhotoGridMath.squareRows(tiles: tiles(9), containerWidth: 390, zoom: .all)
        XCTAssertEqual(rows.map(\.items.count), [4, 4, 1])
        let sides = Set(rows.flatMap { $0.items.map(\.side) })
        XCTAssertEqual(sides.count, 1)
        let side = sides.first ?? 0
        XCTAssertLessThanOrEqual(side * 4 + PhotoGridMath.tileGap * 3, 390)
    }

    func testRowsReachTheEdgeAtEveryZoom() throws {
        for width: CGFloat in [375, 390, 402, 440] {
            for zoom: Centraid_Core_V1_RoomPhotoZoom in [.all, .months, .years] {
                let rows = PhotoGridMath.squareRows(tiles: tiles(7), containerWidth: width, zoom: zoom)
                let items = try XCTUnwrap(rows.first).items
                let gaps = PhotoGridMath.tileGap * CGFloat(items.count - 1)
                XCTAssertEqual(items.map(\.side).reduce(gaps, +), width, accuracy: 0.001)
            }
        }
    }

    func testLongPressUsesTheHeldTileAndBothEndsOfAHorizontalDrag() {
        let ids = ["a", "b", "c", "d", "e"]
        func held(_ tile: String, _ start: String?, _ end: String?, _ x: CGFloat, _ y: CGFloat) -> [String] {
            PhotoRunMath.held(
                ids: ids, tile: tile, start: start, end: end, translation: CGSize(width: x, height: y)
            )
        }
        XCTAssertEqual(held("b", nil, nil, 0, 0), ["b"])
        XCTAssertEqual(held("c", "c", "c", 4, -6), ["c"])
        XCTAssertEqual(held("a", "a", "e", 290, 85), ids)
        XCTAssertEqual(held("d", "d", "b", -180, 5), ["b", "c", "d"])
        XCTAssertEqual(held("b", "b", "d", 5, 180), [])
        XCTAssertEqual(held("b", "a", "d", 180, 5), [])
        XCTAssertEqual(held("b", "b", nil, 180, 5), [])
        XCTAssertEqual(held("b", "b", "stale", 180, 5), [])
        XCTAssertEqual(held("stale", nil, nil, 0, 0), [])
    }

    func testZoomLevelsChangeTheColumnCount() {
        let all = PhotoGridMath.squareRows(tiles: tiles(14), containerWidth: 390, zoom: .all)
        let months = PhotoGridMath.squareRows(tiles: tiles(14), containerWidth: 390, zoom: .months)
        let years = PhotoGridMath.squareRows(tiles: tiles(14), containerWidth: 390, zoom: .years)
        XCTAssertEqual([all, months, years].map { $0[0].items.count }, [4, 5, 7])
        XCTAssertGreaterThan(all.count, months.count)
        XCTAssertGreaterThan(months.count, years.count)
        XCTAssertEqual(PhotoGridMath.squareRows(tiles: tiles(3), containerWidth: 0, zoom: .all).count, 0)
        XCTAssertEqual(PhotoGridMath.squareRows(tiles: [], containerWidth: 390, zoom: .all).count, 0)
    }

    func testBuildSectionsPreservesHeadingsAndSelectors() {
        var section = Centraid_Core_V1_RoomPhotoSection()
        section.heading = "November 2026"
        section.tiles = tiles(1)

        let layouts = PhotoGridMath.buildSections([section], containerWidth: 390, zoom: .months)
        XCTAssertEqual(layouts.count, 1)
        XCTAssertEqual(layouts[0].heading, "November 2026")
        XCTAssertEqual(layouts[0].rows.count, 1)
        XCTAssertEqual(layouts[0].rows[0].items[0].id, "photo-0")
    }

    func testSectionsAreKeyedByDateSoPagingOlderPhotosKeepsTheirIds() {
        var recent = Centraid_Core_V1_RoomPhotoSection()
        recent.date = "26 Nov 2026"
        recent.tiles = tiles(1)
        var older = Centraid_Core_V1_RoomPhotoSection()
        older.date = "8 Aug 2012"
        older.tiles = tiles(1)

        let first = PhotoGridMath.buildSections([recent], containerWidth: 390, zoom: .all)
        let paged = PhotoGridMath.buildSections([older, recent], containerWidth: 390, zoom: .all)
        XCTAssertEqual(paged.last?.id, first.first?.id)
        XCTAssertEqual(paged.first?.date, "8 Aug 2012")
        XCTAssertEqual(paged.first?.heading, "")
    }

    func testSelectionKeepsTheSamePhotosUnderTheDragWhenItsHeaderChangesHeight() {
        var section = Centraid_Core_V1_RoomPhotoSection()
        section.tiles = (1...22).map { index in
            var tile = Centraid_Core_V1_RoomPhotoTile()
            tile.selectorID = "tile/\(index)"
            return tile
        }
        func rows(_ size: CGSize) -> [[String]] {
            PhotoGridMath.buildSections(
                [section], containerWidth: size.width, zoom: .all, library: true, viewport: size.height
            ).flatMap(\.rows).map { $0.items.map(\.id) }
        }

        let limited = CGSize(width: 402, height: 560)
        let expanded = CGSize(width: 402, height: 690)
        let landscape = CGSize(width: 874, height: 280)
        XCTAssertEqual(rows(limited)[0].count, 2)
        XCTAssertEqual(rows(expanded)[0].count, 4)
        for (before, after) in [(limited, expanded), (expanded, limited)] {
            let held = PhotoGridMath.packingSize(previous: before, measured: after, selecting: true)
            XCTAssertEqual(rows(held), rows(before))
            XCTAssertEqual(PhotoGridMath.packingSize(previous: held, measured: after, selecting: false), after)
        }
        XCTAssertEqual(PhotoGridMath.packingSize(previous: limited, measured: landscape, selecting: true), landscape)
        XCTAssertEqual(PhotoGridMath.packingSize(previous: .zero, measured: expanded, selecting: true), expanded)
    }

    func testAllPacksTheWholeLibraryAsOneRunOfFullRows() {
        let all = (0..<45).map { index in
            var tile = Centraid_Core_V1_RoomPhotoTile()
            tile.selectorID = "tile/\(index)"
            tile.thumb.ref = "photo-\(index)"
            return (index, tile)
        }
        let sections = (0..<20).map { day -> Centraid_Core_V1_RoomPhotoSection in
            var section = Centraid_Core_V1_RoomPhotoSection()
            section.date = "\(day + 1) Aug 2012"
            section.tiles = all.filter { $0.0 % 20 == day }.map(\.1)
            return section
        }
        let layouts = PhotoGridMath.buildSections(sections, containerWidth: 390, zoom: .all, library: true)
        let counts = layouts.map { $0.rows.flatMap(\.items).count }
        XCTAssertEqual(counts.count, 12)
        XCTAssertEqual(counts.filter { $0 == 4 }.count, 11)
        XCTAssertEqual(counts.first, 1, "the partial row is the oldest, at the top")
        let short = PhotoGridMath.buildSections(sections, containerWidth: 390, zoom: .all, library: true, viewport: 4000)
        XCTAssertEqual(short.first?.rows.flatMap(\.items).count, 4, "a library that does not fill the page starts with a full row")
        XCTAssertTrue(layouts.allSatisfy { $0.heading.isEmpty })
    }

    func testTheIndicatorStandsForTheWholeLibrary() {
        XCTAssertEqual(PhotoIndicatorMath.libraryIndex(fraction: 0, total: 100), 0)
        XCTAssertEqual(PhotoIndicatorMath.libraryIndex(fraction: 1, total: 100), 99)
        XCTAssertEqual(PhotoIndicatorMath.libraryIndex(fraction: 0.5, total: 0), 0)
        let thumb = PhotoIndicatorMath.thumb(topIndex: 10, visible: 20, total: 1_000, unloaded: 890)
        XCTAssertEqual(thumb.top, 0.9, accuracy: 0.001)
        XCTAssertEqual(thumb.height, 0.02, accuracy: 0.001)
    }

    func testTheSectionUnderTheTopOfTheViewIsTheLastOneStartedAboveIt() {
        let tops: [(Int, CGFloat)] = [(0, -900), (1, -400), (2, 120)]
        XCTAssertEqual(PhotoIndicatorMath.sectionAtTop(tops: tops, inset: 30), 1)
        XCTAssertEqual(PhotoIndicatorMath.sectionAtTop(tops: [(0, 80)], inset: 30), 0)
        XCTAssertNil(PhotoIndicatorMath.sectionAtTop(tops: [], inset: 30))
        XCTAssertEqual(PhotoIndicatorMath.within(top: -50, inset: 30, height: 160), 0.5, accuracy: 0.001)
    }

    func testViewerZoomPanAndPagingMath() {
        XCTAssertEqual(PhotoGridMath.clampZoomScale(0.5), 1.0, accuracy: 0.001)
        XCTAssertEqual(PhotoGridMath.clampZoomScale(2.5), 2.5, accuracy: 0.001)
        XCTAssertEqual(PhotoGridMath.clampZoomScale(8.0), 4.0, accuracy: 0.001)

        let viewport = CGSize(width: 400, height: 600)
        XCTAssertEqual(PhotoGridMath.clampPanOffset(CGSize(width: 100, height: 100), scale: 1.0, viewport: viewport), .zero)
        let clamped = PhotoGridMath.clampPanOffset(CGSize(width: 500, height: -500), scale: 2.0, viewport: viewport)
        XCTAssertEqual(clamped.width, 200, accuracy: 0.001)
        XCTAssertEqual(clamped.height, -300, accuracy: 0.001)

        XCTAssertNil(PhotoGridMath.nextPageIndex(current: 0, delta: -1, count: 3))
        XCTAssertEqual(PhotoGridMath.nextPageIndex(current: 0, delta: 1, count: 3), 1)
        XCTAssertNil(PhotoGridMath.nextPageIndex(current: 2, delta: 1, count: 3))

        XCTAssertNil(PhotoGridMath.slideshowNextIndex(current: 0, count: 0))
        XCTAssertNil(PhotoGridMath.slideshowNextIndex(current: 0, count: 1))
        XCTAssertEqual(PhotoGridMath.slideshowNextIndex(current: 0, count: 3), 1)
        XCTAssertEqual(PhotoGridMath.slideshowNextIndex(current: 2, count: 3), 0)
        var viewer = Centraid_Core_V1_RoomPhotoViewer()
        viewer.slideshow = true
        viewer.slideshowIntervalMs = 750
        viewer.count = 2
        let initial = PhotoGridMath.slideshowTaskID(viewer)
        viewer.index = 1
        XCTAssertNotEqual(initial, PhotoGridMath.slideshowTaskID(viewer))
        viewer.index = 0
        viewer.count = 3
        XCTAssertNotEqual(initial, PhotoGridMath.slideshowTaskID(viewer))
        viewer.count = 2
        viewer.slideshowIntervalMs = 0
        XCTAssertNotEqual(initial, PhotoGridMath.slideshowTaskID(viewer))
    }

    func testTheNewestRowIsTheFootWithTheZoomSwitchShownOrNot() {
        XCTAssertFalse(PhotoGridMath.away(foot: 800, viewport: 800, switchHeight: 0))
        XCTAssertFalse(PhotoGridMath.away(foot: 800, viewport: 746, switchHeight: 54))
        XCTAssertTrue(PhotoGridMath.away(foot: 900, viewport: 746, switchHeight: 54))
        XCTAssertTrue(PhotoGridMath.away(foot: nil, viewport: 800, switchHeight: 0))
    }

    @MainActor
    func testLiveSlideshowAdvancesTwiceAndCancelsWhenViewerLeaves() async {
        let clock = ManualPhotoSlideshowClock()
        let capture = PhotoPageEventCapture()
        let callbacks = RoomCallbacks(
            tap: { _ in },
            send: { _, _, _ in },
            change: { _, _, _ in },
            canvas: { event in
                guard case .photoPage(let page)? = event.kind else { return }
                let selector = event.selectorID
                let index = page.index
                Task { @MainActor in capture.record(selector: selector, page: index) }
            },
            photoPaths: nil,
            photoTilePaths: nil,
            videoSource: nil,
            documentFile: nil,
            photoScope: "slideshow-test"
        )
        let sleep: PhotoSlideshowSleep = { duration in
            XCTAssertEqual(duration, .milliseconds(750))
            try await clock.sleep()
        }
        let grid = slideshowGrid(enabled: true, index: 0)
        let window = UIWindow(frame: UIScreen.main.bounds)
        let host = UIHostingController(
            rootView: PhotoGridCanvasView(grid: grid, callbacks: callbacks, slideshowSleep: sleep)
        )
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.view.frame = window.bounds
        host.view.setNeedsLayout()
        host.view.layoutIfNeeded()
        defer {
            window.isHidden = true
            window.rootViewController = nil
        }

        await clock.waitUntilSleeping()
        clock.advance()
        await clock.waitUntilSleeping()
        await capture.waitForPages(1)
        XCTAssertEqual(capture.pages, [1])
        host.rootView = PhotoGridCanvasView(
            grid: slideshowGrid(enabled: true, index: 1),
            callbacks: callbacks,
            slideshowSleep: sleep
        )
        await clock.waitUntilCancelled(count: 1)
        await clock.waitUntilSleeping()
        clock.advance()
        await capture.waitForPages(2)
        XCTAssertEqual(capture.pages, [1, 0])
        XCTAssertEqual(capture.selectors, ["photos/viewer", "photos/viewer"])

        await clock.waitUntilSleeping()
        host.rootView = PhotoGridCanvasView(
            grid: slideshowGrid(enabled: false, index: 0),
            callbacks: callbacks,
            slideshowSleep: sleep
        )
        await clock.waitUntilCancelled(count: 2)
        XCTAssertEqual(clock.cancelledSleeps, 2)
        XCTAssertEqual(capture.pages, [1, 0])
    }

    func testPhotoPagesResolveOnlyUncachedReferences() {
        XCTAssertEqual(
            PhotoGridMath.unresolvedPhotoReferences(["photo:a", "photo:b"], resolved: ["photo:a"]),
            ["photo:b"]
        )
        XCTAssertEqual(
            PhotoGridMath.unresolvedPhotoReferences(["photo:b", "photo:a"], resolved: ["photo:a", "photo:b"]),
            []
        )
    }

    @MainActor
    func testPhotoContentPathsResolveOpaqueRefsAndRejectLateRoomReplies() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let image = folder.appendingPathComponent("preview.png")
        let imageData = try XCTUnwrap(
            Data(base64Encoded: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGD4DwABBAEAX+XDSwAAAABJRU5ErkJggg==")
        )
        XCTAssertNotNil(UIImage(data: imageData))
        try imageData.write(to: image)
        let extensionless = folder.appendingPathComponent(String(repeating: "a", count: 64))
        try imageData.write(to: extensionless)
        let loaded = await ImageCache.shared.image(at: extensionless.path)
        let cachedImage = try XCTUnwrap(loaded)
        XCTAssertEqual(cachedImage.cgImage?.width, 1)
        XCTAssertEqual(cachedImage.cgImage?.height, 1)

        XCTAssertTrue(RoomStore.isOpaquePhotoReference("photo:seeded-front"))
        XCTAssertTrue(RoomStore.isOpaquePhotoReference(String(repeating: "a", count: 64)))
        XCTAssertFalse(RoomStore.isOpaquePhotoReference("file://\(image.path)"))
        XCTAssertFalse(RoomStore.isOpaquePhotoReference("https://example.test/image.jpg"))
        XCTAssertFalse(RoomStore.isOpaquePhotoReference(""))

        let core = PhotoContentPathTestCore(path: image.path)
        let store = RoomStore(core: core)
        store.apply(photoRoom(instance: 41))
        let resolved = await store.photoContentPaths(
            ["photo:seeded-front", String(repeating: "a", count: 64), "file://\(image.path)"],
            instance: 41
        )
        XCTAssertEqual(resolved["photo:seeded-front"], PhotoContentLocation(path: image.path, assetIdentifier: nil))
        XCTAssertEqual(resolved[String(repeating: "a", count: 64)], PhotoContentLocation(path: image.path, assetIdentifier: nil))
        let request = await core.lastContentRequest()
        XCTAssertEqual(request?.refs.map(\.contentID), [String(repeating: "a", count: 64), "photo:seeded-front"])
        XCTAssertEqual(request?.refs.map(\.ownerType), ["photo", "photo"])
        XCTAssertEqual(request?.refs.map(\.ownerID), [String(repeating: "a", count: 64), "photo:seeded-front"])
        XCTAssertEqual(request?.refs.map(\.picture), [true, true])

        let libraryOnlyCore = PhotoContentPathTestCore(
            path: "",
            source: .osLibrary,
            osRef: "photo-library-id#r1700000000000"
        )
        let libraryOnlyStore = RoomStore(core: libraryOnlyCore)
        libraryOnlyStore.apply(photoRoom(instance: 45))
        let libraryOnly = await libraryOnlyStore.photoContentPaths(["photo:seeded-front"], instance: 45)
        XCTAssertEqual(libraryOnly["photo:seeded-front"], PhotoContentLocation(path: nil, assetIdentifier: "photo-library-id"))

        let keptCore = PhotoContentPathTestCore(
            path: "", source: .osLibrary, osRef: "photo-library-id#r1700000000000", keptPath: image.path
        )
        let keptStore = RoomStore(core: keptCore)
        keptStore.apply(photoRoom(instance: 46))
        let kept = await keptStore.photoContentPaths(["photo:seeded-front"], instance: 46)
        XCTAssertEqual(
            kept["photo:seeded-front"],
            PhotoContentLocation(path: image.path, assetIdentifier: "photo-library-id")
        )

        let keptMovie = await keptStore.photoVideoSource("photo:seeded-front", instance: 46)
        XCTAssertEqual(keptMovie?.videoMediaType, "video/mp4")
        XCTAssertEqual(keptMovie?.path, image.path)

        let delayedCore = PhotoContentPathTestCore(path: image.path, delayed: true)
        let delayedStore = RoomStore(core: delayedCore)
        delayedStore.apply(photoRoom(instance: 51))
        var requests = delayedCore.requests.makeAsyncIterator()
        let lookup = Task {
            await delayedStore.photoContentPaths(["photo:seeded-front"], instance: 51)
        }
        let pendingRequest = await requests.next()
        guard let pendingRequest, case .contentUrls(_) = pendingRequest.kind else {
            return XCTFail("photo resolution should use ContentUrls")
        }
        delayedStore.apply(photoRoom(instance: 52))
        await delayedCore.releaseContentRequest()
        let latePaths = await lookup.value
        XCTAssertTrue(latePaths.isEmpty)
    }

    @MainActor
    private func photoRoom(instance: UInt64) -> Centraid_Core_V1_RoomShown {
        var shown = Centraid_Core_V1_RoomShown()
        shown.tab = RustScreens.homeTab
        shown.instance = instance
        shown.depth = 1
        shown.transition = .replace
        shown.room.key = "photos"
        shown.room.state = .ready(.init())
        return shown
    }
}

@MainActor
private func slideshowGrid(enabled: Bool, index: UInt32) -> Centraid_Core_V1_RoomPhotoGrid {
    .with { grid in
        grid.viewer = .with { viewer in
            viewer.tileSelectorID = "photos/viewer"
            viewer.index = index
            viewer.count = 2
            viewer.slideshow = enabled
            viewer.slideshowIntervalMs = 750
        }
    }
}

@MainActor
private final class PhotoPageEventCapture {
    private(set) var pages: [UInt32] = []
    private(set) var selectors: [String] = []
    private var pageWaiters: [(Int, CheckedContinuation<Void, Never>)] = []

    func record(selector: String, page: UInt32) {
        pages.append(page)
        selectors.append(selector)
        let ready = pageWaiters.filter { pages.count >= $0.0 }
        pageWaiters.removeAll { pages.count >= $0.0 }
        ready.forEach { $0.1.resume() }
    }

    func waitForPages(_ count: Int) async {
        guard pages.count < count else { return }
        await withCheckedContinuation { pageWaiters.append((count, $0)) }
    }
}

@MainActor
private final class ManualPhotoSlideshowClock {
    private var sleepers: [CheckedContinuation<Void, any Error>] = []
    private var sleepingWaiters: [CheckedContinuation<Void, Never>] = []
    private var cancellationWaiters: [CheckedContinuation<Void, Never>] = []
    private(set) var cancelledSleeps = 0

    func sleep() async throws {
        try Task.checkCancellation()
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                sleepers.append(continuation)
                let waiting = sleepingWaiters
                sleepingWaiters.removeAll()
                waiting.forEach { $0.resume() }
            }
        } onCancel: {
            Task { @MainActor in
                guard !self.sleepers.isEmpty else { return }
                self.sleepers.removeFirst().resume(throwing: CancellationError())
                self.cancelledSleeps += 1
                let waiting = self.cancellationWaiters
                self.cancellationWaiters.removeAll()
                waiting.forEach { $0.resume() }
            }
        }
    }

    func advance() {
        guard !sleepers.isEmpty else { return }
        sleepers.removeFirst().resume()
    }

    func waitUntilSleeping() async {
        while sleepers.isEmpty {
            await withCheckedContinuation { sleepingWaiters.append($0) }
        }
    }

    func waitUntilCancelled(count: Int) async {
        while cancelledSleeps < count {
            await withCheckedContinuation { cancellationWaiters.append($0) }
        }
    }
}

private actor PhotoContentPathTestCore: ScreenCore {
    nonisolated let updates = AsyncStream<Centraid_Core_V1_ScreenUpdate> { $0.finish() }
    nonisolated let requests: AsyncStream<Centraid_Core_V1_Request>
    private nonisolated let requestSink: AsyncStream<Centraid_Core_V1_Request>.Continuation
    private let path: String
    private let delayed: Bool
    private let source: Centraid_Core_V1_ContentSource
    private let embeddable: Bool
    private let osRef: String
    private let keptPath: String?
    private var lastRequest: Centraid_Core_V1_ContentUrlRequest?
    private var pending: CheckedContinuation<Centraid_Core_V1_Response, Never>?

    init(
        path: String,
        delayed: Bool = false,
        source: Centraid_Core_V1_ContentSource = .store,
        osRef: String = "",
        keptPath: String? = nil,
        embeddable: Bool = true
    ) {
        self.path = path
        self.delayed = delayed
        self.source = source
        self.osRef = osRef
        self.keptPath = keptPath
        self.embeddable = embeddable
        let stream = AsyncStream<Centraid_Core_V1_Request>.makeStream()
        requests = stream.stream
        requestSink = stream.continuation
    }

    func call(_ request: Centraid_Core_V1_Request) async throws -> Centraid_Core_V1_Response {
        requestSink.yield(request)
        guard case .contentUrls(let ask)? = request.kind else { return Centraid_Core_V1_Response() }
        lastRequest = ask
        if delayed {
            return await withCheckedContinuation { pending = $0 }
        }
        return response(for: ask)
    }

    func call(
        _ request: Centraid_Core_V1_Request,
        lane: Core.Lane
    ) async throws -> Centraid_Core_V1_Response {
        try await call(request)
    }

    func lastContentRequest() -> Centraid_Core_V1_ContentUrlRequest? { lastRequest }

    func releaseContentRequest() {
        guard let pending, let lastRequest else { return }
        self.pending = nil
        pending.resume(returning: response(for: lastRequest))
    }

    private func response(for ask: Centraid_Core_V1_ContentUrlRequest) -> Centraid_Core_V1_Response {
        var answer = Centraid_Core_V1_ContentUrls()
        answer.urls = ask.refs.map { ref in
            var url = Centraid_Core_V1_ContentUrl()
            url.contentID = ref.contentID
            url.path = path
            url.osRef = osRef
            if let keptPath { url.keptPath = keptPath }
            url.mediaType = ref.picture ? "image/png" : "video/mp4"
            url.embeddable = embeddable
            url.source = source
            return url
        }
        var response = Centraid_Core_V1_Response()
        response.kind = .contentUrls(answer)
        return response
    }
}

@MainActor
final class PhotosLibraryTests: XCTestCase {
    func testSearchGridTracksTheVisibleDragTargetsOnlyDuringSelection() throws {
        func targets(_ view: UIView) -> [String] {
            if let tile = view as? PhotoPlaceView { return [tile.ref] }
            return view.subviews.flatMap { targets($0) }
        }
        let callbacks = RoomCallbacks(
            tap: { _ in }, send: { _, _, _ in }, change: { _, _, _ in }, canvas: { _ in },
            photoPaths: nil, photoTilePaths: nil, videoSource: nil, documentFile: nil, photoScope: ""
        )
        var search = grid(photos: 5)
        search.library = false
        search.inPage = true
        let ids = (0..<5).map { "photo-\($0)" }
        for (index, id) in ids.enumerated() {
            search.sections[0].tiles[index].thumb.ref = id
        }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        let host = UIHostingController(rootView: PhotoGridCanvasView(grid: search, callbacks: callbacks))
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer {
            window.isHidden = true
            window.rootViewController = nil
        }
        for selecting in [false, true, false] {
            search.selecting = selecting
            host.rootView = PhotoGridCanvasView(grid: search, callbacks: callbacks)
            host.view.setNeedsLayout()
            host.view.layoutIfNeeded()
            settle()
            XCTAssertEqual(targets(host.view).sorted(), selecting ? ids : [])
        }
    }

    func testCropStatusStaysInThePreviewAboveTheCaptionAndTools() throws {
        AccessibilityTree.turnOn()
        let shown = Centraid_Core_V1_RoomShown.with { shown in
            shown.instance = 1
            shown.room.kind = .editor
            shown.room.statusLine.sentence = "This photo is in Trash. Restore it from Trash to keep it."
            shown.room.statusLine.refused = true
            shown.room.ready.blocks = [
                .with {
                    $0.photoCrop.selectorID = "edit/crop"
                    $0.photoCrop.photo.alt = "Preview"
                    $0.photoCrop.hint = "Drag to move the crop"
                    $0.photoCrop.stage = .crop
                },
                .with {
                    $0.photoCrop.selectorID = "edit/straighten"
                    $0.photoCrop.slider.label = "Straighten"
                    $0.photoCrop.slider.least = -15
                    $0.photoCrop.slider.most = 15
                },
            ]
        }
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 375, height: 667))
        defer { window.isHidden = true }
        let host = UIHostingController(rootView: RoomView(shown: shown, store: RoomStore(core: PhotoContentPathTestCore(path: ""))))
        window.rootViewController = host
        window.isHidden = false
        window.layoutIfNeeded()
        settle()
        let preview = try XCTUnwrap(AccessibilityTree.element("edit/crop", in: host.view))
        let status = try XCTUnwrap(AccessibilityTree.first(in: host.view) {
            $0.accessibilityLabel == shown.room.statusLine.sentence
        })
        XCTAssertGreaterThan(status.accessibilityFrame.height, 0)
        XCTAssertGreaterThanOrEqual(status.accessibilityFrame.minY, preview.accessibilityFrame.minY)
        XCTAssertLessThan(status.accessibilityFrame.maxY, preview.accessibilityFrame.maxY)
    }

    func testWideImportedPhotoWithoutDimensionsFitsTheViewer() throws {
        AccessibilityTree.turnOn()
        let image = UIGraphicsImageRenderer(size: CGSize(width: 320, height: 110)).image { context in
            UIColor.yellow.setFill()
            context.fill(CGRect(x: 0, y: 0, width: 320, height: 110))
        }
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        try XCTUnwrap(image.pngData()).write(to: file)
        var photoGrid = grid(photos: 1)
        photoGrid.viewer.current.thumb.ref = file.path
        photoGrid.viewer.current.aspectMilli = 0
        photoGrid.viewer.count = 1
        let callbacks = RoomCallbacks(
            tap: { _ in }, send: { _, _, _ in }, change: { _, _, _ in }, canvas: { _ in },
            photoPaths: nil, photoTilePaths: nil, videoSource: nil, documentFile: nil, photoScope: ""
        )
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 800))
        defer { window.isHidden = true }
        let host = UIHostingController(rootView: PhotoGridCanvasView(grid: photoGrid, callbacks: callbacks))
        window.rootViewController = host
        window.isHidden = false
        window.layoutIfNeeded()
        settle()
        let media = try XCTUnwrap(AccessibilityTree.element("viewer/media", in: host.view))
        XCTAssertGreaterThan(media.accessibilityFrame.width, 0)
        XCTAssertLessThanOrEqual(media.accessibilityFrame.width, window.bounds.width + 1)
    }

    func testTheBarIsOverPhotographsOnlyWhileSomeAreUnderIt() throws {
        for (photos, expected) in [(4, false), (120, true)] {
            let state = PhotoScrollState()
            let (window, scroll) = try library(photos: photos, state: state)
            defer { window.isHidden = true }
            XCTAssertEqual(state.underBar, expected, "\(photos) photos")
            guard photos > 4 else { continue }
            scroll.contentOffset.y = -scroll.adjustedContentInset.top
            settle()
            XCTAssertFalse(state.underBar, "at the oldest photo")
            scroll.contentOffset.y += 20
            settle()
            XCTAssertTrue(state.underBar)
        }
    }

    func testTheHeaderIsDarkOnlyOverPhotosThatFillThePage() {
        XCTAssertEqual(PhotoHeaderGround.over(.all), .photos)
        XCTAssertEqual(PhotoHeaderGround.over(nil), .photos)
        XCTAssertEqual(PhotoHeaderGround.over(.months), .page)
        XCTAssertEqual(PhotoHeaderGround.over(.years), .page)
    }

    private func settle() {
        for _ in 0..<10 { RunLoop.main.run(until: Date().addingTimeInterval(0.02)) }
    }

    func testTheNewestRowStandsAboveTheBandWhenOpenedAndAfterScrolling() throws {
        let shown = Centraid_Core_V1_RoomShown.with { shown in
            shown.instance = 1
            shown.room.key = "photos"
            shown.room.kind = .appPlace
            shown.room.header.title = "Photos"
            shown.room.header.subtitle = "120 photos"
            shown.room.state = .ready(.with { $0.blocks = [.with { $0.photoGrid = grid(photos: 120) }] })
            shown.room.band.tabs = [.with { $0.label = "Library"; $0.selectorID = "band/library"; $0.selected = true }]
        }
        let (window, scroll) = try host(NavigationStack {
            RoomView(shown: shown, store: RoomStore(core: PhotoContentPathTestCore(path: "")))
        })
        defer { window.isHidden = true }
        func foot() -> CGFloat {
            window.convert(CGPoint(x: 0, y: scroll.contentSize.height), from: scroll).y
        }
        let band = scroll.adjustedContentInset.bottom
        XCTAssertGreaterThan(band, 40)
        XCTAssertEqual(foot(), window.bounds.height - band, accuracy: 1, "when it opens")
        scroll.contentOffset.y -= 600
        settle()
        scroll.contentOffset.y = scroll.contentSize.height + scroll.adjustedContentInset.bottom - scroll.bounds.height
        settle()
        XCTAssertEqual(foot(), window.bounds.height - band, accuracy: 1, "after scrolling away and back")
    }

    func testAOnePhotoFilterAndAnEmptyPageDoNotReplaceTheLibraryPosition() throws {
        let store = RoomStore(core: PhotoContentPathTestCore(path: ""))
        let place = PagePlace(places: PagePlaces(), page: 1)
        func screen(photos: Int) -> some View {
            let shown = Centraid_Core_V1_RoomShown.with { shown in
                shown.instance = 1
                shown.room.key = "photos"
                shown.room.kind = .appPlace
                shown.room.header.title = "Photos"
                if photos < 120 { shown.room.header.filter.chip = .init() }
                shown.room.state = .ready(.with { ready in
                    if photos > 0 {
                        ready.blocks = [.with { $0.photoGrid = grid(photos: photos) }]
                    }
                })
            }
            return NavigationStack {
                RoomView(shown: shown, store: store)
                    .environment(\.pagePlace, place)
            }
        }
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 800))
        let host = UIHostingController(rootView: screen(photos: 120))
        window.rootViewController = host
        window.isHidden = false
        defer { window.isHidden = true }
        func list(_ view: UIView) -> UIScrollView? {
            (view as? UIScrollView) ?? view.subviews.lazy.compactMap(list).first
        }
        window.layoutIfNeeded()
        settle()
        let scroll = try XCTUnwrap(list(host.view))
        scroll.contentOffset.y = 1_200
        settle()
        for count in [1, 0] {
            host.rootView = screen(photos: count)
            settle()
            host.rootView = screen(photos: 120)
            settle()
            let restored = try XCTUnwrap(list(host.view))
            XCTAssertEqual(restored.contentOffset.y, 1_200, accuracy: 1)
        }
    }

    private func grid(photos: Int) -> Centraid_Core_V1_RoomPhotoGrid {
        .with { grid in
            grid.library = true
            grid.zoom = .all
            grid.sections = [.with { section in
                section.tiles = (0..<photos).map { index in .with { $0.selectorID = "tile/\(index)" } }
            }]
        }
    }

    private func library(photos: Int, state: PhotoScrollState) throws -> (UIWindow, UIScrollView) {
        let callbacks = RoomCallbacks(
            tap: { _ in }, send: { _, _, _ in }, change: { _, _, _ in }, canvas: { _ in },
            photoPaths: nil, photoTilePaths: nil, videoSource: nil, documentFile: nil, photoScope: ""
        )
        return try host(
            PhotoGridCanvasView(grid: grid(photos: photos), callbacks: callbacks)
                .environment(\.photoScroll, state)
        )
    }

    private func host(_ view: some View) throws -> (UIWindow, UIScrollView) {
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 800))
        let host = UIHostingController(rootView: view)
        window.rootViewController = host
        window.isHidden = false
        window.layoutIfNeeded()
        settle()
        func find(_ view: UIView) -> UIScrollView? {
            (view as? UIScrollView) ?? view.subviews.lazy.compactMap(find).first
        }
        return (window, try XCTUnwrap(find(host.view)))
    }
}
