import XCTest
@testable import CentraidApp

final class PhotoGridReferenceTests: XCTestCase {
    private func grid(_ refs: [String], coming: Set<String> = []) -> Centraid_Core_V1_RoomPhotoGrid {
        .with { grid in
            grid.sections = [.with { section in
                section.tiles = refs.map { ref in
                    .with { tile in
                        tile.thumb.ref = ref
                        tile.originalComing = coming.contains(ref)
                    }
                }
            }]
        }
    }

    func testKeysIgnoreSelectionButDistinguishPathsAndPlaceholderChanges() {
        var source = grid(["a|b", "c"])
        let key = PhotoGridReferences(grid: source, scope: "one")
        source.selecting = true
        source.sections[0].tiles[0].selected = true
        XCTAssertEqual(PhotoGridReferences(grid: source, scope: "one"), key)
        XCTAssertNotEqual(PhotoGridReferences(grid: grid(["a", "b|c"]), scope: "one"), key)
        source.sections[0].tiles[0].originalComing = true
        XCTAssertNotEqual(PhotoGridReferences(grid: source, scope: "one"), key)
    }

    func testOnlyStableOverlappingLocationsAreReusedWithinAScope() {
        let old = PhotoGridReferences(grid: grid(["a", "b", "c", "d"], coming: ["b"]), scope: "one")
        let next = grid(["a", "b", "c", "e"], coming: ["c"])
        let locations = Dictionary(uniqueKeysWithValues: old.ids.map {
            ($0, PhotoContentLocation(path: nil, assetIdentifier: $0))
        })
        let same = PhotoGridReferences(grid: next, scope: "one")
        XCTAssertEqual(same.reusablePaths(locations, from: old), ["a": PhotoContentLocation(path: nil, assetIdentifier: "a")])
        let different = PhotoGridReferences(grid: next, scope: "two")
        XCTAssertTrue(different.reusablePaths(locations, from: old).isEmpty)
        var viewer = Centraid_Core_V1_RoomPhotoGrid()
        viewer.viewer.current.thumb.ref = "b"
        viewer.viewer.originalNote = "Downloading"
        let full = PhotoGridReferences(grid: viewer, scope: "one")
        XCTAssertTrue(full.reusablePaths(locations, from: old).isEmpty)
    }

    @MainActor
    func testViewerOriginalAndGridThumbnailResolveSeparatelyEvenWithTheSameScope() {
        let tiles = PhotoGridReferences(grid: grid(["a"]), scope: "same")
        var viewer = Centraid_Core_V1_RoomPhotoGrid()
        viewer.viewer.current.thumb.ref = "a"
        let full = PhotoGridReferences(grid: viewer, scope: "same")
        let thumbnail = PhotoContentLocation(path: "/thumb", assetIdentifier: nil)
        let original = PhotoContentLocation(path: "/original", assetIdentifier: nil)
        XCTAssertTrue(full.reusablePaths(["a": thumbnail], from: tiles).isEmpty)
        XCTAssertTrue(tiles.reusablePaths(["a": original], from: full).isEmpty)
        XCTAssertEqual(full.reusablePaths(["a": original], from: full), ["a": original])
    }

    @MainActor
    func testUUIDsAndFilesUseSeparatePaths() throws {
        let id = UUID().uuidString
        XCTAssertTrue(RoomStore.isOpaquePhotoReference(id))
        XCTAssertNil(PhotoGridCanvasView.localFilePath(id))
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(id)
        try Data([1]).write(to: file)
        defer { try? FileManager.default.removeItem(at: file) }
        XCTAssertEqual(PhotoGridCanvasView.localFilePath(file.absoluteString), file.path)
        XCTAssertEqual(PhotoGridCanvasView.localFilePath(file.path), file.path)
        let refs = [file.path, "https://example.com/1", id, "content:1", file.absoluteString, "ph:1", id]
        XCTAssertEqual(PhotoGridMath.unresolvedPhotoReferences(refs, resolved: []), [id])
        XCTAssertTrue(PhotoGridMath.unresolvedPhotoReferences(refs, resolved: [id]).isEmpty)
    }

    @MainActor
    func testVisibleBatchPublishesBeforeOffscreenResolutionAndSkipsCachedIDs() async {
        let ids = (0..<200).map { _ in UUID().uuidString }
        let key = PhotoGridReferences(grid: grid(ids), scope: "one")
        var reads = [[String]]()
        var published = Set<String>()
        await key.load(resolved: [ids[1]], startingAt: 120, resolve: { batch in
            XCTAssertEqual(published, Set(reads.joined()))
            reads.append(batch)
            return Dictionary(uniqueKeysWithValues: batch.map {
                ($0, PhotoContentLocation(path: nil, assetIdentifier: $0))
            })
        }, publish: { published.formUnion($0.keys) })
        XCTAssertEqual(reads.map(\.count), [100, 99])
        XCTAssertEqual(reads.first, Array(ids.suffix(100)))
        XCTAssertEqual(published, Set(ids).subtracting([ids[1]]))
    }

    @MainActor
    func testCancelledBatchCannotPublishOrStartTheNextRead() async {
        let key = PhotoGridReferences(grid: grid((0..<101).map { _ in UUID().uuidString }), scope: "one")
        let reads = await Task { @MainActor in
            var count = 0
            await key.load(resolved: [], startingAt: 0, resolve: { batch in
                count += 1
                withUnsafeCurrentTask { $0?.cancel() }
                return [batch[0]: PhotoContentLocation(path: nil, assetIdentifier: batch[0])]
            }, publish: { _ in XCTFail("Cancelled paths reached the grid") })
            return count
        }.value
        XCTAssertEqual(reads, 1)
    }
}
