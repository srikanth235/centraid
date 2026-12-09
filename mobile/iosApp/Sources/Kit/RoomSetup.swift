import SwiftUI

private struct CourtyardBackedUpKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    var courtyardBackedUp: Bool {
        get { self[CourtyardBackedUpKey.self] }
        set { self[CourtyardBackedUpKey.self] = newValue }
    }
}

/// HOME'S "FINISH YOUR COURTYARD" CARD (`FirstHome`): the mark fills one room per step, each step a
/// bar marker, its detail once it is in and a pill while it is not. Rust states every word and
/// whether a step is done; when all four are in it names a settle selector, the card pulses its
/// rooms once, folds away and sends it, and Rust never draws the card again.
struct RoomSetupBlock: View {
    let setup: Centraid_Core_V1_RoomSetup
    let onTap: (String) -> Void

    @Environment(\.courtyardBackedUp) private var backedUp
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var pulse = 1.0
    @State private var folding = false
    @State private var folded = false
    @State private var measured: CGFloat = 0

    private var face: CourtyardFace {
        var face = CourtyardFace(setup.mark)
        if backedUp { face.lit |= CourtyardRoom.backups.bit }
        return face
    }

    var body: some View {
        card
            .background(
                GeometryReader { proxy in
                    Color.clear.preference(key: SetupHeightKey.self, value: proxy.size.height)
                }
            )
            .onPreferenceChange(SetupHeightKey.self) { if !folding { measured = $0 } }
            .frame(height: folded ? 0 : (folding ? measured : nil), alignment: .top)
            .clipped()
            .opacity(folded ? 0 : 1)
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .padding(.vertical, folded ? 0 : 6)
            .task(id: setup.settleSelectorID) { await settle() }
            .accessibilityIdentifier("home-setup")
    }

    private var headerLayout: AnyLayout {
        typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 12))
            : AnyLayout(HStackLayout(spacing: 16))
    }

    private var card: some View {
        VStack(alignment: .leading, spacing: 0) {
            headerLayout {
                CourtyardMark(
                    face: face,
                    size: 84,
                    poses: Array(repeating: CourtyardPose(scale: pulse), count: 4),
                    celebrates: true
                )
                VStack(alignment: .leading, spacing: 4) {
                    Text(setup.title)
                        .kitType(.section)
                        .foregroundStyle(Surface.ink)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text(setup.body)
                        .kitType(.meta)
                        .foregroundStyle(Surface.body)
                        .fixedSize(horizontal: false, vertical: true)
                    if !setup.markLabel.isEmpty {
                        Text(setup.markLabel)
                            .kitType(.meta)
                            .foregroundStyle(Surface.meta)
                            .padding(.top, 2)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.bottom, 14)
            VStack(spacing: 0) {
                ForEach(Array(setup.steps.enumerated()), id: \.offset) { _, step in
                    Rectangle().fill(Surface.line).frame(height: CentraidGeometry.hairline)
                    stepRow(step)
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.top, 20)
        .padding(.bottom, 8)
        .kitBorderedCard()
    }

    private func stepRow(_ step: Centraid_Core_V1_RoomSetupStep) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                CourtyardBar(step.room)
                Text(step.title)
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if !step.detail.isEmpty {
                    Text(step.detail)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                }
                action(step)
            }
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 12) {
                    CourtyardBar(step.room)
                    Text(step.title)
                        .kitType(.row)
                        .foregroundStyle(Surface.ink)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                if !step.detail.isEmpty {
                    Text(step.detail)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .padding(.leading, 22)
                }
                action(step)
                    .padding(.leading, 22)
            }
        }
        .padding(.vertical, step.hasAction ? 8 : 11)
        .accessibilityElement(children: step.hasAction ? .contain : .combine)
    }

    @ViewBuilder
    private func action(_ step: Centraid_Core_V1_RoomSetupStep) -> some View {
        if step.hasAction {
            Button { onTap(step.action.selectorID) } label: {
                Text(step.action.label)
                    .kitType(.meta)
                    .kitStrong()
                    .foregroundStyle(step.action.quiet ? Surface.ink : AppAccent.shell.onFill)
                    .lineLimit(1)
                    .padding(.horizontal, 16)
                    .frame(minHeight: 36)
                    .background(step.action.quiet ? Surface.card : AppAccent.shell.fill, in: Capsule())
                    .overlay(Capsule().strokeBorder(step.action.quiet ? Surface.border : .clear, lineWidth: CentraidGeometry.hairline))
                    .hitArea()
            }
            .buttonStyle(.plain)
            .disabled(!step.action.enabled)
            .accessibilityIdentifier(step.action.selectorID)
        }
    }

    private func settle() async {
        let selector = setup.settleSelectorID
        guard !selector.isEmpty else { return }
        if reduceMotion {
            onTap(selector)
            return
        }
        let beat = CourtyardTiming.settlePulse
        withAnimation(.easeOut(duration: beat)) { pulse = 1.1 }
        try? await Task.sleep(for: .seconds(beat))
        withAnimation(.easeIn(duration: beat)) { pulse = 1 }
        try? await Task.sleep(for: .seconds(beat))
        folding = true
        try? await Task.sleep(for: .seconds(CourtyardTiming.settleBeat))
        withAnimation(.easeInOut(duration: CourtyardTiming.collapse)) { folded = true }
        try? await Task.sleep(for: .seconds(CourtyardTiming.collapse))
        onTap(selector)
    }
}

private struct SetupHeightKey: PreferenceKey {
    static var defaultValue: CGFloat { 0 }
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

/// THE FIRST BACKUP LANDS (Rust sets the selector once): room B of the setup card's mark fills, one
/// success haptic plays (the mark's own when a card is on screen, else here), and the selector goes
/// back so the core never asks again.
struct CourtyardLanding: ViewModifier {
    let selector: String
    let hasCard: Bool
    let onTap: (String) -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var filled = false

    func body(content: Content) -> some View {
        content
            .environment(\.courtyardBackedUp, filled)
            .task(id: selector) {
                guard !selector.isEmpty else { return }
                filled = true
                if !hasCard { ScreenStore.play(.success) }
                if !reduceMotion { try? await Task.sleep(for: .seconds(CourtyardTiming.fill)) }
                onTap(selector)
            }
    }
}
