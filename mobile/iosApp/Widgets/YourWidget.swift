import SwiftUI
import WidgetKit

struct MemberEntry: TimelineEntry {
    let date: Date
    var action = ""
    var card: MemberCard?
    var pictures: [String: Data] = [:]
    var load: String?
}

struct MemberProvider: AppIntentTimelineProvider {
    func placeholder(in context: Context) -> MemberEntry {
        MemberEntry(date: Date(), action: KitWords.WIDGET_CHOOSE)
    }

    func snapshot(for configuration: ChooseMemberWidget, in context: Context) async -> MemberEntry {
        guard !context.isPreview else { return placeholder(in: context) }
        return entries(configuration, context.family)[0]
    }

    func timeline(for configuration: ChooseMemberWidget, in context: Context) async -> Timeline<MemberEntry> {
        let made = entries(configuration, context.family)
        if !context.isPreview, made[0].card == nil {
            CFNotificationCenterPostNotification(
                CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName(WidgetBook.signal as CFString), nil, nil, true
            )
        }
        return Timeline(entries: made, policy: .never)
    }

    /// Every card made ahead, then a prompt once the last of them is out of date.
    private func entries(_ config: ChooseMemberWidget, _ family: WidgetFamily) -> [MemberEntry] {
        let now = Date()
        guard let key = config.selection(family) else {
            return [MemberEntry(date: now, action: KitWords.WIDGET_CHOOSE)]
        }
        guard let book = WidgetBook.read() else {
            return [MemberEntry(date: now, action: KitWords.WIDGET_REFRESH, load: key)]
        }
        guard book.choices.contains(where: { $0.id == key }) else {
            return [MemberEntry(date: now, action: KitWords.WIDGET_CHOOSE_ANOTHER)]
        }
        let cards = book.ahead(key, now: now)
        let expiry = cards.last?.refresh.last.map { Date(timeIntervalSince1970: Double($0) / 1000) }
        var made: [MemberEntry] = []
        if expiry.map({ $0 > now }) ?? true {
            made = cards.map { card in
                MemberEntry(
                    date: max(now, Date(timeIntervalSince1970: Double(card.from) / 1000)), card: card,
                    pictures: book.pictures(of: card), load: key
                )
            }
        }
        if made.isEmpty || expiry != nil {
            made.append(MemberEntry(date: max(now, expiry ?? now), action: KitWords.WIDGET_REFRESH, load: key))
        }
        return made
    }
}

struct YourWidget: Widget {
    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: WidgetBook.kind, intent: ChooseMemberWidget.self, provider: MemberProvider()) { entry in
            Group {
                if let card = entry.card {
                    MemberCardView(card: card, pictures: entry.pictures)
                } else if let key = entry.load {
                    Button(intent: LoadMemberWidget(key)) { prompt(entry.action) }.buttonStyle(.plain)
                } else {
                    Button(intent: OpenMemberWidget("", "")) { prompt(entry.action) }.buttonStyle(.plain)
                }
            }
            .containerBackground(for: .widget) { WidgetTileGround(card: entry.card) }
        }
        .configurationDisplayName(KitWords.WIDGET_MEMBER)
        .description(KitWords.WIDGET_MEMBER_DESCRIPTION)
        .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
        .contentMarginsDisabled()
    }

    private func prompt(_ action: String) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(KitWords.WIDGET_MEMBER).font(WidgetType.prompt).foregroundStyle(WidgetPalette.body)
            Spacer(minLength: 0)
            Text(action).font(WidgetType.answer).tracking(-0.4).foregroundStyle(WidgetPalette.ink)
                .minimumScaleFactor(0.7)
        }
        .multilineTextAlignment(.leading)
        .padding(16).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .contentShape(Rectangle())
    }
}

private struct WidgetTileGround: View {
    let card: MemberCard?
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        if let card {
            WidgetPaint(ground: card.ground, quiet: card.quiet, dark: scheme == .dark).ground
        } else {
            WidgetPalette.page
        }
    }
}
