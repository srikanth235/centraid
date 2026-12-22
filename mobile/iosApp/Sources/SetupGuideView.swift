import SwiftUI

/// SET UP YOUR COMPUTER (PairSetupGuide): the numbered steps and the one way on.
struct SetupGuideView: View {
    let guide: Centraid_Core_V1_SetupGuide
    let onReady: () -> Void

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                KitHeader(title: guide.title)
                    .padding(.horizontal, -CentraidGeometry.pageMargin)
                VStack(spacing: 0) {
                    ForEach(Array(guide.steps.enumerated()), id: \.offset) { index, step in
                        HStack(alignment: .firstTextBaseline, spacing: 12) {
                            Text("\(index + 1)")
                                .kitType(.meta)
                                .kitStrong()
                                .foregroundStyle(Surface.ink)
                                .kitScaledSquare(24, relativeTo: .footnote)
                                .background(Surface.line, in: Circle())
                                .accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(step.title).kitType(.row).foregroundStyle(Surface.ink)
                                Text(step.detail).kitType(.meta).foregroundStyle(Surface.meta)
                            }
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .padding(12)
                        .accessibilityElement(children: .combine)
                        if index < guide.steps.count - 1 { Divider().padding(.leading, 48) }
                    }
                }
                .kitCard()
                KitInkButton(label: guide.readyLabel, identifier: "setup-ready", action: onReady)
            }
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .padding(.bottom, 120)
            .frame(maxWidth: .infinity, alignment: .leading)
            .readableColumn(alignment: .leading)
        }
        .hardTopScrollEdge()
        .background(Surface.page.ignoresSafeArea())
    }
}
