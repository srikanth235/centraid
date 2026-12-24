import SwiftUI
import WidgetKit

struct RemindersWidget: Widget {
    static let kind = "org.centraid.widget.reminders"

    var body: some WidgetConfiguration {
        StaticConfiguration(kind: Self.kind, provider: GlanceProvider()) { entry in
            RemindersView(entry: entry)
                .containerBackground(for: .widget) { WidgetPalette.page }
        }
        .configurationDisplayName(KitWords.WIDGET_REMINDERS)
        .description(KitWords.WIDGET_REMINDERS_DESCRIPTION)
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}

struct RemindersView: View {
    let entry: GlanceEntry
    @Environment(\.widgetFamily) private var family

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(KitWords.WIDGET_REMINDERS)
                    .font(WidgetType.heading)
                    .foregroundStyle(WidgetPalette.calendar)
                    .lineLimit(1)
                if family == .systemMedium, let snapshot = entry.snapshot {
                    if !snapshot.isStale(now: entry.date), let count = snapshot.reminderCount, count > 0 {
                        Text(snapshot.reminderSummary ?? "")
                            .font(WidgetType.meta)
                            .foregroundStyle(WidgetPalette.meta)
                            .lineLimit(1)
                            .privacySensitive()
                    }
                    Spacer(minLength: 0)
                    if let url = snapshot.quickAdd {
                        Link(destination: url) {
                            Text(verbatim: "+")
                                .font(WidgetType.bigTime)
                                .foregroundStyle(WidgetPalette.calendar)
                                .accessibilityLabel(KitWords.REMINDERS_QUICK_ADD)
                        }
                    }
                }
            }
            if let snapshot = entry.snapshot {
                if snapshot.isStale(now: entry.date) {
                    sentence(snapshot.staleSentence ?? KitWords.OPEN_DAY_PROMPT)
                } else if let count = snapshot.reminderCount, count > 0, family == .systemSmall {
                    Text(String(count))
                        .font(WidgetType.bigCount)
                        .foregroundStyle(WidgetPalette.ink)
                        .privacySensitive()
                    Text(KitWords.TODAY)
                        .font(WidgetType.meta)
                        .foregroundStyle(WidgetPalette.meta)
                    if let overdue = snapshot.reminderOverdue, !overdue.isEmpty {
                        Text(overdue)
                            .font(WidgetType.meta)
                            .foregroundStyle(WidgetPalette.red)
                    }
                    if let starred = snapshot.reminderStarred, !starred.isEmpty {
                        Text(starred)
                            .font(WidgetType.meta)
                            .foregroundStyle(WidgetPalette.meta)
                    }
                } else if let tasks = snapshot.reminders, !tasks.isEmpty {
                    ForEach(tasks) { line in
                        if let url = URL(string: line.url) {
                            Link(destination: url) { row(line) }
                        } else {
                            row(line)
                        }
                    }
                } else {
                    Spacer(minLength: 0)
                    sentence(snapshot.reminderSummary ?? KitWords.OPEN_DAY_PROMPT)
                    if family == .systemSmall, let overdue = snapshot.reminderOverdue, !overdue.isEmpty {
                        Text(overdue)
                            .font(WidgetType.meta)
                            .foregroundStyle(WidgetPalette.red)
                    }
                }
            } else {
                Spacer(minLength: 0)
                sentence(KitWords.OPEN_DAY_PROMPT)
            }
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func row(_ line: TodayGlanceSnapshot.Line) -> some View {
        HStack(spacing: 8) {
            Circle()
                .stroke(WidgetPalette.calendar, lineWidth: 1.5)
                .frame(width: 14, height: 14)
            Text(line.text)
                .font(WidgetType.rowTitle)
                .foregroundStyle(WidgetPalette.ink)
                .lineLimit(1)
                .privacySensitive()
            Spacer(minLength: 0)
            if let time = line.time {
                Text(time)
                    .font(WidgetType.meta)
                    .foregroundStyle(WidgetPalette.meta)
                    .lineLimit(1)
                    .privacySensitive()
            }
        }
        .frame(minHeight: 24)
        .accessibilityElement(children: .combine)
    }

    private func sentence(_ text: String) -> some View {
        Text(text)
            .font(WidgetType.body)
            .foregroundStyle(WidgetPalette.ink)
            .minimumScaleFactor(0.8)
    }
}
