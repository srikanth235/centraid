import SwiftUI
import XCTest
@testable import CentraidApp

@MainActor
final class RoomMonthSetsTimerTests: XCTestCase {
    private struct Look {
        var scheme: ColorScheme = .light
        var size: DynamicTypeSize = .large
        var direction: LayoutDirection = .leftToRight

        var rightToLeft: Bool { direction == .rightToLeft }
        var largest: Bool { size == .accessibility5 }
    }

    private let looks = [Look(), Look(scheme: .dark), Look(size: .accessibility5), Look(direction: .rightToLeft)]
    private var taps: [String] = []

    override func setUp() {
        super.setUp()
        AccessibilityTree.turnOn()
        taps = []
    }

    private func dressed(_ content: some View, _ look: Look) -> some View {
        content
            .environment(\.colorScheme, look.scheme)
            .environment(\.dynamicTypeSize, look.size)
            .environment(\.layoutDirection, look.direction)
    }

    private func shown(_ content: some View, _ look: Look, _ check: (UIWindow) throws -> Void) throws {
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 402, height: 874))
        window.rootViewController = UIHostingController(rootView: dressed(content, look))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        settle(window)
        try check(window)
    }

    private func settle(_ window: UIWindow) {
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
    }

    private func frame(_ id: String, _ window: UIWindow) throws -> CGRect {
        try XCTUnwrap(AccessibilityTree.element(id, in: window), id).accessibilityFrame
    }

    private func picture(_ content: some View, _ look: Look) throws -> Data {
        try XCTUnwrap(ImageRenderer(content: dressed(content, look).frame(width: 402)).uiImage?.pngData())
    }

    private func month(marking mark: Centraid_Core_V1_RoomDayMark = .dashed) -> Centraid_Core_V1_RoomMonth {
        .with { month in
            month.title = "November 2026"
            month.earlier = .with { $0.selectorID = "month/earlier"; $0.label = "October 2026"; $0.icon = "ChevronLeft" }
            month.later = .with { $0.selectorID = "month/later"; $0.label = "December 2026"; $0.icon = "ChevronRight" }
            month.weekdays = ["M", "T", "W", "T", "F", "S", "S"]
            month.lead = 6
            month.days = (1...30).map { day in
                .with {
                    $0.selectorID = "day/\(day)"
                    $0.label = "\(day)"
                    $0.a11YLabel = "\(day) November"
                    $0.mark = day == 3 ? mark : .unspecified
                    $0.today = day == 26
                }
            }
        }
    }

    func testAMonthOpensItsDaysAndMirrors() throws {
        for look in looks {
            try shown(RoomMonthBlock(month: month(), onTap: { self.taps.append($0) }), look) { window in
                let first = try frame("day/1", window)
                let second = try frame("day/2", window)
                XCTAssertGreaterThanOrEqual(second.minY, first.maxY - 0.5, "\(look)")
                XCTAssertEqual(second.minX > first.minX, look.rightToLeft, "\(look)")
                let back = try frame("month/earlier", window)
                let forward = try frame("month/later", window)
                XCTAssertEqual(back.minX > forward.minX, look.rightToLeft, "\(look)")
                XCTAssertEqual(AccessibilityTree.element("day/3", in: window)?.accessibilityLabel, "3 November")
                XCTAssertTrue(try XCTUnwrap(AccessibilityTree.element("day/3", in: window)).accessibilityActivate())
            }
        }
        XCTAssertEqual(taps, Array(repeating: "day/3", count: looks.count))
    }

    func testEachMarkIsAShapeOfItsOwn() throws {
        for look in looks {
            let drawn = try [.unspecified, .filled, .dashed].map { mark in
                try picture(RoomMonthBlock(month: month(marking: mark), onTap: { _ in }), look)
            }
            XCTAssertEqual(Set(drawn).count, 3, "\(look)")
        }
    }

    private func sets(ticked: Bool) -> Centraid_Core_V1_RoomSets {
        .with { sets in
            sets.columns = ["Set", "Last time", "kg", "Reps", "Done"]
            sets.rows = (1...2).map { set in
                .with { row in
                    row.label = "\(set)"
                    row.last = "102.5 × 12"
                    row.lastA11Y = "Last time, 102.5 kilograms, 12 repetitions"
                    row.boxes = [
                        box("kg/\(set)", "Set \(set), weight in kilograms", "102.25"),
                        box("reps/\(set)", "Set \(set), repetitions", "12"),
                    ]
                    row.tickSelectorID = "tick/\(set)"
                    row.ticked = ticked && set == 1
                    row.tickA11Y = "Set \(set) done"
                }
            }
        }
    }

    private func box(_ id: String, _ said: String, _ value: String) -> Centraid_Core_V1_RoomField {
        .with { field in
            field.selectorID = id
            field.label = said
            field.text.value = value
            field.text.kind = .number
        }
    }

    private func setsBlock(ticked: Bool) -> RoomSetsBlock {
        RoomSetsBlock(sets: sets(ticked: ticked), callbacks: RoomCallbacks(
            tap: { self.taps.append($0) }, send: { _, _, _ in }, change: { _, _, _ in }, canvas: { _ in },
            photoPaths: nil, photoTilePaths: nil, videoSource: nil, documentFile: nil, photoScope: ""
        ))
    }

    private func field(_ value: String, _ window: UIWindow) -> UITextField? {
        AccessibilityTree.first(in: window) { ($0 as? UITextField)?.text == value } as? UITextField
    }

    func testASetKeepsItsNumbersWholeInEveryLook() throws {
        for look in looks {
            try shown(setsBlock(ticked: true), look) { window in
                let weight = try XCTUnwrap(field("102.25", window))
                let times = try XCTUnwrap(field("12", window))
                let tick = try frame("tick/1", window)
                let place = weight.convert(weight.bounds, to: nil)
                if look.largest {
                    XCTAssertGreaterThanOrEqual(place.minY, tick.maxY - 0.5)
                } else {
                    XCTAssertEqual(place.midY, tick.midY, accuracy: 2, "\(look)")
                }
                XCTAssertEqual(place.minX > times.convert(times.bounds, to: nil).minX, look.rightToLeft, "\(look)")
                let font = try XCTUnwrap(weight.font)
                let needed = ("102.25" as NSString).size(withAttributes: [.font: font]).width
                XCTAssertLessThanOrEqual(needed, weight.bounds.width + 0.5, "\(look)")
                XCTAssertEqual(weight.accessibilityLabel, "Set 1, weight in kilograms")
                let done = try XCTUnwrap(AccessibilityTree.element("tick/1", in: window))
                XCTAssertEqual(done.accessibilityLabel, "Set 1 done")
                XCTAssertTrue(done.accessibilityTraits.contains(.selected))
            }
        }
    }

    func testATickKeepsTheKeyboard() throws {
        try shown(setsBlock(ticked: false), Look()) { window in
            let weight = try XCTUnwrap(field("102.25", window))
            XCTAssertTrue(weight.becomeFirstResponder())
            settle(window)
            XCTAssertTrue(try XCTUnwrap(AccessibilityTree.element("tick/1", in: window)).accessibilityActivate())
            XCTAssertEqual(taps, ["tick/1"])
            settle(window)
            XCTAssertTrue(weight.isFirstResponder)
        }
    }

    private func timer(endsIn seconds: Double) -> Centraid_Core_V1_RoomTimer {
        .with { timer in
            timer.label = "Rest"
            timer.endsAtMs = Int64((Date().timeIntervalSince1970 + seconds) * 1000)
            timer.totalSeconds = 120
            timer.keys = [("less", "−15"), ("more", "+15"), ("skip", "Skip")].map { id, words in
                .with { $0.selectorID = id; $0.label = words; $0.a11YLabel = "\(id), said" }
            }
            timer.leftA11Y = "Rest, {time} left"
            timer.endedSelectorID = "ended"
        }
    }

    func testARestFitsItsKeysAndMirrors() throws {
        for look in looks {
            try shown(RoomTimerCard(timer: timer(endsIn: 3600), onTap: { self.taps.append($0) }), look) { window in
                let less = try frame("less", window)
                let skip = try frame("skip", window)
                XCTAssertEqual(less.minX > skip.minX, look.rightToLeft, "\(look)")
                for key in [less, skip] {
                    XCTAssertGreaterThanOrEqual(key.minX, 16, "\(look)")
                    XCTAssertLessThanOrEqual(key.maxX, window.bounds.width - 16, "\(look)")
                }
            }
        }
        XCTAssertEqual(taps, [])
    }

    func testARestThatIsOverSaysSoOnce() throws {
        try shown(RoomTimerCard(timer: timer(endsIn: -5), onTap: { self.taps.append($0) }), Look()) { window in
            settle(window)
            XCTAssertEqual(taps, ["ended"])
        }
    }

    func testTheTimeLeftRoundsUpAndIsSaidInWords() {
        let end = Date(timeIntervalSince1970: 10)
        XCTAssertEqual(RoomTimerCard.left(until: end, at: end.addingTimeInterval(-0.001)), 1)
        XCTAssertEqual(RoomTimerCard.left(until: end, at: end), 0)
        XCTAssertEqual(RoomTimerCard.left(until: end, at: end.addingTimeInterval(50)), 0)
        XCTAssertEqual(RoomTimerCard.shown(65), "1:05")
        XCTAssertEqual(RoomTimerCard.said("Rest, {time} left", 70), "Rest, 1 minute, 10 seconds left")
    }
}
