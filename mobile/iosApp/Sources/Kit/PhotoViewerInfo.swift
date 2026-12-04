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
                .lineLimit(1)
                .minimumScaleFactor(0.8)
                .accessibilityIdentifier("photo-viewer-when")
            Spacer(minLength: 8)
            if viewer.info.hasAdjust {
                Button { callbacks.tap(viewer.info.adjust.selectorID) } label: {
                    Text(viewer.info.adjust.label)
                        .kitType(.row)
                        .fontWeight(.semibold)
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
                        .kitType(.row)
                        .fontWeight(.semibold)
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
        .kitBorderedCard()
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("photo-viewer-camera")
    }
}
