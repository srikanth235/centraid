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

    private var rows: [[Centraid_Core_V1_RoomWidget]] {
        let byKey = Dictionary(widgets.widgets.map { ($0.widgetKey, $0) }, uniquingKeysWith: { first, _ in first })
        let packed = widgets.rows.map { $0.widgetKeys.compactMap { byKey[$0] } }.filter { !$0.isEmpty }
        return largestText ? packed.flatMap { $0 }.map { [$0] } : packed
    }

    private func span(_ widget: Centraid_Core_V1_RoomWidget) -> Int {
        switch widget.size {
        case .small: return 1
        case .medium: return 2
        default: return Int(CentraidGeometry.widgetColumns)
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
                    spans: drawn.map { largestText ? Int(CentraidGeometry.widgetColumns) : span($0) },
                    floor: floor(drawn)
                ) {
                    ForEach(drawn, id: \.widgetKey) { widget in
                        RoomWidgetCard(widget: widget, callbacks: callbacks)
                    }
                }
            }
        }
        .padding(.horizontal, CentraidGeometry.widgetInset)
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

    @Environment(\.isLargestText) private var largestText

    private var compact: Bool {
        widget.size == .small && widget.state != .unknown && !largestText
    }

    var body: some View {
        Button {
            if !widget.selectorID.isEmpty { callbacks.tap(widget.selectorID) }
        } label: {
            Group {
                if case .mosaic(let mosaic)? = widget.face, widget.state == .content {
                    RoomWidgetMosaic(widget: widget, mosaic: mosaic, callbacks: callbacks)
                } else {
                    RoomWidgetBody(widget: widget)
                        .padding(.horizontal, compact ? 4 : CentraidGeometry.widgetPad)
                        .padding(.vertical, compact ? 0 : CentraidGeometry.widgetPad)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(Surface.card)
            .clipShape(RoundedRectangle(cornerRadius: radius, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(widget.selectorID)
        .accessibilityLabel(widget.a11YLabel)
    }
}

private struct RoomWidgetBody: View {
    let widget: Centraid_Core_V1_RoomWidget

    @Environment(\.isLargestText) private var largestText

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

    private func agenda(_ day: Centraid_Core_V1_RoomWidgetDay) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(day.weekday.uppercased())
                .centraidType("eyebrow")
                .foregroundStyle(accent)
            Text(day.dayOfMonth)
                .centraidType("display")
                .foregroundStyle(ink)
                .padding(.top, -4)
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
            HStack {
                Text(widget.name)
                    .centraidType("annotLabelOn")
                    .foregroundStyle(accent)
                Spacer(minLength: 0)
                if !widget.countLabel.isEmpty {
                    Text(widget.countLabel)
                        .centraidType("title")
                        .foregroundStyle(accent)
                }
            }
            ForEach(Array(list.titles.enumerated()), id: \.offset) { _, title in
                HStack(spacing: 6) {
                    Circle()
                        .strokeBorder(meta, lineWidth: 1.4)
                        .frame(width: 12, height: 12)
                    Text(title)
                        .centraidType("annotLabel")
                        .foregroundStyle(ink)
                        .kitLineLimit(2)
                }
            }
            Spacer(minLength: 0)
            Text(list.caption)
                .centraidType("annotLabel")
                .foregroundStyle(meta)
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private func mark(size: CGFloat) -> some View {
        Group {
            if widget.hasGlyph, !widget.glyph.icon.isEmpty {
                CentraidIconView(iconKey: widget.glyph.icon, tint: accent, size: size)
                    .accessibilityHidden(true)
            }
        }
    }

    private func glance(figure: String, caption: String, invites: Bool = false, quiet: Bool = false) -> some View {
        let lead = largestText
        let namesApp = !widget.name.isEmpty
            && widget.widgetKey != "locker"
            && caption.caseInsensitiveCompare(widget.name) != .orderedSame
        let sentence = invites || quiet
        return VStack(alignment: lead ? .leading : .center, spacing: 2) {
            mark(size: 22)
            if !figure.isEmpty {
                Text(figure)
                    .centraidType("control")
                    .foregroundStyle(ink)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
            }
            Text(caption)
                .centraidType(sentence ? "control" : "band")
                .foregroundStyle(invites ? accent : (quiet ? ink : meta))
                .lineLimit(lead ? nil : (sentence ? 2 : 1))
                .minimumScaleFactor(lead ? 1 : 0.7)
                .fixedSize(horizontal: false, vertical: true)
                .multilineTextAlignment(lead ? .leading : .center)
            if namesApp {
                Text(widget.name)
                    .centraidType("band")
                    .foregroundStyle(meta)
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                    .accessibilityHidden(true)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: lead ? .topLeading : .center)
    }

    private func lineFace(title: String, meta line2: String) -> some View {
        let titleLines = largestText ? 2 : 1
        return VStack(alignment: .leading, spacing: 2) {
            Text(widget.name)
                .centraidType("annotLabelOn")
                .foregroundStyle(accent)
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
            Text(widget.name)
                .centraidType("annotLabelOn")
                .foregroundStyle(accent)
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
            if case .day(let day)? = widget.face {
                Text(day.weekday.uppercased())
                    .centraidType("eyebrow")
                    .foregroundStyle(accent)
                Text(day.dayOfMonth)
                    .centraidType("display")
                    .foregroundStyle(ink)
                    .padding(.top, -4)
                Spacer(minLength: 0)
                invitationText
                Text(widget.name)
                    .centraidType("annotLabel")
                    .foregroundStyle(meta)
            } else if widget.widgetKey == "photos" {
                Text(widget.name)
                    .centraidType("annotLabelOn")
                    .foregroundStyle(accent)
                Spacer(minLength: 0)
                invitationText
                    .multilineTextAlignment(largestText ? .leading : .center)
                    .frame(maxWidth: .infinity, alignment: largestText ? .leading : .center)
                Spacer(minLength: 0)
            } else {
                Text(widget.name)
                    .centraidType("annotLabelOn")
                    .foregroundStyle(accent)
                Spacer(minLength: 0)
                invitationText
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private var invitationText: some View {
        Text(widget.invite)
            .centraidType(widget.holds ? "annotLabel" : "annotLabelOn")
            .foregroundStyle(widget.holds ? Surface.body : accent)
            .fixedSize(horizontal: false, vertical: true)
    }
}

/// PHOTOS WITH SOMETHING TO SHOW: the newest cells as a mosaic by count (1, 2, 3 or 4), the app's
/// name on a caption plate over the foot. A cell with no bytes on this phone is a grey cell.
private struct RoomWidgetMosaic: View {
    let widget: Centraid_Core_V1_RoomWidget
    let mosaic: Centraid_Core_V1_RoomWidgetMosaic
    let callbacks: RoomCallbacks

    @State private var paths: [String: String] = [:]

    private var refs: [String] {
        mosaic.thumbs.map(\.ref).filter(RoomStore.isOpaquePhotoReference)
    }

    private func cell(_ index: Int) -> some View {
        Rectangle()
            .fill(Surface.line)
            .overlay {
                if index < mosaic.thumbs.count, let path = paths[mosaic.thumbs[index].ref] {
                    ContentImage(path: path)
                }
            }
            .clipped()
    }

    var body: some View {
        let gap = CentraidGeometry.widgetMosaicGap
        let count = mosaic.thumbs.count
        GeometryReader { proxy in
            let weights: [CGFloat] = switch count {
            case ...1: [1]
            case 2: [1, 1]
            case 3: [2, 1]
            case 4: [2, 1, 1]
            default: [2, 1, 1]
            }
            let unit = (proxy.size.width - gap * CGFloat(weights.count - 1)) / weights.reduce(0, +)
            HStack(spacing: gap) {
                cell(0).frame(width: unit * weights[0])
                if count == 2 {
                    cell(1).frame(width: unit)
                } else if count >= 3 {
                    VStack(spacing: gap) {
                        cell(1)
                        cell(2)
                    }
                    .frame(width: unit)
                    if count == 4 {
                        cell(3).frame(width: unit)
                    } else if count >= 5 {
                        VStack(spacing: gap) {
                            cell(3)
                            cell(4)
                        }
                        .frame(width: unit)
                    }
                }
            }
        }
        .frame(minHeight: 2 * CentraidGeometry.widgetRowFloor + CentraidGeometry.widgetGap)
        .overlay(alignment: .bottomLeading) {
            Text(mosaic.caption.isEmpty ? widget.name : "\(widget.name) · \(mosaic.caption)")
                .centraidType("annotLabelOn")
                .foregroundStyle(Surface.ink)
                .lineLimit(2)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(Surface.card, in: RoundedRectangle(cornerRadius: 4, style: .continuous))
            .padding(CentraidGeometry.widgetPad)
        }
        .task(id: "\(callbacks.photoScope)|\(refs.joined(separator: "|"))") {
            guard let resolve = callbacks.photoPaths, !refs.isEmpty else { return }
            let loaded = await resolve(refs)
            guard !Task.isCancelled else { return }
            paths = loaded
        }
    }
}
