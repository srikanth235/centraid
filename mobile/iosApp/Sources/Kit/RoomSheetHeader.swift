import SwiftUI

/// An explicit-save form's header (`PartHeader` `sheet`): X to cancel, the title, Save. It sits above the
/// form, outside its scroll, so the keyboard never covers the way out.
struct RoomSheetHeader: View {
    let title: String
    let save: Centraid_Core_V1_RoomExplicitSave
    let cancelFallback: String
    let onTap: (String) -> Void

    @Environment(\.appAccent) private var accent

    private var cancelID: String {
        save.cancelSelectorID.isEmpty ? cancelFallback : save.cancelSelectorID
    }

    var body: some View {
        HStack(spacing: 8) {
            HStack {
                if !cancelID.isEmpty {
                    KitIconKey(
                        iconKey: "X",
                        label: save.cancelLabel.isEmpty ? KitWords.DISMISS : save.cancelLabel,
                        framed: true,
                        round: true,
                        identifier: cancelID,
                        action: { onTap(cancelID) }
                    )
                }
                Spacer(minLength: 0)
            }
            .frame(minWidth: 76)
            Text(title)
                .kitType(.row)
                .fontWeight(.semibold)
                .foregroundStyle(Surface.ink)
                .lineLimit(1)
                .accessibilityAddTraits(.isHeader)
            HStack {
                Spacer(minLength: 0)
                if !save.saveLabel.isEmpty {
                    Button { onTap(save.saveSelectorID) } label: {
                        Text(save.saveLabel)
                            .kitType(.row)
                            .fontWeight(.semibold)
                            .foregroundStyle(save.saveEnabled ? AppAccent.shell.onFill : Surface.meta)
                            .padding(.horizontal, 18)
                            .frame(minHeight: CentraidGeometry.targetMinCoarse)
                            .background(save.saveEnabled ? AppAccent.shell.fill : Surface.border, in: Capsule())
                    }
                    .buttonStyle(.plain)
                    .disabled(!save.saveEnabled)
                    .accessibilityIdentifier(save.saveSelectorID)
                }
            }
            .frame(minWidth: 76)
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 14)
        .padding(.bottom, 8)
    }
}

extension Centraid_Core_V1_RoomBlock {
    /// The explicit save of the first form among these blocks (or inside their sections).
    static func explicitSave(in blocks: [Centraid_Core_V1_RoomBlock]) -> Centraid_Core_V1_RoomExplicitSave? {
        for block in blocks {
            switch block.kind {
            case .form(let form)?:
                if case .explicit(let save)? = form.save { return save }
            case .section(let section)?:
                if let save = explicitSave(in: section.blocks) { return save }
            default:
                break
            }
        }
        return nil
    }
}

private struct SaveInHeaderKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    /// The room draws its explicit save in `RoomSheetHeader`, so the form leaves its own row out.
    var saveInHeader: Bool {
        get { self[SaveInHeaderKey.self] }
        set { self[SaveInHeaderKey.self] = newValue }
    }
}
