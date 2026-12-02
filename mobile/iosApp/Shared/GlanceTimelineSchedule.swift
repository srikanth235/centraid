import Foundation

/// The widget refresh moments are part of the Rust snapshot contract: show it now, then let
/// the widget render its stale sentence at Rust's exclusive refresh deadline.
enum GlanceTimelineSchedule {
    static func dates(now: Date, refreshDate: Date?) -> [Date] {
        guard let refreshDate, refreshDate > now else { return [now] }
        return [now, refreshDate]
    }
}
