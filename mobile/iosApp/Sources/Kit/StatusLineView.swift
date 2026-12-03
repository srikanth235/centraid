import SwiftUI

/// THE ONE STATUS LINE (design/behaviour.md § Status line): one clause, at most one verb
/// ("Undo"). The sentence and the verb are the machine's; what the verb does
/// is the screen's own event when it passes `onAct`, else the kit's one `StatusActed`
/// (`ScreenEvent.status_acted`), which `RustScreenView` states once through
/// `\.statusActed`. A screen that draws the line needs no callback of its own.
struct StatusLineView: View {
    let status: Centraid_Core_V1_StatusLine
    var identifier: String = "status-action"
    var onAct: (() -> Void)? = nil

    @Environment(\.appAccent) private var accent
    @Environment(\.statusActed) private var statusActed
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var faded = false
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
                    .foregroundStyle(status.refused ? StateColor.red.text : Surface.ink)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.vertical, dynamicTypeSize.isAccessibilitySize ? 8 : 0)
                    .accessibilityFocused($sentenceFocused)
                if !status.actionLabel.isEmpty {
                    Button(action: { (onAct ?? statusActed)() }) {
                        Text(status.actionLabel)
                            .kitType(.row)
                            .fontWeight(.semibold)
                            .foregroundStyle(accent.text)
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
            .modifier(KitStatusPill())
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .transition(.opacity)
        }
    }
}

/// THE KIT'S ONE `StatusActed` SEND, stated once per screen by `RustScreenView` and read by
/// every status line that has no event of its own. Outside a Rust screen it does nothing.
private struct StatusActedKey: EnvironmentKey {
    static var defaultValue: () -> Void { {} }
}

extension EnvironmentValues {
    var statusActed: () -> Void {
        get { self[StatusActedKey.self] }
        set { self[StatusActedKey.self] = newValue }
    }
}

/// THE ONE STATUS LINE'S SHAPE (#1173): a single pill on the card colour with a hairline edge,
/// docked above the band. It casts no shadow: only floating glass does. State is a sentence in
/// the pill, never a toast that overlays and goes.
struct KitStatusPill: ViewModifier {
    func body(content: Content) -> some View {
        // THE BOARDS DRAW THE LINE AS A PILL (StatusLine, FirstImports): fully round, so a
        // second line of words rounds with it.
        // A SECOND LINE ROUNDS WITH IT, BUT A THIRD DOES NOT BECOME A CAPSULE (#1202): the radius
        // is bounded, so the words of a tall line keep their room.
        let shape = KitPillShape()
        content
            .padding(.leading, 16)
            .padding(.trailing, 6)
            .frame(minHeight: CentraidGeometry.targetMinCoarse)
            .background(Surface.card, in: shape)
            .overlay(shape.strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline))
            .padding(.vertical, 4)
    }
}

/// THE STATUS LINE WITH WORK IN IT (#1047): the one line, plus a determinate
/// bar while bytes move (`permille`, nil for none — never a spinner), at most
/// one inline text action, and a CLOSE KEY — an icon control whose words are
/// its accessibility label — when the line may be put away. It never clears
/// itself; the machine's state says when it is gone.
struct ProgressStatusLine: View {
    let sentence: String
    var permille: UInt32? = nil
    var refused: Bool = false
    var actionLabel: String = ""
    var onAct: () -> Void = {}
    var closeLabel: String = ""
    var onClose: () -> Void = {}
    var identifier: String = "status"
    /// A mark before the sentence (FirstImports draws a green check once the work is done).
    var leadingIcon: String = ""
    var leadingTint: Color = StateColor.green.text

    @Environment(\.appAccent) private var accent
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        if !sentence.isEmpty {
            // AT ACCESSIBILITY SIZES THE VERB DROPS UNDER THE SENTENCE, and a line taller than 220
            // scrolls inside its pill (#1202): the import's three-line "No open reminders to import"
            // covered the card under the tiles and the page behind it could not be scrolled.
            let stacked = dynamicTypeSize.isAccessibilitySize
            let content = VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 10) {
                    if !leadingIcon.isEmpty {
                        CentraidIconView(iconKey: leadingIcon, tint: leadingTint, size: 18)
                            .accessibilityHidden(true)
                    }
                    Text(sentence)
                        .kitType(.row)
                        .foregroundStyle(refused ? StateColor.red.text : Surface.ink)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.vertical, stacked ? 8 : 0)
                        .accessibilityIdentifier("\(identifier)-sentence")
                    if !actionLabel.isEmpty, !stacked {
                        Button(action: onAct) {
                            Text(actionLabel)
                                .kitType(.row)
                                .fontWeight(.semibold)
                                .foregroundStyle(accent.text)
                                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("\(identifier)-action")
                    }
                    if !closeLabel.isEmpty {
                        Button(action: onClose) {
                            CentraidIconView(iconKey: "X", tint: Surface.meta, size: 12)
                                .frame(width: 36, height: 36)
                                .background(Circle().fill(Surface.fill))
                                .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(closeLabel)
                        .accessibilityIdentifier("\(identifier)-close")
                    }
                }
                if let permille {
                    GeometryReader { proxy in
                        ZStack(alignment: .leading) {
                            Capsule().fill(Surface.fill)
                            Capsule()
                                .fill(accent.fill)
                                .frame(width: proxy.size.width * CGFloat(min(permille, 1000)) / 1000)
                        }
                    }
                    .frame(height: 3)
                    .accessibilityHidden(true)
                }
                if !actionLabel.isEmpty, stacked {
                    Button(action: onAct) {
                        Text(actionLabel)
                            .kitType(.row)
                            .fontWeight(.semibold)
                            .foregroundStyle(accent.text)
                            .frame(minHeight: CentraidGeometry.targetMinCoarse)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("\(identifier)-action")
                }
            }
            Group {
                if stacked {
                    ViewThatFits(in: .vertical) {
                        content
                        ScrollView { content }
                    }
                    .frame(maxHeight: 150)
                } else {
                    content
                }
            }
            .modifier(KitStatusPill())
            .padding(.horizontal, CentraidGeometry.pageMargin)
        }
    }
}
