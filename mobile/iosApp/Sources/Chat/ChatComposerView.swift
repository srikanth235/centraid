import SwiftUI

/// The chat composer (`Chat`, `ChatDictation` boards): a plus, a field that grows to six lines and one
/// round key at the trailing end: dictate while the draft is empty, send once it holds words, stop while
/// an answer streams. Dictating swaps the whole pill for cancel, a waveform, the time and accept.
/// Every word is Rust's; the shell owns only the draft and the keys.
struct ChatComposerView: View {
    struct Words: Equatable {
        var placeholder = ""
        var attach = ""
        var voice = ""
        var send = ""
        var stop = ""
        var dictate = ""
        var cancelDictation = ""
        var acceptDictation = ""
    }

    @Binding var text: String
    let words: Words
    let enabled: Bool
    var hasAttachment = false
    let streaming: Bool
    var plus: [ChatPlusItem] = []
    var dictation: ChatDictation?
    var onSend: () -> Void = {}
    var onStop: () -> Void = {}
    var onPhoto: () -> Void = {}
    var onVoice: () -> Void = {}
    var onDictate: (() -> Void)?
    var onCancelDictation: () -> Void = {}
    var onAcceptDictation: () -> Void = {}

    @FocusState private var focused: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var draftIsEmpty: Bool { text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    private var key: ChatSendKey {
        ChatSendKey.of(streaming: streaming, draftIsEmpty: draftIsEmpty, hasAttachment: hasAttachment, enabled: enabled)
    }

    var body: some View {
        Group {
            if let dictation, dictation.listening {
                dictating(dictation)
            } else {
                composing
            }
        }
        .padding(6)
        .frame(minHeight: 52)
        .modifier(BandGround(shape: RoundedRectangle(cornerRadius: 26, style: .continuous), solid: CentraidAsset.surfaceCard, interactive: false))
        .opacity(enabled ? 1 : 0.5)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.15), value: dictation?.listening)
    }

    private var composing: some View {
        HStack(alignment: .bottom, spacing: 6) {
            plusKey
            ZStack(alignment: .topLeading) {
                if text.isEmpty {
                    Text(words.placeholder)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .kitScaledFont(16)
                        .foregroundStyle(Surface.meta)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.vertical, 9)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                }
                TextField("", text: $text, axis: .vertical)
                    .accessibilityLabel(words.placeholder)
                    .kitScaledFont(16)
                    .foregroundStyle(Surface.ink)
                    .lineLimit(1...6)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.vertical, 9)
                    .focused($focused)
                    .disabled(!enabled)
                    .submitLabel(.send)
                    .onSubmit(send)
                    .accessibilityIdentifier("chat-field")
            }
            .padding(.leading, 4)
            .frame(maxWidth: .infinity, minHeight: 40, alignment: .leading)
            trailingKey
        }
    }

    @ViewBuilder
    private var plusKey: some View {
        let glyph = CentraidIconView(iconKey: "Plus", tint: Surface.ink, size: 22, strokeWidth: 1.8)
            .frame(width: 40, height: 40)
            .contentShape(Circle())
        switch plus.count {
        case 0:
            glyph.opacity(0.5).accessibilityLabel(words.attach).accessibilityHidden(words.attach.isEmpty)
        case 1:
            Button(action: plus[0] == .photo ? onPhoto : onVoice) { glyph }
                .buttonStyle(.plain)
                .disabled(!enabled)
                .accessibilityLabel(plus[0] == .photo ? words.attach : words.voice)
                .accessibilityIdentifier(plus[0] == .photo ? "chat-attach" : "chat-voice")
        default:
            Menu {
                ForEach(plus, id: \.self) { item in
                    Button(action: item == .photo ? onPhoto : onVoice) {
                        Label {
                            Text(item == .photo ? words.attach : words.voice)
                        } icon: {
                            if let image = RoomMenuContent.menuIcon(item == .photo ? "Image" : "Mic") { Image(uiImage: image) }
                        }
                    }
                    .accessibilityIdentifier(item == .photo ? "chat-attach" : "chat-voice")
                }
            } label: {
                glyph
            }
            .disabled(!enabled)
            .accessibilityLabel(words.attach)
            .accessibilityIdentifier("chat-plus")
        }
    }

    @ViewBuilder
    private var trailingKey: some View {
        if onDictate != nil {
            round(icon: "Mic", tint: Surface.ink, fill: .clear, label: words.dictate, id: "chat-dictate", size: 22, stroke: 1.8) { onDictate?() }
                .disabled(!enabled)
        }
        switch key {
        case .faint:
            round(icon: "ArrowUp", tint: Surface.meta, fill: Surface.fill, label: words.send, id: "chat-send", action: {})
                .disabled(true)
        case .ready:
            round(icon: "ArrowUp", tint: AppAccent("").onFill, fill: AppAccent("").fill, label: words.send, id: "chat-send", action: send)
        case .stop:
            ZStack {
                Circle().fill(AppAccent("").fill)
                RoundedRectangle(cornerRadius: 3, style: .continuous).fill(AppAccent("").onFill).frame(width: 12, height: 12)
            }
            .frame(width: 40, height: 40)
            .contentShape(Circle())
            .onTapGesture(perform: onStop)
            .accessibilityElement()
            .accessibilityLabel(words.stop)
            .accessibilityAddTraits(.isButton)
            .accessibilityIdentifier("chat-stop")
        }
    }

    private func dictating(_ dictation: ChatDictation) -> some View {
        HStack(spacing: 6) {
            round(icon: "X", tint: Surface.ink, fill: Surface.fill, label: words.cancelDictation, id: "chat-dictate-cancel", action: onCancelDictation)
            ChatWaveform(level: dictation.level)
                .frame(maxWidth: .infinity)
            ChatElapsed(since: dictation.startedAt)
            round(icon: "Check", tint: AppAccent("").onFill, fill: AppAccent("").fill, label: words.acceptDictation, id: "chat-dictate-accept", action: onAcceptDictation)
        }
    }

    private func send() {
        guard key == .ready else { return }
        onSend()
    }

    private func round(icon: String, tint: Color, fill: Color, label: String, id: String, size: CGFloat = 18, stroke: CGFloat = 2, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            CentraidIconView(iconKey: icon, tint: tint, size: size, strokeWidth: stroke)
                .frame(width: 40, height: 40)
                .background(fill, in: Circle())
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier(id)
    }
}

private struct ChatWaveform: View {
    let level: Float
    private static let shape: [CGFloat] = [0.3, 0.55, 0.85, 0.4, 0.7, 1, 0.5, 0.35, 0.65, 0.45, 0.9, 0.5, 0.3, 0.6, 0.8, 0.4, 0.55, 0.25, 0.7, 0.45, 0.35, 0.6]
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        HStack(spacing: 3) {
            ForEach(Array(Self.shape.enumerated()), id: \.offset) { _, height in
                Capsule()
                    .fill(Surface.ink)
                    .frame(width: 2.5, height: max(4, 26 * height * CGFloat(max(0.2, level))))
            }
        }
        .frame(height: 28)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.1), value: level)
        .accessibilityHidden(true)
    }
}

private struct ChatElapsed: View {
    let since: Date?

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            let seconds = max(0, Int(context.date.timeIntervalSince(since ?? context.date)))
            Text(String(format: "%d:%02d", seconds / 60, seconds % 60))
                .kitScaledFont(15)
                .monospacedDigit()
                .foregroundStyle(Surface.meta)
        }
        .accessibilityHidden(true)
    }
}
