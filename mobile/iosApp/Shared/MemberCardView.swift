import SwiftUI
import WidgetKit

struct MemberCardView: View {
    let card: MemberCard
    @Environment(\.widgetRenderingMode) private var mode
    private var live: Bool { !card.selection.isEmpty }
    private var small: Bool { card.size == 1 }
    private var single: Bool { card.lines.count == 1 }
    private var photo: MemberCard.Line? {
        guard single, let line = card.lines.first, line.style == .photo, line.thumbnail != nil else { return nil }
        return line
    }

    var body: some View {
        Group {
            if let photo {
                target(photo.open, spoken: card.spoken) {
                    ZStack(alignment: .bottomLeading) {
                        picture(photo)
                        LinearGradient(colors: [.clear, .black.opacity(0.66)], startPoint: .center, endPoint: .bottom)
                        Text(card.title).font(WidgetType.body).foregroundStyle(.white).padding(13)
                    }
                }
            } else {
                VStack(alignment: .leading, spacing: card.size == 3 ? 6 : 2) {
                    heading
                    ForEach(card.lines.indices, id: \.self) { i in
                        let line = card.lines[i]
                        if i > 0 && card.size == 3 && line.style == .row { Divider().padding(.leading, 42) }
                        row(line).frame(maxHeight: .infinity)
                    }
                    if !card.more.isEmpty {
                        target(card.open, spoken: card.more) {
                            Text(card.more).font(WidgetType.meta).foregroundStyle(WidgetPalette.meta).lineLimit(1)
                        }
                    }
                    if card.lines.isEmpty { Spacer(minLength: 0) }
                }
                .padding(small ? 12 : 15)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .buttonStyle(.plain)
        .multilineTextAlignment(.leading)
        .foregroundStyle(WidgetPalette.ink)
        .minimumScaleFactor(0.72)
        .privacySensitive(live)
    }

    private var heading: some View {
        let icon = small && single ? card.lines.first?.icon : nil
        let color = palette(icon ?? "").0
        return HStack(spacing: 4) {
            target(card.open, spoken: [card.title, card.subtitle].filter { !$0.isEmpty }.joined(separator: ", ")) {
                HStack(alignment: .center, spacing: 5) {
                    if let icon {
                        CentraidIconView(iconKey: icon, tint: Color(color), size: 15).widgetAccentable()
                    }
                    Text(card.title)
                        .font(WidgetType.sans(small ? 14 : 20, semibold: true, relativeTo: .headline))
                        .foregroundStyle(icon == nil ? WidgetPalette.ink : Color(color))
                        .lineLimit(1).layoutPriority(1)
                    if !card.subtitle.isEmpty {
                        Spacer(minLength: 0)
                        Text(card.subtitle).font(WidgetType.meta).foregroundStyle(WidgetPalette.meta).lineLimit(1)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            if let button = card.button { action(button, line: nil) }
        }
    }

    @ViewBuilder private func row(_ line: MemberCard.Line) -> some View {
        if single && line.style == .number {
            VStack(alignment: .leading, spacing: 2) {
                target(line.open, spoken: line.spoken) { words(line) }
                if let button = line.button { action(button, line: line) }
            }.frame(maxWidth: .infinity, alignment: .leading)
        } else {
            HStack(spacing: small ? 4 : 9) {
                if line.style == .list, let button = line.button { action(button, line: line) }
                target(line.open, spoken: line.spoken) {
                    HStack(spacing: 10) {
                        if line.style == .row && !small { glyph(line.icon) }
                        if line.style == .photo && line.thumbnail != nil {
                            picture(line).frame(width: 42, height: 40).clipShape(.rect(cornerRadius: 8))
                        }
                        words(line)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                }
                if line.style != .list, let button = line.button { action(button, line: line) }
            }
        }
    }

    private func words(_ line: MemberCard.Line) -> some View {
        let metric = single && (line.style == .countdown || line.style == .number || line.percent != nil)
        let note = line.style == .text
        let inline = line.style == .list && !small
        return VStack(alignment: .leading, spacing: single ? 5 : 1) {
            if line.text != card.title || !single || (line.detail.isEmpty && line.percent == nil) {
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(line.text)
                        .font(metric ? WidgetType.bigTime : WidgetType.sans(15, semibold: !note && line.style != .list, relativeTo: .subheadline))
                        .monospacedDigit()
                        .lineLimit(note && single ? (small ? 5 : 8) : (metric ? 2 : 1))
                    if !line.unit.isEmpty {
                        Text(line.unit).font(WidgetType.metaStrong).lineLimit(1).foregroundStyle(WidgetPalette.meta)
                    }
                    if inline && !line.detail.isEmpty {
                        Spacer(minLength: 0)
                        Text(line.detail).font(WidgetType.meta).lineLimit(1).foregroundStyle(WidgetPalette.meta)
                    }
                }
            }
            if !inline && !line.detail.isEmpty && (!single || line.detail != card.title) {
                Text(line.detail).font(WidgetType.meta).lineLimit(single ? 2 : 1).foregroundStyle(WidgetPalette.meta)
            }
            if let percent = line.percent {
                ProgressView(value: Double(percent), total: 100)
                    .progressViewStyle(.linear).tint(Color(CentraidAsset.appMoneyText)).widgetAccentable()
            }
        }.frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder private func picture(_ line: MemberCard.Line) -> some View {
        if let data = line.thumbnail, let image = UIImage(data: data) {
            GeometryReader { proxy in
                if #available(iOS 18.0, *) {
                    Image(uiImage: image).resizable().widgetAccentedRenderingMode(.accentedDesaturated)
                        .scaledToFill().frame(width: proxy.size.width, height: proxy.size.height).clipped()
                } else {
                    Image(uiImage: image).resizable().scaledToFill()
                        .frame(width: proxy.size.width, height: proxy.size.height).clipped()
                }
            }
        }
    }

    private func palette(_ icon: String) -> (String, String) {
        switch icon {
        case "Calendar": (CentraidAsset.appCalendarText, CentraidAsset.appCalendarTint)
        case "Gift": (CentraidAsset.appPeopleText, CentraidAsset.appPeopleTint)
        case "FileText": (CentraidAsset.appNotesText, CentraidAsset.appNotesTint)
        case "Image": (CentraidAsset.appPhotosText, CentraidAsset.appPhotosTint)
        case "Coin", "Flag": (CentraidAsset.appMoneyText, CentraidAsset.appMoneyTint)
        case "Glass": (CentraidAsset.appHealthText, CentraidAsset.appHealthTint)
        case "Pill": (CentraidAsset.appHealthText, CentraidAsset.appHealthTint)
        default: (CentraidAsset.appRemindersText, CentraidAsset.appRemindersTint)
        }
    }

    private func glyph(_ icon: String) -> some View {
        let mark = palette(icon)
        return CentraidIconView(iconKey: icon, tint: Color(mark.0), size: 18).widgetAccentable()
            .frame(width: 32, height: 32)
            .background(mode == .fullColor ? Color(mark.1) : .primary.opacity(0.12), in: .rect(cornerRadius: 10))
            .accessibilityHidden(true)
    }

    @ViewBuilder private func target<V: View>(_ token: String, spoken: String, @ViewBuilder label: () -> V) -> some View {
        if live && !token.isEmpty {
            Button(intent: OpenMemberWidget(card.selection, token)) { label().contentShape(Rectangle()) }
                .accessibilityLabel(Text(spoken))
        } else {
            label().accessibilityElement(children: .ignore).accessibilityLabel(Text(spoken))
        }
    }

    @ViewBuilder private func action(_ action: MemberCard.Action, line: MemberCard.Line?) -> some View {
        let mark = actionMark(action, line: line)
        if action.opensApp {
            target(action.token, spoken: action.spoken) { mark }
        } else if live && !action.token.isEmpty {
            Button(intent: MemberButton(card.selection, action.token, item: line?.open ?? card.open)) { mark }
                .accessibilityLabel(Text(action.spoken))
        } else {
            mark.accessibilityLabel(Text(action.spoken))
        }
    }

    @ViewBuilder private func actionMark(_ action: MemberCard.Action, line: MemberCard.Line?) -> some View {
        if line?.style == .list {
            Circle().strokeBorder(Color(CentraidAsset.appRemindersText), lineWidth: 1.6).frame(width: 19, height: 19)
                .frame(width: small ? 25 : 32, height: 32).contentShape(Rectangle())
        } else if action.opensApp {
            CentraidIconView(iconKey: "Plus", tint: WidgetPalette.ink, size: 16)
                .frame(width: 29, height: 29).background(WidgetPalette.meta.opacity(0.12), in: Circle())
        } else {
            HStack(spacing: 4) {
                if line?.icon == "Glass" { CentraidIconView(iconKey: "Plus", tint: WidgetPalette.page, size: 13) }
                Text(action.text).lineLimit(1)
            }.font(WidgetType.metaStrong).padding(.horizontal, 12).frame(minHeight: 30)
                .foregroundStyle(mode == .fullColor ? WidgetPalette.page : WidgetPalette.ink)
                .background(mode == .fullColor ? WidgetPalette.ink : .primary.opacity(0.18), in: Capsule())
                .widgetAccentable()
        }
    }
}
