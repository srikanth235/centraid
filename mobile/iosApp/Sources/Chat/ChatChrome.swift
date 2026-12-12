import SwiftUI

/// THE CHAT HEADER: the list of chats at the leading edge, the title (with its menu on a saved chat) and
/// the trailing keys, on the same glass keys as every other room's bar.
struct ChatHeaderItems: ToolbarContent {
    let header: Centraid_Core_V1_RoomHeader
    let onTap: (String) -> Void
    var hidden = false

    var body: some ToolbarContent {
        ToolbarItem(placement: .topBarLeading) {
            if let leading = header.keys.first(where: { $0.role == .leading }) {
                RoomHeaderKeyView(key: leading, onTap: onTap)
                    .padding(.horizontal, -4)
                    .accessibilityHidden(hidden)
            }
        }
        ToolbarItem(placement: .principal) {
            ChatTitle(title: header.title, menu: header.hasTitleMenu ? header.titleMenu : nil, onTap: onTap)
                .accessibilityHidden(hidden)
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
    @ObservedObject var store: RoomStore
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        GeometryReader { geometry in
            ZStack(alignment: .leading) {
                if let shown = store.drawer {
                    Color.black.opacity(0.32)
                        .ignoresSafeArea()
                        .contentShape(Rectangle())
                        .onTapGesture { store.dismissDrawer() }
                        .accessibilityHidden(true)
                        .transition(.opacity)
                    RoomView(shown: shown, store: store)
                        .id(shown.instance)
                        .frame(width: min(320, geometry.size.width * 0.85))
                        .frame(maxHeight: .infinity)
                        .background(Surface.page.shadow(color: .black.opacity(0.18), radius: 14, x: 4).ignoresSafeArea())
                        .simultaneousGesture(
                            DragGesture(minimumDistance: 24).onEnded { drag in
                                if drag.translation.width < -60, abs(drag.translation.height) < 80 { store.dismissDrawer() }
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

/// What a drawer room draws: the search field, then New chat, the sections of chats and the foot. While a
/// search shows results, or the room is not ready, `fallback` draws the room's own body instead.
struct ChatDrawerPanel<Fallback: View>: View {
    let room: Centraid_Core_V1_Room
    let callbacks: RoomCallbacks
    let searching: Bool
    @ViewBuilder let fallback: () -> Fallback

    @AccessibilityFocusState private var focused: Bool

    private var blocks: [Centraid_Core_V1_RoomBlock]? {
        if case .ready(let ready)? = room.state, !searching { return ready.blocks }
        return nil
    }

    var body: some View {
        VStack(spacing: 0) {
            if room.hasSearch {
                ChatDrawerSearch(search: room.search, callbacks: callbacks)
                    .accessibilityFocused($focused)
            }
            if let blocks {
                ChatDrawerBlocks(blocks: blocks, callbacks: callbacks)
            } else {
                fallback()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Surface.page.ignoresSafeArea())
        .onAppear {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { focused = true }
        }
    }
}

private struct ChatDrawerBlocks: View {
    let blocks: [Centraid_Core_V1_RoomBlock]
    let callbacks: RoomCallbacks
    @Environment(\.dynamicTypeSize) private var typeSize

    private var firstSection: Int? {
        blocks.firstIndex { if case .section? = $0.kind { true } else { false } }
    }

    private func isFoot(_ index: Int) -> Bool {
        guard case .actions? = blocks[index].kind, let first = firstSection else { return false }
        return index > first
    }

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(blocks.enumerated()), id: \.offset) { index, block in
                        if !isFoot(index) { blockView(block) }
                    }
                }
                .padding(.horizontal, 16)
                .padding(.bottom, 12)
            }
            .scrollDismissesKeyboard(.interactively)
            ForEach(Array(blocks.enumerated()), id: \.offset) { index, block in
                if isFoot(index), case .actions(let actions)? = block.kind {
                    ForEach(actions.actions, id: \.selectorID) { action in
                        Button { callbacks.tap(action.selectorID) } label: {
                            HStack(spacing: 10) {
                                CentraidIconView(iconKey: "Sliders", tint: Surface.meta, size: 18).accessibilityHidden(true)
                                Text(action.label).kitScaledFont(15).foregroundStyle(Surface.meta)
                                Spacer(minLength: 0)
                            }
                            .padding(.horizontal, 16)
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
                        CentraidIconView(iconKey: action.icon, tint: Surface.ink, size: 18).accessibilityHidden(true)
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
                Text(section.heading)
                    .kitScaledFont(12, weight: .semibold)
                    .foregroundStyle(Surface.meta)
                    .padding(.horizontal, 12)
                    .padding(.top, 14)
                    .padding(.bottom, 4)
                    .accessibilityAddTraits(.isHeader)
                ForEach(Array(section.blocks.enumerated()), id: \.offset) { index, inner in
                    if case .row(let row)? = inner.kind {
                        threadRow(row)
                            .onAppear {
                                if index == section.blocks.count - 1, !section.nextPageSelectorID.isEmpty {
                                    callbacks.tap(section.nextPageSelectorID)
                                }
                            }
                    }
                }
            }
        default:
            RoomBlockView(block: block, callbacks: callbacks)
        }
    }

    private func threadRow(_ row: Centraid_Core_V1_RoomRow) -> some View {
        Button { callbacks.tap(row.selectorID) } label: {
            Text(row.title)
                .kitScaledFont(15)
                .foregroundStyle(Surface.ink)
                .lineLimit(typeSize.isAccessibilitySize ? 6 : 2)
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

    @State private var typed = ""
    @State private var sync = RoomTextSync()

    var body: some View {
        HStack(spacing: 8) {
            CentraidIconView(iconKey: "Search", tint: Surface.meta, size: BandMetrics.searchGlyph).accessibilityHidden(true)
            TextField(search.placeholder.isEmpty ? KitWords.SEARCH : search.placeholder, text: $typed)
                .kitType(.row)
                .foregroundStyle(Surface.ink)
                .submitLabel(.search)
                .accessibilityIdentifier(search.selectorID)
            if !typed.isEmpty {
                Button {
                    typed = ""
                    if !search.closeSelectorID.isEmpty { callbacks.tap(search.closeSelectorID) }
                } label: {
                    CentraidIconView(iconKey: "XCircle", tint: Surface.meta, size: 18)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(KitWords.CLOSE_SEARCH)
            }
        }
        .padding(.leading, 14)
        .padding(.trailing, typed.isEmpty ? 14 : 0)
        .frame(minHeight: 44)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Surface.fill))
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 8)
        .onAppear { typed = search.term }
        .onChange(of: typed) { _, next in
            guard next != search.term else { return }
            callbacks.change(search.selectorID, sync.nextSeq(), .text(next))
        }
        .onChange(of: search.term) { _, remote in
            if sync.shouldAdopt(remoteValue: remote, acceptedSeq: search.acceptedSeq, localText: typed) { typed = remote }
        }
    }
}
