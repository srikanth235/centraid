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

    private var symbols: [String] {
        value.filter { $0 != "-" }.map(String.init)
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
            MachineTextField(value: value, reformats: true, autofocus: autofocus, onEdit: onEdit)
                .keyboardType(.asciiCapable)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.characters)
                .textContentType(.none)
                .frame(maxWidth: .infinity, minHeight: 56)
                .contentShape(Rectangle())
                .foregroundStyle(Color.clear)
                .tint(Color.clear)
                .opacity(0.011)
                .accessibilityLabel(label)
                .accessibilityIdentifier(identifier)
        }
    }
}
