import SwiftUI
import WidgetKit

struct UpNextWidget: Widget {
    static let kind = "org.centraid.widget.upnext"

    var body: some WidgetConfiguration {
        StaticConfiguration(kind: Self.kind, provider: GlanceProvider()) { entry in
            UpNextView(entry: entry)
                .containerBackground(for: .widget) { WidgetPalette.page }
        }
        .configurationDisplayName(KitWords.WIDGET_TODAY)
        .description(KitWords.WIDGET_UP_NEXT_DESCRIPTION)
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}

struct UpNextView: View {
    let entry: GlanceEntry
    @Environment(\.widgetFamily) private var family

    private static let mostRows = 4

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(entry.snapshot?.title ?? KitWords.WIDGET_TODAY)
                .font(WidgetType.heading)
                .foregroundStyle(WidgetPalette.meta)
                .lineLimit(1)
            if let snapshot = entry.snapshot {
                if snapshot.isStale(now: entry.date) {
                    Spacer(minLength: 0)
                    if let sentence = snapshot.staleSentence, !sentence.isEmpty {
                        closing(sentence)
                    }
                } else if family == .systemSmall {
                    small(snapshot)
                } else {
                    medium(snapshot)
                }
            } else {
                Spacer(minLength: 0)
                closing(KitWords.OPEN_DAY_PROMPT)
            }
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .widgetURL(smallDestination)
    }

    private var smallDestination: URL? {
        guard family == .systemSmall, let line = entry.snapshot?.next(now: entry.date) else { return nil }
        return URL(string: line.url)
    }

    @ViewBuilder
    private func small(_ snapshot: TodayGlanceSnapshot) -> some View {
        if let next = snapshot.next(now: entry.date) {
            VStack(alignment: .leading, spacing: 2) {
                Text(next.time ?? "")
                    .font(WidgetType.bigTime)
                    .foregroundStyle(WidgetPalette.calendar)
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                Text(next.text)
                    .font(WidgetType.body)
                    .foregroundStyle(WidgetPalette.ink)
                    .lineLimit(2)
                    .privacySensitive()
                if let place = next.place, !place.isEmpty {
                    Text(place)
                        .font(WidgetType.meta)
                        .foregroundStyle(WidgetPalette.meta)
                        .lineLimit(1)
                        .privacySensitive()
                }
            }
            .padding(.top, 2)
        } else {
            Spacer(minLength: 0)
            closing(snapshot.nothingElse ?? snapshot.summary)
        }
    }

    @ViewBuilder
    private func medium(_ snapshot: TodayGlanceSnapshot) -> some View {
        let today = Array(snapshot.upcoming(now: entry.date).prefix(Self.mostRows))
        let tomorrow = Array((snapshot.tomorrow ?? []).prefix(Self.mostRows - today.count))
        VStack(alignment: .leading, spacing: 4) {
            if today.isEmpty {
                Text(snapshot.nothingElse ?? snapshot.summary)
                    .font(WidgetType.rowTitle)
                    .foregroundStyle(WidgetPalette.ink)
            }
            ForEach(today) { line in linked(line) { row(line) } }
            if !tomorrow.isEmpty, let label = snapshot.tomorrowLabel {
                Text(label)
                    .font(WidgetType.meta)
                    .foregroundStyle(WidgetPalette.meta)
                    .padding(.top, 2)
                ForEach(tomorrow) { line in linked(line) { row(line) } }
            }
        }
        .padding(.top, 4)
    }

    private func closing(_ sentence: String) -> some View {
        Text(sentence)
            .font(WidgetType.body)
            .foregroundStyle(WidgetPalette.ink)
            .minimumScaleFactor(0.8)
    }

    @ViewBuilder
    private func linked(_ line: TodayGlanceSnapshot.Line, @ViewBuilder _ content: () -> some View) -> some View {
        if let url = URL(string: line.url) {
            Link(destination: url) { content() }
        } else {
            content()
        }
    }

    private func row(_ line: TodayGlanceSnapshot.Line) -> some View {
        HStack(spacing: 8) {
            Text(line.time ?? "")
                .font(WidgetType.meta)
                .foregroundStyle(line.allDay == true ? WidgetPalette.meta : WidgetPalette.calendar)
                .lineLimit(1)
                .frame(width: 64, alignment: .leading)
            RoundedRectangle(cornerRadius: 2)
                .fill(WidgetPalette.calendar)
                .frame(width: 3, height: 16)
            Text(line.text)
                .font(WidgetType.rowTitle)
                .foregroundStyle(WidgetPalette.ink)
                .lineLimit(1)
                .privacySensitive()
        }
        .accessibilityElement(children: .combine)
    }
}
