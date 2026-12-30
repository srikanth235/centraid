import Accelerate
import CoreGraphics
import CoreText
import Foundation

/// The steps of `RoomPhotoColours` in room.proto, shared by the preview and the saved file.
struct PhotoEditPlan: Equatable, Sendable {
    struct Crop: Equatable, Sendable {
        var x = 0
        var y = 0
        var w = 1_000
        var h = 1_000
    }

    struct Pixels: Equatable, Sendable {
        var width: Int
        var height: Int

        var size: CGSize { CGSize(width: width, height: height) }
    }

    static let mostPixels = 24_000_000.0

    var quarters = 0
    var straighten = 0
    var flipped = false
    var crop = Crop()

    static func bounded(_ photo: Pixels) -> Pixels {
        let count = Double(photo.width) * Double(photo.height)
        guard count > mostPixels else { return photo }
        let scale = (mostPixels / count).squareRoot()
        return Pixels(
            width: max(1, Int(Double(photo.width) * scale)),
            height: max(1, Int(Double(photo.height) * scale))
        )
    }

    func turned(_ size: CGSize) -> CGSize {
        quarters % 2 == 0 ? size : CGSize(width: size.height, height: size.width)
    }

    func cropped(_ photo: Pixels) -> CGRect {
        let frame = turned(photo.size)
        func edge(_ milli: Int, _ side: CGFloat) -> Int { (milli * Int(side) + 500) / 1_000 }
        let left = edge(crop.x, frame.width)
        let top = edge(crop.y, frame.height)
        let width = min(max(edge(crop.w, frame.width), 1), Int(frame.width))
        let height = min(max(edge(crop.h, frame.height), 1), Int(frame.height))
        return CGRect(
            x: min(left, Int(frame.width) - width),
            y: min(top, Int(frame.height) - height),
            width: width,
            height: height
        )
    }

    func saved(_ photo: Pixels, video: Bool) -> Pixels {
        let kept = cropped(video ? photo : Self.bounded(photo))
        let size = Pixels(width: Int(kept.width), height: Int(kept.height))
        guard video else { return size }
        return Pixels(width: max(2, size.width / 2 * 2), height: max(2, size.height / 2 * 2))
    }

    /// The upright photo of `size` onto its whole turned frame, both measured down from the top.
    func turning(_ size: CGSize) -> CGAffineTransform {
        let frame = turned(size)
        var placed = CGAffineTransform.identity
        if flipped {
            placed = placed.concatenating(CGAffineTransform(a: -1, b: 0, c: 0, d: 1, tx: size.width, ty: 0))
        }
        let quarter: CGAffineTransform = switch quarters % 4 {
        case 1: CGAffineTransform(a: 0, b: 1, c: -1, d: 0, tx: size.height, ty: 0)
        case 2: CGAffineTransform(a: -1, b: 0, c: 0, d: -1, tx: size.width, ty: size.height)
        case 3: CGAffineTransform(a: 0, b: -1, c: 1, d: 0, tx: 0, ty: size.width)
        default: .identity
        }
        placed = placed.concatenating(quarter)
        guard straighten != 0, frame.width > 0, frame.height > 0 else { return placed }
        let angle = CGFloat(straighten) * .pi / 180
        let longer = max(frame.width / frame.height, frame.height / frame.width)
        let grown = cos(abs(angle)) + sin(abs(angle)) * longer
        return placed
            .concatenating(CGAffineTransform(translationX: -frame.width / 2, y: -frame.height / 2))
            .concatenating(CGAffineTransform(rotationAngle: angle))
            .concatenating(CGAffineTransform(scaleX: grown, y: grown))
            .concatenating(CGAffineTransform(translationX: frame.width / 2, y: frame.height / 2))
    }

    /// The upright photo onto the finished frame of `finished`.
    func placement(_ photo: Pixels, onto finished: Pixels) -> CGAffineTransform {
        let small = Self.bounded(photo)
        let kept = cropped(small)
        return CGAffineTransform(
            scaleX: CGFloat(small.width) / CGFloat(photo.width),
            y: CGFloat(small.height) / CGFloat(photo.height)
        )
        .concatenating(turning(small.size))
        .concatenating(CGAffineTransform(translationX: -kept.minX, y: -kept.minY))
        .concatenating(CGAffineTransform(
            scaleX: CGFloat(finished.width) / kept.width, y: CGFloat(finished.height) / kept.height
        ))
    }

    /// The pixels as the file holds them onto the upright photo, for an EXIF orientation of 1 to 8.
    static func upright(_ orientation: Int, stored: Pixels) -> (transform: CGAffineTransform, photo: Pixels) {
        let width = CGFloat(stored.width)
        let height = CGFloat(stored.height)
        let sideways = Pixels(width: stored.height, height: stored.width)
        return switch orientation {
        case 2: (CGAffineTransform(a: -1, b: 0, c: 0, d: 1, tx: width, ty: 0), stored)
        case 3: (CGAffineTransform(a: -1, b: 0, c: 0, d: -1, tx: width, ty: height), stored)
        case 4: (CGAffineTransform(a: 1, b: 0, c: 0, d: -1, tx: 0, ty: height), stored)
        case 5: (CGAffineTransform(a: 0, b: 1, c: 1, d: 0, tx: 0, ty: 0), sideways)
        case 6: (CGAffineTransform(a: 0, b: 1, c: -1, d: 0, tx: height, ty: 0), sideways)
        case 7: (CGAffineTransform(a: 0, b: -1, c: -1, d: 0, tx: height, ty: width), sideways)
        case 8: (CGAffineTransform(a: 0, b: -1, c: 1, d: 0, tx: 0, ty: width), sideways)
        default: (.identity, stored)
        }
    }
}

struct PhotoColours: Equatable, Sendable {
    static let one: Int32 = 4_096

    var matrix: [Int32] = [one, 0, 0, 0, 0, 0, one, 0, 0, 0, 0, 0, one, 0, 0, 0, 0, 0, one, 0]
    var curve: [UInt8] = Array(0...255)
    var unchanged = true

    /// Red, green, blue and one spare byte to a pixel, sRGB; a video's frame has its blue first.
    func colour(_ pixels: UnsafeMutableRawPointer, width: Int, height: Int, rowBytes: Int, blueFirst: Bool = false) {
        guard !unchanged, matrix.count == 20, curve.count == 256 else { return }
        var buffer = vImage_Buffer(
            data: pixels, height: vImagePixelCount(height), width: vImagePixelCount(width), rowBytes: rowBytes
        )
        vImageTableLookUp_ARGB8888(&buffer, &buffer, curve, curve, curve, nil, vImage_Flags(kvImageNoFlags))
        var turned = [Int16](repeating: 0, count: 16)
        var added = [Int32](repeating: 0, count: 4)
        func byte(_ channel: Int) -> Int { blueFirst ? 2 - channel : channel }
        for row in 0..<3 {
            for column in 0..<3 { turned[byte(column) * 4 + byte(row)] = Int16(clamping: matrix[row * 5 + column]) }
            added[byte(row)] = matrix[row * 5 + 4] + matrix[row * 5 + 3] * 255 + Self.one / 2
        }
        added[3] = 255 * Self.one
        vImageMatrixMultiply_ARGB8888(
            &buffer, &buffer, turned, Self.one, nil, added, vImage_Flags(kvImageNoFlags)
        )
    }

    /// How many pixels have each brightness, 0 to 255.
    static func brightness(_ pixels: UnsafeRawPointer, width: Int, height: Int, rowBytes: Int) -> [UInt32] {
        var counts = [UInt32](repeating: 0, count: 256)
        for row in 0..<height {
            let line = pixels.advanced(by: row * rowBytes).assumingMemoryBound(to: UInt8.self)
            for column in 0..<width {
                let red = Int(line[column * 4])
                let green = Int(line[column * 4 + 1])
                let blue = Int(line[column * 4 + 2])
                counts[(2_126 * red + 7_152 * green + 722 * blue + 5_000) / 10_000] += 1
            }
        }
        return counts
    }
}

/// One line or one block of words, in ten-thousandths of the frame it is drawn over.
struct PhotoMark: Equatable, Sendable {
    enum Kind: Equatable, Sendable {
        case stroke(points: [CGPoint], width: CGFloat)
        case words(String, centre: CGPoint, size: CGFloat)
    }

    static let units: CGFloat = 10_000
    static let lineHeight: CGFloat = 1.2

    var rgb: UInt32
    var opacity: CGFloat
    var kind: Kind

    static func draw(_ marks: [PhotoMark], in context: CGContext, over size: CGSize) {
        guard !marks.isEmpty, let space = CGColorSpace(name: CGColorSpace.sRGB) else { return }
        for mark in marks { mark.draw(in: context, over: size, space: space) }
    }

    /// `context` measures down from the top left corner of a frame of `size`.
    private func draw(in context: CGContext, over size: CGSize, space: CGColorSpace) {
        let channels = [rgb >> 16, rgb >> 8, rgb].map { CGFloat($0 & 0xff) / 255 } + [opacity]
        guard let colour = CGColor(colorSpace: space, components: channels) else { return }
        let across = size.width / Self.units
        let down = size.height / Self.units
        let longer = max(across, down)
        context.saveGState()
        defer { context.restoreGState() }
        switch kind {
        case .stroke(let points, let width):
            guard let first = points.first else { return }
            context.setStrokeColor(colour)
            context.setLineWidth(width * longer)
            context.setLineCap(.round)
            context.setLineJoin(.round)
            context.move(to: CGPoint(x: first.x * across, y: first.y * down))
            for point in points.count > 1 ? points.dropFirst() : points[...] {
                context.addLine(to: CGPoint(x: point.x * across, y: point.y * down))
            }
            context.strokePath()
        case .words(let text, let centre, let height):
            let face = Self.face(height * longer)
            let step = height * longer * Self.lineHeight
            let lines = text.components(separatedBy: "\n")
            let above = (step - CTFontGetAscent(face) - CTFontGetDescent(face)) / 2 + CTFontGetAscent(face)
            let top = centre.y * down - step * CGFloat(lines.count) / 2
            let looks = [kCTFontAttributeName: face, kCTForegroundColorAttributeName: colour] as CFDictionary
            context.textMatrix = CGAffineTransform(scaleX: 1, y: -1)
            for (row, words) in lines.enumerated() {
                guard let styled = CFAttributedStringCreate(nil, words as CFString, looks) else { continue }
                let line = CTLineCreateWithAttributedString(styled)
                let width = CTLineGetTypographicBounds(line, nil, nil, nil)
                context.textPosition = CGPoint(
                    x: centre.x * across - width / 2, y: top + step * CGFloat(row) + above
                )
                CTLineDraw(line, context)
            }
        }
    }

    /// Where the mark lies over a frame of `size`.
    func bounds(over size: CGSize) -> CGRect {
        let across = size.width / Self.units
        let down = size.height / Self.units
        let longer = max(across, down)
        switch kind {
        case .stroke(let points, let width):
            guard let first = points.first else { return .null }
            let start = CGRect(x: first.x * across, y: first.y * down, width: 0, height: 0)
            let line = points.reduce(start) { $0.union(CGRect(x: $1.x * across, y: $1.y * down, width: 0, height: 0)) }
            return line.insetBy(dx: -width * longer / 2, dy: -width * longer / 2)
        case .words(let text, let centre, let height):
            let looks = [kCTFontAttributeName: Self.face(height * longer)] as CFDictionary
            let lines = text.components(separatedBy: "\n")
            let wide = lines.reduce(height * longer) { widest, words in
                guard let styled = CFAttributedStringCreate(nil, words as CFString, looks) else { return widest }
                return max(widest, CTLineGetTypographicBounds(CTLineCreateWithAttributedString(styled), nil, nil, nil))
            }
            let high = height * longer * Self.lineHeight * CGFloat(lines.count)
            return CGRect(x: centre.x * across - wide / 2, y: centre.y * down - high / 2, width: wide, height: high)
        }
    }

    /// The mark with its centre moved by `by`, in ten-thousandths of the frame.
    func moved(by: CGSize) -> PhotoMark {
        var mark = self
        switch kind {
        case .stroke(let points, let width):
            mark.kind = .stroke(points: points.map { CGPoint(x: $0.x + by.width, y: $0.y + by.height) }, width: width)
        case .words(let text, let centre, let size):
            mark.kind = .words(text, centre: CGPoint(x: centre.x + by.width, y: centre.y + by.height), size: size)
        }
        return mark
    }

    func resized(_ size: CGFloat) -> PhotoMark {
        guard case .words(let text, let centre, _) = kind else { return self }
        var mark = self
        mark.kind = .words(text, centre: centre, size: size)
        return mark
    }

    static func face(_ size: CGFloat) -> CTFont {
        CTFontCreateUIFontForLanguage(.emphasizedSystem, size, nil)
            ?? CTFontCreateWithName("Helvetica-Bold" as CFString, size, nil)
    }
}
