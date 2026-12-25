import Foundation
import Photos
import XCTest
@testable import CentraidApp

final class LibraryStreamTests: XCTestCase {
    func testDeletionRequiresTheCompleteLivePhotoAndRefusesUnrepresentedResources() {
        XCTAssertEqual(
            PhoneLibrary.requiredDeletionRefs(identifier: "capture", edited: false, video: false, live: true, resources: [.photo, .pairedVideo]),
            Set(["capture", LibraryRefs.pairedVideo("capture")])
        )
        XCTAssertNil(PhoneLibrary.requiredDeletionRefs(identifier: "capture", edited: false, video: false, live: true, resources: [.photo]))
        XCTAssertNil(PhoneLibrary.requiredDeletionRefs(identifier: "capture", edited: false, video: false, live: false, resources: [.photo, .alternatePhoto]))
        XCTAssertNil(PhoneLibrary.requiredDeletionRefs(identifier: "capture", edited: true, video: false, live: false, resources: [.photo, .fullSizePhoto]))
    }

    func testOnlyACameraOriginalWithAMissingPreviewIsDrawnWithItsStage() {
        XCTAssertTrue(PhoneLibrary.previewsOwed(sourceKey: "origin:photo", pairedRole: "original", held: []))
        XCTAssertTrue(PhoneLibrary.previewsOwed(sourceKey: "origin:photo", pairedRole: "original", held: ["thumb"]))
        XCTAssertFalse(PhoneLibrary.previewsOwed(sourceKey: "origin:photo", pairedRole: "original", held: ["thumb", "preview"]))
        XCTAssertFalse(PhoneLibrary.previewsOwed(sourceKey: "origin:photo", pairedRole: "motion", held: []))
        XCTAssertFalse(PhoneLibrary.previewsOwed(sourceKey: "", pairedRole: "original", held: []))
    }

    func testOneLargePhotoKitCallbackIsConsumedInBoundedSlicesExactlyOnce() async throws {
        let stream = LibraryStream()
        let bytes = Data(repeating: 91, count: 9 * 1024 * 1024 + 17)
        let producer = libraryProducer(stream, bytes: bytes)
        var read = 0
        var slices = 0
        while true {
            let slice = try await stream.read(max: LibraryStream.sliceBytes)
            if slice.isEmpty { break }
            XCTAssertLessThanOrEqual(slice.count, LibraryStream.sliceBytes)
            XCTAssertTrue(slice.allSatisfy { $0 == 91 })
            read += slice.count
            slices += 1
        }
        await producer.value
        XCTAssertEqual(read, bytes.count)
        XCTAssertEqual(slices, 19)
        XCTAssertLessThanOrEqual(stream.peakQueuedBytes, LibraryStream.sliceBytes)
    }

    func testPhotoKitErrorBeforeFirstDataIsUnreadable() async {
        let stream = LibraryStream()

        stream.finish(NSError(domain: "PhotoKitFixture", code: 9))

        if case .failed = await stream.first() {
            return
        }
        XCTFail("a PhotoKit read error before its first chunk must not look like a missing original")
    }

    func testThreeReaderQueuesAndActiveFrameCopiesStayBelowThreeMiB() async throws {
        let streams = (0..<3).map { _ in LibraryStream() }
        let producers = streams.map { stream in
            libraryProducer(stream, bytes: Data(repeating: 37, count: 8 * 1024 * 1024))
        }
        for stream in streams { _ = await stream.first() }
        var maxFrame = 0
        var read = 0
        while read < 4 * 1024 * 1024 {
            let frame = try await streams[2].read(max: StageCursor.sliceBytes)
            maxFrame = max(maxFrame, frame.count)
            read += frame.count
        }
        let peakQueues = streams.reduce(0) { $0 + $1.peakQueuedBytes }
        XCTAssertLessThanOrEqual(peakQueues, 3 * 512 * 1024)
        XCTAssertLessThanOrEqual(peakQueues + 4 * maxFrame, 3 * 1024 * 1024)
        streams.forEach { $0.close() }
        for producer in producers { await producer.value }
    }

    func testClosingBeforeFirstDataCancelsThePhotoKitRequestAndUnblocksFirst() async {
        let stream = LibraryStream()
        let cancelled = LockedFlag()
        stream.cancel = { cancelled.set() }
        let first = Task { await stream.first() }

        stream.close()

        if case .cancelled = await first.value {
            XCTAssertTrue(cancelled.isSet)
        } else {
            XCTFail("closing a pending request must be distinguished from an empty resource")
        }
    }
}

// Photos delivers on its own queue; a blocking fixture producer must not occupy a Swift cooperative worker.
func libraryProducer(_ stream: LibraryStream, bytes: Data) -> Task<Void, Never> {
    Task {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .utility).async {
                stream.deliver(bytes)
                stream.finish(nil)
                continuation.resume()
            }
        }
    }
}

private final class LockedFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var value = false

    var isSet: Bool {
        lock.lock()
        defer { lock.unlock() }
        return value
    }

    func set() {
        lock.lock()
        value = true
        lock.unlock()
    }
}
