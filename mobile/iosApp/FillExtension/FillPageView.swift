import SwiftUI

/// A page over another app: its header, its search field where it has one, and its blocks. Every word and
/// key on it is the core's.
struct FillPageView: View {
    @ObservedObject var pages: FillPages
    @Environment(\.isSceneCaptured) private var captured

    var body: some View {
        ZStack {
            Surface.page
            if let shown = pages.shown {
                CaptureProof(content: page(shown.room).id(shown.instance))
            }
            if pages.covered || captured {
                Surface.page
                CentraidIconView(iconKey: "Lock", tint: Surface.meta, size: 44)
                    .accessibilityHidden(true)
            }
        }
        .ignoresSafeArea(.container, edges: .bottom)
        .background(Surface.page.ignoresSafeArea())
        .appAccent(pages.shown?.room.hueKey ?? "")
        .kitRootTint()
    }

    private func page(_ room: Centraid_Core_V1_Room) -> some View {
        VStack(spacing: 0) {
            RoomSheetHeader(
                title: asks(room) == nil ? room.header.title : "", save: header(room), cancelFallback: "",
                onTap: callbacks.tap
            )
            if room.hasSearch {
                FillSearchField(search: room.search, callbacks: callbacks)
            }
            if let confirm = asks(room) {
                RoomConfirmBlock(confirm: confirm, onTap: callbacks.tap)
            } else if case .ready(let ready)? = room.state {
                blocks(ready.blocks)
            } else {
                Spacer(minLength: 0)
            }
        }
        .privacySensitive()
        .overlay(alignment: .bottom) {
            StatusLineView(roomStatus: room.statusLine, onTap: callbacks.tap)
        }
        .environment(\.roomTyping, pages.typing)
    }

    /// A question fills the page and carries its own title.
    private func asks(_ room: Centraid_Core_V1_Room) -> Centraid_Core_V1_RoomConfirm? {
        guard case .ready(let ready)? = room.state, ready.blocks.count == 1,
              case .confirm(let confirm)? = ready.blocks[0].kind else { return nil }
        return confirm
    }

    private func blocks(_ blocks: [Centraid_Core_V1_RoomBlock]) -> some View {
        ScrollView {
            VStack(spacing: 0) {
                ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                    RoomBlockView(block: block, callbacks: callbacks)
                }
            }
            .readableColumn()
            .padding(.bottom, 32)
        }
        .scrollDismissesKeyboard(.interactively)
        .pageFades()
    }

    private func header(_ room: Centraid_Core_V1_Room) -> Centraid_Core_V1_RoomExplicitSave {
        .with {
            $0.cancelLabel = room.header.back.label
            $0.cancelSelectorID = room.header.back.selectorID
        }
    }

    private var callbacks: RoomCallbacks {
        RoomCallbacks(
            tap: { pages.tap($0) },
            send: { pages.tap($0, field: $1, seq: $2) },
            change: { pages.change($0, seq: $1, value: $2) },
            canvas: { _ in },
            photoPaths: nil,
            photoTilePaths: nil,
            videoSource: nil,
            documentFile: nil,
            photoScope: ""
        )
    }
}

private struct FillSearchField: View {
    let search: Centraid_Core_V1_RoomSearch
    let callbacks: RoomCallbacks
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 8) {
            CentraidIconView(iconKey: "Search", tint: Surface.meta, size: 17)
                .accessibilityHidden(true)
            if search.open {
                RoomSearchInput(search: search, callbacks: callbacks, focused: $focused)
                    .onAppear { focused = true }
            } else {
                Button { callbacks.tap(search.selectorID) } label: {
                    Text(search.placeholder)
                        .kitType(.row)
                        .foregroundStyle(Surface.body)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier(search.selectorID)
            }
        }
        .padding(.horizontal, 14)
        .frame(minHeight: CentraidGeometry.targetMinCoarse)
        .background(Surface.fill, in: Capsule())
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 6)
        .padding(.bottom, 12)
    }
}
