import SwiftUI

extension MemberCard {
    init?(_ source: Centraid_Core_V1_MemberWidgetCard, owner: String, photos: [String: Data]) {
        guard (1...3).contains(source.size.rawValue), source.lines.count <= 6 else { return nil }
        func action(_ a: Centraid_Core_V1_MemberWidgetButton) -> Action {
            Action(text: a.text, spoken: a.spoken, token: a.token, opensApp: a.opensApp)
        }
        var lines: [Line] = []
        for row in source.lines {
            guard let style = Style(rawValue: row.style.rawValue), !row.hasPercent || row.percent <= 100 else { return nil }
            lines.append(Line(
                style: style, icon: row.icon, text: row.text, detail: row.detail, unit: row.unit, spoken: row.spoken,
                percent: row.hasPercent ? Int(row.percent) : nil,
                thumbnail: style == .photo ? photos[row.photoID] : nil,
                open: row.openToken, button: row.hasButton ? action(row.button) : nil
            ))
        }
        self.init(
            selection: owner.isEmpty ? "" : owner + "/" + source.id, size: source.size.rawValue,
            title: source.title, subtitle: source.subtitle, spoken: source.spoken, lines: lines,
            more: source.more, open: source.openToken, button: source.hasButton ? action(source.button) : nil,
            refresh: source.refreshAtMs
        )
    }

    @MainActor static func thumbnails(_ locations: [String: PhotoContentLocation]) async -> [String: Data] {
        var photos: [String: Data] = [:]
        for (id, location) in locations {
            guard !Task.isCancelled else { return [:] }
            var image: UIImage?
            if let asset = location.assetIdentifier {
                image = await ImageCache.shared.image(forAsset: asset, targetEdge: 320)
            }
            if image == nil, let path = location.path {
                image = await ImageCache.shared.image(at: path)
            }
            if let image, let small = await image.byPreparingThumbnail(ofSize: CGSize(width: 384, height: 384)),
               let bytes = small.jpegData(compressionQuality: 0.78), bytes.count <= 128 * 1024 {
                photos[id] = bytes
            }
        }
        return photos
    }
}

struct MemberPreview: View {
    let source: Centraid_Core_V1_MemberWidgetCard
    @Environment(\.roomPhotoPaths) private var photoPaths
    @State private var photos: [String: Data] = [:]

    var body: some View {
        if let card = MemberCard(source, owner: "", photos: photos) {
            let ids = source.lines.map(\.photoID).filter { !$0.isEmpty }
            MemberCardView(card: card)
                .frame(maxWidth: card.size == 1 ? 158 : 338)
                .frame(height: card.size == 3 ? 354 : 158)
                .background(WidgetPalette.page).clipShape(.rect(cornerRadius: 22))
                .frame(maxWidth: .infinity)
                .allowsHitTesting(false)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(Text(card.spoken))
                .task(id: ids) {
                    photos = [:]
                    guard !ids.isEmpty, let photoPaths else { return }
                    let pictures = await MemberCard.thumbnails(photoPaths(ids))
                    if !Task.isCancelled { photos = pictures }
                }
        }
    }
}
