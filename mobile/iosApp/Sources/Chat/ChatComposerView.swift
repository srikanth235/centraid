import SwiftUI

/// The chat composer (`Chat`, `ChatStreaming`, `ChatDictation` boards): attach, a field that grows
/// with what is typed, dictation, and a send key that is Stop while a reply streams.
/// Every word is Rust's; the shell owns only the draft and the keys.
struct ChatComposerView: View {
    struct Words: Equatable {
        var placeholder = ""
        var attach = ""
        var send = ""
        var stop = ""
        var dictate = ""
    }

    @Binding var text: String
    let words: Words
    let enabled: Bool
    var hasAttachment = false
    let streaming: Bool
    let note: String
    var onSend: () -> Void = {}
    var onStop: (() -> Void)?
    var onAttach: (() -> Void)?
    var onDictate: (() -> Void)?

    @FocusState private var focused: Bool

    private var canSend: Bool {
        enabled && (hasAttachment || !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .bottom, spacing: 6) {
                if let onAttach {
                    roundKey(icon: "Plus", tint: Surface.ink, fill: Surface.fill, label: words.attach, id: "chat-attach", action: onAttach)
                        .disabled(!enabled)
                }
                ZStack(alignment: .topLeading) {
                    // A TextField's own prompt stays on one line and is cut at the largest text; the
                    // same words drawn here wrap and give the field their height (the field keeps the
                    // label for VoiceOver).
                    if text.isEmpty {
                        Text(words.placeholder)
                            .kitScaledFont(16)
                            .foregroundStyle(Surface.meta)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.vertical, 12)
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                    }
                    TextField("", text: $text, axis: .vertical)
                        .accessibilityLabel(words.placeholder)
                        .kitScaledFont(16)
                        .foregroundStyle(Surface.ink)
                        .lineLimit(1...6)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.vertical, 12)
                        .focused($focused)
                        .disabled(!enabled)
                        .submitLabel(.send)
                        .onSubmit(send)
                        .accessibilityIdentifier("chat-field")
                }
                .padding(.leading, 4)
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                if let onDictate, !words.dictate.isEmpty {
                    roundKey(icon: "Mic", tint: Surface.ink, fill: .clear, label: words.dictate, id: "chat-dictate", action: onDictate)
                        .disabled(!enabled)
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
