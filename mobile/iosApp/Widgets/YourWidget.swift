import SwiftUI
import WidgetKit

struct MemberEntry: TimelineEntry {
    let date: Date
    var title = KitWords.WIDGET_MEMBER
    var action = ""
    var card: MemberCard?
    var pictures: [String: Data] = [:]
    var load: String?
}

extension MemberEntry {
    /// Every card of `id` made ahead, then a prompt once the last of them is out of date.
    static func all(_ id: String, title: String = KitWords.WIDGET_MEMBER, in book: WidgetBook) -> [Self] {
        let now = Date()
        let cards = book.ahead(id, now: now)
        let expiry = cards.last?.end
        let over = expiry.map { $0 <= now } ?? false
        var made: [Self] = []
        for card in over ? [] : cards {
            let pictures = book.pictures(of: card)
            made.append(Self(date: max(now, card.start), title: title, card: card, pictures: pictures, load: id))
        }
        if made.isEmpty || expiry != nil {
            made.append(Self(date: max(now, expiry ?? now), title: title, action: KitWords.WIDGET_REFRESH, load: id))
        }
        return made
    }

    static func timeline(_ made: [Self], preview: Bool) -> Timeline<Self> {
        if !preview, made[0].card == nil {
            CFNotificationCenterPostNotification(
                CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName(WidgetBook.signal as CFString), nil, nil, true
            )
        }
        return Timeline(entries: made, policy: .never)
    }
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
        MemberEntry.timeline(entries(configuration, context.family), preview: context.isPreview)
    }

    private func entries(_ config: ChooseMemberWidget, _ family: WidgetFamily) -> [MemberEntry] {
        guard let key = config.selection(family) else {
            return [MemberEntry(date: Date(), action: KitWords.WIDGET_CHOOSE)]
        }
        guard let book = WidgetBook.read() else {
            return [MemberEntry(date: Date(), action: KitWords.WIDGET_OPEN)]
        }
        guard book.choices.contains(where: { $0.id == key }) else {
            return [MemberEntry(date: Date(), action: KitWords.WIDGET_CHOOSE_ANOTHER)]
        }
        return MemberEntry.all(key, in: book)
    }
}

struct YourWidget: Widget {
    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: WidgetBook.kind, intent: ChooseMemberWidget.self, provider: MemberProvider()) {
            WidgetTile(entry: $0)
        }
        .configurationDisplayName(KitWords.WIDGET_MEMBER)
        .description(KitWords.WIDGET_MEMBER_DESCRIPTION)
        .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
        .contentMarginsDisabled()
    }
}

struct WidgetTile: View {
    let entry: MemberEntry

    var body: some View {
        Group {
            if let card = entry.card {
                MemberCardView(card: card, pictures: entry.pictures)
            } else if let key = entry.load {
                Button(intent: LoadMemberWidget(key)) { prompt }.buttonStyle(.plain)
            } else {
                Button(intent: OpenMemberWidget("", "")) { prompt }.buttonStyle(.plain)
            }
        }
        .containerBackground(for: .widget) { WidgetTileGround(card: entry.card) }
    }

    private var prompt: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(entry.title).font(WidgetType.prompt).foregroundStyle(WidgetPalette.body)
            Spacer(minLength: 0)
            Text(entry.action).font(WidgetType.answer).tracking(-0.4).foregroundStyle(WidgetPalette.ink)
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
