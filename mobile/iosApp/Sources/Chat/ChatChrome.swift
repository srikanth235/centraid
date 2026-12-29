import SwiftUI

/// THE CHAT HEADER: the list of chats at the leading edge, the title (with its menu on a saved chat) and
/// the trailing keys, on the same glass keys as every other room's bar.
struct ChatHeaderItems: ToolbarContent {
    let header: Centraid_Core_V1_RoomHeader
    let onTap: (String) -> Void

    var body: some ToolbarContent {
        ToolbarItem(placement: .topBarLeading) {
            if let leading = header.keys.first(where: { $0.role == .leading }) {
                RoomHeaderKeyView(key: leading, onTap: onTap)
            }
        }
        .withoutSharedGlass()
        ToolbarItem(placement: .principal) {
            ChatTitle(title: header.title, menu: header.hasTitleMenu ? header.titleMenu : nil, onTap: onTap)
        }
    }
}

struct ChatTitle: View {
    let title: String
    let menu: Centraid_Core_V1_RoomMenu?
    let onTap: (String) -> Void

    var body: some View {
        if title.isEmpty {
            EmptyView()
        } else if let menu, !menu.sections.isEmpty {
            RoomMenuKey(menu: menu, onTap: onTap) {
                HStack(spacing: 4) {
                    label
                    CentraidIconView(iconKey: "ChevronDown", tint: Surface.meta, size: 14)
                        .fixedSize()
                        .accessibilityHidden(true)
                }
                .frame(maxWidth: Self.width, minHeight: 44)
                .contentShape(Rectangle())
            }
            .accessibilityLabel(title)
            .accessibilityIdentifier("chat-title")
        } else {
            label.frame(maxWidth: Self.width).accessibilityAddTraits(.isHeader).accessibilityIdentifier("chat-title")
        }
    }

    /// What the bar leaves between its two keys, so a long title is cut and never reaches them.
    private static var width: CGFloat {
        let screen = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.screen.bounds.width }.first ?? 390
        return max(120, screen - 2 * (44 + 28))
    }

    private var label: some View {
        Text(title)
            .kitScaledFont(16, weight: .semibold)
            .foregroundStyle(Surface.ink)
            .lineLimit(1)
            .truncationMode(.tail)
    }
}

/// THE LIST OF CHATS over the chat: a panel from the leading edge, 320 wide and at most 85% of the
/// window, with the chat dimmed behind it. A tap on the dimmed chat, a swipe back or the screen reader's
/// escape closes it; focus moves in on open and the screen is announced anew on close.
struct ChatDrawerHost: View {
    @Environment(\.layoutDirection) private var direction
    @ObservedObject var store: RoomStore
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        GeometryReader { geometry in
            ZStack(alignment: .leading) {
                if let shown = store.drawer {
                    Button { store.dismissDrawer() } label: {
                        Color.black.opacity(0.32)
                            .ignoresSafeArea()
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityHidden(true)
                    .transition(.opacity)
                    RoomView(shown: shown, store: store)
                        .id(shown.instance)
                        .frame(width: min(320, geometry.size.width * 0.85))
                        .frame(maxHeight: .infinity)
                        .background(Surface.page.shadow(color: .black.opacity(0.18), radius: 14, x: 4).ignoresSafeArea())
                        .simultaneousGesture(
                            DragGesture(minimumDistance: 24).onEnded { drag in
                                if EdgeSwipeHome.accepts(drag.translation, rightToLeft: direction == .leftToRight) {
                                    store.dismissDrawer()
                                }
                            }
                        )
                        .accessibilityElement(children: .contain)
                        .accessibilityAddTraits(.isModal)
                        .accessibilityAction(.escape) { store.dismissDrawer() }
                        .transition(reduceMotion ? .opacity : .move(edge: .leading))
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.22), value: store.drawer?.instance)
        }
        .allowsHitTesting(store.drawer != nil)
        .onChange(of: store.drawer == nil) { _, closed in
            UIAccessibility.post(notification: .screenChanged, argument: nil)
            _ = closed
        }
    }
}

/// What a drawer room draws: the search field, then New chat, the sections of chats and the foot. While the
/// room is not ready, `fallback` draws the room's own body instead.
struct ChatDrawerPanel<Fallback: View>: View {
    let room: Centraid_Core_V1_Room
    let callbacks: RoomCallbacks
    @ViewBuilder let fallback: () -> Fallback

    @AccessibilityFocusState private var focused: Bool

    private var blocks: [Centraid_Core_V1_RoomBlock]? {
        if case .ready(let ready)? = room.state { return ready.blocks }
        return nil
    }

    var body: some View {
        VStack(spacing: 0) {
            if room.hasSearch {
                ChatDrawerSearch(search: room.search, callbacks: callbacks)
                    .accessibilityFocused($focused)
                if room.search.open, !room.header.subtitle.isEmpty {
                    Text(room.header.subtitle)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, CentraidGeometry.pageMargin)
                        .accessibilityIdentifier("search-state")
                }
            }
            if room.hasStatusLine, !room.statusLine.sentence.isEmpty {
                if room.statusLine.refused, room.statusLine.actionLabel.isEmpty {
                    ChatDrawerRefusal(sentence: room.statusLine.sentence)
                } else {
                    StatusLineView(roomStatus: room.statusLine, onTap: callbacks.tap)
                        .padding(.top, 8)
                }
            }
            if let blocks {
                ChatDrawerBlocks(blocks: blocks, search: room.search.open ? room.search : nil, callbacks: callbacks)
            } else {
                fallback()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Surface.page.ignoresSafeArea())
        .task(id: room.hasSearch) {
            guard room.hasSearch else { return }
            try? await Task.sleep(for: .milliseconds(350))
            guard !Task.isCancelled else { return }
            focused = true
        }
    }
}

private struct ChatDrawerBlocks: View {
    let blocks: [Centraid_Core_V1_RoomBlock]
    let search: Centraid_Core_V1_RoomSearch?
    let callbacks: RoomCallbacks
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let actions = blocks.indices.filter { if case .actions? = blocks[$0].kind { true } else { false } }
        let footIndex = actions.last.flatMap { index -> Int? in
            guard case .actions(let last)? = blocks[index].kind, last.actions.allSatisfy(\.quiet) else { return nil }
            return index
        }
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if let search { RoomSearchResultsHeader(search: search, onTap: callbacks.tap) }
                    ForEach(Array(blocks.enumerated()), id: \.offset) { index, block in
                        if index != footIndex { blockView(block) }
                    }
                    if let search, search.hasAsk { askButton(search.ask) }
                }
                .padding(.horizontal, 16)
                .padding(.bottom, 12)
            }
            .scrollDismissesKeyboard(.interactively)
            ForEach(Array(blocks.enumerated()), id: \.offset) { index, block in
                if index == footIndex, case .actions(let actions)? = block.kind {
                    ForEach(actions.actions, id: \.selectorID) { action in
                        Button { callbacks.tap(action.selectorID) } label: {
                            HStack(spacing: 10) {
                                CentraidIconView(iconKey: action.icon.isEmpty ? "Sliders" : action.icon, tint: Surface.meta, size: 18).accessibilityHidden(true)
                                Text(action.label).kitScaledFont(15).foregroundStyle(Surface.meta)
                                Spacer(minLength: 0)
                            }
                            .padding(.horizontal, 28)
                            .frame(minHeight: 56)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier(action.selectorID)
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func blockView(_ block: Centraid_Core_V1_RoomBlock) -> some View {
        switch block.kind {
        case .actions(let actions)?:
            ForEach(actions.actions, id: \.selectorID) { action in
                Button { callbacks.tap(action.selectorID) } label: {
                    HStack(spacing: 10) {
                        CentraidIconView(iconKey: action.icon.isEmpty ? "Compose" : action.icon, tint: Surface.ink, size: 18).accessibilityHidden(true)
                        Text(action.label).kitScaledFont(16, weight: .semibold).foregroundStyle(Surface.ink)
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, 12)
                    .frame(minHeight: 48)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier(action.selectorID)
            }
        case .section(let section)?:
            VStack(alignment: .leading, spacing: 2) {
                if !section.heading.isEmpty {
                    Text(section.heading)
                        .kitScaledFont(12, weight: .semibold)
                        .foregroundStyle(Surface.meta)
                        .padding(.horizontal, 12)
                        .padding(.top, 14)
                        .padding(.bottom, 4)
                        .accessibilityAddTraits(.isHeader)
                }
                ForEach(Array(section.blocks.enumerated()), id: \.offset) { _, inner in
                    if case .row(let row)? = inner.kind { threadRow(row) }
                }
                NextPageFoot(selectorID: section.nextPageSelectorID, failed: section.nextPageFailed, onTap: callbacks.tap)
            }
        default:
            RoomBlockView(block: block, callbacks: callbacks)
        }
    }

    private func askButton(_ row: Centraid_Core_V1_RoomRow) -> some View {
        Button { callbacks.tap(row.selectorID) } label: {
            HStack(spacing: 10) {
                CentraidIconView(iconKey: "NewChat", tint: Surface.ink, size: 18).accessibilityHidden(true)
                Text(row.title).kitScaledFont(16, weight: .semibold).foregroundStyle(Surface.ink)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12)
            .frame(minHeight: 48)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(row.selectorID)
    }

    private func threadRow(_ row: Centraid_Core_V1_RoomRow) -> some View {
        Button { callbacks.tap(row.selectorID) } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text(searchHighlighted(row.title, row.titleHighlights))
                    .kitScaledFont(15)
                    .foregroundStyle(Surface.ink)
                    .lineLimit(typeSize.isAccessibilitySize ? 6 : 2)
                if !row.meta.isEmpty {
                    Text(searchHighlighted(row.meta, row.metaHighlights, size: CentraidScale.metaSize))
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .lineLimit(typeSize.isAccessibilitySize ? 6 : 2)
                }
            }
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                .padding(.horizontal, 12)
                .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(row.current ? Surface.fill : Color.clear))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .contextMenu {
            if row.hasMenu { RoomMenuContent(menu: row.menu, onTap: callbacks.tap) }
        }
        .accessibilityAddTraits(row.current ? .isSelected : [])
        .accessibilityIdentifier(row.selectorID)
    }
}

private struct ChatDrawerSearch: View {
    let search: Centraid_Core_V1_RoomSearch
    let callbacks: RoomCallbacks

    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 8) {
            CentraidIconView(iconKey: "Search", tint: Surface.meta, size: BandMetrics.searchGlyph).accessibilityHidden(true)
            RoomSearchInput(search: search, callbacks: callbacks, focused: $focused, clears: false)
            if search.open, !search.closeSelectorID.isEmpty {
                Button {
                    focused = false
                    callbacks.tap(search.closeSelectorID)
                } label: {
                    CentraidIconView(iconKey: "XCircle", tint: Surface.meta, size: 18)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(KitWords.CLOSE_SEARCH)
                .accessibilityIdentifier(search.closeSelectorID)
            }
        }
        .padding(.leading, 14)
        .padding(.trailing, search.open ? 0 : 14)
        .frame(minHeight: 44)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Surface.fill))
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 8)
        .onChange(of: focused) { _, active in
            if active && !search.open { callbacks.tap(search.selectorID) }
        }
    }
}

/// A change to the chats that was refused (ChatsError): a strip under the search field, never a floating pill.
private struct ChatDrawerRefusal: View {
    let sentence: String

    var body: some View {
        HStack(spacing: 8) {
            CentraidIconView(iconKey: "AlertCircle", tint: StateColor.red.text, size: 16).accessibilityHidden(true)
            Text(sentence)
                .kitScaledFont(14)
                .foregroundStyle(Surface.ink)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(Surface.fill, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 2)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("chat-drawer-refusal")
        .onAppear { UIAccessibility.post(notification: .announcement, argument: sentence) }
    }
}
