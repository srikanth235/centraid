import SwiftUI
import XCTest
@testable import CentraidApp

@MainActor
final class MemberWidgetTests: XCTestCase {
    private func sample(from: Int64 = 0) -> Centraid_Core_V1_MemberWidgetCard {
        .with { card in
            card.id = "a"
            card.size = .small
            card.drawing = .list
            card.ground = "green"
            card.tone = .color
            card.label = "Errands"
            card.answer = "4"
            card.openToken = "background"
            card.fromMs = from
            card.button = .with { $0.token = "capture"; $0.icon = "Plus"; $0.opensApp = true }
            card.rows = [.with { row in
                row.text = "Spinach"
                row.openToken = "item"
                row.button = .with { $0.token = "write"; $0.icon = "Check" }
            }]
        }
    }

    func testOnlyNamedNavigationCanOpenAndOnlyWriteButtonsCanWrite() throws {
        let card = try XCTUnwrap(MemberCard(sample(), owner: "o"))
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

    func testPreviewIsInertAndACardThisAppCannotDrawIsRefused() throws {
        XCTAssertTrue(try XCTUnwrap(MemberCard(sample(), owner: "")).selection.isEmpty)
        let wrong: [(inout Centraid_Core_V1_MemberWidgetCard) -> Void] = [
            { $0.drawing = .UNRECOGNIZED(99) },
            { $0.size = .unspecified },
            { $0.percent = 101 },
            { $0.dots = .with { $0.lit = 9; $0.total = 8 } },
            { $0.doses = [.with { $0.state = .UNRECOGNIZED(99) }] },
        ]
        for spoil in wrong {
            var source = sample()
            spoil(&source)
            XCTAssertNil(MemberCard(source, owner: "o"))
        }
    }

    func testCardsMadeAheadTakeTurns() throws {
        let cards = try [0, 2_000, 4_000].map { try XCTUnwrap(MemberCard(sample(from: $0), owner: "o")) }
        let book = WidgetBook(owner: "o", choices: [], cards: cards.reversed())
        XCTAssertEqual(book.ahead("o/a", now: Date(timeIntervalSince1970: 1)).map(\.from), [0, 2_000, 4_000])
        XCTAssertEqual(book.ahead("o/a", now: Date(timeIntervalSince1970: 3)).map(\.from), [2_000, 4_000])
        XCTAssertEqual(book.ahead("o/a", now: Date(timeIntervalSince1970: 9)).map(\.from), [4_000])
        XCTAssertTrue(book.ahead("o/b").isEmpty)
    }

    func testReplacementDropsRemovedPhotosAndOtherOwnersAndRedrawsOnlyForAChange() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        var source = sample()
        source.drawing = .photo
        source.picture = .with { $0.photoID = "image" }
        let card = try XCTUnwrap(MemberCard(source, owner: "one"))
        let photos = ["image": Data([1, 2])]
        let book = WidgetBook(owner: "one", choices: [], cards: [card], pictures: photos)
        var redraws = 0
        func publish(_ book: WidgetBook) throws { try WidgetSession.publish(book, in: dir) { redraws += 1 } }
        try publish(book)
        let read = try XCTUnwrap(WidgetBook.read(in: dir))
        XCTAssertEqual(read.pictures(of: try XCTUnwrap(read.card("one/a"))), photos)
        try publish(book)
        try publish(book)
        XCTAssertEqual(redraws, 1, "The same cards ask iOS for no redraw")
        try publish(.init(owner: "one", choices: [], cards: []))
        XCTAssertEqual(redraws, 2, "A change asks once")
        XCTAssertNil(WidgetBook.read(in: dir)?.card("one/a"))
        try publish(.init(owner: "two", choices: [], cards: [card]))
        XCTAssertEqual(redraws, 3)
        XCTAssertNil(WidgetBook.read(in: dir))
    }

    func testOpeningAnotherVaultOrNoneLeavesNothingOfTheFirst() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let suite = "MemberWidgetTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer {
            try? FileManager.default.removeItem(at: dir)
            defaults.removePersistentDomain(forName: suite)
        }
        let file = dir.appendingPathComponent(WidgetBook.file)
        let card = try XCTUnwrap(MemberCard(sample(), owner: "one"))
        let cases: [(WidgetLaunchCore, stays: Bool)] = [
            (.init(owner: "one"), true), (.init(owner: "two"), false), (.init(owner: nil), false),
            (.init(owner: nil, refusal: .vaultNotOpen), true),
        ]
        for (core, stays) in cases {
            try WidgetSession.publish(.init(owner: "one", choices: [], cards: [card]), in: dir) {}
            var redraws = 0
            _ = await Notifications.applyNotify(
                .with { $0.kind = .launched(.init()) }, core: core, gate: NotificationOwnerGate(activeOwner: "one"),
                backend: WidgetLaunchBackend(), defaults: defaults,
                cards: { WidgetSession.front($0, in: dir) { redraws += 1 } }
            )
            XCTAssertEqual(FileManager.default.fileExists(atPath: file.path), stays)
            XCTAssertEqual(redraws, stays ? 0 : 1)
        }
    }

    func testACardThatCannotBeReadIsNotKept() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let file = dir.appendingPathComponent(WidgetBook.file)
        try Data("{".utf8).write(to: file)
        var redraws = 0
        WidgetSession.front("one", in: dir) { redraws += 1 }
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
        WidgetSession.front(nil, in: dir) { redraws += 1 }
        XCTAssertEqual(redraws, 1)
    }

    func testEveryDrawingShowsInEverySizeInBothDirections() throws {
        for drawing in Centraid_Core_V1_MemberWidgetDrawing.allCases where drawing != .unspecified {
            for size in [Centraid_Core_V1_MemberWidgetSize.small, .medium, .large] {
                var source = sample()
                source.drawing = drawing
                source.size = size
                source.percent = 45
                source.note = "Sun 22 Nov"
                source.heading = "3 left to do"
                source.dots = .with { $0.lit = 18; $0.total = 36 }
                source.bars = [UInt32(20), 0, 80].map { value in .with { $0.value = value; $0.now = value == 80 } }
                source.doses = [.with { $0.label = "08"; $0.state = .taken }, .with { $0.label = "21"; $0.state = .later }]
                source.picture = .with { $0.initials = "RK" }
                source.rows[0].main = drawing == .day
                let card = try XCTUnwrap(MemberCard(source, owner: ""))
                func render(_ direction: LayoutDirection) throws -> Data {
                    let tile = MemberCardView(card: card)
                        .frame(width: size == .small ? 158 : 338, height: size == .large ? 354 : 158)
                        .background(WidgetPaint(ground: card.ground).ground)
                        .environment(\.layoutDirection, direction)
                    return try XCTUnwrap(ImageRenderer(content: tile).uiImage?.pngData())
                }
                let plain = try render(.leftToRight)
                if drawing == .ring { continue }
                XCTAssertNotEqual(plain, try render(.rightToLeft), "\(drawing) \(size)")
            }
        }
    }

    func testBarsTakeAnyNumberAndADayWithoutData() throws {
        for count in [1, 7, 13, 30] {
            let bars = (0..<count).map { (day: Int) -> DayBar in
                let value: Double? = day == 1 ? nil : Double(day) / 30
                return DayBar(value: value, label: "\(day)", now: day == count - 1)
            }
            let view = DayBars(bars: bars, paint: WidgetPaint(ground: "night"), labelHeight: 18, average: 0.5)
                .frame(width: 320, height: 120)
            XCTAssertNotNil(ImageRenderer(content: view).uiImage)
        }
    }
}

/// Answers a launch for one vault, or why there is no vault to answer for.
private actor WidgetLaunchCore: ScreenCore {
    nonisolated let updates = AsyncStream<Centraid_Core_V1_ScreenUpdate> { $0.finish() }
    private let owner: String?
    private let refusal: Centraid_Core_V1_ErrorCode

    init(owner: String?, refusal: Centraid_Core_V1_ErrorCode = .noVault) {
        self.owner = owner
        self.refusal = refusal
    }

    func call(_ request: Centraid_Core_V1_Request) async throws -> Centraid_Core_V1_Response {
        guard let owner else { throw Core.Failure.refused(.with { $0.code = refusal }) }
        guard case .notify(let notify)? = request.kind, case .launched? = notify.kind else { return .init() }
        return .with { $0.notify.schedule = .with { $0.ownerVaultID = owner } }
    }

    func call(_ request: Centraid_Core_V1_Request, lane: Core.Lane) async throws -> Centraid_Core_V1_Response {
        try await call(request)
    }
}

@MainActor
private final class WidgetLaunchBackend: NotificationScheduleBackend {
    func permissionState() async -> NotificationPermissionState { .denied }
    func requestPermission() async -> Bool { false }
    func locationAccess() async -> Centraid_Core_V1_LocationAccess { .unspecified }
    func setCategories(_: [Centraid_Core_V1_NotificationCategory]) {}
    func pending() async -> [NotificationOSRecord] { [] }
    func delivered() async -> [NotificationOSRecord] { [] }
    func removePending(_: [String]) {}
    func removeDelivered(_: [String]) {}
    func add(_: Centraid_Core_V1_PendingNotification, now _: Date) async throws {}
    func rememberedImmediates(owner _: String) -> Set<String> { [] }
    func rememberImmediates(_: Set<String>, owner _: String) {}
}
