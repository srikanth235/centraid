import Photos
import XCTest
@testable import CentraidApp

final class PhotoAssetLookupTests: XCTestCase {
    func testCancelledStartupRejectsALateContinuationAndPhotoKitID() async {
        let request = PhotoImageRequest()
        request.cancel()
        XCTAssertFalse(request.pending)
        let image = await withCheckedContinuation { request.install($0) }
        XCTAssertNil(image)

        let cancelled = AsyncStream.makeStream(of: PHImageRequestID.self)
        request.setRequestID(42) { id in cancelled.continuation.yield(id) }
        request.cancel()
        cancelled.continuation.finish()
        var ids: [PHImageRequestID] = []
        for await id in cancelled.stream { ids.append(id) }
        XCTAssertEqual(ids, [42])
    }

    func testOrdinaryPhotosNeedOnlyOneSnapshot() {
        let photo = TestPhotoAssets.Asset()
        var calls = 0
        let result = PhotoAssetLookup<TestPhotoAssets.Asset>.snapshots(for: ["photo"], isBurst: { _ in false }) { ids, options in
            calls += 1
            XCTAssertEqual(ids, ["photo"])
            XCTAssertEqual(options?.includeAllBurstAssets, true)
            XCTAssertEqual(options?.includeHiddenAssets, false)
            return ["photo": photo]
        }
        XCTAssertEqual(calls, 1)
        XCTAssertTrue(result["photo"] === photo)
    }

    func testBurstVisibilityAndMissingIdentifiersFollowTheDefaultPhotoKitFetch() {
        let photo = TestPhotoAssets.Asset()
        let frame = TestPhotoAssets.Asset()
        let representative = TestPhotoAssets.Asset()
        let recovered = TestPhotoAssets.Asset()
        let ids = ["photo", "frame", "cover", "missing", "deleted"]
        var calls = [[String]]()
        let result = PhotoAssetLookup<TestPhotoAssets.Asset>.snapshots(for: ids, isBurst: { $0 !== photo }) { requested, options in
            calls.append(requested)
            if options?.includeAllBurstAssets == true {
                return ["photo": photo, "frame": frame, "cover": frame]
            }
            XCTAssertNil(options)
            return ["cover": representative, "missing": recovered]
        }
        XCTAssertEqual(calls, [ids, ["frame", "cover", "missing", "deleted"]])
        XCTAssertTrue(result["photo"] === photo)
        XCTAssertNil(result["frame"])
        XCTAssertTrue(result["cover"] === representative)
        XCTAssertTrue(result["missing"] === recovered)
        XCTAssertNil(result["deleted"])
    }

    @MainActor func testWarmReadDoesNotFetchAndPostDecodeRefreshSeesAnEdit() async {
        let source = TestPhotoAssets()
        let lookup = source.lookup()
        let initial = await lookup.asset("first", access: .authorized)
        let warm = await lookup.asset("first", access: .authorized)
        XCTAssertTrue(initial === source.current)
        XCTAssertTrue(warm === initial)
        XCTAssertEqual(source.calls, [["first"]])

        source.current = TestPhotoAssets.Asset()
        let refreshed = await lookup.asset("first", access: .authorized, refresh: true)
        let updated = await lookup.asset("first", access: .authorized)
        XCTAssertTrue(refreshed === source.current)
        XCTAssertTrue(updated === refreshed)
        XCTAssertFalse(updated === initial)
        XCTAssertEqual(source.calls, [["first"], ["first"]])
    }

    @MainActor func testLimitedAccessRevalidatesEachSelectionAndDeniedAccessNeverHits() async {
        let source = TestPhotoAssets()
        let lookup = source.lookup()
        _ = await lookup.asset("first", access: .authorized)
        for access: PHAuthorizationStatus in [.denied, .restricted, .notDetermined] {
            let denied = await lookup.asset("first", access: access)
            XCTAssertNil(denied)
        }
        XCTAssertEqual(source.calls.count, 1)
        source.access = .limited
        let allowed = await lookup.asset("first", access: .limited)
        XCTAssertTrue(allowed === source.current)
        source.current = nil
        let removed = await lookup.asset("first", access: .limited)
        source.access = .authorized
        let missing = await lookup.asset("first", access: .authorized)
        XCTAssertNil(removed)
        XCTAssertNil(missing)
        XCTAssertEqual(source.calls.count, 4)
    }

    @MainActor func testPermissionChangesDuringRefreshDiscardTheReplyBeforeCaching() async {
        for change: PHAuthorizationStatus in [.limited, .denied, .restricted, .notDetermined] {
            let source = TestPhotoAssets(holdFirst: true)
            let lookup = source.lookup()
            let pending = Task { await lookup.asset("first", access: .authorized, refresh: true) }
            await source.waitForRead()
            source.access = change
            source.resume()
            let revoked = await pending.value
            XCTAssertNil(revoked)
            let stale = await lookup.asset("first", access: .authorized)
            XCTAssertNil(stale)
            XCTAssertEqual(source.calls.count, 1)

            source.current = TestPhotoAssets.Asset()
            source.access = .authorized
            let restored = await lookup.asset("first", access: .authorized)
            XCTAssertTrue(restored === source.current)
            XCTAssertEqual(source.calls.count, 2)
        }
    }

    @MainActor func testAWorkingSetLargerThanTheCacheRequiresFreshReads() async {
        let source = TestPhotoAssets()
        let lookup = source.lookup()
        for index in 0..<512 {
            source.current = TestPhotoAssets.Asset()
            let asset = await lookup.asset("item-\(index)", access: .authorized)
            XCTAssertTrue(asset === source.current)
        }
        let before = source.calls.count
        for index in 0..<512 {
            _ = await lookup.asset("item-\(index)", access: .authorized)
        }
        // NSCache chooses the eviction order and may evict early under pressure.
        XCTAssertGreaterThan(source.calls.count, before)
        lookup.clear()
        source.current = nil
        let cleared = await lookup.asset("item-511", access: .authorized)
        XCTAssertNil(cleared)
    }

    @MainActor func testClearAndCancellationDrainAThousandPendingRequests() async {
        let source = TestPhotoAssets(holdFirst: true)
        let lookup = source.lookup()
        let first = Task { await lookup.asset("first", access: .authorized) }
        await source.waitForRead()
        let arrivals = AsyncStream.makeStream(of: Void.self)
        let requests = (0..<1_024).map { index in
            Task {
                arrivals.continuation.yield(())
                return await lookup.asset("item-\(index % 128)", access: .authorized)
            }
        }
        var waiting = arrivals.stream.makeAsyncIterator()
        for _ in requests { _ = await waiting.next() }
        for index in requests.indices where index.isMultiple(of: 2) { requests[index].cancel() }
        lookup.clear()
        for request in requests + [first] {
            let value = await request.value
            XCTAssertNil(value)
        }
        source.current = TestPhotoAssets.Asset()
        source.resume()
        let fresh = await lookup.asset("first", access: .authorized)
        XCTAssertTrue(fresh === source.current)
        XCTAssertEqual(source.calls, [["first"], ["first"]])
    }

    @MainActor func testViewportRequestsDeduplicateWithinBoundedBatches() async {
        let source = TestPhotoAssets(holdFirst: true)
        let lookup = source.lookup()
        let first = Task { await lookup.asset("start", access: .authorized) }
        await source.waitForRead()
        let arrivals = AsyncStream.makeStream(of: Void.self)
        let tasks = (0..<130).map { index in
            Task {
                arrivals.continuation.yield(())
                return await lookup.asset("item-\(index / 2)", access: .authorized)
            }
        }
        var waiting = arrivals.stream.makeAsyncIterator()
        for _ in tasks { _ = await waiting.next() }
        source.resume()
        _ = await first.value
        for task in tasks {
            let asset = await task.value
            XCTAssertTrue(asset === source.current)
        }
        let batches = source.calls.dropFirst()
        XCTAssertTrue(batches.allSatisfy { $0.count <= 64 && Set($0).count == $0.count })
        XCTAssertEqual(Set(batches.joined()).count, 65)
        XCTAssertLessThanOrEqual(batches.count, 3)
    }

    @MainActor func testClearDropsLateRepliesAndPreviouslyCachedRecords() async {
        let source = TestPhotoAssets(holdFirst: true)
        let lookup = source.lookup()
        let old = Task { await lookup.asset("first", access: .authorized) }
        await source.waitForRead()
        lookup.clear()
        source.current = TestPhotoAssets.Asset()
        source.resume()
        let stale = await old.value
        let current = await lookup.asset("first", access: .authorized)
        XCTAssertNil(stale)
        XCTAssertTrue(current === source.current)

        lookup.clear()
        source.current = nil
        let gone = await lookup.asset("first", access: .authorized)
        XCTAssertNil(gone)
        XCTAssertEqual(source.calls.count, 3)
    }

    @MainActor func testCancelledReadFinishesWithoutWaitingForTheProvider() async {
        let source = TestPhotoAssets(holdFirst: true)
        let lookup = source.lookup()
        let task = Task { await lookup.asset("first", access: .authorized) }
        await source.waitForRead()
        task.cancel()
        let cancelled = await task.value
        XCTAssertNil(cancelled)
        source.current = nil
        source.resume()
        let next = await lookup.asset("first", access: .authorized)
        XCTAssertNil(next)
        XCTAssertEqual(source.calls.count, 2)
    }
}

@MainActor
private final class TestPhotoAssets {
    final class Asset: Sendable {}

    private let started = AsyncStream.makeStream(of: Void.self)
    private let holdFirst: Bool
    private var suspended: CheckedContinuation<Void, Never>?
    private(set) var calls: [[String]] = []
    var current: Asset? = Asset()
    var access: PHAuthorizationStatus = .authorized

    func lookup() -> PhotoAssetLookup<Asset> {
        PhotoAssetLookup(currentAccess: { self.access }, fetch: fetch)
    }

    init(holdFirst: Bool = false) {
        self.holdFirst = holdFirst
    }

    func fetch(_ ids: [String]) async -> [String: Asset] {
        calls.append(ids)
        let result = Dictionary(uniqueKeysWithValues: ids.map { ($0, current) }).compactMapValues { $0 }
        if holdFirst, calls.count == 1 {
            await withCheckedContinuation { reply in
                suspended = reply
                started.continuation.yield(())
            }
        }
        return result
    }

    func waitForRead() async {
        var reads = started.stream.makeAsyncIterator()
        _ = await reads.next()
    }

    func resume() {
        suspended?.resume()
        suspended = nil
    }
}
