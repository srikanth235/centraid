import SwiftUI

/// THE CODE, THE HERO OF THE PAGE: `slots` cells in two groups with a dash between, drawn over one
/// invisible field that holds the keystrokes. Rust formats what is typed and what is pasted.
struct PairCodeField: View {
    let value: String
    let slots: Int
    let label: String
    var autofocus = true
    var identifier = "pair-payload"
    let onEdit: (String) -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.wordsReveal) private var reveal
    @State private var typed = ""
    @State private var echoes = TypedText(initial: "")
    @FocusState private var focused: Bool

    private var symbols: [String] {
        value.filter { $0 != "-" }.map(String.init)
    }

    private func answer() {
        if let adopted = echoes.answerCode(value: value, shown: typed, slots: slots) { typed = adopted }
    }

    private func cell(_ index: Int) -> some View {
        let next = index == min(symbols.count, slots - 1)
        return Text(index < symbols.count ? symbols[index] : "")
            .centraidType("pairCode")
            .foregroundStyle(Surface.ink)
            .frame(maxWidth: .infinity, minHeight: 56)
            .background(RoundedRectangle(cornerRadius: Theme.radius("md", scheme)).fill(Surface.card))
            .overlay(
                RoundedRectangle(cornerRadius: Theme.radius("md", scheme))
                    .strokeBorder(next ? Surface.ink : Surface.border, lineWidth: next ? 2 : CentraidGeometry.hairline)
            )
    }

    var body: some View {
        ZStack {
            HStack(spacing: 6) {
                ForEach(0 ..< slots, id: \.self) { index in
                    if index > 0, index % 4 == 0 {
                        Text("\u{2013}")
                            .centraidType("pairCode")
                            .foregroundStyle(Surface.meta)
                    }
                    cell(index)
                }
            }
            .accessibilityHidden(true)
            TextField("", text: $typed.onTyping { if echoes.edited(next: $0) { onEdit($0) } })
                .focused($focused)
                .onChange(of: focused) { _, now in if now { reveal() } }
                .onAppear {
                    echoes = TypedText(initial: value)
                    typed = value
                    if autofocus { focused = true }
                }
                .onChange(of: value) { answer() }
                .onChange(of: typed) { answer() }
                .keyboardType(.asciiCapable)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.characters)
                .textContentType(.none)
                .frame(maxWidth: .infinity, minHeight: 56)
                .contentShape(Rectangle())
                .simultaneousGesture(TapGesture().onEnded { focused = true })
                .foregroundStyle(Color.clear)
                .tint(Color.clear)
                .accessibilityLabel(label)
                .accessibilityValue(value)
                .accessibilityIdentifier(identifier)
        }
    }
}
