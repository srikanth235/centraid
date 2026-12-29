import SwiftUI

struct RoomSheetHeader: View {
    let title: String
    let save: Centraid_Core_V1_RoomExplicitSave
    let cancelFallback: String
    let onTap: (String) -> Void
    var mark: Centraid_Core_V1_CourtyardMark?
    var subtitle = ""
    /// Stands where Save does, for a page that changes nothing.
    var menuKey: Centraid_Core_V1_RoomKey?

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
                    betweenHeader
                    expandedHeader
                }
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 14)
        .padding(.bottom, 8)
    }

    private var compactHeader: some View {
        CenteredEditorHeader {
            ZStack { cancelButton }
            headline.lineLimit(1)
            ZStack { saveButton }
        }
    }

    /// A wide Save leaves no middle of the page for the title, which then stands in the middle of what is left.
    private var betweenHeader: some View {
        HStack(spacing: 6) {
            cancelButton
            headline.lineLimit(1).frame(maxWidth: .infinity)
            saveKey(padding: 14)
        }
    }

    private var expandedHeader: some View {
        VStack(alignment: .leading, spacing: 12) {
            headline
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 12) {
                cancelButton
                Spacer(minLength: 0)
                saveButton
            }
        }
    }

    private var headline: some View {
        HStack(spacing: 10) {
            if let mark { CourtyardMark(mark, size: 32) }
            headerTitle
        }
    }

    @ViewBuilder private var headerTitle: some View {
        let words = Text(title)
            .kitType(.sheetTitle)
            .foregroundStyle(Surface.ink)
            .accessibilityAddTraits(.isHeader)
            .accessibilityIdentifier("kit-header-title")
        if subtitle.isEmpty {
            words
        } else {
            VStack(alignment: dynamicTypeSize >= .xxxLarge ? .leading : .center, spacing: 0) {
                words
                Text(subtitle)
                    .kitType(.meta)
                    .foregroundStyle(Surface.body)
                    .accessibilityIdentifier("room-header-subtitle")
            }
        }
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

    private var saveButton: some View { saveKey(padding: 18) }

    @ViewBuilder private func saveKey(padding: CGFloat) -> some View {
        if !save.saveLabel.isEmpty {
            Button { onTap(save.saveSelectorID) } label: {
                Text(save.saveLabel)
                    .multilineTextAlignment(.center)
                    .kitType(.key)
                    .padding(.horizontal, padding)
                    .padding(.vertical, 8)
                    .frame(minHeight: CentraidGeometry.targetMinCoarse)
            }
            .fixedSize(horizontal: false, vertical: true)
            .buttonStyle(RoomSheetSaveStyle())
            .disabled(!save.saveEnabled)
            .accessibilityIdentifier(save.saveSelectorID)
        } else if let menuKey {
            RoomHeaderKeyView(key: menuKey, onTap: onTap)
        } else if !subtitle.isEmpty {
            Color.clear.frame(width: CentraidGeometry.targetMinCoarse, height: 1).accessibilityHidden(true)
        }
    }
}

private struct CenteredEditorHeader: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let sizes = subviews.map { $0.sizeThatFits(.unspecified) }
        let side = max(sizes[0].width, sizes[2].width)
        let minimum = sizes[1].width + 2 * (side + 8)
        return CGSize(width: max(minimum, proposal.width ?? 0), height: sizes.map(\.height).max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (view, anchor) in zip(subviews, [UnitPoint.leading, .center, .trailing]) {
            view.place(at: CGPoint(x: bounds.minX + bounds.width * anchor.x, y: bounds.midY),
                       anchor: anchor, proposal: .unspecified)
        }
    }
}

private struct RoomSheetSaveStyle: ButtonStyle {
    @Environment(\.isEnabled) private var enabled
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.colorScheme) private var scheme

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .foregroundStyle(enabled ? AppAccent.shell.onFill : Surface.body)
            .background(
                enabled
                    ? (configuration.isPressed ? Theme.color("accentInkHover", scheme) : AppAccent.shell.fill)
                    : Surface.border,
                in: RoundedRectangle(cornerRadius: typeSize >= .xxxLarge ? 36 : 22, style: .continuous)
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
