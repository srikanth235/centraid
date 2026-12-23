import SwiftUI

/// ONE ROW OF THE GRID: each widget as wide as its columns, and the row as tall as its tallest widget
/// or its floor. A lone widget keeps its columns instead of stretching over the rest.
private struct WidgetRowLayout: Layout {
    let spans: [Int]
    let floor: CGFloat

    private var gap: CGFloat { CentraidGeometry.widgetGap }
    private var columns: CGFloat { CentraidGeometry.widgetColumns }

    private func width(_ span: Int, in total: CGFloat) -> CGFloat {
        let unit = (total - (columns - 1) * gap) / columns
        return unit * CGFloat(span) + CGFloat(span - 1) * gap
    }

    private func height(_ subviews: Subviews, total: CGFloat) -> CGFloat {
        var tallest = floor
        for (index, view) in subviews.enumerated() where index < spans.count {
            let size = view.sizeThatFits(ProposedViewSize(width: width(spans[index], in: total), height: nil))
            tallest = max(tallest, size.height)
        }
        return tallest
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let total = proposal.width ?? 320
        return CGSize(width: total, height: height(subviews, total: total))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let tall = height(subviews, total: bounds.width)
        var x = bounds.minX
        for (index, view) in subviews.enumerated() where index < spans.count {
            let w = width(spans[index], in: bounds.width)
            view.place(at: CGPoint(x: x, y: bounds.minY), anchor: .topLeading, proposal: ProposedViewSize(width: w, height: tall))
            x += w + gap
        }
    }
}

/// HOME AS WIDGETS: the rows Rust folded, drawn as given. Which widgets, how wide, how tall and
/// which share a row are Rust's; this decides none of it.
struct RoomWidgetsBlock: View {
    let widgets: Centraid_Core_V1_RoomWidgets
    let callbacks: RoomCallbacks

    @Environment(\.isLargestText) private var largestText
    @Environment(\.dynamicTypeSize) private var typeSize

    /// FROM `accessibility3` A SMALL CARD IS TOO NARROW FOR ITS OWN WORDS in half a row ("reconnect" broke
    /// mid-word), so each takes a row. Between the reflow size and there, small cards still pair.
    private var singles: Bool { typeSize >= .accessibility3 }

    private var rows: [[Centraid_Core_V1_RoomWidget]] {
        let byKey = Dictionary(widgets.widgets.map { ($0.widgetKey, $0) }, uniquingKeysWith: { first, _ in first })
        let packed = widgets.rows.map { $0.widgetKeys.compactMap { byKey[$0] } }.filter { !$0.isEmpty }
        guard largestText else { return packed }
        var stacked: [[Centraid_Core_V1_RoomWidget]] = []
        for widget in packed.flatMap({ $0 }) {
            if !singles, widget.size == .small, let last = stacked.last, last.count < 2, last[0].size == .small {
                stacked[stacked.count - 1].append(widget)
            } else {
                stacked.append([widget])
            }
        }
        return stacked
    }

    private func span(_ widget: Centraid_Core_V1_RoomWidget) -> Int {
        let columns = Int(CentraidGeometry.widgetColumns)
        switch widget.size {
        case .small: return columns / 3
        case .medium: return columns / 2
        default: return columns
        }
    }

    private func floor(_ drawn: [Centraid_Core_V1_RoomWidget]) -> CGFloat {
        let high = drawn.contains { $0.tall }
        let lines: CGFloat = high ? 2 : 1
        return lines * CentraidGeometry.widgetRowFloor + (lines - 1) * CentraidGeometry.widgetGap
    }

    var body: some View {
        VStack(spacing: CentraidGeometry.widgetGap) {
            ForEach(Array(rows.enumerated()), id: \.offset) { _, drawn in
                WidgetRowLayout(
                    spans: drawn.map { largestText ? ($0.size == .small && !singles ? Int(CentraidGeometry.widgetColumns) / 2 : Int(CentraidGeometry.widgetColumns)) : span($0) },
                    floor: floor(drawn)
                ) {
                    ForEach(drawn, id: \.widgetKey) { widget in
                        RoomWidgetCard(widget: widget, callbacks: callbacks)
                    }
                }
            }
        }
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 8)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("home-grid")
    }
}

private struct RoomWidgetCard: View {
    let widget: Centraid_Core_V1_RoomWidget
    let callbacks: RoomCallbacks

    private var radius: CGFloat {
        widget.tall || widget.size == .large ? CentraidGeometry.widgetRadiusLarge : CentraidGeometry.widgetRadiusSmall
    }

    private var shape: RoundedRectangle {
        RoundedRectangle(cornerRadius: radius, style: .continuous)
    }

    var body: some View {
        Button {
            if !widget.selectorID.isEmpty { callbacks.tap(widget.selectorID) }
        } label: {
            Group {
                if case .mosaic(let mosaic)? = widget.face, widget.state == .content {
                    RoomWidgetMosaic(widget: widget, mosaic: mosaic, callbacks: callbacks)
                } else {
                    RoomWidgetBody(widget: widget, onTap: callbacks.tap)
                        .padding(.horizontal, CentraidGeometry.widgetPad)
                        .padding(.vertical, CentraidGeometry.widgetPad)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(Surface.card)
            .clipShape(shape)
            .contentShape([.interaction, .accessibility], shape)
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(widget.selectorID)
        .accessibilityLabel(widget.a11YLabel)
        .accessibilityActions {
            if widget.hasSettings {
                Button(widget.settings.label) { callbacks.tap(widget.settings.selectorID) }
            }
        }
    }
}

private struct RoomWidgetBody: View {
    let widget: Centraid_Core_V1_RoomWidget
    let onTap: (String) -> Void

    @Environment(\.isLargestText) private var largestText
    @ScaledMetric(relativeTo: .footnote) private var glyphSide: CGFloat = 16

    private var accent: Color { AppAccent(KitHue.appId(widget.appKey) ?? "").text }
    private var meta: Color { Surface.meta }
    private var ink: Color { Surface.ink }

    var body: some View {
        switch widget.state {
        case .content:
            content
        case .unknown:
            quietNote
        case .empty, .loading, .unspecified, .UNRECOGNIZED:
            if widget.size == .small {
                glance(figure: "", caption: widget.invite, invites: !widget.holds, quiet: widget.holds)
            } else {
                invitation
            }
        }
    }

    @ViewBuilder
    private var content: some View {
        switch widget.face {
        case .day(let day)?: agenda(day)
        case .checklist(let list)?: checklist(list)
        case .glance(let glance)?: self.glance(figure: glance.figure, caption: glance.caption)
        case .line(let line)?: lineFace(title: line.title, meta: line.meta)
        case .mosaic?, nil: EmptyView()
        }
    }

    private func appColour(_ hueKey: String) -> Color {
        guard !hueKey.isEmpty else { return AppAccent(KitHue.appId(widget.appKey) ?? "").fill }
        return CanvasHue.color(for: hueKey, scheme: .light, accent: AppAccent(KitHue.appId(widget.appKey) ?? ""))
    }

    /// THE ONE HEADER every face wears: the app's mark and name top left in the app's colour, and
    /// when the face carries one, a count at the trailing edge.
    private func header(trailing: String = "") -> some View {
        let stacked = !trailing.isEmpty && largestText
        return Group {
            if stacked {
                VStack(alignment: .leading, spacing: 2) {
                    headerName
                    headerTrailing(trailing)
                }
            } else {
                HStack(spacing: 6) {
                    headerName
                    if !trailing.isEmpty {
                        Spacer(minLength: 0)
                        headerTrailing(trailing)
                    }
                }
            }
        }
    }

    private var headerName: some View {
        HStack(spacing: 6) {
            if widget.hasGlyph, !widget.glyph.icon.isEmpty {
                CentraidIconView(iconKey: widget.glyph.icon, tint: accent, size: min(glyphSide, 28))
                    .accessibilityHidden(true)
            }
            Text(widget.name)
                .centraidType("annotLabelOn")
                .foregroundStyle(accent)
                .lineLimit(1)
                .minimumScaleFactor(0.8)
        }
    }

    private func headerTrailing(_ trailing: String) -> some View {
        Text(trailing)
            .centraidType("annotLabelOn")
            .foregroundStyle(meta)
            .lineLimit(1)
    }

    private func agenda(_ day: Centraid_Core_V1_RoomWidgetDay) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            header()
            if !day.nothing.isEmpty {
                Text(day.nothing)
                    .centraidType("annotLabel")
                    .foregroundStyle(Surface.body)
            }
            ForEach(Array(day.events.enumerated()), id: \.offset) { _, event in
                HStack(spacing: 6) {
                    Capsule().fill(eventBar(event.hueKey)).frame(width: 3)
                    VStack(alignment: .leading, spacing: 0) {
                        Text(event.title)
                            .centraidType("annotLabelOn")
                            .foregroundStyle(ink)
                            .kitLineLimit(2)
                        Text(event.span)
                            .centraidType("annotLabel")
                            .foregroundStyle(meta)
                            .kitLineLimit(2)
                    }
                }
                .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
            Text(day.foot)
                .centraidType("annotLabel")
                .foregroundStyle(meta)
                .kitLineLimit(2)
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private func eventBar(_ hueKey: String) -> Color { appColour(hueKey) }

    private func checklist(_ list: Centraid_Core_V1_RoomWidgetChecklist) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            header(trailing: widget.countLabel)
            ForEach(Array(list.titles.enumerated()), id: \.offset) { _, title in
                HStack(alignment: .firstLineCenter, spacing: 6) {
                    Circle()
                        .strokeBorder(meta, lineWidth: 1.4)
                        .frame(width: 12, height: 12)
                    Text(title)
                        .centraidType("annotLabel")
                        .foregroundStyle(ink)
                        .kitLineLimit(1, wide: 4)
                        .fixedSize(horizontal: false, vertical: true)
                        .alignFirstLineCenter()
                }
            }
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private func glance(figure: String, caption: String, invites: Bool = false, quiet: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            header()
            if !figure.isEmpty {
                Text(figure)
                    .centraidType("title")
                    .foregroundStyle(ink)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                if !caption.isEmpty {
                    Text(caption)
                        .centraidType("annotLabel")
                        .foregroundStyle(meta)
                        .lineLimit(2)
                }
            } else if !caption.isEmpty {
                Text(caption)
                    .centraidType(invites ? "annotLabelOn" : "annotLabel")
                    .foregroundStyle(invites ? ink : Surface.body)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
            settingsKey
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private func lineFace(title: String, meta line2: String) -> some View {
        let titleLines = largestText ? 2 : 1
        return VStack(alignment: .leading, spacing: 2) {
            header()
            Text(title)
                .centraidType("annotLabel")
                .foregroundStyle(ink)
                .lineLimit(titleLines)
            if !line2.isEmpty, !largestText {
                Text(line2)
                    .centraidType("annotLabel")
                    .foregroundStyle(meta)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private var quietNote: some View {
        VStack(alignment: .leading, spacing: 4) {
            header()
            Spacer(minLength: 0)
            Text(widget.invite)
                .centraidType("annotLabel")
                .foregroundStyle(meta)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private var invitation: some View {
        VStack(alignment: .leading, spacing: 4) {
            header()
            invitationText
            if case .day(let day)? = widget.face {
                Spacer(minLength: 0)
                Text(day.foot)
                    .centraidType("annotLabel")
                    .foregroundStyle(meta)
            } else if widget.hasSettings {
                Spacer(minLength: 0)
            }
            settingsKey
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    @ViewBuilder
    private var settingsKey: some View {
        if widget.hasSettings {
            Button { onTap(widget.settings.selectorID) } label: {
                Text(widget.settings.label)
                    .centraidType("annotLabelOn")
                    .foregroundStyle(AppAccent.shell.text)
                    .frame(minHeight: 24)
                    .hitArea()
            }
            .buttonStyle(.plain)
            .accessibilityHidden(true)
        }
    }

    private var invitationText: some View {
        Text(widget.invite)
            .centraidType(widget.holds ? "annotLabel" : "annotLabelOn")
            .foregroundStyle(widget.holds ? Surface.body : ink)
            .fixedSize(horizontal: false, vertical: true)
    }
}

/// PHOTOS WITH SOMETHING TO SHOW: the newest cells as a mosaic by count (1, 2, 3 or 4), the app's
/// name on a caption plate over the foot. A cell with no bytes on this phone is a grey cell.
private struct RoomWidgetMosaic: View {
    let widget: Centraid_Core_V1_RoomWidget
    let mosaic: Centraid_Core_V1_RoomWidgetMosaic
    let callbacks: RoomCallbacks

    @State private var paths: [String: PhotoContentLocation] = [:]

    private var refs: [String] {
        mosaic.thumbs.map(\.ref).filter(RoomStore.isOpaquePhotoReference)
    }

    private var resolveKey: String {
        PhotoCellsKey.resolve(scope: callbacks.photoScope, refs: refs, pictures: mosaic.pictures)
    }

    private func cell(_ index: Int) -> some View {
        Rectangle()
            .fill(Surface.line)
            .overlay {
                if index < mosaic.thumbs.count, let location = paths[mosaic.thumbs[index].ref] {
                    ContentImage(path: location.path, assetIdentifier: location.assetIdentifier, targetEdge: 180)
                }
            }
            .clipped()
    }

    var body: some View {
        let gap = CentraidGeometry.widgetMosaicGap
        let count = max(mosaic.thumbs.count, 1)
        HStack(spacing: gap) {
            ForEach(0..<count, id: \.self) { index in
                cell(index).frame(maxWidth: .infinity)
            }
        }
        .frame(minHeight: 2 * CentraidGeometry.widgetRowFloor + CentraidGeometry.widgetGap)
        .overlay(alignment: .topLeading) {
            Text(mosaic.caption.isEmpty ? widget.name : "\(widget.name) · \(mosaic.caption)")
                .centraidType("annotLabelOn")
                .foregroundStyle(Surface.ink)
                .lineLimit(2)
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .background(Surface.card, in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                .padding(CentraidGeometry.widgetPad)
                .accessibilityHidden(true)
        }
        .task(id: resolveKey) {
            guard let resolve = callbacks.photoPaths, !refs.isEmpty else { return }
            let loaded = await resolve(refs)
            guard !Task.isCancelled else { return }
            paths = loaded
        }
    }
}
