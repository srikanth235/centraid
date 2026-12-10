import SwiftUI

#if canImport(UIKit)
import Photos
import UIKit
#endif

struct PhotoContentLocation: Equatable, Sendable {
    var path: String?
    var assetIdentifier: String?
}

/// A picture from the vault's store or the phone's PhotoKit library.
///
/// Store content stays a path rather than bytes. An original still held only by
/// PhotoKit is requested there at the size the view needs, without a temp copy.
///
/// **Decoded once, kept briefly.** A SwiftUI body runs on every layout pass,
/// and `UIImage(contentsOfFile:)` decodes the file every time it is called — a
/// four-cell mosaic re-decoding four PNGs on each pass is four decodes per
/// frame. `NSCache` is the right shape for this and not a dictionary: it is
/// purged under memory pressure, which is exactly the trade a thumbnail wants.
///
/// An unavailable store path or library asset leaves the caller's placeholder visible.
struct ContentImage: View {
    var path: String? = nil
    var assetIdentifier: String? = nil
    var targetEdge: CGFloat = 768
    /// Fitted whole, for a document's page at the head of its page; filled and clipped otherwise.
    var fit = false

    @State private var libraryImage: UIImage?
    @State private var libraryRefresh = 0
    @Environment(\.displayScale) private var displayScale
    @Environment(\.scenePhase) private var scenePhase

    var body: some View {
        #if canImport(UIKit)
        Group {
            if let image = path.flatMap({ ImageCache.shared.image(at: $0) }) ?? libraryImage {
                Image(uiImage: image)
                    .resizable()
                    .aspectRatio(contentMode: fit ? .fit : .fill)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            } else {
                Color.clear
            }
        }
        .task(id: "\(assetIdentifier ?? ""):\(libraryRefresh)") {
            guard let assetIdentifier, !assetIdentifier.isEmpty else {
                libraryImage = nil
                return
            }
            libraryImage = nil
            let image = await ImageCache.shared.image(
                forAsset: assetIdentifier,
                targetEdge: targetEdge * displayScale
            )
            guard !Task.isCancelled, self.assetIdentifier == assetIdentifier else { return }
            libraryImage = image
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active {
                libraryRefresh &+= 1
            } else {
                libraryImage = nil
                ImageCache.shared.clear()
            }
        }
        .onDisappear {
            libraryImage = nil
        }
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
final class ImageCache {
    static let shared = ImageCache()

    private let cache = NSCache<NSString, UIImage>()

    private init() {
        // `NSCache` drops decoded pictures under memory pressure; count and cost
        // limits keep a scroll's working set bounded before that point.
        cache.countLimit = 100
        cache.totalCostLimit = 32 * 1_024 * 1_024
    }

    func image(at path: String) -> UIImage? {
        let key = path as NSString
        if let cached = cache.object(forKey: key) { return cached }
        // FROM DATA, NOT FROM THE PATH. `UIImage(contentsOfFile:)` leans on the
        // path EXTENSION to choose a decoder, and a content-addressed file is
        // named by its digest and has none — so it returns nil for every
        // photograph in the store, silently, and the mosaic draws four empty
        // cells over bytes that are sitting right there. `UIImage(data:)`
        // sniffs the bytes, which is the only thing that can be right when the
        // name is a hash.
        guard let data = try? Data(contentsOf: URL(fileURLWithPath: path)),
              let image = Self.firstPage(ofPDF: data) ?? UIImage(data: data)
        else { return nil }
        cache.setObject(image, forKey: key, cost: Self.cost(of: image))
        return image
    }

    func clear() {
        cache.removeAllObjects()
    }

    func image(forAsset identifier: String, targetEdge: CGFloat) async -> UIImage? {
        let edge = min(max(1, Int(targetEdge.rounded(.up))), 2_048)
        guard Self.canReadPhotoLibrary,
              let asset = PHAsset.fetchAssets(withLocalIdentifiers: [identifier], options: nil).firstObject else {
            return nil
        }
        let version = "\(asset.modificationDate?.timeIntervalSince1970 ?? 0):\(asset.pixelWidth)x\(asset.pixelHeight)"
        let key = "photo-library:\(identifier):\(version):\(edge)" as NSString
        if let cached = cache.object(forKey: key) { return cached }
        let options = PHImageRequestOptions()
        options.deliveryMode = .highQualityFormat
        options.resizeMode = .fast
        options.isNetworkAccessAllowed = false
        let manager = PHImageManager.default()
        let request = PhotoImageRequest()
        let image: UIImage? = await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                request.install(continuation)
                let id = manager.requestImage(
                    for: asset,
                    targetSize: CGSize(width: edge, height: edge),
                    contentMode: .aspectFit,
                    options: options
                ) { image, info in
                    guard info?[PHImageResultIsDegradedKey] as? Bool != true else { return }
                    request.finish(image)
                }
                request.setRequestID(id) { requestID in
                    Task { @MainActor in PHImageManager.default().cancelImageRequest(requestID) }
                }
            }
        } onCancel: {
            request.cancel()
        }
        guard !Task.isCancelled, Self.canReadPhotoLibrary,
              let current = PHAsset.fetchAssets(withLocalIdentifiers: [identifier], options: nil).firstObject,
              "\(current.modificationDate?.timeIntervalSince1970 ?? 0):\(current.pixelWidth)x\(current.pixelHeight)" == version,
              let image else { return nil }
        cache.setObject(image, forKey: key, cost: Self.cost(of: image))
        return image
    }

    private static var canReadPhotoLibrary: Bool {
        let status = PHPhotoLibrary.authorizationStatus(for: .readWrite)
        return status == .authorized || status == .limited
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

final class PhotoImageRequest: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<UIImage?, Never>?
    private var requestID: PHImageRequestID?
    private var cancelRequest: (@Sendable (PHImageRequestID) -> Void)?
    private var completed = false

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
