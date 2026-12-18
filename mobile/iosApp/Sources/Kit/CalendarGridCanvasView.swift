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
    /// A Month cell names its events while their lines fit, and falls back to one dot at the largest
    /// text sizes, where seven columns leave no room for a word (owner, 2026-12-04).
    static func monthCellNamesEvents(_ size: DynamicTypeSize) -> Bool {
        size < Theme.reflowSize
    }

    static let hourHeight: CGFloat = 60
    static let totalGridHeight: CGFloat = hourHeight * 24
    static let hourGutterWidth: CGFloat = 46

    static func hourGutterWidth(for size: DynamicTypeSize) -> CGFloat {
        size >= Theme.reflowSize ? 66 : hourGutterWidth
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

    /// The now line's clock: "13:36" on a 24-hour phone, "1:36 PM" on a 12-hour one, so the pill says its half of the day.
    static func nowLabel(minute: UInt32, twelveHour: Bool) -> String {
        let hour = Int(minute) / 60 % 24
        let clock = twelveHour ? (hour % 12 == 0 ? 12 : hour % 12) : hour
        let time = String(format: twelveHour ? "%d:%02d" : "%02d:%02d", clock, Int(minute) % 60)
        guard twelveHour else { return time }
        let formatter = DateFormatter()
        return "\(time) \(hour < 12 ? formatter.amSymbol! : formatter.pmSymbol!)"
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

    private var gutterWidth: CGFloat { CalendarGridMath.hourGutterWidth(for: dynamicTypeSize) }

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
            if !grid.viewLabel.isEmpty {
                navigationStrip
            }
            switch grid.view {
            case .day:
                dayView
            case .week:
                weekView
            case .month:
                monthView
            case .list:
                listView
            case .year:
                yearView
            case .unspecified, .UNRECOGNIZED:
                monthView
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .overlay(alignment: .bottomLeading) {
            if grid.viewLabel.isEmpty, !grid.todaySelectorID.isEmpty {
                Button { onTap(grid.todaySelectorID) } label: {
                    Text(grid.todayLabel.isEmpty ? KitWords.TODAY : grid.todayLabel)
                        .kitType(.key)
                        .foregroundStyle(Surface.ink)
                        .padding(.horizontal, 18)
                        .frame(minHeight: CentraidGeometry.targetMinCoarse)
                        .background(Surface.card, in: Capsule())
                        .overlay(Capsule().strokeBorder(Surface.line, lineWidth: CentraidGeometry.hairline))
                        .shadow(color: .black.opacity(0.08), radius: 8, y: 2)
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier(grid.todaySelectorID)
                .padding(.leading, CentraidGeometry.pageMargin)
                .padding(.bottom, 12)
            }
        }
        .modifier(OptionalIdentifier(identifier: grid.createSelectorID))
    }

    private var navigationStrip: some View {
        VStack(alignment: .leading, spacing: 0) {
            if grid.view == .year {
                yearStepper
            }
            HStack(spacing: 8) {
                if grid.hasViewMenu {
                    Menu {
                        RoomMenuContent(menu: grid.viewMenu, onTap: onTap)
                    } label: {
                        HStack(spacing: 4) {
                            Text(grid.viewLabel)
                                .kitType(.key)
                                .foregroundStyle(Surface.ink)
                            CentraidIconView(iconKey: "ChevronDown", tint: Surface.meta, size: 14)
                        }
                        .padding(.horizontal, 12)
                        .frame(minHeight: CentraidGeometry.targetMinCoarse)
                        .background(Surface.card, in: Capsule())
                        .overlay(Capsule().strokeBorder(Surface.line, lineWidth: CentraidGeometry.hairline))
                    }
                    .accessibilityLabel(grid.viewLabel)
                    .accessibilityIdentifier(grid.viewMenu.selectorID)
                }
                if grid.view == .year {
                    if !grid.rangeLabel.isEmpty {
                        Text(grid.rangeLabel)
                            .kitType(.meta)
                            .kitHeld()
                            .lineLimit(1)
                            .truncationMode(.tail)
                            .foregroundStyle(Surface.meta)
                    }
                    Spacer(minLength: 0)
                } else {
                    Spacer(minLength: 0)
                    if !grid.todaySelectorID.isEmpty {
                        roundKey(label: grid.todayLabel, icon: "", identifier: grid.todaySelectorID)
                    }
                    roundKey(label: grid.prevLabel, icon: "ChevronLeft", identifier: grid.prevSelectorID)
                    roundKey(label: grid.nextLabel, icon: "ChevronRight", identifier: grid.nextSelectorID)
                }
            }
            if grid.view != .year, !grid.rangeLabel.isEmpty {
                Text(grid.rangeLabel)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .padding(.top, 10)
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 6)
        .padding(.bottom, 8)
    }

    private var yearStepper: some View {
        HStack(spacing: 10) {
            roundKey(label: grid.prevLabel, icon: "ChevronLeft", identifier: grid.prevSelectorID)
            Text(String(grid.anchorDay.prefix(4)))
                .kitType(.title)
                .foregroundStyle(Surface.ink)
                .frame(maxWidth: .infinity)
                .accessibilityAddTraits(.isHeader)
            roundKey(label: grid.nextLabel, icon: "ChevronRight", identifier: grid.nextSelectorID)
        }
        .padding(.bottom, 8)
    }

    @ViewBuilder
    private func roundKey(label: String, icon: String, identifier: String) -> some View {
        if !identifier.isEmpty {
            Button { onTap(identifier) } label: {
                Group {
                    if icon.isEmpty {
                        Text(label)
                            .kitType(.key)
                            .foregroundStyle(Surface.ink)
                            .padding(.horizontal, 14)
                    } else {
                        CentraidIconView(iconKey: icon, tint: Surface.ink, size: 16)
                    }
                }
                .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
                .background(Surface.card, in: Capsule())
                .overlay(Capsule().strokeBorder(Surface.line, lineWidth: CentraidGeometry.hairline))
            }
            .buttonStyle(.plain)
            .accessibilityLabel(label)
            .accessibilityIdentifier(identifier)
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
        .modifier(StepSwipe(prev: grid.prevSelectorID, next: grid.nextSelectorID, onTap: onTap))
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

    private func allDayLane(day: String, items: [Centraid_Core_V1_RoomCalendarItem], limit: CGFloat) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Text(grid.allDayLabel.replacingOccurrences(of: "-", with: "\u{2011}"))
                .kitType(.badge)
                .kitHeld()
                .foregroundStyle(Surface.meta)
                .lineLimit(1)
                .minimumScaleFactor(0.7)
                .frame(width: gutterWidth - 6, height: CentraidGeometry.targetMinCoarse, alignment: .leading)
                .padding(.top, 6)
            allDayStrip(day: day, items: items, limit: limit)
        }
        .padding(.leading, CentraidGeometry.pageMargin)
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
                                    allDayLane(day: dayLayout.day.day, items: dayLayout.allDayItems, limit: .infinity)
                                }
                                if !grid.overdue.isEmpty {
                                    overdueLane(limit: .infinity)
                                }
                                VStack(spacing: 8) {
                                    ForEach(dayLayout.timedPlacements.sorted { $0.startMinute < $1.startMinute }) { placement in
                                        timedItemBlock(item: placement.item, compact: false)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                }
                                .padding(.horizontal, CentraidGeometry.pageMargin)
                                .padding(.vertical, 8)
                                .padding(.bottom, 24)
                            }
                        }
                    } else {
                        GeometryReader { space in
                            VStack(spacing: 0) {
                                if !dayLayout.allDayItems.isEmpty {
                                    allDayLane(day: dayLayout.day.day, items: dayLayout.allDayItems, limit: space.size.height * 0.38)
                                }
                                if !grid.overdue.isEmpty {
                                    overdueLane(limit: space.size.height * 0.42)
                                }
                                ScrollViewReader { proxy in
                                    ScrollView {
                                        HStack(alignment: .top, spacing: 0) {
                                            hourGutter
                                            dayTimeColumn(dayLayout: dayLayout, compact: false)
                                        }
                                        .padding(.bottom, 24)
                                    }
                                    .clipped()
                                    .onAppear { proxy.scrollTo("hour-\(openingHour)", anchor: .top) }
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

    private func allDayStrip(day: String, items: [Centraid_Core_V1_RoomCalendarItem], limit: CGFloat) -> some View {
        let gap: CGFloat = 6
        let row = CentraidGeometry.targetMinCoarse + gap
        let count = min(4, max(1, ((limit - gap) / row).rounded(.down)))
        let cap = dynamicTypeSize >= Theme.reflowSize ? min(limit, 3 * CentraidGeometry.targetMinCoarse) : count * row + gap
        let chips = VStack(spacing: gap) {
            ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                allDayChip(item: item)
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
            emitCreate(day: day, minute: 0, allDay: true)
        }
        .accessibilityAction(named: Text(KitWords.createCalendarEvent(day: day))) {
            emitCreate(day: day, minute: 0, allDay: true)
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

    // MARK: - Week view

    private var weekView: some View {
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
            .overlay(alignment: .bottom) { KitHairline() }
            .modifier(StepSwipe(prev: grid.prevSelectorID, next: grid.nextSelectorID, onTap: onTap))

            if dayLayouts.contains(where: { !$0.allDayItems.isEmpty }) {
                HStack(alignment: .top, spacing: 0) {
                    Color.clear
                        .frame(width: gutterWidth, height: 1)
                    ForEach(dayLayouts) { dayLayout in
                        VStack(spacing: 3) {
                            ForEach(Array(dayLayout.allDayItems.prefix(2).enumerated()), id: \.offset) { _, item in
                                compactEventPill(item: item)
                            }
                            if !dayLayout.day.moreLabel.isEmpty {
                                Text(dayLayout.day.moreLabel)
                                    .kitType(.badge)
                                    .kitHeld()
                                    .foregroundStyle(Surface.meta)
                            }
                        }
                        .padding(.horizontal, 2)
                        .padding(.vertical, 4)
                        .frame(maxWidth: .infinity, alignment: .top)
                        .contentShape(Rectangle())
                        .onLongPressGesture(minimumDuration: 0.45) {
                            emitCreate(day: dayLayout.day.day, minute: 0, allDay: true)
                        }
                        .accessibilityAction(named: Text(KitWords.createCalendarEvent(day: dayLayout.day.day))) {
                            emitCreate(day: dayLayout.day.day, minute: 0, allDay: true)
                        }
                    }
                }
                .overlay(alignment: .bottom) { KitHairline() }
            }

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
                    .padding(.bottom, 24)
                }
            } else {
            ScrollViewReader { proxy in
            ScrollView {
                HStack(alignment: .top, spacing: 0) {
                    hourGutter
                    ForEach(dayLayouts) { dayLayout in
                        dayTimeColumn(dayLayout: dayLayout, compact: true)
                            .overlay(alignment: .leading) {
                                Rectangle()
                                    .fill(Surface.line)
                                    .frame(width: CentraidGeometry.hairline)
                            }
                    }
                }
                .padding(.bottom, 24)
            }
            .onAppear { proxy.scrollTo("hour-\(openingHour)", anchor: .top) }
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

    @State private var overdueContentHeight: CGFloat = 0

    private func overdueLane(limit: CGFloat) -> some View {
        let visible = grid.overdue.prefix(overdueRowsShown)
        let rows = VStack(spacing: 0) {
            ForEach(Array(visible.enumerated()), id: \.offset) { _, item in
                overdueRow(item: item)
            }
        }
        return VStack(alignment: .leading, spacing: 0) {
            Button { onTap(grid.overdueSelectorID) } label: {
                HStack(spacing: 8) {
                    Text(grid.overdueLabel)
                        .centraidType("bodyStrong")
                        .kitHeld()
                        .foregroundStyle(Surface.meta)
                        .accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 8)
                    Text("\(grid.overdue.count)")
                        .centraidType(KitType.meta.role)
                        .kitHeld()
                        .monospacedDigit()
                        .foregroundStyle(Surface.meta)
                    CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 14)
                }
                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(grid.overdueSelectorID.isEmpty)
            .accessibilityIdentifier(grid.overdueSelectorID)
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .padding(.top, 8)
            .padding(.bottom, 2)
            let base = overdueRowHeight * CGFloat(min(grid.overdue.count, overdueRowsShown))
            let available = max(CentraidGeometry.targetMinCoarse, limit - CentraidGeometry.targetMinCoarse - 16)
            if pageScrolls {
                rows.padding(.bottom, 6)
            } else {
            ScrollView {
                VStack(spacing: 0) {
                    rows.onGeometryChange(for: CGFloat.self) { $0.size.height } action: {
                        overdueContentHeight = $0
                    }
                    ForEach(Array(grid.overdue.dropFirst(overdueRowsShown).enumerated()), id: \.offset) { _, item in
                        overdueRow(item: item)
                    }
                }
            }
            .scrollBounceBehavior(.basedOnSize)
            .frame(height: min(available, overdueContentHeight > 0 ? overdueContentHeight : base))
            .clipped()
            .padding(.bottom, 6)
            }
        }
        .overlay(alignment: .bottom) { KitHairline() }
    }

    private var pageScrolls: Bool { dynamicTypeSize >= Theme.reflowSize }
    private var overdueRowsShown: Int { pageScrolls ? grid.overdue.count : 3 }
    @ScaledMetric(relativeTo: .body) private var overdueRowHeight: CGFloat = 44

    private func overdueRow(item: Centraid_Core_V1_RoomCalendarItem) -> some View {
        let ring = CanvasHue.color(for: "reminders", scheme: scheme, accent: accent)
        return Button { onTap(item.selectorID) } label: {
            HStack(alignment: .firstLineCenter, spacing: 10) {
                Circle()
                    .strokeBorder(ring, lineWidth: 1.6)
                    .frame(width: 18, height: 18)
                    .frame(height: CentraidGeometry.targetMinCoarse)
                    .modifier(CalendarCheckTap(item: item, onTap: onTap))
                if dynamicTypeSize >= Theme.reflowSize {
                    VStack(alignment: .leading, spacing: 4) {
                        overdueTitle(item.title)
                        overdueTime(item.timeLabel)
                    }
                    .padding(.vertical, 6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    overdueTitle(item.title)
                        .padding(.vertical, 6)
                    Spacer(minLength: 8)
                    overdueTime(item.timeLabel)
                        .fixedSize(horizontal: true, vertical: false)
                }
            }
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .frame(maxWidth: .infinity, minHeight: overdueRowHeight, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(item.a11YLabel.isEmpty ? item.title : item.a11YLabel)
        .accessibilityIdentifier(item.selectorID)
    }

    private func overdueTitle(_ title: String) -> some View {
        Text(title)
            .kitType(.row)
            .foregroundStyle(Surface.ink)
            .fixedSize(horizontal: false, vertical: true)
            .alignFirstLineCenter()
    }

    private func overdueTime(_ time: String) -> some View {
        Text(time)
            .kitType(.meta)
            .foregroundStyle(Surface.meta)
            .fixedSize(horizontal: false, vertical: true)
    }

    private var hourGutter: some View {
        VStack(spacing: 0) {
            ForEach(0..<24, id: \.self) { hour in
                CalendarHourMarkView(mark: CalendarGridMath.hourMarks[hour])
                    .kitHeld()
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                    .frame(width: gutterWidth - 6, height: CalendarGridMath.hourHeight, alignment: .topTrailing)
                    .padding(.trailing, 6)
                    .id("hour-\(hour)")
            }
        }
        .frame(width: gutterWidth)
        .accessibilityHidden(true)
    }

    private func dayTimeColumn(dayLayout: CalendarDayLayout, compact: Bool) -> some View {
        GeometryReader { proxy in
            let colWidth = max(proxy.size.width, 1)
            ZStack(alignment: .topLeading) {
                VStack(spacing: 0) {
                    ForEach(0..<24, id: \.self) { hour in
                        let createLabel = KitWords.createCalendarEventAt(
                            day: dayLayout.day.label,
                            time: CalendarGridMath.hourLabels[hour]
                        )
                        Rectangle()
                            .fill(Color.clear)
                            .frame(height: CalendarGridMath.hourHeight)
                            .overlay(alignment: .top) {
                                Rectangle()
                                    .fill(Surface.line)
                                    .frame(height: CentraidGeometry.hairline)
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
                        HStack(spacing: 0) {
                            Circle()
                                .fill(accent.fill)
                                .frame(width: 7, height: 7)
                            Rectangle()
                                .fill(accent.fill)
                                .frame(height: 1.5)
                        }
                        .offset(x: -3.5, y: nowY - 3.5)
                        .accessibilityHidden(true)
                    } else {
                        ZStack(alignment: .topLeading) {
                            Rectangle()
                                .fill(accent.fill)
                                .frame(width: colWidth, height: 2)
                                .offset(y: nowY - 1)
                            Text(CalendarGridMath.nowLabel(minute: grid.nowMinute, twelveHour: CalendarGridMath.keepsTwelveHour()))
                                .kitType(.badge)
                                .kitHeld()
                                .kitStrong()
                                .monospacedDigit()
                                .foregroundStyle(accent.onFill)
                                .lineLimit(1)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(accent.fill, in: Capsule())
                                .alignmentGuide(.top) { $0[VerticalAlignment.center] }
                                .offset(x: 6 - gutterWidth, y: nowY)
                        }
                        .accessibilityHidden(true)
                    }
                }

                ForEach(dayLayout.timedPlacements) { placement in
                    let laneWidth = (compact ? colWidth : colWidth - CentraidGeometry.pageMargin + 4) / CGFloat(max(placement.laneCount, 1))
                    let top = CalendarGridMath.minuteOffset(placement.startMinute)
                    let bottom = CalendarGridMath.minuteOffset(placement.endMinute)
                    let blockHeight = max(bottom - top, minimumTimedItemHeight)

                    timedItemBlock(item: placement.item, compact: compact)
                        .frame(width: max(laneWidth - 4, 8), height: blockHeight)
                        .offset(x: CGFloat(placement.lane) * laneWidth + 2, y: top)
                }

            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: CalendarGridMath.totalGridHeight)
    }

    /// An event is a tinted block with its calendar's bar. A reminder, and a tentative event, is a
    /// dashed amber outline.
    private func timedItemBlock(item: Centraid_Core_V1_RoomCalendarItem, compact: Bool) -> some View {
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
                HStack(alignment: .firstLineCenter, spacing: 4) {
                    if item.kind != .event {
                        itemLeadingMark(item: item, color: color, size: 12)
                    }
                    VStack(alignment: .leading, spacing: 1) {
                        Text(item.title)
                            .kitType(pageScrolls ? .row : (compact ? .badge : .meta))
                            .dynamicTypeSize(...(pageScrolls ? DynamicTypeSize.accessibility5 : Theme.reflowSize))
                            .kitStrong()
                            .strikethrough(item.done)
                            .foregroundStyle(item.done ? Surface.meta : words)
                            .lineLimit(dynamicTypeSize >= Theme.reflowSize ? nil : (compact ? 2 : 3))
                            .alignFirstLineCenter()
                        if !compact && !item.timeLabel.isEmpty {
                            Text(item.detail.isEmpty ? item.timeLabel : "\(item.timeLabel) · \(item.detail)")
                                .centraidType((pageScrolls ? KitType.meta : KitType.badge).role)
                                .dynamicTypeSize(...(pageScrolls ? DynamicTypeSize.accessibility5 : Theme.reflowSize))
                                .foregroundStyle(item.done ? Surface.meta : words.opacity(0.85))
                                .lineLimit(dynamicTypeSize >= Theme.reflowSize ? nil : 1)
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
                            .foregroundStyle(index >= 5 ? Theme.color("textFaint", scheme) : Surface.meta)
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
            .padding(.bottom, 24)
        }
    }

    private func monthCellLines(_ day: Centraid_Core_V1_RoomCalendarDay) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(Array(day.items.prefix(Int(day.monthShown)).enumerated()), id: \.offset) { _, item in
                HStack(spacing: 3) {
                    RoundedRectangle(cornerRadius: 1)
                        .fill(CanvasHue.color(for: item.hueKey, scheme: scheme, accent: accent))
                        .frame(width: 2, height: 11)
                    Text(item.title)
                        .kitType(.cell)
                        .foregroundStyle(day.inScope ? Surface.ink : Theme.color("textFaint", scheme))
                        .lineLimit(1)
                        .truncationMode(.tail)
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
        return VStack(spacing: 4) {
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
        .accessibilityLabel(day.a11YLabel.isEmpty ? day.label : day.a11YLabel)
        .overlay(alignment: .top) {
            Rectangle()
                .fill(Surface.line)
                .frame(height: CentraidGeometry.hairline)
        }
        .contentShape(Rectangle())
        .onTapGesture {
            emitPickDay(day.day)
        }
        .onLongPressGesture(minimumDuration: 0.45) {
            emitCreate(day: day.day, minute: 0, allDay: false)
        }
        .accessibilityAction(named: Text(KitWords.createCalendarEvent(day: day.day))) {
            emitCreate(day: day.day, minute: 0, allDay: false)
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(day.selected ? [.isButton, .isSelected] : .isButton)
    }

    private func compactEventPill(item: Centraid_Core_V1_RoomCalendarItem) -> some View {
        let color = CanvasHue.color(for: item.hueKey, scheme: scheme, accent: accent)
        return Text(item.title)
            .kitType(.badge)
            .kitHeld()
            .strikethrough(item.done)
            .foregroundStyle(item.done ? Surface.meta : CanvasHue.text(for: item.hueKey, scheme: scheme, accent: accent))
            .lineLimit(1)
            .padding(.horizontal, 4)
            .padding(.vertical, 1)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(color.opacity(item.done ? 0.08 : 0.18), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
    }

    // MARK: - List view

    private var listView: some View {
        LazyVStack(alignment: .leading, spacing: 0) {
            if dayLayouts.isEmpty, !grid.emptyLine.isEmpty {
                Text(grid.emptyLine)
                    .kitType(.row)
                    .foregroundStyle(Surface.meta)
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .padding(.vertical, 24)
            }
            ForEach(dayLayouts) { dayLayout in
                if !dayLayout.day.items.isEmpty {
                    Button { emitPickDay(dayLayout.day.day) } label: {
                        HStack(spacing: 6) {
                            Text(dayLayout.day.label)
                                .kitType(.group)
                                .foregroundStyle(dayLayout.day.today ? accent.text : Surface.meta)
                                .accessibilityAddTraits(.isHeader)
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, CentraidGeometry.pageMargin)
                        .padding(.top, 14)
                        .padding(.bottom, 6)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)

                    ForEach(Array(dayLayout.day.items.enumerated()), id: \.offset) { _, item in
                        calendarItemRow(item: item)
                    }
                }
            }
        }
        .readableColumn()
    }

    private func calendarItemRow(item: Centraid_Core_V1_RoomCalendarItem) -> some View {
        let color = CanvasHue.color(for: item.hueKey, scheme: scheme, accent: accent)
        return Button { onTap(item.selectorID) } label: {
            HStack(alignment: .firstLineCenter, spacing: 12) {
                itemLeadingMark(item: item, color: color, size: 18)
                    .frame(width: 18)
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.title)
                        .kitType(.row)
                        .strikethrough(item.done)
                        .foregroundStyle(item.done ? Surface.meta : Surface.ink)
                        .kitLineLimit(2, wide: 6)
                        .fixedSize(horizontal: false, vertical: true)
                        .alignFirstLineCenter()
                    let under = [item.timeLabel, item.detail].filter { !$0.isEmpty }.joined(separator: " · ")
                    if !under.isEmpty {
                        Text(under)
                            .kitType(.meta)
                            .foregroundStyle(item.overdue ? StateColor.red.text : Surface.meta)
                            .kitLineLimit(1, wide: 3)
                    }
                }
                Spacer(minLength: 8)
            }
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
            .overlay(alignment: .bottom) {
                Rectangle()
                    .fill(Surface.line)
                    .frame(height: CentraidGeometry.hairline)
                    .padding(.leading, CentraidGeometry.pageMargin)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(item.a11YLabel.isEmpty ? item.title : item.a11YLabel)
        .accessibilityIdentifier(item.selectorID)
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
        let monthColumnCount = dynamicTypeSize >= Theme.reflowSize ? 1 : 3
        let monthColumns = Array(repeating: GridItem(.flexible(), spacing: 10, alignment: .top), count: monthColumnCount)
        let miniColumns = Array(repeating: GridItem(.flexible(minimum: 8), spacing: 0), count: 7)

        return ScrollView {
            LazyVGrid(columns: monthColumns, alignment: .leading, spacing: 10) {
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
                            LazyVGrid(columns: miniColumns, spacing: 3) {
                                ForEach(Array(grid.weekdayHeader.enumerated()), id: \.offset) { _, initial in
                                    yearCell(initial, color: Surface.meta)
                                }
                                ForEach(0..<group.leadingBlankCount, id: \.self) { blank in
                                    yearCell("", color: .clear).id("blank-\(blank)")
                                }
                                ForEach(group.days, id: \.day) { day in
                                    yearCell(
                                        CalendarGridMath.yearCellLabel(day),
                                        color: day.today ? Color.white : Surface.ink
                                    )
                                    .background {
                                        if day.today { Circle().fill(accent.fill).padding(-1) }
                                    }
                                }
                                ForEach(0..<CalendarGridMath.trailingBlankCount(group), id: \.self) { blank in
                                    yearCell("", color: .clear).id("tail-\(blank)")
                                }
                            }
                        }
                        .padding(10)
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
            .padding(.vertical, 8)
        }
    }

    @ScaledMetric(relativeTo: .caption2) private var yearDigitSize: CGFloat = 9

    private func yearCell(_ text: String, color: Color) -> some View {
        Text(text)
            .font(.system(size: yearDigitSize, design: .monospaced))
            .foregroundStyle(color)
            .lineLimit(1)
            .frame(maxWidth: .infinity, minHeight: yearDigitSize * 1.6)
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

/// A horizontal swipe on the week strip steps to the previous or next period, as the board's strip does.
private struct StepSwipe: ViewModifier {
    let prev: String
    let next: String
    let onTap: (String) -> Void

    func body(content: Content) -> some View {
        content
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 30)
                    .onEnded { drag in
                        guard abs(drag.translation.width) > abs(drag.translation.height) else { return }
                        if drag.translation.width < -40, !next.isEmpty { onTap(next) }
                        if drag.translation.width > 40, !prev.isEmpty { onTap(prev) }
                    }
            )
            .accessibilityScrollAction { edge in
                if edge == .trailing, !next.isEmpty { onTap(next) }
                if edge == .leading, !prev.isEmpty { onTap(prev) }
            }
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
