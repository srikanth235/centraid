import Foundation
import XCTest
@testable import CentraidApp

@MainActor
final class StageCursorTests: XCTestCase {
    private let mib: UInt64 = 1024 * 1024

    func testUnexpectedChunkRepliesCloseTheReaderBeforeAnotherRead() async {
        for answer in [CursorTestCore.ChunkAnswer.empty, .aborted] {
            let source = CursorSource(id: "unexpected", size: mib)
            await source.core.setChunkAnswer(answer)
            guard let cursor = await source.open() else { XCTFail("cursor"); return }
            let step = await cursor.advance(quantumBytes: 4 * mib)
            if case .refused = step {} else { XCTFail("unexpected acknowledgement") }
            XCTAssertEqual(source.bytesRead, UInt64(StageCursor.sliceBytes))
            XCTAssertEqual(source.closes, 1)
            let counts = await source.core.counts()
            XCTAssertEqual(counts.ends, 0)
            XCTAssertEqual(counts.aborts, 1)
        }
    }

    func testInvalidLaneOrQuantumDoesNotOpenOrReadTheProvider() async {
        let cursors = LibraryCursors()
        let source = CursorSource(id: "invalid", size: mib)
        let cases: [(UInt32, UInt64)] = [(UInt32.max, 4 * mib), (3, 4 * mib), (1, 0), (1, 4 * mib - 1)]
        for (lane, quantum) in cases {
            let step = await cursors.advance(lane: lane,
                key: .init(owner: "vault", source: source.id, version: "v1", role: "original"),
                quantumBytes: quantum, open: { await source.open() })
            if case .refused = step {} else { XCTFail("invalid schedule must be refused") }
        }
        XCTAssertEqual(source.opens, 0)
        XCTAssertEqual(source.bytesRead, 0)
    }

    func testPriorityLaneZeroPausesAndResumesTheSameReaderAtFourMiB() async {
        let cursors = LibraryCursors()
        let source = CursorSource(id: "priority-document", size: 5 * mib)
        let key = LibraryCursors.Key(owner: "vault", source: source.id, version: "v1", role: "original")
        let paused = await cursors.advance(lane: 0, key: key, quantumBytes: 4 * mib, open: { await source.open() })
        if case .paused(let bytes) = paused { XCTAssertEqual(bytes, 4 * mib) }
        else { XCTFail("priority work must yield at its quantum") }
        XCTAssertEqual(source.bytesRead, 4 * mib)
        let before = await source.core.counts()
        XCTAssertEqual(before.ends, 0)
        let finished = await cursors.advance(lane: 0, key: key, quantumBytes: 4 * mib, open: { await source.open() })
        if case .finished = finished {} else { XCTFail("the same priority reader finishes") }
        let after = await source.core.counts()
        XCTAssertEqual(source.opens, 1)
        XCTAssertEqual(source.bytesRead, source.size)
        XCTAssertEqual(after.ends, 1)
        XCTAssertEqual(after.aborts, 0)
        XCTAssertEqual(cursors.retainedCount, 0)
    }

    func testRustCancelledSessionsAreReleasedBeforeCapacityAdmissionWithoutReadingTheirSuffix() async {
        for cancelled in [Set([0]), Set([0, 1, 2])] {
            let cursors = LibraryCursors()
            let sources = (0...2).map { CursorSource(id: "prior-\($0)", size: 12 * mib) }
            for source in sources {
                _ = await cursors.advance(lane: 1,
                    key: .init(owner: "vault", source: source.id, version: "v1", role: "original"),
                    quantumBytes: 4 * mib, open: { await source.open() })
            }
            var beforeProbes = 0
            for source in sources {
                let counts = await source.core.counts()
                beforeProbes += counts.pauses
            }
            for index in cancelled { await sources[index].core.cancelStage() }
            let replacement = CursorSource(id: "new-after-cancel", size: mib)
            let result = await cursors.advance(lane: 0,
                key: .init(owner: "vault", source: replacement.id, version: "v1", role: "original"),
                quantumBytes: 4 * mib, open: { await replacement.open() })
            if case .finished = result {} else { XCTFail("cancelled sessions must not keep the pool full") }
            XCTAssertEqual(replacement.opens, 1)
            XCTAssertEqual(replacement.bytesRead, mib)
            var afterProbes = 0
            for (index, source) in sources.enumerated() {
                let counts = await source.core.counts()
                afterProbes += counts.pauses
                XCTAssertEqual(source.opens, 1)
                XCTAssertEqual(source.bytesRead, 4 * mib)
                XCTAssertEqual(counts.aborts, cancelled.contains(index) ? 1 : 0)
                XCTAssertEqual(source.closes, cancelled.contains(index) ? 1 : 0)
            }
            XCTAssertEqual(afterProbes - beforeProbes, 3)
            XCTAssertEqual(cursors.retainedCount, 3 - cancelled.count)
            await cursors.close()
        }
    }

    func testTwoReadersPauseAndResumeWithoutReopeningOrReplayingBytes() async {
        let cursors = LibraryCursors()
        let newest = CursorSource(id: "new", size: 68 * mib + 17, unknownSize: true)
        let oldest = CursorSource(id: "old", size: 20 * mib + 3)
        var order: [String] = []
        func advance(_ lane: UInt32, _ source: CursorSource, _ quantum: UInt64) async -> StageCursor.Step {
            let step = await cursors.advance(lane: lane,
                key: .init(owner: "vault", source: source.id, version: "v1", role: "original"),
                quantumBytes: quantum, open: { await source.open() })
            switch step {
            case .paused: order.append("\(source.id):paused")
            case .finished: order.append("\(source.id):finished")
            case .refused: XCTFail("the reader was refused")
            }
            return step
        }

        if case .paused(let bytes) = await advance(1, newest, 64 * mib) { XCTAssertEqual(bytes, 64 * mib) }
        else { XCTFail("newest must yield before EOF") }
        XCTAssertEqual(newest.bytesRead, 64 * mib)
        let newestPaused = await newest.core.counts()
        XCTAssertEqual(newestPaused.ends, 0)
        if case .paused(let bytes) = await advance(2, oldest, 16 * mib) { XCTAssertEqual(bytes, 16 * mib) }
        else { XCTFail("oldest must yield before EOF") }
        XCTAssertEqual(cursors.retainedCount, 2)
        XCTAssertEqual(oldest.bytesRead, 16 * mib)
        if case .finished = await advance(1, newest, 64 * mib) {} else { XCTFail("newest finishes") }
        XCTAssertEqual(cursors.retainedCount, 1)
        if case .finished = await advance(2, oldest, 16 * mib) {} else { XCTFail("oldest finishes") }
        XCTAssertEqual(cursors.retainedCount, 0)
        XCTAssertEqual(order, ["new:paused", "old:paused", "new:finished", "old:finished"])
        for source in [newest, oldest] {
            let counts = await source.core.counts()
            XCTAssertEqual(source.opens, 1)
            XCTAssertEqual(source.bytesRead, source.size)
            XCTAssertEqual(source.closes, 1)
            XCTAssertEqual(counts.begins, 1)
            XCTAssertEqual(counts.ends, 1)
            XCTAssertEqual(counts.aborts, 0)
            XCTAssertEqual(counts.bytes, source.size)
            XCTAssertLessThanOrEqual(source.maxRead, StageCursor.sliceBytes)
        }
        XCTAssertEqual(newest.yields, [64 * mib])
        XCTAssertEqual(oldest.yields, [16 * mib])
    }

    func testClosingAPausedReaderAbortsWithoutReadingItsSuffix() async {
        let cursors = LibraryCursors()
        let source = CursorSource(id: "paused", size: 20 * mib)
        _ = await cursors.advance(lane: 1,
            key: .init(owner: "vault", source: "paused", version: "v1", role: "original"),
            quantumBytes: 4 * mib, open: { await source.open() })
        await cursors.close()
        let counts = await source.core.counts()
        XCTAssertEqual(source.bytesRead, 4 * mib)
        XCTAssertEqual(source.opens, 1)
        XCTAssertEqual(source.closes, 1)
        XCTAssertEqual(counts.aborts, 1)
        XCTAssertEqual(counts.ends, 0)
        XCTAssertEqual(cursors.retainedCount, 0)
    }

    func testPhotoKitCursorKeepsItsSequentialRequestAcrossQuanta() async {
        let cursors = LibraryCursors()
        let stream = LibraryStream()
        let size: UInt64 = 9 * mib + 17
        let core = CursorTestCore(id: "photokit", size: size)
        let producer = Task.detached {
            stream.deliver(Data(repeating: 37, count: Int(size)))
            stream.finish(nil)
        }
        var opens = 0
        func advance() async -> StageCursor.Step {
            await cursors.advance(lane: 1,
                key: .init(owner: "vault", source: "photokit", version: "v1", role: "original"),
                quantumBytes: 4 * mib) {
                    opens += 1
                    _ = await stream.first()
                    return await StageCursor.open(core: core, begin: StageDoor.Begin(mediaType: "video/quicktime"),
                        read: { max in try await stream.read(max: max) }, closeSource: { stream.close() },
                        yieldStage: { stagingID in await StageDoor.pause(core, owner: "", stagingID: stagingID) })
                }
        }
        if case .paused(let bytes) = await advance() { XCTAssertEqual(bytes, 4 * mib) }
        else { XCTFail("first quantum pauses") }
        if case .paused(let bytes) = await advance() { XCTAssertEqual(bytes, 4 * mib) }
        else { XCTFail("second quantum pauses") }
        if case .finished = await advance() {} else { XCTFail("the same provider reaches EOF") }
        await producer.value
        let counts = await core.counts()
        XCTAssertEqual(opens, 1)
        XCTAssertEqual(counts.bytes, size)
        XCTAssertEqual(counts.begins, 1)
        XCTAssertEqual(counts.ends, 1)
        XCTAssertEqual(counts.aborts, 0)
        XCTAssertLessThanOrEqual(stream.peakQueuedBytes, 512 * 1024)
    }

    func testNewSmallPhotoFinishesBeforeTheSameVideoReaderMovesToTheOldestLane() async {
        let cursors = LibraryCursors()
        let video = CursorSource(id: "video", size: 20 * mib)
        let photo = CursorSource(id: "new-photo", size: mib)
        let videoKey = LibraryCursors.Key(owner: "vault", source: video.id, version: "v1", role: "original")
        _ = await cursors.advance(lane: 1, key: videoKey, quantumBytes: 4 * mib, open: { await video.open() })
        let small = await cursors.advance(lane: 1,
            key: .init(owner: "vault", source: photo.id, version: "v1", role: "original"),
            quantumBytes: 4 * mib, open: { await photo.open() })
        if case .finished = small {} else { XCTFail("new photo finishes first") }
        XCTAssertEqual(video.bytesRead, 4 * mib)
        XCTAssertEqual(photo.bytesRead, mib)
        let resumed = await cursors.advance(lane: 2, key: videoKey, quantumBytes: 64 * mib, open: { await video.open() })
        if case .finished = resumed {} else { XCTFail("the existing video reader finishes") }
        let counts = await video.core.counts()
        XCTAssertEqual(video.opens, 1)
        XCTAssertEqual(video.bytesRead, video.size)
        XCTAssertEqual(counts.aborts, 0)
        XCTAssertEqual(cursors.retainedCount, 0)
    }

    func testThirdSmallReaderPreemptsTwoPausedVideosWithoutOpeningAFourth() async {
        let cursors = LibraryCursors()
        let first = CursorSource(id: "first", size: 12 * mib)
        let second = CursorSource(id: "second", size: 12 * mib)
        let small = CursorSource(id: "small", size: mib, unknownSize: true)
        let transient = CursorSource(id: "transient", size: 5 * mib, unknownSize: true)
        let fourth = CursorSource(id: "fourth", size: mib)
        var peak = 0
        for source in [first, second, small, transient] {
            source.onRead = { peak = max(peak, cursors.retainedCount) }
        }
        func advance(_ source: CursorSource, _ lane: UInt32) async -> StageCursor.Step {
            await cursors.advance(lane: lane,
                key: .init(owner: "vault", source: source.id, version: "v1", role: "original"),
                quantumBytes: 4 * mib, open: { await source.open() })
        }
        if case .paused = await advance(first, 1) {} else { XCTFail("first pauses") }
        if case .paused = await advance(second, 2) {} else { XCTFail("second pauses") }
        if case .finished = await advance(small, 1) {} else { XCTFail("small photo finishes first") }
        XCTAssertEqual(first.bytesRead, 4 * mib)
        XCTAssertEqual(second.bytesRead, 4 * mib)
        XCTAssertEqual(small.bytesRead, mib)
        XCTAssertEqual(small.opens, 1)
        XCTAssertEqual(cursors.retainedCount, 2)
        if case .paused = await advance(transient, 1) {} else { XCTFail("oversized transient stays pinned") }
        XCTAssertEqual(cursors.retainedCount, 3)
        if case .refused = await advance(fourth, 1) {} else { XCTFail("a fourth reader must not open") }
        XCTAssertEqual(fourth.opens, 0)
        if case .finished = await advance(transient, 1) {} else { XCTFail("same transient finishes") }
        XCTAssertEqual(transient.opens, 1)
        XCTAssertEqual(transient.bytesRead, transient.size)
        XCTAssertEqual(peak, 3)
        await cursors.close()
    }

    func testChangedGenerationClosesOldCursorBeforeOpeningTheReplacement() async {
        let cursors = LibraryCursors()
        let original = CursorSource(id: "asset", size: 20 * mib)
        let motion = CursorSource(id: "motion", size: 20 * mib)
        let replacement = CursorSource(id: "asset-v2", size: mib)
        _ = await cursors.advance(lane: 1,
            key: .init(owner: "vault", source: "asset", version: "v1", role: "original"),
            quantumBytes: 4 * mib, open: { await original.open() })
        _ = await cursors.advance(lane: 2,
            key: .init(owner: "vault", source: "asset", version: "v1", role: "motion"),
            quantumBytes: 4 * mib, open: { await motion.open() })
        let result = await cursors.advance(lane: 1,
            key: .init(owner: "vault", source: "asset", version: "v2", role: "original"),
            quantumBytes: 4 * mib, open: { await replacement.open() })
        if case .finished = result {} else { XCTFail("replacement finishes") }
        XCTAssertEqual(original.bytesRead, 4 * mib)
        let originalCounts = await original.core.counts()
        XCTAssertEqual(originalCounts.aborts, 1)
        XCTAssertEqual(original.closes, 1)
        let motionCounts = await motion.core.counts()
        XCTAssertEqual(motion.bytesRead, 4 * mib)
        XCTAssertEqual(motionCounts.aborts, 1)
        XCTAssertEqual(motion.closes, 1)
        XCTAssertEqual(replacement.bytesRead, mib)
        XCTAssertEqual(replacement.opens, 1)
    }

    func testProviderFailureClosesEveryPairedRoleWithoutClosingAnotherSource() async {
        let cursors = LibraryCursors()
        let still = CursorSource(id: "still", size: 12 * mib)
        let motion = CursorSource(id: "motion", size: 12 * mib)
        let other = CursorSource(id: "other", size: 12 * mib)
        let stillKey = LibraryCursors.Key(owner: "vault", source: "capture", version: "v1", role: "original")
        let motionKey = LibraryCursors.Key(owner: "vault", source: "capture", version: "v1", role: "motion")
        let otherKey = LibraryCursors.Key(owner: "vault", source: "other", version: "v1", role: "original")
        _ = await cursors.advance(lane: 1, key: stillKey, quantumBytes: 4 * mib, open: { await still.open() })
        _ = await cursors.advance(lane: 2, key: motionKey, quantumBytes: 4 * mib, open: { await motion.open() })
        _ = await cursors.advance(lane: 1, key: otherKey, quantumBytes: 4 * mib, open: { await other.open() })
        await cursors.invalidate(stillKey, allRoles: true)
        let stillCounts = await still.core.counts()
        let motionCounts = await motion.core.counts()
        let otherCounts = await other.core.counts()
        XCTAssertEqual(stillCounts.aborts, 1)
        XCTAssertEqual(motionCounts.aborts, 1)
        XCTAssertEqual(otherCounts.aborts, 0)
        XCTAssertEqual(cursors.retainedCount, 1)
        let finished = await cursors.advance(lane: 2, key: otherKey, quantumBytes: 64 * mib, open: { await other.open() })
        if case .finished = finished {} else { XCTFail("unrelated reader finishes") }
        XCTAssertEqual(other.opens, 1)
        XCTAssertEqual(other.bytesRead, other.size)
    }

    func testKnownHashFailureDoesNotCloseAnotherHashAtTheSameLocator() async {
        let cursors = LibraryCursors()
        let first = CursorSource(id: "known-a", size: 12 * mib)
        let second = CursorSource(id: "known-b", size: 12 * mib)
        let firstKey = LibraryCursors.key(owner: "vault", source: "", ref: "same-ref", version: "", role: "", expectedHash: String(repeating: "a", count: 64))
        let secondKey = LibraryCursors.key(owner: "vault", source: "", ref: "same-ref", version: "", role: "", expectedHash: String(repeating: "b", count: 64))
        _ = await cursors.advance(lane: 1, key: firstKey, quantumBytes: 4 * mib, open: { await first.open() })
        _ = await cursors.advance(lane: 2, key: secondKey, quantumBytes: 4 * mib, open: { await second.open() })
        XCTAssertEqual(cursors.retainedCount, 2)
        await cursors.invalidate(firstKey, allRoles: false)
        let firstCounts = await first.core.counts()
        let secondCounts = await second.core.counts()
        XCTAssertEqual(firstCounts.aborts, 1)
        XCTAssertEqual(secondCounts.aborts, 0)
        XCTAssertEqual(cursors.retainedCount, 1)
        let finished = await cursors.advance(lane: 1, key: secondKey, quantumBytes: 64 * mib, open: { await second.open() })
        if case .finished = finished {} else { XCTFail("other hash finishes from its existing reader") }
        XCTAssertEqual(second.opens, 1)
        XCTAssertEqual(second.bytesRead, second.size)
    }

    func testReaderLimitIsGlobalAcrossOwnersAndDoesNotAbortTheirReaders() async {
        let cursors = LibraryCursors()
        let sources = [CursorSource(id: "shared", size: 12 * mib), CursorSource(id: "two", size: 12 * mib), CursorSource(id: "three", size: 12 * mib)]
        for source in sources {
            _ = await cursors.advance(lane: 1,
                key: .init(owner: "owner-a", source: source.id, version: "v1", role: "original"),
                quantumBytes: 4 * mib, open: { await source.open() })
        }
        let otherOwner = CursorSource(id: "owner-b", size: mib)
        let rejected = await cursors.advance(lane: 2,
            key: .init(owner: "owner-b", source: "shared", version: "v2", role: "original"),
            quantumBytes: 4 * mib, open: { await otherOwner.open() })
        if case .refused = rejected {} else { XCTFail("capacity belongs to the whole session") }
        XCTAssertEqual(otherOwner.opens, 0)
        XCTAssertEqual(cursors.retainedCount, 3)
        for source in sources {
            let counts = await source.core.counts()
            XCTAssertEqual(counts.aborts, 0)
            XCTAssertEqual(source.bytesRead, 4 * mib)
        }
        await cursors.close()
    }

    func testClosingThePoolCancelsAPhotoKitRequestStillWaitingForItsFirstBytes() async {
        let cursors = LibraryCursors()
        let stream = LibraryStream()
        let opened = AsyncStream<Void>.makeStream()
        var cancelled = false
        stream.cancel = { cancelled = true }
        let work = Task { @MainActor in
            await cursors.advance(lane: 1,
                key: .init(owner: "vault", source: "waiting", version: "v1", role: "original"),
                quantumBytes: 4 * mib) {
                    cursors.opening { stream.close() }
                    defer { cursors.opening(nil) }
                    opened.continuation.yield(())
                    _ = await stream.first()
                    return nil
                }
        }
        for await _ in opened.stream { break }
        await cursors.close()
        if case .refused = await work.value {} else { XCTFail("the closed pool must not stage") }
        XCTAssertTrue(cancelled)
        XCTAssertEqual(cursors.retainedCount, 0)
    }
}

@MainActor
private final class CursorSource {
    let id: String
    let size: UInt64
    let core: CursorTestCore
    let unknownSize: Bool
    var opens = 0
    var bytesRead: UInt64 = 0
    var maxRead = 0
    var closes = 0
    var yields: [UInt64] = []
    var onRead: () -> Void = {}

    init(id: String, size: UInt64, unknownSize: Bool = false) {
        self.id = id
        self.size = size
        self.unknownSize = unknownSize
        core = CursorTestCore(id: id, size: size)
    }

    func open() async -> StageCursor? {
        opens += 1
        return await StageCursor.open(core: core,
            begin: StageDoor.Begin(mediaType: "video/quicktime", byteSize: unknownSize ? 0 : size),
            read: { max in
                self.onRead()
                self.maxRead = Swift.max(self.maxRead, max)
                let count = min(UInt64(max), self.size - self.bytesRead)
                self.bytesRead += count
                return Data(repeating: 37, count: Int(count))
            }, closeSource: { self.closes += 1 }, yieldStage: { id in
                XCTAssertEqual(id, self.id)
                let paused = await StageDoor.pause(self.core, owner: "", stagingID: id)
                if paused { self.yields.append(self.bytesRead) }
                return paused
            })
    }
}

private actor CursorTestCore: ScreenCore {
    enum ChunkAnswer: Sendable { case accepted, empty, aborted }
    private var chunkAnswer = ChunkAnswer.accepted
    func setChunkAnswer(_ answer: ChunkAnswer) { chunkAnswer = answer }

    struct Counts: Sendable {
        var begins = 0
        var ends = 0
        var aborts = 0
        var bytes: UInt64 = 0
        var pauses = 0
    }
    nonisolated let updates = AsyncStream<Centraid_Core_V1_ScreenUpdate> { $0.finish() }
    let id: String
    let size: UInt64
    private var tally = Counts()
    private var sequence: UInt64 = 0
    private var sidValid = true

    init(id: String, size: UInt64) { self.id = id; self.size = size }

    func counts() -> Counts { tally }
    func cancelStage() { sidValid = false }

    func call(_ request: Centraid_Core_V1_Request, lane: Core.Lane) async throws -> Centraid_Core_V1_Response {
        try await call(request)
    }

    func call(_ request: Centraid_Core_V1_Request) async throws -> Centraid_Core_V1_Response {
        guard case .stage(let stage)? = request.kind else { throw CocoaError(.fileReadUnknown) }
        var response = Centraid_Core_V1_StageResponse()
        switch stage.kind {
        case .begin?:
            tally.begins += 1
            response.kind = .begun(.with { $0.stagingID = id; $0.chunkBytes = UInt64(StageCursor.sliceBytes) })
        case .chunk(let chunk)?:
            XCTAssertEqual(chunk.stagingID, id)
            XCTAssertEqual(chunk.seq, sequence)
            sequence += 1
            tally.bytes += UInt64(chunk.payload.count)
            switch chunkAnswer {
            case .accepted: response.kind = .chunked(.init())
            case .empty: response.kind = nil
            case .aborted: response.kind = .aborted(.init())
            }
        case .pause(let pause)?:
            tally.pauses += 1
            guard sidValid else { throw CocoaError(.fileReadUnknown) }
            XCTAssertEqual(pause.stagingID, id)
            response.kind = .chunked(.with { $0.received = tally.bytes })
        case .end?:
            tally.ends += 1
            response.kind = .handle(.with { $0.contentHash = String(repeating: "a", count: 64); $0.byteSize = size })
        case .abort?:
            tally.aborts += 1
            response.kind = .aborted(.init())
        default: throw CocoaError(.fileReadUnknown)
        }
        return .with { $0.kind = .stage(response) }
    }
}
