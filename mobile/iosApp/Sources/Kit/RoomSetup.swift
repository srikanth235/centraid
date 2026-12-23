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

/// HOME'S DAY-ONE CARD (`FirstHome`): the next step and how many are done, drawn only while day one
/// lasts. Rust states every word; a tap opens the "Finish setting up" sheet.
struct RoomSetupBlock: View {
    let setup: Centraid_Core_V1_RoomSetup
    let onTap: (String) -> Void

    var body: some View {
        Button { onTap(setup.selectorID) } label: {
            HStack(spacing: 14) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(setup.title)
                        .kitType(.sheetTitle)
                        .foregroundStyle(Surface.ink)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(setup.body)
                        .kitType(.meta)
                        .foregroundStyle(Surface.body)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(setup.progress)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Image(systemName: "chevron.right")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(Surface.meta)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 14)
            .kitBorderedCard()
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("home-setup")
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 6)
    }
}

/// THE FIRST BACKUP LANDS (Rust sets the selector once): room B of Home's courtyard mark fills, one
/// success haptic plays, and the selector goes back so the core never asks again.
struct CourtyardLanding: ViewModifier {
    let selector: String
    let onTap: (String) -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var filled = false

    func body(content: Content) -> some View {
        content
            .environment(\.courtyardBackedUp, filled)
            .task(id: selector) {
                guard !selector.isEmpty else { return }
                filled = true
                ScreenStore.play(.success)
                if !reduceMotion { try? await Task.sleep(for: .seconds(CourtyardTiming.fill)) }
                guard !Task.isCancelled else { return }
                onTap(selector)
            }
    }
}
