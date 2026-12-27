import Observation
import SwiftUI

#if canImport(UIKit)
import AVFoundation
import Photos
import UIKit
#endif

struct PhotoContentLocation: Equatable, Sendable {
    var path: String?
    var assetIdentifier: String?
    var videoMediaType: String? = nil
}

struct ContentImage: View {
    var path: String? = nil
    var assetIdentifier: String? = nil
    var videoMediaType: String?
    var onVideoDuration: ((String) -> Void)?
    var targetEdge: CGFloat = 768
    /// Fitted whole, for a document's page at the head of its page; filled and clipped otherwise.
    var fit = false
    /// A hairline around a white page, which nothing else sets off from a white card.
    var edged = false
    var placeholderIcon: String?

    private struct Source: Equatable {
        let path: String?
        let asset: String?
        let videoMediaType: String?
        let edge: CGFloat
        let generation: Int
    }

    @State private var loaded: (source: Source, image: UIImage)?
    @Environment(\.displayScale) private var displayScale
    @Environment(\.scenePhase) private var scenePhase

    var body: some View {
        #if canImport(UIKit)
        let source = scenePhase == .active ? Source(
            path: path, asset: assetIdentifier, videoMediaType: videoMediaType,
            edge: assetIdentifier == nil ? 0 : (targetEdge * displayScale).rounded(.up),
            generation: ImageCache.shared.generation
        ) : nil
        Group {
            if let loaded, loaded.source == source {
                Image(uiImage: loaded.image)
                    .resizable()
                    .aspectRatio(contentMode: fit ? .fit : .fill)
                    .overlay { if edged { Rectangle().strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline) } }
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            } else if let placeholderIcon {
                CentraidIconView(iconKey: placeholderIcon, tint: Surface.meta, size: 28)
                    .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse)
                    .background(Surface.fill, in: RoundedRectangle(cornerRadius: CentraidScale.cardRadius))
            } else {
                Color.clear
            }
        }
        .task(id: source) {
            guard !Task.isCancelled else { return }
            loaded = nil
            guard let source else { return }
            var image: UIImage?
            if let asset = source.asset, !asset.isEmpty {
                image = await ImageCache.shared.image(forAsset: asset, targetEdge: source.edge)
            }
            guard !Task.isCancelled, source.generation == ImageCache.shared.generation else { return }
            if image == nil, let path = source.path {
                if let type = source.videoMediaType, source.asset == nil {
                    let poster = await ImageCache.shared.videoPoster(at: path, mediaType: type)
                    guard !Task.isCancelled, source.generation == ImageCache.shared.generation else { return }
                    image = poster?.image
                    onVideoDuration?(poster?.duration ?? "")
                } else {
                    image = await ImageCache.shared.image(at: path)
                }
            }
            guard !Task.isCancelled, source.generation == ImageCache.shared.generation, let image else { return }
            loaded = (source, image)
        }
        .onChange(of: scenePhase) { _, phase in
            if phase != .active { ImageCache.shared.clear() }
        }
        .onDisappear { loaded = nil }
        #else
        Color.clear
        #endif
    }
}

#if canImport(UIKit)
/// Decoded pictures, by path or PhotoKit asset and requested size.
///
/// Shared store paths reuse one decode, and PhotoKit thumbnails share one decode per size.
@MainActor
@Observable
final class ImageCache: NSObject, PHPhotoLibraryChangeObserver {
    static let shared = ImageCache()

    private enum PhotoKitStartup {
        case idle, starting(PhotoImageRequest), started
    }

    private let cache = NSCache<NSString, UIImage>()
    private let posters = NSCache<NSString, VideoPoster>()
    private let files = DispatchQueue(label: "org.centraid.image-files", qos: .userInitiated)
    private let assets = PhotoAssetLookup<PHAsset>.library()
    @ObservationIgnored private var photoKit: PhotoKitStartup = .idle
    @ObservationIgnored private var observedAccess: PHAuthorizationStatus?
    @ObservationIgnored private var hasContents = false
    private(set) var generation = 0

    private override init() {
        super.init()
        // `NSCache` drops decoded pictures under memory pressure; count and cost
        // limits keep a scroll's working set bounded before that point.
        posters.countLimit = 24
        posters.totalCostLimit = 8 * 1_024 * 1_024
        cache.countLimit = 100
        cache.totalCostLimit = 32 * 1_024 * 1_024
    }

    final class VideoPoster: Sendable {
        let image: UIImage
        let duration: String

        private init(image: UIImage, duration: String) {
            self.image = image
            self.duration = duration
        }

        nonisolated static func load(path: String, mediaType: String) async -> VideoPoster? {
            let asset = AVURLAsset(url: URL(fileURLWithPath: path), options: [AVURLAssetOverrideMIMETypeKey: mediaType])
            let reader = AVAssetImageGenerator(asset: asset)
            reader.maximumSize = CGSize(width: 360, height: 360)
            reader.appliesPreferredTrackTransform = true
            guard !Task.isCancelled, let frame = try? await reader.image(at: .zero), !Task.isCancelled else { return nil }
            let seconds = (try? await asset.load(.duration))?.seconds ?? 0
            let clock = seconds.isFinite && seconds > 0 && seconds < Double(Int64.max)
                ? MediaClock.of(seconds: seconds.rounded()) : ""
            return VideoPoster(image: UIImage(cgImage: frame.image), duration: clock)
        }
    }

    func videoPoster(at path: String, mediaType: String) async -> VideoPoster? {
        guard !Task.isCancelled else { return nil }
        hasContents = true
        if let cached = posters.object(forKey: path as NSString) { return cached }
        let started = generation
        guard let poster = await VideoPoster.load(path: path, mediaType: mediaType),
              !Task.isCancelled, started == generation else { return nil }
        posters.setObject(poster, forKey: path as NSString, cost: Self.cost(of: poster.image))
        return poster
    }

    func image(at path: String) async -> UIImage? {
        guard !Task.isCancelled else { return nil }
        hasContents = true
        let key = path as NSString
        if let cached = cache.object(forKey: key) { return cached }
        let started = generation
        let request = PhotoImageRequest()
        let image: UIImage? = await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                request.install(continuation)
                files.async {
                    guard request.pending else { return }
                    // Content addresses have no extension. Sniff the bytes, including PDF covers.
                    let data = try? Data(contentsOf: URL(fileURLWithPath: path))
                    guard request.pending else { return }
                    request.finish(data.flatMap { Self.firstPage(ofPDF: $0) ?? UIImage(data: $0) })
                }
            }
        } onCancel: {
            request.cancel()
        }
        guard !Task.isCancelled, started == generation, let image else { return nil }
        cache.setObject(image, forKey: key, cost: Self.cost(of: image))
        return image
    }

    func clear() {
        guard hasContents else { return }
        if observedAccess != nil {
            PHPhotoLibrary.shared().unregisterChangeObserver(self)
            observedAccess = nil
        }
        hasContents = false
        generation &+= 1
        if case .starting(let first) = photoKit { first.cancel() }
        assets.clear()
        posters.removeAllObjects()
        cache.removeAllObjects()
    }

    nonisolated func photoLibraryDidChange(_ changeInstance: PHChange) {
        Task { @MainActor in
            if self.observedAccess != nil { self.clear() }
        }
    }

    func image(forAsset identifier: String, targetEdge: CGFloat) async -> UIImage? {
        guard !Task.isCancelled, !identifier.isEmpty else { return nil }
        let access = PHPhotoLibrary.authorizationStatus(for: .readWrite)
        if let observedAccess, observedAccess != access { clear() }
        guard access == .authorized || access == .limited else { return nil }
        if observedAccess == nil {
            PHPhotoLibrary.shared().register(self)
            observedAccess = access
        }
        hasContents = true
        let started = generation
        let edge = min(max(1, Int(targetEdge.rounded(.up))), 2_048)
        let key: String
        let image: UIImage?
        if case .idle = photoKit {
            // PhotoKit's first decode is expensive. Start it on the worker without
            // waiting for the main actor to finish drawing the first screen.
            let request = PhotoImageRequest()
            photoKit = .starting(request)
            defer { photoKit = .started }
            guard let first = await Self.firstImage(identifier, edge: edge, access: access, request: request) else { return nil }
            (key, image) = first
        } else {
            guard let asset = await assets.asset(identifier, access: access),
                  !Task.isCancelled, started == generation else { return nil }
            key = Self.key(identifier, asset: asset, edge: edge)
            if let cached = cache.object(forKey: key as NSString) { return cached }
            image = await PhotoImageRequest().image(for: asset, edge: edge)
        }
        guard let image, !Task.isCancelled, started == generation,
              let current = await assets.asset(identifier, access: access, refresh: true),
              !Task.isCancelled, started == generation,
              PHPhotoLibrary.authorizationStatus(for: .readWrite) == access,
              Self.key(identifier, asset: current, edge: edge) == key else { return nil }
        cache.setObject(image, forKey: key as NSString, cost: Self.cost(of: image))
        return image
    }

    nonisolated private static func firstImage(
        _ id: String, edge: Int, access: PHAuthorizationStatus, request: PhotoImageRequest
    ) async -> (String, UIImage)? {
        guard request.pending, !Task.isCancelled,
              let asset = await PhotoAssetLookup<PHAsset>.snapshots(for: [id])[id],
              request.pending, !Task.isCancelled,
              PHPhotoLibrary.authorizationStatus(for: .readWrite) == access else { return nil }
        let key = key(id, asset: asset, edge: edge)
        guard let image = await request.image(for: asset, edge: edge) else { return nil }
        return (key, image)
    }

    nonisolated private static func key(_ id: String, asset: PHAsset, edge: Int) -> String {
        let version = "\(asset.modificationDate?.timeIntervalSince1970 ?? 0):\(asset.pixelWidth)x\(asset.pixelHeight)"
        return "photo-library:\(id):\(version):\(edge)"
    }

    private static func cost(of image: UIImage) -> Int {
        guard let cgImage = image.cgImage else { return 0 }
        return cgImage.bytesPerRow * cgImage.height
    }

    /// A PDF's first page on white, a document's face where a photograph's would be.
    nonisolated static func firstPage(ofPDF data: Data, longest: CGFloat = 1200) -> UIImage? {
        guard data.starts(with: Array("%PDF".utf8)),
              let provider = CGDataProvider(data: data as CFData),
              let document = CGPDFDocument(provider),
              let page = document.page(at: 1)
        else { return nil }
        let box = page.getBoxRect(.cropBox)
        guard box.width > 0, box.height > 0 else { return nil }
        let scale = longest / max(box.width, box.height)
        let size = CGSize(width: (box.width * scale).rounded(), height: (box.height * scale).rounded())
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        return UIGraphicsImageRenderer(size: size, format: format).image { context in
            UIColor.white.setFill()
            context.fill(CGRect(origin: .zero, size: size))
            let cg = context.cgContext
            cg.translateBy(x: 0, y: size.height)
            cg.scaleBy(x: scale, y: -scale)
            cg.translateBy(x: -box.minX, y: -box.minY)
            cg.drawPDFPage(page)
        }
    }
}

// The lock protects all state. Completion and cancellation take the continuation exactly once and resume outside the lock.
final class PhotoImageRequest: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<UIImage?, Never>?
    private var requestID: PHImageRequestID?
    private var cancelRequest: (@Sendable (PHImageRequestID) -> Void)?
    private var completed = false

    var pending: Bool { lock.withLock { !completed } }

    func image(
        for asset: PHAsset, edge: Int, isolation: isolated (any Actor)? = #isolation
    ) async -> UIImage? {
        let options = PHImageRequestOptions()
        options.deliveryMode = .highQualityFormat
        options.resizeMode = .fast
        options.isNetworkAccessAllowed = false
        let manager = PHImageManager.default()
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                self.install(continuation)
                guard self.pending else { return }
                let id = manager.requestImage(
                    for: asset,
                    targetSize: CGSize(width: edge, height: edge),
                    contentMode: .aspectFit,
                    options: options
                ) { @Sendable image, info in
                    guard info?[PHImageResultIsDegradedKey] as? Bool != true else { return }
                    self.finish(image)
                }
                self.setRequestID(id) { requestID in
                    Task { @MainActor in PHImageManager.default().cancelImageRequest(requestID) }
                }
            }
        } onCancel: {
            self.cancel()
        }
    }

    func install(_ continuation: CheckedContinuation<UIImage?, Never>) {
        lock.lock()
        let finishNow = completed
        if !finishNow { self.continuation = continuation }
        lock.unlock()
        if finishNow { continuation.resume(returning: nil) }
    }

    func setRequestID(_ id: PHImageRequestID, cancel: @escaping @Sendable (PHImageRequestID) -> Void) {
        lock.lock()
        let cancelNow = completed
        if !cancelNow {
            requestID = id
            cancelRequest = cancel
        }
        lock.unlock()
        if cancelNow { cancel(id) }
    }

    func finish(_ image: UIImage?) {
        lock.lock()
        guard !completed else { lock.unlock(); return }
        completed = true
        let continuation = continuation
        self.continuation = nil
        lock.unlock()
        continuation?.resume(returning: image)
    }

    func cancel() {
        lock.lock()
        guard !completed else { lock.unlock(); return }
        completed = true
        let continuation = continuation
        let requestID = requestID
        let cancelRequest = cancelRequest
        self.continuation = nil
        self.requestID = nil
        self.cancelRequest = nil
        lock.unlock()
        if let requestID { cancelRequest?(requestID) }
        continuation?.resume(returning: nil)
    }
}
#endif
