import SwiftUI
import XCTest
@testable import CentraidApp

@MainActor
final class MemberWidgetTests: XCTestCase {
    private func sample() -> Centraid_Core_V1_MemberWidgetCard {
        .with { card in
            card.id = "a"
            card.size = .small
            card.openToken = "background"
            card.button = .with { $0.token = "capture"; $0.opensApp = true }
            card.lines = [.with { row in
                row.style = .number
                row.text = "2"
                row.unit = "litres"
                row.openToken = "item"
                row.button = .with { $0.token = "write" }
            }]
        }
    }

    func testOnlyNamedNavigationCanOpenAndOnlyWriteButtonsCanWrite() throws {
        let card = try XCTUnwrap(MemberCard(sample(), owner: "o", photos: [:]))
        XCTAssertEqual(card.lines.first?.unit, "litres")
        for token in ["background", "capture", "item"] {
            XCTAssertTrue(card.accepts(token, opening: true))
            XCTAssertFalse(card.accepts(token, opening: false))
        }
        XCTAssertTrue(card.accepts("write", opening: false))
        XCTAssertFalse(card.accepts("write", opening: true))
        for token in ["", "unknown"] {
            XCTAssertFalse(card.accepts(token, opening: true))
            XCTAssertFalse(card.accepts(token, opening: false))
        }
    }

    func testPreviewIsInertAndUnknownRowsAreRefused() throws {
        var source = sample()
        let card = try XCTUnwrap(MemberCard(source, owner: "", photos: [:]))
        XCTAssertTrue(card.selection.isEmpty)
        source.lines[0].style = .UNRECOGNIZED(99)
        XCTAssertNil(MemberCard(source, owner: "o", photos: [:]))
        source = sample()
        source.size = .unspecified
        XCTAssertNil(MemberCard(source, owner: "o", photos: [:]))
        source = sample()
        source.lines[0].percent = 101
        XCTAssertNil(MemberCard(source, owner: "o", photos: [:]))
    }

    func testPreviewMirrorsItsControlsForAllFamilies() throws {
        for family in [Centraid_Core_V1_MemberWidgetSize.small, .medium, .large] {
            var source = sample()
            source.size = family
            source.title = "Errands"
            source.lines = [.with { row in
                row.style = .list
                row.text = "Spinach"
                row.detail = "Today"
                row.button = .with { $0.text = "Done" }
            }]
            let card = try XCTUnwrap(MemberCard(source, owner: "", photos: [:]))
            func render(_ direction: LayoutDirection) throws -> Data {
                let face = MemberCardView(card: card)
                    .frame(width: family == .small ? 158 : 338, height: family == .large ? 354 : 158)
                    .background(WidgetPalette.page)
                    .environment(\.layoutDirection, direction)
                let image = try XCTUnwrap(ImageRenderer(content: face).uiImage)
                let proof = XCTAttachment(image: image)
                proof.name = "Member widget \(family.rawValue) \(direction)"
                proof.lifetime = .keepAlways
                add(proof)
                return try XCTUnwrap(image.pngData())
            }
            XCTAssertNotEqual(try render(.leftToRight), try render(.rightToLeft))
        }
    }

    func testReplacementDropsRemovedPhotosAndOtherOwners() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        var source = sample()
        source.lines[0].style = .photo
        source.lines[0].photoID = "image"
        let card = try XCTUnwrap(MemberCard(source, owner: "one", photos: ["image": Data([1, 2])]))
        let book = WidgetBook(owner: "one", choices: [], cards: [card])
        XCTAssertTrue(try WidgetSession.publish(book, in: dir))
        XCTAssertEqual(WidgetBook.read(in: dir)?.card("one/a")?.lines.first?.thumbnail, Data([1, 2]))
        XCTAssertFalse(try WidgetSession.publish(book, in: dir))
        XCTAssertTrue(try WidgetSession.publish(.init(owner: "one", choices: [], cards: []), in: dir))
        XCTAssertNil(WidgetBook.read(in: dir)?.card("one/a"))
        XCTAssertTrue(try WidgetSession.publish(.init(owner: "two", choices: [], cards: [card]), in: dir))
        XCTAssertNil(WidgetBook.read(in: dir))
    }

    func testDisplayPartsPreserveRustValuesAndHideMissingProgress() throws {
        var source = sample()
        source.size = .large
        source.lines = [Centraid_Core_V1_MemberWidgetStyle.list, .progress, .countdown, .text, .photo, .row].map { style in
            .with { $0.style = style; $0.spoken = "Label" }
        }
        let card = try XCTUnwrap(MemberCard(source, owner: "o", photos: [:]))
        XCTAssertEqual(card.lines.map(\.style), [.list, .progress, .countdown, .text, .photo, .row])
        XCTAssertTrue(card.lines.allSatisfy { $0.percent == nil && $0.spoken == "Label" })
        XCTAssertTrue(WidgetBook(owner: "o", choices: [], cards: [card]).cards[0].refresh.isEmpty)
    }
}
