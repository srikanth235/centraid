import SwiftUI

struct RoomAttachmentsBlock: View {
    let attachments: Centraid_Core_V1_RoomAttachments
    let onTap: (String) -> Void

    private var pills: [Centraid_Core_V1_RoomMenuItem] {
        guard attachments.hasAdd, let first = attachments.add.sections.first else { return [] }
        return first.items
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if !attachments.heading.isEmpty {
                HStack {
                    Text(attachments.heading)
                        .kitType(.group)
                        .foregroundStyle(Surface.meta)
                        .accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 0)
                    if attachments.hasAdd, !attachments.add.sections.isEmpty {
                        Menu {
                            RoomMenuContent(menu: attachments.add, onTap: onTap)
                        } label: {
                            CentraidIconView(iconKey: "Plus", tint: Surface.ink, size: 16)
                                .frame(width: CentraidGeometry.targetMinCoarse, height: CentraidGeometry.targetMinCoarse)
                        }
                        .accessibilityLabel(KitWords.ADD_ATTACHMENT)
                        .accessibilityIdentifier(attachments.add.selectorID)
                    }
                }
                .padding(.horizontal, CentraidGeometry.pageMargin)
                .padding(.top, 16)
                .padding(.bottom, 2)
                FooterCard(rows: attachments.items, onTap: onTap)
            }
            if !attachments.nextPageSelectorID.isEmpty {
                ShowMoreFooter(visible: true) { onTap(attachments.nextPageSelectorID) }
            }
            if !pills.isEmpty {
                HStack(spacing: 8) {
                    ForEach(Array(pills.enumerated()), id: \.offset) { _, item in
                        FooterAddPill(item: item, onTap: onTap)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 16)
                .padding(.top, attachments.heading.isEmpty ? 16 : 10)
            }
        }
    }
}

private struct FooterAddPill: View {
    let item: Centraid_Core_V1_RoomMenuItem
    let onTap: (String) -> Void

    var body: some View {
        Button { onTap(item.selectorID) } label: {
            HStack(spacing: 8) {
                if !item.icon.isEmpty {
                    CentraidIconView(iconKey: item.icon, tint: Surface.ink, size: 18)
                }
                Text(item.label)
                    .kitType(.row)
                    .fontWeight(.semibold)
                    .foregroundStyle(Surface.ink)
            }
            .padding(.horizontal, 16)
            .frame(minHeight: CentraidGeometry.targetMinCoarse)
            .background(Surface.card, in: KitPillShape())
            .overlay(KitPillShape().strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline))
            .contentShape(KitPillShape())
        }
        .buttonStyle(.plain)
        .disabled(!item.enabled)
        .accessibilityIdentifier(item.selectorID)
    }
}

private struct FooterCard<Trailing: View>: View {
    let rows: [Centraid_Core_V1_RoomRow]
    let onTap: (String) -> Void
    var hasTrailing = false
    @ViewBuilder var trailing: () -> Trailing

    var body: some View {
        VStack(spacing: 0) {
            ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                RoomRowBlock(row: row, onTap: onTap)
                    .environment(\.rowInCard, index < rows.count - 1 || hasTrailing ? .middle : .last)
            }
            trailing()
        }
        .background(Surface.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .padding(.horizontal, 16)
    }
}

extension FooterCard where Trailing == EmptyView {
    init(rows: [Centraid_Core_V1_RoomRow], onTap: @escaping (String) -> Void) {
        self.init(rows: rows, onTap: onTap, hasTrailing: false) { EmptyView() }
    }
}

struct RoomLinkedBlock: View {
    let linked: Centraid_Core_V1_RoomLinked
    let onTap: (String) -> Void

    @Environment(\.appAccent) private var accent

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if !linked.heading.isEmpty {
                Text(linked.heading)
                    .kitType(.group)
                    .foregroundStyle(Surface.meta)
                    .accessibilityAddTraits(.isHeader)
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .padding(.top, 16)
                    .padding(.bottom, 6)
            }
            if !linked.items.isEmpty || (linked.hasAdd && !linked.add.label.isEmpty) {
                FooterCard(rows: linked.items, onTap: onTap, hasTrailing: linked.hasAdd && !linked.add.label.isEmpty) {
                    if linked.hasAdd, !linked.add.label.isEmpty {
                        Button { onTap(linked.add.selectorID) } label: {
                            HStack(spacing: 12) {
                                CentraidIconView(iconKey: "Plus", tint: accent.text, size: 18)
                                    .frame(width: 32, height: 32)
                                Text(linked.add.label)
                                    .kitType(.row)
                                    .fontWeight(.semibold)
                                    .foregroundStyle(accent.text)
                                Spacer(minLength: 0)
                            }
                            .padding(.horizontal, 14)
                            .frame(minHeight: CentraidGeometry.targetMinCoarse)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(KitRowPress())
                        .disabled(!linked.add.enabled)
                        .accessibilityIdentifier(linked.add.selectorID)
                    }
                }
                .padding(.top, linked.heading.isEmpty ? 16 : 0)
            }
            if !linked.nextPageSelectorID.isEmpty {
                ShowMoreFooter(visible: true) { onTap(linked.nextPageSelectorID) }
            }
        }
    }
}

struct RoomMentionedInBlock: View {
    let mentioned: Centraid_Core_V1_RoomMentionedIn
    let onTap: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if !mentioned.heading.isEmpty {
                Text(mentioned.heading)
                    .kitType(.group)
                    .foregroundStyle(Surface.meta)
                    .accessibilityAddTraits(.isHeader)
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .padding(.top, 16)
                    .padding(.bottom, 6)
            }
            ForEach(Array(mentioned.items.enumerated()), id: \.offset) { _, row in
                RoomRowBlock(row: row, onTap: onTap)
            }
            if !mentioned.nextPageSelectorID.isEmpty {
                ShowMoreFooter(visible: true) { onTap(mentioned.nextPageSelectorID) }
            }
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
                    .kitType(.group)
                    .foregroundStyle(Surface.meta)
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
