import SwiftUI

struct VaultDamagedView: View {
    @ScaledMetric(relativeTo: .title) private var titleSize = 24
    @ScaledMetric(relativeTo: .body) private var bodySize = CentraidScale.rowSize

    var issue: ScreenStore.VaultIssue = .damaged
    var proceed: () -> Void = { ShellModel.shared.reopenForRestore() }
    var restoreCopy: (() -> Void)? = nil

    @State private var confirming = false

    private var offersCopy: Bool { issue == .unavailable && restoreCopy != nil }

    static var restoreConfirm: Centraid_Core_V1_Confirm {
        var confirm = Centraid_Core_V1_Confirm()
        confirm.title = KitWords.VAULT_RESTORE_COPY_TITLE
        confirm.body = KitWords.VAULT_RESTORE_COPY_LINE
        confirm.confirmLabel = KitWords.VAULT_DAMAGED_RESTORE
        return confirm
    }

    private var words: (title: String, line: String) {
        switch issue {
        case .damaged: (KitWords.VAULT_DAMAGED_TITLE, KitWords.VAULT_DAMAGED_LINE)
        case .missingKey: (KitWords.VAULT_KEY_MISSING_TITLE, KitWords.VAULT_KEY_MISSING_LINE)
        case .unavailable: (KitWords.VAULT_STORAGE_UNAVAILABLE_TITLE, KitWords.VAULT_STORAGE_UNAVAILABLE_LINE)
        case .partialDamage: (KitWords.VAULT_DAMAGED_TITLE, KitWords.VAULT_PARTIAL_DAMAGE)
        case .partialUnavailable: (KitWords.VAULT_PARTIAL_UNAVAILABLE_TITLE, KitWords.VAULT_PARTIAL_UNAVAILABLE)
        }
    }

    private var action: String {
        switch issue {
        case .damaged, .missingKey: KitWords.VAULT_DAMAGED_RESTORE
        case .unavailable: KitWords.RETRY
        case .partialDamage, .partialUnavailable: KitWords.VAULT_CONTINUE
        }
    }

    var body: some View {
        GeometryReader { proxy in
            ScrollView {
                VStack(spacing: 0) {
                    CentraidIconView(iconKey: "AlertCircle", tint: StateColor.amber.text, size: 32)
                        .frame(width: 64, height: 64)
                        .background(StateColor.amber.tint, in: Circle())
                        .accessibilityHidden(true)
                    Text(words.title)
                        .font(.system(size: titleSize, weight: .semibold))
                        .foregroundStyle(Color(CentraidAsset.textInk))
                        .accessibilityAddTraits(.isHeader)
                        .accessibilityIdentifier("vault-damaged-title")
                        .padding(.top, 16)
                    Text(words.line)
                        .font(.system(size: bodySize))
                        .foregroundStyle(Color(CentraidAsset.textMeta))
                        .accessibilityIdentifier("vault-damaged-line")
                        .padding(.top, 8)
                    WordsCallout(text: KitWords.VAULT_DAMAGED_SAFE, state: .amber, identifier: "vault-damaged-safe")
                        .multilineTextAlignment(.leading)
                        .padding(.top, 16)
                    KitPillButton(label: action) { proceed() }
                        .accessibilityIdentifier("vault-damaged-restore")
                        .padding(.top, 24)
                    if offersCopy {
                        Button {
                            confirming = true
                        } label: {
                            Text(KitWords.VAULT_DAMAGED_RESTORE)
                                .font(.system(size: bodySize, weight: .semibold))
                                .foregroundStyle(Color(CentraidAsset.textInk))
                                .padding(.horizontal, 28)
                                .frame(minHeight: 48)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("vault-unavailable-restore")
                        .padding(.top, 8)
                    }
                }
                .multilineTextAlignment(.center)
                .padding(.horizontal, 32)
                .frame(maxWidth: .infinity, minHeight: proxy.size.height)
            }
        }
        .background(Surface.page.ignoresSafeArea())
        .sheet(isPresented: $confirming) {
            ConfirmSheet(
                Self.restoreConfirm,
                onConfirm: {
                    confirming = false
                    restoreCopy?()
                },
                onDismiss: { confirming = false }
            )
        }
    }
}
