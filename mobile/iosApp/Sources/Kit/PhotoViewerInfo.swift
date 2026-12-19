import SwiftUI

/// The panel under the photo when Info is open, scrolling with the page: the caption field, the
/// capture line with its Adjust link, the file name, the camera card, then the details blocks (the
/// place card, albums, tags). It has no header and no Done: a swipe down closes it.
struct PhotoViewerInfoPanel: View {
    let viewer: Centraid_Core_V1_RoomPhotoViewer
    let callbacks: RoomCallbacks

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if viewer.hasInfo {
                if viewer.info.hasCaption {
                    RoomFieldView(field: viewer.info.caption, callbacks: callbacks)
                }
                whenRow
                if !viewer.info.fileName.isEmpty {
                    Text(viewer.info.fileName)
                        .kitType(.row)
                        .foregroundStyle(Surface.ink)
                        .padding(.horizontal, CentraidGeometry.pageMargin)
                        .accessibilityIdentifier("photo-viewer-file-name")
                }
                if viewer.info.hasCamera {
                    cameraCard(viewer.info.camera)
                }
                detailsCard
            }
            ForEach(Array(viewer.details.enumerated()), id: \.offset) { _, block in
                RoomBlockView(block: block, callbacks: callbacks)
            }
        }
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityIdentifier("photo-viewer-details")
    }

    private var whenRow: some View {
        HStack(spacing: 8) {
            Text(viewer.info.whenLine)
                .kitType(.row)
                .foregroundStyle(Surface.ink)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("photo-viewer-when")
            Spacer(minLength: 8)
            if viewer.info.hasAdjust {
                Button { callbacks.tap(viewer.info.adjust.selectorID) } label: {
                    Text(viewer.info.adjust.label)
                        .kitType(.key)
                        .foregroundStyle(AppAccent("photos").text)
                        .frame(minHeight: CentraidGeometry.targetMinCoarse)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier(viewer.info.adjust.selectorID)
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
    }

    private func cameraCard(_ camera: Centraid_Core_V1_RoomPhotoCamera) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                if !camera.model.isEmpty {
                    Text(camera.model)
                        .kitType(.key)
                        .foregroundStyle(Surface.ink)
                } else if !camera.sizeLine.isEmpty {
                    Text(camera.sizeLine)
                        .kitType(.meta)
                        .foregroundStyle(Surface.meta)
                }
                Spacer(minLength: 8)
                if !camera.format.isEmpty {
                    Text(camera.format)
                        .kitType(.badge)
                        .foregroundStyle(Surface.meta)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 2)
                        .overlay(Capsule().strokeBorder(Surface.border, lineWidth: CentraidGeometry.hairline))
                }
            }
            if !camera.lens.isEmpty {
                Text(camera.lens)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
            }
            if !camera.model.isEmpty, !camera.sizeLine.isEmpty {
                Text(camera.sizeLine)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
            }
            if !camera.exposure.isEmpty {
                Divider().overlay(Surface.line)
                Text(camera.exposure.joined(separator: " · "))
                    .kitType(.meta)
                    .foregroundStyle(Surface.ink)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .kitCard()
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("photo-viewer-camera")
    }

    @ViewBuilder
    private var detailsCard: some View {
        let info = viewer.info
        if !info.facts.isEmpty || info.hasTags {
            VStack(spacing: 0) {
                ForEach(Array(info.facts.enumerated()), id: \.offset) { index, fact in
                    if index > 0 { Divider().overlay(Surface.line) }
                    factRow(fact)
                }
                if info.hasTags {
                    if !info.facts.isEmpty { Divider().overlay(Surface.line) }
                    HStack(alignment: .center, spacing: 12) {
                        CentraidIconView(iconKey: "Tag", tint: Surface.meta, size: 18)
                        RoomTagsBlock(tags: info.tags, callbacks: callbacks, inset: false)
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 2)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .kitCard()
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .accessibilityIdentifier("photo-viewer-facts")
        }
    }

    private func factRow(_ fact: Centraid_Core_V1_RoomPhotoFact) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            let content = HStack(alignment: .center, spacing: 12) {
                CentraidIconView(iconKey: fact.icon, tint: fact.accent ? AppAccent("photos").text : Surface.meta, size: 18)
                VStack(alignment: .leading, spacing: 0) {
                    Text(fact.label).kitType(.meta).foregroundStyle(Surface.meta)
                    Text(fact.value).kitType(.row).foregroundStyle(Surface.ink)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .contentShape(Rectangle())
            if fact.selectorID.isEmpty {
                content
            } else {
                Button { callbacks.tap(fact.selectorID) } label: { content }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier(fact.selectorID)
            }
            if !fact.links.isEmpty {
                KitWrapLayout(spacing: 16, lineSpacing: 0) {
                    ForEach(fact.links, id: \.selectorID) { link in
                        Button { callbacks.tap(link.selectorID) } label: {
                            Text(link.label)
                                .kitType(.key)
                                .foregroundStyle(AppAccent("photos").text)
                                .frame(minHeight: CentraidGeometry.targetMinCoarse)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier(link.selectorID)
                    }
                }
                .padding(.leading, 44)
                .padding(.trailing, 14)
                .padding(.bottom, 4)
            }
        }
    }
}
