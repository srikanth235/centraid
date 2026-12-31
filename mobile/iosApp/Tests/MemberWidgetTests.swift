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

    private func card(
        _ id: String = "a", owner: String = "one", spoken: String = "", refresh: [Int64] = [], from: Int64 = 0
    ) throws -> MemberCard {
        var source = sample(from: from)
        source.id = id
        source.spoken = spoken
        source.refreshAtMs = refresh
        return try XCTUnwrap(MemberCard(source, owner: owner))
    }

    private func folder() throws -> URL {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        return dir
    }

    func testReplacementDropsRemovedPhotosAndOtherOwnersAndRedrawsOnlyForAChange() throws {
        let dir = try folder()
        var source = sample()
        source.drawing = .photo
        source.picture = .with { $0.photoID = "image" }
        let chosen = try XCTUnwrap(MemberCard(source, owner: "one"))
        let photos = ["image": Data([1, 2])]
        let today = try card("today/small", spoken: "Dentist at 15:00")
        let health = try card("health/small", spoken: "Water")
        func book(_ cards: [MemberCard]) -> WidgetBook { .init(owner: "one", choices: [], cards: cards, pictures: photos) }
        var redrawn: [String] = []
        func publish(_ book: WidgetBook) throws -> [String] {
            redrawn = []
            try WidgetSession.publish(book, in: dir) { redrawn.append($0) }
            return redrawn
        }
        let first = book([chosen, today, health])
        XCTAssertEqual(try publish(first), WidgetBook.kinds)
        let read = try XCTUnwrap(WidgetBook.read(in: dir))
        XCTAssertEqual(read.pictures(of: try XCTUnwrap(read.card("one/a"))), photos)
        XCTAssertEqual(try publish(first), [], "The same cards ask iOS for no redraw")
        let later = try card("today/small", spoken: "Nothing else today")
        XCTAssertEqual(try publish(book([chosen, later, health])), [ReadyWidget.today.kind], "Only what changed is drawn again")
        XCTAssertEqual(try publish(book([later, health])), [WidgetBook.kind])
        XCTAssertNil(WidgetBook.read(in: dir)?.card("one/a"))
        XCTAssertEqual(try publish(.init(owner: "two", choices: [], cards: [chosen])), WidgetBook.kinds)
        XCTAssertNil(WidgetBook.read(in: dir))
    }

    func testOpeningAnotherVaultOrNoneLeavesNothingOfTheFirst() async throws {
        let dir = try folder()
        let suite = "MemberWidgetTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let file = dir.appendingPathComponent(WidgetBook.file)
        let ids: [String] = ["a", ReadyWidget.next] + ReadyWidget.ids
        let cards: [MemberCard] = try ids.map { (id: String) in try card(id, spoken: "Dentist at 15:00") }
        func said() -> String { WhatsNextIntent.answer(from: WidgetBook.read(in: dir), now: Date()) }
        let cases: [(WidgetLaunchCore, stays: Bool)] = [
            (.init(owner: "one"), true), (.init(owner: "two"), false), (.init(owner: nil), false),
            (.init(owner: nil, refusal: .vaultNotOpen), true),
        ]
        for (core, stays) in cases {
            try WidgetSession.publish(.init(owner: "one", choices: [], cards: cards), in: dir) { _ in }
            XCTAssertEqual(said(), "Dentist at 15:00")
            var redrawn: [String] = []
            _ = await Notifications.applyNotify(
                .with { $0.kind = .launched(.init()) }, core: core, gate: NotificationOwnerGate(activeOwner: "one"),
                backend: WidgetLaunchBackend(), defaults: defaults,
                cards: { WidgetSession.front($0, in: dir) { redrawn.append($0) } }
            )
            XCTAssertEqual(FileManager.default.fileExists(atPath: file.path), stays)
            XCTAssertEqual(redrawn, stays ? [] : WidgetBook.kinds)
            XCTAssertEqual(said(), stays ? "Dentist at 15:00" : KitWords.OPEN_DAY_PROMPT)
        }
        WidgetSession.front(nil, in: dir) { _ in }
        XCTAssertEqual(said(), KitWords.OPEN_DAY_PROMPT, "A vault that does not open says nothing")
    }

    func testSiriIsToldNothingOfAVaultThatIsGone() async throws {
        let home = try XCTUnwrap(WidgetBook.home())
        defer { WidgetSession.front(nil, in: home) { _ in } }
        func told() async throws -> String {
            var text = ""
            dump(try await WhatsNextIntent().perform(), to: &text)
            return text
        }
        let next = try card(ReadyWidget.next, spoken: "Dentist at 15:00")
        for owner in ["two", nil] {
            try WidgetSession.publish(.init(owner: "one", choices: [], cards: [next]), in: home) { _ in }
            let before = try await told()
            XCTAssertTrue(before.contains("Dentist at 15:00"), before)
            WidgetSession.front(owner, in: home) { _ in }
            let after = try await told()
            XCTAssertFalse(after.contains("Dentist"), after)
            XCTAssertTrue(after.contains(KitWords.OPEN_DAY_PROMPT), after)
        }
    }

    func testWhatsNextSaysTheCardThatIsTrueNowAndNothingOnceTheyRunOut() throws {
        let cards = [
            try card(ReadyWidget.next, spoken: "Dentist at 15:00", refresh: [2_000]),
            try card(ReadyWidget.next, spoken: "Nothing else today", refresh: [3_000], from: 2_000),
        ]
        let book = WidgetBook(owner: "one", choices: [], cards: cards)
        func said(_ seconds: TimeInterval) -> String {
            WhatsNextIntent.answer(from: book, now: Date(timeIntervalSince1970: seconds))
        }
        XCTAssertEqual(said(1), "Dentist at 15:00")
        XCTAssertEqual(said(2), "Nothing else today")
        XCTAssertEqual(said(3), KitWords.OPEN_DAY_PROMPT)
        XCTAssertEqual(WhatsNextIntent.answer(from: nil, now: Date()), KitWords.OPEN_DAY_PROMPT)
    }

    func testACardThatCannotBeReadIsNotKept() throws {
        let dir = try folder()
        let file = dir.appendingPathComponent(WidgetBook.file)
        try Data("{".utf8).write(to: file)
        var redrawn: [String] = []
        WidgetSession.front("one", in: dir) { redrawn.append($0) }
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
        WidgetSession.front(nil, in: dir) { redrawn.append($0) }
        XCTAssertEqual(redrawn, WidgetBook.kinds)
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

    func testASmallListShowsTwoRowsWhenATitleIsTooLongForOneLine() throws {
        func render(_ titles: [String]) throws -> Data {
            var source = sample()
            source.rows = titles.map { title in
                .with { row in
                    row.text = title
                    row.openToken = "item"
                }
            }
            let card = try XCTUnwrap(MemberCard(source, owner: ""))
            let tile = MemberCardView(card: card).frame(width: 158, height: 158)
            return try XCTUnwrap(ImageRenderer(content: tile).uiImage?.pngData())
        }
        XCTAssertNotEqual(try render(["Oat milk", "Light bulbs", "Spinach"]), try render(["Oat milk", "Light bulbs", "Eggs"]))
        let long = "Return the library books"
        XCTAssertEqual(try render([long, "Spinach", "Milk"]), try render([long, "Spinach", "Eggs"]))
        XCTAssertEqual(try render(["Spinach", long, "Milk"]), try render(["Spinach", long, "Eggs"]))
        XCTAssertEqual(try render(["Spinach", "Milk", long]), try render(["Spinach", "Milk", long + " today"]))
        XCTAssertNotEqual(try render([long, "Milk"]), try render(["Return the library boxes", "Milk"]))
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
