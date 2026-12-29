import SwiftUI

struct CalendarTimedPlacement: Equatable, Sendable, Identifiable {
    let id: String
    let item: Centraid_Core_V1_RoomCalendarItem
    let startMinute: UInt32
    let endMinute: UInt32
    let lane: Int
    let laneCount: Int
}

struct CalendarDayLayout: Sendable, Identifiable {
    let id: String
    let day: Centraid_Core_V1_RoomCalendarDay
    let allDayItems: [Centraid_Core_V1_RoomCalendarItem]
    let timedPlacements: [CalendarTimedPlacement]
}

struct CalendarHourMark: Equatable, Sendable {
    let hour: String
    let ampm: String
}

struct CalendarMonthGroup: Sendable, Identifiable {
    let id: String
    let title: String
    let leadingBlankCount: Int
    let days: [Centraid_Core_V1_RoomCalendarDay]
}

enum CalendarGridMath {
    static let yearSpacing: CGFloat = 10

    /// A two-digit date, including bold Today, must fit seven times inside each month.
    /// Keep at least one point between dates even before the large-text layout takes over.
    static func yearMonthColumns(width: CGFloat, digitSize: CGFloat, size: DynamicTypeSize) -> Int {
        guard size < Theme.reflowSize else { return 1 }
        let font = UIFont.centraid(digitSize, weight: .bold)
        let cellWidth = ("88" as NSString).size(withAttributes: [.font: font]).width + 1
        let cardWidth = 2 * yearSpacing + 7 * cellWidth
        let available = width - 2 * CentraidGeometry.pageMargin
        if available >= 3 * cardWidth + 2 * yearSpacing { return 3 }
        if available >= 2 * cardWidth + yearSpacing { return 2 }
        return 1
    }

    /// A Month cell names its events while their lines fit, and falls back to one dot at the largest
    /// text sizes, where seven columns leave no room for a word (owner, 2026-12-04).
    static func monthCellNamesEvents(_ size: DynamicTypeSize) -> Bool {
        size < Theme.reflowSize
    }

    static let hourHeight: CGFloat = 60
    static let totalGridHeight: CGFloat = hourHeight * 24
    // Align the first rule with the center of the gutter’s first hour, and leave
    // the same room at the bottom for a full clock badge at 23:59.
    static let gridEdge: CGFloat = hourHeight / 2
    static let hourGutterWidth: CGFloat = 46

    static func hourGutterWidth(for size: DynamicTypeSize, view: Centraid_Core_V1_RoomCalendarView = .week) -> CGFloat {
        if view == .day || view == .threeDays { return stripWidth(for: size) - eventInset }
        return size >= Theme.reflowSize ? 66 : hourGutterWidth
    }

    static let eventInset: CGFloat = 2
    static let labelGap: CGFloat = 6
    static let badgeInset: CGFloat = 6

    /// From the edge of the screen to where events start, in Day and Three days. The now badge is
    /// the widest thing in it, so larger text widens it by what the badge needs.
    static func stripWidth(for size: DynamicTypeSize) -> CGFloat {
        let font: UIFont = Theme.uiFont(KitType.badge.role, .light, min(size, Theme.reflowSize))
        let clock: CGFloat = ("00:00" as NSString).size(withAttributes: [.font: font]).width
        let badge: CGFloat = clock + 2 * badgeInset
        return max(52, badge.rounded(.up) + labelGap)
    }

    static func showsHourMark(_ hour: Int, now: UInt32?) -> Bool {
        guard let now, now < 1440 else { return true }
        return abs(Int(now) - hour * 60) > 24
    }

    /// A title and the same without its last word, and so on down to its first.
    static func titleCuts(_ title: String) -> [String] {
        let words = title.split(separator: " ")
        return words.indices.reversed().map { words[...$0].joined(separator: " ") }
    }

    static var hourLabels: [String] {
        hourLabels(locale: .current, timeZone: .current)
    }

    static func hourLabels(locale: Locale, timeZone: TimeZone) -> [String] {
        let formatter = DateFormatter()
        formatter.calendar = Calendar(identifier: .gregorian)
        formatter.locale = locale
        formatter.timeZone = timeZone
        formatter.dateFormat = DateFormatter.dateFormat(fromTemplate: "jmm", options: 0, locale: locale)
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        return (0..<24).map { hour in
            var components = DateComponents()
            components.year = 2001
            components.month = 1
            components.day = 1
            components.hour = hour
            guard let date = calendar.date(from: components) else { return "" }
            return formatter.string(from: date)
        }
    }

    static var hourMarks: [CalendarHourMark] {
        hourMarks(locale: .current, timeZone: .current)
    }

    /// The gutter's hours as Apple's Calendar draws them: "5 AM" and the region's noon word ("Noon",
    /// "Midday") on a 12-hour clock, "05:00" on a 24-hour one.
    static func hourMarks(locale: Locale, timeZone: TimeZone) -> [CalendarHourMark] {
        let formatter = DateFormatter()
        formatter.calendar = Calendar(identifier: .gregorian)
        formatter.locale = locale
        formatter.timeZone = timeZone
        let twelveHour = keepsTwelveHour(locale)
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        return (0..<24).map { hour in
            guard twelveHour else {
                formatter.dateFormat = DateFormatter.dateFormat(fromTemplate: "HHmm", options: 0, locale: locale)
                let date = calendar.date(from: DateComponents(year: 2001, month: 1, day: 1, hour: hour)) ?? Date()
                return CalendarHourMark(hour: formatter.string(from: date), ampm: "")
            }
            if hour == 12 {
                formatter.dateFormat = "B"
                let date = calendar.date(from: DateComponents(year: 2001, month: 1, day: 1, hour: 12)) ?? Date()
                let noon = formatter.string(from: date)
                return CalendarHourMark(hour: noon.prefix(1).uppercased() + noon.dropFirst(), ampm: "")
            }
            let clock = hour % 12 == 0 ? 12 : hour % 12
            return CalendarHourMark(
                hour: "\(clock)",
                ampm: hour < 12 ? formatter.amSymbol : formatter.pmSymbol
            )
        }
    }

    /// The now line's clock: "13:36" on a 24-hour phone, "1:36" on a 12-hour one, where the hours
    /// beside it say which half of the day it is.
    static func nowLabel(minute: UInt32, twelveHour: Bool) -> String {
        let hour = Int(minute) / 60 % 24
        let clock = twelveHour ? (hour + 11) % 12 + 1 : hour
        return String(format: twelveHour ? "%d:%02d" : "%02d:%02d", clock, Int(minute) % 60)
    }

    /// A whole clock time, with its half of the day on a 12-hour phone.
    static func clockLabel(minute: UInt32, locale: Locale = .current) -> String {
        let clock = nowLabel(minute: minute, twelveHour: keepsTwelveHour(locale))
        guard keepsTwelveHour(locale) else { return clock }
        let formatter = DateFormatter()
        formatter.locale = locale
        return "\(clock) \(minute % 1440 < 720 ? formatter.amSymbol ?? "" : formatter.pmSymbol ?? "")"
    }

    /// An event as it reads at another start.
    static func retimed(_ item: Centraid_Core_V1_RoomCalendarItem, minute: UInt32) -> Centraid_Core_V1_RoomCalendarItem {
        var moved = item
        moved.startMinute = minute
        moved.timeLabel = "\(clockLabel(minute: minute)) – \(clockLabel(minute: minute + item.lengthMinutes))"
        moved.detail = ""
        return moved
    }

    /// Where an event stands in its column.
    static func frame(of placement: CalendarTimedPlacement, laneSpace: CGFloat, leastHeight: CGFloat) -> CGRect {
        let laneWidth: CGFloat = laneSpace / CGFloat(max(placement.laneCount, 1))
        let top = minuteOffset(placement.startMinute)
        return CGRect(
            x: CGFloat(placement.lane) * laneWidth + eventInset,
            y: top,
            width: max(laneWidth - 4, 8),
            height: max(minuteOffset(placement.endMinute) - top, leastHeight)
        )
    }

    static func keepsTwelveHour(_ locale: Locale = .current) -> Bool {
        DateFormatter.dateFormat(fromTemplate: "j", options: 0, locale: locale)?.contains("a") ?? false
    }

    static func snapMinute(_ rawMinute: CGFloat, step: UInt32 = 15) -> UInt32 {
        let clamped = min(max(rawMinute, 0), 1439)
        let s = max(step, 1)
        let snapped = UInt32((clamped / CGFloat(s)).rounded()) * s
        return min(snapped, 1440 - s)
    }

    static func minuteOffset(_ minute: UInt32) -> CGFloat {
        CGFloat(min(minute, 1440)) * (hourHeight / 60)
    }

    static func assignLanes(
        _ items: [Centraid_Core_V1_RoomCalendarItem],
        minimumDurationMinutes: UInt32 = 24
    ) -> [CalendarTimedPlacement] {
        let timed = items.filter { !$0.allDay }.sorted { lhs, rhs in
            if lhs.startMinute != rhs.startMinute { return lhs.startMinute < rhs.startMinute }
            if lhs.endMinute != rhs.endMinute { return lhs.endMinute < rhs.endMinute }
            return lhs.selectorID < rhs.selectorID
        }
        guard !timed.isEmpty else { return [] }

        struct Entry {
            let item: Centraid_Core_V1_RoomCalendarItem
            let start: UInt32
            let end: UInt32
            let lane: Int
            let index: Int
        }

        var result: [CalendarTimedPlacement] = []
        var cluster: [Entry] = []
        var clusterEnd: UInt32 = 0
        var laneEnds: [UInt32] = []

        func flushCluster() {
            guard !cluster.isEmpty else { return }
            let count = max(laneEnds.count, 1)
            for entry in cluster {
                let id = entry.item.selectorID.isEmpty ? "item-\(entry.index)" : entry.item.selectorID
                result.append(
                    CalendarTimedPlacement(
                        id: id,
                        item: entry.item,
                        startMinute: entry.start,
                        endMinute: entry.end,
                        lane: entry.lane,
                        laneCount: count
                    )
                )
            }
            cluster.removeAll(keepingCapacity: true)
            laneEnds.removeAll(keepingCapacity: true)
            clusterEnd = 0
        }

        for (index, item) in timed.enumerated() {
            let start = min(item.startMinute, 1439)
            let rawEnd = min(item.endMinute, 1440)
            let end = max(rawEnd, min(start + max(minimumDurationMinutes, 1), 1440))

            if !cluster.isEmpty && start >= clusterEnd {
                flushCluster()
            }

            var assignedLane: Int?
            for (laneIndex, laneEnd) in laneEnds.enumerated() {
                if laneEnd <= start {
                    assignedLane = laneIndex
                    laneEnds[laneIndex] = end
                    break
                }
            }
            let lane: Int
            if let existing = assignedLane {
                lane = existing
            } else {
                lane = laneEnds.count
                laneEnds.append(end)
            }
            clusterEnd = max(clusterEnd, end)
            cluster.append(Entry(item: item, start: start, end: end, lane: lane, index: index))
        }
        flushCluster()
        return result
    }

    static func buildDayLayouts(
        from days: [Centraid_Core_V1_RoomCalendarDay],
        minimumDurationMinutes: UInt32 = 24
    ) -> [CalendarDayLayout] {
        days.enumerated().map { idx, day in
            let allDay = day.items.filter(\.allDay)
            let timed = assignLanes(day.items, minimumDurationMinutes: minimumDurationMinutes)
            return CalendarDayLayout(
                id: day.day.isEmpty ? "day-\(idx)" : day.day,
                day: day,
                allDayItems: allDay,
                timedPlacements: timed
            )
        }
    }

    static func groupDaysByMonth(_ days: [Centraid_Core_V1_RoomCalendarDay], firstWeekday: UInt32) -> [CalendarMonthGroup] {
        var order: [String] = []
        var grouped: [String: [Centraid_Core_V1_RoomCalendarDay]] = [:]
        for day in days {
            let key = day.day.count >= 7 ? String(day.day.prefix(7)) : day.day
            if grouped[key] == nil {
                order.append(key)
                grouped[key] = []
            }
            grouped[key]?.append(day)
        }
        return order.map { key in
            let monthDays = grouped[key] ?? []
            let tokens = monthDays.first?.label.split(separator: " ") ?? []
            let title = monthDays.first?.monthLabel.isEmpty == false
                ? monthDays[0].monthLabel
                : (tokens.last.map(String.init) ?? "")
            return CalendarMonthGroup(
                id: key,
                title: title,
                leadingBlankCount: leadingBlankCount(for: monthDays.first?.day ?? "", firstWeekday: firstWeekday),
                days: monthDays
            )
        }
    }

    static func leadingBlankCount(for day: String, firstWeekday: UInt32) -> Int {
        let parts = day.split(separator: "-").compactMap { Int($0) }
        guard parts.count == 3 else { return 0 }
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 0) ?? .current
        var components = DateComponents()
        components.calendar = calendar
        components.timeZone = calendar.timeZone
        components.year = parts[0]
        components.month = parts[1]
        components.day = parts[2]
        guard let date = calendar.date(from: components) else { return 0 }
        let isoWeekday = (calendar.component(.weekday, from: date) + 5) % 7 + 1
        let first = (1...7).contains(firstWeekday) ? Int(firstWeekday) : 1
        return (isoWeekday - first + 7) % 7
    }

    static func yearCellLabel(_ day: Centraid_Core_V1_RoomCalendarDay) -> String {
        day.numberLabel
    }

    static func monthAccessibilityLabel(_ group: CalendarMonthGroup) -> String {
        let year = String(group.id.prefix(4))
        return year.isEmpty || group.title.contains(year) ? group.title : "\(group.title) \(year)"
    }

    /// Blank cells after a month's last day, so every month fills six weeks.
    static func trailingBlankCount(_ group: CalendarMonthGroup) -> Int {
        max(42 - group.leadingBlankCount - group.days.count, 0)
    }

    static func monthTargetDay(_ group: CalendarMonthGroup) -> String? {
        group.days.first?.day
    }
}

struct CalendarGridCanvasView: View {
    let grid: Centraid_Core_V1_RoomCalendarGrid
    let onTap: (String) -> Void
    let onCanvas: (Centraid_Core_V1_RoomCanvasEvent) -> Void

    private var dayLayouts: [CalendarDayLayout] {
        CalendarGridMath.buildDayLayouts(
            from: grid.days,
            minimumDurationMinutes: UInt32(max(minimumTimedItemHeight.rounded(.up), 1))
        )
    }
    private let monthGroups: [CalendarMonthGroup]
    private var focusedDayLayout: CalendarDayLayout? {
        dayLayouts.first(where: { $0.day.selected })
            ?? dayLayouts.first(where: { $0.day.today })
            ?? dayLayouts.first
    }
    @ScaledMetric(relativeTo: .body) private var minimumTimedItemHeight: CGFloat = 44

    @Environment(\.colorScheme) private var scheme
    @Environment(\.appAccent) private var accent
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.pagePlace) private var pagePlace

    private var gutterWidth: CGFloat {
        CalendarGridMath.hourGutterWidth(for: dynamicTypeSize, view: grid.view)
    }

    init(
        grid: Centraid_Core_V1_RoomCalendarGrid,
        onTap: @escaping (String) -> Void,
        onCanvas: @escaping (Centraid_Core_V1_RoomCanvasEvent) -> Void
    ) {
        self.grid = grid
        self.onTap = onTap
        self.onCanvas = onCanvas
        self.monthGroups = grid.view == .year ? CalendarGridMath.groupDaysByMonth(grid.days, firstWeekday: grid.firstWeekday) : []
    }

    private var canvasSelectorID: String {
        grid.createSelectorID.isEmpty ? "calendar-grid" : grid.createSelectorID
    }

    var body: some View {
        VStack(spacing: 0) {
            switch grid.view {
            case .day:
                dayView
            case .week, .threeDays:
                columnsView
            case .month:
                monthView
            case .year:
                yearView
            case .list:
                EmptyView()
            case .unspecified, .UNRECOGNIZED:
                monthView
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .overlay(alignment: .bottom) { CalendarLiftLine(lift: lift, days: shownDays) }
        .onChange(of: grid) { lift.redrawn(grid.days) }
        .modifier(StepSwipe(grid: grid, onTap: onTap))
        .modifier(OptionalIdentifier(identifier: grid.createSelectorID))
    }

    @State private var lift = CalendarLift()

    private var shownDays: [Centraid_Core_V1_RoomCalendarDay] {
        grid.view == .day ? focusedDayLayout.map { [$0.day] } ?? [] : grid.days
    }

    private func lifts(_ layouts: [CalendarDayLayout]) -> CalendarLifts<some View> {
        let day = grid.view == .day
        return CalendarLifts(
            lift: lift,
            layouts: layouts,
            leading: gutterWidth,
            trailing: day ? CentraidGeometry.pageMargin - CalendarGridMath.eventInset : columnsEnd,
            labelWidth: labelWidth,
            leastHeight: minimumTimedItemHeight,
            onTap: onTap,
            onMoved: emitMove
        ) { item in
            timedItemBlock(item: item, compact: !day && !wide)
        }
    }

    private func weekStrip(days: [Centraid_Core_V1_RoomCalendarDay]) -> some View {
        HStack(spacing: 0) {
            ForEach(Array(days.enumerated()), id: \.offset) { _, day in
                Button { emitPickDay(day.day) } label: {
                    VStack(spacing: 6) {
                        Text(day.weekdayInitial)
                            .kitType(.badge)
                            .kitStrong()
                            .kitHeld()
                            .foregroundStyle(day.weekend ? Surface.meta : Surface.ink)
                        stripNumber(day)
                        HStack(spacing: 2) {
                            ForEach(Array(day.dotHueKeys.prefix(3).enumerated()), id: \.offset) { _, hue in
                                Circle()
                                    .fill(CanvasHue.color(for: hue, scheme: scheme, accent: accent))
                                    .frame(width: 5, height: 5)
                            }
                        }
                        .frame(height: 5)
                    }
                    .frame(maxWidth: .infinity)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(day.a11YLabel.isEmpty ? day.label : day.a11YLabel)
                .accessibilityAddTraits(day.selected ? [.isButton, .isSelected] : .isButton)
            }
        }
        .padding(.horizontal, 8)
        .padding(.bottom, 8)
        .overlay(alignment: .bottom) { KitHairline() }
    }

    private func stripNumber(_ day: Centraid_Core_V1_RoomCalendarDay) -> some View {
        Text(day.numberLabel)
            .kitType(.row)
            .kitHeld()
            .kitStrong(day.today || day.selected)
            .foregroundStyle(
                day.today
                    ? Color.white
                    : (day.weekend || !day.inScope ? Surface.meta : Surface.ink)
            )
            .frame(width: 36, height: 36)
            .background {
                if day.today {
                    Circle().fill(accent.fill)
                } else if day.selected {
                    Circle().fill(Surface.fill)
                }
            }
    }

    private func allDayLane(day: Centraid_Core_V1_RoomCalendarDay, items: [Centraid_Core_V1_RoomCalendarItem], limit: CGFloat) -> some View {
        HStack(alignment: .top, spacing: 0) {
            Text(grid.allDayLabel.replacingOccurrences(of: "-", with: "\u{2011}"))
                .kitType(.badge)
                .kitHeld()
                .foregroundStyle(Surface.meta)
                .lineLimit(1)
                .minimumScaleFactor(0.7)
                .frame(width: labelWidth, height: CentraidGeometry.targetMinCoarse, alignment: .trailing)
                .padding(.trailing, CalendarGridMath.labelGap)
                .padding(.top, 6)
            allDayStrip(day: day, items: items, limit: limit)
        }
        .overlay(alignment: .bottom) { KitHairline() }
    }

    // MARK: - Day view

    private var dayView: some View {
        Group {
            if let dayLayout = focusedDayLayout {
                VStack(spacing: 0) {
                    if !grid.strip.isEmpty {
                        weekStrip(days: grid.strip)
                    }
                    if pageScrolls {
                        ScrollView {
                            VStack(spacing: 0) {
                                if !dayLayout.allDayItems.isEmpty {
                                    allDayLane(day: dayLayout.day, items: dayLayout.allDayItems, limit: .infinity)
                                }
                                if !grid.overdueLabel.isEmpty { overdueLine }
                                VStack(spacing: 8) {
                                    ForEach(dayLayout.timedPlacements.sorted { $0.startMinute < $1.startMinute }) { placement in
                                        timedItemBlock(item: placement.item, compact: false)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                }
                                .padding(.horizontal, CentraidGeometry.pageMargin)
                                .padding(.top, 8)
                            }
                            .keepsPlace(dayLayout.day.day)
                        }
                        .pageFades()
                    } else {
                        GeometryReader { space in
                            VStack(spacing: 0) {
                                if !dayLayout.allDayItems.isEmpty {
                                    allDayLane(day: dayLayout.day, items: dayLayout.allDayItems, limit: space.size.height * 0.38)
                                }
                                if !grid.overdueLabel.isEmpty { overdueLine }
                                ScrollViewReader { proxy in
                                    ScrollView {
                                        HStack(alignment: .top, spacing: 0) {
                                            hourGutter(now: dayLayout.day.today ? grid.nowMinute : nil)
                                            dayTimeColumn(dayLayout: dayLayout, compact: false)
                                        }
                                        .modifier(lifts([dayLayout]))
                                        .keepsPlace(dayLayout.day.day)
                                    }
                                    .pageFades()
                                    .onAppear { openAtHour(proxy, unlessKept: dayLayout.day.day) }
                                }
                            }
                        }
                    }
                }
            } else {
                Spacer(minLength: 0)
            }
        }
    }

    @State private var allDayHeight: CGFloat = 0
    @State private var unfoldedDay = ""

    private func allDayStrip(day: Centraid_Core_V1_RoomCalendarDay, items: [Centraid_Core_V1_RoomCalendarItem], limit: CGFloat) -> some View {
        let gap: CGFloat = 6
        let row = CentraidGeometry.targetMinCoarse + gap
        let count = min(4, max(1, ((limit - gap) / row).rounded(.down)))
        let cap = count * row + gap
        let folded = !day.moreLabel.isEmpty && unfoldedDay != day.day
        let chips = VStack(alignment: .leading, spacing: gap) {
            ForEach(Array(items.prefix(folded ? 2 : items.count).enumerated()), id: \.offset) { _, item in
                allDayChip(item: item)
            }
            if folded {
                Button { unfoldedDay = day.day } label: {
                    Text(day.moreLabel)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .padding(.horizontal, 8)
                        .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("calendar-all-day-more")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.trailing, CentraidGeometry.pageMargin)
        .padding(.vertical, gap)
        return Group {
            if pageScrolls {
                chips
            } else {
                ScrollView {
                    chips.onGeometryChange(for: CGFloat.self) { $0.size.height } action: { allDayHeight = $0 }
                }
                .scrollBounceBehavior(.basedOnSize)
                .frame(height: min(cap, allDayHeight > 0 ? allDayHeight : row + gap))
            }
        }
        .contentShape(Rectangle())
        .onLongPressGesture(minimumDuration: 0.45) {
            emitCreate(day: day.day, minute: 0, allDay: true)
        }
        .accessibilityAction(named: Text(KitWords.createCalendarEvent(day: day.day))) {
            emitCreate(day: day.day, minute: 0, allDay: true)
        }
    }

    private func allDayChip(item: Centraid_Core_V1_RoomCalendarItem) -> some View {
        let color = CanvasHue.color(for: item.hueKey, scheme: scheme, accent: accent)
        let words = CanvasHue.text(for: item.hueKey, scheme: scheme, accent: accent)
        return Button { onTap(item.selectorID) } label: {
            HStack(alignment: .firstLineCenter, spacing: 5) {
                itemLeadingMark(item: item, color: color, size: 14)
                    .frame(width: 14)
                Text(item.title)
                    .kitType(.meta)
                    .strikethrough(item.done)
                    .foregroundStyle(item.done ? Surface.meta : words)
                    .fixedSize(horizontal: false, vertical: true)
                    .alignFirstLineCenter()
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
            .background(color.opacity(0.14), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .strokeBorder(
                        item.tentative ? StateColor.amber.text : Color.clear,
                        style: StrokeStyle(lineWidth: 1, dash: [3, 2])
                    )
            )
        }
        .buttonStyle(.plain)
        .accessibilityLabel(item.a11YLabel.isEmpty ? item.title : item.a11YLabel)
        .accessibilityIdentifier(item.selectorID)
    }

    // MARK: - Three days and Week

    private var wide: Bool { grid.view == .threeDays }
    private var place: String { wide ? "three" : "week" }

    private var allDayBars: some View {
        let lowest: UInt32 = grid.bars.map(\.row).max() ?? 0
        let below: Int = Int(lowest) + 1
        return CalendarColumns(count: grid.days.count, spacing: 3) {
            ForEach(Array(grid.bars.enumerated()), id: \.offset) { _, bar in
                allDayBar(item: bar.item)
                    .layoutValue(key: CalendarColumns.Place.self, value: .init(column: Int(bar.column), span: Int(bar.span), row: Int(bar.row)))
            }
            ForEach(Array(grid.days.enumerated()), id: \.offset) { column, day in
                if !day.moreLabel.isEmpty {
                    Text(day.moreLabel)
                        .kitType(.badge)
                        .kitHeld()
                        .foregroundStyle(Surface.meta)
                        .layoutValue(key: CalendarColumns.Place.self, value: .init(column: column, span: 1, row: below))
                }
            }
        }
        .padding(.top, wide ? 0 : 4)
        .padding(.bottom, wide ? 8 : 4)
        .background {
            HStack(spacing: 0) {
                ForEach(Array(grid.days.enumerated()), id: \.offset) { _, day in
                    Color.clear
                        .contentShape(Rectangle())
                        .onLongPressGesture(minimumDuration: 0.45) {
                            emitCreate(day: day.day, minute: 0, allDay: true)
                        }
                        .accessibilityElement()
                        .accessibilityLabel(KitWords.createCalendarEvent(day: day.label))
                        .accessibilityAddTraits(.isButton)
                        .accessibilityAction { emitCreate(day: day.day, minute: 0, allDay: true) }
                }
            }
        }
        .padding(.leading, gutterWidth)
        .padding(.trailing, columnsEnd)
        .overlay(alignment: .bottom) { KitHairline() }
    }

    private var columnsEnd: CGFloat { wide ? 8 : 0 }

    private func allDayBar(item: Centraid_Core_V1_RoomCalendarItem) -> some View {
        let color = CanvasHue.color(for: item.hueKey, scheme: scheme, accent: accent)
        let tint: Color = color.opacity(item.done ? 0.08 : 0.18)
        let corner: CGFloat = wide ? 6 : 4
        return Button { onTap(item.selectorID) } label: {
            Text(item.title)
                .lineLimit(1)
                .kitType(wide ? .meta : .cell)
                .kitHeld()
                .strikethrough(item.done)
                .foregroundStyle(item.done ? Surface.meta : CanvasHue.text(for: item.hueKey, scheme: scheme, accent: accent))
                .padding(.horizontal, wide ? 6 : 4)
                .padding(.vertical, wide ? 5 : 1)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(tint, in: RoundedRectangle(cornerRadius: corner, style: .continuous))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.horizontal, 2)
        .accessibilityLabel(item.a11YLabel.isEmpty ? item.title : item.a11YLabel)
        .accessibilityIdentifier(item.selectorID)
    }

    private var columnsView: some View {
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                Color.clear
                    .frame(width: gutterWidth, height: 1)
                ForEach(dayLayouts) { dayLayout in
                    Button { emitPickDay(dayLayout.day.day) } label: {
                        VStack(spacing: 4) {
                            Text(dayLayout.day.weekdayInitial)
                                .kitType(.badge)
                                .kitStrong()
                                .kitHeld()
                                .foregroundStyle(dayLayout.day.weekend ? Surface.meta : Surface.ink)
                            stripNumber(dayLayout.day)
                        }
                        .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(dayLayout.day.a11YLabel.isEmpty ? dayLayout.day.label : dayLayout.day.a11YLabel)
                    .accessibilityAddTraits(dayLayout.day.selected ? .isSelected : [])
                }
            }
            .padding(.trailing, columnsEnd)
            .padding(.bottom, wide ? 8 : 0)
            .overlay(alignment: .bottom) {
                if !wide || grid.bars.isEmpty { KitHairline() }
            }

            if !grid.bars.isEmpty { allDayBars }

            if dynamicTypeSize >= Theme.reflowSize {
                ScrollView {
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(dayLayouts.filter { !$0.timedPlacements.isEmpty }) { dayLayout in
                            Text(dayLayout.day.label)
                                .kitType(.group)
                                .foregroundStyle(Surface.meta)
                                .padding(.top, 8)
                            ForEach(dayLayout.timedPlacements.sorted { $0.startMinute < $1.startMinute }) { placement in
                                timedItemBlock(item: placement.item, compact: false)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .keepsPlace(place)
                }
                .pageFades()
            } else {
            ScrollViewReader { proxy in
            ScrollView {
                HStack(alignment: .top, spacing: 0) {
                    hourGutter(now: wide && dayLayouts.contains(where: \.day.today) ? grid.nowMinute : nil)
                    ForEach(dayLayouts) { dayLayout in
                        dayTimeColumn(dayLayout: dayLayout, compact: true, wide: wide)
                            .overlay(alignment: .leading) {
                                Rectangle()
                                    .fill(Surface.line)
                                    .frame(width: CentraidGeometry.hairline)
                            }
                    }
                }
                .padding(.trailing, columnsEnd)
                .modifier(lifts(dayLayouts))
                .keepsPlace(place)
            }
            .pageFades()
            .onAppear { openAtHour(proxy, unlessKept: place) }
            }
            }
        }
    }

    /// The first hour shown: an hour before now on today, else the first timed item, else 08:00.
    private var openingHour: Int {
        if dayLayouts.contains(where: { $0.day.today }), grid.nowMinute < 1440 {
            return max(Int(grid.nowMinute) / 60 - 1, 0)
        }
        let first = dayLayouts.flatMap(\.timedPlacements).map(\.startMinute).min()
        return first.map { max(Int($0) / 60 - 1, 0) } ?? 8
    }

    private func openAtHour(_ proxy: ScrollViewProxy, unlessKept part: String) {
        if pagePlace?.kept(part) == nil { proxy.scrollTo("hour-\(openingHour)", anchor: .top) }
    }

    private var overdueLine: some View {
        Button { onTap(grid.overdueSelectorID) } label: {
            HStack(spacing: 8) {
                Text(grid.overdueLabel)
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                    .frame(maxWidth: .infinity, alignment: .leading)
                CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 14)
            }
            .frame(minHeight: CentraidGeometry.targetMinCoarse)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(grid.overdueSelectorID)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .overlay(alignment: .bottom) { KitHairline() }
    }

    private var pageScrolls: Bool { dynamicTypeSize >= Theme.reflowSize }

    /// Where the hours end, so that they stand clear of the events.
    private var labelWidth: CGFloat {
        guard grid.view == .day || wide else { return gutterWidth - CalendarGridMath.labelGap }
        return gutterWidth + CalendarGridMath.eventInset - CalendarGridMath.labelGap
    }

    private func hourGutter(now: UInt32?) -> some View {
        let marks = CalendarGridMath.hourMarks
        return VStack(spacing: 0) {
            ForEach(0..<24, id: \.self) { hour in
                CalendarHourMarkView(mark: marks[hour])
                    .kitHeld()
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                    .frame(width: labelWidth, height: CalendarGridMath.hourHeight, alignment: .trailing)
                    .frame(width: gutterWidth, alignment: .leading)
                    .opacity(CalendarGridMath.showsHourMark(hour, now: now) ? 1 : 0)
                    .id("hour-\(hour)")
            }
        }
        .frame(width: gutterWidth)
        .overlay(alignment: .topLeading) {
            if let now, now < 1440 {
                Text(CalendarGridMath.nowLabel(minute: now, twelveHour: CalendarGridMath.keepsTwelveHour()))
                    .kitType(.badge)
                    .kitHeld()
                    .kitStrong()
                    .monospacedDigit()
                    .foregroundStyle(accent.onFill)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                    .padding(.horizontal, CalendarGridMath.badgeInset)
                    .padding(.vertical, 2)
                    .background(accent.fill, in: Capsule())
                    .frame(width: labelWidth, height: CalendarGridMath.hourHeight, alignment: .trailing)
                    .offset(y: CalendarGridMath.minuteOffset(now))
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private func dayTimeColumn(dayLayout: CalendarDayLayout, compact: Bool, wide: Bool = false) -> some View {
        GeometryReader { proxy in
            let colWidth = max(proxy.size.width, 1)
            let hourLabels = CalendarGridMath.hourLabels
            let laneSpace: CGFloat = compact ? colWidth : colWidth - CentraidGeometry.pageMargin + CalendarGridMath.eventInset
            ZStack(alignment: .topLeading) {
                VStack(spacing: 0) {
                    ForEach(0..<24, id: \.self) { hour in
                        let createLabel = KitWords.createCalendarEventAt(
                            day: dayLayout.day.label,
                            time: hourLabels[hour]
                        )
                        Rectangle()
                            .fill(Color.clear)
                            .frame(height: CalendarGridMath.hourHeight)
                            .overlay(alignment: .top) {
                                Rectangle()
                                    .fill(Surface.line)
                                    .frame(height: CentraidGeometry.hairline)
                                    .offset(y: -CentraidGeometry.hairline / 2)
                            }
                            .contentShape(Rectangle())
                            .onLongPressGesture(minimumDuration: 0.45) {
                                emitCreate(day: dayLayout.day.day, minute: UInt32(hour * 60), allDay: false)
                            }
                            .accessibilityLabel(createLabel)
                            .accessibilityAction(named: Text(createLabel)) {
                                emitCreate(day: dayLayout.day.day, minute: UInt32(hour * 60), allDay: false)
                            }
                    }
                }

                if dayLayout.day.today, grid.nowMinute < 1440 {
                    let nowY = CalendarGridMath.minuteOffset(grid.nowMinute)
                    if compact {
                        let dotLeft: CGFloat = wide ? 0 : -3.5
                        HStack(spacing: 0) {
                            Circle()
                                .fill(accent.fill)
                                .frame(width: 7, height: 7)
                            Rectangle()
                                .fill(accent.fill)
                                .frame(height: 1.5)
                        }
                        .offset(x: dotLeft, y: nowY - 3.5)
                        .accessibilityHidden(true)
                        .allowsHitTesting(false)
                    } else {
                        Rectangle()
                            .fill(accent.fill)
                            .frame(width: colWidth, height: 2)
                            .offset(y: nowY - 1)
                            .accessibilityHidden(true)
                            .allowsHitTesting(false)
                    }
                }

                ForEach(dayLayout.timedPlacements) { placement in
                    let frame = CalendarGridMath.frame(of: placement, laneSpace: laneSpace, leastHeight: minimumTimedItemHeight)
                    let shared: Bool = placement.laneCount > 1
                    let short: Bool = compact && (shared || !wide)

                    timedItemBlock(item: placement.item, compact: short, shared: shared)
                        .modifier(CalendarLiftShade(lift: lift, selector: placement.item.selectorID))
                        .frame(width: frame.width, height: frame.height)
                        .offset(x: frame.minX, y: frame.minY)
                }
            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: CalendarGridMath.totalGridHeight)
        .padding(.vertical, CalendarGridMath.gridEdge)
    }

    /// An event is a tinted block with its calendar's bar. A reminder, and a tentative event, is a
    /// dashed amber outline.
    private func timedItemBlock(item: Centraid_Core_V1_RoomCalendarItem, compact: Bool, shared: Bool = false) -> some View {
        let dashed = item.kind == .task || item.tentative
        let color = dashed && item.hueKey.isEmpty
            ? StateColor.amber.text
            : CanvasHue.color(for: item.hueKey, scheme: scheme, accent: accent)
        let borderColor = item.overdue ? StateColor.red.text : color
        let words = CanvasHue.text(for: dashed && item.hueKey.isEmpty ? "amber" : item.hueKey, scheme: scheme, accent: accent)

        return Button { onTap(item.selectorID) } label: {
            HStack(alignment: .top, spacing: 4) {
                if !dashed {
                    RoundedRectangle(cornerRadius: 1.5)
                        .fill(borderColor)
                        .frame(width: 3)
                }
                let layout = compact && !pageScrolls
                    ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2))
                    : AnyLayout(HStackLayout(alignment: .firstLineCenter, spacing: 4))
                layout {
                    if item.kind != .event {
                        itemLeadingMark(item: item, color: color, size: 12)
                    }
                    VStack(alignment: .leading, spacing: 1) {
                        blockTitle(item.title, compact: compact, shared: shared)
                            .kitType(pageScrolls ? .row : (compact ? .cell : .meta))
                            .dynamicTypeSize(...(pageScrolls ? DynamicTypeSize.accessibility5 : Theme.reflowSize))
                            .kitStrong()
                            .strikethrough(item.done)
                            .foregroundStyle(item.done ? Surface.meta : words)
                            .lineLimit(pageScrolls ? nil : 3)
                            .alignFirstLineCenter()
                        if !compact && !item.timeLabel.isEmpty {
                            Text(item.detail.isEmpty ? item.timeLabel : "\(item.timeLabel) · \(item.detail)")
                                .centraidType((pageScrolls ? KitType.meta : KitType.badge).role)
                                .dynamicTypeSize(...(pageScrolls ? DynamicTypeSize.accessibility5 : Theme.reflowSize))
                                .foregroundStyle(item.done ? Surface.meta : words)
                                .lineLimit(pageScrolls ? nil : 1)
                        }
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 4)
            .padding(.vertical, 3)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(
                dashed ? Surface.page.opacity(0.9) : color.opacity(item.done ? 0.06 : 0.14),
                in: RoundedRectangle(cornerRadius: 6, style: .continuous)
            )
            .background(Surface.page, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .strokeBorder(
                        dashed ? borderColor : Color.clear,
                        style: StrokeStyle(lineWidth: 1, dash: [3, 2])
                    )
            )
            .contentShape(CalendarHitTarget())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(item.a11YLabel.isEmpty ? item.title : item.a11YLabel)
        .accessibilityIdentifier(item.selectorID)
        .modifier(CalendarItemActions(menu: item.hasMenu ? item.menu : nil, onTap: onTap))
    }

    @ViewBuilder private func blockTitle(_ title: String, compact: Bool, shared: Bool = false) -> some View {
        if compact, !pageScrolls {
            CalendarShortTitle(title: title, thin: shared)
        } else {
            Text(title)
        }
    }

    // MARK: - Month view

    private var monthView: some View {
        let columns = Array(repeating: GridItem(.flexible(), spacing: 0), count: 7)
        return ScrollView {
            VStack(spacing: 0) {
                HStack(spacing: 0) {
                    ForEach(Array(grid.weekdayHeader.enumerated()), id: \.offset) { index, initial in
                        Text(initial)
                            .kitType(.badge)
                            .foregroundStyle(dayLayouts.prefix(7).dropFirst(index).first?.day.weekend == true ? Theme.color("textFaint", scheme) : Surface.meta)
                            .frame(maxWidth: .infinity)
                    }
                }
                .padding(.horizontal, 12)
                .padding(.bottom, 6)
                .accessibilityHidden(true)
                LazyVGrid(columns: columns, spacing: 0) {
                    ForEach(dayLayouts) { dayLayout in
                        monthCell(dayLayout: dayLayout)
                    }
                }
                .padding(.horizontal, 12)
            }
            .keepsPlace("month")
        }
        .pageFades()
    }

    private func monthCellLines(_ day: Centraid_Core_V1_RoomCalendarDay) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(Array(day.items.prefix(Int(day.monthShown)).enumerated()), id: \.offset) { _, item in
                HStack(spacing: 3) {
                    RoundedRectangle(cornerRadius: 1)
                        .fill(CanvasHue.color(for: item.hueKey, scheme: scheme, accent: accent))
                        .frame(width: 2, height: 11)
                    CalendarShortTitle(title: item.title)
                        .kitType(.cell)
                        .foregroundStyle(day.inScope ? Surface.ink : Theme.color("textFaint", scheme))
                }
            }
            if !day.moreLabel.isEmpty {
                Text(day.moreLabel)
                    .kitType(.cell)
                    .foregroundStyle(Surface.meta)
                    .lineLimit(1)
                    .padding(.leading, 5)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 2)
        .accessibilityHidden(true)
    }

    private func monthCell(dayLayout: CalendarDayLayout) -> some View {
        let day = dayLayout.day
        let create = { emitCreate(day: day.day, minute: 0, allDay: false) }
        return Button { emitPickDay(day.day) } label: {
            monthCellLabel(day)
        }
        .buttonStyle(.plain)
        .highPriorityGesture(LongPressGesture(minimumDuration: 0.45).onEnded { _ in create() })
        .accessibilityLabel(day.a11YLabel.isEmpty ? day.label : day.a11YLabel)
        .accessibilityAddTraits(day.selected ? .isSelected : [])
        .accessibilityAction(named: Text(KitWords.createCalendarEvent(day: day.day))) { create() }
    }

    private func monthCellLabel(_ day: Centraid_Core_V1_RoomCalendarDay) -> some View {
        VStack(spacing: 4) {
            Text(day.numberLabel)
                .kitType(.row)
                .kitHeld()
                .kitStrong(day.today || day.selected)
                .foregroundStyle(
                    day.today
                        ? Color.white
                        : (day.inScope ? Surface.ink : Theme.color("textFaint", scheme))
                )
                .frame(width: 32, height: 32)
                .background {
                    if day.today {
                        Circle().fill(accent.fill)
                    } else if day.selected {
                        Circle().fill(Surface.fill)
                    }
                }
            if CalendarGridMath.monthCellNamesEvents(dynamicTypeSize) {
                monthCellLines(day)
            } else {
                Circle()
                    .fill(day.dotHueKeys.isEmpty ? Color.clear : Surface.meta)
                    .frame(width: 5, height: 5)
                    .accessibilityHidden(true)
            }
            Spacer(minLength: 0)
        }
        .padding(.top, 6)
        .frame(
            maxWidth: .infinity,
            minHeight: CalendarGridMath.monthCellNamesEvents(dynamicTypeSize) ? 96 : 56,
            alignment: .top
        )
        .overlay(alignment: .top) {
            Rectangle()
                .fill(Surface.line)
                .frame(height: CentraidGeometry.hairline)
        }
        .contentShape(Rectangle())
    }

    @ViewBuilder
    private func itemLeadingMark(item: Centraid_Core_V1_RoomCalendarItem, color: Color, size: CGFloat) -> some View {
        switch item.kind {
        case .task:
            ZStack {
                if item.done {
                    Circle().fill(color)
                    CentraidIconView(iconKey: "Check", tint: .white, size: size * 0.65)
                } else {
                    Circle()
                        .strokeBorder(
                            item.overdue ? StateColor.red.text : color,
                            style: StrokeStyle(lineWidth: 1.6, dash: item.projected ? [3, 2] : [])
                        )
                }
            }
            .frame(width: size, height: size)
            .modifier(CalendarCheckTap(item: item, onTap: onTap))
        case .personDate:
            CentraidIconView(iconKey: "Gift", tint: color, size: size)
        case .event, .unspecified, .UNRECOGNIZED:
            RoundedRectangle(cornerRadius: 2)
                .fill(color)
                .frame(width: 3, height: size)
        }
    }

    // MARK: - Year view

    /// Twelve month cards on the board's rhythm: the month in sentence case, a weekday row, then
    /// six weeks of numbers in fixed cells, so every card is the same height and no two numbers touch.
    private var yearView: some View {
        GeometryReader { bounds in
            yearBoard(width: bounds.size.width)
        }
    }

    private func yearBoard(width: CGFloat) -> some View {
        let spacing = CalendarGridMath.yearSpacing
        let count = CalendarGridMath.yearMonthColumns(width: width, digitSize: yearDigitSize, size: dynamicTypeSize)
        let monthColumns = Array(repeating: GridItem(.flexible(), spacing: spacing, alignment: .top), count: count)
        let miniColumns = Array(repeating: GridItem(.flexible(minimum: 8), spacing: 0), count: 7)

        return ScrollView {
            LazyVGrid(columns: monthColumns, alignment: .leading, spacing: spacing) {
                ForEach(monthGroups) { group in
                    Button {
                        if let firstDay = CalendarGridMath.monthTargetDay(group) { emitPickDay(firstDay) }
                    } label: {
                        VStack(alignment: .leading, spacing: 6) {
                            Text(group.title)
                                .centraidType("smallStrong")
                                .kitHeld()
                                .foregroundStyle(Surface.ink)
                                .lineLimit(1)
                                .minimumScaleFactor(0.8)
                            LazyVGrid(columns: miniColumns, spacing: 0) {
                                ForEach(Array(grid.weekdayHeader.enumerated()), id: \.offset) { _, initial in
                                    yearCell(initial, color: Surface.meta)
                                }
                                ForEach(0..<group.leadingBlankCount, id: \.self) { blank in
                                    yearCell("", color: .clear).id("blank-\(blank)")
                                }
                                ForEach(group.days, id: \.day) { day in
                                    yearCell(
                                        CalendarGridMath.yearCellLabel(day),
                                        color: day.today ? accent.fill : Surface.meta,
                                        bold: day.today
                                    )
                                }
                                ForEach(0..<CalendarGridMath.trailingBlankCount(group), id: \.self) { blank in
                                    yearCell("", color: .clear).id("tail-\(blank)")
                                }
                            }
                        }
                        .padding(spacing)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .kitBorderedCard()
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(CalendarGridMath.monthAccessibilityLabel(group))
                }
            }
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .padding(.top, 8)
            .keepsPlace("year")
        }
        .pageFades()
    }

    @ScaledMetric(relativeTo: .caption2) private var yearDigitSize: CGFloat = 9

    private func yearCell(_ text: String, color: Color, bold: Bool = false) -> some View {
        Text(text)
            .font(.centraid(yearDigitSize, weight: bold ? .bold : .regular))
            .monospacedDigit()
            .foregroundStyle(color)
            .lineLimit(1)
            // The board's line pitch: four rows of month cards stand above the bottom bar.
            .frame(maxWidth: .infinity, minHeight: yearDigitSize * 1.45)
    }

    // MARK: - Canvas events

    private func emitPickDay(_ day: String) {
        guard !day.isEmpty else { return }
        var pick = Centraid_Core_V1_RoomCalendarPickDay()
        pick.day = day
        var event = Centraid_Core_V1_RoomCanvasEvent()
        event.selectorID = canvasSelectorID
        event.kind = .calendarDay(pick)
        onCanvas(event)
    }

    private func emitMove(_ item: Centraid_Core_V1_RoomCalendarItem, to spot: CalendarSpot) {
        guard shownDays.indices.contains(spot.column) else { return }
        var move = Centraid_Core_V1_RoomCalendarMoved()
        move.item = item.selectorID
        move.day = shownDays[spot.column].day
        move.minute = spot.minute
        move.fromMinute = item.startMinute
        var event = Centraid_Core_V1_RoomCanvasEvent()
        event.selectorID = canvasSelectorID
        event.kind = .calendarMove(move)
        onCanvas(event)
    }

    private func emitCreate(day: String, minute: UInt32, allDay: Bool) {
        guard !day.isEmpty else { return }
        var create = Centraid_Core_V1_RoomCalendarCreateAt()
        create.day = day
        create.minute = minute
        create.allDay = allDay
        var event = Centraid_Core_V1_RoomCanvasEvent()
        event.selectorID = canvasSelectorID
        event.kind = .calendarCreate(create)
        onCanvas(event)
    }
}

/// Lets the timed events of a grid be held: the ones that may move lift and follow the finger, and a
/// hold that ends where it began opens the event's menu.
private struct CalendarLifts<Block: View>: ViewModifier {
    let lift: CalendarLift
    let layouts: [CalendarDayLayout]
    let leading: CGFloat
    let trailing: CGFloat
    let labelWidth: CGFloat
    let leastHeight: CGFloat
    let onTap: (String) -> Void
    let onMoved: (Centraid_Core_V1_RoomCalendarItem, CalendarSpot) -> Void
    @ViewBuilder let block: (Centraid_Core_V1_RoomCalendarItem) -> Block

    @State private var width: CGFloat = 0
    @State private var grab: CGFloat = 0
    @State private var landed = 0

    private var plan: CalendarColumnsPlan {
        let count = max(layouts.count, 1)
        let across: CGFloat = max(width - leading - trailing, 1) / CGFloat(count)
        return CalendarColumnsPlan(leading: leading, across: across, count: count)
    }

    func body(content: Content) -> some View {
        content
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
            .background(CalendarHold(onHold: hold, onMove: follow, onEnd: finish, answers: { under($0) != nil }))
            .overlay(alignment: .topLeading) {
                CalendarLiftLayer(
                    lift: lift, days: layouts.map(\.day), leading: leading, trailing: trailing,
                    labelWidth: labelWidth, leastHeight: leastHeight, onTap: onTap, block: block
                )
            }
            .task(id: landed) {
                guard landed > 0, (try? await Task.sleep(for: .seconds(1))) != nil else { return }
                lift.clear()
            }
    }

    private func under(_ point: CGPoint) -> (item: Centraid_Core_V1_RoomCalendarItem, column: Int, top: CGFloat)? {
        let plan = plan
        let column = Int(((point.x - leading) / plan.across).rounded(.down))
        guard point.x >= leading, layouts.indices.contains(column) else { return nil }
        let at = CGPoint(x: point.x - leading - plan.across * CGFloat(column), y: point.y - CalendarGridMath.gridEdge)
        for placement in layouts[column].timedPlacements where placement.item.hasMenu {
            let frame = CalendarGridMath.frame(of: placement, laneSpace: plan.across, leastHeight: leastHeight)
            if frame.contains(at) { return (placement.item, column, frame.minY) }
        }
        return nil
    }

    private func hold(at point: CGPoint) -> Bool? {
        guard let held = under(point) else { return nil }
        guard held.item.movable else {
            lift.menuItem = held.item
            return false
        }
        grab = point.y - CalendarGridMath.gridEdge - held.top
        lift.hold(held.item, column: held.column)
        return true
    }

    private func follow(to point: CGPoint) {
        _ = lift.move(to: plan.spot(at: point, grab: grab))
    }

    private func finish(lifted: Bool) {
        guard lifted else { return lift.clear() }
        let held = lift.item
        guard let moved = lift.land() else {
            lift.menuItem = held
            return
        }
        landed += 1
        onMoved(moved.item, moved.spot)
    }
}

/// An event's menu as a screen reader's actions.
private struct CalendarItemActions: ViewModifier {
    let menu: Centraid_Core_V1_RoomMenu?
    let onTap: (String) -> Void

    func body(content: Content) -> some View {
        if let menu {
            let items = menu.sections.flatMap(\.items).flatMap { $0.submenu.isEmpty ? [$0] : $0.submenu }
            content.accessibilityActions {
                ForEach(items, id: \.selectorID) { item in
                    Button(item.label) { onTap(item.selectorID) }
                }
            }
        } else {
            content
        }
    }
}

/// A sideways swipe steps one period back or on; screen readers get the same two as named actions.
private struct StepSwipe: ViewModifier {
    let grid: Centraid_Core_V1_RoomCalendarGrid
    let onTap: (String) -> Void

    func body(content: Content) -> some View {
        content
            .contentShape(Rectangle())
            .background(SidewaysPan(onEnd: { distance in
                guard let distance else { return }
                if distance < -50 { step(grid.nextSelectorID) }
                if distance > 50 { step(grid.prevSelectorID) }
            }))
            .accessibilityAction(named: Text(grid.prevLabel)) { step(grid.prevSelectorID) }
            .accessibilityAction(named: Text(grid.nextLabel)) { step(grid.nextSelectorID) }
            .accessibilityScrollAction { edge in
                if edge == .trailing { step(grid.nextSelectorID) }
                if edge == .leading { step(grid.prevSelectorID) }
            }
    }

    private func step(_ selector: String) {
        if !selector.isEmpty { onTap(selector) }
    }
}

private struct CalendarHourMarkView: View {
    let mark: CalendarHourMark

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 1) {
            Text(mark.hour)
                .kitType(.hour)
                .monospacedDigit()
            if !mark.ampm.isEmpty {
                Text(mark.ampm)
                    .kitType(.ampm)
            }
        }
        .lineLimit(1)
        .fixedSize()
        .kitHeld()
        .foregroundStyle(Surface.meta)
    }
}

/// One line of as many whole words as the column holds; the first alone may shrink to fit. In a thin
/// lane the words turn down the block instead.
private struct CalendarShortTitle: View {
    let title: String
    var thin = false

    var body: some View {
        let cuts = CalendarGridMath.titleCuts(title)
        ViewThatFits(in: .horizontal) {
            ForEach(cuts, id: \.self) { Text($0).lineLimit(1) }
            if thin {
                ViewThatFits(in: .vertical) {
                    ForEach(cuts, id: \.self) { cut in
                        TurnedDown { Text(cut).lineLimit(1).rotationEffect(.degrees(90)) }
                    }
                    Color.clear.frame(width: 0, height: 0)
                }
            } else {
                Text(cuts.last ?? title).lineLimit(1).minimumScaleFactor(0.75)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Rows of bars over equal columns, each bar at its column and as wide as the columns it runs over.
private struct CalendarColumns: Layout {
    struct Place: LayoutValueKey {
        var column = 0
        var span = 1
        var row = 0
        static let defaultValue = Place()
    }

    let count: Int
    let spacing: CGFloat

    private func rows(width: CGFloat, subviews: Subviews) -> [CGFloat] {
        var heights: [CGFloat] = []
        for subview in subviews {
            let place = subview[Place.self]
            while heights.count <= place.row { heights.append(0) }
            heights[place.row] = max(heights[place.row], subview.sizeThatFits(proposal(place, width: width)).height)
        }
        return heights
    }

    private func column(of width: CGFloat) -> CGFloat {
        width / CGFloat(max(count, 1))
    }

    private func proposal(_ place: Place, width: CGFloat) -> ProposedViewSize {
        let run: CGFloat = column(of: width) * CGFloat(place.span)
        return ProposedViewSize(width: run, height: nil)
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.replacingUnspecifiedDimensions().width
        let heights = rows(width: width, subviews: subviews)
        let gaps: CGFloat = spacing * CGFloat(max(heights.count - 1, 0))
        let filled: CGFloat = heights.reduce(0, +)
        return CGSize(width: width, height: filled + gaps)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let heights = rows(width: bounds.width, subviews: subviews)
        let column: CGFloat = column(of: bounds.width)
        for subview in subviews {
            let place = subview[Place.self]
            let middle: CGFloat = CGFloat(place.column) + CGFloat(place.span) / 2
            let filled: CGFloat = heights.prefix(place.row).reduce(0, +)
            let gaps: CGFloat = spacing * CGFloat(place.row)
            subview.place(
                at: CGPoint(x: bounds.minX + column * middle, y: bounds.minY + filled + gaps),
                anchor: .top,
                proposal: self.proposal(place, width: bounds.width)
            )
        }
    }
}

private struct TurnedDown: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let text = subviews.first else { return .zero }
        let size = text.sizeThatFits(ProposedViewSize(width: proposal.height, height: nil))
        return CGSize(width: size.height, height: size.width)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(
            at: CGPoint(x: bounds.midX, y: bounds.midY), anchor: .center,
            proposal: ProposedViewSize(width: bounds.height, height: bounds.width)
        )
    }
}

private struct CalendarHitTarget: Shape {
    func path(in rect: CGRect) -> Path {
        let width = max(rect.width, CentraidGeometry.targetMinCoarse)
        let height = max(rect.height, CentraidGeometry.targetMinCoarse)
        return Path(CGRect(x: rect.midX - width / 2, y: rect.midY - height / 2, width: width, height: height))
    }
}

private struct CalendarCheckTap: ViewModifier {
    let item: Centraid_Core_V1_RoomCalendarItem
    let onTap: (String) -> Void

    func body(content: Content) -> some View {
        let target = item.projected ? item.selectorID : item.checkSelectorID
        if target.isEmpty {
            content
        } else {
            content
                .contentShape(CalendarHitTarget())
                .highPriorityGesture(TapGesture().onEnded { onTap(target) })
                .accessibilityLabel(item.a11YLabel.isEmpty ? item.title : item.a11YLabel)
                .accessibilityAddTraits(item.done ? [.isButton, .isSelected] : .isButton)
                .accessibilityIdentifier(target)
        }
    }
}
