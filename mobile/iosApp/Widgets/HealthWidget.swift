import SwiftUI
import WidgetKit

struct HealthEntry: TimelineEntry, Sendable {
    let date: Date
    let snapshot: HealthGlanceSnapshot?
}

struct HealthProvider: TimelineProvider {
    func placeholder(in context: Context) -> HealthEntry {
        HealthEntry(date: Date(), snapshot: nil)
    }

    func getSnapshot(in context: Context, completion: @escaping (HealthEntry) -> Void) {
        completion(HealthEntry(date: Date(), snapshot: HealthGlanceSnapshot.load()))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<HealthEntry>) -> Void) {
        completion(Self.timeline(now: Date(), snapshot: HealthGlanceSnapshot.load()))
    }

    static func timeline(now: Date, snapshot: HealthGlanceSnapshot?) -> Timeline<HealthEntry> {
        var entries = [HealthEntry(date: now, snapshot: snapshot)]
        if let refreshDate = snapshot?.refreshDate, refreshDate > now {
            entries.append(HealthEntry(date: refreshDate, snapshot: snapshot))
        }
        return Timeline(entries: entries, policy: .never)
    }
}

/// The widget renders only the Rust-owned snapshot. It opens no vault or core.
struct HealthWidget: Widget {
    static let kind = HealthGlanceSnapshot.widgetKind

    var body: some WidgetConfiguration {
        StaticConfiguration(kind: Self.kind, provider: HealthProvider()) { entry in
            HealthView(entry: entry)
                .containerBackground(for: .widget) { WidgetPalette.page }
        }
        .configurationDisplayName(KitWords.WIDGET_HEALTH)
        .description(KitWords.WIDGET_HEALTH_DESCRIPTION)
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}

struct HealthView: View {
    let entry: HealthEntry
    @Environment(\.widgetFamily) private var family

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(entry.snapshot?.title ?? KitWords.HEALTH_LABEL)
                .font(WidgetType.heading)
                .foregroundStyle(WidgetPalette.meta)
                .lineLimit(1)
            if let snapshot = entry.snapshot {
                if snapshot.isStale(now: entry.date) {
                    if let sentence = snapshot.staleSentence, !sentence.isEmpty {
                        Text(sentence)
                            .font(WidgetType.body)
                            .foregroundStyle(WidgetPalette.ink)
                            .minimumScaleFactor(0.8)
                    }
                } else {
                    content(snapshot)
                }
            }
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .widgetURL(HealthGlanceSnapshot.appURL(entry.snapshot?.open))
    }

    @ViewBuilder
    private func content(_ snapshot: HealthGlanceSnapshot) -> some View {
        if !snapshot.summary.isEmpty {
            Text(snapshot.summary)
                .font(WidgetType.meta)
                .foregroundStyle(WidgetPalette.meta)
                .lineLimit(family == .systemSmall ? 2 : 3)
                .privacySensitive()
        }
        if !snapshot.metrics.isEmpty {
            let count = family == .systemSmall ? 2 : 4
            HealthMetricGrid(metrics: Array(snapshot.metrics.prefix(count)))
        }
        if !snapshot.lines.isEmpty {
            VStack(alignment: .leading, spacing: 3) {
                ForEach(Array(snapshot.lines.prefix(family == .systemSmall ? 1 : 2))) { line in
                    if let url = URL(string: line.url) {
                        Link(destination: url) { HealthLine(line: line) }
                    } else {
                        HealthLine(line: line)
                    }
                }
            }
        }
    }
}

private struct HealthMetricGrid: View {
    let metrics: [HealthGlanceSnapshot.Metric]

    var body: some View {
        let columns = [GridItem(.flexible(), alignment: .leading), GridItem(.flexible(), alignment: .leading)]
        LazyVGrid(columns: columns, alignment: .leading, spacing: 4) {
            ForEach(metrics) { metric in
                Text(metric.label)
                    .font(WidgetType.rowTitle)
                    .foregroundStyle(WidgetPalette.ink)
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                    .privacySensitive()
                    .accessibilityElement(children: .combine)
            }
        }
    }
}

private struct HealthLine: View {
    let line: HealthGlanceSnapshot.Line

    var body: some View {
        HStack(spacing: 6) {
            Circle()
                .fill(WidgetPalette.health)
                .frame(width: 5, height: 5)
            Text(line.text)
                .font(WidgetType.rowTitle)
                .foregroundStyle(WidgetPalette.ink)
                .lineLimit(1)
                .privacySensitive()
        }
        .accessibilityElement(children: .combine)
    }
}
