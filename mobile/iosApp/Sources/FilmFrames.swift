import AVFoundation
import CoreImage
import Photos

/// A video being edited, read where it lies: a file of the vault's store or an item of the library.
enum FilmSource {
    static func asset(at place: PhotoContentLocation) async -> AVAsset? {
        if let path = place.path, !path.isEmpty {
            return MediaPlayback.localAsset(URL(fileURLWithPath: path), mediaType: place.videoMediaType)
        }
        guard let identifier = place.assetIdentifier,
              let item = PHAsset.fetchAssets(withLocalIdentifiers: [identifier], options: nil).firstObject
        else { return nil }
        return await asset(of: item)
    }

    /// The original, as the vault knows it, without a copy of it and without the network.
    static func asset(of item: PHAsset) async -> AVAsset? {
        let options = PHVideoRequestOptions()
        options.version = .original
        options.deliveryMode = .highQualityFormat
        options.isNetworkAccessAllowed = false
        let found = await withCheckedContinuation { continuation in
            PHImageManager.default().requestAVAsset(forVideo: item, options: options) { asset, _, _ in
                continuation.resume(returning: Found(asset: asset))
            }
        }
        return found.asset
    }

    /// Handed over once and used by one side only.
    private struct Found: @unchecked Sendable {
        let asset: AVAsset?
    }
}

extension FilmSource {
    static func firstFrame(of film: AVAsset, edge: Int) async -> CGImage? {
        let reader = AVAssetImageGenerator(asset: film)
        reader.appliesPreferredTrackTransform = true
        reader.maximumSize = CGSize(width: edge, height: edge)
        return try? await reader.image(at: .zero).image
    }
}

/// What a video says of itself.
struct FilmFacts: Equatable, Sendable {
    var track: CMPersistentTrackID
    var stored: CGSize
    var turn: CGAffineTransform
    var length: CMTime
    var frame: CMTime
    var bitRate: Double
    var codec: CMFormatDescription.MediaSubType?
    var highDynamicRange: Bool
    var silent: Bool

    /// The pixels as they are looked at, the camera's own turn applied.
    var upright: PhotoEditPlan.Pixels {
        let seen = CGRect(origin: .zero, size: stored).applying(turn)
        return PhotoEditPlan.Pixels(width: Int(seen.width.rounded()), height: Int(seen.height.rounded()))
    }

    /// The pixels as the file holds them onto the upright picture, both measured down from the top.
    var standing: CGAffineTransform {
        let seen = CGRect(origin: .zero, size: stored).applying(turn)
        return turn.concatenating(CGAffineTransform(translationX: -seen.minX, y: -seen.minY))
    }

    var milliseconds: UInt64 {
        let seconds = length.seconds
        return seconds.isFinite && seconds > 0 ? UInt64((seconds * 1_000).rounded()) : 0
    }

    static func read(_ asset: AVAsset) async throws -> FilmFacts? {
        guard let track = try await asset.loadTracks(withMediaType: .video).first else { return nil }
        let (stored, turn, characteristics) = try await track.load(
            .naturalSize, .preferredTransform, .mediaCharacteristics
        )
        let (shortest, rate, bits, formats) = try await track.load(
            .minFrameDuration, .nominalFrameRate, .estimatedDataRate, .formatDescriptions
        )
        let sound = try await asset.loadTracks(withMediaType: .audio)
        let length = try await asset.load(.duration)
        guard stored.width >= 1, stored.height >= 1 else { return nil }
        let usual = CMTime(value: 1, timescale: 30)
        let counted = rate > 0 ? CMTime(seconds: 1 / Double(rate), preferredTimescale: 60_000) : usual
        return FilmFacts(
            track: track.trackID, stored: stored, turn: turn, length: length,
            frame: shortest.isNumeric && shortest > .zero ? shortest : counted,
            bitRate: Double(bits), codec: formats.first?.mediaSubType,
            highDynamicRange: characteristics.contains(.containsHDRVideo), silent: sound.isEmpty
        )
    }
}

/// How each frame is drawn: where it goes and in which colours. The colours can change while it plays.
final class FilmLook: NSObject, AVVideoCompositionInstructionProtocol, @unchecked Sendable {
    let timeRange = CMTimeRange(start: .zero, duration: .positiveInfinity)
    let enablePostProcessing = false
    let containsTweening = false
    let requiredSourceTrackIDs: [NSValue]?
    let passthroughTrackID = kCMPersistentTrackID_Invalid
    let track: CMPersistentTrackID
    /// The frame as the file holds it onto the finished one, both measured down from the top.
    let placed: CGAffineTransform
    private let lock = NSLock()
    private var held: PhotoColours

    init(track: CMPersistentTrackID, placed: CGAffineTransform, colours: PhotoColours) {
        self.track = track
        self.placed = placed
        held = colours
        requiredSourceTrackIDs = [NSNumber(value: track)]
    }

    var colours: PhotoColours {
        get { lock.withLock { held } }
        set { lock.withLock { held = newValue } }
    }
}

/// Draws a frame by the photo's own steps: placed first, then coloured on eight bits as they are encoded.
final class FilmCompositor: NSObject, AVVideoCompositing, @unchecked Sendable {
    enum Failure: Error { case noFrame }

    private static let pixels: [String: any Sendable] = [
        kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
        kCVPixelBufferMetalCompatibilityKey as String: true,
    ]
    /// No colour management: the numbers in a frame are moved, never converted.
    private static let gpu = CIContext(options: [
        .workingColorSpace: NSNull(), .outputColorSpace: NSNull(), .cacheIntermediates: false,
    ])

    let sourcePixelBufferAttributes: [String: any Sendable]? = pixels
    let requiredPixelBufferAttributesForRenderContext: [String: any Sendable] = pixels
    private let queue = DispatchQueue(label: "org.centraid.film-frames", qos: .userInitiated)

    func renderContextChanged(_: AVVideoCompositionRenderContext) {}

    func startRequest(_ request: AVAsynchronousVideoCompositionRequest) {
        queue.async {
            autoreleasepool {
                guard let look = request.videoCompositionInstruction as? FilmLook,
                      let frame = request.sourceFrame(byTrackID: look.track),
                      let made = request.renderContext.newPixelBuffer() else {
                    request.finish(with: Failure.noFrame)
                    return
                }
                Self.draw(frame, look, onto: made)
                request.finish(withComposedVideoFrame: made)
            }
        }
    }

    static func draw(_ frame: CVPixelBuffer, _ look: FilmLook, onto made: CVPixelBuffer) {
        let high = CGFloat(CVPixelBufferGetHeight(frame))
        let width = CVPixelBufferGetWidth(made)
        let height = CVPixelBufferGetHeight(made)
        let up = CGAffineTransform(a: 1, b: 0, c: 0, d: -1, tx: 0, ty: high)
        let down = CGAffineTransform(a: 1, b: 0, c: 0, d: -1, tx: 0, ty: CGFloat(height))
        let placed = up.concatenating(look.placed).concatenating(down)
        let picture = CIImage(cvPixelBuffer: frame, options: [.colorSpace: NSNull()])
            .clampedToExtent()
            .transformed(by: placed, highQualityDownsample: true)
        let area = CGRect(x: 0, y: 0, width: width, height: height)
        gpu.render(picture, to: made, bounds: area, colorSpace: nil)
        let colours = look.colours
        guard !colours.unchanged, CVPixelBufferLockBaseAddress(made, []) == kCVReturnSuccess else { return }
        defer { CVPixelBufferUnlockBaseAddress(made, []) }
        guard let base = CVPixelBufferGetBaseAddress(made) else { return }
        colours.colour(base, width: width, height: height, rowBytes: CVPixelBufferGetBytesPerRow(made), blueFirst: true)
    }
}

extension AVMutableVideoComposition {
    /// A picture of `size` for each frame of the video, at the times the video has them.
    static func film(_ facts: FilmFacts, size: CGSize) -> AVMutableVideoComposition {
        let made = AVMutableVideoComposition()
        made.renderSize = size
        made.frameDuration = facts.frame
        made.sourceTrackIDForFrameTiming = facts.track
        return made
    }

    /// Placed by the phone's own steps, in the video's own colours and range.
    static func film(
        _ facts: FilmFacts, size: CGSize, placed: CGAffineTransform, over track: AVAssetTrack
    ) -> AVMutableVideoComposition {
        let layer = AVMutableVideoCompositionLayerInstruction(assetTrack: track)
        layer.setTransform(placed, at: .zero)
        let always = AVMutableVideoCompositionInstruction()
        always.timeRange = CMTimeRange(start: .zero, duration: .positiveInfinity)
        always.layerInstructions = [layer]
        let made = film(facts, size: size)
        made.instructions = [always]
        return made
    }

    /// Placed and coloured, in the standard range.
    static func film(_ facts: FilmFacts, size: CGSize, look: FilmLook) -> AVMutableVideoComposition {
        let made = film(facts, size: size)
        made.customVideoCompositorClass = FilmCompositor.self
        made.colorPrimaries = AVVideoColorPrimaries_ITU_R_709_2
        made.colorTransferFunction = AVVideoTransferFunction_ITU_R_709_2
        made.colorYCbCrMatrix = AVVideoYCbCrMatrix_ITU_R_709_2
        made.instructions = [look]
        return made
    }
}
