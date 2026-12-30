import SwiftUI

/// What a mosaic resolves its pictures on: what the core says of each photo is on this phone, so
/// the pictures are asked for again when a preview or the original arrives and not otherwise.
enum PhotoCellsKey {
    static func resolve(scope: String, refs: [String], pictures: [Centraid_Core_V1_RoomThumbPicture]) -> String {
        "\(scope)|\(pictures.map { String($0.rawValue) }.joined(separator: ","))|\(refs.joined(separator: "|"))"
    }
}

typealias RoomValueChange = (String, UInt64, Centraid_Core_V1_RoomChange.OneOf_Value) -> Void

struct RoomCallbacks {
    let tap: (String) -> Void
    /// The key, the field it sends, and the count of that field's emptying.
    let send: (String, String, UInt64) -> Void
    let change: RoomValueChange
    let canvas: (Centraid_Core_V1_RoomCanvasEvent) -> Void
    let photoPaths: (@MainActor ([String]) async -> [String: PhotoContentLocation])?
    let photoTilePaths: (@MainActor ([String]) async -> [String: PhotoContentLocation])?
    let videoSource: (@MainActor (String) async -> PhotoContentLocation?)?
    let documentFile: (@MainActor (String) async -> String?)?
    let photoScope: String
    var liveClip: (@MainActor (String) async -> LivePhotoClip?)? = nil
}

enum RoomToneStyle {
    static func color(_ tone: Centraid_Core_V1_RoomTone, scheme: ColorScheme, accent: AppAccent, neutral: Color = Surface.ink) -> Color {
        switch tone {
        case .seam: return Theme.color("seam", scheme)
        case .net: return StateColor.green.text
        case .warning: return StateColor.amber.text
        case .accent: return accent.text
        case .alert: return StateColor.red.text
        case .pending: return Surface.meta
        case .neutral, .unspecified, .UNRECOGNIZED: return neutral
        }
    }

    static func badgeState(_ tone: Centraid_Core_V1_RoomTone) -> StateColor? {
        switch tone {
        case .seam, .warning: return .amber
        case .net: return .green
        case .alert: return .red
        case .neutral, .accent, .pending, .unspecified, .UNRECOGNIZED: return nil
        }
    }
}

struct RoomBlockView: View {
    @Environment(\.photoLibraryFiltered) private var photoLibraryFiltered
    let block: Centraid_Core_V1_RoomBlock
    let callbacks: RoomCallbacks

    var body: some View {
        switch block.kind {
        case .hero(let hero)?:
            RoomHeroBlock(hero: hero, onTap: callbacks.tap, onChange: callbacks.change)
        case .section(let section)?:
            RoomSectionBlock(section: section, callbacks: callbacks)
        case .row(let row)?:
            RoomRowBlock(row: row, onTap: callbacks.tap)
        case .facts(let facts)?:
            RoomFactsBlock(facts: facts, onTap: callbacks.tap, onChange: callbacks.change)
        case .tags(let tags)?:
            RoomTagsBlock(tags: tags, callbacks: callbacks)
        case .notice(let notice)?:
            RoomNoticeBlock(notice: notice)
        case .banner(let banner)?:
            RoomBannerBlock(banner: banner, onTap: callbacks.tap)
        case .form(let form)?:
            RoomFormBlock(form: form, callbacks: callbacks)
        case .choice(let choice)?:
            if choice.style == .menu {
                RoomMenuCard(choice: choice, callbacks: callbacks)
            } else {
                RoomChoiceBlock(choice: choice, callbacks: callbacks)
            }
        case .figure(let figure)?:
            RoomFigureBlock(figure: figure, onTap: callbacks.tap)
        case .prose(let prose)?:
            RoomProseBlock(prose: prose, onTap: callbacks.tap, onCanvas: callbacks.canvas)
        case .media(let media)?:
            RoomMediaBlock(media: media, onTap: callbacks.tap)
        case .progress(let progress)?:
            RoomProgressBlock(progress: progress, onTap: callbacks.tap)
        case .empty(let empty)?:
            RoomEmptyBlock(empty: empty, onTap: callbacks.tap)
        case .wall(let wall)?:
            RoomWallBlock(wall: wall, onTap: callbacks.tap)
        case .tiles(let tiles)?:
            RoomTilesBlock(tiles: tiles, onTap: callbacks.tap)
        case .widgets(let widgets)?:
            RoomWidgetsBlock(widgets: widgets, callbacks: callbacks)
        case .categoryGrid(let smart)?:
            RoomCategoryGridBlock(smart: smart, onTap: callbacks.tap)
        case .intro(let intro)?:
            RoomIntroBlock(intro: intro, onTap: callbacks.tap)
        case .photoShelves(let shelves)?:
            RoomPhotoShelvesBlock(shelves: shelves, callbacks: callbacks)
        case .docCards(let cards)?:
            RoomDocCardsBlock(cards: cards, callbacks: callbacks)
        case .actions(let pills)?:
            RoomActionsBlock(pills: pills, onTap: callbacks.tap)
        case .setup(let setup)?:
            RoomSetupBlock(setup: setup, onTap: callbacks.tap)
        case .healthMetrics(let metrics)?:
            RoomHealthMetricsBlock(metrics: metrics, onTap: callbacks.tap)
        case .month(let month)?:
            RoomMonthBlock(month: month, onTap: callbacks.tap)
        case .sets(let sets)?:
            RoomSetsBlock(sets: sets, callbacks: callbacks)
        case .trash(let trash)?:
            RoomTrashBlock(trash: trash, onTap: callbacks.tap)
        case .confirm(let confirm)?:
            RoomConfirmBlock(confirm: confirm, onTap: callbacks.tap)
        case .menu(let menu)?:
            RoomMenuBlock(menu: menu, onTap: callbacks.tap)
        case .attachments(let attachments)?:
            RoomAttachmentsBlock(attachments: attachments, onTap: callbacks.tap)
        case .says(let says)?:
            RoomSaysBlock(says: says, onTap: callbacks.tap)
        case .earlierVersions(let earlier)?:
            RoomEarlierVersionsBlock(earlier: earlier, onTap: callbacks.tap)
        case .origin(let origin)?:
            RoomOriginBlock(origin: origin, onTap: callbacks.tap)
        case .calendarGrid(let grid)?:
            CalendarGridCanvasView(grid: grid, onTap: callbacks.tap, onCanvas: callbacks.canvas)
        case .photoGrid(let grid)?:
            if grid.library {
                // A filtered list and its empty state must not overwrite the library's saved offset.
                let place = photoLibraryFiltered ? "photo-filtered" : "photo-library"
                PhotoGridCanvasView(grid: grid, callbacks: callbacks, place: place)
                    .id(place)
            } else {
                PhotoGridCanvasView(grid: grid, callbacks: callbacks)
            }
        case .noteEditor(let editor)?:
            NoteEditorCanvasView(editor: editor, onTap: callbacks.tap, onCanvas: callbacks.canvas, callbacks: callbacks)
        case .chart(let chart)?:
            ChartCanvasView(chart: chart, onCanvas: callbacks.canvas)
        case .photoCrop(let crop)?:
            PhotoEditBlock(crop: crop, callbacks: callbacks)
        case .pdfPages(let grid)?:
            RoomPdfPagesBlock(grid: grid, callbacks: callbacks)
        case .pdfPage(let page)?:
            PdfPageCanvasView(page: page, callbacks: callbacks)
        case .signature(let signature)?:
            RoomSignatureBlock(signature: signature, callbacks: callbacks)
        case .photoCircle(let circle)?:
            PhotoCircleCanvasView(circle: circle, callbacks: callbacks)
        case .made(let made)?:
            RoomMadeBlock(made: made, onTap: callbacks.tap)
        case .widgetPreview(let card)?: MemberPreview(source: card)
        case .lockerCode(let code)?:
            RoomLockerCodeBlock(code: code, onTap: callbacks.tap)
        case .chatThread(let thread)?:
            RoomChatThreadBlock(thread: thread, callbacks: callbacks)
        case nil:
            EmptyView()
        }
    }
}

struct RoomChipView: View {
    let chip: Centraid_Core_V1_RoomChip
    let onTap: (String) -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.appAccent) private var accent

    var body: some View {
        if !chip.icon.isEmpty, !chip.label.isEmpty {
            HStack(spacing: 4) {
                CentraidIconView(iconKey: chip.icon, tint: Surface.meta, size: 14)
                chipPress
            }
        } else {
            chipPress
        }
    }

    @ViewBuilder private var chipPress: some View {
        if chip.selectorID.isEmpty {
            chipBody
        } else {
            Button { onTap(chip.selectorID) } label: { chipBody }
                .buttonStyle(.plain)
                .accessibilityIdentifier(chip.selectorID)
        }
    }

    private var chipBody: some View {
        HStack(spacing: 4) {
            if let state = RoomToneStyle.badgeState(chip.tone) {
                KitBadge(label: chip.label, state: state)
            } else if chip.tone == .accent {
                Text(chip.label)
                    .kitType(.badge)
                    .kitHeld()
                    .foregroundStyle(Surface.ink)
                    .lineLimit(1)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 3)
                    .background(accent.tint ?? accent.wash(dark: scheme == .dark), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
            } else {
                Text(chip.label)
                    .kitType(.badge)
                    .kitHeld()
                    .foregroundStyle(Surface.body)
                    .lineLimit(1)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 3)
                    .background(Surface.fill, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
            }
            if !chip.removeSelectorID.isEmpty {
                Button { onTap(chip.removeSelectorID) } label: {
                    CentraidIconView(iconKey: "X", tint: Surface.meta, size: 10)
                        .frame(width: 20, height: 20)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(KitWords.removeChip(label: chip.label))
                .accessibilityIdentifier(chip.removeSelectorID)
            }
        }
    }
}

/// A person's initials on their ground. The letters and the circle scale with the text size, so the
/// figure a member reads never holds (design/behaviour.md, Accessibility).
private struct RoomInitialsMark: View {
    let initials: Centraid_Core_V1_RoomInitials
    let identifier: String
    @ScaledMetric private var side: CGFloat

    @Environment(\.colorScheme) private var scheme
    @Environment(\.roomAvatars) private var avatars

    init(initials: Centraid_Core_V1_RoomInitials, size: CGFloat, identifier: String = "") {
        self.initials = initials
        self.identifier = identifier
        _side = ScaledMetric(wrappedValue: size, relativeTo: .body)
    }

    var body: some View {
        let state = StateColor.allCases.first { initials.hueKey == "state.\($0)" }
        let solid = state != nil
        let hue = solid ? nil : KitHue.role(initials.hueKey).map { Theme.color($0, scheme) }
            ?? KitHue.color(initials.hueKey, scheme: scheme)
        let ground: Color = state?.fill ?? hue.map { $0.opacity(0.16) } ?? Surface.fill
        let letter: Color = solid ? .white : KitHue.appId(initials.hueKey).map { AppAccent($0).text } ?? (hue == nil ? Surface.body : Surface.ink)
        Group {
            if initials.round {
                Circle().fill(ground)
            } else {
                RoundedRectangle(cornerRadius: side * CentraidGeometry.iconChipRadiusRatio, style: .continuous)
                    .fill(ground)
            }
        }
        .frame(width: side, height: side)
        .overlay {
            Text(initials.text)
                .font(.centraid(side * (initials.text.count > 2 ? 0.3 : 0.42), weight: .bold))
                .foregroundStyle(letter)
                .lineLimit(1)
                .minimumScaleFactor(initials.text.count > 2 ? 0.5 : 0.6)
                .padding(.horizontal, 3)
                .modifier(OptionalIdentifier(identifier: identifier))
        }
        .overlay {
            if let path = avatars[initials.photo] {
                ContentImage(path: path).clipShape(Circle())
            }
        }
        .accessibilityHidden(true)
    }
}

struct RoomMarkView: View {
    let mark: Centraid_Core_V1_RoomMark
    let onTap: (String) -> Void
    var size: CGFloat = 32
    var initialsIdentifier: String = ""
    var checkLabel: String = ""

    @Environment(\.colorScheme) private var scheme
    @ScaledMetric private var scaleBase: CGFloat = 1

    var body: some View {
        switch mark.kind {
        case .glyph(let glyph)?:
            let fill: Color? = KitHue.color(glyph.hueKey, scheme: scheme)
            if glyph.hasMark {
                CourtyardMark(glyph.mark, size: size)
            } else if glyph.tinted, let fill {
                let side = size * min(scaleBase, 2)
                CentraidIconView(iconKey: glyph.icon, tint: fill, size: (side * 0.5).rounded())
                    .frame(width: side, height: side)
                    .background(fill.opacity(0.16), in: RoundedRectangle(cornerRadius: side * CentraidGeometry.iconChipRadiusRatio, style: .continuous))
                    .accessibilityHidden(true)
            } else {
                KitTile(iconKey: glyph.icon, size: size, fill: fill)
            }
        case .thumb(let thumb)?:
            RoomThumbMark(thumb: thumb, size: size)
        case .dot(let dot)?:
            Circle()
                .fill(KitHue.color(dot.hueKey, scheme: scheme) ?? Surface.border)
                .frame(width: 12, height: 12)
                .frame(width: size, height: size)
                .accessibilityHidden(true)
        case .initials(let initials)?:
            RoomInitialsMark(initials: initials, size: size, identifier: initialsIdentifier)
        case .check(let check)?:
            KitCheckBox(
                state: checkState(check.state),
                label: checkLabel,
                identifier: check.selectorID,
                round: !check.square,
                tint: check.hueKey.isEmpty ? nil : KitHue.color(check.hueKey, scheme: scheme),
                action: { onTap(check.selectorID) }
            )
        case nil:
            EmptyView()
        }
    }

    private func checkState(_ state: Centraid_Core_V1_RoomCheckState) -> KitCheckState {
        switch state {
        case .on: return .on
        case .mixed: return .mixed
        case .partial: return .partial
        case .off, .unspecified, .UNRECOGNIZED: return .off
        }
    }
}

/// A ROW'S PHOTO: the picture itself, drawn from the core's content path; until it comes (or where
/// there is none) a quiet tile with the image glyph, never a letter.
struct RoomThumbMark: View {
    let thumb: Centraid_Core_V1_RoomThumb
    let size: CGFloat

    @Environment(\.roomPhotoPaths) private var photoPaths
    @State private var location: PhotoContentLocation?

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: size * CentraidGeometry.iconChipRadiusRatio, style: .continuous)
        shape
            .fill(Surface.fill)
            .frame(width: size, height: size)
            .overlay {
                if let location {
                    ContentImage(path: location.path, assetIdentifier: location.assetIdentifier, videoMediaType: location.videoMediaType, targetEdge: size)
                } else {
                    CentraidIconView(iconKey: "Image", tint: Surface.meta, size: size * 0.5)
                }
                if !thumb.contentHash.isEmpty { DocPreviewView(thumb: thumb, picturesOnly: true) }
            }
            .clipShape(shape)
            .overlay { shape.strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline) }
            .accessibilityLabel(thumb.alt)
            .task(id: thumb.ref) {
                guard let resolve = photoPaths, RoomStore.isOpaquePhotoReference(thumb.ref) else { return }
                let loaded = await resolve([thumb.ref])
                guard !Task.isCancelled else { return }
                location = loaded[thumb.ref]
            }
    }
}

private struct RoomPageTitleKey: EnvironmentKey {
    static let defaultValue = ""
}

private struct RoomDocumentFileKey: EnvironmentKey {
    static let defaultValue: (@MainActor (String) async -> String?)? = nil
}

private struct RoomAvatarsKey: EnvironmentKey {
    static let defaultValue: [String: String] = [:]
}

private struct RoomPhotoPathsKey: EnvironmentKey {
    static let defaultValue: (@MainActor ([String]) async -> [String: PhotoContentLocation])? = nil
}

extension EnvironmentValues {
    /// The title a pushed page draws large at its head, which no section repeats.
    var roomPageTitle: String {
        get { self[RoomPageTitleKey.self] }
        set { self[RoomPageTitleKey.self] = newValue }
    }

    var roomDocumentFile: (@MainActor (String) async -> String?)? {
        get { self[RoomDocumentFileKey.self] }
        set { self[RoomDocumentFileKey.self] = newValue }
    }

    /// How a row's photo finds its content path (the room's own resolver).
    /// Where the picture of each avatar in the room is, by its hash.
    var roomAvatars: [String: String] {
        get { self[RoomAvatarsKey.self] }
        set { self[RoomAvatarsKey.self] = newValue }
    }

    var roomPhotoPaths: (@MainActor ([String]) async -> [String: PhotoContentLocation])? {
        get { self[RoomPhotoPathsKey.self] }
        set { self[RoomPhotoPathsKey.self] = newValue }
    }
}

struct RoomMenuContent: View {
    let menu: Centraid_Core_V1_RoomMenu
    let onTap: (String) -> Void

    var body: some View {
        ForEach(Array(menu.sections.enumerated()), id: \.offset) { _, section in
            if section.heading.isEmpty {
                Section {
                    items(section.items)
                }
            } else {
                Section(section.heading) {
                    items(section.items)
                }
            }
        }
    }

    @ViewBuilder
    private func items(_ list: [Centraid_Core_V1_RoomMenuItem]) -> some View {
        ForEach(list, id: \.selectorID) { item in
            if !item.submenu.isEmpty {
                Menu(item.label) {
                    ForEach(item.submenu, id: \.selectorID) { sub in
                        menuButton(sub)
                    }
                }
                .disabled(!item.enabled)
                .accessibilityIdentifier(item.selectorID)
            } else {
                menuButton(item)
            }
        }
    }

    @ViewBuilder
    private func menuButton(_ item: Centraid_Core_V1_RoomMenuItem) -> some View {
        if item.checked {
            Toggle(isOn: Binding(get: { item.checked }, set: { _ in onTap(item.selectorID) })) {
                Text(item.label)
            }
            .disabled(!item.enabled)
            .accessibilityIdentifier(item.selectorID)
        } else {
            Button(role: item.destructive ? .destructive : nil) {
                onTap(item.selectorID)
            } label: {
                if let image = Self.menuIcon(item.icon) {
                    // A menu tints a template in the app's colour, the destructive row's too.
                    let ink = UIColor(item.destructive ? StateColor.red.text : Surface.ink)
                    Label { Text(item.label) } icon: { Image(uiImage: image.withTintColor(ink, renderingMode: .alwaysOriginal)) }
                } else {
                    Text(item.label)
                }
            }
            .disabled(!item.enabled)
            .accessibilityIdentifier(item.selectorID)
        }
    }

    @MainActor private static var icons: [String: UIImage] = [:]

    @MainActor
    static func menuIcon(_ key: String) -> UIImage? {
        guard !key.isEmpty else { return nil }
        if let icon = icons[key] { return icon }
        let renderer = ImageRenderer(content: CentraidIconView(iconKey: key, tint: .black, size: 20).frame(width: 20, height: 20))
        renderer.scale = UIScreen.main.scale
        icons[key] = renderer.uiImage?.withRenderingMode(.alwaysTemplate)
        return icons[key]
    }
}

// MARK: - Hero

struct RoomHeroBlock: View {
    let hero: Centraid_Core_V1_RoomHero
    let onTap: (String) -> Void
    var onChange: RoomValueChange?

    @Environment(\.appAccent) private var accent
    @Environment(\.colorScheme) private var scheme

    /// Under the title, as `PartHero` draws it: the noun and the first line together ("Login · last used
    /// today"), then any further lines.
    private var heroLines: [String] {
        var lines = hero.lines
        if !hero.noun.isEmpty, !hero.carded {
            if lines.isEmpty {
                lines = [hero.noun]
            } else {
                lines[0] = "\(hero.noun) · \(lines[0])"
            }
        }
        return lines
    }

    private var chipRow: some View {
        HStack(spacing: 6) {
            ForEach(Array(hero.chips.enumerated()), id: \.offset) { _, chip in
                RoomChipView(chip: chip, onTap: onTap)
            }
        }
    }

    var body: some View {
        heroBody
    }

    private var heroRound: Bool {
        guard hero.hasMark, case .initials(let initials)? = hero.mark.kind else { return false }
        return initials.round
    }

    private var checkMarked: Bool {
        guard hero.hasMark, case .check? = hero.mark.kind else { return false }
        return true
    }

    private var markBeside: Bool { hero.hasMark && (checkMarked || (hero.carded && !hero.leading)) }

    private var titleType: KitType {
        if hero.hasJoinedMark { return .row }
        return markBeside && !checkMarked ? .key : .hero
    }

    private var photoFace: some View {
        RoomMarkView(mark: hero.mark, onTap: onTap, size: 96)
            .overlay(alignment: .bottomTrailing) {
                CentraidIconView(iconKey: "Camera", tint: accent.onFill, size: 17)
                    .frame(width: 32, height: 32)
                    .background(accent.fill, in: Circle())
                    .padding([.trailing, .bottom], -4)
            }
            .contentShape(Rectangle())
    }

    private var joinedMarks: some View {
        HStack(spacing: 14) {
            RoomMarkView(mark: hero.mark, onTap: onTap, size: 64)
            VStack(spacing: 4) {
                CentraidIconView(iconKey: "Transfer", tint: Surface.ink, size: 22)
                Text(hero.joinedLabel).kitType(.meta).foregroundStyle(Surface.meta)
            }
            RoomMarkView(mark: hero.joinedMark, onTap: onTap, size: 64)
        }
        .accessibilityHidden(true)
    }

    private func heading(_ title: String) -> some View {
        Text(title)
            .kitType(titleType)
            .foregroundStyle(Surface.ink)
            .multilineTextAlignment(hero.leading || hero.carded ? .leading : .center)
            .alignFirstLineCenter()
            .accessibilityAddTraits(.isHeader)
            .accessibilityLabel(hero.starred.isEmpty ? title : "\(title), \(hero.starred)")
    }

    private var heroBody: some View {
        HStack(alignment: checkMarked ? .firstLineCenter : .top, spacing: 14) {
            if markBeside {
                RoomMarkView(mark: hero.mark, onTap: onTap, size: checkMarked ? 28 : 48, checkLabel: hero.title)
            }
            heroText
        }
        .frame(maxWidth: .infinity, alignment: hero.leading ? .leading : .center)
        .padding(.horizontal, hero.carded ? 14 : CentraidGeometry.pageMargin)
        .padding(.vertical, 16)
    }

    private var heroText: some View {
        VStack(alignment: hero.leading || hero.carded ? .leading : .center, spacing: 10) {
            if hero.carded, !hero.noun.isEmpty {
                Text(hero.noun).kitType(.meta).foregroundStyle(accent.text)
            }
            if hero.hasJoinedMark {
                joinedMarks
            } else if hero.hasMarkMenu {
                RoomMenuKey(menu: hero.markMenu, onTap: onTap) { photoFace }
                    .accessibilityLabel(hero.markMenuLabel)
                    .accessibilityIdentifier(hero.markMenu.selectorID)
            } else if hero.hasMark, !markBeside {
                RoomMarkView(mark: hero.mark, onTap: onTap, size: heroRound ? 96 : 56)
            }
            if hero.leading, !hero.chips.isEmpty {
                chipRow
            }
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                if hero.hasTitleEdit, hero.titleEdit.canEdit, let onChange {
                    RoomInlineEditor(edit: hero.titleEdit, type: titleType, onTap: onTap, onChange: onChange) {
                        heading(hero.titleEdit.field.text.value)
                    }
                    .alignmentGuide(.firstLineCenter) { $0[explicit: .firstLineCenter] ?? $0[VerticalAlignment.center] }
                } else {
                    heading(hero.title)
                }
                if !hero.starred.isEmpty {
                    CentraidIconView(iconKey: "Star", tint: accent.text, size: 18, solid: true)
                }
            }
            if hero.hasBodyEdit {
                let field = hero.bodyEdit.field
                let words = field.text.value.isEmpty ? field.hint : field.text.value
                if hero.bodyEdit.canEdit, let onChange {
                    RoomInlineEditor(edit: hero.bodyEdit, type: .meta, onTap: onTap, onChange: onChange) {
                        Text(words).kitType(.meta).kitStrong().foregroundStyle(Surface.ink)
                            .multilineTextAlignment(.leading)
                    }
                } else {
                    Text(words).kitType(.meta).foregroundStyle(Surface.meta)
                }
            }
            ForEach(Array(heroLines.enumerated()), id: \.offset) { _, line in
                Text(line)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .multilineTextAlignment(hero.leading || hero.carded ? .leading : .center)
            }
            if !hero.leading, !hero.chips.isEmpty {
                chipRow
            }
            if hero.hasPrimary, !hero.primary.label.isEmpty {
                KitPillButton(label: hero.primary.label, iconKey: hero.primary.icon) {
                    onTap(hero.primary.selectorID)
                }
                .disabled(!hero.primary.enabled)
                .accessibilityIdentifier(hero.primary.selectorID)
                .padding(.top, 4)
            }
        }
    }
}

private struct RoomActionButton<Label: View>: View {
    let action: Centraid_Core_V1_RoomAction
    let onTap: (String) -> Void
    @ViewBuilder let label: () -> Label

    var body: some View {
        Button { onTap(action.selectorID) } label: { label() }
            .buttonStyle(.plain)
            .disabled(!action.enabled)
            .accessibilityLabel(action.label)
            .accessibilityIdentifier(action.selectorID)
    }
}

struct RoomPrimaryButton: View {
    let action: Centraid_Core_V1_RoomAction
    var iconKey: String?
    let onTap: (String) -> Void

    var body: some View {
        KitInkButton(label: action.label, identifier: action.selectorID, iconKey: iconKey) {
            onTap(action.selectorID)
        }
        .disabled(!action.enabled)
    }
}

/// A page's closing verbs: outline pills side by side, each taking its share, a destructive one in red.
struct RoomActionsBlock: View {
    let pills: Centraid_Core_V1_RoomActions
    let onTap: (String) -> Void

    private var asRound: Bool { pills.round && !pills.actions.isEmpty }
    @Environment(\.appAccent) private var tonalAccent
    @Environment(\.colorScheme) private var scheme
    @Environment(\.isLargestText) private var largestText
    @Environment(\.blockInCard) private var inCard

    private var keysBody: some View {
        let layout = largestText ? AnyLayout(VStackLayout(spacing: 8)) : AnyLayout(HStackLayout(spacing: 8))
        return layout {
            ForEach(pills.actions, id: \.selectorID) { action in
                RoomActionButton(action: action, onTap: onTap) {
                    HStack(spacing: 6) {
                        if !action.icon.isEmpty {
                            CentraidIconView(iconKey: action.icon, tint: tonalAccent.text, size: 18)
                        }
                        Text(action.label)
                            .kitType(.row)
                            .foregroundStyle(Surface.ink)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 12)
                    .frame(maxWidth: .infinity, minHeight: 48)
                    .kitCard()
                    .contentShape(Rectangle())
                }
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 8)
    }

    @ScaledMetric(relativeTo: .footnote) private var roundColumnWidth: CGFloat = 84

    private var crowded: Bool { pills.actions.count > 4 }
    private var roundSide: CGFloat { crowded ? 48 : 52 }

    @ViewBuilder private func roundGlyph(_ action: Centraid_Core_V1_RoomAction) -> some View {
        let ink = action.primary ? AppAccent.shell.onFill : action.tonal ? tonalAccent.text : Surface.ink
        if action.value.isEmpty {
            CentraidIconView(iconKey: action.icon, tint: ink, size: 20)
        } else {
            Text(action.value)
                .kitType(.key)
                .monospacedDigit()
                .foregroundStyle(ink)
                .lineLimit(1)
                .minimumScaleFactor(0.6)
                .dynamicTypeSize(...DynamicTypeSize.xLarge)
        }
    }

    /// ROUND GLYPH KEYS WITH THE LABEL BENEATH (Person): the primary one filled.
    private var roundBody: some View {
        HStack(alignment: .top, spacing: crowded ? 2 : 8) {
            ForEach(pills.actions, id: \.selectorID) { action in
                RoomActionButton(action: action, onTap: onTap) {
                    VStack(spacing: 6) {
                        roundGlyph(action)
                            .frame(width: roundSide, height: roundSide)
                            .background(action.primary ? AppAccent.shell.fill : action.tonal ? (tonalAccent.tint ?? tonalAccent.wash(dark: scheme == .dark)) : Surface.card, in: Circle())
                            .overlay(Circle().strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline))
                        Text(action.label)
                            .kitType(crowded ? .hour : .meta)
                            .foregroundStyle(Surface.body)
                            .multilineTextAlignment(.center)
                            .fixedSize(horizontal: false, vertical: !crowded)
                            .lineLimit(crowded ? 1 : nil)
                            .minimumScaleFactor(crowded ? 0.6 : 1)
                            .dynamicTypeSize(...(crowded ? DynamicTypeSize.large : .xxxLarge))
                    }
                    .frame(minWidth: roundSide, maxWidth: min(125, max(84, roundColumnWidth)))
                    .contentShape(Rectangle())
                }
                .accessibilityValue(action.value)
                .accessibilityAddTraits(pills.picks && action.primary ? .isSelected : [])
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 8)
    }

    /// THE SHARED KEYBOARD TOOLBAR holding the add row's keys, a set one (`primary`) in the accent.
    private var toolbar: some View {
        KitKeyboardToolbar(items: pills.actions) { action in
            KitKeyboardKey(
                iconKey: action.icon,
                tint: action.primary ? tonalAccent.fill : Surface.ink,
                label: action.label,
                identifier: action.selectorID,
                selected: action.primary,
                enabled: action.enabled
            ) { onTap(action.selectorID) }
        }
    }

    var body: some View {
        if pills.keys && !pills.actions.isEmpty {
            keysBody
        } else if pills.wrap {
            pickBody
        } else if asRound {
            roundBody
        } else if pills.toolbar && !pills.actions.isEmpty {
            toolbar
        } else {
            pillsBody
        }
    }

    private var pickBody: some View {
        KitWrapLayout(spacing: 8, lineSpacing: 0) {
            ForEach(pills.actions, id: \.selectorID) { action in
                RoomActionButton(action: action, onTap: onTap) {
                    Text(action.label)
                        .kitType(.row)
                        .foregroundStyle(action.primary ? AppAccent.shell.onFill : Surface.ink)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 6)
                        .frame(minHeight: 36)
                        .background(action.primary ? AppAccent.shell.fill : Surface.card, in: Capsule())
                        .overlay(Capsule().strokeBorder(action.primary ? .clear : Surface.border, lineWidth: CentraidGeometry.hairline))
                        .frame(minHeight: CentraidGeometry.targetMinCoarse)
                        .contentShape(Rectangle())
                }
                .accessibilityAddTraits(action.primary ? .isSelected : [])
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 4)
    }

    private var pillsBody: some View {
        let stacked = pills.stacked || largestText
        let layout = stacked ? AnyLayout(VStackLayout(spacing: 8)) : AnyLayout(HStackLayout(spacing: 12))
        return layout {
            ForEach(pills.actions, id: \.selectorID) { action in
                if action.link {
                    RoomActionButton(action: action, onTap: onTap) {
                        let tint = action.destructive ? StateColor.red.text : AppAccent.shell.text
                        HStack(spacing: 8) {
                            if !action.icon.isEmpty {
                                CentraidIconView(iconKey: action.icon, tint: tint, size: 18)
                            }
                            Text(action.label)
                                .kitType(.key)
                                .foregroundStyle(tint)
                        }
                        .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .center)
                        .padding(.horizontal, CentraidGeometry.pageMargin)
                        .contentShape(Rectangle())
                    }
                } else if action.tonal {
                    RoomActionButton(action: action, onTap: onTap) {
                        HStack(spacing: 8) {
                            if !action.icon.isEmpty {
                                CentraidIconView(iconKey: action.icon, tint: tonalAccent.text, size: 18)
                            }
                            Text(action.label).kitType(.key).foregroundStyle(tonalAccent.text)
                        }
                        .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse)
                        .background(tonalAccent.tint ?? tonalAccent.wash(dark: scheme == .dark), in: Capsule())
                        .contentShape(Capsule())
                    }
                } else if action.primary {
                    RoomPrimaryButton(action: action, onTap: onTap)
                } else {
                    KitOutlineButton(
                        label: action.label,
                        tone: action.destructive ? "net" : "text",
                        iconKey: action.icon,
                        action: { onTap(action.selectorID) }
                    )
                    .frame(maxWidth: .infinity)
                    .disabled(!action.enabled)
                    .accessibilityIdentifier(action.selectorID)
                }
            }
        }
        .environment(\.inChoiceStack, stacked || pills.actions.count > 1)
        .environment(\.inChoiceRow, !stacked && pills.actions.count > 2)
        .padding(.horizontal, inCard ? 14 : CentraidGeometry.pageMargin)
        .padding(.vertical, 8)
    }
}

// MARK: - Section

struct RoomSectionBlock: View {
    @Environment(\.appAccent) private var sectionAccent
    let section: Centraid_Core_V1_RoomSection
    let callbacks: RoomCallbacks

    @Environment(\.isLargestText) private var largestText
    @Environment(\.letterJump) private var letterJump
    @ScaledMetric(relativeTo: .body) private var headingIcon: CGFloat = 16

    private func headingInk(_ ordinary: Color) -> Color {
        switch section.tone {
        case .alert: StateColor.red.text
        case .accent: sectionAccent.text
        default: ordinary
        }
    }

    /// The heading in sentence case: a semibold key-rung line in ink by default and as an eyebrow, a
    /// page title in ink (TITLE), or a bold day (DAY).
    private var heading: some View {
        HStack(spacing: 6) {
            if !section.icon.isEmpty {
                CentraidIconView(iconKey: section.icon, tint: section.iconHueKey.isEmpty ? headingInk(Surface.ink) : AppAccent(section.iconHueKey).text, size: min(headingIcon, 32))
            }
            headingText
        }
    }

    @ViewBuilder private var headingText: some View {
        switch section.style {
        case .title:
            Text(section.heading)
                .kitType(.section)
                .foregroundStyle(headingInk(Surface.ink))
                .accessibilityAddTraits(.isHeader)
        case .day:
            Text(section.heading)
                .kitType(.key)
                .foregroundStyle(headingInk(Surface.ink))
                .accessibilityAddTraits(.isHeader)
        case .eyebrow:
            Text(section.heading)
                .kitType(.key)
                .foregroundStyle(headingInk(Surface.ink))
                .accessibilityAddTraits(.isHeader)
        default:
            Text(section.heading)
                .kitType(.key)
                .foregroundStyle(headingInk(KitHue.appId(section.hueKey).map { AppAccent($0).text } ?? Surface.ink))
                .accessibilityAddTraits(.isHeader)
        }
    }

    private func jumpHeading(_ jump: LetterJump) -> some View {
        Menu {
            ForEach(Array(jump.letters.enumerated()), id: \.offset) { _, entry in
                Button(entry.letter) { jump.pick(entry.anchor) }
            }
        } label: {
            HStack(spacing: 6) {
                headingText
                CentraidIconView(iconKey: "ChevronDown", tint: Surface.meta, size: 14)
            }
            .frame(minHeight: CentraidGeometry.targetMinCoarse)
            .contentShape(Rectangle())
        }
        .accessibilityHint(KitWords.JUMP_TO_LETTER)
    }

    /// A section of rows is one card with dividers between them, as `PartRow` draws it.
    private var allRows: Bool {
        !section.blocks.isEmpty && section.blocks.allSatisfy {
            if case .row? = $0.kind { return true }
            if case .tags? = $0.kind { return true }
            if case .form(let form)? = $0.kind { return form.fields.first?.infoSelectorID.isEmpty == false }
            return false
        }
    }

    /// An app's search results are unboxed lists under their coloured heading (owner, #1273: the board).
    private var bareRows: Bool { !section.hueKey.isEmpty && !section.grouped }

    @Environment(\.roomPageTitle) private var pageTitle

    /// The page's own title again as a heading says nothing new under the large title, unless the
    /// section carries a count among its siblings (Today's own group between Overdue and Morning).
    private var showsHeading: Bool {
        !section.heading.isEmpty && (section.heading != pageTitle || !section.countLabel.isEmpty)
    }

    private var headingIdentifier: String {
        section.rail && section.selectorID.hasPrefix("section/letter/")
            ? "people-section-letter/\(section.selectorID)" : ""
    }

    var body: some View {
        if section.style == .card {
            cardBody
        } else {
            plainBody
        }
    }

    /// One white card: the heading line, then the blocks, with a hairline under a figure and between rows.
    private var headed: Bool {
        !section.heading.isEmpty || !section.countLabel.isEmpty || (section.hasTrailing && !section.trailing.label.isEmpty)
    }

    static func wantsLine(under block: Centraid_Core_V1_RoomBlock) -> Bool {
        switch block.kind {
        case .figure?: true
        case .choice(let choice)?: choice.style == .menu
        default: false
        }
    }

    private var cardBody: some View {
        VStack(alignment: .leading, spacing: 0) {
            if headed {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(section.heading)
                    .kitType(.key)
                    .foregroundStyle(headingInk(Surface.ink))
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 8)
                Text(section.countLabel)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                if section.hasTrailing, !section.trailing.label.isEmpty {
                    KitLink(
                        label: section.trailing.label,
                        dense: true,
                        identifier: section.trailing.selectorID,
                        action: { callbacks.tap(section.trailing.selectorID) }
                    )
                    .disabled(!section.trailing.enabled)
                }
            }
            .padding(.horizontal, 14)
            .padding(.top, 12)
            }
            VStack(spacing: 0) {
                ForEach(Array(section.blocks.enumerated()), id: \.offset) { index, block in
                    let last = index == section.blocks.count - 1
                    RoomBlockView(block: block, callbacks: callbacks)
                        .environment(\.blockInCard, true)
                        .environment(\.rowInCard, last ? .last : .middle)
                        .modifier(RoomRowDrag(rows: section.blocks.map(\.row), index: index, callbacks: callbacks))
                    if !last, Self.wantsLine(under: block) {
                        KitHairline(inset: 14)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .kitCard()
        .clipShape(Surface.cardShape)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 6)
    }

    static func defersRows(in section: Centraid_Core_V1_RoomSection) -> Bool {
        section.blocks.count >= 32 && section.blocks.allSatisfy { block in
            guard case .row(let row)? = block.kind else { return false }
            return row.moveSelectorID.isEmpty
        }
    }

    @ViewBuilder private var groupedRows: some View {
        if Self.defersRows(in: section) {
            LazyVStack(spacing: 0) {
                ForEach(section.blocks.indices, id: \.self) { index in
                    RoomRowBlock(row: section.blocks[index].row, onTap: callbacks.tap)
                        .environment(\.rowInCard, index < section.blocks.count - 1 ? .middle : .last)
                }
            }
        } else {
            let rows = section.blocks.map(\.row)
            VStack(spacing: 0) {
                ForEach(section.blocks.indices, id: \.self) { index in
                    let block = section.blocks[index]
                    RoomBlockView(block: block, callbacks: callbacks)
                        .environment(\.rowInCard, index < section.blocks.count - 1 ? .middle : .last)
                        .overlay(alignment: .bottom) {
                            if case .prose? = block.kind, index < section.blocks.count - 1 {
                                KitHairline(inset: 14)
                            }
                        }
                        .modifier(RoomRowDrag(rows: rows, index: index, callbacks: callbacks))
                }
            }
        }
    }

    private var plainBody: some View {
        VStack(alignment: .leading, spacing: 0) {
            if !showsHeading, ["section/notes", "section/completed"].contains(section.selectorID) {
                Color.clear.frame(height: 16)
            }
            if showsHeading || !section.countLabel.isEmpty || section.hasTrailing {
                // AT THE LARGEST TEXT THE HEADING AND WHAT SITS BESIDE IT STACK, the heading's words are not
                // squeezed into a column beside "against your own typical".
                let layout = largestText
                    ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
                    : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: 6))
                let line = layout {
                    if showsHeading {
                        Group {
                            if section.rail, let letterJump {
                                jumpHeading(letterJump)
                            } else {
                                heading
                            }
                        }
                            .modifier(OptionalIdentifier(identifier: headingIdentifier))
                    }
                    if !largestText { Spacer(minLength: 0) }
                    if !section.countLabel.isEmpty {
                        Text(section.countLabel)
                            .kitType(section.style == .day ? .row : .meta)
                            .monospacedDigit()
                            .foregroundStyle(Surface.meta)
                    }
                    if section.hasTrailing, !section.trailing.label.isEmpty {
                        if section.hueKey.isEmpty {
                            KitLink(
                                label: section.trailing.label,
                                dense: true,
                                identifier: section.trailing.selectorID,
                                action: { callbacks.tap(section.trailing.selectorID) }
                            )
                            .disabled(!section.trailing.enabled)
                            .padding(.vertical, largestText ? 0 : -12)
                        } else {
                            Button { callbacks.tap(section.trailing.selectorID) } label: {
                                Text(section.trailing.label)
                                    .kitType(.meta)
                                    .foregroundStyle(Surface.meta)
                                    .frame(minHeight: CentraidGeometry.targetMinCoarse)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier(section.trailing.selectorID)
                            .disabled(!section.trailing.enabled)
                        }
                    }
                    if section.hasMenu {
                        RoomMenuKey(menu: section.menu, onTap: callbacks.tap) {
                            CentraidIconView(iconKey: "MoreHoriz", tint: Surface.meta, size: 18)
                                .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                                .contentShape(Rectangle())
                        }
                        .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 5 }
                        .padding(.vertical, -12)
                        .padding(.trailing, -13)
                        .accessibilityLabel("\(KitWords.BAND_MORE), \(section.heading)")
                        .accessibilityIdentifier(section.menu.selectorID)
                    }
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.top, section.hueKey.isEmpty ? (section.style == .title ? 20 : 16) : 0)
                .padding(.bottom, section.hueKey.isEmpty ? (section.style == .title ? 12 : 6) : 0)
                .frame(minHeight: section.hueKey.isEmpty ? 0 : CentraidGeometry.targetMinCoarse)
                if section.style == .day, showsHeading, !section.countLabel.isEmpty,
                   !section.hasTrailing {
                    line.accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
                } else {
                    line
                }
            }
            if allRows || section.grouped {
                groupedRows
                    .background(bareRows ? Color.clear : Surface.card, in: Surface.cardShape)
                    .clipShape(Surface.cardShape)
                    .environment(\.rowUnboxed, bareRows)
                    .padding(.horizontal, CentraidGeometry.pageMargin)
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(section.blocks.enumerated()), id: \.offset) { _, block in
                        RoomBlockView(block: block, callbacks: callbacks)
                            .padding(.horizontal, block.photoGrid.inPage ? CentraidGeometry.pageMargin : 0)
                    }
                }
            }
            NextPageFoot(selectorID: section.nextPageSelectorID, failed: section.nextPageFailed, onTap: callbacks.tap)
        }
    }
}

// MARK: - Row

func searchHighlighted(
    _ text: String,
    _ spans: [Centraid_Core_V1_RoomHighlight],
    size: CGFloat = CentraidScale.rowSize
) -> AttributedString {
    var result = AttributedString(text)
    let semibold = Font.custom(centraidTypeFaces["sans"]?[600] ?? "InstrumentSans-SemiBold", size: size, relativeTo: .body)
    for span in spans {
        guard let range = Range(NSRange(location: Int(span.start), length: Int(span.length)), in: text),
              let start = AttributedString.Index(range.lowerBound, within: result),
              let end = AttributedString.Index(range.upperBound, within: result) else { continue }
        result[start..<end].font = semibold
    }
    return result
}

/// A boxed row is a rounded block of its own, tinted by its hue.
private struct RoomRowBox: ViewModifier {
    let hueKey: String
    @Environment(\.appAccent) private var accent
    @Environment(\.colorScheme) private var scheme

    func body(content: Content) -> some View {
        if hueKey.isEmpty {
            content
        } else {
            content
                .background(
                    hueKey == "neutral" || hueKey == "card" ? Surface.card
                        : hueKey == "amber" ? StateColor.amber.tint
                        : (KitHue.color(hueKey, scheme: scheme) ?? accent.fill).opacity(0.14)
                )
                .clipShape(Surface.cardShape)
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.vertical, 4)
        }
    }
}

struct RoomRowBlock: View {
    let row: Centraid_Core_V1_RoomRow
    let onTap: (String) -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.appAccent) private var accent
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.rowInCard) private var inCard
    @Environment(\.roomSheetTarget) private var sheetTarget
    @State private var markWidth: CGFloat = 0

    @Environment(\.rowUnboxed) private var unboxed

    private var inset: CGFloat {
        if unboxed { return 0 }
        return inCard == .no && row.boxHue.isEmpty ? CentraidGeometry.pageMargin : 14
    }

    private var keyRoom: CGFloat {
        let keyed = !row.removeSelectorID.isEmpty || !row.infoSelectorID.isEmpty || !row.linkSelectorID.isEmpty
            || (row.menuKey && row.hasMenu)
        return keyed ? CentraidGeometry.targetMinCoarse : 0
    }

    /// A chevron only where the board draws one, which the core says per row.
    private var opens: Bool { row.chevron && !row.selected }

    private var titleRuns: AttributedString {
        var runs = searchHighlighted(row.title, row.titleHighlights)
        guard row.titleAlertChars > 0 else { return runs }
        let end = runs.index(runs.startIndex, offsetByCharacters: min(Int(row.titleAlertChars), row.title.count))
        runs[runs.startIndex..<end].foregroundColor = StateColor.red.text
        return runs
    }

    private func personTinted(_ text: String) -> AttributedString {
        var runs = AttributedString(text)
        if !row.metaPerson.isEmpty, let found = runs.range(of: row.metaPerson) {
            runs[found].foregroundColor = AppAccent("people").text
        }
        return runs
    }

    var body: some View {
        let content = Group {
            if row.selectorID.isEmpty || row.informational {
                rowBody
            } else if row.toggleSelectorID.isEmpty {
                Button { onTap(row.selectorID) } label: { rowBody }
                    .buttonStyle(KitRowPress())
            } else {
                // A switch inside a button's label is not pressable on its own.
                rowBody.onTapGesture { onTap(row.selectorID) }
            }
        }
        .padding(.trailing, keyRoom)
        .modifier(RoomRowBox(hueKey: row.boxHue))
        .accessibilityElement(children: row.toggleSelectorID.isEmpty ? .combine : .contain)
        .accessibilityAddTraits(row.selected || row.current ? .isSelected : [])
        .modifier(RoomOptionalA11y(label: row.a11YLabel))
        .modifier(OptionalIdentifier(identifier: row.selectorID))
        .modifier(RoomContextMenuModifier(menu: row.hasMenu ? row.menu : nil, onTap: onTap))
        .modifier(RoomSwipeModifier(
            swipes: row.swipeBefore + (row.hasSwipe ? [row.swipe] : []),
            removes: row.hasSwipe,
            onTap: onTap
        ))
        .overlay(alignment: dynamicTypeSize.isAccessibilitySize ? .bottomLeading : .trailing) {
            // `rowBody` holds this key's room, so a long title wraps beside it and never runs under it.
            if !row.trailingSelectorID.isEmpty {
                trailingKey
                    .padding(.horizontal, (row.boxHue.isEmpty ? 0 : 14) + (inCard == .no ? CentraidGeometry.pageMargin : 14))
                    .padding(.bottom, dynamicTypeSize.isAccessibilitySize ? 8 : 0)
            }
        }
        .overlay(alignment: .trailing) {
            // A TRAILING ✕ THAT TAKES THE ROW OFF ITS LIST (a hand-made link, a mention): visible, so no
            // verb lives only on a long-press, and its own element, so it is read as "Remove link to X".
            if !row.removeSelectorID.isEmpty {
                quietKey("X", size: 14, label: row.removeLabel, selector: row.removeSelectorID)
            }
            if !row.linkSelectorID.isEmpty {
                quietKey("Link", size: 18, label: row.linkLabel, selector: row.linkSelectorID)
            }
        }
        .overlay(alignment: .trailing) {
            if !row.infoSelectorID.isEmpty {
                Button { onTap(row.infoSelectorID) } label: {
                    CentraidIconView(iconKey: "Info", tint: accent.fill, size: 20)
                        .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(row.infoLabel)
                .accessibilityIdentifier(row.infoSelectorID)
                .padding(.trailing, inCard == .no ? CentraidGeometry.pageMargin - 12 : 2)
            }
        }
        .overlay(alignment: .trailing) {
            // THE ROW'S MENU BEHIND A "…" KEY (W-16): a long-press is never the only way in.
            if row.menuKey, row.hasMenu {
                RoomMenuKey(menu: row.menu, onTap: onTap) {
                    CentraidIconView(iconKey: "MoreHoriz", tint: Surface.meta, size: 16)
                        .frame(width: 36, height: 36)
                        .overlay(Circle().strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline))
                        .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel(KitWords.BAND_MORE)
                .accessibilityIdentifier(row.menu.selectorID)
                .padding(.trailing, 8)
            }
        }

        VStack(alignment: .leading, spacing: 0) {
            if markSelectorID.isEmpty {
                content
            } else {
                content.accessibilityAction(named: Text(KitWords.toggleMark(label: row.a11YLabel.isEmpty ? row.title : row.a11YLabel))) {
                    onTap(markSelectorID)
                }
            }
        }
    }

    private var trailingKey: some View {
        KitLink(label: row.trailing, identifier: row.trailingSelectorID, action: { onTap(row.trailingSelectorID) })
    }

    private func quietKey(_ icon: String, size: CGFloat, label: String, selector: String) -> some View {
        Button { onTap(selector) } label: {
            CentraidIconView(iconKey: icon, tint: Surface.meta, size: size)
                .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier(selector)
        .padding(.trailing, inCard == .no ? CentraidGeometry.pageMargin - 12 : 2)
    }

    private func metaRuns(_ text: String) -> AttributedString {
        var result = searchHighlighted(text, row.metaHighlights, size: CentraidScale.metaSize)
        for run in result.runs where run.font != nil {
            result[run.range].foregroundColor = Surface.ink
        }
        return result
    }

    private func metaLine(_ metaText: String) -> some View {
        let plain = metaText.components(separatedBy: " · ").filter { !$0.isEmpty }
        let inkOfPlain = row.metaTone == .alert ? StateColor.red.text : Surface.body
        func part(_ text: String, accent: Bool) -> Text {
            Text(accent ? AttributedString(text) : personTinted(text))
                .foregroundColor(accent ? Surface.ink : inkOfPlain)
        }
        let parts = plain.map { ($0, false) } + (row.metaAccent.isEmpty ? [] : [(row.metaAccent, true)])
        let joined = parts.enumerated().reduce(Text("")) { acc, item in
            acc + (item.offset == 0 ? Text("") : Text("\u{00A0}· ").foregroundColor(inkOfPlain)) + part(item.element.0, accent: item.element.1)
        }
        return Group {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(parts.enumerated()), id: \.offset) { _, item in
                        part(item.0, accent: item.1)
                            .kitType(.meta)
                            .kitLineLimit(2, wide: 6)
                    }
                }
            } else {
                joined
                    .kitType(.meta)
                    .kitLineLimit(2, wide: 6)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var checkMarked: Bool {
        guard row.hasMark, case .check? = row.mark.kind else { return false }
        return true
    }

    private var markSelectorID: String {
        guard row.hasMark, case .check(let check)? = row.mark.kind else { return "" }
        return check.selectorID
    }

    private func peopleIdentifier(_ role: String) -> String {
        guard row.hasMark, case .initials? = row.mark.kind,
              row.selectorID.hasPrefix("row/") else { return "" }
        return "people-\(role)/\(row.selectorID)"
    }

    private var dividerStart: CGFloat {
        guard !dynamicTypeSize.isAccessibilitySize else { return inset }
        return KitRowDivider.start(
            inset: inset + (row.indent ? 28 : 0),
            marks: (row.picking ? [28] : []) + (row.hasMark ? [markWidth] : [])
        )
    }

    /// The trailing words stand on the title's line, so the meta line below has the row's whole width.
    private var trailingOnTitle: Bool {
        !dynamicTypeSize.isAccessibilitySize && !row.trailing.isEmpty && row.trailingSelectorID.isEmpty
            && (row.chips.isEmpty || row.chipsInline)
    }

    private var trailingWords: some View {
        HStack(alignment: .firstTextBaseline, spacing: 4) {
            Text(row.trailing)
                .centraidType(row.trailingFigure ? "smallStrong" : "small")
                .monospacedDigit()
                .foregroundStyle(
                    row.trailingTone == .accent
                        ? Surface.ink
                        : row.dimmed
                        ? Surface.body
                        : RoomToneStyle.color(
                            row.trailingTone,
                            scheme: scheme,
                            accent: accent,
                            neutral: row.trailingFigure ? Surface.ink : Surface.body
                        )
                )
                .kitLineLimit(1, wide: 2)
            if !row.trailingRest.isEmpty {
                Text(row.trailingRest)
                    .centraidType("small")
                    .monospacedDigit()
                    .foregroundStyle(Surface.meta)
                    .kitLineLimit(1, wide: 2)
            }
        }
    }

    private var inlineChips: some View {
        HStack(spacing: 6) {
            ForEach(Array(row.chips.enumerated()), id: \.offset) { _, chip in
                RoomChipView(chip: chip, onTap: onTap)
            }
        }
    }

    private var rowBody: some View {
        let stacked = dynamicTypeSize.isAccessibilitySize
        let alignCheck = !stacked && !markSelectorID.isEmpty
        let layout = stacked
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
            : AnyLayout(HStackLayout(alignment: alignCheck ? .firstLineCenter : .center, spacing: 12))
        let line = layout {
            if row.picking {
                RoomPickBox(on: row.selected)
            }
            if row.moveGrip {
                CentraidIconView(iconKey: "Grip", tint: Surface.meta, size: 20)
                    .accessibilityHidden(true)
            }
            if row.hasMark {
                RoomMarkView(
                    mark: row.mark, onTap: onTap, size: 32,
                    initialsIdentifier: peopleIdentifier("avatar-initials"),
                    checkLabel: KitWords.toggleMark(label: row.a11YLabel.isEmpty ? row.title : row.a11YLabel)
                )
                .padding(.horizontal, checkMarked ? KitCheckBox.columnInset : 0)
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { markWidth = $0 }
            }
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(titleRuns)
                        .kitType(row.titleStrong ? .key : .row)
                        .modifier(RoomFactFace(mono: row.titleMono))
                        .foregroundStyle(row.destructive ? StateColor.red.text : row.add ? accent.text : row.dimmed ? Surface.meta : Surface.ink)
                        .kitLineLimit(row.boxHue.isEmpty ? 2 : nil, wide: 6)
                        .modifier(OptionalIdentifier(identifier: peopleIdentifier("row-name")))
                        .alignFirstLineCenter()
                    if row.starred {
                        CentraidIconView(iconKey: "Star", tint: accent.text, size: 14, solid: true, grows: true)
                    }
                    if trailingOnTitle {
                        Spacer(minLength: 8)
                        trailingWords.layoutPriority(row.trailingFigure ? 1 : 0)
                    }
                }
                if !row.snippet.isEmpty {
                    Text(searchHighlighted(row.snippet, row.snippetHighlights, size: CentraidScale.metaSize))
                        .kitType(.meta)
                        .foregroundStyle(Surface.body)
                        .kitLineLimit(1, wide: 3)
                        .modifier(OptionalIdentifier(identifier:
                            row.selectorID.hasPrefix("note/") || row.selectorID.hasPrefix("starred/")
                                ? "notes-row-preview/\(row.selectorID)" : ""
                        ))
                }
                if !row.meta.isEmpty || !row.metaAccent.isEmpty || row.pending || (row.chipsInline && !row.chips.isEmpty) {
                    let metaText = row.pending
                        ? (row.meta.isEmpty ? KitWords.PENDING : "\(row.meta) · \(KitWords.PENDING)")
                        : row.meta
                    let words = HStack(spacing: 6) {
                        if row.repeats {
                            CentraidIconView(iconKey: "Repeat", tint: Surface.meta, size: 12, grows: true)
                        }
                        if !row.metaHighlights.isEmpty {
                            Text(metaRuns(metaText))
                                .kitType(.meta)
                                .kitLineLimit(2, wide: 6)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        } else if !metaText.isEmpty || !row.metaAccent.isEmpty {
                            metaLine(metaText)
                                .modifier(OptionalIdentifier(identifier: peopleIdentifier("row-meta")))
                        }
                    }
                    if row.chipsInline, !row.chips.isEmpty, metaText.isEmpty, row.metaAccent.isEmpty, !row.repeats {
                        inlineChips
                    } else if row.chipsInline, !row.chips.isEmpty {
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 6) {
                                words
                                inlineChips
                            }
                            VStack(alignment: .leading, spacing: 4) {
                                words
                                inlineChips
                            }
                        }
                    } else {
                        words
                    }
                }
            }
            .padding(.vertical, alignCheck ? 10 : 0)
            if !stacked, !trailingOnTitle { Spacer(minLength: 8) }
            if !trailingOnTitle, !row.trailing.isEmpty || (!row.chips.isEmpty && !row.chipsInline) {
                VStack(alignment: stacked ? .leading : .trailing, spacing: 4) {
                    if !row.trailingSelectorID.isEmpty {
                        trailingKey.hidden().frame(height: stacked ? nil : 1)
                    } else if !row.trailing.isEmpty {
                        trailingWords
                    }
                    if !row.chips.isEmpty && !row.chipsInline {
                        HStack(spacing: 6) {
                            ForEach(Array(row.chips.enumerated()), id: \.offset) { _, chip in
                                RoomChipView(chip: chip, onTap: onTap)
                            }
                        }
                    }
                }
            }
            if row.hasToggle {
                Toggle(
                    row.title,
                    isOn: Binding(get: { row.toggle.on }, set: { _ in
                        onTap(row.toggleSelectorID.isEmpty ? row.selectorID : row.toggleSelectorID)
                    })
                )
                .labelsHidden()
                .tint(AppAccent.shell.fill)
                .accessibilityIdentifier("\(row.selectorID)-toggle")
            }
            if row.selected, !row.picking {
                CentraidIconView(iconKey: "Check", tint: Surface.ink, size: 16, grows: true)
            } else if row.current {
                CentraidIconView(iconKey: "Check", tint: accent.text, size: 16, grows: true)
            }
            if opens, !stacked {
                CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 14)
                    .flipsForRightToLeftLayoutDirection(true)
                    .accessibilityHidden(true)
            }
        }
        return VStack(alignment: .leading, spacing: 4) {
            line
            if row.hasBarBp {
                RoomFigurePlanBar(planBP: row.barBp, paceBP: nil)
            }
        }
        .padding(.horizontal, inset)
        .padding(.leading, row.indent ? 28 : 0)
        .padding(.vertical, alignCheck ? 0 : 8)
        .frame(minHeight: sheetTarget ?? CentraidGeometry.targetMinCoarse)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background { if row.picking, row.selected { Rectangle().fill(Surface.fill) } }
        .overlay(alignment: .bottom) {
            if inCard != .last, row.boxHue.isEmpty {
                Rectangle()
                    .fill(Surface.line)
                    .frame(height: CentraidGeometry.hairline)
                    .padding(.leading, inCard == .no ? inset : dividerStart)
                    .padding(.trailing, (inCard == .no ? inset : 0) - keyRoom)
            }
        }
        .contentShape(Rectangle())
    }
}

private struct BlockInCardKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    /// A section drew the card: a figure inside it keeps off its own card and margins.
    var blockInCard: Bool {
        get { self[BlockInCardKey.self] }
        set { self[BlockInCardKey.self] = newValue }
    }
}

/// The round box that leads a row while its room is selecting: the app's fill with a tick when picked.
private struct RoomPickBox: View {
    let on: Bool

    @Environment(\.appAccent) private var accent

    @ScaledMetric(relativeTo: .body) private var textScale: CGFloat = 1

    /// Health's picked rows are crimson on the board; every other app's are ink.
    private var tone: AppAccent { accent.appId == "health" ? accent : AppAccent.shell }

    var body: some View {
        let side = 28 * min(max(textScale, 1), 2)
        ZStack {
            if on {
                Circle().fill(tone.fill)
                CentraidIconView(iconKey: "Check", tint: tone.onFill, size: 14, grows: true)
            } else {
                Circle().strokeBorder(Surface.stroke, lineWidth: 1.6)
            }
        }
        .frame(width: side, height: side)
        .accessibilityHidden(true)
    }
}

struct LetterJump {
    let letters: [(letter: String, anchor: String)]
    let pick: (String) -> Void
}

private struct LetterJumpKey: EnvironmentKey {
    static var defaultValue: LetterJump? { nil }
}

extension EnvironmentValues {
    /// Set when the index strip cannot be drawn, so each letter heading offers the jump instead.
    var letterJump: LetterJump? {
        get { self[LetterJumpKey.self] }
        set { self[LetterJumpKey.self] = newValue }
    }
}

enum RowInCard {
    case no, middle, last
}

private struct RowInCardKey: EnvironmentKey {
    static let defaultValue = RowInCard.no
}

private struct RowUnboxedKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    var rowUnboxed: Bool {
        get { self[RowUnboxedKey.self] }
        set { self[RowUnboxedKey.self] = newValue }
    }

    /// Where a row sits when its section draws it in a card: its inset, divider and chevron follow.
    var rowInCard: RowInCard {
        get { self[RowInCardKey.self] }
        set { self[RowInCardKey.self] = newValue }
    }
}

struct RoomOptionalA11y: ViewModifier {
    let label: String
    func body(content: Content) -> some View {
        if label.isEmpty { content } else { content.accessibilityLabel(label) }
    }
}

private struct RoomContextMenuModifier: ViewModifier {
    let menu: Centraid_Core_V1_RoomMenu?
    let onTap: (String) -> Void

    @Environment(\.rowInCard) private var inCard

    func body(content: Content) -> some View {
        if let menu, !menu.sections.isEmpty {
            content
                .background(inCard == .no ? Color.clear : Surface.card)
                .contentShape(.contextMenuPreview, Surface.cardShape)
                .contextMenu {
                    RoomMenuContent(menu: menu, onTap: onTap)
                }
        } else {
            content
        }
    }
}

/// A SHORT TRAILING SWIPE REVEALS THE KEYS; one most of the way across moves the row to the trash
/// (behaviour.md), which Undo and the trash cover. Android's `KitSwipeRow` does the same.
enum RoomSwipeMath {
    static let minKeyWidth: CGFloat = 76

    static func keyWidth(label: CGFloat) -> CGFloat {
        max(minKeyWidth, label.rounded(.up))
    }

    static let fullShare: CGFloat = 0.6

    /// How far the row has slid toward its leading edge, between shut and the key's width, or the
    /// row's where a full swipe may carry it.
    static func reach(translation: CGFloat, wasOpen: Bool, key: CGFloat, row: CGFloat = 0) -> CGFloat {
        min(max(key, row), max(0, (wasOpen ? key : 0) - translation))
    }

    /// Whether lifting the finger here performs the outermost key.
    static func performs(translation: CGFloat, wasOpen: Bool, key: CGFloat, row: CGFloat) -> Bool {
        row > 0 && reach(translation: translation, wasOpen: wasOpen, key: key, row: row) > max(key, row * fullShare)
    }

    /// Whether the row rests open on its key when the finger lifts: past half the key.
    static func restsOpen(translation: CGFloat, wasOpen: Bool, key: CGFloat) -> Bool {
        reach(translation: translation, wasOpen: wasOpen, key: key) > key / 2
    }
}

/// A TRAILING SWIPE DRAWN BY HAND: `.swipeActions` acts only inside a `List`, and a room lays its
/// rows in a lazy stack, so there the system swipe was silently dropped.
private struct RoomSwipeModifier: ViewModifier {
    let swipes: [Centraid_Core_V1_RoomSwipe]
    var removes = true
    let onTap: (String) -> Void

    func body(content: Content) -> some View {
        let live = swipes.filter { !$0.selectorID.isEmpty }
        if live.isEmpty {
            content
        } else {
            content.modifier(RoomTrailingSwipe(swipes: live, removes: removes, onTap: onTap))
        }
    }
}

private struct RoomTrailingSwipe: ViewModifier {
    /// In drawing order; the last is the outermost key, and the red one where the row `removes`.
    let swipes: [Centraid_Core_V1_RoomSwipe]
    let removes: Bool
    let onTap: (String) -> Void

    @Environment(\.layoutDirection) private var direction
    @Environment(\.rowInCard) private var inCard
    @State private var reach: CGFloat = 0
    @State private var isOpen = false
    @State private var widths: [String: CGFloat] = [:]
    @State private var rowWidth: CGFloat = 0

    private var key: CGFloat {
        swipes.reduce(0) { $0 + (widths[$1.selectorID] ?? RoomSwipeMath.minKeyWidth) }
    }

    private func label(_ swipe: Centraid_Core_V1_RoomSwipe) -> String {
        swipe.label.isEmpty ? KitWords.DELETE : swipe.label
    }

    private func fill(_ index: Int) -> Color {
        if removes, index == swipes.count - 1 { return StateColor.red.fill }
        return index == 0 ? AppAccent("locker").fill : StateColor.amber.fill
    }

    /// A trailing swipe runs toward the leading edge, which is the right in right-to-left.
    private var toward: CGFloat { direction == .rightToLeft ? -1 : 1 }

    func body(content: Content) -> some View {
        content
            .allowsHitTesting(!isOpen)
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { rowWidth = $0 }
            .overlay {
                if isOpen {
                    Button { setOpen(false) } label: {
                        Color.clear.contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(KitWords.DISMISS)
                    .padding(.trailing, reach)
                }
            }
            // The mask hides this paper over the keys and does not stop it taking their taps.
            .background((reach > 0 ? (inCard == .no ? Surface.page : Surface.card) : .clear).allowsHitTesting(false))
            .mask(alignment: direction == .rightToLeft ? .trailing : .leading) {
                Rectangle().frame(width: reach > 0 ? max(rowWidth - reach, 0) : nil)
            }
            .background(alignment: .trailing) {
                if reach > 0 {
                    HStack(spacing: 0) {
                        ForEach(Array(swipes.enumerated()), id: \.element.selectorID) { index, swipe in
                            Button { commit(swipe) } label: {
                                VStack(spacing: 4) {
                                    if !swipe.icon.isEmpty {
                                        CentraidIconView(iconKey: swipe.icon, tint: .white, size: 20)
                                    }
                                    Text(label(swipe))
                                        .kitType(.meta)
                                        .foregroundStyle(.white)
                                        .lineLimit(1)
                                        .fixedSize()
                                }
                                .padding(.horizontal, 12)
                                    .frame(width: reach * (widths[swipe.selectorID] ?? RoomSwipeMath.minKeyWidth) / key)
                                    .frame(maxHeight: .infinity)
                                    .background { Rectangle().fill(fill(index)) }
                                    .clipped()
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier(swipe.selectorID)
                        }
                    }
                }
            }
            .background {
                ForEach(swipes, id: \.selectorID) { swipe in
                    Text(label(swipe))
                        .kitType(.meta)
                        .lineLimit(1)
                        .fixedSize()
                        .padding(.horizontal, 12)
                        .hidden()
                        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: {
                            widths[swipe.selectorID] = RoomSwipeMath.keyWidth(label: $0)
                        }
                }
            }
            .background(SidewaysPan(
                mayBegin: { isOpen || $0 * toward < 0 },
                onMove: { reach = RoomSwipeMath.reach(translation: $0 * toward, wasOpen: isOpen, key: key, row: rowWidth) },
                onEnd: lifted
            ))
            .background {
                if isOpen { DismissOnTapOutside(armed: true) { setOpen(false) } }
            }
            .accessibilityActions {
                ForEach(swipes, id: \.selectorID) { swipe in
                    Button(label(swipe)) { onTap(swipe.selectorID) }
                }
            }
    }

    private func lifted(after distance: CGFloat?) {
        guard let distance else { return setOpen(isOpen) }
        let moved = distance * toward
        if RoomSwipeMath.performs(translation: moved, wasOpen: isOpen, key: key, row: rowWidth), let last = swipes.last {
            commit(last)
        } else {
            setOpen(RoomSwipeMath.restsOpen(translation: moved, wasOpen: isOpen, key: key))
        }
    }

    private func setOpen(_ open: Bool) {
        withAnimation(.snappy) {
            reach = open ? key : 0
            isOpen = open
        }
    }

    private func commit(_ swipe: Centraid_Core_V1_RoomSwipe) {
        setOpen(false)
        onTap(swipe.selectorID)
    }
}

// MARK: - Facts

private extension Centraid_Core_V1_RoomFact {
    /// A fact with no value and something to open is an action under the fact above it.
    var isLinkAction: Bool { value.isEmpty && !openSelectorID.isEmpty && !hasMoment && !hasEdit }

    var shownValue: String {
        if hasEdit, !edit.field.text.value.isEmpty { return edit.field.text.value }
        return value.isEmpty && hasMoment ? moment.display : value
    }

    var actionable: Bool { !openSelectorID.isEmpty || (hasEdit && edit.canEdit) }

    var opensLink: Bool {
        switch kind {
        case .link, .email, .phone, .address: true
        default: false
        }
    }
}

struct RoomFactsBlock: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.blockInCard) private var blockInCard
    @Environment(\.isLargestText) private var largestText
    let facts: Centraid_Core_V1_RoomFacts
    let onTap: (String) -> Void
    var onChange: RoomValueChange?
    @State private var picker: RoomFactDay?
    @State private var seq: UInt64 = 0

    @Environment(\.appAccent) private var accent

    var body: some View {
        VStack(spacing: 0) {
            ForEach(Array(facts.facts.enumerated()), id: \.offset) { index, fact in
                factRow(fact)
                if index < facts.facts.count - 1, !(facts.facts[index + 1].isLinkAction && !facts.inline) {
                    KitHairline(inset: 14)
                }
            }
        }
        .modifier(OwnCard(inCard: blockInCard))
        .padding(.vertical, 6)
        .sheet(item: $picker) { opened in
            RoomFactDaySheet(day: opened) { value in
                guard picker?.id == opened.id else { return }
                picker = nil
                guard let value, value != opened.fact.moment.value else { return }
                seq &+= 1
                onChange?(opened.fact.openSelectorID, seq, .moment(value))
            }
        }
    }

    private func factLabelAndValue(_ fact: Centraid_Core_V1_RoomFact) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(fact.label)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
            if fact.actionable {
                Text(fact.shownValue)
                    .kitType(.action)
                    .kitStrong()
                    .foregroundStyle(Surface.ink)
                    .multilineTextAlignment(.leading)
            } else {
                Text(fact.sealed && fact.value.isEmpty ? "••••••" : fact.value)
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                    .monospacedDigit()
                    .modifier(RoomFactFace(mono: fact.kind == .mono))
                    .privacySensitive(fact.kind == .secret || fact.sealed)
            }
            if !fact.note.isEmpty {
                Text(fact.note)
                    .kitType(.meta)
                    .fontWeight(fact.changed ? .semibold : nil)
                    .foregroundStyle(fact.changed ? Surface.ink : Surface.meta)
            }
        }
    }

    @ViewBuilder
    private func factKeys(_ fact: Centraid_Core_V1_RoomFact) -> some View {
        if !fact.revealSelectorID.isEmpty, !(fact.sealed ? facts.revealLabel : facts.hideLabel).isEmpty {
            factTextKey(fact.sealed ? facts.revealLabel : facts.hideLabel, fact: fact, id: fact.revealSelectorID)
        } else if !fact.revealSelectorID.isEmpty {
            // A revealed value carries its Hide in `reveal_selector_id`.
            KitIconKey(
                iconKey: fact.sealed ? "Eye" : "EyeOff",
                label: fact.sealed ? KitWords.reveal(label: fact.label) : KitWords.hide(label: fact.label),
                identifier: fact.revealSelectorID,
                action: { onTap(fact.revealSelectorID) }
            )
        }
        if !fact.copySelectorID.isEmpty, !facts.copyLabel.isEmpty {
            factTextKey(facts.copyLabel, fact: fact, id: fact.copySelectorID)
        } else if !fact.copySelectorID.isEmpty {
            KitIconKey(
                iconKey: "Copy",
                label: KitWords.copy(label: fact.label),
                identifier: fact.copySelectorID,
                action: { onTap(fact.copySelectorID) }
            )
        }
        ForEach(fact.keys, id: \.selectorID) { key in
            Button { onTap(key.selectorID) } label: {
                CentraidIconView(iconKey: key.icon, tint: accent.text, size: 18)
                    .frame(width: 36, height: 36)
                    .background(accent.tint ?? accent.wash(dark: scheme == .dark), in: Circle())
                    .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(key.label)
            .accessibilityIdentifier(key.selectorID)
        }
    }

    /// A COPY, REVEAL OR HIDE AS A TEXT KEY when Rust names its words (Chat's Locker answer).
    private func factTextKey(_ label: String, fact: Centraid_Core_V1_RoomFact, id: String) -> some View {
        Button { onTap(id) } label: {
            Text(label)
                .kitType(.row)
                .foregroundStyle(AppAccent.shell.text)
                .padding(.horizontal, 8)
                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(label) \(fact.label)")
        .accessibilityIdentifier(id)
    }

    @ViewBuilder
    private func factRow(_ fact: Centraid_Core_V1_RoomFact) -> some View {
        if fact.hasEdit, fact.edit.canEdit, let onChange {
            let inline = facts.inline && !largestText
            RoomInlineEditor(edit: fact.edit, type: inline ? .meta : .row, inset: 14, onTap: onTap, onChange: onChange) {
                if fact.value.isEmpty {
                    Text(fact.shownValue.isEmpty ? fact.label : fact.shownValue)
                        .kitType(.meta).kitStrong().foregroundStyle(Surface.ink)
                        .multilineTextAlignment(.leading)
                } else if inline {
                    inlineLabelAndValue(fact)
                } else {
                    factLabelAndValue(fact)
                }
            }
        } else if !fact.isLinkAction {
            factValueRow(fact, inline: facts.inline && !largestText)
        } else if !facts.inline {
            HStack {
                KitLink(label: fact.label, tint: accent.text, identifier: fact.openSelectorID) {
                    onTap(fact.openSelectorID)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 14)
            .padding(.top, -6)
        } else {
            Button { onTap(fact.openSelectorID) } label: {
                HStack(spacing: 10) {
                    CentraidIconView(iconKey: "OpenExternal", tint: Surface.ink, size: 18)
                    Text(fact.label)
                        .kitType(.row)
                        .foregroundStyle(Surface.ink)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(.isLink)
            .accessibilityIdentifier(fact.openSelectorID)
        }
    }

    private func factValueRow(_ fact: Centraid_Core_V1_RoomFact, inline: Bool) -> some View {
        let hasKeys = !fact.copySelectorID.isEmpty || !fact.revealSelectorID.isEmpty || !fact.keys.isEmpty
        let below = largestText && !fact.keys.isEmpty
        let layout = below
            ? AnyLayout(VStackLayout(alignment: .trailing, spacing: 0))
            : AnyLayout(HStackLayout(spacing: fact.keys.isEmpty ? 10 : 2))
        let content = Group {
            if inline { inlineLabelAndValue(fact) } else { factLabelAndValue(fact) }
        }
        .padding(.leading, 14)
        .padding(.trailing, hasKeys ? 0 : 14)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)

        return layout {
            if fact.openSelectorID.isEmpty {
                content.accessibilityElement(children: .combine)
            } else {
                Button {
                    if fact.hasMoment {
                        if picker == nil { picker = RoomFactDay(fact: fact) }
                    } else {
                        onTap(fact.openSelectorID)
                    }
                } label: {
                    content.contentShape(Rectangle())
                }
                .buttonStyle(KitRowPress())
                .accessibilityAddTraits(fact.opensLink ? .isLink : [])
                .accessibilityRemoveTraits(fact.opensLink ? .isButton : [])
                .accessibilityIdentifier(fact.openSelectorID)
                .accessibilityActions {
                    ForEach(fact.menu.sections.flatMap(\.items), id: \.selectorID) { item in
                        Button(item.label) { onTap(item.selectorID) }
                    }
                }
            }
            if below {
                HStack(spacing: 2) { factKeys(fact) }.padding(.bottom, 8)
            } else {
                factKeys(fact)
            }
        }
        .padding(.trailing, hasKeys ? (fact.keys.isEmpty ? 14 : 8) : 0)
        .background(fact.changed ? accent.wash(dark: scheme == .dark) : Color.clear)
        .modifier(RoomContextMenuModifier(menu: fact.hasMenu ? fact.menu : nil, onTap: onTap))
        .environment(\.rowInCard, .middle)
    }

    private func inlineLabelAndValue(_ fact: Centraid_Core_V1_RoomFact) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(fact.label)
                .kitType(.row)
                .foregroundStyle(Surface.ink)
            Spacer(minLength: 8)
            Text(fact.shownValue)
                .kitType(.meta)
                .kitStrong(fact.actionable)
                .foregroundStyle(
                    RoomToneStyle.color(
                        fact.tone, scheme: scheme, accent: accent,
                        neutral: fact.actionable ? Surface.ink : Surface.meta
                    )
                )
                .monospacedDigit()
                .multilineTextAlignment(.trailing)
                .privacySensitive(fact.kind == .secret || fact.sealed)
        }
    }
}

// MARK: - Choice

private struct RoomMenuCard: View {
    let choice: Centraid_Core_V1_RoomChoice
    let callbacks: RoomCallbacks

    @Environment(\.blockInCard) private var blockInCard

    var body: some View {
        let inset: CGFloat = blockInCard || choice.hasMark ? 14 : 16
        let menu = RoomChoiceBlock(choice: choice, callbacks: callbacks, buttonFrame: RoomFieldFrame(horizontal: inset))
            .environment(\.roomCardField, true)
        if blockInCard {
            menu
        } else {
            menu
                .kitCard()
                .padding(.horizontal, CentraidGeometry.pageMargin)
        }
    }
}

struct RoomChoiceBlock: View {
    @Environment(\.choiceInline) private var choiceInline
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    let choice: Centraid_Core_V1_RoomChoice
    let callbacks: RoomCallbacks
    var buttonFrame = RoomFieldFrame()

    @Environment(\.appAccent) private var accent
    @Environment(\.roomCardField) private var inCard
    @Environment(\.roomStacked) private var stacked

    private var margin: CGFloat { inCard ? 0 : CentraidGeometry.pageMargin }

    @State private var seq: UInt64 = 0
    @State private var menuOpen = false
    @State private var menuAbove = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !choice.label.isEmpty, !choice.labelHidden, choice.style != .menu, choice.style != .link {
                let grouped = choice.style == .swatches || choice.style == .glyphs
                Text(choice.label)
                    .kitType(grouped ? .group : .meta)
                    .foregroundStyle(Surface.meta)
                    .accessibilityAddTraits(grouped ? .isHeader : [])
                    .padding(.horizontal, grouped ? CentraidGeometry.pageMargin : margin)
            }
            switch choice.style {
            case .segmented:
                let selectedID = choice.options.first(where: \.selected)?.id ?? ""
                KitSegmented(
                    options: choice.options.map { (key: $0.id, label: $0.label) },
                    selected: selectedID,
                    identifier: choice.selectorID,
                    fills: true,
                    tinted: choice.tinted,
                    groupLabel: choice.label,
                    segmentID: { id, _ in id },
                    onSelect: { pick($0) }
                )
                .padding(choice.carded ? 4 : 0)
                .modifier(CardedTrack(carded: choice.carded))
                .padding(.horizontal, margin)

            case .menu:
                let current = choice.options.first(where: \.selected)?.label ?? ""
                Button {
                    menuOpen = true
                } label: {
                    HStack(spacing: choice.hasMark ? 12 : 8) {
                        if choice.hasMark {
                            RoomMarkView(mark: choice.mark, onTap: { _ in }, size: 32)
                        }
                        if stacked || dynamicTypeSize >= Theme.reflowSize {
                            RoomStackedValue(label: choice.label, value: current)
                            Spacer(minLength: 8)
                        } else {
                            Text(choice.label)
                                .kitType(.row)
                                .foregroundStyle(Surface.ink)
                            Spacer(minLength: 8)
                            Text(current)
                                .kitType(.row)
                                .foregroundStyle(Surface.meta)
                        }
                        CentraidIconView(iconKey: "ChevronsUpDown", tint: Surface.meta, size: 14)
                            .frame(minHeight: CentraidGeometry.targetMinCoarse)
                            .onGeometryChange(for: Bool.self) { icon in
                                guard let viewport = icon.bounds(of: .scrollView) else { return false }
                                return viewport.midY < icon.size.height / 2
                            } action: { menuAbove = $0 }
                            .popover(isPresented: $menuOpen, arrowEdge: menuAbove ? .bottom : .top) {
                                KitMenuList(menu: optionsMenu) { item in
                                    if !choice.multiple { menuOpen = false }
                                    pick(item.selectorID)
                                }
                                .presentationCompactAdaptation(.popover)
                            }
                    }
                    .padding(.horizontal, inCard ? 0 : (choice.hasMark ? 14 : 16))
                    .frame(minHeight: CentraidGeometry.targetMinCoarse)
                    .background(inCard ? Color.clear : Surface.card, in: Surface.cardShape)
                    .padding(.horizontal, inCard ? 0 : 16)
                    .modifier(buttonFrame)
                    .contentShape(Rectangle())
                }
                .buttonStyle(KitRowPress())
                .accessibilityLabel([choice.label, current].filter { !$0.isEmpty }.joined(separator: ", "))
                .accessibilityIdentifier(choice.selectorID)

            case .link:
                let current = choice.options.first(where: \.selected)?.label ?? ""
                Menu {
                    ForEach(choice.options, id: \.id) { option in
                        Toggle(
                            isOn: Binding(get: { option.selected }, set: { _ in pick(option.id) })
                        ) {
                            Text(option.label)
                        }
                    }
                } label: {
                    HStack(spacing: 4) {
                        Text(current)
                            .kitType(.key)
                        CentraidIconView(iconKey: "ChevronDown", tint: Surface.ink, size: 12)
                    }
                    .foregroundStyle(Surface.ink)
                    .padding(.horizontal, margin)
                    .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .accessibilityLabel("\(choice.label), \(current)")
                .accessibilityIdentifier(choice.selectorID)

            case .chips:
                KitWrapLayout(spacing: 8, lineSpacing: dynamicTypeSize >= Theme.reflowSize ? 8 : 0) {
                    ForEach(choice.options, id: \.id) { option in
                        KitChip(
                            label: option.label,
                            selected: option.selected,
                            filled: true,
                            identifier: "\(choice.selectorID)-\(option.id)",
                            action: { pick(option.id) }
                        )
                    }
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)

            case .days:
                HStack(spacing: 0) {
                    ForEach(choice.options, id: \.id) { option in
                        Button { pick(option.id) } label: {
                            Text(option.label.prefix(1))
                                .kitType(option.selected ? .key : .row)
                                .kitHeld()
                                .foregroundStyle(option.selected ? accent.onFill : Surface.ink)
                                .frame(width: 40, height: 40)
                                .background(option.selected ? accent.fill : Surface.fill, in: Circle())
                                .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(option.label)
                        .accessibilityAddTraits(option.selected ? .isSelected : [])
                        .accessibilityIdentifier("\(choice.selectorID)-\(option.id)")
                    }
                }
                .padding(.horizontal, max(margin - 4, 0))

            case .looks:
                PhotoLooksRow(choice: choice, callbacks: callbacks, pick: pick)

            case .swatches:
                LazyVGrid(columns: pickerColumns, alignment: .leading, spacing: 4) {
                    ForEach(choice.options, id: \.id) { option in
                        RoomSwatch(
                            option: option,
                            identifier: "\(choice.selectorID)-\(option.id)",
                            action: { pick(option.id) }
                        )
                    }
                }
                .padding(.horizontal, CentraidGeometry.pageMargin - 4)

            case .glyphs:
                let none = choice.options.first(where: \.id.isEmpty)
                LazyVGrid(columns: pickerColumns, alignment: .leading, spacing: 4) {
                    ForEach(choice.options.filter { !$0.id.isEmpty }, id: \.id) { option in
                        RoomGlyphTile(
                            option: option,
                            identifier: "\(choice.selectorID)-\(option.id)",
                            action: { pick(option.id) }
                        )
                    }
                }
                .padding(.horizontal, CentraidGeometry.pageMargin - 4)
                if let none {
                    SheetRow(
                        label: none.label,
                        selected: none.selected,
                        identifier: "\(choice.selectorID)-none",
                        divider: false,
                        onTap: { pick(none.id) }
                    )
                    .kitCard()
                    .padding(.horizontal, margin)
                }

            case .list, .radio, .unspecified, .UNRECOGNIZED:
                VStack(spacing: 0) {
                    ForEach(Array(choice.options.enumerated()), id: \.element.id) { index, option in
                        let last = index == choice.options.count - 1
                        if option.selected, let choiceInline {
                            HStack(spacing: 12) {
                                choiceInline.environment(\.roomCardField, true)
                                CentraidIconView(iconKey: "Check", tint: Surface.ink, size: 16)
                                    .accessibilityLabel(option.label)
                                    .accessibilityAddTraits(.isSelected)
                                    .accessibilityIdentifier("\(choice.selectorID)-\(option.id)")
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 4)
                            .frame(minHeight: CentraidGeometry.targetMinCoarse + 8)
                            if !last { KitHairline(inset: 12) }
                        } else {
                            SheetRow(
                                label: option.label,
                                detail: option.meta,
                                selected: option.selected,
                                identifier: "\(choice.selectorID)-\(option.id)",
                                divider: !last,
                                onTap: { pick(option.id) }
                            )
                        }
                    }
                }
                .kitCard()
                .padding(.horizontal, margin)
            }
        }
        .padding(.vertical, inCard ? 0 : 4)
    }

    /// Eight to a row, as the boards draw colours and icons; at the largest text the tiles flow by width.
    private var pickerColumns: [GridItem] {
        dynamicTypeSize >= Theme.reflowSize
            ? [GridItem(.adaptive(minimum: 52), spacing: 4)]
            : Array(repeating: GridItem(.flexible(minimum: 40), spacing: 0), count: 8)
    }

    private var optionsMenu: Centraid_Core_V1_RoomMenu {
        .with { menu in
            menu.selectorID = choice.selectorID
            menu.sections = [.with { section in
                section.items = choice.options.map { option in
                    .with { item in
                        item.selectorID = option.id
                        item.label = option.label
                        item.checked = option.selected
                        item.enabled = true
                    }
                }
            }]
        }
    }

    private func pick(_ optionID: String) {
        seq &+= 1
        callbacks.change(choice.selectorID, seq, .option(optionID))
    }
}

/// A colour dot (ListStyle): the option's id is the colour key; the chosen one wears a ring.
private struct RoomSwatch: View {
    let option: Centraid_Core_V1_RoomOption
    let identifier: String
    let action: () -> Void

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let fill = option.hasRgb ? Color(paper: option.rgb) : KitHue.color(option.id, scheme: scheme) ?? Surface.border
        Button(action: action) {
            ZStack {
                Circle().fill(fill).frame(width: 28, height: 28)
                if option.hasRgb {
                    Circle().strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline).frame(width: 28, height: 28)
                }
                if option.selected {
                    Circle().strokeBorder(Surface.ink, lineWidth: 2.5).frame(width: 40, height: 40)
                }
            }
            .frame(maxWidth: .infinity, minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(option.label)
        .accessibilityAddTraits(option.selected ? .isSelected : [])
        .accessibilityIdentifier(identifier)
    }
}

/// A glyph tile (ListStyle): the option's id is the icon key; the empty id is "None", in words.
private struct RoomGlyphTile: View {
    let option: Centraid_Core_V1_RoomOption
    let identifier: String
    let action: () -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.roomPickedHue) private var pickedHue

    var body: some View {
        let tint = option.selected ? KitHue.color(pickedHue, scheme: scheme) ?? Surface.body : Surface.body
        Button(action: action) {
            CentraidIconView(iconKey: option.id, tint: tint, size: 22)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background {
                    if option.selected { Circle().fill(Surface.fill).frame(width: 44, height: 44) }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(option.label)
        .accessibilityAddTraits(option.selected ? .isSelected : [])
        .accessibilityIdentifier(identifier)
    }
}

// MARK: - Figure

private struct RoomFactFace: ViewModifier {
    let mono: Bool

    func body(content: Content) -> some View {
        if mono {
            content.font(.system(.callout, design: .monospaced))
        } else {
            content
        }
    }
}

struct RoomFigureBlock: View {
    let figure: Centraid_Core_V1_RoomFigure
    let onTap: (String) -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.appAccent) private var accent
    @Environment(\.blockInCard) private var inCard
    @Environment(\.isLargestText) private var largestText

    private var valueColor: Color {
        RoomToneStyle.color(figure.tone, scheme: scheme, accent: accent)
    }

    @ViewBuilder private var partViews: some View {
        ForEach(Array(figure.valueParts.enumerated()), id: \.offset) { _, part in
            if part.unit {
                Text(part.text)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
            } else {
                Text(part.text)
                    .kitType(.title)
                    .modifier(RoomFigureDigits(mono: figure.mono))
                    .foregroundStyle(valueColor)
            }
        }
    }

    @ViewBuilder private var valueLine: some View {
        if !figure.valueParts.isEmpty {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .firstTextBaseline, spacing: 8) { partViews }
                KitWrapLayout(spacing: 8, lineSpacing: 2) { partViews }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(figure.value)
        } else if !figure.value.isEmpty {
            if largestText, !figure.compact, !figure.mono,
               figure.value.unicodeScalars.contains(where: { $0.properties.generalCategory == .currencySymbol }) {
                ViewThatFits(in: .horizontal) {
                    valueText(.title).fixedSize()
                    valueText(.section).fixedSize()
                    valueText(.key)
                }
            } else {
                valueText(figure.compact ? .row : .title)
            }
        }
    }

    private func valueText(_ type: KitType) -> some View {
        Text(figure.value)
            .kitType(type)
            .kitStrong(figure.compact)
            .modifier(RoomFigureDigits(mono: figure.mono))
            .foregroundStyle(valueColor)
    }

    private func figureColumn(_ column: Centraid_Core_V1_RoomFigureColumn) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(column.label)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
            Text(column.value)
                .kitType(.key)
                .monospacedDigit()
                .lineLimit(1)
                .minimumScaleFactor(0.6)
                .foregroundStyle(RoomToneStyle.color(column.tone, scheme: scheme, accent: accent))
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    /// AT THE LARGEST TEXT THE COLUMNS STACK, one to a line, the figure beside its name or, when the two
    /// do not share a line, under it: a figure is never cut across lines (the Money month's In, Out, Net).
    private func figureColumnStacked(_ column: Centraid_Core_V1_RoomFigureColumn) -> some View {
        KitWrapLayout(spacing: 8, lineSpacing: 2) {
            columnName(column).fixedSize(horizontal: true, vertical: true)
            columnValue(column).fixedSize(horizontal: true, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    private func columnName(_ column: Centraid_Core_V1_RoomFigureColumn) -> some View {
        Text(column.label).kitType(.meta).foregroundStyle(Surface.meta)
    }

    private func columnValue(_ column: Centraid_Core_V1_RoomFigureColumn) -> some View {
        Text(column.value)
            .kitType(.key)
            .monospacedDigit()
            .foregroundStyle(RoomToneStyle.color(column.tone, scheme: scheme, accent: accent))
    }

    var body: some View {
        let headline = figure.compact && !figure.label.isEmpty && figure.value.isEmpty && figure.valueParts.isEmpty
        let labelledColumns = !figure.label.isEmpty && figure.value.isEmpty && figure.valueParts.isEmpty && !figure.columns.isEmpty && !headline
        let stack = VStack(alignment: .leading, spacing: 4) {
            VStack(alignment: .leading, spacing: 4) {
                if labelledColumns { KitHairline(inset: 0) }
                if headline {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(figure.label)
                            .kitType(.key)
                            .foregroundStyle(Surface.ink)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if !figure.trailing.isEmpty {
                            Text(figure.trailing)
                                .kitType(.meta)
                                .foregroundStyle(Surface.meta)
                        }
                    }
                } else if !figure.label.isEmpty {
                    Text(figure.label)
                        .kitType(figure.bare ? .group : .meta)
                        .foregroundStyle(Surface.meta)
                }
                valueLine
            }
            .accessibilityElement(children: .combine)
            if !figure.chips.isEmpty {
                HStack(spacing: 6) {
                    ForEach(Array(figure.chips.enumerated()), id: \.offset) { _, chip in
                        RoomChipView(chip: chip, onTap: onTap)
                    }
                }
                .padding(.vertical, 4)
            }
            if !figure.segments.isEmpty {
                RoomShareBar(segments: figure.segments)
                    .padding(.top, 6)
            }
            if figure.hasPlanBp {
                RoomFigurePlanBar(planBP: figure.planBp, paceBP: figure.hasPaceBp ? figure.paceBp : nil)
                    .padding(.top, 6)
            }
            if !figure.caption.isEmpty || (!figure.trailing.isEmpty && !headline) {
                let layout = largestText
                    ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2))
                    : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: 8))
                layout {
                    Text(figure.caption)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if !figure.trailing.isEmpty, !headline {
                        Text(figure.trailing)
                            .kitType(.meta)
                            .foregroundStyle(Surface.meta)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            if !figure.note.isEmpty {
                Text(figure.note)
                    .kitType(.meta)
                    .foregroundStyle(RoomToneStyle.color(figure.noteTone, scheme: scheme, accent: accent, neutral: Surface.meta))
            }
            if !figure.columns.isEmpty {
                if !figure.value.isEmpty || (!figure.label.isEmpty && !labelledColumns) {
                    KitHairline(inset: 0)
                        .padding(.top, 8)
                }
                let lines = stride(from: 0, to: figure.columns.count, by: figure.grid ? 2 : max(1, figure.columns.count)).map {
                    Array(figure.columns[$0..<min($0 + (figure.grid ? 2 : figure.columns.count), figure.columns.count)])
                }
                ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                    if largestText {
                        VStack(alignment: .leading, spacing: 6) {
                            ForEach(Array(line.enumerated()), id: \.offset) { _, column in
                                figureColumnStacked(column)
                            }
                        }
                        .padding(.top, 4)
                    } else {
                        HStack(alignment: .top, spacing: 8) {
                            ForEach(Array(line.enumerated()), id: \.offset) { _, column in
                                figureColumn(column)
                            }
                            if figure.grid, line.count < 2 { Color.clear.frame(maxWidth: .infinity) }
                        }
                        .padding(.top, 4)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)

        let placed = Group {
            if inCard {
                stack.padding(.horizontal, 14).padding(.vertical, 10)
            } else if figure.bare {
                stack
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .padding(.vertical, 4)
            } else {
                stack
                    .padding(14)
                    .kitCard()
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .padding(.vertical, 4)
            }
        }

        if !figure.selectorID.isEmpty {
            Button { onTap(figure.selectorID) } label: { placed }
                .buttonStyle(.plain)
                .accessibilityIdentifier(figure.selectorID)
        } else {
            placed
        }
    }
}

private struct RoomFigureDigits: ViewModifier {
    let mono: Bool

    func body(content: Content) -> some View {
        if mono {
            content.font(.system(.title, design: .monospaced).weight(.bold))
        } else {
            content.monospacedDigit()
        }
    }
}

/// A stacked bar of shares, each in its hue, in one rounded capsule.
private struct RoomShareBar: View {
    let segments: [Centraid_Core_V1_RoomShare]

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        GeometryReader { geo in
            HStack(spacing: 0) {
                ForEach(Array(segments.enumerated()), id: \.offset) { _, share in
                    Rectangle()
                        .fill(KitHue.color(share.hueKey, scheme: scheme) ?? Color(CentraidAsset.stateAmberTint))
                        .frame(width: geo.size.width * CGFloat(min(share.shareBp, 10_000)) / 10_000)
                }
                Spacer(minLength: 0)
            }
        }
        .frame(height: 14)
        .clipShape(Capsule())
        .padding(.vertical, 3)
        .accessibilityHidden(true)
    }
}

/// The plan bar of a month figure: the fill in the app's colour on its tint, and the pace tick in ink.
private struct RoomFigurePlanBar: View {
    let planBP: UInt32
    let paceBP: UInt32?

    @Environment(\.appAccent) private var accent
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        GeometryReader { geo in
            let width = geo.size.width
            ZStack(alignment: .leading) {
                Capsule().fill(accent.tint ?? accent.wash(dark: scheme == .dark))
                Capsule()
                    .fill(accent.fill)
                    .frame(width: width * CGFloat(min(planBP, 10_000)) / 10_000)
                if let paceBP {
                    Rectangle()
                        .fill(Surface.ink)
                        .frame(width: 2, height: 14)
                        .offset(x: width * CGFloat(min(paceBP, 10_000)) / 10_000 - 1)
                }
            }
        }
        .frame(height: 8)
        .padding(.vertical, 3)
        .accessibilityHidden(true)
    }
}

// MARK: - Prose

private struct ProseCardKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    /// Home's day-zero prose is a white rounded card above the widgets, as the welcome board draws it.
    var proseCard: Bool {
        get { self[ProseCardKey.self] }
        set { self[ProseCardKey.self] = newValue }
    }
}

struct RoomProseBlock: View {
    let prose: Centraid_Core_V1_RoomProse
    let onTap: (String) -> Void
    var onCanvas: (Centraid_Core_V1_RoomCanvasEvent) -> Void = { _ in }

    @Environment(\.proseCard) private var card
    @Environment(\.rowInCard) private var inCard
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var places = ProsePlaces()

    private var inset: CGFloat { inCard == .no ? CentraidGeometry.pageMargin : 14 }

    var body: some View {
        if !prose.lead.isEmpty {
            HStack(spacing: 10) {
                CentraidIconView(iconKey: prose.lead, tint: Surface.meta, size: 14)
                    .frame(width: 28, height: 28)
                    .background(Surface.fill, in: Circle())
                Text(prose.text)
                    .kitType(.row)
                    .foregroundStyle(Surface.meta)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .padding(.vertical, 4)
        } else if prose.strong {
            Text(prose.text)
                .kitType(.key)
                .foregroundStyle(Surface.ink)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.vertical, 4)
        } else if prose.quiet {
            Text(prose.text)
                .kitType(prose.small ? .meta : .row)
                .foregroundStyle(Surface.meta)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, inset)
                .padding(.vertical, prose.small ? 4 : 8)
        } else if prose.carded {
            Text(prose.text)
                .kitType(.row)
                .foregroundStyle(Surface.meta)
                .multilineTextAlignment(.center)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 40)
                .padding(.horizontal, 16)
                .kitCard()
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.vertical, 4)
        } else if prose.centred {
            Text(prose.text)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
                .multilineTextAlignment(.center)
                .frame(maxWidth: .infinity)
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.vertical, 8)
        } else if !prose.editSelectorID.isEmpty {
            editableWords
        } else if prose.hasMark {
            HStack(alignment: .center, spacing: 12) {
                RoomMarkView(mark: prose.mark, onTap: onTap, size: 32)
                content
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .kitCard()
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .padding(.vertical, 4)
        } else if card {
            content
                .padding(.horizontal, 14)
                .padding(.vertical, 12)
                .kitCard()
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.bottom, 10)
        } else {
            content
                .padding(.horizontal, inset)
                .padding(.vertical, inCard == .no ? 6 : 10)
        }
    }

    /// The words a tap can land in: the formatted lines, or plain words as one line.
    private var tapLines: [Centraid_Core_V1_RoomRichLine] {
        if !prose.rich.isEmpty { return prose.rich }
        var line = Centraid_Core_V1_RoomRichLine()
        var words = Centraid_Core_V1_RoomRichSpan()
        words.text = prose.text
        line.spans = [words]
        return [line]
    }

    private func edit(at tap: ProseTap?, in lines: [Centraid_Core_V1_RoomRichLine]) {
        guard let tap else { return onTap(prose.editSelectorID) }
        let line = lines[tap.line]
        let role: KitType = line.kind == .heading && line.level <= 2 ? .section : .row
        var event = Centraid_Core_V1_RoomCanvasEvent()
        event.selectorID = prose.editSelectorID
        event.proseTap.line = UInt32(tap.line)
        event.proseTap.within = UInt32(tap.offset(
            in: line.spans.map(\.text).joined(), font: Theme.uiFont(role.role, scheme, typeSize)
        ))
        onCanvas(event)
    }

    private var editableWords: some View {
        let lines = tapLines
        return Group {
            if !prose.rich.isEmpty {
                KitRichText(lines: prose.rich, places: places, onTap: onTap)
            } else {
                Text(prose.text)
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                    .fixedSize(horizontal: false, vertical: true)
                    .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(ProsePlaces.space)) } action: {
                        places.frames[0] = $0
                    }
            }
        }
        .frame(maxWidth: .infinity, minHeight: 120, alignment: .topLeading)
        .padding(.horizontal, 22)
        .padding(.vertical, 20)
        .background(Surface.card, in: RoundedRectangle(cornerRadius: 4, style: .continuous))
        .modifier(KitEditProse(lines: lines, label: KitWords.DOC_EDITOR_BODY, places: places) { edit(at: $0, in: lines) })
        .modifier(RoomOptionalA11y(label: prose.text.isEmpty ? KitWords.DOC_EDITOR_BODY : ""))
        .accessibilityIdentifier(prose.editSelectorID)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 8)
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: 6) {
            if !prose.rich.isEmpty {
                KitRichText(lines: prose.rich, small: prose.small, onTap: onTap)
            } else if card || prose.hasMark {
                Text(prose.text)
                    .centraidType("body")
                    .foregroundStyle(Surface.body)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                Text(prose.text)
                    .kitType(.meta)
                    .foregroundStyle(Surface.body)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !prose.spans.isEmpty {
                HStack(spacing: 12) {
                    ForEach(Array(prose.spans.enumerated()), id: \.offset) { _, span in
                        let label = spanLabel(span)
                        if !label.isEmpty {
                            KitLink(label: label, dense: true, identifier: span.selectorID) {
                                onTap(span.selectorID)
                            }
                        }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func spanLabel(_ span: Centraid_Core_V1_RoomLinkSpan) -> String {
        let utf8 = prose.text.utf8
        let start = Int(span.start)
        let end = Int(span.end)
        guard start >= 0, end > start, end <= utf8.count else { return "" }
        let sIdx = utf8.index(utf8.startIndex, offsetBy: start)
        let eIdx = utf8.index(utf8.startIndex, offsetBy: end)
        return String(prose.text[sIdx..<eIdx])
    }
}

// MARK: - Media

extension Centraid_Core_V1_RoomMediaKind {
    var placeholderIcon: String {
        switch self {
        case .video: return "Video"
        case .scan: return "Camera"
        case .file: return "FileText"
        case .image, .unspecified, .UNRECOGNIZED: return "Image"
        }
    }
}

struct RoomMediaPicture: View {
    let media: Centraid_Core_V1_RoomMedia
    var lifted = false
    var onPages: (Int) -> Void = { _ in }

    @Environment(\.colorScheme) private var scheme
    @Environment(\.roomPhotoPaths) private var photoPaths
    @Environment(\.roomDocumentFile) private var documentFile
    @State private var location: PhotoContentLocation?

    var body: some View {
        let ratio = media.aspectMilli > 0 ? CGFloat(media.aspectMilli) / 1000.0 : 16.0 / 9.0
        Group {
            if let location {
                ContentImage(
                    path: location.path, assetIdentifier: location.assetIdentifier, videoMediaType: location.videoMediaType, fit: true,
                    placeholderIcon: media.kind.placeholderIcon
                )
                    .frame(maxWidth: .infinity)
                    .shadow(color: Color.black.opacity(lifted ? 0.12 : 0), radius: 12, y: 4)
            } else {
                Surface.cardShape
                    .fill(media.kind == .file ? Surface.fill : KitHue.color(media.thumb.hueKey, scheme: scheme) ?? Surface.fill)
                    .aspectRatio(ratio, contentMode: .fit)
                    .overlay {
                        CentraidIconView(iconKey: media.kind.placeholderIcon, tint: Surface.meta, size: 28)
                        if media.openLabel.isEmpty, !media.thumb.contentHash.isEmpty {
                            DocPreviewView(thumb: media.thumb, fitPicture: true)
                        }
                    }
            }
        }
        .task(id: [media.thumb.ref, media.thumb.contentHash, media.openLabel]) {
            let loaded = await RoomMediaBlock.previewLocation(for: media, resolve: photoPaths, documentFile: documentFile)
            guard !Task.isCancelled else { return }
            location = loaded
            guard !media.openLabel.isEmpty, let path = loaded?.path else { return }
            let count = await DocPreviewView.pageCount(of: path)
            guard !Task.isCancelled else { return }
            onPages(count)
        }
    }
}

struct RoomMediaBlock: View {
    let media: Centraid_Core_V1_RoomMedia
    let onTap: (String) -> Void

    @State private var pages: (hash: String, count: Int)?

    private var pageLabel: String {
        guard !media.openLabel.isEmpty, let pages, pages.hash == media.thumb.contentHash, pages.count > 0 else { return "" }
        return KitWords.pageOf(n: "1", m: String(pages.count))
    }

    static func previewLocation(
        for media: Centraid_Core_V1_RoomMedia,
        resolve: (@MainActor ([String]) async -> [String: PhotoContentLocation])?,
        documentFile: (@MainActor (String) async -> String?)?
    ) async -> PhotoContentLocation? {
        let ref = media.thumb.ref
        if let resolve, RoomStore.isOpaquePhotoReference(ref), let resolved = await resolve([ref])[ref] {
            return resolved
        }
        let hash = media.thumb.contentHash
        guard !Task.isCancelled, !media.openLabel.isEmpty, !hash.isEmpty, let documentFile,
              let path = await documentFile(hash) else { return nil }
        return PhotoContentLocation(path: path, assetIdentifier: nil)
    }

    var body: some View {
        let tile = VStack(alignment: .leading, spacing: 6) {
            if !media.openLabel.isEmpty {
                HStack(spacing: 12) {
                    Text(media.openLabel).kitType(.key).foregroundStyle(Surface.ink)
                    Spacer(minLength: 0)
                    if !pageLabel.isEmpty { Text(pageLabel).kitType(.meta).foregroundStyle(Surface.meta) }
                }
                .frame(minHeight: CentraidGeometry.targetMinCoarse)
            }
            ZStack(alignment: .bottomTrailing) {
                RoomMediaPicture(media: media, lifted: true) { pages = (media.thumb.contentHash, $0) }
                if !media.durationLabel.isEmpty {
                    Text(media.durationLabel)
                        .kitType(.badge)
                        .foregroundStyle(Color.white)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 3)
                        .background(Color.black.opacity(0.65), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                        .padding(8)
                }
            }
            if !media.caption.isEmpty {
                Text(media.caption)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 6)
        .contentShape(Rectangle())

        if !media.selectorID.isEmpty {
            Button { onTap(media.selectorID) } label: { tile }
                .buttonStyle(.plain)
                .accessibilityLabel([media.openLabel, media.thumb.alt, pageLabel].filter { !$0.isEmpty }.joined(separator: ", "))
                .accessibilityIdentifier(media.selectorID)
        } else {
            tile
        }
    }
}

// MARK: - Progress

struct RoomProgressBlock: View {
    let progress: Centraid_Core_V1_RoomProgress
    let onTap: (String) -> Void

    @Environment(\.appAccent) private var accent

    var body: some View {
        let speakFraction = !progress.courtyard && progress.total > 0 && progress.countLabel.isEmpty
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(progress.label)
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                    .accessibilityHidden(speakFraction)
                Spacer(minLength: 8)
                if !progress.countLabel.isEmpty {
                    Text(progress.countLabel)
                        .kitType(.meta)
                        .monospacedDigit()
                        .foregroundStyle(Surface.meta)
                }
            }
            if progress.courtyard {
                CourtyardLoader(size: 44)
                    .frame(maxWidth: .infinity)
                    .accessibilityHidden(true)
            } else {
                KitProgressBar(
                    label: progress.label,
                    fraction: progress.total > 0 ? Double(progress.done) / Double(progress.total) : 0,
                    height: 6,
                    fill: accent.fill,
                    track: Surface.fill
                )
                .accessibilityHidden(!speakFraction)
            }
            if progress.hasCancel, !progress.cancel.label.isEmpty {
                KitOutlineButton(
                    label: progress.cancel.label,
                    action: { onTap(progress.cancel.selectorID) }
                )
                .disabled(!progress.cancel.enabled)
                .accessibilityIdentifier(progress.cancel.selectorID)
            }
        }
        .padding(14)
        .kitCard()
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 6)
    }
}

// MARK: - Empty

struct RoomEmptyBlock: View {
    let empty: Centraid_Core_V1_RoomEmpty
    let onTap: (String) -> Void

    var body: some View {
        var kitEmpty = Centraid_Core_V1_EmptyState()
        kitEmpty.headline = empty.title
        kitEmpty.body = empty.body
        kitEmpty.iconKey = empty.glyph.icon
        kitEmpty.actionLabel = empty.hasAction ? empty.action.label : ""
        return EmptyStateView(
            kitEmpty,
            quietAction: empty.hasAction && empty.action.quiet,
            actionIconKey: empty.hasAction ? empty.action.icon : "",
            actionIdentifier: empty.hasAction ? empty.action.selectorID : "kit-empty-action",
            also: empty.hasAlso ? .init(label: empty.also.label, identifier: empty.also.selectorID) { onTap(empty.also.selectorID) } : nil,
            onAction: empty.hasAction && empty.action.enabled ? { onTap(empty.action.selectorID) } : nil
        )
    }
}

// MARK: - Wall

struct RoomWallBlock: View {
    let wall: Centraid_Core_V1_RoomWall
    let onTap: (String) -> Void

    @ScaledMetric(relativeTo: .title) private var lockTile: CGFloat = 64
    @Environment(\.appAccent) private var accent
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let side = min(lockTile, 112)
        VStack(alignment: .leading, spacing: 0) {
            CentraidIconView(iconKey: "Lock", tint: accent.text, size: side * 0.47)
                .frame(width: side, height: side)
                .background(accent.wash(dark: scheme == .dark), in: Circle())
                .accessibilityHidden(true)
            Text(wall.title)
                .kitType(.section)
                .foregroundStyle(Surface.ink)
                .padding(.top, 18)
                .padding(.bottom, 8)
                .accessibilityAddTraits(.isHeader)
            if !wall.body.isEmpty {
                Text(wall.body)
                    .kitType(.row)
                    .foregroundStyle(Surface.body)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !wall.note.isEmpty {
                Text(wall.note)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 10)
            }
            if !wall.failure.isEmpty {
                Text(wall.failure)
                    .kitType(.meta)
                    .foregroundStyle(Surface.ink)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Surface.fill, in: RoundedRectangle(cornerRadius: 10))
                    .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Surface.border, lineWidth: 1))
                    .accessibilityAddTraits(.updatesFrequently)
                    .padding(.top, 16)
            }
            if wall.hasUnlock, !wall.unlock.label.isEmpty {
                RoomPrimaryButton(action: wall.unlock, iconKey: wall.unlock.icon, onTap: onTap)
                    .padding(.top, 20)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 40)
    }
}

// MARK: - Tiles

struct RoomTilesBlock: View {
    let tiles: Centraid_Core_V1_RoomTiles
    let onTap: (String) -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    private var columns: [GridItem] {
        let count = dynamicTypeSize >= Theme.reflowSize ? 1 : 2
        return Array(repeating: GridItem(.flexible(), spacing: 12), count: count)
    }

    var body: some View {
        LazyVGrid(columns: columns, spacing: 12) {
            ForEach(tiles.tiles, id: \.selectorID) { tile in
                Button { onTap(tile.selectorID) } label: {
                    VStack(alignment: .leading, spacing: tiles.compact ? 2 : 8) {
                        if !tiles.compact, tile.hasGlyph, !tile.glyph.icon.isEmpty {
                            let fill: Color? = KitHue.color(tile.glyph.hueKey, scheme: scheme)
                            KitTile(iconKey: tile.glyph.icon, size: 36, fill: fill)
                        }
                        Text(tile.label)
                            .kitType(.key)
                            .foregroundStyle(Surface.ink)
                            .fixedSize(horizontal: false, vertical: true)
                        if !tile.subtitle.isEmpty {
                            Text(tile.subtitle)
                                .kitType(.meta)
                                .foregroundStyle(Surface.meta)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .frame(maxWidth: .infinity, minHeight: tiles.compact ? 0 : 96, alignment: .topLeading)
                    .padding(tiles.compact ? 12 : 14)
                    .kitCard()
                    .contentShape(Surface.cardShape)
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier(tile.selectorID)
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 8)
    }
}

// MARK: - Trash

/// A META LINE OF PARTS: joined by a dot while they fit on one line, one part to a line when they do
/// not, so no line ends in a stranded dot.
struct PartsMeta: View {
    let text: String

    var body: some View {
        let parts = text.components(separatedBy: " · ").filter { !$0.isEmpty }
        ViewThatFits(in: .horizontal) {
            Text(parts.joined(separator: " · "))
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(parts.enumerated()), id: \.offset) { _, part in
                    Text(part).kitType(.meta).foregroundStyle(Surface.meta).kitLineLimit(2, wide: 6)
                }
            }
        }
    }
}

struct RoomTrashBlock: View {
    let trash: Centraid_Core_V1_RoomTrash
    let onTap: (String) -> Void

    @Environment(\.appAccent) private var accent

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if !trash.heading.isEmpty {
                Text(trash.heading)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .accessibilityAddTraits(.isHeader)
            }
            if !trash.rows.isEmpty {
                VStack(spacing: 0) {
                    VStack(spacing: 0) {
                        ForEach(Array(trash.rows.enumerated()), id: \.offset) { index, row in
                            TrashRowView(row: row, accent: Surface.ink, onTap: onTap)
                                .overlay(alignment: .bottom) {
                                    if index + 1 < trash.rows.count {
                                        KitHairline(inset: KitRowDivider.start(inset: 14, marks: row.hasMark ? [30] : []))
                                    }
                                }
                        }
                    }
                    .kitCard()
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    NextPageFoot(selectorID: trash.nextPageSelectorID, failed: trash.nextPageFailed, onTap: onTap)
                }
            }
            if trash.hasEmptyTrash, !trash.emptyTrash.label.isEmpty {
                Button { onTap(trash.emptyTrash.selectorID) } label: {
                    Text(trash.emptyTrash.label)
                        .kitType(.key)
                        .foregroundStyle(StateColor.red.text)
                        .frame(minHeight: CentraidGeometry.targetMinCoarse)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(!trash.emptyTrash.enabled)
                .accessibilityIdentifier(trash.emptyTrash.selectorID)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.top, 2)
            }
        }
    }
}

private struct TrashRowView: View {
    let row: Centraid_Core_V1_RoomTrashRow
    let accent: Color
    let onTap: (String) -> Void

    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8))
            : AnyLayout(HStackLayout(spacing: 12))
        return layout {
            if row.selectorID.isEmpty {
                words
            } else {
                Button { onTap(row.selectorID) } label: { words.contentShape(Rectangle()) }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier(row.selectorID)
            }
            if !row.restoreSelectorID.isEmpty {
                Button { onTap(row.restoreSelectorID) } label: {
                    Text(KitWords.TRASH_RESTORE)
                        .kitType(.action)
                        .foregroundStyle(accent)
                        .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(KitWords.TRASH_RESTORE), \(row.title)")
                .accessibilityIdentifier(row.restoreSelectorID)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(Surface.card)
        .contentShape(Rectangle())
        .contextMenu {
            if !row.restoreSelectorID.isEmpty {
                Button(KitWords.TRASH_RESTORE) { onTap(row.restoreSelectorID) }
            }
            if !row.purgeSelectorID.isEmpty {
                Button(KitWords.TRASH_PURGE, role: .destructive) { onTap(row.purgeSelectorID) }
            }
        }
        .modifier(RoomSwipeModifier(swipes: [purge], onTap: onTap))
        .accessibilityActions {
            if !row.purgeSelectorID.isEmpty {
                Button("\(KitWords.TRASH_PURGE), \(row.title)") { onTap(row.purgeSelectorID) }
            }
        }
    }

    private var words: some View {
        HStack(spacing: 12) {
            if row.hasMark {
                if case .glyph(let glyph)? = row.mark.kind, glyph.hueKey.isEmpty {
                    KitTile(iconKey: glyph.icon, size: 30, neutral: true)
                } else {
                    RoomMarkView(mark: row.mark, onTap: onTap, size: 30)
                }
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(row.title)
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                if !row.detail.isEmpty { PartsMeta(text: row.detail) }
                if !row.meta.isEmpty { PartsMeta(text: row.meta) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var purge: Centraid_Core_V1_RoomSwipe {
        .with {
            $0.selectorID = row.purgeSelectorID
            $0.label = KitWords.TRASH_PURGE
            $0.icon = "Trash"
        }
    }
}


// MARK: - Confirm

struct RoomConfirmBlock: View {
    let confirm: Centraid_Core_V1_RoomConfirm
    let onTap: (String) -> Void

    var body: some View {
        ConfirmSheet(
            confirm,
            onConfirm: { onTap(confirm.confirmSelectorID) },
            onDismiss: { onTap(confirm.cancelSelectorID) }
        )
    }
}

// MARK: - Menu (inline / sheet)

struct RoomMenuBlock: View {
    let menu: Centraid_Core_V1_RoomMenu
    let onTap: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(Array(menu.sections.enumerated()), id: \.offset) { _, section in
                VStack(alignment: .leading, spacing: 0) {
                    if !section.heading.isEmpty {
                        Text(section.heading)
                            .kitType(.meta)
                            .foregroundStyle(Surface.meta)
                            .padding(.bottom, 4)
                    }
                    VStack(spacing: 0) {
                        ForEach(section.items, id: \.selectorID) { item in
                            let row = SheetRow(menuItem: item, onTap: onTap)
                            if item.submenu.isEmpty {
                                row.disabled(!item.enabled)
                            } else {
                                Menu {
                                    ForEach(item.submenu, id: \.selectorID) { sub in
                                        Button(role: sub.destructive ? .destructive : nil) {
                                            onTap(sub.selectorID)
                                        } label: {
                                            Text(sub.label)
                                        }
                                        .disabled(!sub.enabled)
                                    }
                                } label: {
                                    row.allowsHitTesting(false)
                                }
                                .disabled(!item.enabled)
                            }
                        }
                    }
                    .sheetRowGroup()
                }
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
    }
}

// MARK: - Document cards

/// Docs' Recents (`Docs.dc.html`): cards three to a row, each the kind's glyph on a quiet tile with
/// its badge, then the name and when it changed. Two to a row at the largest text sizes.
struct RoomDocCardsBlock: View {
    let cards: Centraid_Core_V1_RoomDocCards
    let callbacks: RoomCallbacks

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        LazyVGrid(
            columns: Array(
                repeating: GridItem(.flexible(), spacing: 12, alignment: .top),
                count: dynamicTypeSize >= Theme.reflowSize ? 1 : 3
            ),
            alignment: .leading,
            spacing: 12
        ) {
            ForEach(Array(cards.cards.enumerated()), id: \.offset) { _, card in
                RoomDocCardView(card: card, callbacks: callbacks)
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 8)
    }
}

private struct RoomDocCardView: View {
    let card: Centraid_Core_V1_RoomDocCard
    let callbacks: RoomCallbacks

    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var thumbLocation: PhotoContentLocation?

    private var shape: RoundedRectangle {
        Surface.cardShape
    }

    var body: some View {
        Button { callbacks.tap(card.selectorID) } label: {
            VStack(alignment: typeSize >= Theme.reflowSize ? .center : .leading, spacing: 6) {
                shape
                    .fill(Surface.card)
                    .overlay(shape.strokeBorder(Surface.line, lineWidth: CentraidGeometry.hairline))
                    .aspectRatio(0.8, contentMode: .fit)
                    .overlay {
                        if let thumbLocation {
                            ContentImage(
                                path: thumbLocation.path,
                                assetIdentifier: thumbLocation.assetIdentifier, videoMediaType: thumbLocation.videoMediaType,
                                targetEdge: 240,
                                fit: false
                            )
                        } else {
                            CentraidIconView(
                                iconKey: card.glyph.icon,
                                tint: AppAccent(card.glyph.hueKey).text,
                                size: 28
                            )
                        }
                        if card.hasThumb {
                            DocPreviewView(
                                thumb: card.thumb,
                                textBottomInset: card.badge.isEmpty ? 0 : 28,
                                fitPicture: !card.thumb.mediaType.hasPrefix("image/")
                            )
                            .accessibilityHidden(true)
                        }
                    }
                    .clipShape(shape)
                    .overlay(alignment: .bottomLeading) {
                        if !card.badge.isEmpty {
                            Text(card.badge)
                                .kitType(.badge)
                                .fixedSize()
                                .kitStrong()
                                .foregroundStyle(Surface.page)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(Surface.ink, in: RoundedRectangle(cornerRadius: 5, style: .continuous))
                                .padding(8)
                                .dynamicTypeSize(...Theme.reflowSize)
                                .accessibilityIdentifier("docs-tile-badge/\(card.selectorID)")
                        }
                    }
                    .overlay(alignment: .topTrailing) {
                        if card.picking {
                            RoomPickBox(on: card.selected).background(Surface.card, in: Circle()).padding(8)
                        }
                    }
                    .frame(maxWidth: typeSize >= Theme.reflowSize ? 120 : .infinity)
                Text(card.title)
                    .kitType(.meta)
                    .foregroundStyle(Surface.ink)
                    .lineLimit(2)
                    .truncationMode(.tail)
                    .accessibilityIdentifier("docs-tile-text/title/\(card.selectorID)")
                Text(card.meta)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .lineLimit(2)
                    .truncationMode(.tail)
                    .accessibilityIdentifier("docs-tile-text/meta/\(card.selectorID)")
            }
            .multilineTextAlignment(typeSize >= Theme.reflowSize ? .center : .leading)
            .frame(maxWidth: .infinity, alignment: typeSize >= Theme.reflowSize ? .center : .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(card.a11YLabel)
        .accessibilityAddTraits(card.picking && card.selected ? .isSelected : [])
        .accessibilityIdentifier(card.selectorID)
        .modifier(RoomContextMenuModifier(menu: card.hasMenu ? card.menu : nil, onTap: callbacks.tap))
        .task(id: card.thumb.ref) {
            guard card.hasThumb, let resolve = callbacks.photoPaths,
                  RoomStore.isOpaquePhotoReference(card.thumb.ref) else { return }
            let loaded = await resolve([card.thumb.ref])
            guard !Task.isCancelled else { return }
            thumbLocation = loaded[card.thumb.ref]
        }
    }
}

private struct OwnCard: ViewModifier {
    let inCard: Bool

    func body(content: Content) -> some View {
        if inCard {
            content
        } else {
            content.kitCard().padding(.horizontal, CentraidGeometry.pageMargin)
        }
    }
}

/// Where a dragged row lands: the movable row it now stands before, "" when it is last.
enum RoomReorder {
    static func before(rows: [Centraid_Core_V1_RoomRow], over target: Int, lowerHalf: Bool) -> String {
        rows.dropFirst(target + (lowerHalf ? 1 : 0)).first { !$0.moveSelectorID.isEmpty }?.selectorID ?? ""
    }
}

private struct RoomRowDrag: ViewModifier {
    let rows: [Centraid_Core_V1_RoomRow]
    let index: Int
    let callbacks: RoomCallbacks

    @State private var height: CGFloat = 0
    @State private var seq: UInt64 = 0

    func body(content: Content) -> some View {
        if index < rows.count, !rows[index].moveSelectorID.isEmpty {
            content
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
                .draggable(rows[index].moveSelectorID)
                .dropDestination(for: String.self) { dropped, location in
                    guard let moved = dropped.first, moved != rows[index].moveSelectorID else { return false }
                    let before = RoomReorder.before(rows: rows, over: index, lowerHalf: location.y > height / 2)
                    seq &+= 1
                    callbacks.change(moved, seq, .option(before))
                    return true
                }
        } else {
            content
        }
    }
}

private struct CardedTrack: ViewModifier {
    let carded: Bool

    func body(content: Content) -> some View {
        if carded { content.kitCard() } else { content }
    }
}
