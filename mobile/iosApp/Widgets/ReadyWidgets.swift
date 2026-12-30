import SwiftUI
import WidgetKit

struct ReadyProvider: TimelineProvider {
    let widget: ReadyWidget
    let title: String

    func placeholder(in context: Context) -> MemberEntry {
        MemberEntry(date: Date(), title: title, action: KitWords.WIDGET_OPEN)
    }

    func getSnapshot(in context: Context, completion: @escaping @Sendable (MemberEntry) -> Void) {
        completion(entries(context)[0])
    }

    func getTimeline(in context: Context, completion: @escaping @Sendable (Timeline<MemberEntry>) -> Void) {
        completion(MemberEntry.timeline(entries(context), preview: context.isPreview))
    }

    private func entries(_ context: Context) -> [MemberEntry] {
        guard let book = WidgetBook.read() else { return [placeholder(in: context)] }
        return MemberEntry.all(book.owner + "/" + widget.id(context.family), title: title, in: book)
    }
}

private extension ReadyWidget {
    @MainActor func configuration(_ title: String, _ about: String, _ sizes: [WidgetFamily]) -> some WidgetConfiguration {
        StaticConfiguration(kind: kind, provider: ReadyProvider(widget: self, title: title)) {
            WidgetTile(entry: $0)
        }
        .configurationDisplayName(title)
        .description(about)
        .supportedFamilies(sizes)
        .contentMarginsDisabled()
    }
}

struct TodayWidget: Widget {
    var body: some WidgetConfiguration {
        ReadyWidget.today.configuration(
            KitWords.WIDGET_TODAY, KitWords.WIDGET_TODAY_DESCRIPTION, [.systemSmall, .systemLarge]
        )
    }
}

struct RemindersWidget: Widget {
    var body: some WidgetConfiguration {
        ReadyWidget.reminders.configuration(
            KitWords.WIDGET_REMINDERS, KitWords.WIDGET_REMINDERS_DESCRIPTION, [.systemSmall, .systemMedium]
        )
    }
}

struct HealthWidget: Widget {
    var body: some WidgetConfiguration {
        ReadyWidget.health.configuration(
            KitWords.WIDGET_HEALTH, KitWords.WIDGET_HEALTH_DESCRIPTION, [.systemSmall]
        )
    }
}
