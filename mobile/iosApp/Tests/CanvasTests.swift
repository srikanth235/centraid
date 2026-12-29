import CoreGraphics
import Foundation
import SwiftUI
import UIKit
import XCTest
@testable import CentraidApp

final class CanvasTests: XCTestCase {
    func testDayClockFitsTheGutterAndReplacesOnlyCollidingHourMarks() {
        for size in DynamicTypeSize.allCases {
            let room: CGFloat = CalendarGridMath.stripWidth(for: size) - CalendarGridMath.labelGap
            let held: DynamicTypeSize = min(size, Theme.reflowSize)
            let width = { (words: String, rung: KitType) -> CGFloat in
                let font: UIFont = Theme.uiFont(rung.role, .light, held)
                return (words as NSString).size(withAttributes: [.font: font]).width
            }
            for clock in ["12:59", "23:59", "20:09"] {
                XCTAssertLessThanOrEqual(width(clock, .badge) + 2 * CalendarGridMath.badgeInset, room, "\(clock) at \(size)")
            }
            for hour in ["Noon", "Midday", "23:00"] {
                XCTAssertLessThanOrEqual(width(hour, .hour), room, "\(hour) at \(size)")
            }
            XCTAssertLessThanOrEqual(width("10", .hour) + 1 + width("PM", .ampm), room)
        }
        XCTAssertEqual(CalendarGridMath.stripWidth(for: .large), 52)
        XCTAssertEqual(
            CalendarGridMath.hourGutterWidth(for: .large, view: .day),
            CalendarGridMath.hourGutterWidth(for: .large, view: .threeDays)
        )
        XCTAssertEqual(CalendarGridMath.nowLabel(minute: 1209, twelveHour: true), "8:09")
        XCTAssertEqual(CalendarGridMath.nowLabel(minute: 5, twelveHour: true), "12:05")
        XCTAssertEqual(CalendarGridMath.nowLabel(minute: 1209, twelveHour: false), "20:09")
        XCTAssertTrue(CalendarGridMath.showsHourMark(11, now: nil))
        XCTAssertTrue(CalendarGridMath.showsHourMark(11, now: 635))
        for minute: UInt32 in [636, 647, 648, 660, 668, 674, 680, 684] {
            XCTAssertFalse(CalendarGridMath.showsHourMark(11, now: minute))
            XCTAssertTrue(CalendarGridMath.showsHourMark(12, now: minute))
        }
        XCTAssertTrue(CalendarGridMath.showsHourMark(11, now: 685))
        XCTAssertFalse(CalendarGridMath.showsHourMark(0, now: 0))
        XCTAssertTrue(CalendarGridMath.showsHourMark(23, now: 1440))
    }

    func testDayClockAndHoursStayCenteredAtBothDayEdges() {
        let row = CalendarGridMath.hourHeight
        let inset = CalendarGridMath.gridEdge
        let extent = CalendarGridMath.totalGridHeight + 2 * inset
        for hour in 0..<24 {
            let rule = inset + CalendarGridMath.minuteOffset(UInt32(hour * 60))
            XCTAssertEqual(rule, (CGFloat(hour) + 0.5) * row)
        }
        for minute: UInt32 in [0, 1, 931, 1439] {
            let clockTop = CalendarGridMath.minuteOffset(minute)
            let line = inset + CGFloat(minute) * row / 60
            XCTAssertEqual(clockTop + row / 2, line)
            XCTAssertGreaterThanOrEqual(clockTop, 0)
            XCTAssertLessThanOrEqual(clockTop + row, extent)
        }
    }

    func testYearBoardKeepsTwoDigitDatesReadableAsTextGrows() {
        XCTAssertEqual(CalendarGridMath.yearMonthColumns(width: 402, digitSize: 9, size: .large), 3)
        XCTAssertEqual(CalendarGridMath.yearMonthColumns(width: 375, digitSize: 14, size: .xxLarge), 2)
        XCTAssertEqual(CalendarGridMath.yearMonthColumns(width: 260, digitSize: 14, size: .xxLarge), 1)
        XCTAssertEqual(CalendarGridMath.yearMonthColumns(width: 820, digitSize: 14, size: .xxxLarge), 1)
    }

    func testAMonthCellNamesItsEventsUntilTheLargestTextSizes() {
        XCTAssertTrue(CalendarGridMath.monthCellNamesEvents(.large))
        XCTAssertTrue(CalendarGridMath.monthCellNamesEvents(.xxLarge))
        XCTAssertFalse(CalendarGridMath.monthCellNamesEvents(.xxxLarge))
        XCTAssertFalse(CalendarGridMath.monthCellNamesEvents(.accessibility3))
        XCTAssertLessThan(KitType.cell.size, KitType.meta.size)
    }

    func testAWeekTitleIsCutBetweenWords() {
        XCTAssertEqual(CalendarGridMath.titleCuts("Coffee with  Leo"), ["Coffee with Leo", "Coffee with", "Coffee"])
        XCTAssertEqual(CalendarGridMath.titleCuts("Dentist"), ["Dentist"])
        XCTAssertEqual(CalendarGridMath.titleCuts(""), [])
    }

    // MARK: - ChartCanvasView

    func testUnsetRoomMomentDoesNotParseAsToday() {
        XCTAssertNil(RoomMomentCodec.parse(
            "",
            kind: .day,
            zone: "America/Los_Angeles"
        ))
        XCTAssertNotNil(RoomMomentCodec.parse(
            "2026-11-28",
            kind: .day,
            zone: "America/Los_Angeles"
        ))
    }

    func testChartLayoutEmptyState() {
        var chart = Centraid_Core_V1_RoomChart()
        chart.selectorID = "chart-empty"
        chart.emptySentence = "No readings yet."

        let layout = ChartLayout.build(from: chart)
        XCTAssertFalse(layout.hasData)
        XCTAssertTrue(layout.entries.isEmpty)
        XCTAssertTrue(layout.barRects.isEmpty)
        XCTAssertEqual(
            ChartLayout.spokenSummary(summary: chart.summary, emptySentence: chart.emptySentence, activeEntry: nil),
            "No readings yet."
        )
    }

    func testCalendarHourLabelsFollowLocaleHourCycle() {
        let zone = TimeZone(secondsFromGMT: 0)!
        let twelveHour = CalendarGridMath.hourLabels(locale: Locale(identifier: "en_US"), timeZone: zone)
        let twentyFourHour = CalendarGridMath.hourLabels(locale: Locale(identifier: "en_GB"), timeZone: zone)

        XCTAssertEqual(twelveHour.count, 24)
        XCTAssertTrue(twelveHour[0].localizedCaseInsensitiveContains("AM"))
        XCTAssertTrue(twelveHour[13].localizedCaseInsensitiveContains("PM"))
        XCTAssertEqual(twentyFourHour.count, 24)
        XCTAssertTrue(twentyFourHour[13].contains("13"))
    }

    func testCalendarHourMarksReadLikeApplesCalendar() {
        let zone = TimeZone(secondsFromGMT: 0)!
        let us = CalendarGridMath.hourMarks(locale: Locale(identifier: "en_US"), timeZone: zone)
        XCTAssertEqual(us[0], CalendarHourMark(hour: "12", ampm: "AM"))
        XCTAssertEqual(us[5], CalendarHourMark(hour: "5", ampm: "AM"))
        XCTAssertEqual(us[12], CalendarHourMark(hour: "Noon", ampm: ""))
        XCTAssertEqual(us[17], CalendarHourMark(hour: "5", ampm: "PM"))
        let au = CalendarGridMath.hourMarks(locale: Locale(identifier: "en_AU"), timeZone: zone)
        XCTAssertEqual(au[12].hour, "Midday")
        let gb = CalendarGridMath.hourMarks(locale: Locale(identifier: "en_GB"), timeZone: zone)
        XCTAssertEqual(gb[5], CalendarHourMark(hour: "05:00", ampm: ""))
        XCTAssertEqual(gb[12], CalendarHourMark(hour: "12:00", ampm: ""))
        XCTAssertLessThan(KitType.ampm.size, KitType.hour.size)
    }

    func testASmallAmountShowsAsALineAndNothingAsNothing() {
        XCTAssertEqual(ChartBarRect.height(from: 100, to: 99.9, value: 1), 2)
        XCTAssertEqual(ChartBarRect.height(from: 100, to: 100.1, value: -1), 2)
        XCTAssertEqual(ChartBarRect.height(from: 100, to: 60, value: 40), 40)
        XCTAssertEqual(ChartBarRect.height(from: 100, to: 100, value: 0), 0)
    }

    func testABarStillRunningIsLighterThanAFinishedOne() {
        let running = ChartBarRect.strength(running: true, faded: false)
        XCTAssertLessThan(running, ChartBarRect.strength(running: false, faded: false))
        XCTAssertGreaterThan(running, ChartBarRect.strength(running: true, faded: true))
        var chart = Centraid_Core_V1_RoomChart()
        chart.series = [.with {
            $0.mark = .bar
            $0.points = [.with { $0.id = "whole"; $0.y = 2 }, .with { $0.id = "today"; $0.x = 1; $0.y = 1; $0.running = true }]
        }]
        XCTAssertEqual(ChartLayout.build(from: chart).barRects.map(\.running), [false, true])
    }

    func testATapPicksTheBarUnderTheFinger() {
        var chart = Centraid_Core_V1_RoomChart()
        chart.series = [Centraid_Core_V1_RoomChartSeries.with { series in
            series.mark = .bar
            series.points = (0..<3).map { at in
                Centraid_Core_V1_RoomChartPoint.with { $0.id = "day-\(at)"; $0.x = Double(at); $0.y = Double(at + 1) }
            }
        }]
        let layout = ChartLayout.build(from: chart)
        let size = CGSize(width: 300, height: 196)
        XCTAssertEqual(layout.nearestPointID(at: CGPoint(x: 150, y: 190), in: size), "day-1")
        XCTAssertEqual(layout.nearestPointID(at: CGPoint(x: 290, y: 20), in: size), "day-2")
    }

    func testChartLayoutStackedAndGroupedBars() {
        var p1 = Centraid_Core_V1_RoomChartPoint()
        p1.id = "s1-d1"
        p1.x = 1
        p1.y = 40
        p1.xLabel = "Mon"
        p1.yLabel = "40"

        var p2 = Centraid_Core_V1_RoomChartPoint()
        p2.id = "s2-d1"
        p2.x = 1
        p2.y = 30
        p2.xLabel = "Mon"
        p2.yLabel = "30"

        var p3 = Centraid_Core_V1_RoomChartPoint()
        p3.id = "s3-d1"
        p3.x = 1
        p3.y = 50
        p3.xLabel = "Mon"
        p3.yLabel = "50"

        var s1 = Centraid_Core_V1_RoomChartSeries()
        s1.id = "food"
        s1.label = "Food"
        s1.mark = .bar
        s1.stack = "spend"
        s1.points = [p1]

        var s2 = Centraid_Core_V1_RoomChartSeries()
        s2.id = "travel"
        s2.label = "Travel"
        s2.mark = .bar
        s2.stack = "spend"
        s2.points = [p2]

        var s3 = Centraid_Core_V1_RoomChartSeries()
        s3.id = "income"
        s3.label = "Income"
        s3.mark = .bar
        s3.points = [p3]

        var chart = Centraid_Core_V1_RoomChart()
        chart.selectorID = "money-chart"
        chart.summary = "Weekly spending"
        chart.series = [s1, s2, s3]

        let layout = ChartLayout.build(from: chart)
        XCTAssertTrue(layout.hasData)
        XCTAssertTrue(layout.domain.hasBars)
        XCTAssertEqual(layout.domain.yMin, 0, accuracy: 0.001)
        XCTAssertGreaterThanOrEqual(layout.domain.yMax, 70)
        XCTAssertEqual(layout.legendItems.count, 3)

        XCTAssertEqual(layout.barRects.count, 3)
        XCTAssertEqual(
            ChartLayout.adjacentPointID(in: layout.entries, currentID: layout.entries[0].id, step: 1),
            layout.entries[1].id
        )
        XCTAssertNil(ChartLayout.adjacentPointID(in: layout.entries, currentID: layout.entries[0].id, step: -1))
        XCTAssertEqual(layout.barRects[0].slotCount, 2)
        XCTAssertEqual(layout.barRects[0].slotIndex, 0)
        XCTAssertEqual(layout.barRects[1].slotIndex, 0)
        XCTAssertEqual(layout.barRects[1].yBase, 40, accuracy: 0.001)
        XCTAssertEqual(layout.barRects[1].yTop, 70, accuracy: 0.001)
        XCTAssertEqual(layout.barRects[2].slotIndex, 1)

        let active = layout.activeEntry(for: "s2-d1")
        XCTAssertEqual(active?.yDisplay ?? 0, 70, accuracy: 0.001)
        XCTAssertEqual(active.map(ChartLayout.readoutLabel(for:)), "Mon · 30")
    }

    func testChartLayoutRangeBandAndScrubHitTesting() {
        var pt1 = Centraid_Core_V1_RoomChartPoint()
        pt1.id = "day-1"
        pt1.x = 0
        pt1.y = 62
        pt1.yLow = 55
        pt1.yHigh = 72
        pt1.xLabel = "Mon"
        pt1.yLabel = "62 bpm"

        var pt2 = Centraid_Core_V1_RoomChartPoint()
        pt2.id = "day-2"
        pt2.x = 1
        pt2.y = 68
        pt2.yLow = 58
        pt2.yHigh = 78
        pt2.xLabel = "Tue"
        pt2.yLabel = "68 bpm"

        var pt3 = Centraid_Core_V1_RoomChartPoint()
        pt3.id = "day-3"
        pt3.x = 2
        pt3.y = 60
        pt3.yLow = 52
        pt3.yHigh = 70
        pt3.xLabel = "Wed"
        pt3.yLabel = "60 bpm"

        var series = Centraid_Core_V1_RoomChartSeries()
        series.id = "hr"
        series.mark = .line
        series.points = [pt1, pt2, pt3]

        var chart = Centraid_Core_V1_RoomChart()
        chart.selectorID = "health-hr"
        chart.summary = "Heart rate trend"
        chart.series = [series]

        let layout = ChartLayout.build(from: chart)
        XCTAssertLessThanOrEqual(layout.domain.yMin, 52)
        XCTAssertGreaterThanOrEqual(layout.domain.yMax, 78)

        let plotSize = CGSize(width: 300, height: 196)
        XCTAssertEqual(layout.nearestPointID(at: CGPoint(x: 12, y: 100), in: plotSize), "day-1")
        XCTAssertEqual(layout.nearestPointID(at: CGPoint(x: 150, y: 100), in: plotSize), "day-2")
        XCTAssertEqual(layout.nearestPointID(at: CGPoint(x: 290, y: 100), in: plotSize), "day-3")

        let active = layout.activeEntry(for: "day-2")
        XCTAssertEqual(
            ChartLayout.spokenSummary(summary: chart.summary, emptySentence: "", activeEntry: active),
            "Heart rate trend. Tue · 68 bpm"
        )
    }

    // MARK: - CalendarGridCanvasView

    func testCalendarGridLaneAssignment() {
        var a = Centraid_Core_V1_RoomCalendarItem()
        a.selectorID = "ev-a"
        a.startMinute = 540
        a.endMinute = 600

        var b = Centraid_Core_V1_RoomCalendarItem()
        b.selectorID = "ev-b"
        b.startMinute = 570
        b.endMinute = 660

        var c = Centraid_Core_V1_RoomCalendarItem()
        c.selectorID = "ev-c"
        c.startMinute = 600
        c.endMinute = 660

        var d = Centraid_Core_V1_RoomCalendarItem()
        d.selectorID = "ev-d"
        d.startMinute = 720
        d.endMinute = 780

        var allDay = Centraid_Core_V1_RoomCalendarItem()
        allDay.selectorID = "ev-all"
        allDay.allDay = true

        let placements = CalendarGridMath.assignLanes([d, b, allDay, c, a])
        XCTAssertEqual(placements.count, 4)

        let byID = Dictionary(uniqueKeysWithValues: placements.map { ($0.id, $0) })
        XCTAssertEqual(byID["ev-a"]?.lane, 0)
        XCTAssertEqual(byID["ev-a"]?.laneCount, 2)
        XCTAssertEqual(byID["ev-b"]?.lane, 1)
        XCTAssertEqual(byID["ev-b"]?.laneCount, 2)
        XCTAssertEqual(byID["ev-c"]?.lane, 0)
        XCTAssertEqual(byID["ev-c"]?.laneCount, 2)
        XCTAssertEqual(byID["ev-d"]?.lane, 0)
        XCTAssertEqual(byID["ev-d"]?.laneCount, 1)
    }

    func testCalendarMinimumHeightCardsKeepNearbyStartsInSeparateLanes() {
        let items = [("reminder", 900, 930), ("event", 930, 990)].map { id, start, end in
            Centraid_Core_V1_RoomCalendarItem.with {
                $0.selectorID = id
                $0.startMinute = UInt32(start)
                $0.endMinute = UInt32(end)
            }
        }

        for minimumHeight in [44, 68] {
            let placements = CalendarGridMath.assignLanes(
                items,
                minimumDurationMinutes: UInt32(minimumHeight)
            )
            let byID = Dictionary(uniqueKeysWithValues: placements.map { ($0.id, $0) })
            XCTAssertEqual(byID["reminder"]?.laneCount, 2)
            XCTAssertEqual(byID["event"]?.laneCount, 2)
            XCTAssertNotEqual(byID["reminder"]?.lane, byID["event"]?.lane)
        }
    }

    func testCalendarGridYearPayloadGroupsRealDaysIntoMondayAlignedMonths() {
        XCTAssertEqual(CalendarGridMath.snapMinute(-10), 0)
        XCTAssertEqual(CalendarGridMath.snapMinute(68), 75)
        XCTAssertEqual(CalendarGridMath.snapMinute(1438), 1425)
        var calendar = Calendar(identifier: .gregorian)
        guard let utc = TimeZone(secondsFromGMT: 0) else {
            return XCTFail("UTC must be constructible")
        }
        calendar.timeZone = utc
        guard let start = calendar.date(from: DateComponents(year: 2026, month: 1, day: 1)) else {
            return XCTFail("the Gregorian test year must be constructible")
        }
        var days: [Centraid_Core_V1_RoomCalendarDay] = []
        for offset in 0..<365 {
            guard let date = calendar.date(byAdding: .day, value: offset, to: start) else {
                return XCTFail("each day in the test year must be constructible")
            }
            let parts = calendar.dateComponents([.year, .month, .day], from: date)
            guard let year = parts.year, let month = parts.month, let number = parts.day else {
                return XCTFail("year, month and day must be available")
            }
            let monthName = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][month - 1]
            days.append(.with {
                $0.day = String(format: "%04d-%02d-%02d", year, month, number)
                $0.label = "Mon \(number) \(monthName)"
                $0.numberLabel = "\(number)"
                if number == 1 { $0.monthLabel = monthName }
            })
        }

        let groups = CalendarGridMath.groupDaysByMonth(days, firstWeekday: 1)
        XCTAssertEqual(groups.count, 12)
        XCTAssertEqual(groups.map(\.days.count).reduce(0, +), 365)
        XCTAssertEqual(groups.first?.title, "Jan")
        XCTAssertEqual(groups.first?.leadingBlankCount, 3)
        XCTAssertEqual(CalendarGridMath.trailingBlankCount(groups[0]), 42 - 3 - 31)
        XCTAssertEqual(CalendarGridMath.yearCellLabel(groups[0].days[0]), "1")
        XCTAssertEqual(CalendarGridMath.monthTargetDay(groups[0]), "2026-01-01")
        XCTAssertEqual(CalendarGridMath.monthAccessibilityLabel(groups[0]), "Jan 2026")
    }

    func testYearMonthsStartOnTheGridsFirstWeekday() {
        XCTAssertEqual(CalendarGridMath.leadingBlankCount(for: "2026-01-01", firstWeekday: 1), 3)
        XCTAssertEqual(CalendarGridMath.leadingBlankCount(for: "2026-01-01", firstWeekday: 7), 4)
        XCTAssertEqual(CalendarGridMath.leadingBlankCount(for: "2026-11-01", firstWeekday: 7), 0)
        XCTAssertEqual(CalendarGridMath.leadingBlankCount(for: "2026-11-01", firstWeekday: 6), 1)
    }

    // MARK: - NoteEditorCanvasView

    private func noteEditor(_ title: String, _ body: String, accepted: UInt64, rev: UInt64 = 0) -> Centraid_Core_V1_RoomNoteEditor {
        .with {
            $0.title = title
            $0.body = body
            $0.acceptedSeq = accepted
            $0.rev = rev
        }
    }

    func testAnAnswerToAnEarlierEditNeverReplacesNewerWords() throws {
        let caret = NSRange(location: 0, length: 0)
        var sync = NoteEditorSync(noteEditor("", "", accepted: 12))
        XCTAssertNil(sync.edit(title: "", body: "", selection: caret))
        XCTAssertEqual(try XCTUnwrap(sync.edit(title: "Gard", body: "", selection: caret)).seq, 13)
        XCTAssertEqual(try XCTUnwrap(sync.edit(title: "Garden plan", body: "", selection: caret)).seq, 14)

        XCTAssertFalse(sync.takes(noteEditor("Gard", "", accepted: 13), writing: true))
        XCTAssertFalse(sync.takes(noteEditor("Gard", "", accepted: 13), writing: false))
        XCTAssertFalse(sync.takes(noteEditor("Garden plan", "", accepted: 14), writing: true))
        var failed = noteEditor("Garden plan", "", accepted: 14)
        failed.autosave.refused = true
        XCTAssertFalse(sync.takes(failed, writing: true), "a failed save leaves the words and the caret alone")
        XCTAssertTrue(sync.takes(noteEditor("Garden plan", "[[Ada]]", accepted: 14), writing: true), "a pick the member made")
    }

    func testAChangeFromOutsideWaitsUntilTheMemberStopsWriting() throws {
        let caret = NSRange(location: 0, length: 0)
        let outside = noteEditor("Trip", "Porto", accepted: 1, rev: 1)
        var sync = NoteEditorSync(noteEditor("Trip", "Lisbon", accepted: 1))
        XCTAssertFalse(sync.takes(outside, writing: true))
        XCTAssertEqual(try XCTUnwrap(sync.edit(title: "Trip", body: "Lisbon!", selection: caret)).rev, 0, "the core learns what was typed over")
        XCTAssertTrue(sync.takes(noteEditor("Trip", "Porto", accepted: 2, rev: 1), writing: false))
        XCTAssertEqual(try XCTUnwrap(sync.edit(title: "Trip", body: "Porto!", selection: caret)).rev, 1)
    }

    func testCaretLandsAfterAPickedMention() {
        let before = "Ask @Li"
        let after = "Ask [[Lia Moreno]]"
        let caret = NoteCaret.after(replacing: before, with: after)
        XCTAssertEqual(caret, (after as NSString).length)
        XCTAssertNil(NoteTriggerDetector.detect(in: after, cursor: caret))
        let middle = NoteCaret.after(replacing: "Ask @Li then go", with: "Ask [[Lia]] then go")
        XCTAssertEqual(middle, ("Ask [[Lia]]" as NSString).length)
    }

    func testMissingLinkBarShowsOnlyOnTheLinkWithNoSuggestions() {
        let start = ("Plan: " as NSString).length
        let end = ("Plan: [[Old plan]]" as NSString).length
        XCTAssertTrue(NoteMissingLink.shown(start: start, end: end, caret: start + 3, mentionOpen: false))
        XCTAssertTrue(NoteMissingLink.shown(start: start, end: end, caret: end, mentionOpen: false))
        XCTAssertFalse(NoteMissingLink.shown(start: start, end: end, caret: end + 4, mentionOpen: false))
        XCTAssertFalse(NoteMissingLink.shown(start: start, end: end, caret: start + 3, mentionOpen: true))
        XCTAssertFalse(NoteMissingLink.shown(start: 0, end: 0, caret: 0, mentionOpen: false))
    }

    func testNoteTriggerDetector() {
        XCTAssertEqual(
            NoteTriggerDetector.detect(in: "See [[Lisbon"),
            NoteTriggerDetector.Match(trigger: "[[", query: "Lisbon")
        )
        XCTAssertNil(NoteTriggerDetector.detect(in: "See [[Lisbon]] today"))
        XCTAssertEqual(
            NoteTriggerDetector.detect(in: "Ask @Ana"),
            NoteTriggerDetector.Match(trigger: "@", query: "Ana")
        )
        XCTAssertEqual(
            NoteTriggerDetector.detect(in: "@"),
            NoteTriggerDetector.Match(trigger: "@", query: "")
        )
        XCTAssertNil(NoteTriggerDetector.detect(in: "Email ana@example.com"))
        XCTAssertNil(NoteTriggerDetector.detect(in: "Ask @Ana\nNext line"))
        XCTAssertEqual(
            NoteTriggerDetector.detect(in: "Ask @Ana\nNext line", cursor: 8),
            NoteTriggerDetector.Match(trigger: "@", query: "Ana")
        )
        XCTAssertEqual(
            NoteTriggerDetector.detect(in: "Ask @Pri\n", cursor: 8),
            NoteTriggerDetector.Match(trigger: "@", query: "Pri")
        )
        XCTAssertNil(NoteTriggerDetector.detect(in: "Ask @Pri\n", cursor: 3))
        XCTAssertEqual(
            NoteTriggerDetector.detect(in: "Plan #tra"),
            NoteTriggerDetector.Match(trigger: "#", query: "tra")
        )
        XCTAssertEqual(
            NoteTriggerDetector.detect(in: "#"),
            NoteTriggerDetector.Match(trigger: "#", query: "")
        )
        XCTAssertNil(NoteTriggerDetector.detect(in: "# Heading"))
        XCTAssertNil(NoteTriggerDetector.detect(in: "item#3 and #1"))
    }

    func testAHashTagInANoteStaysWords() {
        let text = "Ask [[Lia Moreno]] and @Tomás about #road-trip, not # Heading or a#b"
        let found = NoteMentionSpans.ranges(in: text).map { (text as NSString).substring(with: $0) }
        XCTAssertEqual(Set(found), ["[[Lia Moreno]]", "@Tomás"])
    }

    func testMarkupHidesUntilTheCaretIsInsideTheToken() {
        let text = "# Plan\n- [x] Milk\nSee [[Packing list]]"
        let ns = text as NSString
        let away = NoteMarkup.plan(for: text, caret: NSRange(location: ns.length, length: 0))
        XCTAssertEqual(away.checks.map(\.checked), [true])
        XCTAssertEqual(away.hidden.map { ns.substring(with: $0) }, ["# ", "- [x] "])
        let inLink = ns.range(of: "Packing").location
        let inside = NoteMarkup.plan(for: text, caret: NSRange(location: inLink, length: 0))
        XCTAssertFalse(inside.hidden.contains { ns.substring(with: $0) == "[[" })
        XCTAssertTrue(away.hidden.isEmpty == false)
        let atMark = NoteMarkup.plan(for: text, caret: NSRange(location: ns.range(of: "- [x]").location + 2, length: 0))
        XCTAssertTrue(atMark.checks.isEmpty)
        XCTAssertEqual(NoteMarkup.toggled("- [ ] a", prefixAt: 0), "- [x] a")
        XCTAssertEqual(NoteMarkup.toggled("- [x] a", prefixAt: 0), "- [ ] a")
    }

    func testReturnContinuesAndEndsListsAtTheSharedUtf16Caret() throws {
        for row in try NoteFormattingFixture.load().returns {
            let at = NSRange(location: row.caret, length: 0)
            let edit = NoteMarkdownFormat.listReturn(in: row.before, range: at, replacement: "\n")
                ?? (range: at, text: "\n")
            let body = (row.before as NSString).replacingCharacters(in: edit.range, with: edit.text)
            XCTAssertEqual(body, row.after, row.before)
            XCTAssertEqual(edit.range.location + edit.text.utf16.count, row.newCaret, row.before)
        }
        let body = "- [ ] Tea"
        XCTAssertNil(NoteMarkdownFormat.listReturn(
            in: body, range: NSRange(location: 9, length: 0), replacement: "\nCoffee\n"
        ))
        XCTAssertNil(NoteMarkdownFormat.listReturn(
            in: body, range: NSRange(location: 6, length: 3), replacement: "\n"
        ))
    }

    func testTheStyleMenuTicksWhatTheSelectionStandsIn() throws {
        let formats: [String: Centraid_Core_V1_RoomNoteFormat] = [
            "heading": .heading, "checklist": .checklist, "bullet": .bullets, "number": .numbers, "bold": .bold, "italic": .italic,
        ]
        for row in try NoteFormattingFixture.load().styles {
            let page = NotePage(body: row.body, parts: [])
            let on = NoteMarkdownFormat.inForce(
                page, NoteSpot(part: 0), NSRange(location: row.start, length: row.end - row.start)
            )
            XCTAssertEqual(on, Set(row.on.compactMap { formats[$0] }), row.body)
        }
    }

    func testAListLineIsReadWithItsDepthAndMark() {
        let text = "- [ ] box\n10. ten\n  - in\nplain"
        let words = text as NSString
        let lists = NoteMarkup.plan(for: text, caret: NSRange(location: 0, length: 0)).lists
        XCTAssertEqual(lists.map { words.substring(with: $0.marker) }, ["10.", "-"])
        XCTAssertEqual(lists.map(\.indent.length), [0, 2])
        XCTAssertEqual(words.substring(with: lists[1].line), "  - in\n")
    }

    func testNoteSuggestionsFollowBodyFocusEvenWithoutAnOnscreenKeyboard() {
        var editor = noteEditor("Garden", "#Ro", accepted: 1)
        XCTAssertFalse(editor.showsSuggestions(bodyFocused: true))
        editor.suggest.candidates = [.init()]
        XCTAssertTrue(editor.showsSuggestions(bodyFocused: true))
        XCTAssertFalse(editor.showsSuggestions(bodyFocused: false))
        editor.suggest.candidates = []
        XCTAssertFalse(editor.showsSuggestions(bodyFocused: true))
        editor.suggest.unavailable = "No matches"
        XCTAssertTrue(editor.showsSuggestions(bodyFocused: true))
        XCTAssertFalse(editor.showsSuggestions(bodyFocused: false))
        editor.readOnly = true
        XCTAssertFalse(editor.showsSuggestions(bodyFocused: true))
    }

    func testNoteSuggestionsAtTheCaret() throws {
        let cases = try NoteFormattingFixture.load().suggestions
        XCTAssertFalse(cases.isEmpty)
        for row in cases {
            let expected = row.trigger.map { NoteTriggerDetector.Match(trigger: $0, query: row.query ?? "") }
            XCTAssertEqual(NoteTriggerDetector.detect(in: row.body, cursor: row.caret), expected, row.body)
        }
    }

    func testNoteStyledTextAndHiddenMarkersAtTheCaret() throws {
        let cases = try NoteFormattingFixture.load().markup
        XCTAssertFalse(cases.isEmpty)
        for row in cases {
            let plan = NoteMarkup.plan(for: row.body, caret: NSRange(location: row.caret, length: 0))
            let shown = NSMutableString(string: row.body)
            for range in plan.hidden.sorted(by: { $0.location > $1.location }) {
                shown.deleteCharacters(in: range)
            }
            XCTAssertEqual(shown as String, row.shown, row.body)
            let italic = plan.italic.map {
                (row.body as NSString).substring(with: NSRange(location: $0.location + 1, length: $0.length - 2))
            }
            XCTAssertEqual(italic, row.italic, row.body)
        }
    }
}

private struct NoteFormattingFixture: Decodable {
    struct Return: Decodable {
        let before, after: String
        let caret, newCaret: Int
    }

    struct Markup: Decodable {
        let body, shown: String
        let caret: Int
        let italic: [String]
    }

    struct Styles: Decodable {
        let body: String
        let start, end: Int
        let on: [String]
    }

    struct Suggestion: Decodable {
        let body: String
        let caret: Int
        let trigger, query: String?
    }

    let returns: [Return]
    let markup: [Markup]
    let suggestions: [Suggestion]
    let styles: [Styles]

    static func load() throws -> Self {
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let data = try Data(contentsOf: root.appending(path: "contracts/screens/note-formatting.json"))
        return try JSONDecoder().decode(Self.self, from: data)
    }
}

extension CanvasTests {
    func testTheHourGutterWidensWhereTheHeldLabelsOutgrowIt() {
        XCTAssertEqual(CalendarGridMath.hourGutterWidth(for: .large), CalendarGridMath.hourGutterWidth)
        XCTAssertGreaterThan(CalendarGridMath.hourGutterWidth(for: .xxxLarge), CalendarGridMath.hourGutterWidth)
        XCTAssertEqual(
            CalendarGridMath.hourGutterWidth(for: .accessibility5),
            CalendarGridMath.hourGutterWidth(for: .xxxLarge)
        )
    }

    @MainActor func testAChecklistLineEditsAtTheReadingRowPitch() {
        XCTAssertEqual(NoteChecklistMetrics.circle, 18)
        for lineHeight in [19.5, 24, 30, 44, 72] as [CGFloat] {
            let style = NoteBodyTextEditor.checklistParagraphStyle(lineHeight: lineHeight)
            XCTAssertEqual(style.firstLineHeadIndent, NoteChecklistMetrics.circle + NoteChecklistMetrics.gap)
            XCTAssertEqual(style.headIndent, style.firstLineHeadIndent)
            XCTAssertEqual(style.minimumLineHeight, lineHeight)
            let pitch = style.paragraphSpacingBefore + lineHeight + style.paragraphSpacing
            XCTAssertEqual(pitch, max(34, lineHeight + 4))
            XCTAssertEqual(
                pitch,
                NoteChecklistMetrics.rowHeight(lineHeight) + NoteChecklistMetrics.stackGap
            )
        }
        XCTAssertEqual(
            NoteBodyTextEditor.ordinaryParagraphStyle(lineHeight: 24).paragraphSpacing,
            NoteChecklistMetrics.stackGap
        )
    }

    @MainActor func testChecklistTargetsMeetAtTheMidpointAndStayClearOfTheWords() {
        let centers: [CGFloat] = [25, 59, 93, 163]
        let frames = centers.indices.map { NoteChecklistMetrics.hitFrame(at: $0, centers: centers) }
        for (index, frame) in frames.enumerated() {
            XCTAssertEqual(frame.width, 44)
            XCTAssertEqual(frame.maxX, NoteChecklistMetrics.indent)
            XCTAssertGreaterThanOrEqual(frame.height, 34)
            XCTAssertTrue(frame.contains(CGPoint(x: 9, y: centers[index])))
        }
        XCTAssertEqual(frames[0].maxY, 42)
        XCTAssertEqual(frames[1].minY, 42)
        XCTAssertEqual(frames[1].maxY, frames[2].minY)
        XCTAssertEqual(frames[3].height, 44)
    }

    @MainActor func testABlankSeparatorCostsReadingsBlockGap() {
        let style = NoteBodyTextEditor.separatorParagraphStyle()
        let ordinary = NoteBodyTextEditor.ordinaryParagraphStyle(lineHeight: 21.5)
        XCTAssertEqual(style.minimumLineHeight, style.maximumLineHeight)
        XCTAssertEqual(
            ordinary.paragraphSpacing + style.minimumLineHeight + style.paragraphSpacing,
            NoteChecklistMetrics.stackGap + NoteChecklistMetrics.separator + NoteChecklistMetrics.stackGap
        )
    }
}
