import SwiftUI

// PAIR WITH A GATEWAY, DRAWN (#1135) — `pair.laptop` as a Rust screen.
//
// **THIS VIEW DECIDES NOTHING.** The phase, every sentence, whether the primary
// is enabled and the safety number to compare arrive in the state. What is the
// view's is what only a platform can do: the code field's keystrokes. Scan is
// an intent Rust turns into the `ScanCode` effect (`PairScan.swift`); the code
// it reads comes back to Rust, which pairs at once. The code is spent on first
// use and expires, so the screen is not shielded and pasting is allowed.

/// The pairing screen's events, built once.
enum PairLaptopEvents {
    static func make(_ build: (inout Centraid_Core_V1_PairLaptopEvent) -> Void) -> Centraid_Core_V1_PairLaptopEvent {
        var event = Centraid_Core_V1_PairLaptopEvent()
        build(&event)
        return event
    }
}

/// `Centraid_Core_V1_PairLaptopState`: scan first, the code field once asked for, a spinner while PAIRING, the safety number to
/// compare once PAIRED, and the door to the words while NEEDS_WORDS.
struct PairLaptopPageView: View {
    let state: Centraid_Core_V1_PairLaptopState
    let send: (Centraid_Core_V1_PairLaptopEvent) -> Void
    let onDone: () -> Void

    @Environment(\.colorScheme) private var scheme
    /// The safety number's groups in rows of the given width; every group on one line, whole.
    private func groupRows(_ rows: [[String]]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                HStack(spacing: 16) {
                    ForEach(Array(row.enumerated()), id: \.offset) { _, group in
                        Text(group)
                            .centraidType("title")
                            .monospacedDigit()
                            .foregroundStyle(Theme.color("text", scheme))
                            .fixedSize(horizontal: true, vertical: false)
                    }
                }
            }
        }
    }

    var body: some View {
        // Cancel from Backup can finish the screen while the setup guide is still visible.
        content.onChange(of: state.finished, initial: true) { _, done in if done { onDone() } }
    }

    @ViewBuilder
    private var content: some View {
        if state.hasGuide {
            VStack(spacing: 0) {
                HStack {
                    Spacer()
                    KitLink(label: state.secondaryLabel, tint: AppAccent.shell.text, identifier: "pair-guide-close") {
                        send(PairLaptopEvents.make { $0.secondary = .init() })
                    }
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)
                SetupGuideView(guide: state.guide) { send(PairLaptopEvents.make { $0.primary = .init() }) }
            }
            .background(Surface.page.ignoresSafeArea())
        } else {
            pairing
        }
    }

    private var pairing: some View {
        // THE LOOK (PairDevice, PairDevicePaired): the words pages' frame, a round X to leave, a left-aligned
        // head, the command, the code as the hero field, and the answers pinned at the foot, the ink over a quiet scan link.
        WordsFrame(
            closeLabel: state.secondaryLabel,
            closeIdentifier: "pair-secondary",
            onClose: { send(PairLaptopEvents.make { $0.secondary = .init() }) },
            identifier: "pair-laptop",
            closeSpoken: state.progress.isEmpty,
            dismissesKeyboard: true
        ) {
            VStack(alignment: .leading, spacing: 12) {
                if state.hasJoined {
                    PairJoinedGraphic(joined: state.joined, device: state.joinedDevice)
                } else {
                    CentraidIconView(
                        iconKey: state.safetyGroups.isEmpty ? "Monitor" : "Check",
                        tint: AppAccent.shell.text,
                        size: 28
                    )
                    .accessibilityHidden(true)
                }
                WordsHead(title: state.title, lead: state.body, small: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, 12)

            // THE COMMAND TO RUN, drawn as the terminal line it is (PairDevice).
            if !state.command.isEmpty {
                HStack(spacing: 8) {
                    Text("$")
                        .foregroundStyle(Color.white.opacity(0.55))
                        .accessibilityHidden(true)
                    ViewThatFits(in: .horizontal) {
                        Text(state.command).fixedSize()
                        VStack(alignment: .leading, spacing: 2) {
                            ForEach(Array(state.command.split(separator: " ").enumerated()), id: \.offset) { _, token in
                                Text(String(token))
                                    .lineLimit(1)
                                    .minimumScaleFactor(0.4)
                            }
                        }
                    }
                    .foregroundStyle(Color.white)
                }
                .centraidType("mono")
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    RoundedRectangle(cornerRadius: Theme.radius("md", scheme))
                        .fill(Color(red: 0.11, green: 0.11, blue: 0.10))
                )
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(state.command)
                .accessibilityIdentifier("pair-command")
            }

            // THE MESSAGE STANDS OVER THE BOXES, and the two are brought clear of the keyboard as one.
            if state.codeSlots > 0 {
                VStack(alignment: .leading, spacing: 12) {
                    WordsNotice(notice: state.notice)
                    PairCodeField(value: state.payload, slots: Int(state.codeSlots), label: state.payloadLabel) { text in
                        send(PairLaptopEvents.make { $0.typed = .with { $0.text = text } })
                    }
                    .disabled(!state.progress.isEmpty)
                }
                .wordsFocusTarget()
            } else {
                WordsNotice(notice: state.notice)
            }

            if !state.safetyGroups.isEmpty {
                // EVERY DIGIT, IN THE GATEWAY'S OWN GROUPS: the comparison is the member's, so it
                // is drawn to be read, and never shortened. Four groups to a row (PairDevicePaired); the
                // whole number is what a screen reader says.
                VStack(alignment: .leading, spacing: 8) {
                    if !state.safetyLabel.isEmpty {
                        Text(state.safetyLabel)
                            .kitType(.group)
                            .foregroundStyle(Surface.meta)
                    }
                    let rows = stride(from: 0, to: state.safetyGroups.count, by: 4).map {
                        Array(state.safetyGroups[$0 ..< min($0 + 4, state.safetyGroups.count)])
                    }
                    // WRAPS, NEVER SHORTENS (#1202): four groups to a row while they fit, then
                    // two, then one, so a group is always whole and the number can be compared
                    // digit by digit at the largest text.
                    ViewThatFits(in: .horizontal) {
                        groupRows(rows)
                        groupRows(Array(state.safetyGroups).chunked(2))
                        groupRows(Array(state.safetyGroups).chunked(1))
                    }
                    if !state.safetyHint.isEmpty {
                        Text(state.safetyHint)
                            .kitType(.meta)
                            .foregroundStyle(Surface.meta)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.top, 4)
                    }
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
                .kitCard()
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(state.safetyLabel)
                .accessibilityValue(Text(state.safetyNumber).speechSpellsOutCharacters())
                .accessibilityHint(state.safetyHint)
                .accessibilityIdentifier("pair-safety-number")
            }

            if !state.typeLabel.isEmpty {
                KitLink(label: state.typeLabel, tint: AppAccent.shell.text, identifier: "pair-type") {
                    send(PairLaptopEvents.make { $0.typeInstead = .init() })
                }
                .frame(maxWidth: .infinity)
            }

            if !state.setupLabel.isEmpty {
                KitLink(label: state.setupLabel, tint: AppAccent.shell.text, identifier: "pair-setup") {
                    send(PairLaptopEvents.make { $0.setup = .init() })
                }
                .frame(maxWidth: .infinity)
            }

        } footer: {
            if !state.progress.isEmpty {
                KitSpinner(label: state.progress)
                    .frame(maxWidth: .infinity, minHeight: CentraidGeometry.targetMinCoarse)
                    .accessibilityIdentifier("pair-progress")
                if !state.secondaryLabel.isEmpty {
                    KitLink(label: state.secondaryLabel, tint: AppAccent.shell.text, identifier: "pair-cancel") {
                        send(PairLaptopEvents.make { $0.secondary = .init() })
                    }
                    .frame(maxWidth: .infinity)
                }
            }
            if !state.primaryLabel.isEmpty {
                KitInkButton(label: state.primaryLabel) { send(PairLaptopEvents.make { $0.primary = .init() }) }
                    .disabled(!state.primaryEnabled)
                    .accessibilityIdentifier("pair-primary")
            }
            if !state.scanLabel.isEmpty {
                KitLink(label: state.scanLabel, tint: AppAccent.shell.text, identifier: "pair-scan") {
                    send(PairLaptopEvents.make { $0.scan = .init() })
                }
                .frame(maxWidth: .infinity)
            }
            if !state.rejectLabel.isEmpty {
                KitLink(label: state.rejectLabel, tint: AppAccent.shell.text, identifier: "pair-mismatch") {
                    send(PairLaptopEvents.make { $0.mismatched = .init() })
                }
                .frame(maxWidth: .infinity)
            }
            if !state.wordsLabel.isEmpty {
                WordsTonalButton(label: state.wordsLabel, identifier: "pair-words") {
                    send(PairLaptopEvents.make { $0.words = .init() })
                }
            }
        }
    }
}

private extension Array {
    /// The elements in consecutive runs of `size`; the last run may be shorter.
    func chunked(_ size: Int) -> [[Element]] {
        stride(from: 0, to: count, by: size).map { Array(self[$0 ..< Swift.min($0 + size, count)]) }
    }
}

/// PAIRED: this phone's mark and the backup device's tile, joined by one line that draws between
/// them while room B lights. Rust says which room is lit and names the device.
private struct PairJoinedGraphic: View {
    let joined: Centraid_Core_V1_CourtyardMark
    let device: String

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var joinedUp = false

    @ScaledMetric(relativeTo: .title) private var side: CGFloat = 56

    private var face: CourtyardFace {
        var face = CourtyardFace(joined)
        if !joinedUp, !reduceMotion { face.lit &= ~CourtyardRoom.backups.bit }
        return face
    }

    var body: some View {
        HStack(spacing: 0) {
            CourtyardMark(face: face, size: side * 0.61)
                .frame(width: side, height: side)
                .kitBorderedCard()
            Capsule()
                .fill(CourtyardPalette.brand(.backups))
                .frame(width: joinedUp || reduceMotion ? 40 : 0, height: 3)
                .frame(width: 40, alignment: .leading)
            CentraidIconView(iconKey: "Monitor", tint: Surface.ink, size: 26)
                .frame(width: side, height: side)
                .kitBorderedCard()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(device)
        .accessibilityIdentifier("pair-joined")
        .onAppear {
            withAnimation(.easeOut(duration: CourtyardTiming.fill)) { joinedUp = true }
        }
    }
}
