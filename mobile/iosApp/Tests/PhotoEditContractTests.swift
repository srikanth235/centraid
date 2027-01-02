import CoreGraphics
import ImageIO
import XCTest

@testable import CentraidApp

/// `contracts/photos/edit-render.json`: what both phones make of the same plans.
final class PhotoEditContractTests: XCTestCase {
    private struct Contract: Decodable {
        struct Picture: Decodable {
            let width: Int
            let height: Int
            let rows: [String]
        }

        struct Colours: Decodable {
            let matrix: [[Int32]]
            let curve: [String]
            let unchanged: Bool
        }

        struct Plan: Decodable {
            let quarters: Int
            let straighten: Int
            let flip_horizontal: Bool
            let crop_x_milli: Int
            let crop_y_milli: Int
            let crop_w_milli: Int
            let crop_h_milli: Int
            let colours: Colours
        }

        struct Case: Decodable {
            let name: String
            let plan: Plan
            let expected: Picture
        }

        struct Geometry: Decodable {
            let width: Int
            let height: Int
            let quarters: Int
            let flip_horizontal: Bool
            let straighten: Int
            let crop: [Int]
            let places: [[Double]]
        }

        struct Saved: Decodable {
            let width: Int
            let height: Int
            let quarters: Int
            let crop: [Int]
            let video: Bool
            let saved: [Int]
        }

        struct Drawing: Decodable {
            struct Mark: Decodable {
                let rgb: String
                let opacity_percent: Int
                let width: Int
                let points: [Int]
            }

            struct Sample: Decodable {
                let x: Int
                let y: Int
                let rgb: String

                init(from decoder: any Decoder) throws {
                    var values = try decoder.unkeyedContainer()
                    x = try values.decode(Int.self)
                    y = try values.decode(Int.self)
                    rgb = try values.decode(String.self)
                }
            }

            let width: Int
            let height: Int
            let original: String
            let colours: Colours
            let marks: [Mark]
            let samples: [Sample]
            let most_difference: Int
        }

        let picture: Picture
        let brightness_counts: [[Int]]
        let cases: [Case]
        let geometry: [Geometry]
        let sizes: [Saved]
        let drawing: Drawing
    }

    private static func contract() throws -> Contract {
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let data = try Data(contentsOf: root.appendingPathComponent("contracts/photos/edit-render.json"))
        return try JSONDecoder().decode(Contract.self, from: data)
    }

    private static func pixel(_ hex: some StringProtocol) throws -> [UInt8] {
        let value = try XCTUnwrap(UInt32(hex, radix: 16))
        return [UInt8(value >> 16 & 0xff), UInt8(value >> 8 & 0xff), UInt8(value & 0xff), 255]
    }

    private static func bytes(_ picture: Contract.Picture) throws -> [UInt8] {
        try picture.rows.flatMap { try $0.split(separator: " ").flatMap(pixel) }
    }

    private static func photo(_ bytes: [UInt8], width: Int, height: Int) throws -> PhotoPixels {
        let space = try XCTUnwrap(CGColorSpace(name: CGColorSpace.sRGB))
        let pixels = try PhotoPixels(size: .init(width: width, height: height), space: space)
        bytes.withUnsafeBytes { pixels.base.copyMemory(from: $0.baseAddress!, byteCount: $0.count) }
        return pixels
    }

    private static func colours(_ sent: Contract.Colours) throws -> PhotoColours {
        var colours = PhotoColours()
        colours.matrix = sent.matrix.flatMap { $0 }
        let curve = Array(sent.curve.joined())
        colours.curve = try stride(from: 0, to: curve.count, by: 2).map { at in
            try XCTUnwrap(UInt8(String(curve[at...(at + 1)]), radix: 16))
        }
        colours.unchanged = sent.unchanged
        return colours
    }

    private static func drawn(
        _ photo: PhotoPixels, plan: PhotoEditPlan, colours: PhotoColours, marks: [PhotoMark] = []
    ) throws -> (size: PhotoEditPlan.Pixels, bytes: [UInt8]) {
        let size = plan.saved(photo.size, video: false)
        let bands = try XCTUnwrap(PhotoBands(
            photo, placed: plan.placement(photo.size, onto: size), finished: size, colours: colours, marks: marks,
            stopped: { false }
        ))
        var bytes = [UInt8](repeating: 0, count: size.width * 4 * size.height)
        let read = bytes.withUnsafeMutableBytes { bands.read(into: $0.baseAddress!, count: $0.count) }
        XCTAssertEqual(read, bytes.count)
        return (size, bytes)
    }

    func testEveryPlanGivesTheSharedPixels() throws {
        let contract = try Self.contract()
        let photo = try Self.photo(
            Self.bytes(contract.picture), width: contract.picture.width, height: contract.picture.height
        )
        XCTAssertGreaterThanOrEqual(contract.cases.count, 21)
        for item in contract.cases {
            let plan = PhotoEditPlan(
                quarters: item.plan.quarters, straighten: item.plan.straighten, flipped: item.plan.flip_horizontal,
                crop: .init(
                    x: item.plan.crop_x_milli, y: item.plan.crop_y_milli,
                    w: item.plan.crop_w_milli, h: item.plan.crop_h_milli
                )
            )
            let made = try Self.drawn(photo, plan: plan, colours: Self.colours(item.plan.colours))
            XCTAssertEqual(made.size, .init(width: item.expected.width, height: item.expected.height), item.name)
            let wanted = try Self.bytes(item.expected)
            let same = made.bytes.indices.allSatisfy { $0 % 4 == 3 || made.bytes[$0] == wanted[$0] }
            XCTAssertTrue(same, item.name)
        }
    }

    func testPlacesLandWhereTheCoreSaysWithinOnePixel() throws {
        for item in try Self.contract().geometry {
            let plan = PhotoEditPlan(
                quarters: item.quarters, straighten: item.straighten, flipped: item.flip_horizontal,
                crop: .init(x: item.crop[0], y: item.crop[1], w: item.crop[2], h: item.crop[3])
            )
            let size = PhotoEditPlan.Pixels(width: item.width, height: item.height)
            let finished = plan.saved(size, video: false)
            let placed = plan.placement(size, onto: finished)
            for place in item.places {
                let from = CGPoint(x: place[0] * Double(size.width) / 10_000, y: place[1] * Double(size.height) / 10_000)
                let landed = from.applying(placed)
                XCTAssertEqual(landed.x, place[2] * Double(finished.width) / 10_000, accuracy: 1)
                XCTAssertEqual(landed.y, place[3] * Double(finished.height) / 10_000, accuracy: 1)
            }
        }
    }

    func testSavedSizesAreTheCores() throws {
        for item in try Self.contract().sizes {
            let plan = PhotoEditPlan(
                quarters: item.quarters,
                crop: .init(x: item.crop[0], y: item.crop[1], w: item.crop[2], h: item.crop[3])
            )
            let made = plan.saved(.init(width: item.width, height: item.height), video: item.video)
            XCTAssertEqual([made.width, made.height], item.saved)
        }
    }

    func testBrightnessIsCountedTheSameWay() throws {
        let contract = try Self.contract()
        var wanted = [UInt32](repeating: 0, count: 256)
        for pair in contract.brightness_counts { wanted[pair[0]] = UInt32(pair[1]) }
        let bytes = try Self.bytes(contract.picture)
        let width = contract.picture.width
        let counts = bytes.withUnsafeBytes {
            PhotoColours.brightness(
                $0.baseAddress!, width: width, height: contract.picture.height, rowBytes: width * 4
            )
        }
        XCTAssertEqual(counts, wanted)
    }

    func testLinesCoverWhatTheCoreSaysTheyCover() throws {
        let drawing = try Self.contract().drawing
        let flat = try Self.pixel(drawing.original)
        let bytes = Array(repeating: flat, count: drawing.width * drawing.height).flatMap { $0 }
        let marks = try drawing.marks.map { mark in
            PhotoMark(
                rgb: try XCTUnwrap(UInt32(mark.rgb, radix: 16)),
                opacity: CGFloat(mark.opacity_percent) / 100,
                kind: .stroke(
                    points: stride(from: 0, to: mark.points.count, by: 2).map {
                        CGPoint(x: mark.points[$0], y: mark.points[$0 + 1])
                    },
                    width: CGFloat(mark.width)
                )
            )
        }
        let made = try Self.drawn(
            Self.photo(bytes, width: drawing.width, height: drawing.height),
            plan: PhotoEditPlan(), colours: Self.colours(drawing.colours), marks: marks
        )
        for sample in drawing.samples {
            let at = (sample.y * drawing.width + sample.x) * 4
            let wanted = try Self.pixel(sample.rgb)
            for channel in 0..<3 {
                let apart = abs(Int(made.bytes[at + channel]) - Int(wanted[channel]))
                XCTAssertLessThanOrEqual(apart, drawing.most_difference, "\(sample.x), \(sample.y)")
            }
        }
    }

    func testAPhotoOfFortyEightMegapixelsIsSavedSmallerAndTheOriginalIsLeftAlone() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("edit-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let original = folder.appendingPathComponent("large.jpg")
        try Self.write(width: 8_064, height: 6_048, to: original)
        let before = try Data(contentsOf: original)
        var edit = Centraid_Core_V1_ShellRenderEdit()
        edit.path = original.path
        edit.name = "large.jpg"
        edit.quarters = 1
        edit.straighten = 4
        edit.cropWMilli = 1_000
        edit.cropHMilli = 1_000
        let made = try await PhotoEditRenderer.render(edit) { _ in }.get()
        defer { try? FileManager.default.removeItem(atPath: made.path) }
        XCTAssertEqual(PhotoEditRenderer.measured(path: made.path), .init(width: 4_242, height: 5_656))
        XCTAssertEqual(try Data(contentsOf: original), before)
    }

    func testAStoppedSaveLeavesNoFile() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("edit-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let original = folder.appendingPathComponent("photo.jpg")
        try Self.write(width: 2_000, height: 1_500, to: original)
        let picks = FileManager.default.temporaryDirectory.appendingPathComponent("room-picks")
        let held = Set((try? FileManager.default.contentsOfDirectory(atPath: picks.path)) ?? [])
        var edit = Centraid_Core_V1_ShellRenderEdit()
        edit.path = original.path
        edit.cropWMilli = 1_000
        edit.cropHMilli = 1_000
        let sent = edit
        let task = Task { await PhotoEditRenderer.render(sent) { _ in } }
        task.cancel()
        let made = await task.value
        XCTAssertEqual(made, .failure(.cancelled))
        let left = Set((try? FileManager.default.contentsOfDirectory(atPath: picks.path)) ?? [])
        XCTAssertEqual(left.subtracting(held), [])
    }

    private static func write(width: Int, height: Int, to file: URL) throws {
        let space = try XCTUnwrap(CGColorSpace(name: CGColorSpace.sRGB))
        let context = try XCTUnwrap(CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4, space: space,
            bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
        ))
        context.setFillColor(red: 0.2, green: 0.5, blue: 0.7, alpha: 1)
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        let image = try XCTUnwrap(context.makeImage())
        let target = try XCTUnwrap(CGImageDestinationCreateWithURL(file as CFURL, "public.jpeg" as CFString, 1, nil))
        CGImageDestinationAddImage(target, image, nil)
        XCTAssertTrue(CGImageDestinationFinalize(target))
    }
}
