import SwiftUI

/// A place in the grid: a column and the minute of its day.
struct CalendarSpot: Equatable {
    var column: Int
    var minute: UInt32
}

/// The columns events stand in, in the points of the scrolled grid, from its leading edge.
struct CalendarColumnsPlan: Equatable {
    var leading: CGFloat
    var across: CGFloat
    var count: Int

    /// Where an event starts when a finger holding it `grab` points below its top is at `point`.
    func spot(at point: CGPoint, grab: CGFloat) -> CalendarSpot {
        let column = Int(((point.x - leading) / max(across, 1)).rounded(.down))
        let top = point.y - CalendarGridMath.gridEdge - grab
        return CalendarSpot(
            column: min(max(column, 0), max(count - 1, 0)),
            minute: CalendarGridMath.snapMinute(top / CalendarGridMath.minuteOffset(1))
        )
    }

    /// How far a page moves in one second while a finger is `distance` points from its edge.
    static func scrollSpeed(distance: CGFloat, zone: CGFloat = 44, fastest: CGFloat = 320) -> CGFloat {
        guard distance < zone else { return 0 }
        return fastest * min((zone - distance) / zone, 1)
    }
}

/// The event a hold has lifted. Only the views that draw the lift read it, so moving it leaves the
/// grid as it is.
@MainActor
@Observable
final class CalendarLift {
    private(set) var item: Centraid_Core_V1_RoomCalendarItem?
    private(set) var spot = CalendarSpot(column: 0, minute: 0)
    private(set) var landing = false
    var menuItem: Centraid_Core_V1_RoomCalendarItem?
    @ObservationIgnored private(set) var start = CalendarSpot(column: 0, minute: 0)

    func hold(_ item: Centraid_Core_V1_RoomCalendarItem, column: Int) {
        start = CalendarSpot(column: column, minute: item.startMinute)
        spot = start
        landing = false
        self.item = item
    }

    /// Whether the event is over another place now.
    func move(to next: CalendarSpot) -> Bool {
        guard item != nil, !landing, next != spot else { return false }
        spot = next
        return true
    }

    /// What a finished drag moved, held where it landed until the grid has it there too.
    func land() -> (item: Centraid_Core_V1_RoomCalendarItem, spot: CalendarSpot)? {
        guard let item, spot != start else {
            clear()
            return nil
        }
        landing = true
        return (item, spot)
    }

    /// The grid was drawn again: what landed is in it now, and what is gone cannot be held.
    func redrawn(_ days: [Centraid_Core_V1_RoomCalendarDay]) {
        guard let held = item?.selectorID else { return }
        if landing || !days.contains(where: { $0.items.contains { $0.selectorID == held } }) { clear() }
    }

    func clear() {
        item = nil
        landing = false
    }
}

/// The faint place a lifted event came from.
struct CalendarLiftShade: ViewModifier {
    let lift: CalendarLift
    let selector: String

    func body(content: Content) -> some View {
        content.opacity(lift.item?.selectorID == selector ? 0.35 : 1)
    }
}

/// The lifted event over the grid, with its time at the edge and a line across.
struct CalendarLiftLayer<Block: View>: View {
    let lift: CalendarLift
    let days: [Centraid_Core_V1_RoomCalendarDay]
    let leading: CGFloat
    let trailing: CGFloat
    let labelWidth: CGFloat
    let leastHeight: CGFloat
    let onTap: (String) -> Void
    @ViewBuilder let block: (Centraid_Core_V1_RoomCalendarItem) -> Block

    @Environment(\.appAccent) private var accent
    @Environment(\.accessibilityReduceMotion) private var still

    var body: some View {
        GeometryReader { space in
            let across: CGFloat = max(space.size.width - leading - trailing, 1) / CGFloat(max(days.count, 1))
            if let item = lift.item {
                let top: CGFloat = CalendarGridMath.minuteOffset(lift.spot.minute) + CalendarGridMath.gridEdge
                let left: CGFloat = leading + across * CGFloat(lift.spot.column) + CalendarGridMath.eventInset
                let minutes: UInt32 = min(item.lengthMinutes, 1440 - lift.spot.minute)
                let height: CGFloat = max(CalendarGridMath.minuteOffset(minutes), leastHeight)
                ZStack(alignment: .topLeading) {
                    block(CalendarGridMath.retimed(item, minute: lift.spot.minute))
                        .frame(width: max(across - 4, 8), height: height)
                        .shadow(color: .black.opacity(0.22), radius: 14, y: 8)
                        .offset(x: left, y: top)
                    line(minute: lift.spot.minute).offset(y: top)
                }
                .allowsHitTesting(false)
                .contentTransition(.identity)
                .animation(still ? nil : .snappy(duration: 0.12), value: lift.spot)
            }
            if let item = lift.menuItem { menuAnchor(item, across: across, in: space) }
        }
        .accessibilityHidden(lift.menuItem == nil)
        .sensoryFeedback(.selection, trigger: lift.spot) { _, _ in lift.spot != lift.start }
        .sensoryFeedback(.impact, trigger: lift.item != nil) { _, held in held }
    }

    private func line(minute: UInt32) -> some View {
        ZStack(alignment: .topLeading) {
            Rectangle()
                .fill(accent.fill)
                .frame(height: 2)
                .padding(.leading, leading)
                .offset(y: -1)
            Text(CalendarGridMath.nowLabel(minute: minute, twelveHour: CalendarGridMath.keepsTwelveHour()))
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
                .offset(y: -CalendarGridMath.hourHeight / 2)
        }
        .allowsHitTesting(false)
    }

    private func menuAnchor(
        _ item: Centraid_Core_V1_RoomCalendarItem, across: CGFloat, in space: GeometryProxy
    ) -> some View {
        let column = days.firstIndex { day in day.items.contains { $0.selectorID == item.selectorID } } ?? 0
        let height: CGFloat = CalendarGridMath.minuteOffset(item.endMinute) - CalendarGridMath.minuteOffset(item.startMinute)
        let top: CGFloat = CalendarGridMath.minuteOffset(item.startMinute) + CalendarGridMath.gridEdge
        let roomAbove: CGFloat = space.frame(in: .global).minY + top
        let roomBelow: CGFloat = (space.bounds(of: .scrollView)?.maxY ?? .infinity) - top - max(height, leastHeight)
        let shown = Binding(get: { lift.menuItem != nil }, set: { if !$0 { lift.menuItem = nil } })
        return Color.clear
            .frame(width: across, height: max(height, leastHeight))
            .kitMenu(item.menu, isPresented: shown, above: roomAbove > roomBelow) { onTap($0.selectorID) }
            .offset(x: leading + across * CGFloat(column), y: top)
            .allowsHitTesting(false)
    }
}

/// What is moving and to when, over the bottom bar.
struct CalendarLiftLine: View {
    let lift: CalendarLift
    let days: [Centraid_Core_V1_RoomCalendarDay]

    var body: some View {
        if let item = lift.item, days.indices.contains(lift.spot.column) {
            let from = lift.spot.minute
            let line = KitWords.movingEvent(
                title: "",
                day: days[lift.spot.column].label,
                from: CalendarGridMath.clockLabel(minute: from),
                to: CalendarGridMath.clockLabel(minute: from + item.lengthMinutes)
            )
            (Text(item.title) + Text(line).fontWeight(.semibold))
                .kitType(.row)
                .foregroundStyle(Surface.ink)
                .lineLimit(2)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
                .background(Surface.card, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 20, style: .continuous)
                        .strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline)
                )
                .shadow(color: .black.opacity(0.12), radius: 12, y: 6)
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.bottom, 12)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }
}

/// A hold that becomes a drag, taken from the page's own scroll view so the page stays still under it.
struct CalendarHold: UIViewRepresentable {
    /// Whether the event under a held finger lifts, or nil when nothing there answers a hold.
    let onHold: (CGPoint) -> Bool?
    let onMove: (CGPoint) -> Void
    /// Whether the finger was lifted, rather than taken away by a call or an alert.
    let onEnd: (Bool) -> Void
    let answers: (CGPoint) -> Bool

    func makeUIView(context _: Context) -> Host { Host() }

    func updateUIView(_ view: Host, context: Context) {
        view.hold = self
        view.rightToLeft = context.environment.layoutDirection == .rightToLeft
    }

    final class Host: UIView, UIGestureRecognizerDelegate {
        var hold: CalendarHold?
        var rightToLeft = false
        private var frames: CADisplayLink?
        private var lifted = false
        /// Where the finger came down, until it has moved enough to mean it.
        private var still: CGPoint?
        private lazy var press: UILongPressGestureRecognizer = {
            let press = UILongPressGestureRecognizer(target: self, action: #selector(held))
            press.minimumPressDuration = 0.45
            press.delegate = self
            return press
        }()

        init() {
            super.init(frame: .zero)
            isUserInteractionEnabled = false
        }

        @available(*, unavailable)
        required init?(coder _: NSCoder) { nil }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            press.view?.removeGestureRecognizer(press)
            stopScrolling()
            guard window != nil else { return }
            enclosingScrollView?.addGestureRecognizer(press)
        }

        private var point: CGPoint {
            let at = press.location(in: self)
            return rightToLeft ? CGPoint(x: bounds.width - at.x, y: at.y) : at
        }

        func gestureRecognizer(_: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
            let at = touch.location(in: self)
            let leading = rightToLeft ? CGPoint(x: bounds.width - at.x, y: at.y) : at
            return bounds.contains(at) && hold?.answers(leading) == true
        }

        func gestureRecognizer(
            _: UIGestureRecognizer,
            shouldBeRequiredToFailBy other: UIGestureRecognizer
        ) -> Bool {
            !(other is UIPanGestureRecognizer)
        }

        @objc private func held() {
            switch press.state {
            case .began:
                lifted = hold?.onHold(point) == true
                still = press.location(in: nil)
                if lifted { startScrolling() }
            case .changed:
                let at = press.location(in: nil)
                if let from = still, hypot(at.x - from.x, at.y - from.y) > 8 { still = nil }
                if lifted, still == nil { hold?.onMove(point) }
            case .ended, .cancelled, .failed:
                stopScrolling()
                if lifted { hold?.onEnd(press.state == .ended) }
                lifted = false
            default:
                break
            }
        }

        private func startScrolling() {
            let link = CADisplayLink(target: self, selector: #selector(scrolled))
            link.add(to: .main, forMode: .common)
            frames = link
        }

        private func stopScrolling() {
            frames?.invalidate()
            frames = nil
        }

        @objc private func scrolled(_ link: CADisplayLink) {
            guard still == nil, let scroll = enclosingScrollView else { return }
            let y = press.location(in: scroll).y - scroll.contentOffset.y
            let inset = scroll.adjustedContentInset
            let up = CalendarColumnsPlan.scrollSpeed(distance: y - inset.top)
            let down = CalendarColumnsPlan.scrollSpeed(distance: scroll.bounds.height - inset.bottom - y)
            let step = (down - up) * (link.targetTimestamp - link.timestamp)
            let least = -inset.top
            let most = max(scroll.contentSize.height + inset.bottom - scroll.bounds.height, least)
            let next = min(max(scroll.contentOffset.y + step, least), most)
            guard next != scroll.contentOffset.y else { return }
            scroll.contentOffset.y = next
            hold?.onMove(point)
        }
    }
}
