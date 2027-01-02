import SwiftUI

/// Where a drawn note was tapped, in the words of one of its lines. The drawn lines and the text the
/// member edits are two views of the same text; this carries the place from one to the other.
struct ProseTap: Equatable {
    let line: Int
    var row = 0
    var column = 0
    let words: String
    let point: CGPoint
    /// Where the drawn words stood on the screen, kept by scrolling. Nil: the page stays where it is.
    let top: CGFloat?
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

struct ProseSpot: Hashable {
    let line: Int
    var row = 0
    var column = 0
}

extension ProseSpot: ExpressibleByIntegerLiteral {
    init(integerLiteral line: Int) { self.init(line: line) }
}

@MainActor
final class ProsePlaces {
    nonisolated static let space = "kit-prose"

    var frames: [ProseSpot: CGRect] = [:]
    var frame = CGRect.zero
    var tap: ProseTap?

    func hit(_ point: CGPoint, _ lines: [Centraid_Core_V1_RoomRichLine]) -> ProseTap? {
        let drawn = frames.filter { spot, _ in
            guard lines.indices.contains(spot.line) else { return false }
            let rows = lines[spot.line].table.rows
            return rows.isEmpty ? spot.row == 0 && spot.column == 0
                : rows.indices.contains(spot.row) && rows[spot.row].cells.indices.contains(spot.column)
        }
        func away(_ piece: (key: ProseSpot, value: CGRect)) -> (CGFloat, CGFloat, Int) {
            let frame = piece.value
            return (max(frame.minY - point.y, point.y - frame.maxY, 0), max(frame.minX - point.x, point.x - frame.maxX, 0), piece.key.line)
        }
        guard let bottom = drawn.values.map(\.maxY).max(), point.y <= bottom,
              let (spot, frame) = drawn.min(by: { away($0) < away($1) })
        else { return nil }
        return ProseTap(
            line: spot.line,
            row: spot.row,
            column: spot.column,
            words: lines[spot.line].spans.first?.text ?? "",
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
        lines.contains { line in
            [.check, .table, .code, .picture].contains(line.kind) || line.spans.contains { !$0.selectorID.isEmpty }
        }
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
    var face = KitRichFace.row
    let onTap: (String) -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(alignment: .leading, spacing: Self.gap) {
            ForEach(Array(lines.enumerated()), id: \.offset) { index, line in
                lineView(line, index).padding(.top, room(above: index))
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
                if line.kind == .numbered {
                    Text(line.marker).modifier(RichBodyType(face: face)).foregroundStyle(Surface.meta)
                } else {
                    let rise = markRise
                    NoteListMark(depth: Int(line.depth)).alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + rise }
                }
                words(line, index).modifier(RichBodyType(face: face)).foregroundStyle(Surface.ink)
            }
            .padding(.leading, CGFloat(line.depth) * NoteListMetrics.step)
        case .check:
            checkLine(line, index)
        case .quote:
            HStack(spacing: 10) {
                Rectangle().fill(Surface.line).frame(width: 3)
                words(line, index).modifier(RichBodyType(face: face)).foregroundStyle(Surface.body)
            }
            .fixedSize(horizontal: false, vertical: true)
        case .blank:
            Color.clear.frame(height: NoteChecklistMetrics.separator)
        case .table:
            KitRichTable(table: line.table, line: index, places: places, onTap: onTap)
        case .code:
            KitRichCode(code: line.code, onTap: onTap) { placed(KitCodeWords(text: line.code.text), index) }
        case .picture:
            KitRichPicture(picture: line.picture, onTap: onTap)
        default:
            if small {
                words(line, index).kitType(.meta).foregroundStyle(Surface.meta)
            } else {
                words(line, index).modifier(RichBodyType(face: face)).foregroundStyle(Surface.ink)
            }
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
        .padding(.leading, CGFloat(line.depth) * NoteListMetrics.step)
    }

    /// The editor leaves the same room, so the page stands still when writing starts.
    static func blockGap(apart: Bool) -> CGFloat { apart ? gap : 3 * gap }

    private static let gap = NoteChecklistMetrics.stackGap

    private static func isBlock(_ line: Centraid_Core_V1_RoomRichLine) -> Bool {
        [.table, .code, .picture].contains(line.kind)
    }

    private func room(above index: Int) -> CGFloat {
        guard index > 0, Self.isBlock(lines[index]) || Self.isBlock(lines[index - 1]) else { return 0 }
        return Self.blockGap(apart: lines[index].kind == .blank || lines[index - 1].kind == .blank) - Self.gap
    }

    private var markRise: CGFloat { Theme.uiFont("kitRow", scheme, typeSize).xHeight / 2 }

    private func words(_ line: Centraid_Core_V1_RoomRichLine, _ index: Int, strong: Bool = false) -> some View {
        placed(
            KitRichWords(
                spans: line.spans, strong: strong, face: face, spokenLabel: line.kind == .check ? "" : line.a11YLabel, onTap: onTap
            ), index
        )
    }

    @ViewBuilder
    private func placed(_ words: some View, _ index: Int) -> some View {
        if let places {
            words.onGeometryChange(for: CGRect.self) { $0.frame(in: .named(ProsePlaces.space)) } action: {
                places.frames[ProseSpot(line: index)] = $0
            }
        } else {
            words
        }
    }

    nonisolated static func isChip(_ kind: Centraid_Core_V1_RoomRichSpanKind) -> Bool {
        kind == .link || kind == .mention || kind == .missing || kind == .trashed
    }

    static let scheme = "centraid-rich"

    /// A line whose people mentions lead with a person glyph on the chip's tint: the glyph is an image
    /// inside the text, so the line is concatenated from runs that each keep their own colour.
    @MainActor
    static func text(
        _ spans: [Centraid_Core_V1_RoomRichSpan],
        strong: Bool,
        face: KitRichFace = .row,
        displayScale: CGFloat
    ) -> Text {
        var out = Text("")
        var run: [Centraid_Core_V1_RoomRichSpan] = []
        func flush() {
            if !run.isEmpty {
                out = out + Text(attributed(run, strong: strong, face: face))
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
        strong: Bool = false,
        face: KitRichFace = .row
    ) -> AttributedString {
        let semibold = face.semibold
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
                if span.bold || strong || span.kind == .web { run.font = semibold }
                run.inlinePresentationIntent = intent
                if span.strike {
                    run.strikethroughStyle = .single
                    run.foregroundColor = Surface.meta
                }
                if span.highlight { run.backgroundColor = Theme.adaptive("noteHighlight") }
                out += run
            }
        }
        return out
    }
}

private struct RichBodyType: ViewModifier {
    let face: KitRichFace

    func body(content: Content) -> some View {
        if face == .talk {
            content.kitScaledFont(KitRichFace.talkSize).lineSpacing(4)
        } else {
            content.kitType(.row)
        }
    }
}

enum KitRichFace: Equatable {
    static let talkSize: CGFloat = 18

    case row
    /// The model's own words in Chat, a step larger than a page's.
    case talk
    case cell(heading: Bool)

    var semibold: Font {
        let name = centraidTypeFaces["sans"]?[600] ?? "InstrumentSans-SemiBold"
        return switch self {
        case .row: .custom(name, size: CentraidScale.rowSize, relativeTo: .body)
        case .talk: .custom(name, size: Self.talkSize, relativeTo: .body)
        case .cell: .custom(name, size: NoteTableType.size, relativeTo: .subheadline)
        }
    }

    func type(_ scheme: ColorScheme, _ typeSize: DynamicTypeSize) -> CentraidResolvedType {
        switch self {
        case .row: Theme.resolve("kitRow", scheme, typeSize)
        case .talk: Self.talk(typeSize)
        case .cell(let heading): NoteTableType.resolve(heading: heading, typeSize)
        }
    }

    private static func talk(_ typeSize: DynamicTypeSize) -> CentraidResolvedType {
        let traits = UITraitCollection(preferredContentSizeCategory: min(typeSize, Theme.textSizeCap).contentSizeCategory)
        let font = UIFontMetrics(forTextStyle: .body).scaledFont(for: UIFont.centraid(talkSize), compatibleWith: traits)
        return CentraidResolvedType(font: font, lineHeight: font.lineHeight + 4)
    }
}

/// The words of one line or one cell. Words that hold a mention or a web address are laid out as views,
/// because a pill and a menu under one word are things a run of text cannot have.
struct KitRichWords: View {
    let spans: [Centraid_Core_V1_RoomRichSpan]
    var strong = false
    var face = KitRichFace.row
    var align = Centraid_Core_V1_RoomRichAlign.start
    var spokenLabel = ""
    let onTap: (String) -> Void

    @Environment(\.displayScale) private var displayScale

    private var alignment: (frame: Alignment, text: TextAlignment, share: CGFloat) {
        switch align {
        case .center: (.center, .center, 0.5)
        case .end: (.trailing, .trailing, 1)
        default: (.leading, .leading, 0)
        }
    }

    var body: some View {
        if spans.contains(where: { $0.kind == .web || KitRichText.isChip($0.kind) }) {
            RichChipFlow(spans: spans, strong: strong, face: face, share: alignment.share, spokenLabel: spokenLabel, onTap: onTap)
                .frame(maxWidth: .infinity, alignment: alignment.frame)
        } else {
            KitRichText.text(spans, strong: strong, face: face, displayScale: displayScale)
                .multilineTextAlignment(alignment.text)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: alignment.frame)
                .modifier(RoomOptionalA11y(label: spokenLabel))
        }
    }
}

private struct FlowLead: LayoutValueKey {
    static let defaultValue = false
}

/// The space a piece ends in, which may hang past the edge as a line's last space does.
private struct FlowHang: LayoutValueKey {
    static let defaultValue: CGFloat = 0
}

/// Words and pills wrapped together: a pill is a rounded view, which a run of text cannot be.
private struct RichFlowLayout: Layout {
    var gap: CGFloat
    var lineHeight: CGFloat
    var share: CGFloat = 0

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
            let lead = width.isFinite ? max(width - x, 0) * share : 0
            for item in row { points[item.index] = CGPoint(x: lead + item.x, y: y + ascent - item.baseline) }
            y += max(ascent + descent, lineHeight)
            row.removeAll()
        }
        for (index, subview) in subviews.enumerated() {
            let bound = ProposedViewSize(width: width.isFinite ? width : nil, height: nil)
            let size = subview.sizeThatFits(bound)
            let baseline = subview.dimensions(in: bound)[VerticalAlignment.firstTextBaseline]
            var before = row.isEmpty || !subview[FlowLead.self] ? 0 : gap
            if !row.isEmpty, x + before + size.width - subview[FlowHang.self] > width {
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
    let face: KitRichFace
    let share: CGFloat
    let spokenLabel: String
    let onTap: (String) -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.editProse) private var editProse

    private var spoken: String { spokenLabel.isEmpty ? spans.map(\.text).joined() : spokenLabel }

    private struct Item {
        var span: Centraid_Core_V1_RoomRichSpan
        var chip: Bool
        var lead: Bool
        var tail = NoteChipGlyph.pad
        /// The word runs on into the next one under one line, ground or strike.
        var joined = false
        var ends = false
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
            let runs = span.kind == .web || span.highlight || span.strike || span.kind == .code
            for (index, word) in words.enumerated() {
                let last = index == words.count - 1
                var piece = span
                piece.text = String(word) + (runs && !last ? "\u{00A0}" : "")
                let tight = out.last?.chip == true && word.first.map(NoteChipGlyph.closers.contains) == true
                if tight { out[out.count - 1].tail = NoteChipGlyph.tightPad }
                out.append(Item(span: piece, chip: false, lead: space && !tight, joined: runs && !last, ends: last))
                space = !last && !runs
            }
            if text.last?.isWhitespace == true { space = true }
        }
        return out
    }

    var body: some View {
        let type = face.type(scheme, typeSize)
        let gap = (" " as NSString).size(withAttributes: [.font: type.font]).width
        let flow = RichFlowLayout(gap: gap, lineHeight: type.lineHeight, share: share) {
            ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                Group {
                    if item.chip {
                        chip(item.span, tail: item.tail)
                    } else if item.span.kind == .web {
                        web(item)
                    } else {
                        let word = Text(KitRichText.attributed([item.span], strong: strong, face: face))
                        if let editProse {
                            word.onTapGesture(coordinateSpace: .named(ProsePlaces.space), perform: editProse)
                        } else {
                            word
                        }
                    }
                }
                .layoutValue(key: FlowLead.self, value: item.lead)
                .layoutValue(key: FlowHang.self, value: item.joined ? gap : 0)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(spoken)
        return spans.filter { !$0.selectorID.isEmpty }.reduce(AnyView(flow)) { view, span in
            let opens = AnyView(view.accessibilityAction(named: Text(span.text)) { onTap(span.selectorID) })
            return span.menu.sections.flatMap(\.items).filter { $0.selectorID != span.selectorID }.reduce(opens) { view, item in
                AnyView(view.accessibilityAction(named: Text("\(item.label), \(span.text)")) { onTap(item.selectorID) })
            }
        }
    }

    @ViewBuilder
    private func web(_ item: Item) -> some View {
        let word = HStack(alignment: .firstTextBaseline, spacing: NoteLinkGlyph.gap) {
            Text(KitRichText.attributed([item.span], strong: strong, face: face))
                .overlay(alignment: Alignment(horizontal: .leading, vertical: .firstTextBaseline)) {
                    Rectangle().fill(Surface.stroke).frame(height: 1).alignmentGuide(.firstTextBaseline) { _ in -2 }
                }
            if item.ends {
                CentraidIconView(iconKey: NoteLinkGlyph.icon, tint: Surface.meta, size: NoteLinkGlyph.size, grows: true)
                    .alignmentGuide(.firstTextBaseline) { $0[.bottom] - 1 }
            }
        }
        .contentShape(Rectangle())
        if item.span.selectorID.isEmpty {
            word
        } else {
            Button { onTap(item.span.selectorID) } label: { word }
                .buttonStyle(.plain)
                .accessibilityIdentifier(item.span.selectorID)
                .modifier(KitHoldMenu(menu: item.span.hasMenu ? item.span.menu : nil, onTap: onTap))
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
        let pill = HStack(spacing: 4) {
            if let glyph, span.kind != .missing, span.kind != .trashed {
                CentraidIconView(iconKey: glyph, tint: ink, size: 16)
            }
            Text(span.text).font(face.semibold).foregroundStyle(ink).lineLimit(1).truncationMode(.tail)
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
