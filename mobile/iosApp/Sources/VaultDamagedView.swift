import SwiftUI

/// THE LAUNCH SCREEN FOR A DAMAGED VAULT (#1191, row B16). `centraid_open` answered
/// `CENTRAID_VAULT_DAMAGED`, so there is no core and no Rust screen to draw this: the words are the
/// Backup screen's own sentences, carried in `KitWords` (generated from the Rust catalogue by
/// `cargo xtask design`), and nothing here words or decides anything. The board is
/// `design/mockups/BackupVaultDamagedOpen.dc.html`.
struct VaultDamagedView: View {
    @Environment(\.colorScheme) private var scheme
    @ScaledMetric(relativeTo: .title) private var titleSize = 24
    @ScaledMetric(relativeTo: .body) private var bodySize = CentraidScale.rowSize

    var body: some View {
        ZStack {
            Theme.color("bg", scheme).ignoresSafeArea()
            ScrollView {
                VStack(spacing: 0) {
                    CentraidIconView(iconKey: "AlertCircle", tint: StateColor.amber.text, size: 32)
                        .frame(width: 64, height: 64)
                        .background(StateColor.amber.tint, in: Circle())
                        .accessibilityHidden(true)
                    Text(KitWords.VAULT_DAMAGED_TITLE)
                        .font(.system(size: titleSize, weight: .bold))
                        .foregroundStyle(Color(CentraidAsset.textInk))
                        .accessibilityAddTraits(.isHeader)
                        .accessibilityIdentifier("vault-damaged-title")
                        .padding(.top, 16)
                    Text(KitWords.VAULT_DAMAGED_LINE)
                        .font(.system(size: bodySize))
                        .foregroundStyle(Color(CentraidAsset.textMeta))
                        .accessibilityIdentifier("vault-damaged-line")
                        .padding(.top, 8)
                    WordsCallout(text: KitWords.VAULT_DAMAGED_SAFE, state: .amber, identifier: "vault-damaged-safe")
                        .multilineTextAlignment(.leading)
                        .padding(.top, 16)
                    KitPillButton(label: KitWords.VAULT_DAMAGED_RESTORE) { ShellModel.shared.reopenForRestore() }
                        .accessibilityIdentifier("vault-damaged-restore")
                        .padding(.top, 24)
                }
                .multilineTextAlignment(.center)
                .padding(.horizontal, 32)
                .frame(maxWidth: .infinity, minHeight: 600)
            }
        }
    }
}
