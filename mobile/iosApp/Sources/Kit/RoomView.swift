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
                    .modifier(RoutedSheetDetents(fits: shown.room.isStandaloneConfirm || shown.room.isCompactSheet, tall: shown.room.isTallForm))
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
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if let sentence = store.hostStatusSentence, !sentence.isEmpty {
                StatusLineView(
                    status: .with { $0.sentence = sentence },
                    identifier: "shell-status"
                )
            }
        }
        .task {
            await store.start()
        }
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
    var isOverlay = false

    @Environment(\.colorScheme) private var scheme
    @State private var restoredAnchor = ""
    @State private var typing = RoomTyping()
    @State private var moreMenuPresented = false
    @StateObject private var photoScroll = PhotoScrollState()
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

    private var plainGround: Bool { room.kind == .chat }

    @State private var keyboardUp = false

    private var chatStatus: Centraid_Core_V1_RoomStatusLine? {
        guard room.kind == .chat, room.hasStatusLine, !room.statusLine.sentence.isEmpty,
              room.ready.blocks.contains(where: { if case .chatThread? = $0.kind { true } else { false } }) else { return nil }
        return room.statusLine
    }

    @Environment(\.roomsCovered) private var covered

    private var lockedUp: Bool { room.hasHeader && room.header.hasLockup }

    /// A pushed page draws its title large at the top of its content, under the round back key, and
    /// scrolls it away with the content; a hero first (a person, a workout) is the title itself.
    private var titleInContent: Bool { room.kind == .pushedPage && room.hasHeader && !ownsChrome && !compactBar }

    private var largeRootTitleInContent: Bool {
        room.key == "calendar" && room.kind == .appPlace && room.hasHeader && !room.header.hasBack
            && !room.header.title.isEmpty && bandTypeSize >= Theme.reflowSize
    }

    /// CHAT'S SETTINGS PAGE draws the board's bar: a round back key, the title small and centred.
    private var compactBar: Bool {
        room.kind == .pushedPage && (Self.compactChatPage(room.key) || (room.hasHeader && room.header.small))
    }

    static func compactChatPage(_ key: String) -> Bool { key.hasPrefix("chat/") && key != "chat/trash" }

    private var heroFirst: Bool {
        guard case .ready(let ready)? = room.state, case .hero? = ready.blocks.first?.kind else { return false }
        return true
    }

    /// What scrolls at the head of the content: Home's lockup, or a pushed page's title and scope
    /// line. In the scroll so a large text size never pins it over the page.
    private var selecting: Bool {
        room.hasSelection && room.selection.on && !room.selection.doneSelectorID.isEmpty
    }

    /// The header as drawn: while selecting, the count takes the subtitle's place under the title.
    private var shownHeader: Centraid_Core_V1_RoomHeader {
        var header = room.header
        if selecting, !room.selection.label.isEmpty, room.selection.label != room.header.title {
            header.subtitle = room.selection.label
        }
        if photoLibrary, photoScroll.away || photoScroll.dragging, !photoScroll.date.isEmpty {
            header.subtitle = photoScroll.date
        }
        return header
    }

    private var editorTitleBelow: Bool {
        room.kind == .editor && room.hasHeader && headerSave == nil && editorHeaderSave == nil && bandTypeSize >= Theme.reflowSize && !room.header.title.isEmpty
    }

    private var contentHead: AnyView? {
        if lockedUp {
            return AnyView(RoomLockupBar(header: room.header, onTap: callbacks.tap))
        }
        if largeRootTitleInContent {
            return AnyView(
                VStack(alignment: .leading, spacing: 0) {
                    KitHeader(title: room.header.title).fixedSize(horizontal: false, vertical: true)
                    if room.header.hasLead {
                        RoomSubtitleBar(header: room.header, onTap: callbacks.tap)
                    }
                }
            )
        }
        if editorTitleBelow { return AnyView(KitHeader(title: room.header.title).fixedSize(horizontal: false, vertical: true)) }
        guard titleInContent else { return nil }
        let title = heroFirst ? "" : room.header.title
        let chip = room.header.filter.hasChip
        guard !title.isEmpty || !shownHeader.subtitle.isEmpty || !shownHeader.crumbs.isEmpty || chip else { return nil }
        return AnyView(
            VStack(alignment: .leading, spacing: 0) {
                KitHeader(title: title)
                if !shownHeader.crumbs.isEmpty {
                    RoomCrumbBar(crumbs: shownHeader.crumbs, onTap: callbacks.tap)
                    Text(shownHeader.crumbsCaption)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .padding(.horizontal, CentraidGeometry.pageMargin)
                } else if !shownHeader.subtitle.isEmpty {
                    RoomSubtitleBar(header: shownHeader, onTap: callbacks.tap)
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
            change: { selector, seq, value in
                store.change(instance: shown.instance, selectorID: selector, seq: seq, value: value)
            },
            scrolled: { anchor, fraction in
                store.scrolled(instance: shown.instance, anchorSelectorID: anchor, anchorFractionMilli: fraction)
            },
            canvas: { event in
                store.sendCanvas(instance: shown.instance, event: event)
            },
            photoPaths: { refs in await store.photoContentPaths(refs, instance: shown.instance) },
            photoTilePaths: { refs in await store.photoContentPaths(refs, instance: shown.instance, tile: true) },
            videoSource: { ref in await store.photoVideoSource(ref, instance: shown.instance) },
            documentFile: { hash in await store.documentFile(hash) },
            photoScope: "\(store.photoContentScope.uuidString):\(shown.instance)"
        )
    }

    var body: some View {
        WordsShield(secure: room.secure) {
            roomScaffold
        }
        .privacySensitive(room.secure)
        .appAccent(room.hueKey)
        .environment(\.roomTyping, typing)
        .environment(\.roomPhotoPaths, callbacks.photoPaths)
        .environment(\.roomDocumentFile, callbacks.documentFile)
        .environment(\.photoScroll, photoScroll)
        .environment(\.photoHeaderInset, photoHeaderInset)
        .environment(\.overMedia, photoLibrary)
        .environment(\.roomPageTitle, titleInContent && !heroFirst ? room.header.title : "")
        .sheet(
            isPresented: Binding(
                get: { !isOverlay && store.overlays[shown.instance] != nil },
                set: { presented in if !presented { store.dismissOverlay(shown.instance) } }
            )
        ) {
            if let over = store.overlays[shown.instance] {
                RoomView(shown: over, store: store, isOverlay: true)
                    .modifier(RoutedSheetDetents(fits: over.room.isStandaloneConfirm || over.room.isCompactSheet, tall: over.room.isTallForm))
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
        VStack(spacing: 0) {
            if room.hasHeader, !lockedUp, !titleInContent, !photoLibrary,
               !shownHeader.subtitle.isEmpty || (shownHeader.hasLead && !largeRootTitleInContent) {
                RoomSubtitleBar(header: shownHeader, onTap: callbacks.tap)
                    .readableColumn(readable, alignment: .leading)
            }
            if room.hasHeader, !lockedUp, !titleInContent, room.header.filter.hasChip {
                RoomFilterChipBar(chip: room.header.filter.chip, onTap: callbacks.tap)
                    .padding(.top, photoLibrary ? photoHeaderInset : 0)
                    .readableColumn(readable, alignment: .leading)
            }
            roomBodyContent(readable: readable, search: searchResults)
                .ignoresSafeArea(.container, edges: photoLibrary ? .bottom : [])
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .overlay(alignment: .top) {
            if photoLibrary {
                PhotoHeaderScrim(subtitle: shownHeader.subtitle)
                    .onGeometryChange(for: CGFloat.self) { max(PhotoGridMath.headerInset, $0.size.height) } action: {
                        photoHeaderInset = $0
                    }
            }
        }
        .environment(\.proseCard, room.kind == .home)
        .modifier(CourtyardLanding(selector: room.hasHeader && room.header.hasLockup ? room.header.lockup.landedSelectorID : "", onTap: callbacks.tap))
        .background((plainGround ? Surface.plainPage : Surface.page).ignoresSafeArea())
        .background(alignment: .top) { roundHeroWash }
        .overlay(alignment: .leading) { chatDrawerEdge }
        .environment(\.chatStatus, chatStatus)
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in keyboardUp = room.kind == .chat }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in keyboardUp = false }
        .navigationTitle(largeRootTitleInContent || moreMenuPresented ? "" : room.header.title)
        .navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(true)
        .toolbarBackground(photoLibrary ? .hidden : .automatic, for: .navigationBar)
        .toolbarBackground(plainGround ? Surface.plainPage : Surface.page, for: .navigationBar)
        .toolbarColorScheme(photoLibrary ? .dark : nil, for: .navigationBar)
        .toolbar {
            if !moreMenuPresented && !lockedUp && !ownsChrome {
                roomToolbar(largeLeadingTitle: largeLeadingTitle)
            }
        }
        .toolbar(covered || moreMenuPresented || lockedUp || ownsChrome || (room.kind == .chat && store.drawer != nil) ? .hidden : .automatic, for: .navigationBar)
        .safeAreaInset(edge: .top, spacing: 0) {
            // Home has no bar, and its lockup scrolls away: the page's colour stands under the
            // status bar so the widgets never run beneath the clock.
            if lockedUp {
                Color.clear.frame(height: 0).background(Surface.page.ignoresSafeArea(edges: .top))
            }
        }
        // THE CONTENT SCROLLS UNDER THE BAND (#1284): the chrome is an inset, so a list ends a band's height
        // above the foot and shows through the clear gaps around the band's glass, never a page-coloured strip.
        .safeAreaInset(edge: .bottom, spacing: 0) {
            roomBottomChrome
                .readableColumn()
        }
        .accessibilityHidden(moreMenuPresented)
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

    /// A swipe in from the leading edge of the chat opens the list of chats, as its header key does.
    @ViewBuilder
    private var chatDrawerEdge: some View {
        if room.kind == .chat, let key = room.header.keys.first(where: { $0.role == .leading }) {
            Color.clear
                .frame(width: 16)
                .contentShape(Rectangle())
                .gesture(
                    DragGesture(minimumDistance: 24).onEnded { drag in
                        if drag.translation.width > 60, abs(drag.translation.height) < 80 { callbacks.tap(key.selectorID) }
                    }
                )
                .accessibilityHidden(true)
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

    private var editorHeaderSave: Centraid_Core_V1_RoomExplicitSave? {
        guard room.kind == .editor, case .ready(let ready)? = room.state,
              ready.blocks.contains(where: { if case .photoCrop? = $0.kind { return true }; return false }),
              let saveKey = room.header.keys.first(where: { $0.role == .verb }) else { return nil }
        return .with {
            $0.saveLabel = saveKey.label
            $0.saveSelectorID = saveKey.selectorID
            $0.saveEnabled = saveKey.enabled
            $0.cancelLabel = KitWords.CANCEL
            $0.cancelSelectorID = room.header.back.selectorID
        }
    }

    private var closeOnlyHeader: Centraid_Core_V1_RoomExplicitSave? {
        guard !hasStandaloneConfirm, room.hasHeader, !room.header.title.isEmpty, !heroFirst, room.header.hasBack,
              room.header.keys.isEmpty else { return nil }
        return .with {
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
                    onTap: callbacks.tap
                )
            }
            roomBodyContent(readable: true)
        }
        .environment(\.saveInHeader, save != nil)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background((plainGround ? Surface.plainPage : Surface.page).ignoresSafeArea())
        .navigationTitle(editorTitleBelow || barAutosaveWords != nil ? "" : room.header.title)
        .navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(true)
        .toolbar {
            if save == nil { roomToolbar(largeLeadingTitle: false) }
            if save == nil, let words = barAutosaveWords {
                ToolbarItem(placement: .principal) {
                    Text(words)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .lineLimit(1)
                        .accessibilityIdentifier("note-autosave-status")
                }
            }
        }
        .toolbar(save == nil ? .automatic : .hidden, for: .navigationBar)
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if room.hasStatusLine, !room.statusLine.sentence.isEmpty {
                RoomStatusLineView(status: room.statusLine, onTap: callbacks.tap)
                    .readableColumn()
            }
        }
    }

    private var sheetRoom: some View {
        VStack(spacing: 0) {
            if let save = headerSave {
                RoomSheetHeader(
                    title: room.header.title,
                    save: save,
                    cancelFallback: room.header.hasBack ? room.header.back.selectorID : "",
                    onTap: callbacks.tap
                )
            } else if let close = closeOnlyHeader {
                RoomSheetHeader(
                    title: room.header.title,
                    save: close,
                    cancelFallback: room.header.back.selectorID,
                    onTap: callbacks.tap,
                    mark: room.header.hasMark ? room.header.mark : nil
                )
            } else if !hasStandaloneConfirm {
                HStack(spacing: 8) {
                    if room.hasHeader, !room.header.title.isEmpty, !heroFirst {
                        Text(room.header.title)
                            .kitType(.section)
                            .foregroundStyle(Surface.ink)
                            .accessibilityAddTraits(.isHeader)
                    }
                    Spacer(minLength: 0)
                    if room.hasHeader {
                        ForEach(Array(room.header.keys.enumerated()), id: \.offset) { _, key in
                            RoomHeaderKeyView(key: key, onTap: callbacks.tap)
                        }
                    }
                    if room.hasHeader, room.header.hasBack, !room.header.keys.contains(where: { $0.role == .verb }) {
                        KitIconKey(
                            iconKey: "X",
                            label: room.header.back.label.isEmpty ? KitWords.DISMISS : room.header.back.label,
                            identifier: room.header.back.selectorID,
                            action: { callbacks.tap(room.header.back.selectorID) }
                        )
                    }
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.top, 18)
                .padding(.bottom, 8)
            }

            if room.isCompactSheet, case .ready(let ready)? = room.state {
                ForEach(Array(ready.blocks.enumerated()), id: \.offset) { _, block in
                    RoomBlockView(block: block, callbacks: callbacks)
                }
            } else {
                roomBodyContent(readable: false)
                    .environment(\.saveInHeader, headerSave != nil)
            }

            if room.hasFoot {
                roomFoot
            }
            if room.hasStatusLine, !room.statusLine.sentence.isEmpty {
                RoomStatusLineView(status: room.statusLine, onTap: callbacks.tap)
                    .padding(.bottom, 12)
            }
        }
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
            Button {
                if room.header.hasBack, !room.header.back.selectorID.isEmpty {
                    callbacks.tap(room.header.back.selectorID)
                } else {
                    store.dismissStage()
                }
            } label: {
                CentraidIconView(iconKey: "X", tint: Theme.color("onStage", scheme), size: 18)
                    .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                    .background(Color.black.opacity(0.45), in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(KitWords.DISMISS)
            .padding(16)
        }
        .gesture(
            DragGesture(minimumDistance: 36)
                .onEnded { drag in
                    if drag.translation.height > 80 {
                        if room.header.hasBack, !room.header.back.selectorID.isEmpty {
                            callbacks.tap(room.header.back.selectorID)
                        } else {
                            store.dismissStage()
                        }
                    }
                }
        )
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
            ChatHeaderItems(header: header, onTap: callbacks.tap, hidden: moreMenuPresented)
        }
        if header.hasBack {
            RoomBackItem(back: header.back, round: titleInContent || room.kind == .editor, iconOnly: compactBar, roomScheme: scheme, onTap: callbacks.tap)
        }
        if largeLeadingTitle && !header.hasBack && !header.title.isEmpty
            && !largeRootTitleInContent {
            RootBarTitle(title: header.title, accessibilityHidden: moreMenuPresented)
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
            accessibilityHidden: moreMenuPresented,
            roomScheme: scheme
        )
    }

    private var trailingKeys: [RoomTrailingKey] {
        if selecting {
            var keys: [RoomTrailingKey] = []
            if room.selection.hasMore {
                keys.append(.key(Centraid_Core_V1_RoomKey.with {
                    $0.selectorID = room.selection.more.selectorID
                    $0.role = .menu
                    $0.icon = "MoreHoriz"
                    $0.label = KitWords.BAND_MORE
                    $0.enabled = true
                    $0.menu = room.selection.more
                }))
            }
            keys.append(.key(Centraid_Core_V1_RoomKey.with {
                $0.selectorID = room.selection.doneSelectorID
                $0.role = room.selection.iconBar ? .tool : .verb
                if room.selection.iconBar { $0.icon = "X" }
                $0.label = KitWords.DONE
                $0.enabled = true
            }))
            return keys
        }
        var keys: [RoomTrailingKey] = []
        if room.hasHeader, room.header.hasFilter { keys.append(.filter(room.header.filter)) }
        if room.hasHeader {
            keys += room.header.keys.filter { room.kind != .chat || $0.role != .leading }.map(RoomTrailingKey.key)
        }
        if room.hasSearch, !room.search.open, !room.hasBand, !room.search.selectorID.isEmpty {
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
                blocks: ready.blocks,
                head: contentHead,
                search: search,
                restore: room.hasRestore ? room.restore : nil,
                restoredAnchor: $restoredAnchor,
                readable: readable,
                callbacks: callbacks,
                pullsMark: lockedUp
            )
        } else if let search {
            ScrollView {
                VStack(spacing: 0) {
                    RoomSearchResultsHeader(search: search, onTap: callbacks.tap)
                        .readableColumn(readable, alignment: .leading)
                    roomPlaceholder(readable: readable)
                }
            }
            .scrollDismissesKeyboard(.interactively)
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
                    .accessibilityIdentifier("room-foot-caption")
            }
            if room.footIntro, !room.footNote.isEmpty {
                Text(room.footNote)
                    .kitType(.row)
                    .foregroundStyle(Surface.meta)
                    .padding(.bottom, 4)
                    .accessibilityIdentifier("room-foot-note")
            }
            KitInkButton(label: room.foot.label, identifier: room.foot.selectorID) {
                callbacks.tap(room.foot.selectorID)
            }
            .disabled(!room.foot.enabled)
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
                                if !section.blocks.contains(where: { $0.actions.toolbar }) {
                                    Surface.page.ignoresSafeArea(edges: .bottom)
                                }
                            }
                            .overlay(alignment: .top) {
                                if ruled { KitHairline(inset: 0) }
                            }
                    }
                }
            }
            if chatStatus == nil, room.hasStatusLine, !room.statusLine.sentence.isEmpty {
                RoomStatusLineView(status: room.statusLine, onTap: callbacks.tap)
            }
            if room.hasSelection, room.selection.on {
                RoomSelectionBar(selection: room.selection, onTap: callbacks.tap)
            } else if room.hasActionBar {
                RoomActionBarView(bar: room.actionBar, onTap: callbacks.tap)
            } else if room.hasFoot {
                roomFoot
                    .background {
                        if !room.footCaption.isEmpty || !room.footNote.isEmpty {
                            Surface.page.ignoresSafeArea(edges: .bottom)
                        }
                    }
            } else if room.hasSearch, room.search.open {
                RoomSearchBar(search: room.search, callbacks: callbacks, hintsBelow: room.kind == .home)
                    .id(room.search.selectorID)
            } else if ChatBand.shown(hasBand: room.hasBand, isChat: room.kind == .chat, keyboardUp: keyboardUp) {
                RoomBandBar(
                    band: room.band,
                    collapsed: photoScroll.away && photoZoom != nil,
                    folded: bandFolded,
                    zoom: photoZoom,
                    onZoom: emitPhotoZoom,
                    onTap: callbacks.tap,
                    onOpenMore: openMore
                )
            }
        }
        .bandStrip()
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
    let restore: Centraid_Core_V1_RoomPlace?
    @Binding var restoredAnchor: String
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
    @State private var hasPaged = false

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
            case .noteEditor?, .photoCrop?, .chatThread?:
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
                    Group {
                        if hasPaged || growsInPlace || eagerColumnContent {
                            VStack(spacing: 0) { columnContent }
                        } else {
                            LazyVStack(spacing: 0) { columnContent }
                        }
                    }
                    .environment(\.letterJump, railSections.isEmpty || showsRail ? nil : LetterJump(letters: railSections) {
                        proxy.scrollTo($0, anchor: .top)
                    })
                    .readableColumn(readable)
                    .padding(.bottom, 16)
                    .modifier(PullToTurn(on: pullsMark))
                }
                .scrollDismissesKeyboard(.interactively)
                .contentMargins(.bottom, 12, for: .scrollContent)
                .clearBottomScrollEdge()
                .onChange(of: growsInPlace, initial: true) { _, grows in
                    if grows { hasPaged = true }
                }
                .onAppear { applyRestore(using: proxy) }
                .onChange(of: restore?.anchorSelectorID ?? "") { _, _ in
                    applyRestore(using: proxy)
                }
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
            // Two blocks sharing one id make the lazy column rebuild a field under the member's typing.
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

    /// A lazy column moves the member down by the height of the rows a paged block gains, so such a page is laid
    /// out whole. A form is too: its chooser can start paging while its field is being typed in.
    private var growsInPlace: Bool {
        blocks.contains { block in
            switch block.kind {
            case .section(let section)?: !section.nextPageSelectorID.isEmpty
            case .mentionedIn(let mentioned)?: !mentioned.nextPageSelectorID.isEmpty
            case .trash?, .form?: true
            default: false
            }
        }
    }

    private var eagerColumnContent: Bool {
        guard search == nil else { return false }
        if containsHealthMetrics(blocks) { return true }
        var hasChoice = false
        for block in blocks {
            guard case .section(let section)? = block.kind, section.style == .eyebrow,
                  !section.rail else { return false }
            for child in section.blocks {
                switch child.kind {
                case .choice?: hasChoice = true
                case .row?, .prose?: break
                default: return false
                }
            }
        }
        return hasChoice
    }

    private func containsHealthMetrics(_ blocks: [Centraid_Core_V1_RoomBlock]) -> Bool {
        blocks.contains { block in
            switch block.kind {
            case .healthMetrics?: true
            case .section(let section)?: containsHealthMetrics(section.blocks)
            default: false
            }
        }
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
            }
            .scrollDismissesKeyboard(.interactively)
            .clearBottomScrollEdge()
        }
    }

    private func applyRestore(using proxy: ScrollViewProxy) {
        guard let anchor = restore?.anchorSelectorID, !anchor.isEmpty, anchor != restoredAnchor else { return }
        restoredAnchor = anchor
        proxy.scrollTo(anchor, anchor: .top)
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

private struct RoomSubtitleBar: View {
    let header: Centraid_Core_V1_RoomHeader
    let onTap: (String) -> Void

    var body: some View {
        HStack(spacing: 6) {
            if header.hasLead {
                Button { onTap(header.lead.selectorID) } label: {
                    HStack(spacing: 4) {
                        Text(header.lead.label)
                            .kitType(.meta)
                            .kitHeld()
                            .foregroundStyle(Surface.meta)
                            .fixedSize(horizontal: false, vertical: true)
                        CentraidIconView(iconKey: header.lead.icon, tint: Surface.meta, size: 12)
                    }
                    .contentShape(Rectangle().inset(by: -12))
                }
                .buttonStyle(.plain)
                .accessibilityLabel(header.lead.a11YLabel.isEmpty ? header.lead.label : header.lead.a11YLabel)
                .accessibilityIdentifier(header.lead.selectorID)
            } else {
                Text(header.subtitle)
                    .kitType(.meta)
                    .kitHeld()
                    .foregroundStyle(Surface.meta)
                    .fixedSize(horizontal: false, vertical: true)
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
    var accessibilityHidden = false
    var roomScheme: ColorScheme = .light
    @Environment(\.overMedia) private var overMedia

    var body: some ToolbarContent {
        if keys.count > 2, !overMedia {
            // Three separate items beside a large title do not fit, and the bar folds them into its own "…".
            ToolbarItem(placement: .primaryAction) {
                HStack(spacing: 10) {
                    ForEach(keys, id: \.id) { face($0) }
                }
                .fixedSize()
            }
            .withoutSharedGlass()
        } else {
            slot(0)
            gap(1)
            slot(1)
            gap(2)
            slot(2)
            gap(3)
            slot(3)
        }
    }

    @ToolbarContentBuilder
    private func slot(_ index: Int) -> some ToolbarContent {
        if keys.indices.contains(index) {
            if overMedia, #available(iOS 26, *) {
                ToolbarItem(placement: .primaryAction) { mediaKey(keys[index]) }
                    .sharedBackgroundVisibility(.hidden)
            } else if overMedia {
                ToolbarItem(placement: .primaryAction) { mediaKey(keys[index]) }
            } else {
                ToolbarItem(placement: .primaryAction) { face(keys[index]) }
                    .withoutSharedGlass()
            }
        }
    }

    private func face(_ key: RoomTrailingKey) -> some View {
        Group {
            switch key {
            case .filter(let filter): RoomFilterButton(filter: filter, onTap: onTap)
            case .key(let key): RoomHeaderKeyView(key: key, onTap: onTap)
            }
        }
        .accessibilityHidden(accessibilityHidden)
    }

    private func mediaKey(_ key: RoomTrailingKey) -> some View {
        face(key).environment(\.colorScheme, roomScheme)
    }

    @ToolbarContentBuilder
    private func gap(_ index: Int) -> some ToolbarContent {
        if keys.indices.contains(index) {
            if #available(iOS 26.0, *) {
                ToolbarSpacer(.fixed, placement: .primaryAction)
            }
        }
    }
}

struct RoomHeaderKeyView: View {
    let key: Centraid_Core_V1_RoomKey
    let onTap: (String) -> Void

    var body: some View {
        switch key.role {
        case .add:
            KitAccentKey(
                iconKey: key.icon.isEmpty ? "Plus" : key.icon,
                label: key.label,
                identifier: key.selectorID,
                enabled: key.enabled,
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
                CentraidIconView(iconKey: "SortFilter", tint: Theme.color("bg", scheme), size: 18)
                    .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                    .background(Circle().fill(Theme.color("text", scheme)))
                    .contentShape(Rectangle())
                    .mediaKeyPlateWhenOver()
            } else {
                CentraidIconView(iconKey: "SortFilter", tint: Theme.color("text", scheme), size: 18)
                    .headerKeyPlate()
            }
        }
        .buttonStyle(.plain)
        // ANCHORED UNDER ITS KEY (#1284): the system menu grew out of the key over the title in the
        // same row; a popover with its arrow on top always opens below the bar.
        .popover(isPresented: $menuOpen, attachmentAnchor: .rect(.bounds), arrowEdge: .top) {
            KitMenuList(menu: filter.menu) { item in
                if item.opensFilters {
                    sheetAfterMenu = true
                    menuOpen = false
                } else {
                    menuOpen = false
                    onTap(item.selectorID)
                }
            }
            .presentationCompactAdaptation(.popover)
        }
        .onChange(of: menuOpen) { _, open in
            if !open, sheetAfterMenu {
                sheetAfterMenu = false
                sheetOpen = true
            }
        }
        .sheet(isPresented: $sheetOpen) {
            OptionSheet(title: filter.filters.title) {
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
        .accessibilityLabel(filterAccessibilityLabel)
        .accessibilityValue(filter.filtering ? filter.chip.label : "")
    }

    /// The headings Rust wrote for the menu and the sheet ("Filter, Sort"); the kit's word when there are none.
    var filterAccessibilityLabel: String {
        let headings = (filter.hasFilters ? [filter.filters.title] : [])
            + filter.menu.sections.map(\.heading)
        let named = headings.filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        return named.isEmpty ? KitWords.FILTER : named.joined(separator: ", ")
    }
}

struct RoomStatusLineView: View {
    let status: Centraid_Core_V1_RoomStatusLine
    let onTap: (String) -> Void

    var body: some View {
        var kitStatus = Centraid_Core_V1_StatusLine()
        kitStatus.sentence = status.sentence
        kitStatus.actionLabel = status.actionLabel
        kitStatus.refused = status.refused
        kitStatus.kind = status.kind
        kitStatus.seq = status.seq
        return StatusLineView(
            status: kitStatus,
            identifier: status.actionSelectorID.isEmpty ? "status-action" : status.actionSelectorID,
            onAct: status.actionSelectorID.isEmpty ? nil : { onTap(status.actionSelectorID) }
        )
    }
}

struct RoomSearchResultsHeader: View {
    let search: Centraid_Core_V1_RoomSearch
    let onTap: (String) -> Void

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 4) {
            ForEach(search.recent, id: \.selectorID) { row in
                RoomRowBlock(row: row, onTap: onTap)
            }
            ForEach(search.containers, id: \.selectorID) { row in
                RoomRowBlock(row: row, onTap: onTap)
            }
        }
    }
}

struct RoomSearchHints: View {
    let search: Centraid_Core_V1_RoomSearch

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if !search.feedback.isEmpty {
                Text(search.feedback).kitType(.meta).foregroundStyle(Surface.meta)
                    .accessibilityIdentifier("search-feedback")
            }
            if !search.corrected.isEmpty {
                Text(search.corrected).kitType(.meta).foregroundStyle(Surface.meta)
                    .accessibilityIdentifier("search-corrected")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, CentraidGeometry.pageMargin)
    }
}

struct RoomSearchDraft {
    private(set) var term = ""
    private var selector: String?
    private var pending = false
    private var sync = RoomTextSync()

    mutating func edit(_ next: String, in search: Centraid_Core_V1_RoomSearch) -> UInt64? {
        term = next
        pending = !search.open
        guard search.open, !sync.isEcho(next, remoteValue: search.term, acceptedSeq: search.acceptedSeq) else { return nil }
        return sync.nextSeq()
    }

    mutating func receive(_ search: Centraid_Core_V1_RoomSearch) -> UInt64? {
        if selector != search.selectorID {
            selector = search.selectorID
            sync = RoomTextSync()
        }
        sync.resume(after: search.acceptedSeq)
        if pending { return edit(term, in: search) }
        if sync.shouldAdopt(remoteValue: search.term, acceptedSeq: search.acceptedSeq, localText: term) {
            term = search.term
        }
        return nil
    }
}

struct RoomSearchInput: View {
    let search: Centraid_Core_V1_RoomSearch
    let callbacks: RoomCallbacks
    let focused: FocusState<Bool>.Binding
    @State private var draft = RoomSearchDraft()

    private var text: Binding<String> {
        Binding(get: { draft.term }, set: { next in
            if let seq = draft.edit(next, in: search) { callbacks.change(search.selectorID, seq, .text(next)) }
        })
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
            .onChange(of: search, initial: true) { _, current in
                if let seq = draft.receive(current) {
                    callbacks.change(current.selectorID, seq, .text(draft.term))
                }
            }
        if !draft.term.isEmpty, search.open {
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
    let hintsBelow: Bool
    @FocusState private var focused: Bool

    var body: some View {
        VStack(spacing: 0) {
            if !hintsBelow { RoomSearchHints(search: search) }
            field
            if hintsBelow { RoomSearchHints(search: search) }
        }
    }

    private var field: some View {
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
        .padding(.bottom, BandMetrics.floorPadding)
        .onAppear { focused = true }
    }
}

private struct RoomSelectionBar: View {
    let selection: Centraid_Core_V1_RoomSelection
    let onTap: (String) -> Void

    private func circle(_ action: Centraid_Core_V1_RoomMenuItem) -> some View {
        Button { onTap(action.selectorID) } label: {
            CentraidIconView(
                iconKey: action.icon,
                tint: action.enabled ? Surface.ink : Surface.meta,
                size: 20
            )
            .frame(width: 48, height: 48)
        }
        .buttonStyle(.plain)
        .disabled(!action.enabled)
        .bandGround(Circle(), solid: "bgElev")
        .accessibilityLabel(action.label)
        .accessibilityIdentifier(action.selectorID)
    }

    @ViewBuilder
    private var iconBar: some View {
        HStack {
            if let first = selection.actions.first { circle(first) }
            Text(selection.label)
                .kitType(.meta)
                .kitStrong()
                .foregroundStyle(Surface.ink)
                .lineLimit(1)
                .padding(.horizontal, 18)
                .frame(minHeight: 48)
                .bandGround(Capsule(), solid: "bgElev")
                .frame(maxWidth: .infinity)
            if selection.actions.count > 1, let last = selection.actions.last { circle(last) }
        }
        .padding(.horizontal, BandMetrics.inset)
        .padding(.bottom, BandMetrics.floorPadding)
    }

    var body: some View {
        if selection.iconBar {
            iconBar
        } else {
            barBody
        }
    }

    /// One verb: its glyph over its word, a 44pt target. The count is the header's scope line, so
    /// the bar holds verbs only; Move to trash stands apart at the trailing edge.
    private func verb(_ action: Centraid_Core_V1_RoomMenuItem) -> some View {
        let ink = !action.enabled ? Surface.meta : (action.destructive ? StateColor.red.text : Surface.ink)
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
            .padding(.horizontal, 8)
            .frame(minWidth: CentraidGeometry.targetMinCoarse, minHeight: CentraidGeometry.targetMinCoarse)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!action.enabled)
        .accessibilityLabel(action.label)
        .accessibilityIdentifier(action.selectorID)
    }

    private var barBody: some View {
        let keep = selection.actions.filter { !$0.destructive }
        let away = selection.actions.filter { $0.destructive }
        return HStack(spacing: 4) {
            ForEach(keep, id: \.selectorID) { verb($0) }
            Spacer(minLength: 16)
            ForEach(away, id: \.selectorID) { verb($0) }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
        .bandGround(RoundedRectangle(cornerRadius: 32, style: .continuous), solid: "bgElev")
        .padding(.horizontal, BandMetrics.inset)
        .padding(.bottom, BandMetrics.floorPadding)
    }
}

private struct RoomBandBar: View {
    let band: Centraid_Core_V1_RoomBand
    var collapsed = false
    var folded = false
    var zoom: Centraid_Core_V1_RoomPhotoZoom? = nil
    var onZoom: (Centraid_Core_V1_RoomPhotoZoom) -> Void = { _ in }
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
                if collapsed, let zoom {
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
                    .frame(maxWidth: .infinity)
                } else if !band.tabs.isEmpty || band.hasMore || !band.moreSelectorID.isEmpty {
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
        .padding(.bottom, BandMetrics.floorPadding)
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

/// Back to the named parent: the chevron on the header key's plate, with the parent's name beside it
/// when Rust shows one (`back.shown`).
private struct RoomBackItem: ToolbarContent {
    let back: Centraid_Core_V1_RoomBack
    let round: Bool
    var iconOnly = false
    var roomScheme: ColorScheme = .light
    let onTap: (String) -> Void

    private var words: String {
        if iconOnly { return "" }
        if round { return back.shown }
        return back.label.isEmpty ? KitWords.BACK : back.label
    }

    var body: some ToolbarContent {
        ToolbarItem(placement: .topBarLeading) {
            Button {
                onTap(back.selectorID)
            } label: {
                HStack(spacing: 4) {
                    CentraidIconView(iconKey: "ChevronLeft", tint: Surface.ink, size: words.isEmpty ? 18 : 16)
                    if !words.isEmpty {
                        Text(words)
                            .kitType(.row)
                            .foregroundStyle(Surface.ink)
                            .lineLimit(1)
                    }
                }
                .environment(\.colorScheme, roomScheme)
                .headerKeyPlate(words: !words.isEmpty)
                .fixedSize()
            }
            .buttonStyle(.plain)
            .accessibilityLabel(KitWords.backTo(parent: back.label))
            .accessibilityIdentifier(back.selectorID)
        }
        .withoutSharedGlass()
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

extension Centraid_Core_V1_Room {
    /// A sheet of a sentence and a row or two ("No note called …" / Create note): it takes the
    /// height of its words rather than half the screen.
    var isCompactSheet: Bool {
        guard kind == .sheet, case .ready(let ready)? = state,
              (1...3).contains(ready.blocks.count) else { return false }
        return ready.blocks.allSatisfy { block in
            switch block.kind {
            case .prose?, .row?, .facts?, .empty?: true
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
    /// A sheet whose form holds more than a couple of fields opens at the large size, as the boards draw it.
    var isTallForm: Bool {
        guard kind == .sheet || kind == .editor, case .ready(let ready)? = state else { return false }
        return ready.blocks.contains { block in
            guard case .form(let form)? = block.kind else { return false }
            return form.fields.count + form.repeats.count > 2
        }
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

/// A detail page's floating row of verbs at the foot: a glass pill of glyph keys, the destructive
/// one in red.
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
                        size: 22
                    )
                    .frame(maxWidth: .infinity, minHeight: 48)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(key.label)
                .accessibilityIdentifier(key.selectorID)
            }
        }
        .frame(height: 56)
        .background(.regularMaterial, in: Capsule())
        .overlay(Capsule().strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline))
        .shadow(color: .black.opacity(0.08), radius: 10, y: 4)
        .padding(.horizontal, 16)
        .padding(.bottom, 12)
    }
}

struct PhotoHeaderScrim: View {
    let subtitle: String

    var body: some View {
        ZStack(alignment: .topLeading) {
            GeometryReader { geometry in
                let headerHeight = max(0, geometry.frame(in: .global).minY)
                VStack(spacing: 0) {
                    Surface.tile.opacity(0.7)
                        .frame(height: headerHeight + geometry.size.height)
                    LinearGradient(
                        colors: [Surface.tile.opacity(0.7), .clear],
                        startPoint: .top,
                        endPoint: .bottom
                    )
                    .frame(height: 80)
                }
                .offset(y: -headerHeight)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
            Text(subtitle)
                .kitType(.meta)
                .foregroundStyle(Color.white)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, minHeight: 28, alignment: .leading)
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .accessibilityIdentifier("photo-subtitle")
        }
        .fixedSize(horizontal: false, vertical: true)
    }
}
