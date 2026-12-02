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
            HStack(spacing: 5) {
                Image(systemName: "heart")
                    .font(WidgetType.heading)
                    .accessibilityHidden(true)
                Text(entry.snapshot?.title ?? KitWords.HEALTH_LABEL)
                    .font(WidgetType.heading)
                    .lineLimit(1)
            }
            .foregroundStyle(WidgetPalette.health)
            if let snapshot = entry.snapshot {
                if snapshot.isStale(now: entry.date) {
                    Spacer(minLength: 0)
                    if let title = snapshot.staleTitle, !title.isEmpty {
                        Text(title)
                            .font(WidgetType.body.weight(.semibold))
                            .foregroundStyle(WidgetPalette.ink)
                            .minimumScaleFactor(0.8)
                    }
                    if let sentence = snapshot.staleSentence, !sentence.isEmpty {
                        Text(sentence)
                            .font(WidgetType.meta)
                            .foregroundStyle(WidgetPalette.meta)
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

    private func figured(_ snapshot: HealthGlanceSnapshot) -> [HealthGlanceSnapshot.Metric] {
        snapshot.metrics.filter { !($0.figure ?? "").isEmpty && !($0.name ?? "").isEmpty }
    }

    @ViewBuilder
    private func content(_ snapshot: HealthGlanceSnapshot) -> some View {
        let metrics = figured(snapshot)
        if metrics.isEmpty {
            Text(snapshot.summary)
                .font(WidgetType.body)
                .foregroundStyle(WidgetPalette.ink)
                .lineLimit(3)
                .minimumScaleFactor(0.8)
                .privacySensitive()
        } else if family == .systemSmall {
            HealthSmall(snapshot: snapshot, steps: metrics.first { $0.metric == "steps" })
        } else {
            HealthMetricGrid(metrics: Array(metrics.prefix(4)))
        }
    }
}

private struct HealthSmall: View {
    let snapshot: HealthGlanceSnapshot
    let steps: HealthGlanceSnapshot.Metric?

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            if let steps, let figure = steps.figure {
                Text(figure)
                    .font(WidgetType.bigCount)
                    .monospacedDigit()
                    .foregroundStyle(WidgetPalette.ink)
                    .lineLimit(1)
                    .minimumScaleFactor(0.5)
                    .privacySensitive()
                if let caption = snapshot.stepsCaption, !caption.isEmpty {
                    Text(caption)
                        .font(WidgetType.meta)
                        .foregroundStyle(WidgetPalette.meta)
                        .lineLimit(1)
                }
            } else {
                Text(snapshot.summary)
                    .font(WidgetType.body)
                    .foregroundStyle(WidgetPalette.ink)
                    .lineLimit(2)
                    .minimumScaleFactor(0.8)
                    .privacySensitive()
            }
            Spacer(minLength: 0)
            if let sleep = snapshot.sleepLine, !sleep.isEmpty {
                Text(sleep)
                    .font(WidgetType.meta)
                    .foregroundStyle(WidgetPalette.ink)
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                    .privacySensitive()
            }
        }
    }
}

private struct HealthMetricGrid: View {
    let metrics: [HealthGlanceSnapshot.Metric]

    var body: some View {
        let columns = [GridItem(.flexible(), alignment: .leading), GridItem(.flexible(), alignment: .leading)]
        LazyVGrid(columns: columns, alignment: .leading, spacing: 8) {
            ForEach(metrics) { metric in
                VStack(alignment: .leading, spacing: 1) {
                    Text(metric.name ?? "")
                        .font(WidgetType.meta)
                        .foregroundStyle(WidgetPalette.meta)
                        .lineLimit(1)
                    HStack(alignment: .firstTextBaseline, spacing: 3) {
                        Text(metric.figure ?? metric.label)
                            .font(WidgetType.body)
                            .monospacedDigit()
                            .foregroundStyle(WidgetPalette.ink)
                        if let unit = metric.figureUnit, !unit.isEmpty {
                            Text(unit)
                                .font(WidgetType.meta)
                                .foregroundStyle(WidgetPalette.meta)
                        }
                    }
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                }
                .privacySensitive()
                .accessibilityElement(children: .combine)
            }
        }
    }
}
