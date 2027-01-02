import AVFoundation
import ImageIO
import UIKit
import UniformTypeIdentifiers
import XCTest
@testable import CentraidApp

final class ShelfCopyTests: XCTestCase {
    private var folder = URL(fileURLWithPath: "/")

    override func setUpWithError() throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("shelf-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws { try FileManager.default.removeItem(at: folder) }

    private func item(_ file: URL, _ mediaType: String, strip: Bool) -> Centraid_Core_V1_ShellShareItem {
        .with {
            $0.path = file.path
            $0.name = "Harbour"
            $0.mediaType = mediaType
            $0.stripLocation = strip
        }
    }

    private func picture(located: Bool, _ type: UTType = .jpeg) throws -> URL {
        let drawn = UIGraphicsImageRenderer(size: CGSize(width: 24, height: 16)).image { context in
            UIColor.systemTeal.setFill()
            context.fill(CGRect(x: 0, y: 0, width: 24, height: 16))
        }
        var about: [CFString: Any] = [
            kCGImagePropertyExifDictionary: [kCGImagePropertyExifDateTimeOriginal: "2026:05:14 10:20:30"],
        ]
        if located {
            about[kCGImagePropertyGPSDictionary] = [
                kCGImagePropertyGPSLatitude: 12.5, kCGImagePropertyGPSLatitudeRef: "N",
                kCGImagePropertyGPSLongitude: 77.25, kCGImagePropertyGPSLongitudeRef: "E",
            ] as [CFString: Any]
        }
        let file = folder.appendingPathComponent("\(UUID().uuidString).\(type.preferredFilenameExtension ?? "")")
        let image = try XCTUnwrap(drawn.cgImage)
        let writer = try XCTUnwrap(CGImageDestinationCreateWithURL(file as CFURL, type.identifier as CFString, 1, nil))
        CGImageDestinationAddImage(writer, image, about as CFDictionary)
        XCTAssertTrue(CGImageDestinationFinalize(writer))
        return file
    }

    private func taken(_ file: URL) -> String? {
        let image = CGImageSourceCreateWithURL(file as CFURL, nil)
        let about = image.flatMap { CGImageSourceCopyPropertiesAtIndex($0, 0, nil) } as? [CFString: Any]
        return (about?[kCGImagePropertyExifDictionary] as? [CFString: Any])?[kCGImagePropertyExifDateTimeOriginal] as? String
    }

    private func clip(located: Bool, frameCount: Int = 3) async throws -> URL {
        let file = folder.appendingPathComponent("\(UUID().uuidString).mov")
        let writer = try AVAssetWriter(outputURL: file, fileType: .mov)
        if located {
            let place = AVMutableMetadataItem()
            place.identifier = .quickTimeMetadataLocationISO6709
            place.dataType = kCMMetadataDataType_QuickTimeMetadataLocation_ISO6709 as String
            place.value = "+12.5000+077.2500/" as NSString
            writer.metadata = [place]
        }
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: 64, AVVideoHeightKey: 64,
        ])
        let frames = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: nil)
        writer.add(input)
        XCTAssertTrue(writer.startWriting())
        writer.startSession(atSourceTime: .zero)
        var buffer: CVPixelBuffer?
        CVPixelBufferCreate(nil, 64, 64, kCVPixelFormatType_32BGRA, nil, &buffer)
        for frame in 0..<frameCount {
            while writer.status == .writing, !input.isReadyForMoreMediaData { await Task.yield() }
            XCTAssertTrue(frames.append(try XCTUnwrap(buffer), withPresentationTime: CMTime(value: Int64(frame), timescale: 10)))
        }
        input.markAsFinished()
        await writer.finishWriting()
        XCTAssertEqual(writer.status, .completed)
        return file
    }

    func testStoredMovieWithoutExtensionGetsACachedPoster() async throws {
        let source = try await clip(located: false, frameCount: 18)
        let stored = folder.appendingPathComponent(String(repeating: "f", count: 64))
        try FileManager.default.moveItem(at: source, to: stored)
        try await Self.checkPoster(stored)
    }

    @MainActor private static func checkPoster(_ stored: URL) async throws {
        XCTAssertTrue(RoomStore.drawsWhole("video/mp4"))
        let cache = ImageCache.shared
        defer { cache.clear() }
        let first = await cache.videoPoster(at: stored.path, mediaType: "video/quicktime")
        let poster = try XCTUnwrap(first)
        XCTAssertEqual(poster.image.size, CGSize(width: 64, height: 64))
        XCTAssertEqual(poster.duration, MediaClock.of(seconds: 1.8))
        let cached = await cache.videoPoster(at: stored.path, mediaType: "video/quicktime")
        XCTAssertTrue(cached === poster)
        cache.clear()
        try Data([1, 2, 3]).write(to: stored)
        let corrupt = await cache.videoPoster(at: stored.path, mediaType: "video/quicktime")
        XCTAssertNil(corrupt)
    }

    func testAPhotoLosesItsPlaceAndKeepsItsDay() async throws {
        for (type, mediaType) in [(UTType.jpeg, "image/jpeg"), (.heic, "image/heic"), (.png, "image/png")] {
            let source = try picture(located: true, type)
            XCTAssertEqual(ShelfCopyExport.imageHasLocation(source), true, mediaType)
            let out = folder.appendingPathComponent(mediaType, isDirectory: true)
            try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
            let sent = try await ShelfCopyExport.copy(item(source, mediaType, strip: true), in: out)
            XCTAssertEqual(ShelfCopyExport.imageHasLocation(sent), false, mediaType)
            XCTAssertEqual(taken(sent), "2026:05:14 10:20:30", mediaType)
            XCTAssertEqual(sent.deletingPathExtension().lastPathComponent, "Harbour")
            XCTAssertEqual(ShelfCopyExport.imageHasLocation(source), true, "the original stays as it is")
        }
    }

    private func pictureWithPacket(_ fields: String, _ child: String = "") throws -> URL {
        let source = try picture(located: false)
        let packet = Data("""
        http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:x="adobe:ns:meta/">
        <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
        <rdf:Description rdf:about="" xmlns:exif="http://ns.adobe.com/exif/1.0/"
        xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"
        xmlns:iptc="http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/"
        xmlns:ext="http://iptc.org/std/Iptc4xmpExt/2008-02-29/"
        \(fields)>\(child)</rdf:Description>
        </rdf:RDF></x:xmpmeta>
        """.utf8)
        let size = packet.count + 2
        var bytes = try Data(contentsOf: source)
        bytes.insert(contentsOf: [0xff, 0xe1, UInt8(size >> 8), UInt8(size & 0xff)] + packet, at: 2)
        try bytes.write(to: source)
        return source
    }

    func testNamedPlacesAndNestedCoordinatesAreRemovedTogether() async throws {
        let coordinates = #"exif:GPSDestLatitude="12,30.0N" exif:GPSDestLongitude="77,15.0E""#
        let city = #"photoshop:City="CanaryHill""#
        let place = #"iptc:Location="CanyonXX""#
        let nested = """
        <ext:LocationCreated><rdf:Bag><rdf:li rdf:parseType="Resource">
        <ext:City>CanaryHill</ext:City>
        <ext:GPSLatitude>12,30.0N</ext:GPSLatitude><ext:GPSLongitude>77,15.0E</ext:GPSLongitude>
        </rdf:li></rdf:Bag></ext:LocationCreated>
        """
        for source in try [
            pictureWithPacket(coordinates), pictureWithPacket(city), pictureWithPacket(place),
            pictureWithPacket("\(coordinates) \(city) \(place)"), pictureWithPacket("", nested),
        ] {
            let original = try Data(contentsOf: source)
            XCTAssertEqual(ShelfCopyExport.imageHasLocation(source), true)
            let sent = try await ShelfCopyExport.copy(item(source, "image/jpeg", strip: true), in: folder)
            let output = try Data(contentsOf: sent)
            for marker in ["12,30.0N", "77,15.0E", "CanaryHill", "CanyonXX"] {
                XCTAssertNil(output.range(of: Data(marker.utf8)), marker)
            }
            XCTAssertEqual(taken(sent), "2026:05:14 10:20:30")
            XCTAssertEqual(try Data(contentsOf: source), original)
            let included = try await ShelfCopyExport.copy(item(source, "image/jpeg", strip: false), in: folder)
            XCTAssertEqual(try Data(contentsOf: included), original)
        }
    }

    func testAPhotoSentWithItsPlaceIsTheOriginal() async throws {
        let source = try picture(located: true)
        let sent = try await ShelfCopyExport.copy(item(source, "image/jpeg", strip: false), in: folder)
        XCTAssertEqual(try Data(contentsOf: sent), try Data(contentsOf: source))
    }

    func testAPhotoWithNoPlaceGoesAsItIs() async throws {
        let source = try picture(located: false)
        let sent = try await ShelfCopyExport.copy(item(source, "image/jpeg", strip: true), in: folder)
        XCTAssertEqual(try Data(contentsOf: sent), try Data(contentsOf: source))
    }

    func testAFileWhosePlaceCannotBeReadIsNotSent() async throws {
        let source = folder.appendingPathComponent("odd.jpg")
        try Data("not a picture".utf8).write(to: source)
        do {
            _ = try await ShelfCopyExport.copy(item(source, "image/jpeg", strip: true), in: folder)
            XCTFail("nothing may be handed over")
        } catch {
            XCTAssertEqual(error as? ShelfCopyExport.Failure, .location)
        }
    }

    func testRetainedVideoCanPlayFromAnExtensionlessBlob() async throws {
        let source = try await clip(located: false)
        let blob = folder.appendingPathComponent(String(repeating: "a", count: 64))
        try FileManager.default.moveItem(at: source, to: blob)
        let location = PhotoContentLocation(path: blob.path, assetIdentifier: nil, videoMediaType: "video/quicktime")
        try await Self.assertPlayable(location)
    }

    func testPlayRestartsAfterScrubbingToTheEndButPreservesTheLastFraction() async throws {
        let source = try await clip(located: false, frameCount: 120)
        try await Self.checkReplay(source)
    }

    @MainActor private static func checkReplay(_ source: URL) async throws {
        let opened = await MediaPlayback.attachment(at: source, mediaType: "video/quicktime")
        let video = try XCTUnwrap(opened)
        defer { video.teardown() }
        let player = video.player
        player.isMuted = true

        func waitFor(_ event: String, _ ready: @escaping @MainActor () -> Bool) async throws {
            let deadline = ContinuousClock.now + .seconds(4)
            while !ready() {
                guard ContinuousClock.now < deadline else {
                    XCTFail("Timed out waiting for \(event)")
                    return
                }
                try await Task.sleep(for: .milliseconds(20))
            }
        }

        try await waitFor("the clip") { video.duration > 10 && player.currentItem?.status == .readyToPlay }
        video.seek(toFraction: 1)
        try await waitFor("the paused endpoint") { player.currentTime().seconds >= video.duration }
        video.toggle()
        try await waitFor("one Play to restart") { player.rate > 0 && player.currentTime().seconds < 4 }
        video.pause()
        XCTAssertEqual(player.rate, 0)

        video.seek(toFraction: 1)
        video.seek(toFraction: 0.995)
        video.toggle()
        try await waitFor("the last fraction to finish") {
            player.rate == 0 && !video.playing && player.currentTime().seconds >= video.duration
        }
        video.toggle()
        try await waitFor("replay after natural completion") { player.rate > 0 && player.currentTime().seconds < 4 }
        video.teardown()
        XCTAssertNil(player.currentItem)
        XCTAssertEqual(player.rate, 0)
    }

    @MainActor private static func assertPlayable(_ location: PhotoContentLocation) async throws {
        let resolved = await MediaPlayback.playerItem(for: location)
        let item = try XCTUnwrap(resolved)
        let duration = try await item.asset.load(.duration)
        let playable = try await item.asset.load(.isPlayable)
        XCTAssertTrue(playable)
        XCTAssertGreaterThan(duration.seconds, 0)
        let url = URL(fileURLWithPath: try XCTUnwrap(location.path))
        let opened = await MediaPlayback.attachment(at: url, mediaType: "video/quicktime")
        let playback = try XCTUnwrap(opened)
        defer { playback.teardown() }
        XCTAssertTrue(playback.showsVideo)
        XCTAssertEqual(playback.player.rate, 0)
    }

    func testAVideoLosesItsPlace() async throws {
        let source = try await clip(located: true)
        let before = await ShelfCopyExport.videoHasLocation(source, mediaType: "video/quicktime")
        XCTAssertEqual(before, true)
        let sent = try await ShelfCopyExport.copy(item(source, "video/quicktime", strip: true), in: folder)
        let after = await ShelfCopyExport.videoHasLocation(sent, mediaType: "video/quicktime")
        XCTAssertEqual(after, false)
        let tracks = try await AVURLAsset(url: sent).loadTracks(withMediaType: .video)
        XCTAssertEqual(tracks.count, 1)
    }

    @MainActor
    func testATakenPhotoKeepsWhatTheCameraWrote() throws {
        let image = UIGraphicsImageRenderer(size: CGSize(width: 24, height: 16)).image { _ in }
        let item = try FilePerformer.takenPhoto([
            .originalImage: image,
            .mediaMetadata: [
                kCGImagePropertyExifDictionary: [kCGImagePropertyExifDateTimeOriginal: "2026:05:14 10:20:30"],
            ] as [CFString: Any],
        ])
        defer { try? FileManager.default.removeItem(atPath: item.path) }
        XCTAssertEqual(item.mediaType, "image/jpeg")
        XCTAssertGreaterThan(item.size, 0)
        XCTAssertEqual(taken(URL(fileURLWithPath: item.path)), "2026:05:14 10:20:30")
    }
}
