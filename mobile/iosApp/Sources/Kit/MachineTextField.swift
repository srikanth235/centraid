import SwiftUI

struct MachineTextField: View {
    let value: String
    var placeholder: String = ""
    /// The machine formats what is typed (a pairing code's hyphen and capitals): its answer replaces the
    /// text even while the field has focus.
    var reformats: Bool = false
    /// Take focus, and the keyboard with it, as soon as the field appears.
    var autofocus: Bool = false
    let onEdit: (String) -> Void

    @State private var typed = ""
    @State private var echoes = TypedText(initial: "")
    @FocusState private var focused: Bool
    @Environment(\.wordsReveal) private var reveal

    var body: some View {
        TextField("", text: $typed.onTyping { if echoes.edited(next: $0) { onEdit($0) } }, prompt: Text(placeholder).foregroundStyle(Surface.meta))
            .focused($focused)
            .onChange(of: focused) { _, now in if now { reveal() } }
            .onAppear {
                echoes = TypedText(initial: value)
                typed = value
                if autofocus { focused = true }
            }
            .onChange(of: value) { _, text in
                if reformats {
                    if let adopted = echoes.answerFormatted(value: text, shown: typed) { typed = adopted }
                    return
                }
                let open = text.isEmpty || !focused
                if let adopted = echoes.answer(value: text, shown: typed, open: open) { typed = adopted }
            }
    }
}
