import SwiftUI

enum StatusLineDismiss {
    static let pull: CGFloat = 28

    /// Any status line goes on a swipe down or sideways; an upward drag or a nudge does not.
    static func dismisses(_ translation: CGSize) -> Bool {
        translation.height >= pull || abs(translation.width) >= pull * 2
    }

    static func distance(_ translation: CGSize) -> CGFloat {
        max(max(translation.height, 0), abs(translation.width) / 2)
    }
}

struct StatusLineView: View {
    let status: Centraid_Core_V1_StatusLine
    var identifier: String = "status-action"
    var onDismiss: (() -> Void)? = nil
    var onAct: (() -> Void)? = nil

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var gone: Message?
    @State private var drag: CGSize = .zero
    @AccessibilityFocusState private var sentenceFocused: Bool
    @AccessibilityFocusState private var verbFocused: Bool

    /// WHEN A DONE-LINE GOES (ruling R4): Rust says which lines are done-lines (`kind`); the line
    /// fades after the token's seconds unless VoiceOver is on it, and starts the wait again when
    /// focus leaves. A refusal, a failure and progress never fade.
    private struct FadeKey: Equatable {
        let message: Message
        let held: Bool
    }

    private struct Message: Equatable {
        let sentence: String
        let action: String
        let kind: Centraid_Core_V1_StatusKind
        let seq: UInt64
    }

    private var message: Message {
        Message(sentence: status.sentence, action: status.actionLabel, kind: status.kind, seq: status.seq)
    }

    var body: some View {
        content
            .onChange(of: message) { gone = nil }
            .task(id: FadeKey(message: message, held: sentenceFocused || verbFocused)) {
                guard status.kind == .done, gone != message, !(sentenceFocused || verbFocused) else { return }
                try? await Task.sleep(nanoseconds: UInt64(CentraidGeometry.statusFadeSeconds * 1_000_000_000))
                guard !Task.isCancelled else { return }
                if reduceMotion {
                    gone = message
                } else {
                    withAnimation(.easeOut(duration: 0.25)) { gone = message }
                }
            }
    }

    private var swipe: some Gesture {
        DragGesture(minimumDistance: 12)
            .onChanged { value in drag = value.translation }
            .onEnded { value in
                if StatusLineDismiss.dismisses(value.translation) {
                    dismiss()
                } else {
                    withAnimation(.easeOut(duration: 0.2)) { drag = .zero }
                }
            }
    }

    private func dismiss() {
        onDismiss?()
        if reduceMotion {
            gone = message
        } else {
            withAnimation(.easeOut(duration: 0.2)) { gone = message }
        }
        drag = .zero
    }

    @ViewBuilder
    private var content: some View {
        if !status.sentence.isEmpty && gone != message {
            // AT ACCESSIBILITY SIZES THE VERB DROPS UNDER THE SENTENCE (#1202), and a line taller
            // than a third of the screen scrolls inside its pill, so it never covers the page:
            // it had grown to three lines over a card, with the page unreachable behind it.
            let stacked = StatusLineVerb.standsBelow(status.actionLabel, largest: dynamicTypeSize.isAccessibilitySize)
            let layout = stacked
                ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0))
                : AnyLayout(HStackLayout(spacing: 12))
            let line = layout {
                Text(status.sentence)
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.vertical, dynamicTypeSize.isAccessibilitySize ? 8 : 10)
                    .accessibilityFocused($sentenceFocused)
                if !status.actionLabel.isEmpty, let onAct {
                    Button(action: onAct) {
                        Text(status.actionLabel)
                            .kitType(.action)
                            .lineLimit(stacked ? nil : 1)
                            .fixedSize(horizontal: !stacked, vertical: true)
                            .multilineTextAlignment(.leading)
                            .foregroundStyle(Theme.adaptive("onAccent"))
                            .padding(.horizontal, 14)
                            .padding(.vertical, stacked ? 4 : 0)
                            .frame(minHeight: 32)
                            .background(Surface.ink, in: KitPillShape())
                            .padding(.vertical, stacked ? 8 : 0)
                            .frame(minHeight: CentraidGeometry.targetMinCoarse)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier(identifier)
                    .accessibilityFocused($verbFocused)
                }
            }
            // NO IDENTIFIER ON THE CONTAINER: one set here replaces the verb's.
            Group {
                if dynamicTypeSize.isAccessibilitySize {
                    ViewThatFits(in: .vertical) {
                        line
                        ScrollView { line }.frame(maxHeight: 220)
                    }
                } else {
                    line
                }
            }
            .modifier(KitStatusPill(acts: !stacked && !status.actionLabel.isEmpty && onAct != nil, refused: status.refused))
            .offset(drag)
            .opacity(1 - min(0.6, StatusLineDismiss.distance(drag) / 120))
            .frame(maxWidth: .infinity)
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .transition(.opacity)
            .gesture(swipe)
            .accessibilityAction(named: Text(KitWords.DISMISS)) { dismiss() }
        }
    }
}

private extension Centraid_Core_V1_RoomStatusLine {
    var kitStatus: Centraid_Core_V1_StatusLine {
        .with {
            $0.sentence = sentence
            $0.actionLabel = actionLabel
            $0.refused = refused
            $0.kind = kind
            $0.seq = seq
        }
    }
}

extension StatusLineView {
    init(roomStatus: Centraid_Core_V1_RoomStatusLine, onTap: @escaping (String) -> Void) {
        let selector = roomStatus.actionSelectorID
        self.init(
            status: roomStatus.kitStatus,
            identifier: selector.isEmpty ? "status-action" : selector,
            onAct: selector.isEmpty ? nil : { onTap(selector) }
        )
    }

    init(notice: Centraid_Core_V1_RoomStatusLine, onDismiss: @escaping () -> Void) {
        self.init(status: notice.kitStatus, identifier: "status-dismiss", onDismiss: onDismiss, onAct: onDismiss)
    }
}

enum StatusLineVerb {
    /// A key of a few words has no room beside the sentence.
    static func standsBelow(_ label: String, largest: Bool) -> Bool { largest || label.count > 14 }
}

/// A solid capsule sized to its words, or a card for a refusal, over the page and above its bar.
struct KitStatusPill: ViewModifier {
    var acts = true
    var refused = false

    @Environment(\.colorScheme) private var scheme

    func body(content: Content) -> some View {
        content
            .padding(.leading, 16)
            .padding(.trailing, acts ? 6 : 16)
            .frame(minHeight: CentraidGeometry.targetMinCoarse)
            .background(Surface.card, in: shape)
            .overlay(shape.strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline))
            .shadow(color: .black.opacity(scheme == .dark ? 0.5 : 0.12), radius: 12, y: 6)
            .padding(.bottom, 8)
    }

    private var shape: KitPillShape { KitPillShape(limit: refused ? 12 : KitPillShape.standard) }
}
