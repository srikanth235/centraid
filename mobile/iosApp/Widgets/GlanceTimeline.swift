import SwiftUI
import WidgetKit

struct GlanceEntry: TimelineEntry, Sendable {
    let date: Date
    let snapshot: TodayGlanceSnapshot?
}

struct GlanceProvider: TimelineProvider {
    func placeholder(in context: Context) -> GlanceEntry {
        GlanceEntry(date: Date(), snapshot: nil)
    }

    func getSnapshot(in context: Context, completion: @escaping (GlanceEntry) -> Void) {
        completion(GlanceEntry(date: Date(), snapshot: TodayGlanceSnapshot.load()))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<GlanceEntry>) -> Void) {
        completion(Self.timeline(now: Date(), snapshot: TodayGlanceSnapshot.load()))
    }

    static func timeline(now: Date, snapshot: TodayGlanceSnapshot?) -> Timeline<GlanceEntry> {
        let deadline = snapshot?.refreshDate ?? .distantFuture
        // Up next moves on as each line starts, without waiting for the app to write a new file.
        let starts = (snapshot?.lines ?? []).compactMap(\.startDate).filter { $0 > now && $0 < deadline }
        let entries = (GlanceTimelineSchedule.dates(now: now, refreshDate: snapshot?.refreshDate) + starts)
            .sorted()
            .map { GlanceEntry(date: $0, snapshot: snapshot) }
        return Timeline(entries: entries, policy: .never)
    }
}
