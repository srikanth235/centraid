import SwiftUI

struct RoomSheetHeader: View {
    let title: String
    let save: Centraid_Core_V1_RoomExplicitSave
    let cancelFallback: String
    let onTap: (String) -> Void

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    private var cancelID: String {
        save.cancelSelectorID.isEmpty ? cancelFallback : save.cancelSelectorID
    }

    var body: some View {
        Group {
            if dynamicTypeSize >= .xxxLarge {
                expandedHeader
            } else {
                ViewThatFits(in: .horizontal) {
                    compactHeader
                    expandedHeader
                }
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 14)
        .padding(.bottom, 8)
    }

    private var compactHeader: some View {
        HStack(spacing: 8) {
            HStack {
                cancelButton
                Spacer(minLength: 0)
            }
            .frame(minWidth: 76)
            headerTitle.fixedSize()
            HStack {
                Spacer(minLength: 0)
                saveButton
            }
            .frame(minWidth: 76)
        }
    }

    private var expandedHeader: some View {
        VStack(alignment: .leading, spacing: 12) {
            headerTitle
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 12) {
                cancelButton
                Spacer(minLength: 0)
                saveButton
            }
        }
    }

    private var headerTitle: some View {
        Text(title)
            .kitType(.row)
            .kitStrong()
            .foregroundStyle(Surface.ink)
            .accessibilityAddTraits(.isHeader)
    }

    @ViewBuilder private var cancelButton: some View {
        if !cancelID.isEmpty {
            KitIconKey(
                iconKey: "X",
                label: save.cancelLabel.isEmpty ? KitWords.DISMISS : save.cancelLabel,
                framed: true,
                round: true,
                identifier: cancelID,
                action: { onTap(cancelID) }
            )
        } else if !save.savedLabel.isEmpty {
            Text(save.savedLabel)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
        }
    }

    @ViewBuilder private var saveButton: some View {
        if !save.saveLabel.isEmpty {
            Button { onTap(save.saveSelectorID) } label: {
                Text(save.saveLabel)
                    .kitType(.row)
                    .kitStrong()
                    .fixedSize(horizontal: true, vertical: false)
                    .padding(.horizontal, 18)
                    .padding(.vertical, 8)
                    .frame(minHeight: CentraidGeometry.targetMinCoarse)
            }
            .buttonStyle(RoomSheetSaveStyle())
            .disabled(!save.saveEnabled)
            .accessibilityIdentifier(save.saveSelectorID)
        }
    }
}

private struct RoomSheetSaveStyle: ButtonStyle {
    @Environment(\.isEnabled) private var enabled
    @Environment(\.colorScheme) private var scheme

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .foregroundStyle(enabled ? AppAccent.shell.onFill : Surface.body)
            .background(
                enabled
                    ? (configuration.isPressed ? Theme.color("accentInkHover", scheme) : AppAccent.shell.fill)
                    : Surface.border,
                in: Capsule()
            )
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
