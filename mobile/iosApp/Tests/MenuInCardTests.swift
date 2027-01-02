import SwiftUI
import XCTest
@testable import CentraidApp

@MainActor
final class MenuInCardTests: XCTestCase {
    override func setUp() {
        super.setUp()
        AccessibilityTree.turnOn()
    }

    private func menu(_ id: String, _ label: String) -> Centraid_Core_V1_RoomBlock {
        .with { block in
            block.choice.selectorID = id
            block.choice.label = label
            block.choice.style = .menu
            block.choice.options = [.with { $0.id = "a"; $0.label = "Travel"; $0.selected = true }]
        }
    }

    func testSheetRowsShareSelectionAndDispatchOnlyLeafActions() {
        var item = Centraid_Core_V1_RoomMenuItem.with {
            $0.label = "Attachments"
            $0.value = "2"
            $0.selectorID = "docs/attachments"
            $0.enabled = true
            $0.checked = true
        }
        var calls: [String] = []
        let leaf = SheetRow(menuItem: item) { calls.append($0) }
        XCTAssertEqual(leaf.value, "2")
        XCTAssertTrue(leaf.selected)
        XCTAssertFalse(leaf.chevron)
        leaf.onTap()
        item.submenu = [.with { $0.selectorID = "docs/add" }]
        let parent = SheetRow(menuItem: item) { calls.append($0) }
        XCTAssertEqual(parent.identifier, item.selectorID)
        XCTAssertTrue(parent.chevron)
        XCTAssertTrue(parent.value.isEmpty)
        parent.onTap()
        XCTAssertEqual(calls, ["docs/attachments"])
    }

    private var callbacks: RoomCallbacks {
        formCallbacks { _, _, _ in }
    }

    private func formCallbacks(change: @escaping RoomValueChange) -> RoomCallbacks {
        RoomCallbacks(
            tap: { _ in }, send: { _, _, _ in }, change: change, canvas: { _ in },
            photoPaths: nil, photoTilePaths: nil, videoSource: nil, documentFile: nil, photoScope: ""
        )
    }

    func testDocumentCardAnnouncesSelectionOnTheButtonWithTheFileName() throws {
        let cards = Centraid_Core_V1_RoomDocCards.with { group in
            group.cards = ["a", "b"].map { id in
                .with { card in
                    card.selectorID = "doc/\(id)"
                    card.title = "Ticket.pdf"
                    card.a11YLabel = card.title
                    card.picking = true
                    card.selected = id == "b"
                }
            }
        }
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 402, height: 400))
        window.rootViewController = UIHostingController(rootView: RoomDocCardsBlock(cards: cards, callbacks: callbacks))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        for card in cards.cards {
            let button = try XCTUnwrap(AccessibilityTree.element(card.selectorID, in: window))
            XCTAssertEqual(button.accessibilityLabel, card.title)
            XCTAssertTrue(button.accessibilityTraits.contains(.button))
            XCTAssertEqual(button.accessibilityTraits.contains(.selected), card.selected, card.selectorID)
        }
    }

    private func assertCardWidth(_ ids: [String], in content: some View) throws {
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 402, height: 400))
        window.rootViewController = UIHostingController(rootView: content)
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        for id in ids {
            let frame = try XCTUnwrap(AccessibilityTree.element(id, in: window), id).accessibilityFrame
            XCTAssertEqual(frame.minX, CentraidGeometry.pageMargin, accuracy: 0.5, id)
            XCTAssertEqual(frame.maxX, window.bounds.width - CentraidGeometry.pageMargin, accuracy: 0.5, id)
        }
    }

    func testAMenuInACardStartsAndEndsWhereItsRowsDo() throws {
        let section = Centraid_Core_V1_RoomSection.with { section in
            section.heading = "File"
            section.style = .card
            section.blocks = [menu("csv/account", "Into"), menu("csv/date", "Date")]
        }
        try assertCardWidth(["csv/account", "csv/date"], in: RoomSectionBlock(section: section, callbacks: callbacks))
    }

    func testSingleActionFieldsIncludeTheCardInsetsWithAndWithoutAnIcon() throws {
        let ids = ["field/list", "field/more", "field/category", "field/file"]
        var form = Centraid_Core_V1_RoomForm()
        form.fields = ids.map { name in
            .with { field in
                field.selectorID = name
                field.label = name
            }
        }
        form.fields[0].choice = menu(ids[0], "List").choice
        form.fields[1].toggle.disclosure = true
        form.fields[2].item.display = "Travel"
        form.fields[3].file.display = "Receipt"
        try assertCardWidth(ids, in: RoomFormBlock(form: form, callbacks: callbacks))
        for i in form.fields.indices { form.fields[i].icon.icon = "Calendar" }
        try assertCardWidth(ids, in: RoomFormBlock(form: form, callbacks: callbacks))
    }

    func testZonedDateAndTimePickersHaveSeparateTargetsInANarrowCard() throws {
        var form = Centraid_Core_V1_RoomForm()
        form.fields = [.with {
            $0.selectorID = "field/starts"
            $0.label = "Starts (New York)"
            $0.moment.kind = .dayTime
            $0.moment.value = "2027-04-20T16:00"
            $0.moment.dayLabel = "20 Apr 2027"
            $0.moment.timeLabel = "4:00 PM"
        }]
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 375, height: 480))
        window.rootViewController = UIHostingController(rootView: RoomFormBlock(form: form, callbacks: callbacks))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        let day = try XCTUnwrap(AccessibilityTree.element("field/starts-day", in: window)).accessibilityFrame
        let time = try XCTUnwrap(AccessibilityTree.element("field/starts-time", in: window)).accessibilityFrame
        XCTAssertFalse(day.isEmpty)
        XCTAssertFalse(time.isEmpty)
        XCTAssertFalse(day.intersects(time), "\(day) overlaps \(time)")
    }

    func testSetEndSendsTheSuggestedWallTimeOnlyOnTapAndCanClearAndSetAgain() throws {
        var sent: [String] = []
        let callbacks = formCallbacks { id, _, change in
            XCTAssertEqual(id, "field/ends")
            guard case .moment(let value) = change else { return XCTFail("Expected a moment") }
            sent.append(value)
        }
        let first = "2027-04-20T16:30"
        let revised = "2027-04-21T00:15"
        func editor(value: String, suggestion: String) -> RoomFormBlock {
            var form = Centraid_Core_V1_RoomForm()
            form.fields = [.with {
                $0.selectorID = "field/ends"
                $0.label = "Ends (New York)"
                $0.moment.kind = .dayTime
                $0.moment.value = value
                $0.moment.suggestedValue = suggestion
                $0.moment.clearable = true
                if !value.isEmpty {
                    $0.moment.dayLabel = "20 Apr 2027"
                    $0.moment.timeLabel = "4:30 PM"
                }
            }]
            return RoomFormBlock(form: form, callbacks: callbacks)
        }
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 375, height: 480))
        let host = UIHostingController(rootView: editor(value: "", suggestion: first))
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        func render() {
            window.layoutIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        }
        func tap(_ id: String) throws {
            let key = try XCTUnwrap(AccessibilityTree.element(id, in: window), id)
            XCTAssertTrue(key.accessibilityActivate(), id)
        }
        render()
        XCTAssertTrue(sent.isEmpty)
        XCTAssertNil(AccessibilityTree.element("field/ends-clear", in: window))
        try tap("field/ends")
        XCTAssertEqual(sent, [first])
        host.rootView = editor(value: first, suggestion: revised)
        render()
        XCTAssertEqual(sent, [first])
        XCTAssertNotNil(AccessibilityTree.element("field/ends-time", in: window))
        let clear = try XCTUnwrap(AccessibilityTree.element("field/ends-clear", in: window))
        XCTAssertEqual(clear.accessibilityLabel, "Ends (New York), \(KitWords.REMOVE_DATE)")
        try tap("field/ends-clear")
        XCTAssertEqual(sent, [first, ""])
        host.rootView = editor(value: "", suggestion: revised)
        render()
        XCTAssertNil(AccessibilityTree.element("field/ends-clear", in: window))
        try tap("field/ends")
        XCTAssertEqual(sent, [first, "", revised])
    }

    func testSetDayUsesSuggestionWhenPresentAndTodayOtherwise() throws {
        for suggestion in ["2031-01-01", ""] {
            var sent: [String] = []
            let callbacks = formCallbacks { _, _, change in
                guard case .moment(let value) = change else { return XCTFail("Expected a moment") }
                sent.append(value)
            }
            let zone = "Pacific/Kiritimati"
            var form = Centraid_Core_V1_RoomForm()
            form.fields = [.with {
                $0.selectorID = "field/day"
                $0.label = "Day"
                $0.moment.kind = .day
                $0.moment.zone = zone
                $0.moment.suggestedValue = suggestion
            }]
            let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 375, height: 480))
            window.rootViewController = UIHostingController(rootView: RoomFormBlock(form: form, callbacks: callbacks))
            window.makeKeyAndVisible()
            defer { window.isHidden = true }
            window.layoutIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.3))
            let key = try XCTUnwrap(AccessibilityTree.element("field/day", in: window))
            let before = Date()
            XCTAssertTrue(key.accessibilityActivate())
            let candidates = [before, Date()].map { RoomMomentCodec.encode($0, kind: .day, zone: zone) }
            XCTAssertEqual(sent.count, 1)
            let value = try XCTUnwrap(sent.first)
            if suggestion.isEmpty {
                XCTAssertTrue(candidates.contains(value))
            } else {
                XCTAssertEqual(value, suggestion)
            }
        }
    }

    func testEventPickersStayInTheirRowsAtNormalAndMaximumTextSizes() throws {
        for zone in ["UTC", "New York"] {
            for width: CGFloat in [402, 320] {
                for size in [DynamicTypeSize.large, .accessibility5] {
                    try assertEventRows(zone: zone, width: width, size: size)
                }
            }
        }
    }

    private func assertEventRows(zone: String, width: CGFloat, size: DynamicTypeSize) throws {
        func moment(_ name: String, minutes: String) -> Centraid_Core_V1_RoomField {
            .with {
                $0.selectorID = "field/\(name.lowercased())"
                $0.label = "\(name) (\(zone))"
                $0.moment.kind = .dayTime
                $0.moment.value = "2027-03-24T12:\(minutes)"
                $0.moment.dayLabel = "24 Mar 2027"
                $0.moment.timeLabel = "12:\(minutes) PM"
            }
        }
        var form = Centraid_Core_V1_RoomForm()
        form.fields = [
            moment("Starts", minutes: "00"),
            moment("Ends", minutes: "30"),
            .with {
                $0.selectorID = "field/all_day"
                $0.label = "All day"
                $0.toggle.on = false
            },
        ]
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: width, height: 1000))
        let view = RoomFormBlock(form: form, callbacks: callbacks)
            .environment(\.dynamicTypeSize, size)
            .environment(\.locale, Locale(identifier: "en_IN"))
            .frame(width: width)
        window.rootViewController = UIHostingController(rootView: view)
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        let context = "\(zone), \(width)pt, \(size)"
        func target(_ name: String) throws -> CGRect {
            let element = try XCTUnwrap(AccessibilityTree.element("field/\(name)", in: window), "\(name), \(context)")
            let rect = element.accessibilityFrame
            XCTAssertFalse(rect.isEmpty, "\(name), \(context)")
            return rect
        }
        func row(_ name: String) throws -> CGRect {
            let date = try target("\(name)-day")
            let time = try target("\(name)-time")
            XCTAssertFalse(date.intersects(time), "\(name), \(context)")
            if width == 402 && size == .large {
                XCTAssertEqual(date.midY, time.midY, accuracy: 1, "\(name), \(context)")
            }
            return date.union(time)
        }
        let starts = try row("starts")
        let ends = try row("ends")
        let allDay = try target("all_day")
        XCTAssertLessThanOrEqual(starts.maxY, ends.minY, context)
        XCTAssertLessThanOrEqual(ends.maxY, allDay.minY, context)
    }

    func testAMenuInACardIsPartedFromTheNextRowAndASegmentedChoiceIsNot() {
        XCTAssertTrue(RoomSectionBlock.wantsLine(under: menu("csv/account", "Into")))
        var segmented = menu("csv/sign", "Amounts")
        segmented.choice.style = .segmented
        XCTAssertFalse(RoomSectionBlock.wantsLine(under: segmented))
    }
}
