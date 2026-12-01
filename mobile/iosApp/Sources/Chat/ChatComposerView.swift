import SwiftUI

/// The chat composer (`Chat`, `ChatStreaming`, `ChatDictation` boards): attach, a field that grows
/// with what is typed, dictation, the scope pill, and a send key that is Stop while a reply streams.
/// Every word is Rust's; the shell owns only the draft and the keys.
struct ChatComposerView: View {
    struct Words: Equatable {
        var placeholder = ""
        var scope = ""
        var attach = ""
        var send = ""
        var stop = ""
        var dictate = ""
    }

    @Binding var text: String
    let words: Words
    let enabled: Bool
    let streaming: Bool
    let note: String
    var onSend: () -> Void = {}
    var onStop: (() -> Void)?
    var onAttach: (() -> Void)?
    var onScope: (() -> Void)?
    var onDictate: (() -> Void)?

    @FocusState private var focused: Bool

    private var canSend: Bool {
        enabled && !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .bottom, spacing: 6) {
                if let onAttach {
                    roundKey(icon: "Plus", tint: Surface.ink, fill: Surface.fill, label: words.attach, id: "chat-attach", action: onAttach)
                        .disabled(!enabled)
                }
                TextField(words.placeholder, text: $text, axis: .vertical)
                    .font(.system(size: 16))
                    .foregroundStyle(Surface.ink)
                    .lineLimit(1...6)
                    .focused($focused)
                    .disabled(!enabled)
                    .submitLabel(.send)
                    .onSubmit(send)
                    .padding(.leading, 4)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .accessibilityIdentifier("chat-field")
                if let onDictate, !words.dictate.isEmpty {
                    roundKey(icon: "Mic", tint: Surface.ink, fill: .clear, label: words.dictate, id: "chat-dictate", action: onDictate)
                        .disabled(!enabled || streaming)
                }
                if !words.scope.isEmpty {
                    Button { onScope?() } label: {
                        Text(words.scope)
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(Surface.ink)
                            .padding(.horizontal, 10)
                            .frame(height: 32)
                            .background(Surface.card, in: Capsule())
                            .overlay(Capsule().stroke(Surface.border, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .disabled(onScope == nil)
                    .padding(.bottom, 6)
                    .accessibilityIdentifier("chat-scope")
                }
                if streaming, let onStop {
                    roundKey(icon: "Stop", tint: AppAccent("").onFill, fill: Surface.tile, label: words.stop, id: "chat-stop", action: onStop)
                } else {
                    roundKey(
                        icon: "ArrowUp",
                        tint: canSend ? AppAccent("").onFill : Surface.meta,
                        fill: canSend ? AppAccent("").fill : Surface.border,
                        label: words.send,
                        id: "chat-send",
                        action: send
                    )
                    .disabled(!canSend)
                }
            }
            .padding(6)
            .frame(minHeight: 56)
            .modifier(BandGround(shape: RoundedRectangle(cornerRadius: 28, style: .continuous), solid: CentraidAsset.surfaceCard, interactive: false))
            if !note.isEmpty {
                Text(note)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .padding(.horizontal, 8)
            }
        }
    }

    private func send() {
        guard canSend, !streaming else { return }
        onSend()
    }

    private func roundKey(icon: String, tint: Color, fill: Color, label: String, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Circle()
                .fill(fill)
                .frame(width: 44, height: 44)
                .overlay(CentraidIconView(iconKey: icon, tint: tint, size: 18))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier(id)
    }
}
