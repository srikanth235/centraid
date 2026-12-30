import Observation
import Photos
import SwiftUI

/// A small upright copy of a photo, coloured by the same steps as the saved file.
struct PhotoPreviewPixels: @unchecked Sendable {
    let width: Int
    let height: Int
    private let own: CGImage
    private let bytes: Data

    init?(_ image: CGImage) {
        guard image.width > 0, image.height > 0, let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        width = image.width
        height = image.height
        own = image
        var bytes = Data(count: width * 4 * height)
        let area = CGRect(x: 0, y: 0, width: width, height: height)
        let drawn = bytes.withUnsafeMutableBytes { pixels in
            guard let context = PhotoPixels.context(
                pixels.baseAddress, width: area.size.pixelsWide, rows: area.size.pixelsHigh,
                rowBytes: area.size.pixelsWide * 4, space: space
            ) else { return false }
            context.setFillColor(gray: 1, alpha: 1)
            context.fill(area)
            context.draw(image, in: area)
            return true
        }
        guard drawn else { return nil }
        self.bytes = bytes
    }

    func coloured(_ colours: PhotoColours) -> CGImage? {
        if colours.unchanged, own.alphaInfo == .none || own.alphaInfo == .noneSkipLast || own.alphaInfo == .noneSkipFirst {
            return own
        }
        var copy = bytes
        let rowBytes = width * 4
        copy.withUnsafeMutableBytes { pixels in
            guard let base = pixels.baseAddress else { return }
            colours.colour(base, width: width, height: height, rowBytes: rowBytes)
        }
        guard let provider = CGDataProvider(data: copy as CFData), let space = CGColorSpace(name: CGColorSpace.sRGB)
        else { return nil }
        return CGImage(
            width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: rowBytes, space: space,
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue), provider: provider,
            decode: nil, shouldInterpolate: true, intent: .defaultIntent
        )
    }

    func brightness() -> [UInt32] {
        bytes.withUnsafeBytes { pixels in
            pixels.baseAddress.map {
                PhotoColours.brightness($0, width: width, height: height, rowBytes: width * 4)
            } ?? []
        }
    }

    /// The photo at `place`, no longer than `edge`.
    @MainActor
    static func load(_ place: PhotoContentLocation, edge: Int) async -> PhotoPreviewPixels? {
        if place.videoMediaType != nil {
            guard let film = await FilmSource.asset(at: place) else { return nil }
            return await FilmSource.firstFrame(of: film, edge: edge).flatMap(Self.init)
        }
        if let asset = place.assetIdentifier,
           let image = await ImageCache.shared.image(forAsset: asset, targetEdge: CGFloat(edge)) {
            return await Task.detached(priority: .userInitiated) { upright(image).flatMap(Self.init) }.value
        }
        guard let path = place.path else { return nil }
        return await Task.detached(priority: .userInitiated) {
            PhotoEditRenderer.bounded(path: path, edge: edge).flatMap(Self.init)
        }.value
    }

    private nonisolated static func upright(_ image: UIImage) -> CGImage? {
        guard image.imageOrientation != .up else { return image.cgImage }
        let format = image.imageRendererFormat
        format.scale = 1
        let size = CGSize(width: image.size.width * image.scale, height: image.size.height * image.scale)
        return UIGraphicsImageRenderer(size: size, format: format).image { _ in
            image.draw(in: CGRect(origin: .zero, size: size))
        }.cgImage
    }
}

private extension CGSize {
    var pixelsWide: Int { Int(width) }
    var pixelsHigh: Int { Int(height) }
}

/// The photo being edited: loaded once, then coloured off the main actor, the newest wish first.
@MainActor
@Observable
final class PhotoEditPreview {
    private(set) var image: CGImage?
    private(set) var pixels: PhotoPreviewPixels?
    private(set) var failed = false
    @ObservationIgnored private var shown: PhotoColours?
    @ObservationIgnored private var wanted: PhotoColours?
    @ObservationIgnored private var working = false

    func load(_ place: PhotoContentLocation?, edge: Int) async {
        var found: PhotoPreviewPixels?
        if let place { found = await PhotoPreviewPixels.load(place, edge: edge) }
        guard !Task.isCancelled else { return }
        pixels = found
        failed = found == nil
        shown = nil
        if let wanted { show(wanted) }
    }

    func show(_ colours: PhotoColours) {
        wanted = colours
        guard !working, pixels != nil else { return }
        working = true
        Task { await catchUp() }
    }

    private func catchUp() async {
        defer { working = false }
        while let next = wanted, next != shown, let pixels {
            let made = await Task.detached(priority: .userInitiated) { pixels.coloured(next) }.value
            image = made ?? image
            shown = next
        }
    }
}

extension PhotoContentLocation {
    /// The photo's upright pixels as the phone's file or library says them.
    func measured() async -> PhotoEditPlan.Pixels? {
        if let assetIdentifier {
            let asset = PHAsset.fetchAssets(withLocalIdentifiers: [assetIdentifier], options: nil).firstObject
            return asset.map { PhotoEditPlan.Pixels(width: $0.pixelWidth, height: $0.pixelHeight) }
        }
        guard let path else { return nil }
        return await Task.detached { PhotoEditRenderer.measured(path: path) }.value
    }
}
