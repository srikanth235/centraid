import SwiftUI

struct RoomAttachmentsBlock: View {
    let attachments: Centraid_Core_V1_RoomAttachments
    let onTap: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(attachments.heading)
                .kitType(.key)
                .foregroundStyle(Surface.ink)
                .accessibilityAddTraits(.isHeader)
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.top, 16)
                .padding(.bottom, 6)
            VStack(spacing: 0) {
                ForEach(Array(attachments.items.enumerated()), id: \.offset) { index, row in
                    RoomRowBlock(row: row, onTap: onTap)
                        .environment(\.rowInCard, index < attachments.items.count - 1 || attachments.hasAdd ? .middle : .last)
                }
                if attachments.hasAdd {
                    RoomMenuKey(menu: attachments.add, onTap: onTap) {
                        RoomRowBlock(row: addRow, onTap: onTap).environment(\.rowInCard, .last)
                    }
                    .accessibilityIdentifier(attachments.add.selectorID)
                }
            }
            .background(Surface.card, in: RoundedRectangle(cornerRadius: CentraidScale.cardRadius, style: .continuous))
            .clipShape(RoundedRectangle(cornerRadius: CentraidScale.cardRadius, style: .continuous))
            .padding(.horizontal, CentraidGeometry.pageMargin)
        }
    }

    private var addRow: Centraid_Core_V1_RoomRow {
        .with {
            $0.title = KitWords.ADD_ATTACHMENT
            $0.mark.glyph.icon = "Plus"
        }
    }
}

struct RoomSaysBlock: View {
    let says: Centraid_Core_V1_RoomSays
    let onTap: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !says.heading.isEmpty {
                Text(says.heading)
                    .kitType(.key)
                    .foregroundStyle(Surface.ink)
                    .accessibilityAddTraits(.isHeader)
            }
            ForEach(Array(says.fields.enumerated()), id: \.offset) { _, field in
                VStack(alignment: .leading, spacing: 4) {
                    Text(field.label)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                    Text(field.stated)
                        .kitType(.row)
                        .foregroundStyle(Surface.ink)
                    if !field.mine.isEmpty {
                        Text(field.mine)
                            .kitType(.meta)
                            .foregroundStyle(Surface.meta)
                    }
                    if !field.takeSelectorID.isEmpty, !says.takeLabel.isEmpty {
                        KitLink(label: says.takeLabel, dense: true, identifier: field.takeSelectorID) {
                            onTap(field.takeSelectorID)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.vertical, 6)
            }
        }
        .padding(14)
        .kitCard()
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 6)
    }
}

struct RoomEarlierVersionsBlock: View {
    let earlier: Centraid_Core_V1_RoomEarlierVersions
    let onTap: (String) -> Void

    var body: some View {
        Button { onTap(earlier.selectorID) } label: {
            HStack(spacing: 8) {
                Text(earlier.summary)
                    .kitType(.row)
                    .foregroundStyle(Surface.ink)
                Spacer(minLength: 8)
                if earlier.count > 0 {
                    Text("\(earlier.count)")
                        .kitType(.meta)
                        .monospacedDigit()
                        .foregroundStyle(Surface.meta)
                }
                CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 14)
            }
            .padding(.horizontal, 14)
            .frame(minHeight: CentraidGeometry.targetMinCoarse)
            .contentShape(Rectangle())
        }
        .buttonStyle(KitRowPress())
        .kitCard()
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 6)
        .accessibilityIdentifier(earlier.selectorID)
    }
}

struct RoomOriginBlock: View {
    let origin: Centraid_Core_V1_RoomOrigin
    let onTap: (String) -> Void

    var body: some View {
        let row = HStack(spacing: 8) {
            Text(origin.line)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
            Spacer(minLength: 0)
            if !origin.selectorID.isEmpty {
                CentraidIconView(iconKey: "ChevronRight", tint: Surface.meta, size: 14)
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .frame(minHeight: CentraidGeometry.targetMinCoarse)
        .contentShape(Rectangle())

        if !origin.selectorID.isEmpty {
            Button { onTap(origin.selectorID) } label: { row }
                .buttonStyle(KitRowPress())
                .accessibilityIdentifier(origin.selectorID)
        } else {
            row
        }
    }
}
