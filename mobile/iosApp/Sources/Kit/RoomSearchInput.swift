import SwiftUI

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
