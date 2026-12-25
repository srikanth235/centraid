import Photos
import XCTest
@testable import CentraidApp

final class PhotoAssetLookupTests: XCTestCase {
    @MainActor func testWarmReadDoesNotFetchAndPostDecodeRefreshSeesAnEdit() async {
        let source = TestPhotoAssets()
        let lookup = PhotoAssetLookup(fetch: source.fetch)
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
        let lookup = PhotoAssetLookup(fetch: source.fetch)
        _ = await lookup.asset("first", access: .authorized)
        for access: PHAuthorizationStatus in [.denied, .restricted, .notDetermined] {
            let denied = await lookup.asset("first", access: access)
            XCTAssertNil(denied)
        }
        XCTAssertEqual(source.calls.count, 1)
        let allowed = await lookup.asset("first", access: .limited)
        XCTAssertTrue(allowed === source.current)
        source.current = nil
        let removed = await lookup.asset("first", access: .limited)
        let missing = await lookup.asset("first", access: .authorized)
        XCTAssertNil(removed)
        XCTAssertNil(missing)
        XCTAssertEqual(source.calls.count, 4)
    }

    @MainActor func testViewportRequestsDeduplicateWithinBoundedBatches() async {
        let source = TestPhotoAssets(holdFirst: true)
        let lookup = PhotoAssetLookup(fetch: source.fetch)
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
        let lookup = PhotoAssetLookup(fetch: source.fetch)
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
        let lookup = PhotoAssetLookup(fetch: source.fetch)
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
