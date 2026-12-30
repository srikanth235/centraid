import SwiftUI

/// THE FRAME BEFORE A ROOM HAS DRAWN: the page and nothing on it.
struct BarePaper: View {
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        Theme.color("bg", scheme).ignoresSafeArea()
    }
}

private extension Centraid_Core_V1_Room {
    var isLoading: Bool {
        if case .loading? = state { return true }
        return false
    }
}

private struct RoomsCoveredKey: EnvironmentKey {
    static let defaultValue = false
}

private struct PageAsksKey: EnvironmentKey {
    static let defaultValue = false
}

private struct ChatStatusKey: EnvironmentKey {
    static let defaultValue: Centraid_Core_V1_RoomStatusLine? = nil
}

extension EnvironmentValues {
    /// Chat's status line floats over the conversation, above the composer, so it never moves either.
    var chatStatus: Centraid_Core_V1_RoomStatusLine? {
        get { self[ChatStatusKey.self] }
        set { self[ChatStatusKey.self] = newValue }
    }

    /// Another place (Backup) is drawn over the rooms: their bars stand down.
    /// Something the page asked for, a sheet or the photo picker, is up and may still answer.
    var pageAsks: Bool {
        get { self[PageAsksKey.self] }
        set { self[PageAsksKey.self] = newValue }
    }

    var roomsCovered: Bool {
        get { self[RoomsCoveredKey.self] }
        set { self[RoomsCoveredKey.self] = newValue }
    }
}

struct RoomHostView: View {
    @ObservedObject var store: RoomStore

    var body: some View {
        // No NavigationStack here: the app's typed stack (`ShellModel.path`) already holds this view, and
        // a nested untyped one took the shell's pushes and crashed comparing `Route` to its own path.
        Group {
            if let shown = store.topRoom {
                RoomView(shown: store.presentingEdits(in: shown), store: store)
                    .id(shown.instance)
                    .onChange(of: shown.room.isLoading, initial: true) { _, loading in
                        if !loading { LaunchHandoff.shared.firstScreenDrawn() }
                    }
            } else {
                BarePaper()
            }
        }
        .sheet(
            isPresented: Binding(
                get: { store.sheet != nil },
                set: { presented in if !presented { store.dismissSheet() } }
            )
        ) {
            if let shown = store.sheet {
                RoomView(shown: store.presentingEdits(in: shown), store: store)
                    .id(shown.instance)
                    .modifier(RoutedSheetDetents(fits: shown.room.isStandaloneConfirm || shown.room.isCompactSheet, tall: shown.room.opensTall))
                    .presentationDragIndicator(.visible)
                    .sheetPageGround()
                    .kitRootTint()
            }
        }
        .fullScreenCover(
            isPresented: Binding(
                get: { store.stage != nil },
                set: { presented in if !presented { store.dismissStage() } }
            )
        ) {
            if let shown = store.stage {
                RoomView(shown: store.presentingEdits(in: shown), store: store)
                    .id(shown.instance)
            }
        }
        .overlay { ChatDrawerHost(store: store) }
        .task {
            await store.start()
        }
    }
}

struct EdgeSwipeHome: View {
    @Environment(\.layoutDirection) private var direction
    let navigate: () -> Void
    static let width: CGFloat = 16

    static func selector(in room: Centraid_Core_V1_Room) -> String? {
        guard room.kind == .appPlace, room.hasBand, !room.band.homeSelectorID.isEmpty,
              !room.header.hasBack, !room.search.open, !room.selection.on else { return nil }
        return room.band.homeSelectorID
    }

    /// RoomStore changes the top room in place. UIKit's pop gesture only
    /// handles destinations on the separate NavigationStack.
    static func navigationSelector(in room: Centraid_Core_V1_Room, active: Bool) -> String? {
        guard active, !room.header.hasLockup, !room.search.open, !room.selection.on else { return nil }
        if room.kind == .chat {
            return room.header.keys.first { $0.role == .leading && !$0.selectorID.isEmpty }?.selectorID
        }
        guard room.kind == .pushedPage else { return selector(in: room) }
        guard case .ready? = room.state, room.header.hasBack, !room.header.back.selectorID.isEmpty else { return nil }
        return room.header.back.selectorID
    }

    static func accepts(_ drag: CGSize, rightToLeft: Bool) -> Bool {
        let inward = rightToLeft ? -drag.width : drag.width
        return inward > 64 && abs(drag.height) < inward
    }

    var body: some View {
        let rtl = direction == .rightToLeft
        SidewaysPan(inwardFromRight: rtl) { translation in
            if Self.accepts(translation, rightToLeft: rtl) { navigate() }
        }
        .frame(width: Self.width)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

struct RoomView: View {
    @Environment(\.dynamicTypeSize) private var bandTypeSize

    /// AT THE LARGEST TEXT AN APP'S BAND FOLDS to the current tab and More, the other tabs in the sheet
    /// (owner, #1273: the board's Docs and Health at the largest size). Home's own band has no Home
    /// key and keeps Home, Chat and Backup, as `LargeTextHome` draws it.
    private var bandFolded: Bool {
        bandTypeSize >= Theme.reflowSize && room.hasBand && room.band.tabs.count > 2
            && !room.band.homeSelectorID.isEmpty
            && !(room.band.homeSelectorID.isEmpty && room.band.searchSelectorID.isEmpty
                && !room.band.hasMore && room.band.moreSelectorID.isEmpty)
    }

    let shown: Centraid_Core_V1_RoomShown
    @ObservedObject var store: RoomStore
    @ObservedObject private var documentPreview = DocumentPreview.shared
    var isOverlay = false

    @Environment(\.colorScheme) private var scheme
    @State private var typing = RoomTyping()
    @State private var film = FilmPreview()
    @State private var avatars: [String: String] = [:]
    @State private var moreMenuPresented = false
    @State private var photoScroll = PhotoScrollState()
    @State private var photoHeaderInset = PhotoGridMath.headerInset

    #if DEBUG
    @ObservedObject private var devShell = DevShell.shared

    private func takeDevShell() {
        guard devShell.pending == "shell:more", store.topRoom?.instance == shown.instance, store.sheet == nil else { return }
        devShell.pending = nil
        openMore()
    }
    #endif

    private func openMore() {
        if bandFolded {
            moreMenuPresented = true
            return
        }
        switch RoomMoreRoute.resolve(hasBand: room.hasBand, band: room.band) {
        case .menu:
            moreMenuPresented = true
        case let .selector(selectorID):
            callbacks.tap(selectorID)
        case .none:
            break
        }
    }

    private var room: Centraid_Core_V1_Room { shown.room }

    private var hasRoundHero: Bool {
        room.ready.blocks.prefix(2).contains { block in
            guard case .hero(let hero)? = block.kind, hero.hasMark, case .initials(let initials)? = hero.mark.kind else { return false }
            return initials.round
        }
    }

    @ViewBuilder
    private var roundHeroWash: some View {
        if hasRoundHero {
            let accent = AppAccent(room.hueKey)
            LinearGradient(colors: [accent.tint ?? accent.wash(dark: scheme == .dark), .clear], startPoint: .top, endPoint: .bottom)
                .frame(height: 420)
                .ignoresSafeArea(edges: .top)
                .accessibilityHidden(true)
        }
    }

    @State private var keyboardUp = false
    @State private var toolbarHeight: CGFloat = 0
    @State private var history: NoteHistoryKeys.Shown?
    @State private var noticeHeight: CGFloat = 0
    @State private var barWidth: CGFloat = .infinity

    private var message: Centraid_Core_V1_RoomStatusLine? {
        return room.hasStatusLine && !room.statusLine.sentence.isEmpty ? room.statusLine : nil
    }

    private var isFront: Bool {
        isOverlay || (store.overlays[shown.instance] == nil && store.frontInstance == shown.instance)
    }

    @ViewBuilder
    private var messageLine: some View {
        if let notice = store.notice, isFront {
            StatusLineView(notice: notice) { store.dismissNotice(notice.seq) }
        } else if let message {
            StatusLineView(roomStatus: message, onTap: callbacks.tap)
        }
    }

    private var pageHasBar: Bool {
        (room.hasSelection && room.selection.on) || (room.hasSearch && room.search.open)
            || room.hasActionBar || room.hasFoot || room.hasTimer
            || ChatBand.shown(hasBand: room.hasBand, isChat: room.kind == .chat, keyboardUp: keyboardUp)
    }

    private var chatStatus: Centraid_Core_V1_RoomStatusLine? {
        guard room.kind == .chat, store.notice == nil, let message,
              room.ready.blocks.contains(where: { if case .chatThread? = $0.kind { true } else { false } }) else { return nil }
        return message
    }

    @Environment(\.roomsCovered) private var covered
    @State private var chromeHeight: CGFloat = 0

    private var lockedUp: Bool { room.hasHeader && room.header.hasLockup }

    private var introOnly: Bool {
        guard case .ready(let ready)? = room.state, ready.blocks.count == 1, case .intro? = ready.blocks[0].kind else { return false }
        return true
    }

    /// A pushed page draws its title large at the top of its content, under the round back key, and
    /// scrolls it away with the content; a hero first (a person, a workout) is the title itself.
    private var titleInContent: Bool { room.kind == .pushedPage && room.hasHeader && !ownsChrome && !compactBar }

    private var largeRootTitleInContent: Bool {
        guard room.kind == .appPlace, room.hasHeader, !room.header.hasBack, !room.header.title.isEmpty,
              bandTypeSize >= Theme.reflowSize else { return false }
        return photoLibrary || !room.selection.on
            && !RootBarTitle.fits(room.header.title, keys: trailingKeys.count, width: barWidth, size: bandTypeSize)
    }

    /// CHAT'S SETTINGS PAGE draws the board's bar: a round back key, the title small and centred.
    private var compactBar: Bool {
        room.kind == .pushedPage && (Self.compactChatPage(room.key) || (room.hasHeader && room.header.small))
    }

    static func compactChatPage(_ key: String) -> Bool { key.hasPrefix("chat/") && key != "chat/trash" }

    private var heroFirst: Bool {
        guard case .ready(let ready)? = room.state, case .hero(let hero)? = ready.blocks.first?.kind else { return false }
        return !hero.carded
    }

    private var editorTitleBelow: Bool {
        room.kind == .editor && room.hasHeader && headerSave == nil && editorHeaderSave == nil && bandTypeSize >= Theme.reflowSize && !room.header.title.isEmpty
    }

    private var contentHead: AnyView? {
        if lockedUp {
            return AnyView(RoomLockupBar(header: room.header, onTap: callbacks.tap))
        }
        if largeRootTitleInContent, !photoLibrary {
            return AnyView(
                VStack(alignment: .leading, spacing: 0) {
                    KitHeader(title: room.header.title).fixedSize(horizontal: false, vertical: true)
                    if room.header.hasLead || !room.header.subtitle.isEmpty {
                        RoomSubtitleBar(header: room.header, onTap: callbacks.tap)
                    }
                    if room.header.filter.hasChip {
                        RoomFilterChipBar(chip: room.header.filter.chip, onTap: callbacks.tap)
                    }
                }
            )
        }
        if editorTitleBelow { return AnyView(KitHeader(title: room.header.title).fixedSize(horizontal: false, vertical: true)) }
        guard titleInContent else { return nil }
        let title = heroFirst ? "" : room.header.title
        let chip = room.header.filter.hasChip
        guard !title.isEmpty || !room.header.subtitle.isEmpty || !room.header.crumbs.isEmpty || chip else { return nil }
        return AnyView(
            VStack(alignment: .leading, spacing: 0) {
                KitHeader(title: title)
                if !room.header.crumbs.isEmpty {
                    RoomCrumbBar(crumbs: room.header.crumbs, onTap: callbacks.tap)
                    Text(room.header.crumbsCaption)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .padding(.horizontal, CentraidGeometry.pageMargin)
                        .padding(.bottom, 6)
                } else if !room.header.subtitle.isEmpty {
                    RoomSubtitleBar(header: room.header, onTap: callbacks.tap)
                }
                if chip {
                    RoomFilterChipBar(chip: room.header.filter.chip, onTap: callbacks.tap)
                }
            }
        )
    }

    private var searchResults: Centraid_Core_V1_RoomSearch? {
        guard room.hasSearch, room.search.open else { return nil }
        let search = room.search
        return search.recent.isEmpty && search.containers.isEmpty && !search.hasAsk
            ? nil : search
    }

    /// This room is the Photos Library: its grid scrolls under the header, which is drawn over it.
    private var photoLibrary: Bool {
        guard case .ready(let ready)? = room.state, let first = ready.blocks.first,
              case .photoGrid(let grid)? = first.kind else { return false }
        return grid.library && !grid.hasViewer
    }

    private var showsPhotos: Bool {
        guard case .ready(let ready)? = room.state else { return false }
        return ready.blocks.contains { if case .photoGrid? = $0.kind { true } else { false } }
    }

    private var photosUnderBar: Bool { photoHeaderGround == .photos }

    private var photoHeaderGround: PhotoHeaderGround {
        guard photoLibrary, photoScroll.underBar else { return .clear }
        return PhotoHeaderGround.over(photoZoom)
    }

    /// The access line of the Library, which stands under its title and steps aside for older photos.
    private var libraryLine: Centraid_Core_V1_RoomBanner? {
        guard photoLibrary else { return nil }
        return room.ready.blocks.lazy.compactMap { if case .banner(let banner)? = $0.kind { banner } else { nil } }.first
    }

    /// The Photos grid's zoom level, when this room is the library grid.
    private var photoZoom: Centraid_Core_V1_RoomPhotoZoom? {
        guard case .ready(let ready)? = room.state, let first = ready.blocks.first,
              case .photoGrid(let grid)? = first.kind, !grid.hasViewer, grid.zoom != .unspecified else { return nil }
        return grid.zoom
    }

    private func emitPhotoZoom(_ zoom: Centraid_Core_V1_RoomPhotoZoom) {
        var zoomed = Centraid_Core_V1_RoomPhotoZoomed()
        zoomed.zoom = zoom
        var event = Centraid_Core_V1_RoomCanvasEvent()
        event.selectorID = "photo-grid-zoom"
        event.kind = .photoZoom(zoomed)
        callbacks.canvas(event)
    }

    /// A photo viewer that draws its own bar (Close, centred title, menu), so the system bar steps aside.
    private var ownsChrome: Bool {
        guard case .ready(let ready)? = room.state, let first = ready.blocks.first,
              case .photoGrid(let grid)? = first.kind else { return false }
        return grid.hasViewer && grid.viewer.ownsChrome
    }

    private var callbacks: RoomCallbacks {
        RoomCallbacks(
            tap: { store.tap(instance: shown.instance, selectorID: $0) },
            send: { store.tap(instance: shown.instance, selectorID: $0, field: $1, seq: $2) },
            change: { selector, seq, value in
                store.change(instance: shown.instance, selectorID: selector, seq: seq, value: value)
            },
            canvas: { event in
                store.sendCanvas(instance: shown.instance, event: event)
            },
            photoPaths: { refs in await store.photoContentPaths(refs, instance: shown.instance) },
            photoTilePaths: { refs in await store.photoContentPaths(refs, instance: shown.instance, tile: true) },
            videoSource: { ref in await store.photoVideoSource(ref, instance: shown.instance) },
            documentFile: { hash in await store.documentFile(hash) },
            photoScope: "\(store.photoContentScope.uuidString):\(shown.instance)",
            liveClip: { clip in await store.livePhotoClip(clip, instance: shown.instance) }
        )
    }

    /// Every avatar at once, then the few a restored phone still has to fetch.
    private func findAvatars() async {
        let wanted = room.avatars
        guard !wanted.isEmpty else { return }
        let here = await store.photoContentPaths(wanted, instance: shown.instance).compactMapValues(\.path)
        guard !Task.isCancelled else { return }
        avatars = here
        for hash in wanted where here[hash] == nil {
            let path = await store.documentFile(hash)
            guard !Task.isCancelled else { return }
            avatars[hash] = path
        }
    }

    var body: some View {
        WordsShield(secure: room.secure) {
            roomScaffold
        }
        .privacySensitive(room.secure)
        .appAccent(room.hueKey)
        .environment(\.roomTyping, typing)
        .environment(film)
        .environment(\.roomPhotoPaths, callbacks.photoPaths)
        .environment(\.roomDocumentFile, callbacks.documentFile)
        .environment(\.roomAvatars, avatars)
        .task(id: room.avatars) { await findAvatars() }
        .environment(\.photoScroll, photoScroll)
        .environment(\.photoLibraryFiltered, photoLibrary && room.header.filter.hasChip)
        .environment(\.photoHeaderInset, photoHeaderInset)
        .environment(\.overMedia, photosUnderBar ? scheme : nil)
        .environment(\.platesOverPhotos, showsPhotos)
        .environment(\.roomPageTitle, titleInContent && !heroFirst ? room.header.title : "")
        .fullScreenCover(item: documentPreview.binding(for: shown.instance)) { showing in
            DocumentViewer(showing: showing) { details in documentPreview.close(showing, details: details) }
                .kitRootTint()
        }
        .onChange(of: room.ready.blocks.first?.isWall ?? false) { _, walled in
            if walled { documentPreview.lock(shown.instance) }
        }
        .sheet(
            isPresented: Binding(
                get: { !isOverlay && store.overlays[shown.instance] != nil },
                set: { presented in if !presented { store.dismissOverlay(shown.instance) } }
            )
        ) {
            if let over = store.overlays[shown.instance] {
                RoomView(shown: over, store: store, isOverlay: true)
                    .modifier(RoutedSheetDetents(fits: over.room.isStandaloneConfirm || over.room.isCompactSheet, tall: over.room.opensTall))
                    .presentationDragIndicator(.visible)
                    .sheetPageGround()
                    .kitRootTint()
            }
        }
    }

    @ViewBuilder
    private var roomScaffold: some View {
        switch room.kind {
        case .stage:
            stageRoom
        case .sheet:
            sheetRoom
        case .editor:
            editorRoom
        case .home:
            standardRoom(largeLeadingTitle: true, readable: false)
        case .appPlace:
            standardRoom(largeLeadingTitle: true, readable: true)
        case .pushedPage:
            standardRoom(largeLeadingTitle: false, readable: true)
        case .chat:
            standardRoom(largeLeadingTitle: false, readable: false)
        case .drawer:
            drawerRoom
        case .systemPlace, .unspecified, .UNRECOGNIZED:
            standardRoom(largeLeadingTitle: !room.header.hasBack, readable: true)
        }
    }

    private func standardRoom(largeLeadingTitle: Bool, readable: Bool) -> some View {
        let edgeSwipe = EdgeSwipeHome.navigationSelector(
            in: room, active: isFront && !isOverlay && !covered && !ownsChrome && !moreMenuPresented
        )
        return VStack(spacing: 0) {
            if room.hasHeader, !lockedUp, !titleInContent, !photoLibrary, !largeRootTitleInContent,
               !room.header.subtitle.isEmpty || room.header.hasLead {
                RoomSubtitleBar(header: room.header, onTap: callbacks.tap)
                    .readableColumn(readable, alignment: .leading)
            }
            if room.hasHeader, !lockedUp, !titleInContent, !photoLibrary, !largeRootTitleInContent, room.header.filter.hasChip {
                RoomFilterChipBar(chip: room.header.filter.chip, onTap: callbacks.tap)
                    .readableColumn(readable, alignment: .leading)
            }
            roomBodyContent(readable: readable, search: searchResults)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { barWidth = $0 }
        .overlay(alignment: .top) {
            if photoLibrary {
                VStack(spacing: 0) {
                    PhotoLibraryHeader(header: room.header, titled: largeRootTitleInContent, ground: photoHeaderGround, onTap: callbacks.tap)
                    if let libraryLine {
                        RoomBannerBlock(banner: libraryLine, onTap: callbacks.tap)
                            .opacity(photoScroll.away ? 0 : 1)
                            .allowsHitTesting(!photoScroll.away)
                            .accessibilityHidden(photoScroll.away)
                    }
                }
                .onGeometryChange(for: CGFloat.self) { max(PhotoGridMath.headerInset, $0.size.height) } action: {
                    photoHeaderInset = $0
                }
            }
        }
        .onPreferenceChange(PageToolbarHeight.self) { toolbarHeight = $0 }
        .overlay(alignment: .bottom) {
            if chatStatus == nil {
                messageLine.readableColumn()
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { noticeHeight = $0 }
                    .padding(.bottom, toolbarHeight)
            }
        }
        .environment(\.pageHasBar, pageHasBar)
        .environment(\.pageNoticeHeight, room.kind == .home && isFront && store.notice != nil ? noticeHeight : 0)
        .environment(\.proseCard, room.kind == .home)
        .modifier(CourtyardLanding(selector: room.hasHeader && room.header.hasLockup ? room.header.lockup.landedSelectorID : "", onTap: callbacks.tap))
        .background(Surface.page.ignoresSafeArea())
        .background(alignment: .top) { roundHeroWash }
        .environment(\.reservedLeadingSwipe, edgeSwipe == nil ? 0 : EdgeSwipeHome.width)
        .overlay(alignment: .leading) {
            if let selector = edgeSwipe {
                EdgeSwipeHome { callbacks.tap(selector) }
            }
        }
        .environment(\.chatStatus, chatStatus)
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in keyboardUp = true }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in keyboardUp = false }
        .navigationTitle(largeRootTitleInContent ? "" : room.header.title)
        .navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(true)
        .toolbarBackground(photoLibrary ? .hidden : .automatic, for: .navigationBar)
        .toolbarBackground(Surface.page, for: .navigationBar)
        .toolbarColorScheme(photosUnderBar ? .dark : scheme, for: .navigationBar)
        .toolbar {
            if !lockedUp && !ownsChrome {
                roomToolbar(largeLeadingTitle: largeLeadingTitle)
            }
        }
        .toolbar(covered || lockedUp || introOnly || ownsChrome || (room.kind == .chat && store.drawer != nil) ? .hidden : .automatic, for: .navigationBar)
        // THE CONTENT SCROLLS UNDER THE BAND (#1284): the chrome is an inset, so a list ends a band's height
        // above the foot and shows through the clear gaps around the band's glass, never a page-coloured strip.
        .safeAreaInset(edge: .bottom, spacing: 0) {
            // VoiceOver reads the bar after the page, and a touch on a key finds the key, not the row under it.
            // Glass ignores accessibilityHidden, so a covered page keeps only its bar's height.
            if covered {
                Color.clear.frame(height: chromeHeight)
            } else {
                roomBottomChrome
                    .readableColumn()
                    .accessibilityElement(children: .contain)
                    .accessibilitySortPriority(-1)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { chromeHeight = $0 }
            }
        }
        .background { CoveredPageReading(covered: moreMenuPresented) }
        #if DEBUG
        .onChange(of: devShell.pending) { _, _ in takeDevShell() }
        .onAppear { takeDevShell() }
        #endif
        .sheet(isPresented: $moreMenuPresented) {
            if room.hasBand, room.band.hasMore || bandFolded {
                OptionSheet(title: room.band.more.title.isEmpty ? KitWords.BAND_MORE : room.band.more.title) {
                    if bandFolded {
                        VStack(spacing: 0) {
                            ForEach(room.band.tabs.filter { !$0.selected }, id: \.selectorID) { tab in
                                SheetRow(iconKey: tab.icon, label: tab.label, identifier: tab.selectorID) {
                                    moreMenuPresented = false
                                    callbacks.tap(tab.selectorID)
                                }
                            }
                        }
                    }
                    if room.band.hasMore {
                        RoomMenuBlock(menu: room.band.more) { selector in
                            moreMenuPresented = false
                            callbacks.tap(selector)
                        }
                    }
                }
            }
        }
    }

    /// Chat's list of chats: search, New chat, the sections of chats and the foot, drawn in the panel
    /// the host slides over the chat.
    private var drawerRoom: some View {
        ChatDrawerPanel(room: room, callbacks: callbacks) {
            roomBodyContent(readable: false, search: searchResults)
        }
    }

    /// The explicit save of this room's form, drawn in the room's own header rather than after the form.
    private var headerSave: Centraid_Core_V1_RoomExplicitSave? {
        guard case .ready(let ready)? = room.state else { return nil }
        return Centraid_Core_V1_RoomBlock.explicitSave(in: ready.blocks)
    }

    /// A picture or a PDF page being worked on has Close, its title and Save on one line of the page's own.
    private var workedOn: Bool {
        guard room.kind == .editor, case .ready(let ready)? = room.state else { return false }
        return ready.blocks.contains { block in
            switch block.kind {
            case .photoCrop?, .pdfPage?, .pdfPages?: return true
            default: return false
            }
        }
    }

    private var editorHeaderSave: Centraid_Core_V1_RoomExplicitSave? {
        guard workedOn else { return nil }
        let saveKey = room.header.keys.first { $0.role == .verb }
        guard saveKey != nil || room.header.hasBack else { return nil }
        return .with {
            if let saveKey {
                $0.saveLabel = saveKey.label
                $0.saveSelectorID = saveKey.selectorID
                $0.saveEnabled = saveKey.enabled
            }
            $0.cancelLabel = KitWords.CANCEL
            $0.cancelSelectorID = room.header.back.selectorID
        }
    }

    private var sheetHeader: Centraid_Core_V1_RoomExplicitSave? {
        guard room.header.hasBack else { return nil }
        return .with {
            if let verb = room.header.keys.first(where: { $0.role == .verb }) {
                $0.saveLabel = verb.label
                $0.saveSelectorID = verb.selectorID
                $0.saveEnabled = verb.enabled
            }
            $0.cancelLabel = room.header.back.label
            $0.cancelSelectorID = room.header.back.selectorID
        }
    }

    private var barAutosaveWords: String? {
        guard room.kind == .editor, case .ready(let ready)? = room.state else { return nil }
        for block in ready.blocks {
            if case .noteEditor(let editor)? = block.kind {
                return editor.autosaveWordsInBar(reflowed: bandTypeSize >= Theme.reflowSize)
            }
        }
        return nil
    }

    private var editorRoom: some View {
        let save = headerSave ?? editorHeaderSave
        return VStack(spacing: 0) {
            if let save {
                RoomSheetHeader(
                    title: room.header.title,
                    save: save,
                    cancelFallback: room.header.hasBack ? room.header.back.selectorID : "",
                    onTap: callbacks.tap,
                    subtitle: workedOn ? room.header.subtitle : "",
                    menuKey: workedOn ? room.header.keys.first { $0.role == .menu } : nil
                )
            }
            roomBodyContent(readable: true)
                .environment(\.keyboardRaised, workedOn && keyboardUp)
                .hardTopScrollEdge()
                .overlayPreferenceValue(CropPreviewBounds.self) { preview in
                    if let preview {
                        GeometryReader { page in
                            let bounds = page[preview]
                            messageLine.readableColumn()
                                .frame(width: page.size.width, height: bounds.height, alignment: .bottom)
                                .offset(y: bounds.minY)
                        }
                        .clipped()
                    } else {
                        messageLine.readableColumn().padding(.bottom, toolbarHeight)
                            .frame(maxHeight: .infinity, alignment: .bottom)
                    }
                }
        }
        .environment(\.saveInHeader, save != nil)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .safeAreaInset(edge: .bottom, spacing: 0) { if workedOn { workBars } }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in keyboardUp = true }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in keyboardUp = false }
        .background(Surface.page.ignoresSafeArea())
        .navigationTitle(editorTitleBelow || barAutosaveWords != nil ? "" : room.header.title)
        .navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(true)
        .toolbar {
            if save == nil { roomToolbar(largeLeadingTitle: false) }
            if save == nil, let words = barAutosaveWords {
                ToolbarItem(placement: .principal) {
                    VStack(spacing: 0) {
                        if !room.header.title.isEmpty {
                            Text(room.header.title)
                                .kitType(.sheetTitle)
                                .foregroundStyle(Surface.ink)
                                .lineLimit(1)
                                .accessibilityAddTraits(.isHeader)
                        }
                        Text(words)
                            .kitType(.meta)
                            .foregroundStyle(Surface.meta)
                            .lineLimit(1)
                            .accessibilityIdentifier("note-autosave-status")
                    }
                }
            }
        }
        .toolbar(save == nil ? .automatic : .hidden, for: .navigationBar)
        .onPreferenceChange(PageToolbarHeight.self) { toolbarHeight = $0 }
        .onPreferenceChange(NoteHistoryShown.self) { history = $0 }
    }

    /// The tools of a page being worked on. The keyboard leaves room only for the bar that goes with typing.
    @ViewBuilder private var workBars: some View {
        let tools = room.hasActionBar && !keyboardUp
        if room.hasFloatBar || tools {
            VStack(spacing: 0) {
                if room.hasFloatBar {
                    RoomFloatBarView(bar: room.floatBar, callbacks: callbacks)
                        .padding(.bottom, tools ? 0 : BandMetrics.keyboardGap)
                }
                if tools { RoomToolBar(bar: room.actionBar, onTap: callbacks.tap) }
            }
            .readableColumn()
            .bandStrip()
            .environment(\.keyboardRaised, keyboardUp)
        }
    }

    private var sheetRoom: some View {
        VStack(spacing: 0) {
            if let save = headerSave ?? sheetHeader {
                RoomSheetHeader(
                    title: room.header.title,
                    save: save,
                    cancelFallback: room.header.back.selectorID,
                    onTap: callbacks.tap,
                    mark: room.header.hasMark ? room.header.mark : nil
                )
            } else if room.hasHeader, !room.header.title.isEmpty, !heroFirst, !hasStandaloneConfirm {
                Text(room.header.title)
                    .kitType(.section)
                    .foregroundStyle(Surface.ink)
                    .accessibilityAddTraits(.isHeader)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .padding(.top, 18)
                    .padding(.bottom, 8)
            }

            if room.isCompactSheet, case .ready(let ready)? = room.state {
                ForEach(Array(ready.blocks.enumerated()), id: \.offset) { _, block in
                    RoomBlockView(block: block, callbacks: callbacks)
                }
                .environment(\.saveInHeader, headerSave != nil)
                messageLine
            } else {
                roomBodyContent(readable: false)
                    .environment(\.saveInHeader, headerSave != nil)
                    .overlay(alignment: .bottom) { messageLine }
            }

            if room.hasFoot {
                roomFoot
            }
        }
        .environment(\.photoHeaderInset, 0)
        .environment(\.roomSheetTarget, sheetButtonHeight)
        .padding(.bottom, room.isCompactSheet ? 12 : 0)
        .frame(maxWidth: .infinity, maxHeight: room.isCompactSheet ? nil : .infinity, alignment: .top)
        .modifier(CompactSheetFit(on: room.isCompactSheet))
    }

    private var hasStandaloneConfirm: Bool { room.isStandaloneConfirm }

    private var stageRoom: some View {
        ZStack(alignment: .topTrailing) {
            Theme.color("stage", scheme).ignoresSafeArea()
            roomBodyContent(readable: false)
                .environment(\.colorScheme, .dark)
            Button(action: closeStage) {
                CentraidIconView(iconKey: "X", tint: Theme.color("onStage", scheme), size: 18)
                    .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                    .background(Color.black.opacity(0.45), in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(KitWords.DISMISS)
            .padding(16)
        }
        .simultaneousGesture(
            DragGesture(minimumDistance: 36)
                .onEnded { drag in
                    if drag.translation.height > max(80, abs(drag.translation.width)) { closeStage() }
                }
        )
    }

    private func closeStage() {
        if room.header.hasBack, !room.header.back.selectorID.isEmpty {
            callbacks.tap(room.header.back.selectorID)
        } else {
            store.dismissStage()
        }
    }

    @ToolbarContentBuilder
    private func roomToolbar(largeLeadingTitle: Bool) -> some ToolbarContent {
        roomLeadingItems(largeLeadingTitle: largeLeadingTitle)
        roomTrailingItems(largeLeadingTitle: largeLeadingTitle)
    }

    @ToolbarContentBuilder
    private func roomLeadingItems(largeLeadingTitle: Bool) -> some ToolbarContent {
        let header = room.header
        if room.kind == .chat {
            ChatHeaderItems(header: header, onTap: callbacks.tap)
        }
        if header.hasBack {
            let back = header.back
            let parent = back.label.isEmpty ? KitWords.BACK : back.label
            let words = titleInContent || room.kind == .editor ? back.shown : parent
            KitBackItem(
                words: compactBar ? "" : words, parent: back.label, roomScheme: scheme, identifier: back.selectorID
            ) { callbacks.tap(back.selectorID) }
        }
        if largeLeadingTitle && !header.hasBack && !header.title.isEmpty
            && !largeRootTitleInContent {
            RootBarTitle(title: header.title, steady: room.selection.on, roomScheme: scheme)
        }
    }

    @ToolbarContentBuilder
    private func roomTrailingItems(largeLeadingTitle: Bool) -> some ToolbarContent {
        if (largeLeadingTitle && !room.header.hasBack) || titleInContent {
            ToolbarItem(placement: .principal) {
                Color.clear.frame(width: 1, height: 1).accessibilityHidden(true)
            }
        }

        RoomTrailingKeys(
            keys: trailingKeys,
            onTap: callbacks.tap,
            roomScheme: scheme,
            history: history
        )
    }

    private var trailingKeys: [RoomTrailingKey] {
        var keys: [RoomTrailingKey] = []
        if room.hasHeader, room.header.hasFilter { keys.append(.filter(room.header.filter)) }
        if room.hasHeader {
            keys += room.header.keys.filter { room.kind != .chat || $0.role != .leading }.map(RoomTrailingKey.key)
        }
        if room.hasSearch, !room.search.open, !room.hasBand, !room.selection.on, !room.search.selectorID.isEmpty {
            keys.append(.key(Centraid_Core_V1_RoomKey.with {
                $0.selectorID = room.search.selectorID
                $0.role = .tool
                $0.icon = "Search"
                $0.label = room.search.placeholder.isEmpty ? KitWords.SEARCH : room.search.placeholder
                $0.enabled = true
            }))
        }
        return keys
    }

    @ViewBuilder
    private func roomBodyContent(readable: Bool, search: Centraid_Core_V1_RoomSearch? = nil) -> some View {
        if case .ready(let ready)? = room.state {
            RoomReadyContent(
                blocks: libraryLine == nil ? ready.blocks : ready.blocks.filter { if case .banner? = $0.kind { false } else { true } },
                head: contentHead,
                search: search,
                readable: readable,
                callbacks: callbacks,
                pullsMark: lockedUp
            )
            .environment(\.pagePlace, isOverlay ? nil : PagePlace(places: store.places, page: shown.instance))
            .environment(\.pageAsks, !isFront || store.picking == shown.instance)
        } else if let search {
            ScrollView {
                VStack(spacing: 0) {
                    RoomSearchResultsHeader(search: search, onTap: callbacks.tap)
                        .readableColumn(readable, alignment: .leading)
                    roomPlaceholder(readable: readable)
                }
            }
            .scrollDismissesKeyboard(.interactively)
            .pageFades()
        } else {
            roomPlaceholder(readable: readable)
        }
    }

    @ViewBuilder
    private func roomPlaceholder(readable: Bool) -> some View {
        switch room.state {
        case .loading?:
            VStack(spacing: 0) {
                if let head = contentHead { head.readableColumn(readable, alignment: .leading) }
                RowSkeleton()
            }
            .readableColumn(readable)
        case .failed(let failed)?:
            if let head = contentHead { head.readableColumn(readable, alignment: .leading) }
            FailureView(
                sentence: failed.sentence,
                remedy: "",
                retryLabel: failed.retryLabel.isEmpty ? KitWords.RETRY : failed.retryLabel,
                onRetry: failed.retrySelectorID.isEmpty ? nil : { callbacks.tap(failed.retrySelectorID) }
            )
            .readableColumn(readable)
        default:
            BarePaper()
        }
    }

    @ViewBuilder
    private var roomFoot: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !room.footCaption.isEmpty {
                Text(room.footCaption)
                    .kitType(room.footIntro ? .key : .meta)
                    .foregroundStyle(room.footIntro ? Surface.ink : Surface.meta)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("room-foot-caption")
            }
            if room.footIntro, !room.footNote.isEmpty {
                Text(room.footNote)
                    .kitType(.row)
                    .foregroundStyle(Surface.meta)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.bottom, 4)
                    .accessibilityIdentifier("room-foot-note")
            }
            RoomPrimaryButton(action: room.foot, onTap: callbacks.tap)
            if !room.footIntro, !room.footNote.isEmpty {
                Text(room.footNote)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .accessibilityIdentifier("room-foot-note")
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 12)
    }

    @ViewBuilder
    private var roomBottomChrome: some View {
        VStack(spacing: 0) {
            if case .ready(let ready)? = room.state {
                ForEach(Array(ready.blocks.enumerated()), id: \.offset) { _, block in
                    if case .section(let section)? = block.kind, section.pinned {
                        let ruled = section.ruled
                        RoomBlockView(block: block, callbacks: callbacks)
                            .padding(.bottom, ruled ? 6 : 0)
                            .background {
                                if section.blocks.count > 1 || !section.blocks.contains(where: { $0.actions.toolbar }) {
                                    Surface.page.ignoresSafeArea(edges: .bottom)
                                }
                            }
                            .overlay(alignment: .top) {
                                if ruled { KitHairline(inset: 0) }
                            }
                    }
                }
            }
            if room.hasTimer {
                RoomTimerCard(timer: room.timer, onTap: callbacks.tap)
            }
            if room.hasSelection, room.selection.on {
                RoomSelectionBar(selection: room.selection, onTap: callbacks.tap)
            } else if room.hasActionBar {
                RoomActionBarView(bar: room.actionBar, onTap: callbacks.tap)
            } else if room.hasFoot {
                roomFoot
                    .background { Surface.page.ignoresSafeArea(edges: .bottom) }
            } else if room.hasSearch, room.search.open {
                RoomSearchBar(search: room.search, callbacks: callbacks)
                    .id(room.search.selectorID)
            } else if ChatBand.shown(hasBand: room.hasBand, isChat: room.kind == .chat, keyboardUp: keyboardUp) {
                if photoScroll.away, let photoZoom {
                    PhotoZoomSwitch(zoom: photoZoom, onZoom: emitPhotoZoom)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { photoScroll.switchHeight = $0 }
                }
                RoomBandBar(
                    band: room.band,
                    folded: bandFolded,
                    onTap: callbacks.tap,
                    onOpenMore: openMore
                )
            }
        }
        .bandStrip()
        .environment(\.keyboardRaised, keyboardUp)
    }
}

enum RoomMoreRoute: Equatable {
    case menu
    case selector(String)
    case none

    static func resolve(hasBand: Bool, band: Centraid_Core_V1_RoomBand) -> Self {
        guard hasBand else { return .none }
        let menuHasItems = band.more.sections.contains { !$0.items.isEmpty }
        if band.hasMore && menuHasItems { return .menu }
        if !band.moreSelectorID.isEmpty { return .selector(band.moreSelectorID) }
        return .none
    }
}

private struct CanvasHeight: ViewModifier {
    let grows: Bool
    let page: CGFloat

    @ViewBuilder
    func body(content: Content) -> some View {
        if grows { content } else { content.frame(height: page) }
    }
}

struct RoomReadyContent: View {
    let blocks: [Centraid_Core_V1_RoomBlock]
    var head: AnyView? = nil
    let search: Centraid_Core_V1_RoomSearch?
    let readable: Bool
    let callbacks: RoomCallbacks
    var pullsMark = false

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @ScaledMetric(relativeTo: .caption2) private var railRowHeight: CGFloat = 15
    @State private var scrollHeight: CGFloat = 0

    private var showsRail: Bool {
        !dynamicTypeSize.isAccessibilitySize
            && (scrollHeight == 0 || CGFloat(railSections.count) * railRowHeight <= scrollHeight)
    }

    private var walled: Bool {
        blocks.first?.isWall ?? false
    }

    private var canvasIndex: Int? {
        blocks.firstIndex { block in
            switch block.kind {
            case .calendarGrid(let grid)?:
                // List view draws its days as the room's own sections, which must scroll with it.
                return grid.view != .list
            case .chart(let chart)?:
                return !chart.bare
            case .photoGrid(let grid)?:
                return !grid.inPage
            case .noteEditor?, .photoCrop?, .chatThread?, .pdfPage?:
                return true
            default:
                return false
            }
        }
    }

    var body: some View {
        if blocks.count == 1, case .intro(let intro)? = blocks.first?.kind {
            RoomIntroBlock(intro: intro, onTap: callbacks.tap)
                .readableColumn(readable)
        } else if blocks.count == 1, case .confirm(let confirm)? = blocks.first?.kind {
            // ConfirmSheet already scrolls to fit. An outer page scroll can move its title
            // under the grabber when the keyboard closes over a long list.
            RoomConfirmBlock(confirm: confirm, onTap: callbacks.tap)
        } else if let idx = canvasIndex {
            if shouldScrollCanvas(idx) {
                scrollingCanvasLayout(index: idx)
            } else {
                VStack(spacing: 0) {
                    if let head { head.readableColumn(readable, alignment: .leading) }
                    ForEach(0..<idx, id: \.self) { i in
                        RoomBlockView(block: blocks[i], callbacks: callbacks)
                            .readableColumn(readable)
                    }
                    RoomBlockView(block: blocks[idx], callbacks: callbacks)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    if idx + 1 < blocks.count {
                        ForEach((idx + 1)..<blocks.count, id: \.self) { i in
                            RoomBlockView(block: blocks[i], callbacks: callbacks)
                                .readableColumn(readable)
                        }
                    }
                }
            }
        } else {
            ScrollViewReader { proxy in
                ScrollView {
                    // A lazy column guesses the height of what it has not drawn. Blocks differ so much in height
                    // that the guess can move the screen, and the screen the guess, without end.
                    VStack(spacing: 0) { columnContent }
                    .environment(\.letterJump, railSections.isEmpty || showsRail ? nil : LetterJump(letters: railSections) {
                        proxy.scrollTo($0, anchor: .top)
                    })
                    .environment(\.roomReveal, RoomReveal { id in withAnimation { proxy.scrollTo(id) } })
                    .environment(\.roomPageHeight, scrollHeight)
                    .readableColumn(readable)
                    .padding(.bottom, 16)
                    .modifier(PullToTurn(on: pullsMark))
                    .keepsPlace(walled ? "wall" : "")
                }
                .id(walled)
                .scrollDismissesKeyboard(.interactively)
                .pageFades()
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { scrollHeight = $0 }
                .overlay(alignment: .trailing) {
                    if !railSections.isEmpty, showsRail {
                        IndexRail(letters: railSections, rowHeight: railRowHeight) { proxy.scrollTo($0, anchor: .top) }
                    }
                }
            }
        }
    }

    @ViewBuilder private var askRow: some View {
        if let search, search.hasAsk {
            RoomRowBlock(row: search.ask, onTap: callbacks.tap)
                .environment(\.rowInCard, .last)
                .kitCard()
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.top, 12)
        }
    }

    @ViewBuilder private var columnContent: some View {
        if let head { head }
        if let search { RoomSearchResultsHeader(search: search, onTap: callbacks.tap) }
        ForEach(Array(blocks.enumerated()), id: \.offset) { index, block in
            // Two blocks sharing one id make the column rebuild a field under the member's typing.
            let anchor = blockAnchor(block).isEmpty ? "block-\(index)" : blockAnchor(block)
            if isPinned(block) || (isFacts(block) && index > 0 && isCardedHead(blocks[index - 1])) {
                EmptyView()
            } else if isCardedHead(block) {
                VStack(spacing: 0) {
                    RoomBlockView(block: block, callbacks: callbacks)
                    if index + 1 < blocks.count, isFacts(blocks[index + 1]) {
                        RoomBlockView(block: blocks[index + 1], callbacks: callbacks)
                    }
                }
                .environment(\.blockInCard, true)
                .kitCard()
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .id(anchor)
            } else if isLooseRow(at: index) {
                let first = !isLooseRow(at: index - 1)
                let last = !isLooseRow(at: index + 1)
                let shape = UnevenRoundedRectangle(
                    topLeadingRadius: first ? CentraidScale.cardRadius : 0,
                    bottomLeadingRadius: last ? CentraidScale.cardRadius : 0,
                    bottomTrailingRadius: last ? CentraidScale.cardRadius : 0,
                    topTrailingRadius: first ? CentraidScale.cardRadius : 0,
                    style: .continuous
                )
                RoomBlockView(block: block, callbacks: callbacks)
                    .environment(\.rowInCard, last ? .last : .middle)
                    .background(Surface.card, in: shape)
                    .clipShape(shape)
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .padding(.bottom, last ? 8 : 0)
                    .id(anchor)
            } else {
                RoomBlockView(block: block, callbacks: callbacks)
                    .id(anchor)
            }
        }
        askRow
    }

    private func isLooseRow(at index: Int) -> Bool {
        guard blocks.indices.contains(index), case .row(let row)? = blocks[index].kind else { return false }
        return row.boxHue.isEmpty
    }

    private func isCardedHead(_ block: Centraid_Core_V1_RoomBlock) -> Bool {
        if case .hero(let hero)? = block.kind { return hero.carded }
        return false
    }

    private func isFacts(_ block: Centraid_Core_V1_RoomBlock) -> Bool {
        if case .facts? = block.kind { return true }
        return false
    }

    private func isPinned(_ block: Centraid_Core_V1_RoomBlock) -> Bool {
        if case .section(let section)? = block.kind { return section.pinned }
        return false
    }

    private var railSections: [(letter: String, anchor: String)] {
        blocks.compactMap { block in
            guard case .section(let section)? = block.kind, section.rail else { return nil }
            return (section.heading, section.selectorID)
        }
    }

    private func shouldScrollCanvas(_ index: Int) -> Bool {
        if dynamicTypeSize >= Theme.reflowSize {
            switch blocks[index].kind {
            case .calendarGrid?, .photoCrop?: return true
            default: break
            }
        }
        return search != nil
    }

    private func growsWithContent(_ index: Int) -> Bool {
        if case .photoCrop? = blocks[index].kind { return true }
        return false
    }

    private func scrollingCanvasLayout(index: Int) -> some View {
        GeometryReader { geometry in
            ScrollView {
                VStack(spacing: 0) {
                    if let head { head.readableColumn(readable, alignment: .leading) }
                    if let search {
                        RoomSearchResultsHeader(search: search, onTap: callbacks.tap)
                            .readableColumn(readable, alignment: .leading)
                    }
                    ForEach(0..<index, id: \.self) { i in
                        RoomBlockView(block: blocks[i], callbacks: callbacks)
                            .readableColumn(readable)
                    }
                    RoomBlockView(block: blocks[index], callbacks: callbacks)
                        .frame(maxWidth: .infinity)
                        .modifier(CanvasHeight(grows: growsWithContent(index), page: geometry.size.height))
                    if index + 1 < blocks.count {
                        ForEach((index + 1)..<blocks.count, id: \.self) { i in
                            RoomBlockView(block: blocks[i], callbacks: callbacks)
                                .readableColumn(readable)
                        }
                    }
                    askRow.readableColumn(readable)
                }
                .frame(maxWidth: .infinity)
                .frame(minHeight: geometry.size.height, alignment: .top)
                .keepsPlace()
            }
            .scrollDismissesKeyboard(.interactively)
            .pageFades()
        }
    }

    private func blockAnchor(_ block: Centraid_Core_V1_RoomBlock) -> String {
        switch block.kind {
        case .row(let row)?: return row.selectorID
        case .setup?: return "room-setup"
        case .section(let section)?: return section.selectorID
        case .figure(let figure)?: return figure.selectorID
        case .choice(let choice)?: return choice.selectorID
        case .media(let media)?: return media.selectorID
        case .menu(let menu)?: return menu.selectorID
        case .earlierVersions(let earlier)?: return earlier.selectorID
        case .origin(let origin)?: return origin.selectorID
        default: return ""
        }
    }
}

/// Where the page sits, outermost first; every crumb but this page goes there.
private struct RoomCrumbBar: View {
    let crumbs: [Centraid_Core_V1_RoomCrumb]
    let onTap: (String) -> Void

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 2) {
                ForEach(Array(crumbs.enumerated()), id: \.offset) { index, crumb in
                    if index > 0 {
                        Text("›").kitType(.meta).foregroundStyle(Surface.meta).accessibilityHidden(true)
                    }
                    if crumb.selectorID.isEmpty {
                        Text(crumb.label).kitType(.meta).foregroundStyle(Surface.ink)
                    } else {
                        KitLink(label: crumb.label, dense: true, identifier: crumb.selectorID, action: { onTap(crumb.selectorID) })
                    }
                }
            }
            .padding(.horizontal, CentraidGeometry.pageMargin)
        }
    }
}

private struct RoomLeadButton: View {
    let lead: Centraid_Core_V1_RoomKey
    let tint: Color
    let onTap: (String) -> Void

    var body: some View {
        Button { onTap(lead.selectorID) } label: {
            HStack(spacing: 4) {
                Text(lead.label)
                    .kitType(.meta)
                    .kitHeld()
                    .foregroundStyle(tint)
                    .fixedSize(horizontal: false, vertical: true)
                CentraidIconView(iconKey: lead.icon, tint: tint, size: 12)
            }
            .contentShape(Rectangle().inset(by: -12))
        }
        .buttonStyle(.plain)
        .disabled(!lead.enabled)
        .accessibilityLabel(lead.a11YLabel.isEmpty ? lead.label : lead.a11YLabel)
        .accessibilityIdentifier(lead.selectorID)
    }
}

private struct RoomSubtitleBar: View {
    let header: Centraid_Core_V1_RoomHeader
    let onTap: (String) -> Void

    var body: some View {
        HStack(spacing: 6) {
            if !header.subtitle.isEmpty {
                Text(header.subtitle)
                    .kitType(.meta)
                    .kitHeld()
                    .foregroundStyle(Surface.meta)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if header.hasLead {
                RoomLeadButton(lead: header.lead, tint: Surface.meta, onTap: onTap)
            }
            if !header.subtitleClearSelectorID.isEmpty {
                Button { onTap(header.subtitleClearSelectorID) } label: {
                    CentraidIconView(iconKey: "X", tint: Surface.meta, size: 12)
                        .frame(width: 24, height: 24)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(KitWords.DISMISS)
                .accessibilityIdentifier(header.subtitleClearSelectorID)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.bottom, 6)
    }
}

/// The active funnel filters as one selected chip; its ✕ clears them.
private struct RoomFilterChipBar: View {
    let chip: Centraid_Core_V1_RoomChip
    let onTap: (String) -> Void

    var body: some View {
        HStack(spacing: 0) {
            Button { onTap(chip.removeSelectorID) } label: {
                KitChipFace(label: chip.label, selected: true, trailingIcon: "X")
            }
            .buttonStyle(.plain)
            .accessibilityLabel(KitWords.removeChip(label: chip.label))
            .accessibilityIdentifier(chip.removeSelectorID)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.bottom, 6)
    }
}

enum RoomTrailingKey {
    case filter(Centraid_Core_V1_RoomFilterMenu)
    case key(Centraid_Core_V1_RoomKey)

    var id: String {
        switch self {
        case .filter: "filter"
        case .key(let key): key.selectorID
        }
    }
}

/// EACH HEADER KEY IS ITS OWN ROUND: a toolbar group merges its keys into one capsule on iOS 26, so the
/// boards' two round keys (the menu, then Select) are separate items with a fixed gap between them.
struct RoomTrailingKeys: ToolbarContent {
    let keys: [RoomTrailingKey]
    let onTap: (String) -> Void
    var roomScheme: ColorScheme = .light
    var history: NoteHistoryKeys.Shown?

    var body: some ToolbarContent {
        if !keys.isEmpty || history != nil {
            // One item: beside a large title the bar folds separate ones into its own "…", and it spaces them itself.
            ToolbarItem(placement: .primaryAction) {
                HStack(spacing: 8) {
                    if let history { NoteHistoryKeys(shown: history).environment(\.colorScheme, roomScheme) }
                    ForEach(keys, id: \.id) { face($0) }
                }
                .fixedSize()
            }
            .withoutSharedGlass()
        }
    }

    private func face(_ key: RoomTrailingKey) -> some View {
        Group {
            switch key {
            case .filter(let filter): RoomFilterButton(filter: filter, onTap: onTap)
            case .key(let key): RoomHeaderKeyView(key: key, onTap: onTap)
            }
        }
        .environment(\.colorScheme, roomScheme)
    }
}

struct RoomHeaderKeyView: View {
    let key: Centraid_Core_V1_RoomKey
    var grows = false
    let onTap: (String) -> Void

    var body: some View {
        switch key.role {
        case .add where key.hasMenu:
            RoomMenuKey(menu: key.menu, underKey: true, onTap: onTap) {
                KitAccentFace(iconKey: key.icon.isEmpty ? "Plus" : key.icon, grows: grows)
            }
            .disabled(!key.enabled)
            .accessibilityLabel(key.label)
            .accessibilityIdentifier(key.selectorID)
        case .add:
            KitAccentKey(
                iconKey: key.icon.isEmpty ? "Plus" : key.icon,
                label: key.label,
                identifier: key.selectorID,
                enabled: key.enabled,
                grows: grows,
                action: { onTap(key.selectorID) }
            )
        case .menu:
            if key.hasMenu, !key.menu.sections.isEmpty {
                RoomMenuKey(menu: key.menu, onTap: onTap) {
                    ToolbarIconFace(iconKey: key.icon.isEmpty ? "MoreHoriz" : key.icon)
                        .headerKeyPlate()
                }
                .disabled(!key.enabled)
                .accessibilityLabel(key.label)
                .accessibilityIdentifier(key.selectorID)
            } else {
                ToolbarIcon(
                    iconKey: key.icon.isEmpty ? "MoreHoriz" : key.icon,
                    label: key.label,
                    identifier: key.selectorID,
                    action: { onTap(key.selectorID) }
                )
                .disabled(!key.enabled)
            }
        case .verb, .word:
            ToolbarVerb(label: key.label, identifier: key.selectorID) {
                onTap(key.selectorID)
            }
            .disabled(!key.enabled)
        case .tool, .leading, .unspecified, .UNRECOGNIZED:
            ToolbarIcon(
                iconKey: key.icon,
                label: key.label,
                identifier: key.selectorID,
                action: { onTap(key.selectorID) }
            )
            .disabled(!key.enabled)
        }
    }
}

struct RoomFilterButton: View {
    let filter: Centraid_Core_V1_RoomFilterMenu
    let onTap: (String) -> Void

    @Environment(\.colorScheme) private var scheme
    @State private var menuOpen = false
    @State private var sheetOpen = false
    @State private var sheetAfterMenu = false

    private var opensSheetItself: Bool { filter.hasFilters && filter.menu.sections.isEmpty }

    #if DEBUG
    @ObservedObject private var devShell = DevShell.shared

    private func takeDevShell() {
        guard devShell.pending == "shell:filter" else { return }
        devShell.pending = nil
        open()
    }
    #endif

    private func open() {
        if opensSheetItself { sheetOpen = true } else { menuOpen = true }
    }

    var body: some View {
        Button(action: open) {
            if filter.filtering {
                CentraidIconView(iconKey: "Sliders", tint: Theme.color("bg", scheme), size: 18)
                    .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                    .background(Circle().fill(Theme.color("text", scheme)))
                    .contentShape(Rectangle())
                    .edgeOverMedia()
            } else {
                CentraidIconView(iconKey: "Sliders", tint: Theme.color("text", scheme), size: 18)
                    .headerKeyPlate()
            }
        }
        .buttonStyle(.plain)
        .kitMenu(filter.menu, isPresented: $menuOpen) { item in
            if item.opensFilters { sheetAfterMenu = true } else { onTap(item.selectorID) }
        }
        .onChange(of: menuOpen) { _, open in
            if !open, sheetAfterMenu {
                sheetAfterMenu = false
                sheetOpen = true
            }
        }
        .sheet(isPresented: $sheetOpen) {
            OptionSheet(title: "", head: AnyView(
                RoomSheetHeader(title: filter.filters.title, save: filter.sheetSave, cancelFallback: "filter-close") { _ in sheetOpen = false }
            )) {
                RoomMenuBlock(menu: filter.filters) { selector in
                    if selector == filter.clearSelectorID_p { sheetOpen = false }
                    onTap(selector)
                }
            }
            .accessibilityIdentifier(filter.filters.selectorID)
        }
        #if DEBUG
        .onChange(of: devShell.pending) { _, _ in takeDevShell() }
        .onAppear { takeDevShell() }
        #endif
        .accessibilityIdentifier(filter.hasMenu ? filter.menu.selectorID : "room-filter-menu")
        .accessibilityLabel(filter.accessibilityLabel)
        .accessibilityValue(filter.filtering ? filter.chip.label : "")
    }
}

private extension Centraid_Core_V1_RoomFilterMenu {
    var sheetSave: Centraid_Core_V1_RoomExplicitSave {
        .with {
            $0.saveLabel = showLabel
            $0.saveSelectorID = "filter-show"
            $0.saveEnabled = true
        }
    }
}

struct RoomSearchResultsHeader: View {
    let search: Centraid_Core_V1_RoomSearch
    let onTap: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(search.recent, id: \.selectorID) { row in
                RoomRowBlock(row: row, onTap: onTap)
            }
            ForEach(search.containers, id: \.selectorID) { row in
                RoomRowBlock(row: row, onTap: onTap)
            }
        }
    }
}

struct RoomSearchDraft: Equatable {
    private(set) var term = ""
    private var selector: String?
    private var pending = false
    private var sync = RoomTextSync()

    mutating func edit(_ next: String, in search: Centraid_Core_V1_RoomSearch) -> UInt64? {
        guard next != term else { return nil }
        term = next
        return say(search)
    }

    private mutating func say(_ search: Centraid_Core_V1_RoomSearch) -> UInt64? {
        pending = !search.open
        guard search.open, !sync.isEcho(term, remoteValue: search.term, acceptedSeq: search.acceptedSeq) else { return nil }
        return sync.nextSeq()
    }

    /// `held` is the room's: a field drawn again shows that typing and says again what was not answered.
    mutating func receive(_ search: Centraid_Core_V1_RoomSearch, held: RoomSearchDraft? = nil) -> UInt64? {
        if selector == nil, let held, held.selector == search.selectorID {
            self = held
            if search.acceptedSeq < sync.lastSentSeq { pending = true }
        } else if selector != search.selectorID {
            selector = search.selectorID
            sync = RoomTextSync()
        }
        if pending {
            sync.resume(after: search.acceptedSeq)
            return say(search)
        }
        if let taken = sync.take(search.term, acceptedSeq: search.acceptedSeq, shown: term) { term = taken }
        return nil
    }
}

struct RoomSearchInput: View {
    let search: Centraid_Core_V1_RoomSearch
    let callbacks: RoomCallbacks
    let focused: FocusState<Bool>.Binding
    var clears = true
    @State private var draft = RoomSearchDraft()
    @Environment(\.roomTyping) private var typing

    private var text: Binding<String> {
        Binding(get: { draft.term }, set: { next in
            let seq = draft.edit(next, in: search)
            typing?.search = draft
            if let seq { callbacks.change(search.selectorID, seq, .text(next)) }
        })
    }

    private func receive(_ current: Centraid_Core_V1_RoomSearch) {
        let seq = draft.receive(current, held: typing?.search)
        typing?.search = draft
        if let seq { callbacks.change(current.selectorID, seq, .text(draft.term)) }
    }

    var body: some View {
        TextField(search.placeholder.isEmpty ? KitWords.SEARCH : search.placeholder, text: text)
            .focused(focused)
            .kitType(.row)
            .foregroundStyle(Surface.ink)
            .submitLabel(.search)
            .textInputAutocapitalization(search.verbatim ? .never : nil)
            .autocorrectionDisabled(search.verbatim)
            .accessibilityIdentifier(search.selectorID)
            .onChange(of: search, initial: true) { _, current in receive(current) }
        if clears, !draft.term.isEmpty, search.open {
            Button { text.wrappedValue = "" } label: {
                ZStack {
                    Circle().fill(Surface.meta)
                    CentraidIconView(iconKey: "X", tint: Surface.page, size: 10)
                }
                .frame(width: 20, height: 20)
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(KitWords.CLEAR_SEARCH)
            .accessibilityIdentifier("search-clear")
        }
    }
}

private struct RoomSearchBar: View {
    let search: Centraid_Core_V1_RoomSearch
    let callbacks: RoomCallbacks
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 8) {
            HStack(spacing: 8) {
                CentraidIconView(iconKey: "Search", tint: Surface.meta, size: BandMetrics.searchGlyph)
                    .accessibilityHidden(true)
                if !search.scopeLabel.isEmpty {
                    Text(search.scopeLabel).kitType(.meta).foregroundStyle(Surface.meta)
                        .accessibilityIdentifier("search-scope")
                }
                RoomSearchInput(search: search, callbacks: callbacks, focused: $focused)
            }
            .padding(.horizontal, 12)
            .frame(height: BandMetrics.searchHeight)
            .bandGround(Capsule(), solid: "bgElev")

            if !search.closeSelectorID.isEmpty {
                BandKey(
                    iconKey: "X",
                    spoken: KitWords.CLOSE_SEARCH,
                    identifier: search.closeSelectorID,
                    action: { callbacks.tap(search.closeSelectorID) }
                )
            }
        }
        .padding(.horizontal, BandMetrics.inset)
        .padding(.top, BandMetrics.topGap)
        .bandFloor()
        .onAppear { focused = true }
    }
}

private struct RoomSelectionBar: View {
    let selection: Centraid_Core_V1_RoomSelection
    let onTap: (String) -> Void

    /// One verb: its glyph over its word, a 44pt target; every key takes an equal share.
    private func verb(_ action: Centraid_Core_V1_RoomMenuItem) -> some View {
        let ink = action.destructive && action.enabled ? StateColor.red.text : Surface.ink
        return Button { onTap(action.selectorID) } label: {
            VStack(spacing: BandMetrics.labelGap) {
                if !action.icon.isEmpty {
                    CentraidIconView(iconKey: action.icon, tint: ink, size: BandMetrics.iconSize)
                        .frame(width: BandMetrics.markSize, height: BandMetrics.markSize)
                }
                Text(action.label)
                    .centraidType("band", scales: false)
                    .foregroundStyle(ink)
                    .lineLimit(1)
                    .fixedSize()
            }
            .opacity(action.enabled ? 1 : 0.4)
            .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse)
            .contentShape(Rectangle())
        }
        .buttonStyle(BandPress(inset: 2))
        .disabled(!action.enabled)
        .accessibilityLabel(action.label)
        .accessibilityIdentifier(action.selectorID)
    }

    var body: some View {
        HStack(spacing: 0) {
            ForEach(selection.actions, id: \.selectorID) { verb($0) }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
        .bandGround(RoundedRectangle(cornerRadius: 32, style: .continuous), solid: "bgElev")
        .padding(.horizontal, BandMetrics.inset)
        .padding(.top, BandMetrics.topGap)
        .bandFloor()
    }
}

private struct PhotoZoomSwitch: View {
    let zoom: Centraid_Core_V1_RoomPhotoZoom
    let onZoom: (Centraid_Core_V1_RoomPhotoZoom) -> Void

    var body: some View {
        KitSegmented(
            options: [
                (key: Centraid_Core_V1_RoomPhotoZoom.years, label: KitWords.PHOTO_YEARS),
                (key: Centraid_Core_V1_RoomPhotoZoom.months, label: KitWords.PHOTO_MONTHS),
                (key: Centraid_Core_V1_RoomPhotoZoom.all, label: KitWords.PHOTO_ALL),
            ],
            selected: zoom,
            identifier: "photo-grid-zoom",
            segmentID: { zoom, _ in
                switch zoom {
                case .years: return "years"
                case .months: return "months"
                case .all, .unspecified, .UNRECOGNIZED: return "all"
                }
            },
            onSelect: onZoom
        )
        .padding(.bottom, 4)
    }
}

private struct RoomBandBar: View {
    let band: Centraid_Core_V1_RoomBand
    var folded = false
    let onTap: (String) -> Void
    let onOpenMore: () -> Void

    @Environment(\.colorScheme) private var scheme

    private var isShellBand: Bool {
        band.homeSelectorID.isEmpty && band.searchSelectorID.isEmpty
            && !band.hasMore && band.moreSelectorID.isEmpty && !band.tabs.isEmpty
    }

    var body: some View {
        if isShellBand {
            HomeBand(
                places: band.tabs.map { tab in
                    BandPlace(
                        id: tab.selectorID,
                        label: tab.label,
                        spoken: tab.label + (tab.selected ? ", " + KitWords.BAND_CURRENT : ""),
                        iconKey: tab.icon,
                        selected: tab.selected
                    )
                },
                onSelect: onTap
            )
        } else {
            appBand
        }
    }

    private var appBand: some View {
        BandGlassGroup(spacing: BandMetrics.groupSpacing) {
            HStack(spacing: BandMetrics.plateGap) {
                if !band.homeSelectorID.isEmpty {
                    BandKey(
                        iconKey: "Home",
                        spoken: KitWords.BAND_HOME,
                        identifier: band.homeSelectorID,
                        action: { onTap(band.homeSelectorID) }
                    )
                }
                if !band.tabs.isEmpty || band.hasMore || !band.moreSelectorID.isEmpty {
                    HStack(spacing: BandMetrics.groupGutter) {
                        ForEach(folded ? band.tabs.filter(\.selected) : band.tabs, id: \.selectorID) { tab in
                            roomTabButton(
                                iconKey: tab.icon,
                                label: tab.label,
                                selected: tab.selected,
                                identifier: tab.selectorID,
                                action: { onTap(tab.selectorID) }
                            )
                        }
                        if band.hasMore || !band.moreSelectorID.isEmpty || folded {
                            roomTabButton(
                                iconKey: "MoreHoriz",
                                label: KitWords.BAND_MORE,
                                selected: band.moreSelected,
                                identifier: band.moreSelectorID.isEmpty ? "band-more" : band.moreSelectorID,
                                action: onOpenMore
                            )
                        }
                    }
                    .padding(BandMetrics.platePad)
                    .frame(maxWidth: .infinity)
                    .bandGround(Capsule(), solid: "bgElev")
                }
                if !band.searchSelectorID.isEmpty {
                    BandKey(
                        iconKey: "Search",
                        spoken: KitWords.SEARCH,
                        identifier: band.searchSelectorID,
                        action: { onTap(band.searchSelectorID) }
                    )
                }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, BandMetrics.inset)
        .padding(.top, BandMetrics.topGap)
        .bandFloor()
    }

    private func roomTabButton(
        iconKey: String,
        label: String,
        selected: Bool,
        identifier: String,
        action: @escaping () -> Void
    ) -> some View {
        let ink = selected ? Surface.ink : Surface.meta
        return Button(action: action) {
            VStack(spacing: BandMetrics.labelGap) {
                CentraidIconView(
                    iconKey: iconKey,
                    tint: ink,
                    size: BandMetrics.iconSize,
                    strokeWidth: CentraidGeometry.appMarkStroke
                )
                .frame(width: BandMetrics.markSize, height: BandMetrics.markSize)
                Text(label)
                    .centraidType(selected ? "control" : "band", scales: false)
                    .foregroundStyle(ink)
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
            }
            .padding(.top, BandMetrics.tabTop)
            .padding(.bottom, BandMetrics.tabBottom)
            .frame(maxWidth: .infinity, minHeight: BandMetrics.tabMinHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(identifier)
        .accessibilityLabel(label + (selected ? ", " + KitWords.BAND_CURRENT : ""))
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : [.isButton])
    }
}

extension Centraid_Core_V1_Room {
    /// A sheet that is one confirm and nothing else: it takes the height of its words (L-11).
    var isStandaloneConfirm: Bool {
        guard case .ready(let ready)? = state, ready.blocks.count == 1,
              case .confirm? = ready.blocks[0].kind else {
            return false
        }
        return true
    }
}

private extension Centraid_Core_V1_RoomSection {
    var isAFewRows: Bool {
        heading.isEmpty && nextPageSelectorID.isEmpty && (1...4).contains(blocks.count) && blocks.allSatisfy {
            if case .row? = $0.kind { true } else { false }
        }
    }
}

private extension Centraid_Core_V1_RoomField {
    var keepsItsHeight: Bool {
        guard case .text(let text)? = input else { return false }
        // A search changes the number of rows as the member types. Switching sheet
        // layouts would replace the focused field when the list shrinks or empties.
        if text.kind == .search { return false }
        return text.kind != .paragraph || text.lines > 0
    }
}

extension Centraid_Core_V1_Room {
    /// A sheet of a sentence and a row or two ("No note called …" / Create note), or of one name: it
    /// takes the height of its words rather than half the screen.
    var isCompactSheet: Bool {
        guard kind == .sheet, case .ready(let ready)? = state,
              (1...3).contains(ready.blocks.count) else { return false }
        let typed = ready.blocks.contains { if case .form? = $0.kind { true } else { false } }
        return ready.blocks.allSatisfy { block in
            switch block.kind {
            case .prose?, .row?, .facts?, .empty?, .menu?, .hero?: true
            case .actions(let pills)?: pills.stacked && !typed
            case .categoryGrid(let grid)?: grid.choices
            case .section(let section)?: section.isAFewRows
            case .form(let form)?: form.fields.count == 1 && form.fields[0].keepsItsHeight
            default: false
            }
        }
    }
}

/// THE COMPACT SHEET'S ONE DETENT: its measured height, scrolling inside when it is taller.
private struct CompactSheetFit: ViewModifier {
    let on: Bool
    @State private var natural: CGFloat = 0
    @State private var floor: CGFloat = 0

    func body(content: Content) -> some View {
        if on {
            ScrollView {
                content
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { natural = $0 }
            }
            .scrollBounceBehavior(.basedOnSize)
            .onGeometryChange(for: CGFloat.self) { $0.safeAreaInsets.bottom } action: { floor = $0 }
            .presentationDetents(natural > 0 ? [.height(natural + SheetFit.inset(floor))] : [.medium])
        } else {
            content
        }
    }
}

/// A ROUTED SHEET'S DETENTS: half and full for a page in a sheet; none for a confirm, whose
/// `SheetRoom` fits its own height so no empty half sheet hangs under the buttons (L-11).
private struct RoutedSheetDetents: ViewModifier {
    let fits: Bool
    var tall = false

    func body(content: Content) -> some View {
        if fits {
            content
        } else {
            content.presentationDetents(tall ? [.large] : [.medium, .large])
        }
    }
}

extension Centraid_Core_V1_Room {
    /// A sheet of photographs, or whose forms hold more than a couple of fields, opens at the large size, as the boards draw it.
    var opensTall: Bool {
        guard kind == .sheet || kind == .editor, case .ready(let ready)? = state else { return false }
        var fields = 0
        for block in ready.blocks {
            switch block.kind {
            case .photoGrid?, .photoCircle?, .widgetPreview?: return true
            case .form(let form)?: fields += form.fields.count + form.repeats.count
            default: break
            }
        }
        return fields > 2
    }
}

/// A trailing rail of index letters: a tap or a drag along it scrolls to that letter's section.
private struct IndexRail: View {
    let letters: [(letter: String, anchor: String)]
    let rowHeight: CGFloat
    let onPick: (String) -> Void

    @State private var selected = ""
    @State private var lastPicked = ""

    private var position: Int {
        letters.firstIndex { $0.anchor == selected } ?? 0
    }

    private func pick(_ index: Int) {
        guard letters.indices.contains(index) else { return }
        selected = letters[index].anchor
        onPick(selected)
    }

    var body: some View {
        rail.frame(maxHeight: .infinity)
    }

    private var rail: some View {
        VStack(spacing: 0) {
            ForEach(Array(letters.enumerated()), id: \.offset) { _, entry in
                Text(entry.letter)
                    .kitType(.badge)
                    .kitStrong()
                    .foregroundStyle(Surface.ink)
                    .frame(width: CentraidGeometry.pageMargin, height: rowHeight)
                    .accessibilityHidden(true)
            }
        }
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0, coordinateSpace: .local)
                .onChanged { value in
                    guard !letters.isEmpty else { return }
                    let index = min(max(Int(value.location.y / rowHeight), 0), letters.count - 1)
                    let anchor = letters[index].anchor
                    guard anchor != lastPicked else { return }
                    lastPicked = anchor
                    pick(index)
                }
                .onEnded { _ in lastPicked = "" }
        )
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(KitWords.JUMP_TO_LETTER)
        .accessibilityValue(letters.indices.contains(position) ? letters[position].letter : "")
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment: pick(position + 1)
            case .decrement: pick(position - 1)
            @unknown default: break
            }
        }
        .accessibilityActions {
            ForEach(Array(letters.enumerated()), id: \.offset) { index, entry in
                Button(entry.letter) { pick(index) }
            }
        }
    }
}

/// A detail page's verbs, fixed at the foot: the page ends above them.
private struct RoomActionBarView: View {
    let bar: Centraid_Core_V1_RoomActionBar
    let onTap: (String) -> Void

    @Environment(\.appAccent) private var accent

    var body: some View {
        HStack(spacing: 0) {
            ForEach(Array(bar.keys.enumerated()), id: \.offset) { _, key in
                Button { onTap(key.selectorID) } label: {
                    CentraidIconView(
                        iconKey: key.icon,
                        tint: key.destructive ? StateColor.red.text : (key.on ? accent.text : Surface.ink),
                        size: 22,
                        solid: key.on
                    )
                    .frame(maxWidth: .infinity, minHeight: 48)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(key.label)
                .accessibilityAddTraits(key.on ? .isSelected : [])
                .accessibilityIdentifier(key.selectorID)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 4)
        .background { Surface.page.ignoresSafeArea(edges: .bottom) }
        .overlay(alignment: .top) { KitHairline(inset: 0) }
    }
}

enum PhotoHeaderGround {
    case clear, page, photos

    static func over(_ zoom: Centraid_Core_V1_RoomPhotoZoom?) -> PhotoHeaderGround {
        zoom == .months || zoom == .years ? .page : .photos
    }
}

/// What stands under the Photos title: the count or the date, and the filter in use. It is part of
/// the page until something scrolls under it: a dark ground over edge-to-edge photographs, the
/// page's own over dated ones.
struct PhotoLibraryHeader: View {
    let header: Centraid_Core_V1_RoomHeader
    /// The largest text leaves no room for the title beside the keys, so it stands under them.
    var titled = false
    let ground: PhotoHeaderGround
    let onTap: (String) -> Void

    @Environment(\.photoScroll) private var scrollState
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var overPhotos: Bool { ground == .photos }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if titled {
                Text(header.title)
                    .kitType(.title)
                    .foregroundStyle(overPhotos ? Color.white : Surface.ink)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("kit-header-title")
            }
            HStack(spacing: 12) {
                Text(scrollState?.subtitle(fallback: header.subtitle) ?? header.subtitle)
                    .kitType(.meta)
                    .dynamicTypeSize(...Theme.reflowSize)
                    .foregroundStyle(overPhotos ? Color.white : Surface.meta)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("photo-subtitle")
                if header.hasLead {
                    RoomLeadButton(lead: header.lead, tint: overPhotos ? Color.white : Surface.meta, onTap: onTap)
                }
            }
            .frame(maxWidth: .infinity, minHeight: 28, alignment: .leading)
            .padding(.horizontal, CentraidGeometry.pageMargin)
            if header.filter.hasChip {
                RoomFilterChipBar(chip: header.filter.chip, onTap: onTap)
            }
        }
        .background(alignment: .top) {
            ZStack(alignment: .top) {
                scrim(Surface.tile.opacity(0.7), fade: 80)
                    .opacity(overPhotos ? 1 : 0)
                scrim(Surface.page, fade: PageFadeMetrics.top)
                    .opacity(ground == .page ? 1 : 0)
            }
            .animation(reduceMotion ? nil : .easeOut(duration: 0.15), value: ground)
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private func scrim(_ shade: Color, fade: CGFloat) -> some View {
        GeometryReader { geometry in
            let barHeight = max(0, geometry.frame(in: .global).minY)
            VStack(spacing: 0) {
                shade
                    .frame(height: barHeight + geometry.size.height)
                LinearGradient(
                    colors: [shade, shade.opacity(0)],
                    startPoint: .top,
                    endPoint: .bottom
                )
                .frame(height: fade)
            }
            .offset(y: -barHeight)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

private extension Centraid_Core_V1_RoomBlock {
    var isWall: Bool {
        if case .wall? = kind { true } else { false }
    }
}
