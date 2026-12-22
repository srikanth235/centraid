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
    var onAct: (() -> Void)? = nil

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var faded = false
    @State private var drag: CGSize = .zero
    @AccessibilityFocusState private var sentenceFocused: Bool
    @AccessibilityFocusState private var verbFocused: Bool

    /// WHEN A DONE-LINE GOES (ruling R4): Rust says which lines are done-lines (`kind`); the line
    /// fades after the token's seconds unless VoiceOver is on it, and starts the wait again when
    /// focus leaves. A refusal, a failure and progress never fade.
    private struct FadeKey: Equatable {
        let sentence: String
        let action: String
        let kind: Centraid_Core_V1_StatusKind
        let seq: UInt64
        let held: Bool
    }

    var body: some View {
        content
            .task(id: FadeKey(
                sentence: status.sentence,
                action: status.actionLabel,
                kind: status.kind,
                seq: status.seq,
                held: sentenceFocused || verbFocused
            )) {
                faded = false
                guard status.kind == .done, !(sentenceFocused || verbFocused) else { return }
                try? await Task.sleep(nanoseconds: UInt64(CentraidGeometry.statusFadeSeconds * 1_000_000_000))
                guard !Task.isCancelled else { return }
                if reduceMotion {
                    faded = true
                } else {
                    withAnimation(.easeOut(duration: 0.25)) { faded = true }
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
        if reduceMotion {
            faded = true
        } else {
            withAnimation(.easeOut(duration: 0.2)) { faded = true }
        }
        drag = .zero
    }

    @ViewBuilder
    private var content: some View {
        if !status.sentence.isEmpty && !faded {
            // AT ACCESSIBILITY SIZES THE VERB DROPS UNDER THE SENTENCE (#1202), and a line taller
            // than a third of the screen scrolls inside its pill, so it never covers the page:
            // it had grown to three lines over a card, with the page unreachable behind it.
            let layout = dynamicTypeSize.isAccessibilitySize
                ? AnyLayout(VStackLayout(alignment: .leading, spacing: 0))
                : AnyLayout(HStackLayout(spacing: 8))
            let line = layout {
                Text(status.sentence)
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.vertical, dynamicTypeSize.isAccessibilitySize ? 8 : 0)
                    .accessibilityFocused($sentenceFocused)
                if !status.actionLabel.isEmpty, let onAct {
                    Button(action: onAct) {
                        Text(status.actionLabel)
                            .kitType(.action)
                            .lineLimit(1)
                            .fixedSize()
                            .foregroundStyle(Theme.adaptive("onAccent"))
                            .padding(.horizontal, 12)
                            .frame(minHeight: 28)
                            .background(Surface.ink, in: KitPillShape())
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
            .modifier(KitStatusPill(acts: !status.actionLabel.isEmpty && onAct != nil, refused: status.refused))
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

/// THE ONE STATUS LINE'S SHAPE (#1284): a capsule sized to its words, centred above the band, on
/// the band's own glass plate. State is a sentence in the capsule, never a toast that overlays and goes.
struct KitStatusPill: ViewModifier {
    var acts = true
    var refused = false

    func body(content: Content) -> some View {
        // THE BOARDS DRAW THE LINE AS A PILL (StatusLine, FirstImports): fully round, so a
        // second line of words rounds with it.
        // A SECOND LINE ROUNDS WITH IT, BUT A THIRD DOES NOT BECOME A CAPSULE (#1202): the radius
        // is bounded, so the words of a tall line keep their room.
        if refused {
            let card = RoundedRectangle(cornerRadius: 12, style: .continuous)
            content
                .padding(.horizontal, 14)
                .padding(.vertical, 6)
                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                .background(Surface.fill, in: card)
                .overlay(card.strokeBorder(Surface.border, lineWidth: 1))
                .padding(.vertical, 4)
        } else {
            let shape = KitPillShape()
            content
                .padding(.leading, 16)
                .padding(.trailing, acts ? 6 : 16)
                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                .bandGround(shape)
                .padding(.vertical, 4)
        }
    }
}
