import SwiftUI

/// "Step 1 of 2": a short pill for each step, the reached ones in the app's ink, and the words after them.
struct RoomStepsBlock: View {
    let steps: Centraid_Core_V1_RoomSteps
    @Environment(\.appAccent) private var accent

    var body: some View {
        HStack(spacing: 12) {
            HStack(spacing: 8) {
                ForEach(0..<Int(steps.total), id: \.self) { index in
                    Capsule()
                        .fill(index < Int(steps.reached) ? accent.text : Surface.line)
                        .frame(width: 22, height: 6)
                }
            }
            .accessibilityHidden(true)
            Text(steps.label)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 8)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("block-steps")
    }
}
