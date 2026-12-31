import SwiftUI
import WidgetKit

/// The colors one card is drawn in. The core sends the ground's name; the values are the design tokens.
struct WidgetPaint {
    let ground: Color
    let panel: Color
    let text: Color
    let soft: Color
    let accent: Color
    let dim: Color
    let bar: Color
    let button: Color
    let onButton: Color

    init(ground name: String, quiet: Bool = false, dark: Bool = false, flat: Bool = false) {
        guard !flat, let set = WidgetGround.all[name] ?? WidgetGround.all["blue"] else {
            ground = .clear
            panel = .primary.opacity(0.14)
            text = .primary
            soft = .primary.opacity(0.8)
            accent = .primary
            dim = .primary.opacity(0.3)
            bar = .primary.opacity(0.4)
            button = .primary.opacity(0.22)
            onButton = .primary
            return
        }
        if quiet {
            ground = Color(CentraidAsset.surfaceCard)
            panel = Color(CentraidAsset.surfaceFill)
            text = Color(CentraidAsset.textInk)
            soft = Color(CentraidAsset.textBody)
            accent = Color(widget: dark ? set.quietDark : set.quiet)
            dim = Color(widget: dark ? set.quietDimDark : set.quietDim)
            bar = dim
        } else {
            ground = Color(widget: set.ground)
            panel = Color(widget: set.panel)
            text = Color(widget: set.text)
            soft = Color(widget: set.soft)
            accent = Color(widget: set.accent)
            dim = Color(widget: set.dim)
            bar = Color(widget: set.bar)
        }
        button = text
        onButton = ground
    }
}

private extension Color {
    init(widget rgb: UInt32) {
        let red = Double((rgb >> 16) & 255) / 255
        let green = Double((rgb >> 8) & 255) / 255
        self.init(.sRGB, red: red, green: green, blue: Double(rgb & 255) / 255)
    }
}

/// Every widget, on the Home Screen and inside Centraid.
struct MemberCardView: View {
    let card: MemberCard
    var pictures: [String: Data] = [:]
    @Environment(\.widgetRenderingMode) private var mode
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var type
    @Environment(\.layoutDirection) private var direction

    var body: some View {
        GeometryReader { space in
            MemberTile(
                card: card, pictures: pictures, paint: paint, flat: mode != .fullColor,
                k: space.size.width / (card.size == 1 ? 158 : 338), type: type,
                way: direction == .rightToLeft ? -1 : 1
            )
        }
        .privacySensitive(!card.selection.isEmpty)
    }

    var paint: WidgetPaint {
        WidgetPaint(ground: card.ground, quiet: card.quiet, dark: scheme == .dark, flat: mode != .fullColor)
    }
}

private struct MemberTile: View {
    let card: MemberCard
    let pictures: [String: Data]
    let paint: WidgetPaint
    let flat: Bool
    /// The tile is drawn for a 158 or 338 point width; other phones have it a little larger or smaller.
    let k: CGFloat
    let type: DynamicTypeSize
    /// -1 where the phone reads right to left.
    let way: CGFloat

    private var live: Bool { !card.selection.isEmpty }
    private var small: Bool { card.size == 1 }
    /// The largest text: the big answer and its label stay, the picture and the second panel go.
    private var big: Bool { type.isAccessibilitySize }

    private var grown: CGFloat {
        if big { return 1.4 }
        switch type {
        case .xSmall, .small: return 0.95
        case .xLarge: return 1.06
        case .xxLarge, .xxxLarge: return 1.12
        default: return 1
        }
    }

    var body: some View {
        ZStack(alignment: .topLeading) {
            if live, !card.open.isEmpty {
                Button(intent: OpenMemberWidget(card.selection, card.open)) {
                    Color.clear.contentShape(Rectangle())
                }
                .accessibilityLabel(Text(card.spoken))
            }
            drawing
        }
        .buttonStyle(.plain)
        .foregroundStyle(paint.text)
        .multilineTextAlignment(.leading)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .clipped()
    }

    @ViewBuilder private var drawing: some View {
        if big && card.drawing != .photo {
            plain
        } else {
            switch card.drawing {
            case .say: say
            case .next: if small { nextSmall } else { nextWide }
            case .count: if small || card.heading.isEmpty { countSmall } else { countWide }
            case .face: birthday
            case .list: list
            case .level: level
            case .doses: medicines
            case .ring: ring
            case .bars: if small { sleep } else { spending }
            case .touch: touch
            case .photo: photo
            case .paper: note
            case .page: document
            case .day: day
            case .rows: table
            }
        }
    }

    // MARK: Words

    private func font(_ size: CGFloat, _ strong: Bool = true) -> Font {
        let points = size * k * grown
        guard let face = centraidTypeFaces["sans"]?[strong ? 600 : 400] else {
            return .system(size: points, weight: strong ? .semibold : .regular)
        }
        return .custom(face, fixedSize: points)
    }

    private func words(
        _ text: String, _ size: CGFloat, soft: Bool = false, strong: Bool = true, tight: CGFloat = 0, lines: Int = 1
    ) -> some View {
        Text(text).font(font(size, strong)).tracking(tight * k)
            .foregroundStyle(soft ? paint.soft : paint.text)
            .lineLimit(lines).minimumScaleFactor(0.7)
            .accessibilityHidden(true)
    }

    /// Words that end in the time left to a moment.
    private func counting(
        _ text: String, until: Date?, _ size: CGFloat, soft: Bool = false, strong: Bool = true, tight: CGFloat = 0
    ) -> some View {
        Group {
            if let until, until > Date() {
                Text("\(text)\(Text(timerInterval: Date()...until, countsDown: true))").monospacedDigit()
            } else {
                Text(text)
            }
        }
        .font(font(size, strong)).tracking(tight * k)
        .foregroundStyle(soft ? paint.soft : paint.text)
        .lineLimit(1).minimumScaleFactor(0.7)
        .accessibilityHidden(true)
    }

    @ViewBuilder private var label: some View {
        if card.labelTail.isEmpty {
            counting(card.label, until: card.labelUntil, 15, soft: true, strong: false)
        } else {
            named(15, strong: false).foregroundStyle(paint.soft)
        }
    }

    /// The label and the words after it on one line: only the name is ever cut.
    private func named(_ size: CGFloat, strong: Bool) -> some View {
        func line(_ size: CGFloat) -> some View {
            HStack(spacing: 0) {
                Text(card.label).lineLimit(1)
                Text(card.labelTail).lineLimit(1).fixedSize()
            }
            .font(font(size, strong))
        }
        return ViewThatFits(in: .horizontal) {
            line(size)
            line(size * 0.9)
            line(size * 0.8)
        }
        .environment(\.layoutDirection, .leftToRight)
        .accessibilityHidden(true)
    }

    private func answer(_ size: CGFloat, _ tight: CGFloat = -0.8) -> some View {
        words(card.answer, size, tight: tight)
    }

    // MARK: Parts

    private func inset(_ top: CGFloat, _ start: CGFloat, _ bottom: CGFloat, _ end: CGFloat) -> EdgeInsets {
        EdgeInsets(top: top * k, leading: start * k, bottom: bottom * k, trailing: end * k)
    }

    private func padded<V: View>(
        _ top: CGFloat = 16, _ side: CGFloat = 16, _ bottom: CGFloat = 16, @ViewBuilder _ inside: () -> V
    ) -> some View {
        VStack(alignment: .leading, spacing: 0, content: inside)
            .padding(inset(top, side, bottom, side))
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private func icon(_ key: String, _ size: CGFloat, _ tint: Color, _ stroke: CGFloat = 1.8) -> some View {
        CentraidIconView(iconKey: key, tint: tint, size: size * k, strokeWidth: stroke * k * size / 24)
    }

    /// The drawn button is 34 to 40 points high; its touch area is at least 44.
    @ViewBuilder private func button(_ action: MemberCard.Action?, height: CGFloat = 36, wide: Bool = true) -> some View {
        if let action {
            press(action) {
                HStack(spacing: 6 * k) {
                    icon(action.icon, 16, paint.onButton, 2.4)
                    Text(action.text).font(font(15)).foregroundStyle(paint.onButton)
                        .lineLimit(1).minimumScaleFactor(0.7)
                }
                .padding(.horizontal, (wide ? 6 : 16) * k)
                .frame(maxWidth: wide ? .infinity : nil).frame(height: height * k)
                .background(paint.button, in: Capsule())
                .widgetAccentable()
                .padding(.vertical, 6 * k).contentShape(Rectangle())
            }
            .padding(.vertical, -6 * k)
        }
    }

    @ViewBuilder private func press<V: View>(
        _ action: MemberCard.Action, item: String = "", @ViewBuilder _ mark: () -> V
    ) -> some View {
        let item = item.isEmpty ? card.open : item
        if !live || action.token.isEmpty {
            mark().accessibilityHidden(true)
        } else if action.opensApp {
            Button(intent: OpenMemberWidget(card.selection, action.token), label: mark)
                .accessibilityLabel(Text(action.spoken))
        } else {
            Button(intent: MemberButton(card.selection, action.token, item: item), label: mark)
                .accessibilityLabel(Text(action.spoken))
        }
    }

    @ViewBuilder private func opens<V: View>(_ row: MemberCard.Row, @ViewBuilder _ mark: () -> V) -> some View {
        if live && !row.open.isEmpty && row.open != card.open {
            Button(intent: OpenMemberWidget(card.selection, row.open)) { mark().contentShape(Rectangle()) }
                .accessibilityLabel(Text(row.spoken))
        } else {
            mark()
        }
    }

    private func ring(_ size: CGFloat, _ stroke: CGFloat, _ tint: Color) -> some View {
        Circle().strokeBorder(tint, lineWidth: stroke * k).frame(width: size * k, height: size * k)
    }

    /// A row to tick: the ring's touch area runs from the tile's edge and takes the whole height of the row.
    private func todo(
        _ row: MemberCard.Row, _ size: CGFloat, edge: CGFloat, detail: Bool = false, lines: Int = 1
    ) -> some View {
        HStack(spacing: 0) {
            if let action = row.button {
                press(action, item: row.open) {
                    ring(20, 1.8, paint.text)
                        .padding(.leading, edge * k).padding(.trailing, 9 * k)
                        .frame(maxHeight: .infinity).contentShape(Rectangle())
                }
            }
            opens(row) {
                HStack(spacing: 8 * k) {
                    Text(row.text).font(font(size, false)).foregroundStyle(paint.text).lineLimit(lines)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if detail && !row.detail.isEmpty {
                        words(row.detail, 14, soft: true, strong: false).layoutPriority(1)
                    }
                }
                .frame(maxHeight: .infinity)
            }
        }
    }

    @ViewBuilder private func image(_ picture: MemberCard.Picture, alignment: Alignment = .center) -> some View {
        if let data = pictures[picture.key], let image = UIImage(data: data) {
            Color.clear.overlay(alignment: alignment) {
                if #available(iOS 18.0, *) {
                    Image(uiImage: image).resizable().widgetAccentedRenderingMode(.accentedDesaturated).scaledToFill()
                } else {
                    Image(uiImage: image).resizable().scaledToFill()
                }
            }
            .clipped()
        }
    }

    private func has(_ picture: MemberCard.Picture) -> Bool {
        pictures[picture.key] != nil
    }

    private func face(_ picture: MemberCard.Picture, _ size: CGFloat, on ground: Color) -> some View {
        Group {
            if has(picture) {
                image(picture)
            } else {
                Text(picture.initials).font(font(size * 0.4)).foregroundStyle(paint.text)
                    .minimumScaleFactor(0.6).lineLimit(1)
                    .frame(maxWidth: .infinity, maxHeight: .infinity).background(ground)
            }
        }
        .frame(width: size * k, height: size * k).clipShape(Circle())
        .accessibilityHidden(true)
    }

    private func dots(_ dots: MemberCard.Dots, row: Int, size: CGFloat, gap: CGFloat = 5) -> some View {
        VStack(alignment: .leading, spacing: gap * k) {
            ForEach(0..<max(1, dots.total / row), id: \.self) { line in
                HStack(spacing: gap * k) {
                    ForEach(0..<row, id: \.self) { i in
                        let lit = line * row + i >= dots.total - dots.lit
                        Circle().fill(lit ? paint.accent : paint.dim).frame(width: size * k, height: size * k)
                            .widgetAccentable(lit)
                    }
                }
            }
        }
        .accessibilityHidden(true)
    }

    // MARK: The largest text

    private var plain: some View {
        let parts = card.answer.split(separator: " ", maxSplits: 1).map(String.init)
        let figure = parts.count == 2 && parts[0].allSatisfy(\.isNumber)
        return padded(13, 14, 13) {
            if card.drawing != .paper, card.labelTail.isEmpty, card.labelUntil == nil {
                words(card.label, 15, soft: true, strong: false, lines: 2)
            } else if card.drawing != .paper {
                label
            }
            if card.drawing == .paper {
                ViewThatFits(in: .vertical) {
                    written(21)
                    written(18)
                    written(16)
                    fading(16)
                }
            } else if figure {
                words(parts[0], small ? 47 : 44, tight: -1.5)
                words(parts[1], 17)
            } else if card.answerUntil != nil {
                counting(card.answer, until: card.answerUntil, 34, tight: -0.8)
            } else if !card.answer.isEmpty {
                words(card.answer, small ? 21 : 24, tight: -0.3, lines: 4)
            }
            let several = !small && !card.rows.isEmpty
            if several {
                if !card.note.isEmpty { words(card.note, 14, soft: true, strong: false, lines: 2) }
                let foot: CGFloat = plainButton == nil ? 0 : 10 * k
                mostRows.frame(maxHeight: .infinity, alignment: .bottomLeading)
                    .padding(.top, 10 * k).padding(.bottom, foot)
            } else {
                Spacer(minLength: 4 * k)
            }
            if let action = plainButton {
                button(action, height: 44)
            } else if several {
                EmptyView()
            } else if let first = card.rows.first(where: \.main) ?? card.rows.first {
                words(first.text, 15, lines: 2)
            } else if !card.note.isEmpty {
                words(card.note, 14, soft: true, strong: false, lines: 2)
            }
        }
    }

    /// As many whole rows as there is room for.
    private var mostRows: some View {
        let counts: [Int] = (1...card.rows.count).reversed()
        return ViewThatFits(in: .vertical) {
            ForEach(counts, id: \.self) { (count: Int) in
                firstRows(count)
            }
            if plainButton == nil {
                words(card.rows[0].text, 15, lines: 2)
            } else {
                Color.clear.frame(height: 1)
            }
        }
    }

    private var plainButton: MemberCard.Action? {
        guard let action = card.button else { return nil }
        return action.icon != "Plus" || card.drawing == .level ? action : nil
    }

    private var large: Bool { card.size == 3 }

    private func firstRows(_ count: Int) -> some View {
        VStack(alignment: .leading, spacing: (large ? 16 : 10) * k) {
            ForEach(0..<count, id: \.self) { (i: Int) in
                bigRow(card.rows[i])
            }
        }
    }

    private func bigRow(_ row: MemberCard.Row) -> some View {
        VStack(alignment: .leading, spacing: 8 * k) {
            HStack(spacing: 10 * k) {
                if !row.main, let action = row.button, action.icon == "Check" {
                    press(action, item: row.open) {
                        ring(26, 2.2, paint.accent).widgetAccentable()
                            .padding(9 * k).contentShape(Rectangle())
                    }
                    .padding(-9 * k)
                }
                opens(row) {
                    VStack(alignment: .leading, spacing: k) {
                        words(row.text, large ? 18 : 15, lines: 2)
                        if !row.detail.isEmpty { words(row.detail, large ? 15 : 13, soft: true, strong: false) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            if row.main { button(row.button, height: 44) }
        }
    }

    // MARK: Drawings

    private var say: some View {
        padded {
            words(card.label, 15, soft: true, strong: false, lines: 2)
            Spacer(minLength: 0)
            words(card.answer, 20, tight: -0.2, lines: 3)
        }
    }

    private var nextSmall: some View {
        padded {
            HStack(alignment: .top, spacing: 6 * k) {
                label
                Spacer(minLength: 0)
                if let picture = card.picture { face(picture, 34, on: paint.panel) }
            }
            Spacer(minLength: 0)
            counting(card.answer, until: card.answerUntil, 30, tight: -0.6)
            words(card.note, 15, soft: true, strong: false, lines: 2).padding(.top, 2 * k)
        }
    }

    private var nextWide: some View {
        HStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 0) {
                label
                words(card.answer, 24, tight: -0.3, lines: 2).padding(.top, 3 * k)
                Spacer(minLength: 0)
                button(card.button)
            }
            .padding(inset(16, 16, 16, 14))
            .frame(width: 172 * k, alignment: .topLeading).frame(maxHeight: .infinity, alignment: .topLeading)
            .background(paint.panel)
            VStack(alignment: .leading, spacing: 0) {
                ForEach(card.rows.indices, id: \.self) { i in
                    if i > 0 { Spacer(minLength: 2 * k) }
                    near(card.rows[i])
                }
            }
            .padding(inset(17, 16, 14, 14))
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
    }

    private func near(_ row: MemberCard.Row) -> some View {
        opens(row) {
            HStack(alignment: .top, spacing: 8 * k) {
                icon(row.icon, 16, paint.accent).padding(.top, k).widgetAccentable()
                words(row.text, 14, strong: false, lines: 2).frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private var countSmall: some View {
        padded {
            label
            answer(small ? 34 : 40)
            if !card.note.isEmpty { words(card.note, 15, soft: true, strong: false).padding(.top, 2 * k) }
            Spacer(minLength: 0)
            if let left = card.dots {
                if small { dots(left, row: 9, size: 9) } else { dots(left, row: 18, size: 11, gap: 6) }
            }
        }
    }

    private var countWide: some View {
        HStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 0) {
                label
                answer(32)
                if !card.note.isEmpty { words(card.note, 15, soft: true, strong: false).padding(.top, 2 * k) }
                Spacer(minLength: 0)
                if let left = card.dots { dots(left, row: 12, size: 7) }
            }
            .padding(16 * k)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            VStack(alignment: .leading, spacing: 0) {
                words(card.heading, 15).padding(.leading, 12 * k)
                Spacer(minLength: 0)
                ForEach(card.rows.indices, id: \.self) { i in
                    todo(card.rows[i], 15, edge: 12).frame(height: 32 * k)
                }
            }
            .padding(inset(13, 0, 6, 10))
            .frame(width: 140 * k, alignment: .topLeading).frame(maxHeight: .infinity, alignment: .topLeading)
            .background(paint.panel, in: RoundedRectangle(cornerRadius: 16 * k))
            .padding(inset(10, 0, 10, 10))
        }
    }

    private var birthday: some View {
        ZStack(alignment: .topLeading) {
            if let picture = card.picture {
                Group {
                    if has(picture) {
                        face(picture, 92, on: paint.panel).offset(x: 10 * k * way, y: 10 * k)
                    } else {
                        Text(picture.initials).font(font(78)).tracking(-3 * k).foregroundStyle(paint.dim)
                            .fixedSize().frame(height: 78 * k).padding(inset(0, 0, 8, 14))
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
                .accessibilityHidden(true)
            }
            padded {
                label
                answer(32)
            }
        }
    }

    private var list: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8 * k) {
                words(card.label, 17)
                if small { Spacer(minLength: 0) }
                words(card.answer, 17, soft: true).layoutPriority(1)
                if !small { Spacer(minLength: 0) }
                if let action = card.button { plus(action) }
            }
            .frame(height: 21 * k).padding(.horizontal, 16 * k)
            if card.rows.isEmpty {
                Spacer(minLength: 0)
                words(card.note, 20, tight: -0.2).padding(.horizontal, 16 * k)
            } else if small {
                ViewThatFits(in: .horizontal) {
                    rows(32)
                    rows(52, most: 2, lines: 2)
                }
                .padding(.top, 10 * k)
                Spacer(minLength: 0)
            } else {
                Spacer(minLength: 0)
                rows(30)
                if !card.more.isEmpty {
                    words(card.more, 14, soft: true, strong: false).padding(.leading, 45 * k)
                }
            }
        }
        .padding(inset(small ? 16 : 15, 0, small && !card.rows.isEmpty ? 6 : 11, 0))
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private func rows(_ height: CGFloat, most: Int = 3, lines: Int = 1) -> some View {
        VStack(spacing: 0) {
            ForEach(card.rows.indices.prefix(most), id: \.self) { i in
                todo(card.rows[i], 16, edge: 16, detail: !small, lines: lines).frame(height: height * k)
            }
        }
        .padding(.trailing, 14 * k)
    }

    private func plus(_ action: MemberCard.Action) -> some View {
        press(action) {
            icon(action.icon, 18, paint.onButton, 2.6)
                .frame(width: 36 * k, height: 36 * k).background(paint.button, in: Circle())
                .widgetAccentable()
                .padding(5 * k).contentShape(Rectangle())
        }
        .padding(-5 * k)
    }

    private var level: some View {
        ZStack(alignment: .bottom) {
            GeometryReader { space in
                Wave().fill(paint.panel)
                    .frame(height: space.size.height * CGFloat(card.percent) / 100 + 8 * k)
                    .frame(maxHeight: .infinity, alignment: .bottom)
                    .flipsForRightToLeftLayoutDirection(true)
            }
            .accessibilityHidden(true)
            padded {
                label
                answer(32)
                Spacer(minLength: 0)
                button(card.button)
            }
        }
    }

    /// Every dose of the day has its place. Without a button the pills take its room.
    private var medicines: some View {
        let count = CGFloat(max(1, card.doses.count))
        let grow = card.button == nil ? 1.5 : 1
        let wide = min(36 * grow, (126 - 6 * (count - 1)) / count)
        let high = min(18 * grow, wide * 0.66)
        return padded {
            label
            answer(22, -0.3).padding(.top, k)
            Spacer(minLength: 0)
            HStack(spacing: 0) {
                ForEach(card.doses.indices, id: \.self) { i in
                    if i > 0 { Spacer(minLength: 0) }
                    VStack(spacing: 2 * k) {
                        DosePill(state: card.doses[i].state, paint: paint, flat: flat, k: k * high / 20)
                            .frame(width: wide * k, height: high * k)
                        words(card.doses[i].label, 12 * min(grow, 1.2), soft: true, strong: false)
                            .frame(width: (wide + 6) * k).padding(.horizontal, -3 * k)
                    }
                }
                if card.doses.count == 1 { Spacer(minLength: 0) }
            }
            .accessibilityHidden(true)
            Spacer(minLength: 0)
            button(card.button)
        }
    }

    private var ring: some View {
        ZStack {
            Circle().stroke(paint.dim, lineWidth: 14 * k)
            Circle().trim(from: 0, to: CGFloat(card.percent) / 100)
                .stroke(paint.accent, style: StrokeStyle(lineWidth: 14 * k, lineCap: .round))
                .rotationEffect(.degrees(-90)).widgetAccentable()
            VStack(spacing: 0) {
                answer(24, 0)
                words(card.label, 13, soft: true, strong: false)
                if !card.note.isEmpty { words(card.note, 12, soft: true, strong: false) }
            }
            .frame(width: 88 * k)
        }
        .frame(width: 112 * k, height: 112 * k)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityHidden(true)
    }

    private func bars(_ width: CGFloat, labels: Bool) -> some View {
        DayBars(
            bars: card.bars, paint: paint, font: font(12, false), strongFont: font(12),
            labelHeight: labels ? 18 * k : 0, width: width * k
        )
    }

    private var sleep: some View {
        ZStack(alignment: .topTrailing) {
            moon(17, stars: [(-40, -10, 1.6), (16, 32, 1.6)]).padding(inset(17, 0, 0, 15))
            padded {
                label
                answer(30, -0.7)
                Spacer(minLength: 0)
                bars(13, labels: false).frame(height: 56 * k)
            }
        }
    }

    private var spending: some View {
        HStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 0) {
                label
                if card.answer.isEmpty {
                    words(card.note, 22, tight: -0.3, lines: 3).padding(.top, 3 * k)
                } else {
                    answer(32)
                    Spacer(minLength: 0)
                    words(card.note, 14, soft: true, strong: false, lines: 2)
                }
            }
            .padding(inset(16, 16, 16, 0))
            .frame(width: 150 * k, alignment: .topLeading).frame(maxHeight: .infinity, alignment: .topLeading)
            Spacer(minLength: 0)
            bars(17, labels: true).frame(width: 164 * k, height: 118 * k)
                .frame(maxHeight: .infinity, alignment: .bottom)
                .padding(inset(0, 0, 14, 16))
        }
    }

    private var touch: some View {
        padded {
            HStack(spacing: 10 * k) {
                if let picture = card.picture { face(picture, 42, on: paint.panel) }
                ViewThatFits(in: .horizontal) {
                    words(card.label, 20)
                    words(card.label, 17)
                    words(card.label, 17, lines: 2)
                }
            }
            words(card.note, 14, soft: true, strong: false, lines: 2).padding(.top, 6 * k)
            Spacer(minLength: 0)
            button(card.button)
        }
    }

    private var photo: some View {
        ZStack(alignment: .bottom) {
            if let picture = card.picture { image(picture).accessibilityHidden(true) }
            if !card.label.isEmpty {
                named(15, strong: true)
                    .foregroundStyle(flat ? Color.primary : .white)
                    .padding(inset(12, 16, 13, 16))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(flat ? paint.panel : Color(CentraidAsset.surfaceTile))
            }
        }
    }

    private var note: some View {
        ZStack(alignment: .bottomTrailing) {
            Fold(under: true).fill(paint.bar).frame(width: 40 * k, height: 40 * k)
                .flipsForRightToLeftLayoutDirection(true)
            Fold(under: false).fill(paint.panel).frame(width: 40 * k, height: 40 * k)
                .flipsForRightToLeftLayoutDirection(true)
            padded(16, 16, small ? 40 : 16) {
                ViewThatFits(in: .vertical) {
                    written(20)
                    written(18)
                    written(16)
                    written(14)
                    fading(14)
                }
                .padding(.trailing, small ? 0 : 24 * k)
            }
        }
    }

    /// The start of a note that is too long: it fades out at the end of the paper.
    private func fading(_ size: CGFloat) -> some View {
        Color.clear.overlay(alignment: .topLeading) { written(size) }.clipped()
            .mask(LinearGradient(
                stops: [.init(color: .black, location: 0.78), .init(color: .clear, location: 1)],
                startPoint: .top, endPoint: .bottom
            ))
    }

    private func written(_ size: CGFloat) -> some View {
        Text(card.answer).font(font(size)).tracking(-0.2 * k)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityHidden(true)
    }

    private var document: some View {
        let foot: CGFloat = flat ? 0 : 10 * k
        let page = UnevenRoundedRectangle(
            topLeadingRadius: 10 * k, bottomLeadingRadius: foot, bottomTrailingRadius: foot, topTrailingRadius: 10 * k
        )
        return VStack(spacing: 0) {
            ZStack(alignment: .top) {
                page.fill(flat ? paint.panel : .white)
                if let picture = card.picture, has(picture) {
                    image(picture, alignment: .top)
                } else {
                    blankPage
                }
            }
            .clipShape(page)
            .overlay {
                if card.quiet, !flat { page.stroke(paint.panel, lineWidth: 1.5 * k) }
            }
            .padding(inset(18, 20, 0, 20)).padding(.bottom, -foot)
            .accessibilityHidden(true)
            words(card.label, 15, lines: 2)
                .padding(inset(11, 16, 12, 16))
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(paint.panel)
        }
    }

    private var blankPage: some View {
        VStack(alignment: .leading, spacing: 7 * k) {
            Capsule().fill(.gray).frame(width: 58 * k, height: 9 * k)
            ForEach(0..<4, id: \.self) { i in
                Capsule().fill(.gray.opacity(0.25)).frame(width: (i == 3 ? 60 : 94) * k, height: 5 * k)
            }
        }
        .padding(12 * k).frame(maxWidth: .infinity, alignment: .leading)
    }

    private func moon(_ radius: CGFloat, stars: [(CGFloat, CGFloat, CGFloat)]) -> some View {
        Moon().fill(paint.accent).frame(width: radius * 2 * k, height: radius * 2 * k)
            .widgetAccentable()
            .overlay {
                ForEach(stars.indices, id: \.self) { i in
                    Circle().fill(paint.soft).frame(width: stars[i].2 * 2 * k, height: stars[i].2 * 2 * k)
                        .offset(x: stars[i].0 * k, y: stars[i].1 * k)
                }
            }
            .flipsForRightToLeftLayoutDirection(true)
            .accessibilityHidden(true)
    }

    // MARK: My day

    private var day: some View {
        ZStack(alignment: .topTrailing) {
            switch card.sky {
            case .sun:
                Circle().fill(paint.panel).frame(width: 80 * k, height: 80 * k)
                    .padding(inset(26, 0, 0, 22)).accessibilityHidden(true)
            case .moon:
                moon(26, stars: [(-60, -18, 2), (-40, 34, 2), (32, 46, 2)]).padding(inset(26, 0, 0, 26))
            case .none: EmptyView()
            }
            padded(18) {
                switch card.sky {
                case .sun: answer(26, -0.5)
                case .moon: answer(30, -0.7)
                case .none: counting(card.answer, until: card.answerUntil, 46, tight: -1.4)
                }
                words(card.note, 15, soft: true, strong: false, lines: 2).padding(.top, 2 * k)
                    .frame(maxWidth: card.sky == .none ? .infinity : 200 * k, alignment: .leading)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 4 * k)
                if let ribbon = card.ribbon {
                    DayRibbon(ribbon: ribbon, paint: paint, font: font(12, false), k: k, way: way)
                        .frame(height: 40 * k).padding(.bottom, 8 * k)
                }
                ForEach(card.rows.indices, id: \.self) { i in
                    if card.rows[i].main {
                        mainRow(card.rows[i]).fixedSize(horizontal: false, vertical: true)
                    } else {
                        dayRow(card.rows[i]).padding(.top, (i == 1 ? 12 : 9) * k)
                    }
                }
            }
        }
    }

    private func pair(_ row: MemberCard.Row, _ size: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: k) {
            words(row.text, size)
            if !row.detail.isEmpty { words(row.detail, 14, soft: true, strong: false) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func mainRow(_ row: MemberCard.Row) -> some View {
        HStack(spacing: 11 * k) {
            opens(row) {
                HStack(spacing: 11 * k) {
                    if let picture = row.picture { face(picture, 44, on: paint.ground) }
                    pair(row, 18)
                }
            }
            button(row.button, height: 40, wide: false)
        }
        .padding(12 * k)
        .background(paint.panel, in: RoundedRectangle(cornerRadius: 18 * k))
    }

    private func dayRow(_ row: MemberCard.Row) -> some View {
        let tick = row.button?.icon == "Check"
        return HStack(spacing: 11 * k) {
            if tick, let action = row.button {
                press(action, item: row.open) {
                    ring(28, 2.2, paint.accent).widgetAccentable()
                        .padding(8 * k).contentShape(Rectangle())
                }
                .padding(-4 * k)
            } else if let picture = row.picture {
                face(picture, 36, on: paint.panel)
            } else {
                icon(row.icon, 19, paint.accent, 2.2).widgetAccentable()
                    .frame(width: 36 * k, height: 36 * k).background(paint.panel, in: Circle())
            }
            opens(row) { pair(row, 16) }
            if !tick { button(row.button, height: 34, wide: false) }
        }
        .frame(height: 38 * k)
    }

    // MARK: This week and a mix

    private var table: some View {
        padded {
            HStack(spacing: 8 * k) {
                words(card.label, 17)
                Spacer(minLength: 0)
                button(card.button, height: 34, wide: false).fixedSize()
            }
            .frame(height: 21 * k)
            if card.size == 3 { Spacer().frame(height: 14 * k) } else { Spacer(minLength: 0) }
            ForEach(card.rows.indices, id: \.self) { i in
                opens(card.rows[i]) { dated(card.rows[i]) }
            }
            if !card.more.isEmpty {
                words(card.more, 14, soft: true, strong: false).padding(.leading, 84 * k)
            }
        }
    }

    private func dated(_ row: MemberCard.Row) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10 * k) {
            words(row.detail, 15, soft: true, strong: false).frame(width: 74 * k, alignment: .leading)
            words(row.text, 15).frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(height: (card.size == 3 ? 31 : 27) * k)
    }
}

private struct DosePill: View {
    let state: MemberCard.DoseState
    let paint: WidgetPaint
    let flat: Bool
    let k: CGFloat

    var body: some View {
        switch state {
        case .taken:
            Capsule().fill(flat ? paint.bar : paint.text)
                .overlay {
                    CentraidIconView(
                        iconKey: "Check", tint: flat ? paint.text : paint.ground, size: 15 * k, strokeWidth: 2.2 * k
                    )
                }
        case .now:
            Capsule().fill(paint.accent)
                .overlay {
                    HStack(spacing: 0) {
                        Color.clear
                        flat ? paint.bar : paint.text
                    }
                }
                .clipShape(Capsule()).widgetAccentable()
        case .later, .due:
            let tint = state == .due ? paint.accent : paint.bar
            Capsule().strokeBorder(tint, lineWidth: 1.8 * k)
                .overlay { Rectangle().fill(tint).frame(width: 1.8 * k) }
                .widgetAccentable(state == .due)
        case .skipped:
            Capsule().strokeBorder(paint.bar, lineWidth: 1.8 * k)
                .overlay { Capsule().fill(paint.bar).frame(width: 12 * k, height: 2.2 * k) }
        }
    }
}

/// The day from 06:00 to 22:00: what is planned, and now.
private struct DayRibbon: View {
    let ribbon: MemberCard.Ribbon
    let paint: WidgetPaint
    let font: Font
    let k: CGFloat
    let way: CGFloat

    var body: some View {
        GeometryReader { space in
            let width = space.size.width
            ZStack(alignment: .topLeading) {
                Capsule().fill(paint.dim).frame(width: width, height: 10 * k).offset(y: 8 * k)
                ForEach(ribbon.events.indices, id: \.self) { i in
                    let start = at(ribbon.events[i][0], width)
                    let long = at(ribbon.events[i][1], width) - start
                    Capsule().fill(paint.soft).frame(width: max(10 * k, long), height: 10 * k)
                        .offset(x: start * way, y: 8 * k)
                }
                if let now = ribbon.now {
                    Capsule().fill(paint.accent).frame(width: 4 * k, height: 22 * k)
                        .offset(x: (at(now, width) - 2 * k) * way, y: 2 * k).widgetAccentable()
                }
                ForEach(ribbon.hours.indices, id: \.self) { i in
                    Text(ribbon.hours[i]).font(font).foregroundStyle(paint.soft).fixedSize()
                        .frame(width: 24 * k, height: 14 * k)
                        .offset(x: (at(125 + 250 * i, width) - 12 * k) * way, y: 25 * k)
                }
            }
        }
        .accessibilityHidden(true)
    }

    private func at(_ thousandth: Int, _ width: CGFloat) -> CGFloat {
        width * CGFloat(thousandth) / 1000
    }
}

private struct Wave: Shape {
    func path(in rect: CGRect) -> Path {
        let w = rect.width / 158
        func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x * w, y: y * w) }
        return Path { path in
            path.move(to: point(0, 10))
            path.addCurve(to: point(58, 8), control1: point(20, 0), control2: point(38, 0))
            path.addCurve(to: point(118, 8), control1: point(78, 16), control2: point(98, 16))
            path.addCurve(to: point(158, 6), control1: point(138, 0), control2: point(148, 2))
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
            path.addLine(to: CGPoint(x: 0, y: rect.maxY))
            path.closeSubpath()
        }
    }
}

/// The turned corner of a page: what shows under it, then the folded flap.
private struct Fold: Shape {
    let under: Bool

    func path(in rect: CGRect) -> Path {
        Path { path in
            if under {
                path.move(to: CGPoint(x: rect.maxX, y: rect.minY))
                path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
                path.addLine(to: CGPoint(x: rect.minX, y: rect.maxY))
            } else {
                let round = rect.width * 0.3
                path.move(to: CGPoint(x: rect.minX, y: rect.maxY))
                path.addLine(to: CGPoint(x: rect.minX, y: rect.minY + round))
                path.addQuadCurve(
                    to: CGPoint(x: rect.minX + round, y: rect.minY), control: CGPoint(x: rect.minX, y: rect.minY)
                )
                path.addLine(to: CGPoint(x: rect.maxX, y: rect.minY))
            }
            path.closeSubpath()
        }
    }
}

private struct Moon: Shape {
    func path(in rect: CGRect) -> Path {
        let r = rect.width / 2
        let side = r * 1.77
        let bite = CGRect(x: rect.midX - r * 0.47 - side / 2, y: rect.midY - r * 0.3 - side / 2, width: side, height: side)
        return Path(ellipseIn: rect).subtracting(Path(ellipseIn: bite))
    }
}
