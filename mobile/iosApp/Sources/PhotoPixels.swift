import CoreGraphics
import Foundation
import ImageIO

/// A photo's pixels in a file the system pages in and out, so a whole decoded photo never counts
/// against the app's memory. The file has no name: it goes when this does, or when the app dies.
final class PhotoPixels: @unchecked Sendable {
    enum Failure: Error {
        case unreadable
        case storageFull
        case cancelled
    }

    static let bandRows = 256

    let size: PhotoEditPlan.Pixels
    let space: CGColorSpace
    let base: UnsafeMutableRawPointer
    var rowBytes: Int { size.width * 4 }
    private var length: Int { rowBytes * size.height }

    init(size: PhotoEditPlan.Pixels, space: CGColorSpace) throws {
        let name = FileManager.default.temporaryDirectory.appendingPathComponent("pixels-\(UUID().uuidString)")
        let file = open(name.path, O_RDWR | O_CREAT | O_EXCL, 0o600)
        guard file >= 0 else { throw Failure.unreadable }
        unlink(name.path)
        defer { close(file) }
        let length = size.width * 4 * size.height
        var wanted = fstore_t(
            fst_flags: UInt32(F_ALLOCATEALL), fst_posmode: F_PEOFPOSMODE, fst_offset: 0,
            fst_length: off_t(length), fst_bytesalloc: 0
        )
        guard fcntl(file, F_PREALLOCATE, &wanted) != -1, ftruncate(file, off_t(length)) == 0 else {
            throw Failure.storageFull
        }
        guard let mapped = mmap(nil, length, PROT_READ | PROT_WRITE, MAP_SHARED, file, 0), mapped != MAP_FAILED else {
            throw Failure.unreadable
        }
        self.size = size
        self.space = space
        base = mapped
    }

    deinit { munmap(base, length) }

    /// The photo as its file holds it, a few rows at a time.
    static func read(
        _ source: CGImageSource, keepsSpace: Bool, stopped: () -> Bool
    ) throws -> (pixels: PhotoPixels, orientation: Int) {
        let whole = [kCGImageSourceShouldCache: false] as CFDictionary
        guard let image = CGImageSourceCreateImageAtIndex(source, 0, whole), image.width > 0, image.height > 0 else {
            throw Failure.unreadable
        }
        let looks = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
        let orientation = (looks?[kCGImagePropertyOrientation] as? NSNumber)?.intValue ?? 1
        let size = PhotoEditPlan.Pixels(width: image.width, height: image.height)
        let pixels = try PhotoPixels(size: size, space: space(of: image, kept: keepsSpace))
        for top in stride(from: 0, to: size.height, by: bandRows) {
            guard !stopped() else { throw Failure.cancelled }
            let rows = min(bandRows, size.height - top)
            let area = CGRect(x: 0, y: top, width: size.width, height: rows)
            let drawn: Bool = autoreleasepool {
                guard let band = image.cropping(to: area), let context = pixels.context(top: top, rows: rows) else {
                    return false
                }
                let place = CGRect(x: 0, y: 0, width: size.width, height: rows)
                context.setFillColor(gray: 1, alpha: 1)
                context.fill(place)
                context.interpolationQuality = .none
                context.draw(band, in: place)
                return true
            }
            guard drawn else { throw Failure.unreadable }
        }
        return (pixels, orientation)
    }

    static func space(of image: CGImage, kept: Bool) -> CGColorSpace {
        if kept, let own = image.colorSpace, own.model == .rgb, own.supportsOutput { return own }
        return CGColorSpace(name: CGColorSpace.sRGB)!
    }

    func context(top: Int, rows: Int) -> CGContext? {
        Self.context(
            base.advanced(by: top * rowBytes), width: size.width, rows: rows, rowBytes: rowBytes, space: space
        )
    }

    static func context(
        _ data: UnsafeMutableRawPointer?, width: Int, rows: Int, rowBytes: Int, space: CGColorSpace
    ) -> CGContext? {
        CGContext(
            data: data, width: width, height: rows, bitsPerComponent: 8, bytesPerRow: rowBytes, space: space,
            bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
        )
    }

    /// Reads the mapped file in place and keeps it mapped for as long as the image is used.
    func image() -> CGImage? {
        let kept = Unmanaged.passRetained(self)
        guard let provider = CGDataProvider(
            dataInfo: kept.toOpaque(), data: base, size: length,
            releaseData: { info, _, _ in
                if let info { Unmanaged<PhotoPixels>.fromOpaque(info).release() }
            }
        ) else {
            kept.release()
            return nil
        }
        return CGImage(
            width: size.width, height: size.height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: rowBytes,
            space: space, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
            provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent
        )
    }
}

/// Draws the finished frame from the top down, a few rows at a time, as an encoder asks for them.
final class PhotoBands {
    let size: PhotoEditPlan.Pixels
    let space: CGColorSpace
    private let image: CGImage
    private let placed: CGAffineTransform
    private let whole: Bool
    private let colours: PhotoColours
    private let marks: [PhotoMark]
    private let stopped: () -> Bool
    private let data: UnsafeMutableRawPointer
    private let context: CGContext
    private let rowBytes: Int
    private var next = 0
    private var held = 0..<0
    private(set) var failed = false

    init?(
        _ pixels: PhotoPixels, placed: CGAffineTransform, finished: PhotoEditPlan.Pixels,
        colours: PhotoColours, marks: [PhotoMark], stopped: @escaping () -> Bool
    ) {
        guard let image = pixels.image() else { return nil }
        let rowBytes = finished.width * 4
        let data = UnsafeMutableRawPointer.allocate(byteCount: rowBytes * PhotoPixels.bandRows, alignment: 64)
        guard let context = PhotoPixels.context(
            data, width: finished.width, rows: PhotoPixels.bandRows, rowBytes: rowBytes, space: pixels.space
        ) else {
            data.deallocate()
            return nil
        }
        self.image = image
        self.placed = placed
        self.colours = colours
        self.marks = marks
        self.stopped = stopped
        self.data = data
        self.context = context
        self.rowBytes = rowBytes
        size = finished
        space = pixels.space
        whole = [placed.a, placed.b, placed.c, placed.d].allSatisfy { abs($0) == 1 || $0 == 0 }
    }

    deinit { data.deallocate() }

    private func draw(from top: Int) {
        let rows = min(PhotoPixels.bandRows, size.height - top)
        context.saveGState()
        context.setFillColor(gray: 1, alpha: 1)
        context.fill(CGRect(x: 0, y: 0, width: size.width, height: PhotoPixels.bandRows))
        context.concatenate(CGAffineTransform(
            a: 1, b: 0, c: 0, d: -1, tx: 0, ty: CGFloat(PhotoPixels.bandRows + top)
        ))
        context.saveGState()
        context.interpolationQuality = whole ? .none : .high
        context.setShouldAntialias(false)
        context.concatenate(placed)
        context.translateBy(x: 0, y: CGFloat(image.height))
        context.scaleBy(x: 1, y: -1)
        context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        context.restoreGState()
        colours.colour(data, width: size.width, height: rows, rowBytes: rowBytes)
        PhotoMark.draw(marks, in: context, over: size.size)
        context.restoreGState()
        held = top..<(top + rows)
    }

    func read(into target: UnsafeMutableRawPointer, count: Int) -> Int {
        let total = rowBytes * size.height
        var written = 0
        while written < count, next < total {
            let row = next / rowBytes
            if !held.contains(row) {
                if failed || stopped() {
                    failed = true
                    return 0
                }
                autoreleasepool { draw(from: row / PhotoPixels.bandRows * PhotoPixels.bandRows) }
            }
            let start = next - held.lowerBound * rowBytes
            let some = min(count - written, held.count * rowBytes - start)
            target.advanced(by: written).copyMemory(from: data.advanced(by: start), byteCount: some)
            written += some
            next += some
        }
        return written
    }

    func skip(_ count: Int) -> Int {
        let some = min(count, rowBytes * size.height - next)
        next += some
        return some
    }

    func rewind() { next = 0 }

    func write(to file: URL, quality: Double) -> Bool {
        var calls = CGDataProviderSequentialCallbacks(
            version: 0,
            getBytes: { info, target, count in
                info.map { Unmanaged<PhotoBands>.fromOpaque($0).takeUnretainedValue().read(into: target, count: count) } ?? 0
            },
            skipForward: { info, count in
                info.map { off_t(Unmanaged<PhotoBands>.fromOpaque($0).takeUnretainedValue().skip(Int(count))) } ?? 0
            },
            rewind: { info in info.map { Unmanaged<PhotoBands>.fromOpaque($0).takeUnretainedValue().rewind() } },
            releaseInfo: { info in info.map { Unmanaged<PhotoBands>.fromOpaque($0).release() } }
        )
        let kept = Unmanaged.passRetained(self)
        guard let provider = CGDataProvider(sequentialInfo: kept.toOpaque(), callbacks: &calls) else {
            kept.release()
            return false
        }
        guard let finished = CGImage(
            width: size.width, height: size.height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: rowBytes,
            space: space, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
            provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent
        ), let target = CGImageDestinationCreateWithURL(file as CFURL, "public.jpeg" as CFString, 1, nil) else {
            return false
        }
        CGImageDestinationAddImage(target, finished, [
            kCGImageDestinationLossyCompressionQuality: quality
        ] as CFDictionary)
        return CGImageDestinationFinalize(target) && !failed
    }
}
