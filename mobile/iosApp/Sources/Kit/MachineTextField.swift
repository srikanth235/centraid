import SwiftUI

struct MachineTextEditor: View {
    /// The machine's text.
    let value: String
    var minHeight: CGFloat = 96
    var maxHeight: CGFloat = 180
    /// What the empty field asks for, drawn in the meta ink and read by nothing.
    var placeholder: String = ""
    let onEdit: (String) -> Void

    @State private var typed = ""
    @State private var echoes = TypedText(initial: "")
    @FocusState private var focused: Bool
    @Environment(\.wordsReveal) private var reveal

    var body: some View {
        TextEditor(text: $typed)
            .focused($focused)
            .onChange(of: focused) { _, now in if now { reveal() } }
            .scrollContentBackground(.hidden)
            .overlay(alignment: .topLeading) {
                if typed.isEmpty, !placeholder.isEmpty {
                    Text(placeholder)
                        .foregroundStyle(Surface.meta)
                        .padding(.horizontal, 5)
                        .padding(.vertical, 8)
                        .allowsHitTesting(false)
                }
            }
            .frame(minHeight: minHeight, maxHeight: maxHeight)
            .onAppear {
                echoes = TypedText(initial: value)
                typed = value
            }
            .onChange(of: typed) { _, text in
                if echoes.edited(next: text) { onEdit(text) }
            }
            .onChange(of: value) { _, text in
                let open = text.isEmpty || !focused
                if let adopted = echoes.answer(value: text, shown: typed, open: open) { typed = adopted }
            }
    }
}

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
        TextField("", text: $typed, prompt: Text(placeholder).foregroundStyle(Surface.meta))
            .focused($focused)
            .onChange(of: focused) { _, now in if now { reveal() } }
            .onAppear {
                echoes = TypedText(initial: value)
                typed = value
                if autofocus { focused = true }
            }
            .onChange(of: typed) { _, text in
                if echoes.edited(next: text) { onEdit(text) }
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
