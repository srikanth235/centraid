import SwiftUI

/// The blocks a page over another app is made of (`crates/screens/src/room/fill.rs`). The app's own switch
/// draws every room there is; this one keeps their code and its memory out of the extension.
struct RoomBlockView: View {
    let block: Centraid_Core_V1_RoomBlock
    let callbacks: RoomCallbacks

    var body: some View {
        switch block.kind {
        case .wall(let wall)?:
            RoomWallBlock(wall: wall, onTap: callbacks.tap)
        case .section(let section)?:
            RoomSectionBlock(section: section, callbacks: callbacks)
        case .row(let row)?:
            RoomRowBlock(row: row, onTap: callbacks.tap)
        case .facts(let facts)?:
            RoomFactsBlock(facts: facts, onTap: callbacks.tap, onChange: callbacks.change)
        case .prose(let prose)?:
            RoomProseBlock(prose: prose, onTap: callbacks.tap, onCanvas: callbacks.canvas)
        case .actions(let actions)?:
            RoomActionsBlock(pills: actions, onTap: callbacks.tap)
        case .empty(let empty)?:
            RoomEmptyBlock(empty: empty, onTap: callbacks.tap)
        case .confirm(let confirm)?:
            RoomConfirmBlock(confirm: confirm, onTap: callbacks.tap)
        default:
            EmptyView()
        }
    }
}
