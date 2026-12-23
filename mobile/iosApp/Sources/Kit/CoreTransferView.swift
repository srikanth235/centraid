import SwiftUI

struct CoreTransferView: View {
    let state: Centraid_Core_V1_TransferView
    let send: (Centraid_Core_V1_TransferEvent) -> Void
    let onBack: () -> Void

    var body: some View {
        PushedPage(title: state.title, parentTitle: state.backLabel, onBack: onBack) {
            VStack(spacing: 0) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 20) {
                        Text(state.lede)
                            .kitType(.row)
                            .foregroundStyle(Surface.meta)
                            .fixedSize(horizontal: false, vertical: true)
                        KitInkButton(label: state.actionLabel, identifier: "transfer-export") {
                            send(Centraid_Core_V1_TransferEvent())
                        }
                        .disabled(state.busy)
                    }
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .padding(.top, 4)
                }
            }
        }
        .overlay(alignment: .bottom) { StatusLineView(status: state.status, identifier: "transfer-status-action") }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("shell-transfer")
    }
}
