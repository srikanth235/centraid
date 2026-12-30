import SwiftUI
import WidgetKit

struct MemberEntry: TimelineEntry {
    let date: Date
    let action: String
    let card: MemberCard?
}

struct MemberProvider: AppIntentTimelineProvider {
    func placeholder(in context: Context) -> MemberEntry {
        MemberEntry(date: Date(), action: KitWords.WIDGET_CHOOSE, card: nil)
    }

    func snapshot(for configuration: ChooseMemberWidget, in context: Context) async -> MemberEntry {
        guard !context.isPreview else { return placeholder(in: context) }
        return entry(configuration, context.family, WidgetBook.read())
    }

    func timeline(for configuration: ChooseMemberWidget, in context: Context) async -> Timeline<MemberEntry> {
        let book = WidgetBook.read()
        let current = entry(configuration, context.family, book)
        if !context.isPreview {
            CFNotificationCenterPostNotification(
                CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName(WidgetBook.signal as CFString), nil, nil, true
            )
        }
        let next = book?.boundary(after: current.date)
        return Timeline(entries: [current], policy: next.map { .after($0) } ?? .never)
    }

    private func entry(_ config: ChooseMemberWidget, _ family: WidgetFamily, _ book: WidgetBook?) -> MemberEntry {
        let selected = config.selection(family)
        let mapped = book?.choices.contains { $0.id == selected } ?? false
        let now = Date()
        let card = selected.flatMap { book?.card($0) }
        let stale = card?.refresh.contains { Double($0) <= now.timeIntervalSince1970 * 1000 } ?? false
        let action = selected == nil ? KitWords.WIDGET_CHOOSE : mapped ? KitWords.WIDGET_OPEN : KitWords.WIDGET_CHOOSE_ANOTHER
        return MemberEntry(date: now, action: action, card: stale ? nil : card)
    }
}

struct YourWidget: Widget {
    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: WidgetBook.kind, intent: ChooseMemberWidget.self, provider: MemberProvider()) { entry in
            Group {
                if let card = entry.card {
                    MemberCardView(card: card)
                } else {
                    Button(intent: OpenMemberWidget("", "")) {
                        VStack(alignment: .leading, spacing: 8) {
                            CentraidIconView(iconKey: "Grid", tint: WidgetPalette.ink, size: 22).widgetAccentable()
                            Text(KitWords.WIDGET_MEMBER).font(WidgetType.body)
                            Text(entry.action)
                                .font(WidgetType.meta).foregroundStyle(WidgetPalette.meta)
                        }.padding(12).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                    }.buttonStyle(.plain)
                }
            }
            .containerBackground(for: .widget) { WidgetPalette.page }
        }
        .configurationDisplayName(KitWords.WIDGET_MEMBER)
        .description(KitWords.WIDGET_MEMBER_DESCRIPTION)
        .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
        .contentMarginsDisabled()
    }
}
