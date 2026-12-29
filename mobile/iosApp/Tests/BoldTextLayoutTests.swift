import SwiftUI
import XCTest

@testable import CentraidApp

/// BOLD TEXT, PROVED WITHOUT THE SYSTEM SWITCH (#1202). A simulator never reports
/// `UIAccessibility.isBoldTextEnabled`, so the audit cannot run under it. These tests lay out
/// the key text views of Home and Calendar with `legibilityWeight` set to `.bold` (the environment
/// value Bold Text drives) at the default size and at the app's largest, on an iPhone-width
/// screen, and assert what a member would see go wrong: a label wider than the screen (it
/// would be cut or pushed off an edge), a row that no longer fits its width, or a line box that
/// grows past what a heavier face can need.
@MainActor
final class BoldTextLayoutTests: XCTestCase {
    /// An iPhone 17 Pro's width, the narrowest the shell is drawn at in the audit.
    private let screen: CGFloat = 393

    private func fit<V: View>(_ view: V, bold: Bool, size: DynamicTypeSize, width: CGFloat?) -> CGSize {
        let host = UIHostingController(
            rootView: view
                .environment(\.legibilityWeight, bold ? .bold : .regular)
                .environment(\.dynamicTypeSize, size)
        )
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: screen, height: 852))
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.view.layoutIfNeeded()
        return host.sizeThatFits(in: CGSize(width: width ?? .greatestFiniteMagnitude, height: .greatestFiniteMagnitude))
    }

    /// The view's ideal width (one proposal of "as wide as you like") is what a single-line row
    /// needs; it fits when that is no more than the screen, and bold is no more than a few points
    /// wider than regular (a heavier face is a little wider, never a different layout).
    private func assertFits<V: View>(_ name: String, _ view: V, sizes: [DynamicTypeSize], file: StaticString = #filePath, line: UInt = #line) {
        for size in sizes {
            let regular = fit(view, bold: false, size: size, width: screen)
            let bold = fit(view, bold: true, size: size, width: screen)
            XCTAssertLessThanOrEqual(bold.width, screen + 0.5, "\(name) at \(size): bold is wider than the screen", file: file, line: line)
            XCTAssertLessThanOrEqual(bold.height, regular.height * 1.25 + 2, "\(name) at \(size): bold grew from \(regular.height) to \(bold.height)", file: file, line: line)
            // THE IDEAL WIDTH: a single-line label that wants more than the screen is a label cut off.
            let wide = fit(view, bold: true, size: size, width: nil)
            XCTAssertLessThanOrEqual(wide.width, screen + 0.5, "\(name) at \(size): bold wants \(wide.width) pt in one line", file: file, line: line)
        }
    }

    private let places = ["home": "Home", "chat": "Chat", "backup": "Backup", "more": "More"]
        .sorted { $0.key < $1.key }
        .enumerated()
        .map { index, pair in
            BandPlace(id: pair.key, label: pair.value, spoken: pair.value, iconKey: "Home", selected: index == 0)
        }

    // MARK: Home

    func testHomeBandHoldsItsLabelsUnderBoldText() {
        assertFits("Home band", HomeBand(places: places) { _ in }, sizes: [.large, .accessibility3])
    }

    func testHomeBandFivePlacesUnderBoldText() {
        let five = ["Home", "Chat", "Calendar", "Backup", "More"].enumerated().map { index, label in
            BandPlace(id: label.lowercased(), label: label, spoken: label, iconKey: "Home", selected: index == 0)
        }
        assertFits("Home band, five places", HomeBand(places: five) { _ in }, sizes: [.large, .accessibility3])
    }

    func testCalendarWeekHeaderHoldsAllSevenDaysUnderBoldText() {
        var grid = Centraid_Core_V1_RoomCalendarGrid()
        grid.view = .week
        let labels = ["Mon 2", "Tue 3", "Wed 4", "Thu 5", "Fri 6", "Sat 7", "Sun 8"]
        grid.days = (2...8).enumerated().map { offset, dayNumber in
            var day = Centraid_Core_V1_RoomCalendarDay()
            day.day = String(format: "2026-11-%02d", dayNumber)
            day.label = labels[offset]
            day.numberLabel = String(dayNumber)
            day.inScope = true
            return day
        }
        let view = CalendarGridCanvasView(grid: grid, onTap: { _ in }, onCanvas: { _ in })
        assertFits("Calendar week grid", view, sizes: [.large, .accessibility3])

        var three = grid
        three.view = .threeDays
        three.days = Array(grid.days.prefix(3))
        for (index, name) in ["Mon", "Tue", "Wed"].enumerated() { three.days[index].weekdayInitial = name }
        var bar = Centraid_Core_V1_RoomCalendarBar()
        bar.item.title = "Mum visiting"
        bar.item.selectorID = "bar"
        bar.column = 1
        bar.span = 2
        three.bars = [bar]
        let threeDays = CalendarGridCanvasView(grid: three, onTap: { _ in }, onCanvas: { _ in })
        assertFits("Calendar three days grid", threeDays, sizes: [.large, .accessibility3])

        grid.view = .month
        grid.days[0].selected = true
        grid.days[1].today = true
        let month = CalendarGridCanvasView(grid: grid, onTap: { _ in }, onCanvas: { _ in })
        assertFits("Calendar month cells", month, sizes: [.large, .accessibility3])
    }

    func testEditableProseWithAndWithoutInlineControlsUnderBoldText() {
        var prose = Centraid_Core_V1_RoomProse()
        prose.editSelectorID = "body/edit"
        prose.text = "Milk"
        let plain = RoomProseBlock(prose: prose, onTap: { _ in })
        assertFits("Editable text", plain, sizes: [.large, .accessibility3])

        var line = Centraid_Core_V1_RoomRichLine()
        line.kind = .check
        line.toggleSelectorID = "check/0"
        line.a11YLabel = prose.text
        var span = Centraid_Core_V1_RoomRichSpan()
        span.text = prose.text
        line.spans = [span]
        prose.rich = [line]
        let checklist = RoomProseBlock(prose: prose, onTap: { _ in })
        assertFits("Editable checklist", checklist, sizes: [.large, .accessibility3])
    }

    func testCalendarYearMonthCardsHoldHeadingsAndDatesUnderBoldText() {
        var grid = Centraid_Core_V1_RoomCalendarGrid()
        grid.view = .year
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 0)!
        let monthFormatter = DateFormatter()
        monthFormatter.locale = Locale(identifier: "en_US_POSIX")
        for ordinal in 0..<365 {
            var components = DateComponents()
            components.year = 2026
            components.month = 1
            components.day = ordinal + 1
            guard let date = calendar.date(from: components) else {
                XCTFail("Gregorian date for day \(ordinal + 1) exists")
                return
            }
            let values = calendar.dateComponents([.year, .month, .day], from: date)
            guard let month = values.month, let dayNumber = values.day else {
                XCTFail("Gregorian month/day components exist")
                return
            }
            var day = Centraid_Core_V1_RoomCalendarDay()
            day.day = String(format: "2026-%02d-%02d", month, dayNumber)
            day.label = "Mon \(dayNumber)"
            day.inScope = true
            if dayNumber == 1 {
                day.monthLabel = monthFormatter.monthSymbols[month - 1]
            }
            grid.days.append(day)
        }
        let groups = CalendarGridMath.groupDaysByMonth(grid.days, firstWeekday: 1)
        XCTAssertEqual(groups.count, 12)
        XCTAssertEqual(groups.first?.title, "January")
        XCTAssertEqual(groups.last?.title, "December")
        XCTAssertEqual(groups.reduce(0) { $0 + $1.days.count }, 365)

        let view = CalendarGridCanvasView(grid: grid, onTap: { _ in }, onCanvas: { _ in })
        assertFits("Calendar year month cards", view, sizes: [.large, .accessibility3])
    }

    // MARK: What the audit's Dynamic Type exemption for the Home eyebrow rests on

    /// The 11pt eyebrow is the system's caption2 face, which UIFontMetrics holds at 11pt for the four
    /// smallest text sizes. A comparison that steps through the sizes reads that as "partially
    /// unsupported", and `AccessibilityAuditTests` exempts the weekday eyebrow for it. If the system
    /// ever scales the face at every step, this fails and the exemption goes.
    func testCaption2HoldsItsSizeAcrossTheSmallestSizes() {
        let sizes: [UIContentSizeCategory] = [.extraSmall, .small, .medium, .large]
        let points = sizes.map {
            UIFontMetrics(forTextStyle: .caption2).scaledValue(for: 11, compatibleWith: UITraitCollection(preferredContentSizeCategory: $0))
        }
        XCTAssertEqual(Set(points).count, 1, "caption2 sizes \(points)")
    }
}

@MainActor
final class LargestTextFitTests: XCTestCase {
    private func size<V: View>(_ view: V, width: CGFloat) -> CGSize {
        let host = UIHostingController(rootView: view.environment(\.dynamicTypeSize, .accessibility5))
        return host.sizeThatFits(in: CGSize(width: width, height: .greatestFiniteMagnitude))
    }

    func testTheNoteStyleKeyStaysTheSizeOfItsNeighboursAndHoldsItsLetters() {
        let letters = size(Text("Aa").kitType(.key, scales: false).fixedSize(), width: 400)
        let key = size(NoteStyleKeyGlyph(), width: 400)
        let neighbour = size(KitKeyboardGlyph(iconKey: "Hash"), width: 400)
        XCTAssertEqual(key.width, neighbour.width, accuracy: 0.5)
        XCTAssertEqual(key.height, neighbour.height, accuracy: 0.5)
        XCTAssertGreaterThanOrEqual(key.width, letters.width - 0.5)
        XCTAssertGreaterThanOrEqual(key.width, 44)
    }

    func testAPickerRowStacksSoNoWordBreaks() {
        var choice = Centraid_Core_V1_RoomChoice()
        choice.selectorID = "kind"
        choice.label = "Measurement"
        choice.style = .menu
        var option = Centraid_Core_V1_RoomOption()
        option.id = "weight"
        option.label = "Weight"
        option.selected = true
        choice.options = [option]
        let callbacks = RoomCallbacks(
            tap: { _ in },
            send: { _, _, _ in },
            change: { _, _, _ in },
            canvas: { _ in },
            photoPaths: nil,
            photoTilePaths: nil,
            videoSource: nil,
            documentFile: nil,
            photoScope: ""
        )
        let row = RoomChoiceBlock(choice: choice, callbacks: callbacks)
        XCTAssertEqual(size(row, width: 393).height, size(row, width: 2000).height, accuracy: 0.5)
    }

    func testTheComposerPlaceholderWraps() {
        func height(_ placeholder: String) -> CGFloat {
            var words = ChatComposerView.Words()
            words.placeholder = placeholder
            let composer = ChatComposerView(text: .constant(""), words: words, enabled: true, streaming: false)
            return size(composer, width: 393).height
        }
        XCTAssertGreaterThan(height("Ask anything about your week"), height("Ask"))
    }
}
