import SwiftUI

extension MemberCard {
    init?(_ source: Centraid_Core_V1_MemberWidgetCard, owner: String) {
        guard (1...3).contains(source.size.rawValue), let drawing = Drawing(rawValue: source.drawing.rawValue),
              let sky = Sky(rawValue: source.sky.rawValue), source.rows.count <= 12, source.bars.count <= 31,
              source.percent <= 100, source.dots.total <= 60, source.dots.lit <= source.dots.total
        else { return nil }
        var doses: [Dose] = []
        for dose in source.doses {
            guard let state = DoseState(rawValue: dose.state.rawValue) else { return nil }
            doses.append(Dose(label: dose.label, state: state))
        }
        self.init(
            selection: owner.isEmpty ? "" : owner + "/" + source.id, size: source.size.rawValue, drawing: drawing,
            ground: source.ground, quiet: source.tone != .color, sky: sky,
            label: source.label, answer: source.answer, note: source.note,
            labelTail: source.labelTail, labelUntil: Self.moment(source.labelUntilMs), answerUntil: Self.moment(source.answerUntilMs),
            heading: source.heading, picture: source.hasPicture ? Self.picture(source.picture) : nil,
            percent: Int(source.percent),
            dots: source.hasDots ? Dots(lit: Int(source.dots.lit), total: Int(source.dots.total)) : nil,
            bars: source.bars.map { bar in
                DayBar(value: bar.value == 0 ? nil : Double(bar.value) / 100, label: bar.label, now: bar.now)
            },
            doses: doses, ribbon: source.hasRibbon ? Self.ribbon(source.ribbon) : nil,
            rows: source.rows.map(Self.row), more: source.more, spoken: source.spoken, open: source.openToken,
            button: source.hasButton ? Self.action(source.button) : nil,
            refresh: source.refreshAtMs, from: source.fromMs
        )
    }

    private static func moment(_ ms: Int64) -> Date? {
        ms > 0 ? Date(timeIntervalSince1970: Double(ms) / 1000) : nil
    }

    private static func action(_ a: Centraid_Core_V1_MemberWidgetButton) -> Action {
        Action(text: a.text, icon: a.icon, spoken: a.spoken, token: a.token, opensApp: a.opensApp)
    }

    private static func picture(_ p: Centraid_Core_V1_MemberWidgetPicture) -> Picture {
        Picture(key: p.photoID.isEmpty ? p.hash : p.photoID, initials: p.initials)
    }

    private static func row(_ r: Centraid_Core_V1_MemberWidgetRow) -> Row {
        Row(
            text: r.text, detail: r.detail, icon: r.icon, picture: r.hasPicture ? picture(r.picture) : nil,
            main: r.main, spoken: r.spoken, open: r.openToken, button: r.hasButton ? action(r.button) : nil
        )
    }

    private static func ribbon(_ r: Centraid_Core_V1_MemberWidgetRibbon) -> Ribbon {
        Ribbon(
            events: r.events.map { [Int($0.start), Int($0.end)] }, now: r.hasNow ? Int(r.now) : nil, hours: r.hours
        )
    }
}

/// The pictures widgets show, each once and no larger than its tile.
struct WidgetPictures {
    private struct Wanted {
        var hash = ""
        var media = ""
        var edge: CGFloat = 0
    }

    private var wanted: [String: Wanted] = [:]
    var keys: [String] { wanted.keys.sorted() }

    init(_ cards: [Centraid_Core_V1_MemberWidgetCard]) {
        for card in cards {
            let edge: CGFloat = card.drawing == .photo ? (card.size == .small ? 512 : 1024) : card.drawing == .page ? 480 : 288
            for picture in [card.picture] + card.rows.map(\.picture) {
                let key = picture.photoID.isEmpty ? picture.hash : picture.photoID
                guard !key.isEmpty else { continue }
                let old = wanted[key]?.edge ?? 0
                wanted[key] = Wanted(hash: picture.hash, media: picture.mediaType, edge: max(edge, old))
            }
        }
    }

    @MainActor func load(
        photos: ([String]) async -> [String: PhotoContentLocation], file: (String) async -> String?
    ) async -> [String: Data] {
        let drawn = wanted.filter { $0.value.hash.isEmpty || $0.value.media.hasPrefix("image/") }
        let places = await photos(drawn.keys.sorted())
        var made: [String: Data] = [:]
        for (key, want) in wanted {
            guard !Task.isCancelled else { return [:] }
            var image: UIImage?
            if let asset = places[key]?.assetIdentifier {
                image = await ImageCache.shared.image(forAsset: asset, targetEdge: want.edge)
            }
            if image == nil, let path = places[key]?.path {
                image = await ImageCache.shared.image(at: path)
            }
            if image == nil, !want.hash.isEmpty, want.media.hasPrefix("image/") || want.media == "application/pdf",
               let path = await file(want.hash) {
                image = await ImageCache.shared.image(at: path)
            }
            if let image, let bytes = await Self.small(image, want.edge) { made[key] = bytes }
        }
        return made
    }

    private static func small(_ image: UIImage, _ edge: CGFloat) async -> Data? {
        let long = max(image.size.width, image.size.height) * image.scale
        guard long > 0 else { return nil }
        let shrink = min(1, edge / long) * image.scale
        let size = CGSize(width: image.size.width * shrink, height: image.size.height * shrink)
        guard let made = await image.byPreparingThumbnail(ofSize: size) else { return nil }
        let bytes = made.jpegData(compressionQuality: 0.78)
        return bytes.flatMap { $0.count <= 512 * 1024 ? $0 : nil }
    }
}

/// One widget as it will stand on the Home Screen, which it is not yet: nothing in it can be tapped.
private struct StillWidget: View {
    let card: MemberCard
    let pictures: [String: Data]
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let paint = WidgetPaint(ground: card.ground, quiet: card.quiet, dark: scheme == .dark)
        MemberCardView(card: card, pictures: pictures)
            .frame(width: card.size == 1 ? 158 : 338, height: card.size == 3 ? 354 : 158)
            .background(paint.ground).clipShape(.rect(cornerRadius: 24, style: .continuous))
            .allowsHitTesting(false)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(Text(card.spoken))
    }
}

/// Loads the pictures of every card in the block together.
private struct WithPictures<Content: View>: View {
    let cards: [Centraid_Core_V1_MemberWidgetCard]
    @ViewBuilder let content: ([String: Data]) -> Content
    @Environment(\.roomPhotoPaths) private var photoPaths
    @Environment(\.roomDocumentFile) private var documentFile
    @State private var pictures: [String: Data] = [:]

    var body: some View {
        let wanted = WidgetPictures(cards)
        content(pictures).task(id: wanted.keys) {
            guard !wanted.keys.isEmpty, let photoPaths, let documentFile else { return }
            let found = await wanted.load(photos: photoPaths, file: documentFile)
            if !Task.isCancelled { pictures = found }
        }
    }
}

/// The widget being made, on a wallpaper that runs up behind the page's title.
struct MemberPreview: View {
    let source: Centraid_Core_V1_MemberWidgetCard

    var body: some View {
        if let card = MemberCard(source, owner: "") {
            WithPictures(cards: [source]) { StillWidget(card: card, pictures: $0) }
                .padding(.top, 14).padding(.bottom, 50)
                .frame(maxWidth: .infinity)
                .background(alignment: .bottom) {
                    WidgetWall().padding(.top, -480).accessibilityHidden(true)
                }
                .overlay(alignment: .bottom) {
                    UnevenRoundedRectangle(topLeadingRadius: 28, topTrailingRadius: 28, style: .continuous)
                        .fill(Surface.page).frame(height: 24)
                }
        }
    }
}

/// The widgets to choose from. Two small ones share a row.
struct MemberGallery: View {
    let gallery: Centraid_Core_V1_RoomWidgetGallery
    let onTap: (String) -> Void

    private var rows: [[Centraid_Core_V1_RoomWidgetTile]] {
        var rows: [[Centraid_Core_V1_RoomWidgetTile]] = []
        var alone: Int?
        for tile in gallery.tiles {
            if tile.card.size == .small, let row = alone {
                rows[row].append(tile)
                alone = nil
            } else {
                alone = tile.card.size == .small ? rows.count : alone
                rows.append([tile])
            }
        }
        return rows
    }

    var body: some View {
        WithPictures(cards: gallery.tiles.map(\.card)) { pictures in
            VStack(alignment: .leading, spacing: 16) {
                ForEach(rows, id: \.first?.selectorID) { row in
                    HStack(spacing: 22) {
                        ForEach(row, id: \.selectorID) { tile in
                            if let card = MemberCard(tile.card, owner: "") {
                                Button { onTap(tile.selectorID) } label: {
                                    StillWidget(card: card, pictures: pictures)
                                }
                                .buttonStyle(.plain)
                                .contentShape(.rect(cornerRadius: 24))
                                .accessibilityIdentifier(tile.selectorID)
                            }
                        }
                    }
                }
            }
            .frame(width: 338, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
    }
}

/// Hills at morning, or at night.
private struct WidgetWall: View {
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let night = scheme == .dark
        ZStack(alignment: .bottom) {
            Color(paper: night ? 0x1B2B33 : 0xBFD3D6)
            Hills(near: false).fill(Color(paper: night ? 0x24404A : 0x8FB0B0)).frame(height: 230)
            Hills(near: true).fill(Color(paper: night ? 0x17303A : 0x5E8786)).frame(height: 110)
        }
    }
}

private struct Hills: Shape {
    let near: Bool

    func path(in rect: CGRect) -> Path {
        let w = rect.width / 390
        func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: rect.minX + x * w, y: rect.minY + y) }
        return Path { path in
            if near {
                path.move(to: point(0, 50))
                path.addCurve(to: point(220, 56), control1: point(80, 0), control2: point(150, 20))
                path.addCurve(to: point(390, 36), control1: point(290, 92), control2: point(330, 76))
            } else {
                path.move(to: point(0, 100))
                path.addCurve(to: point(170, 70), control1: point(60, 40), control2: point(110, 30))
                path.addCurve(to: point(390, 30), control1: point(230, 110), control2: point(290, 110))
            }
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
            path.addLine(to: CGPoint(x: rect.minX, y: rect.maxY))
            path.closeSubpath()
        }
    }
}
