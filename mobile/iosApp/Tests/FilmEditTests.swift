import AVFoundation
import XCTest

@testable import CentraidApp

/// The new video, read from its file and not through a player.
final class FilmEditTests: XCTestCase {
    private var folder = URL(fileURLWithPath: "/")
    private let before = 500.0
    private let inside = 1_500.0
    private let after = 3_000.0
    /// A leftover of a few milliseconds is louder than this; the edge of a tone that starts at once is not.
    private let trace = 0.08

    override func setUpWithError() throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("films-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try FileManager.default.removeItem(at: folder)
    }

    private func film(_ name: String, start: Int, end: Int, reorders: Bool = false) async throws -> URL {
        let file = folder.appendingPathComponent(name)
        try await FilmSample.write(
            to: file, frames: 120, fullEvery: 30, reorders: reorders,
            tones: [
                .init(hertz: before, until: Double(start) / 1_000), .init(hertz: inside, until: Double(end) / 1_000),
                .init(hertz: after, until: 4),
            ],
            taken: "2024-05-06T07:08:09Z"
        )
        return file
    }

    private func edit(
        _ file: URL, _ start: Int, _ end: Int, _ change: (inout Centraid_Core_V1_ShellRenderEdit) -> Void = { _ in }
    ) -> Centraid_Core_V1_ShellRenderEdit {
        .with {
            $0.path = file.path
            $0.name = file.lastPathComponent
            $0.mediaType = file.pathExtension == "mov" ? "video/quicktime" : "video/mp4"
            $0.cropWMilli = 1_000
            $0.cropHMilli = 1_000
            $0.colours.unchanged = true
            $0.cut.startMs = UInt64(start)
            $0.cut.endMs = UInt64(end)
            $0.cut.keepSound = true
            $0.copyFrames = true
            change(&$0)
        }
    }

    private func saved(
        _ edit: Centraid_Core_V1_ShellRenderEdit, progress: @escaping @Sendable (UInt32) -> Void = { _ in }
    ) async throws -> URL {
        let item = try await PhotoEditRenderer.render(edit, progress: progress).get()
        let kept = folder.appendingPathComponent("saved-\(UUID().uuidString).\(URL(fileURLWithPath: item.path).pathExtension)")
        try FileManager.default.moveItem(at: URL(fileURLWithPath: item.path), to: kept)
        return kept
    }

    private func checkNothingElseIsIn(_ file: URL, frames: ClosedRange<Int>, give: Int = 0, line: UInt = #line) async throws {
        let bare = try FilmSample.bared(file)
        let numbers = try await FilmSample.numbers(bare)
        XCTAssertEqual(numbers.count, try FilmSample.count("vide", in: file), "every frame was read", line: line)
        XCTAssertEqual(numbers, numbers.sorted(), line: line)
        XCTAssertTrue(numbers.allSatisfy(frames.contains), "\(numbers)", line: line)
        XCTAssertGreaterThanOrEqual(Set(numbers).count, frames.count - give, "\(numbers)", line: line)
        let levels = try await FilmSample.levels(bare)
        XCTAssertEqual(levels.all.count / 1_024, try FilmSample.count("soun", in: file), "every sound was read", line: line)
        XCTAssertGreaterThan(FilmSample.loudest(inside, in: levels), 0.7, line: line)
        XCTAssertLessThan(FilmSample.loudest(before, in: levels), trace, line: line)
        XCTAssertLessThan(FilmSample.loudest(after, in: levels), trace, line: line)
        let pictures = try await FilmSample.packets(bare, .video).reduce(0) { $0 + $1.count }
        let sounds = try await FilmSample.packets(bare, .audio).reduce(0) { $0 + $1.count }
        let boxes = try FilmSample.boxes(file)
        let held = boxes.filter { $0.name == "mdat" }.reduce(0) { $0 + $1.bytes.count }
        XCTAssertEqual(held, pictures + sounds, "only samples", line: line)
        let empty = boxes.filter { ["free", "wide"].contains($0.name) }
        XCTAssertTrue(empty.allSatisfy { $0.bytes.allSatisfy { $0 == 0 } }, "only empty room", line: line)
        let known: Set = ["ftyp", "wide", "free", "moov", "mdat"]
        XCTAssertTrue(known.isSuperset(of: boxes.map(\.name)), "\(boxes.map(\.name))", line: line)
    }

    func testACutBetweenTwoFullFramesLeavesNothingOfWhatWasCut() async throws {
        let original = try await film("beach.mp4", start: 1_250, end: 2_750)
        let kept = try await saved(edit(original, 1_250, 2_750))
        try await checkNothingElseIsIn(kept, frames: 37...82, give: 1)
        let length = try await AVURLAsset(url: kept).load(.duration).seconds
        XCTAssertEqual(length, 1.5, accuracy: 0.05)
    }

    func testACutWhoseFramesNeedLaterOnesLeavesNothingOfWhatWasCut() async throws {
        let original = try await film("waves.mp4", start: 1_000, end: 2_750, reorders: true)
        try await checkNothingElseIsIn(try await saved(edit(original, 1_000, 2_750)), frames: 30...82, give: 3)
    }

    func testFramesAreCopiedWhenNothingThatWasCutWouldStayAmongThem() async throws {
        let original = try await film("sea.mov", start: 1_000, end: 2_750)
        let kept = try await saved(edit(original, 1_000, 2_750))
        XCTAssertEqual(kept.pathExtension, "mov")
        try await checkNothingElseIsIn(kept, frames: 30...82, give: 3)
        let copied = try await FilmSample.packets(kept, .video)
        let own = try await FilmSample.packets(original, .video)
        XCTAssertGreaterThan(copied.count, 48)
        XCTAssertEqual(copied, Array(own[30..<30 + copied.count]))
    }

    func testAMutedVideoKeepsItsFramesItsTurnAndItsDate() async throws {
        let original = try await film("quiet.mov", start: 0, end: 4_000)
        let before = try Data(contentsOf: original)
        let kept = try await saved(edit(original, 0, 4_000) { $0.cut.keepSound = false })
        let copied = try await FilmSample.packets(kept, .video)
        let own = try await FilmSample.packets(original, .video)
        XCTAssertEqual(copied, own)
        let asset = AVURLAsset(url: kept)
        let sounds = try await asset.loadTracks(withMediaType: .audio)
        XCTAssertTrue(sounds.isEmpty)
        let taken = try await asset.load(.creationDate)?.load(.dateValue)
        XCTAssertEqual(taken, try Date("2024-05-06T07:08:09Z", strategy: .iso8601))
        XCTAssertEqual(try Data(contentsOf: original), before)
    }

    func testTheSavedFramesAreTheOnesThePlanDraws() async throws {
        let original = try await film("sun.mp4", start: 0, end: 4_000)
        let warm = PhotoColours(
            matrix: [4_300, 200, 0, 0, 40_000, 0, 3_900, 100, 0, 0, 150, 0, 3_300, 0, -30_000, 0, 0, 0, 4_096, 0],
            curve: (0...255).map { UInt8(255 * pow(Double($0) / 255, 0.85)) }, unchanged: false
        )
        for colours in [PhotoColours(), warm] {
            let asked = edit(original, 1_100, 2_600) {
                $0.copyFrames = false
                $0.quarters = 1
                $0.flipHorizontal = true
                $0.cropXMilli = 100
                $0.cropYMilli = 200
                $0.cropWMilli = 800
                $0.cropHMilli = 500
                $0.outWidth = 152
                $0.outHeight = 160
                $0.colours.matrix = colours.matrix
                $0.colours.curve = Data(colours.curve)
                $0.colours.unchanged = colours.unchanged
            }
            let kept = try await saved(asked)
            let frames = try await FilmSample.buffers(kept)
            let own = try await FilmSample.buffers(original)
            XCTAssertEqual(CVPixelBufferGetWidth(frames[0]), 152)
            XCTAssertEqual(CVPixelBufferGetHeight(frames[0]), 160)
            for (frame, source) in [(1, 34), (20, 53), (40, 73)] {
                let wanted = try drawn(own[source], asked)
                XCTAssertLessThan(difference(wanted, frames[frame]), 5, "frame \(frame), \(colours.unchanged)")
            }
        }
    }

    func testAnHDRVideoKeepsItsRangeUntilItsColoursChange() async throws {
        let original = folder.appendingPathComponent("night.mov")
        try await FilmSample.write(to: original, frames: 60, fullEvery: 30, high: true)
        let facts = try await FilmFacts.read(AVURLAsset(url: original))
        XCTAssertEqual(facts?.highDynamicRange, true)
        let turned = edit(original, 0, 1_500) {
            $0.copyFrames = false
            $0.quarters = 2
        }
        let brighter = edit(original, 0, 1_500) {
            $0.copyFrames = false
            $0.standardRange = true
            $0.colours.unchanged = false
            $0.colours.matrix = PhotoColours().matrix
            $0.colours.curve = Data((0...255).map { UInt8(255 * pow(Double($0) / 255, 0.8)) })
        }
        let ranges = [(turned, kCMFormatDescriptionTransferFunction_ITU_R_2100_HLG),
                      (brighter, kCMFormatDescriptionTransferFunction_ITU_R_709_2)]
        for (asked, range) in ranges {
            let kept = try await saved(asked)
            let track = try await AVURLAsset(url: kept).loadTracks(withMediaType: .video).first
            let format = try await XCTUnwrap(track).load(.formatDescriptions).first
            let told = format?.extensions[.transferFunction]?.propertyListRepresentation as? String
            XCTAssertEqual(told, range as String)
            let frames = try await FilmSample.buffers(kept)
            XCTAssertEqual(frames.count, 45)
        }
    }

    /// The photo editor's own drawing of the same plan over one frame of the original.
    private func drawn(_ frame: CVPixelBuffer, _ edit: Centraid_Core_V1_ShellRenderEdit) throws -> [UInt8] {
        let size = PhotoEditPlan.Pixels(width: CVPixelBufferGetWidth(frame), height: CVPixelBufferGetHeight(frame))
        let pixels = try PhotoPixels(size: size, space: XCTUnwrap(CGColorSpace(name: CGColorSpace.sRGB)))
        CVPixelBufferLockBaseAddress(frame, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(frame, .readOnly) }
        let from = try XCTUnwrap(CVPixelBufferGetBaseAddress(frame)).assumingMemoryBound(to: UInt8.self)
        let onto = pixels.base.assumingMemoryBound(to: UInt8.self)
        for row in 0..<size.height {
            for column in 0..<size.width {
                let read = row * CVPixelBufferGetBytesPerRow(frame) + column * 4
                let write = row * pixels.rowBytes + column * 4
                for channel in 0..<3 { onto[write + channel] = from[read + 2 - channel] }
                onto[write + 3] = 255
            }
        }
        let finished = PhotoEditPlan.Pixels(width: Int(edit.outWidth), height: Int(edit.outHeight))
        let bands = try XCTUnwrap(PhotoBands(
            pixels, placed: PhotoEditPlan(edit).placement(size, onto: finished), finished: finished,
            colours: PhotoColours(edit.colours), marks: [], stopped: { false }
        ))
        var made = [UInt8](repeating: 0, count: finished.width * finished.height * 4)
        let count = made.count
        _ = made.withUnsafeMutableBytes { bands.read(into: $0.baseAddress!, count: count) }
        return made
    }

    /// The mean difference of a channel, in levels.
    private func difference(_ wanted: [UInt8], _ frame: CVPixelBuffer) -> Double {
        CVPixelBufferLockBaseAddress(frame, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(frame, .readOnly) }
        let base = CVPixelBufferGetBaseAddress(frame)!.assumingMemoryBound(to: UInt8.self)
        let width = CVPixelBufferGetWidth(frame)
        let height = CVPixelBufferGetHeight(frame)
        var sum = 0
        for row in 0..<height {
            for column in 0..<width {
                for channel in 0..<3 {
                    let made = Int(base[row * CVPixelBufferGetBytesPerRow(frame) + column * 4 + 2 - channel])
                    sum += abs(made - Int(wanted[(row * width + column) * 4 + channel]))
                }
            }
        }
        return Double(sum) / Double(width * height * 3)
    }

    func testAStoppedOrFailedSaveLeavesNoFile() async throws {
        let original = try await film("long.mp4", start: 0, end: 4_000)
        let left = { try FileManager.default.contentsOfDirectory(atPath: self.picks.path).filter { $0.hasPrefix("edit-") } }
        try FileManager.default.createDirectory(at: picks, withIntermediateDirectories: true)
        let before = Set(try left())
        let asked = edit(original, 1_100, 2_600) { $0.copyFrames = false }
        let work = Task { await PhotoEditRenderer.render(asked, progress: { _ in }) }
        work.cancel()
        let stopped = await work.value
        guard case .failure(.cancelled) = stopped else { return XCTFail("\(stopped)") }
        let nothing = folder.appendingPathComponent("not-a-video.mp4")
        try Data("not a video".utf8).write(to: nothing)
        let failed = await PhotoEditRenderer.render(edit(nothing, 0, 1_000), progress: { _ in })
        XCTAssertEqual(failed, .failure(.because(EffectReason.unreadable)))
        XCTAssertEqual(Set(try left()), before)
    }

    private var picks: URL { FileManager.default.temporaryDirectory.appendingPathComponent("room-picks") }

    func testWhereFramesCanBeCopied() {
        func frames(_ times: [Int64], full: Set<Int64>) -> [FilmCut.Sample] {
            times.map { FilmCut.Sample(time: $0, full: full.contains($0)) }
        }
        let plain = frames([0, 33, 66, 100, 133, 166, 200], full: [0, 100])
        XCTAssertEqual(FilmCut.start(plain, from: 100), 100)
        XCTAssertEqual(FilmCut.start(plain, from: 40), 100)
        XCTAssertNil(FilmCut.start(plain, from: 101))
        XCTAssertEqual(FilmCut.end(plain, to: 150), 150)
        let mixed = frames([0, 100, 33, 66, 200, 133, 166], full: [0, 100])
        XCTAssertNil(FilmCut.start(mixed, from: 50))
        XCTAssertEqual(FilmCut.end(mixed, to: 180), 133)
        XCTAssertEqual(FilmCut.end(mixed, to: 210), 210)
    }
}
