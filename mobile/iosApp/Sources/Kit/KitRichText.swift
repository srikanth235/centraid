import SwiftUI

/// Where a drawn note was tapped, in the words of one of its lines. The drawn lines and the text the
/// member edits are two views of the same text; this carries the place from one to the other.
struct ProseTap: Equatable {
    let line: Int
    let words: String
    let point: CGPoint
    let top: CGFloat
    var size = CGSize.zero

    /// The tapped place in `text`, drawn in `font` over `size`, in UTF-16 units.
    @MainActor
    func offset(in text: String, font: UIFont) -> Int {
        let storage = NSTextStorage(string: text, attributes: [.font: font])
        let layout = NSLayoutManager()
        let container = NSTextContainer(size: CGSize(width: size.width, height: .greatestFiniteMagnitude))
        container.lineFragmentPadding = 0
        layout.addTextContainer(container)
        storage.addLayoutManager(layout)
        layout.ensureLayout(for: container)
        let drawn = layout.usedRect(for: container).height
        let y = size.height > 0 ? point.y * drawn / size.height : point.y
        var past: CGFloat = 0
        let at = layout.characterIndex(
            for: CGPoint(x: point.x, y: min(y, max(drawn - 1, 0))), in: container,
            fractionOfDistanceBetweenInsertionPoints: &past
        )
        let words = text as NSString
        guard past > 0.5, at < words.length else { return at }
        return NSMaxRange(words.rangeOfComposedCharacterSequence(at: at))
    }
}

@MainActor
final class ProsePlaces {
    static let space = "kit-prose"

    var frames: [Int: CGRect] = [:]
    var frame = CGRect.zero
    var tap: ProseTap?

    func hit(_ point: CGPoint, _ lines: [Centraid_Core_V1_RoomRichLine]) -> ProseTap? {
        let drawn = frames.filter { lines.indices.contains($0.key) }
        func distance(_ frame: CGRect) -> CGFloat { max(frame.minY - point.y, point.y - frame.maxY, 0) }
        guard let bottom = drawn.values.map(\.maxY).max(), point.y <= bottom,
              let (line, frame) = drawn.min(by: { (distance($0.value), $0.key) < (distance($1.value), $1.key) })
        else { return nil }
        return ProseTap(
            line: line,
            words: lines[line].spans.first?.text ?? "",
            point: CGPoint(x: point.x - frame.minX, y: min(max(point.y, frame.minY), frame.maxY) - frame.minY),
            top: self.frame.minY + frame.minY,
            size: frame.size
        )
    }
}

private struct ProseEditKey: EnvironmentKey {
    static var defaultValue: (@MainActor (CGPoint) -> Void)? { nil }
}

private extension EnvironmentValues {
    var editProse: (@MainActor (CGPoint) -> Void)? {
        get { self[ProseEditKey.self] }
        set { self[ProseEditKey.self] = newValue }
    }
}

struct KitEditProse: ViewModifier {
    let lines: [Centraid_Core_V1_RoomRichLine]
    let label: String
    var places = ProsePlaces()
    let edit: (ProseTap?) -> Void

    private var holdsControls: Bool {
        lines.contains { line in line.kind == .check || line.spans.contains { !$0.selectorID.isEmpty } }
    }

    func body(content: Content) -> some View {
        let editAt: @MainActor (CGPoint) -> Void = { edit(places.hit($0, lines)) }
        let page = content
            .environment(\.editProse, editAt)
            .coordinateSpace(.named(ProsePlaces.space))
            .contentShape(Rectangle())
            .onTapGesture(coordinateSpace: .named(ProsePlaces.space), perform: editAt)
        if holdsControls {
            page
                .accessibilityElement(children: .contain)
                .accessibilityLabel(label)
                .accessibilityAddTraits(.isButton)
                .accessibilityAction(.default) { edit(nil) }
        } else {
            page
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.isButton)
                .accessibilityAction(.default) { edit(nil) }
        }
    }
}

/// THE ONE MARKDOWN VIEW. Rust reads the text into lines of typed spans (`kit::rich_text`); this
/// draws them: headings, lists, live checkboxes, emphasis, code, and `[[links]]` as chips in the
/// colour of the app they open (a person's as a mention, a title nothing carries in red).
struct KitRichText: View {
    let lines: [Centraid_Core_V1_RoomRichLine]
    var places: ProsePlaces?
    var small = false
    let onTap: (String) -> Void

    @Environment(\.appAccent) private var accent
    @Environment(\.displayScale) private var displayScale
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(alignment: .leading, spacing: NoteChecklistMetrics.stackGap) {
            ForEach(Array(lines.enumerated()), id: \.offset) { index, line in
                lineView(line, index)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .environment(\.openURL, OpenURLAction { url in
            guard url.scheme == Self.scheme,
                  let id = url.absoluteString
                    .dropFirst(Self.scheme.count + 1)
                    .removingPercentEncoding,
                  !id.isEmpty
            else { return .systemAction }
            onTap(id)
            return .handled
        })
    }

    @ViewBuilder
    private func lineView(_ line: Centraid_Core_V1_RoomRichLine, _ index: Int) -> some View {
        switch line.kind {
        case .heading:
            words(line, index, strong: line.level > 2)
                .kitType(line.level <= 2 ? .section : .row)
                .foregroundStyle(Surface.ink)
                .padding(.top, 6)
                .accessibilityAddTraits(.isHeader)
        case .bullet, .numbered:
            HStack(alignment: .firstTextBaseline, spacing: NoteListMetrics.gap) {
                Text(line.kind == .numbered ? line.marker : "•")
                    .kitType(.row)
                    .foregroundStyle(Surface.meta)
                words(line, index).kitType(.row).foregroundStyle(Surface.ink)
            }
            .padding(.leading, CGFloat(line.depth) * NoteListMetrics.step)
        case .check:
            checkLine(line, index)
        case .quote:
            HStack(spacing: 10) {
                Rectangle().fill(Surface.line).frame(width: 3)
                words(line, index).kitType(.row).foregroundStyle(Surface.body)
            }
            .fixedSize(horizontal: false, vertical: true)
        case .blank:
            Color.clear.frame(height: 6)
        default:
            words(line, index).kitType(small ? .meta : .row).foregroundStyle(small ? Surface.meta : Surface.ink)
        }
    }

    private func checkLine(_ line: Centraid_Core_V1_RoomRichLine, _ index: Int) -> some View {
        let lineHeight = Theme.resolve("kitRow", scheme, typeSize).lineHeight
        return HStack(alignment: .top, spacing: NoteChecklistMetrics.gap) {
            Button {
                if !line.toggleSelectorID.isEmpty { onTap(line.toggleSelectorID) }
            } label: {
                NoteCheckCircle(done: line.done)
                .frame(width: CentraidGeometry.targetMinFine, height: CentraidGeometry.targetMinFine)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(line.toggleSelectorID.isEmpty)
            .padding(.vertical, (NoteChecklistMetrics.rowHeight(lineHeight) - CentraidGeometry.targetMinFine) / 2)
            .padding(.horizontal, (NoteChecklistMetrics.circle - CentraidGeometry.targetMinFine) / 2)
            .accessibilityLabel(line.a11YLabel)
            .modifier(OptionalIdentifier(identifier: line.toggleSelectorID))

            words(line, index)
                .kitType(.row)
                .strikethrough(line.done)
                .foregroundStyle(line.done ? Surface.meta : Surface.ink)
                .padding(.vertical, NoteChecklistMetrics.rowPad(lineHeight))
                .accessibilityHidden(true)
        }
        .padding(.leading, CGFloat(line.depth) * 20)
    }

    @ViewBuilder
    private func words(_ line: Centraid_Core_V1_RoomRichLine, _ index: Int, strong: Bool = false) -> some View {
        if let places {
            drawnWords(line, strong: strong)
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(ProsePlaces.space)) } action: {
                    places.frames[index] = $0
                }
        } else {
            drawnWords(line, strong: strong)
        }
    }

    @ViewBuilder
    private func drawnWords(_ line: Centraid_Core_V1_RoomRichLine, strong: Bool) -> some View {
        if line.spans.contains(where: { Self.isChip($0.kind) }) {
            RichChipFlow(spans: line.spans, strong: strong, spokenLabel: line.kind == .check ? "" : line.a11YLabel, onTap: onTap)
                .frame(maxWidth: .infinity, alignment: .leading)
        } else {
            plainWords(line, strong: strong)
        }
    }

    static func isChip(_ kind: Centraid_Core_V1_RoomRichSpanKind) -> Bool {
        kind == .link || kind == .mention || kind == .missing || kind == .trashed
    }

    private func plainWords(_ line: Centraid_Core_V1_RoomRichLine, strong: Bool) -> some View {
        let tint = line.spans
            .first { !$0.selectorID.isEmpty }
            .map { AppAccent($0.hueKey).text } ?? Surface.ink
        return Self.text(line.spans, strong: strong, displayScale: displayScale)
            .tint(tint)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    static let scheme = "centraid-rich"

    /// A line whose people mentions lead with a person glyph on the chip's tint: the glyph is an image
    /// inside the text, so the line is concatenated from runs that each keep their own colour.
    @MainActor
    static func text(
        _ spans: [Centraid_Core_V1_RoomRichSpan],
        strong: Bool,
        displayScale: CGFloat
    ) -> Text {
        var out = Text("")
        var run: [Centraid_Core_V1_RoomRichSpan] = []
        func flush() {
            if !run.isEmpty {
                out = out + Text(attributed(run, strong: strong))
                run.removeAll()
            }
        }
        for span in spans {
            if span.kind == .mention, !span.hueKey.isEmpty {
                flush()
                let accent = AppAccent(span.hueKey)
                let glyph = ZStack {
                    Rectangle().fill(accent.tint ?? Surface.fill)
                    CentraidIconView(iconKey: "User", tint: accent.text, size: 14)
                }
                .frame(width: 22, height: 22)
                let renderer = ImageRenderer(content: glyph)
                renderer.scale = displayScale
                if let image = renderer.uiImage {
                    out = out + Text(Image(uiImage: image)).baselineOffset(-4)
                }
            }
            run.append(span)
        }
        flush()
        return out
    }

    static func attributed(
        _ spans: [Centraid_Core_V1_RoomRichSpan],
        strong: Bool = false
    ) -> AttributedString {
        let semibold = Font.custom(
            centraidTypeFaces["sans"]?[600] ?? "InstrumentSans-SemiBold",
            size: CentraidScale.rowSize,
            relativeTo: .body
        )
        var out = AttributedString()
        for span in spans {
            var intent: InlinePresentationIntent = []
            if span.italic { intent.insert(.emphasized) }
            switch span.kind {
            case .code:
                var run = AttributedString(span.text)
                run.font = .system(.callout, design: .monospaced)
                run.inlinePresentationIntent = intent
                run.backgroundColor = Surface.fill
                out += run
            case .link, .mention, .missing, .trashed:
                let chipAccent = AppAccent(span.hueKey)
                var run = AttributedString("\u{00A0}\(span.text)\u{00A0}")
                run.font = semibold
                run.inlinePresentationIntent = intent
                if span.kind == .missing {
                    run.foregroundColor = StateColor.red.text
                    run.backgroundColor = StateColor.red.tint
                } else if span.kind == .trashed {
                    run.foregroundColor = Surface.meta
                    run.backgroundColor = Surface.fill
                } else if span.hueKey.isEmpty {
                    run.foregroundColor = Surface.ink
                    run.backgroundColor = Surface.fill
                } else {
                    run.foregroundColor = chipAccent.text
                    run.backgroundColor = chipAccent.tint ?? Surface.fill
                }
                if !span.selectorID.isEmpty,
                   let encoded = span.selectorID.addingPercentEncoding(withAllowedCharacters: .alphanumerics),
                   let url = URL(string: "\(scheme):\(encoded)") {
                    run.link = url
                }
                out += run
            case .added:
                var run = AttributedString(span.text)
                if span.bold || strong { run.font = semibold }
                run.inlinePresentationIntent = intent
                run.backgroundColor = StateColor.green.tint
                run.foregroundColor = StateColor.green.text
                out += run
            case .removed:
                var run = AttributedString(span.text)
                if span.bold || strong { run.font = semibold }
                run.inlinePresentationIntent = intent
                run.strikethroughStyle = .single
                run.foregroundColor = Surface.meta
                out += run
            default:
                var run = AttributedString(span.text)
                if span.bold || strong { run.font = semibold }
                run.inlinePresentationIntent = intent
                out += run
            }
        }
        return out
    }
}

private struct FlowLead: LayoutValueKey {
    static let defaultValue = false
}

/// Words and pills wrapped together: a pill is a rounded view, which a run of text cannot be.
private struct RichFlowLayout: Layout {
    var gap: CGFloat
    var lineHeight: CGFloat

    private func arrange(_ subviews: Subviews, width: CGFloat) -> (points: [CGPoint], size: CGSize) {
        var points = [CGPoint](repeating: .zero, count: subviews.count)
        var row: [(index: Int, x: CGFloat, size: CGSize, baseline: CGFloat)] = []
        var x: CGFloat = 0
        var y: CGFloat = 0
        var widest: CGFloat = 0
        func flush() {
            guard !row.isEmpty else { return }
            let ascent = row.map(\.baseline).max() ?? 0
            let descent = row.map { $0.size.height - $0.baseline }.max() ?? 0
            for item in row { points[item.index] = CGPoint(x: item.x, y: y + ascent - item.baseline) }
            y += max(ascent + descent, lineHeight)
            row.removeAll()
        }
        for (index, subview) in subviews.enumerated() {
            let bound = ProposedViewSize(width: width.isFinite ? width : nil, height: nil)
            let size = subview.sizeThatFits(bound)
            let baseline = subview.dimensions(in: bound)[VerticalAlignment.firstTextBaseline]
            var before = row.isEmpty || !subview[FlowLead.self] ? 0 : gap
            if !row.isEmpty, x + before + size.width > width {
                flush()
                x = 0
                before = 0
            }
            x += before
            row.append((index, x, size, baseline))
            x += size.width
            widest = max(widest, x)
        }
        flush()
        return (points, CGSize(width: widest, height: max(y, 0)))
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let result = arrange(subviews, width: proposal.width ?? .infinity)
        return CGSize(width: proposal.width ?? result.size.width, height: result.size.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let result = arrange(subviews, width: bounds.width)
        for (index, subview) in subviews.enumerated() {
            let bound = ProposedViewSize(width: bounds.width, height: nil)
            let size = subview.sizeThatFits(bound)
            subview.place(
                at: CGPoint(x: bounds.minX + result.points[index].x, y: bounds.minY + result.points[index].y),
                proposal: ProposedViewSize(size)
            )
        }
    }
}

private struct RichChipFlow: View {
    let spans: [Centraid_Core_V1_RoomRichSpan]
    let strong: Bool
    let spokenLabel: String
    let onTap: (String) -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.editProse) private var editProse

    private var lineHeight: CGFloat { Theme.resolve("kitRow", scheme, typeSize).lineHeight }

    private var gap: CGFloat {
        let base = UIFont(name: centraidTypeFaces["sans"]?[400] ?? "InstrumentSans-Book", size: CentraidScale.rowSize)
            ?? UIFont.preferredFont(forTextStyle: .body)
        let font = UIFontMetrics(forTextStyle: .body).scaledFont(for: base)
        return (" " as NSString).size(withAttributes: [.font: font]).width
    }

    private var spoken: String { spokenLabel.isEmpty ? spans.map(\.text).joined() : spokenLabel }

    private struct Item {
        var span: Centraid_Core_V1_RoomRichSpan
        var chip: Bool
        var lead: Bool
        var tail = NoteChipGlyph.pad
    }

    private var items: [Item] {
        var out: [Item] = []
        var space = false
        for span in spans {
            if KitRichText.isChip(span.kind) {
                out.append(Item(span: span, chip: true, lead: space))
                space = false
                continue
            }
            let text = span.text
            if text.first?.isWhitespace == true { space = true }
            let words = text.split(whereSeparator: \.isWhitespace)
            for (index, word) in words.enumerated() {
                var piece = span
                piece.text = String(word)
                let tight = out.last?.chip == true && word.first.map(NoteChipGlyph.closers.contains) == true
                if tight { out[out.count - 1].tail = NoteChipGlyph.tightPad }
                out.append(Item(span: piece, chip: false, lead: space && !tight))
                space = index < words.count - 1
            }
            if text.last?.isWhitespace == true { space = true }
        }
        return out
    }

    var body: some View {
        let flow = RichFlowLayout(gap: gap, lineHeight: lineHeight) {
            ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                Group {
                    if item.chip {
                        chip(item.span, tail: item.tail)
                    } else {
                        let word = Text(KitRichText.attributed([item.span], strong: strong))
                        if let editProse {
                            word.onTapGesture(coordinateSpace: .named(ProsePlaces.space), perform: editProse)
                        } else {
                            word
                        }
                    }
                }
                .layoutValue(key: FlowLead.self, value: item.lead)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(spoken)
        return spans.filter { KitRichText.isChip($0.kind) && !$0.selectorID.isEmpty }
            .reduce(AnyView(flow)) { view, span in
                AnyView(view.accessibilityAction(named: Text(span.text)) { onTap(span.selectorID) })
            }
    }

    @ViewBuilder
    private func chip(_ span: Centraid_Core_V1_RoomRichSpan, tail: CGFloat) -> some View {
        let accent = AppAccent(span.hueKey)
        let ink: Color = span.kind == .missing ? StateColor.red.text
            : span.kind == .trashed ? Surface.meta
            : span.hueKey.isEmpty ? Surface.ink : accent.text
        let fill: Color = span.kind == .missing ? StateColor.red.tint
            : span.kind == .trashed ? Surface.fill
            : span.hueKey.isEmpty ? Surface.fill : (accent.tint ?? Surface.fill)
        let glyph = span.kind == .mention ? "User" : CentraidCatalog.byID[span.hueKey]?.iconKey
        let face = Font.custom(
            centraidTypeFaces["sans"]?[600] ?? "InstrumentSans-SemiBold",
            size: CentraidScale.rowSize,
            relativeTo: .body
        )
        let pill = HStack(spacing: 4) {
            if let glyph, span.kind != .missing, span.kind != .trashed {
                CentraidIconView(iconKey: glyph, tint: ink, size: 16)
            }
            Text(span.text).font(face).foregroundStyle(ink).lineLimit(1).truncationMode(.tail)
        }
        .padding(.leading, NoteChipGlyph.pad)
        .padding(.trailing, tail)
        .background {
            RoundedRectangle(cornerRadius: 8, style: .continuous).fill(fill).padding(.vertical, -1)
        }
        if span.selectorID.isEmpty {
            pill
        } else {
            Button { onTap(span.selectorID) } label: { pill }
                .buttonStyle(.plain)
                .accessibilityIdentifier(span.selectorID)
        }
    }
}

struct NoteCheckCircle: View {
    let done: Bool
    @Environment(\.appAccent) private var accent

    var body: some View {
        ZStack {
            if done {
                Circle().fill(accent.fill)
                CentraidIconView(iconKey: "Check", tint: accent.onFill, size: 11)
            } else {
                Circle().strokeBorder(Surface.stroke, lineWidth: 1.6)
            }
        }
        .frame(width: NoteChecklistMetrics.circle, height: NoteChecklistMetrics.circle)
    }
}

struct NoteEditCheck: View {
    let done: Bool
    let label: String
    let identifier: String
    var markOffset: CGSize = .zero
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            NoteCheckCircle(done: done)
                .offset(markOffset)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .environment(\.appAccent, AppAccent("notes"))
        .accessibilityLabel(label)
        .accessibilityAddTraits(done ? .isSelected : [])
        .accessibilityIdentifier(identifier)
    }
}
