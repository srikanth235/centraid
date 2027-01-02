import SwiftUI
import UIKit

enum NoteTableType {
    static let size = CentraidScale.actionSize
    static let inset: CGFloat = 12
    static let radius: CGFloat = 12
    static let measure: CGFloat = 168

    static func resolve(heading: Bool, _ typeSize: DynamicTypeSize) -> CentraidResolvedType {
        let base = Theme.face(for: CentraidTypeStyle(family: "sans", fontSize: size, lineHeight: 20, weight: heading ? 600 : 400))
        let traits = UITraitCollection(preferredContentSizeCategory: min(typeSize, Theme.textSizeCap).contentSizeCategory)
        let font = UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: base, compatibleWith: traits)
        return CentraidResolvedType(font: font, lineHeight: 20 * font.pointSize / size)
    }

    static func rise(_ type: CentraidResolvedType) -> CGFloat {
        max(10, (CentraidGeometry.targetMinCoarse - type.lineHeight) / 2)
    }
}

enum NoteTableWidths {
    static func fit(ideal: [CGFloat], least: [CGFloat], in room: CGFloat) -> [CGFloat] {
        let wanted = ideal.reduce(0, +)
        let needed = least.reduce(0, +)
        guard !ideal.isEmpty else { return [] }
        if wanted <= room {
            let spare = (room - wanted) / CGFloat(ideal.count)
            return ideal.map { $0 + spare }
        }
        guard needed <= room else { return ideal }
        func capped(_ cap: CGFloat) -> [CGFloat] { zip(ideal, least).map { min($0, max($1, cap)) } }
        var (low, high) = (CGFloat(0), ideal.max() ?? 0)
        for _ in 0 ..< 20 {
            let middle = (low + high) / 2
            if capped(middle).reduce(0, +) > room { high = middle } else { low = middle }
        }
        return capped(low)
    }
}

@MainActor
final class NoteCellMeasure {
    private struct Words: Hashable {
        let text: String
        let strong: Bool
    }

    private var sizes: [Words: (ideal: CGFloat, least: CGFloat)] = [:]
    private var typeSize: DynamicTypeSize?
    private(set) var measured = 0

    func columns(
        _ table: Centraid_Core_V1_RoomRichTable, writing: NoteSpot?, _ written: String, _ typeSize: DynamicTypeSize
    ) -> (ideal: [CGFloat], least: [CGFloat]) {
        if self.typeSize != typeSize || sizes.count > 4_000 {
            self.typeSize = typeSize
            sizes = [:]
        }
        let scale = NoteTableType.resolve(heading: false, typeSize).font.pointSize / NoteTableType.size
        let longest = NoteTableType.measure * scale
        var ideal = [CGFloat](repeating: 0, count: table.aligns.count)
        var least = ideal
        for (row, cells) in table.rows.enumerated() {
            for (column, cell) in cells.cells.enumerated() where column < ideal.count {
                let live = writing.map { $0.row == row && $0.column == column } ?? false
                let words = live ? written : cell.spans.map(\.text).joined()
                let strong = row == 0 || !live && cell.spans.contains { $0.bold || $0.kind == .web || KitRichText.isChip($0.kind) }
                let size = size(Words(text: words, strong: strong))
                let extra = live ? 0 : cell.spans.map(Self.extra).reduce(0, +)
                let word = min(size.least + extra, longest)
                ideal[column] = max(ideal[column], min(size.ideal + extra, max(NoteTableType.measure, word)))
                least[column] = max(least[column], word)
            }
        }
        let floor = CentraidGeometry.targetMinCoarse - 2 * NoteTableType.inset
        let inset = 2 * NoteTableType.inset
        return (ideal.map { ceil(max($0, floor)) + inset + 1 }, least.map { ceil(max($0, floor)) + inset + 1 })
    }

    private static func extra(_ span: Centraid_Core_V1_RoomRichSpan) -> CGFloat {
        if span.kind == .web { return NoteLinkGlyph.size + NoteLinkGlyph.gap }
        return KitRichText.isChip(span.kind) ? 2 * NoteChipGlyph.pad + NoteChipGlyph.room : 0
    }

    private func size(_ words: Words) -> (ideal: CGFloat, least: CGFloat) {
        if let known = sizes[words] { return known }
        measured += 1
        let font = NoteTableType.resolve(heading: words.strong, typeSize ?? .large).font
        func width(_ text: Substring) -> CGFloat { (String(text) as NSString).size(withAttributes: [.font: font]).width }
        let size = (
            ideal: width(Substring(words.text)),
            least: words.text.split(whereSeparator: \.isWhitespace).map(width).max() ?? 0
        )
        sizes[words] = size
        return size
    }
}

private struct WritingCell: LayoutValueKey {
    static let defaultValue: NoteSpot? = nil
}

private struct RichTableLayout: Layout {
    let columns: Int
    let ideal: [CGFloat]
    let least: [CGFloat]

    struct Cache {
        var room: CGFloat?
        var widths: [CGFloat] = []
        var heights: [CGFloat] = []
    }

    func makeCache(subviews: Subviews) -> Cache { Cache() }
    func updateCache(_ cache: inout Cache, subviews: Subviews) { cache = Cache() }

    private func measure(_ room: CGFloat, _ subviews: Subviews, _ cache: inout Cache) {
        guard cache.room != room, columns > 0 else { return }
        cache.room = room
        cache.widths = NoteTableWidths.fit(ideal: ideal, least: least, in: room)
        let editor = subviews.first { $0[WritingCell.self] != nil }
        let written = editor?[WritingCell.self]
        let cells = subviews.count - (editor == nil ? 0 : 1)
        cache.heights = [CGFloat](repeating: 0, count: cells / columns)
        for index in 0 ..< cells / columns * columns {
            let (row, column) = (index / columns, index % columns)
            let here = written?.row == row && written?.column == column
            let cell = here ? editor ?? subviews[index] : subviews[index]
            let height = cell.sizeThatFits(ProposedViewSize(width: cache.widths[column], height: nil)).height
            cache.heights[row] = max(cache.heights[row], height)
        }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) -> CGSize {
        measure(proposal.replacingUnspecifiedDimensions(by: CGSize(width: ideal.reduce(0, +), height: 0)).width, subviews, &cache)
        return CGSize(width: cache.widths.reduce(0, +), height: cache.heights.reduce(0, +))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) {
        measure(bounds.width, subviews, &cache)
        func place(_ view: LayoutSubview, _ row: Int, _ column: Int) {
            guard cache.heights.indices.contains(row), cache.widths.indices.contains(column) else { return }
            view.place(
                at: CGPoint(
                    x: bounds.minX + cache.widths.prefix(column).reduce(0, +),
                    y: bounds.minY + cache.heights.prefix(row).reduce(0, +)
                ),
                proposal: ProposedViewSize(width: cache.widths[column], height: cache.heights[row])
            )
        }
        for (index, view) in subviews.enumerated() {
            if let spot = view[WritingCell.self] {
                place(view, spot.row, spot.column)
            } else if columns > 0 {
                place(view, index / columns, index % columns)
            }
        }
    }
}

private struct TableBleedKey: EnvironmentKey {
    static let defaultValue: CGFloat = 0
}

extension EnvironmentValues {
    var tableBleed: CGFloat {
        get { self[TableBleedKey.self] }
        set { self[TableBleedKey.self] = newValue }
    }
}

/// One editor stands over the cell with the caret and moves with it, so the keyboard stays up and the other
/// cells are not styled again.
struct KitRichTable<Editor: View>: View {
    let table: Centraid_Core_V1_RoomRichTable
    var line: Int?
    var places: ProsePlaces?
    var spot: NoteSpot?
    var writes = false
    var written = ""
    let onTap: (String) -> Void
    var onCell: ((NoteSpot, CGPoint) -> Void)?
    @ViewBuilder let editor: () -> Editor

    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.appAccent) private var accent
    @Environment(\.tableBleed) private var bleed
    @State private var measure = NoteCellMeasure()

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: NoteTableType.radius, style: .continuous) }

    var body: some View {
        let columns = measure.columns(table, writing: writes ? spot : nil, written, typeSize)
        ScrollView(.horizontal, showsIndicators: false) {
            RichTableLayout(columns: table.aligns.count, ideal: columns.ideal, least: columns.least) {
                ForEach(table.rows.indices, id: \.self) { row in
                    ForEach(table.rows[row].cells.indices, id: \.self) { column in
                        cell(row, column)
                    }
                }
                if let spot {
                    editor()
                        .padding(.horizontal, NoteTableType.inset)
                        .padding(.vertical, NoteTableType.rise(NoteTableType.resolve(heading: spot.row == 0, typeSize)))
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                        .overlay { ring(spot).strokeBorder(accent.fill, lineWidth: 2).allowsHitTesting(false) }
                        .opacity(writes ? 1 : 0)
                        .allowsHitTesting(writes)
                        .accessibilityHidden(!writes)
                        .layoutValue(key: WritingCell.self, value: spot)
                }
            }
            .background(Surface.card, in: shape)
            .overlay { shape.strokeBorder(Surface.border, lineWidth: 1).allowsHitTesting(false) }
            .clipShape(shape)
            .containerRelativeFrame(.horizontal, alignment: .leading) { room, _ in
                NoteTableWidths.fit(ideal: columns.ideal, least: columns.least, in: room).reduce(0, +)
            }
        }
        .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
        .scrollClipDisabled(bleed > 0)
        .mask { Rectangle().padding(.horizontal, -bleed) }
    }

    private func ring(_ spot: NoteSpot) -> UnevenRoundedRectangle {
        let (top, bottom) = (spot.row == 0, spot.row == table.rows.count - 1)
        let (left, right) = (spot.column == 0, spot.column == table.aligns.count - 1)
        let radius = NoteTableType.radius - 1
        return UnevenRoundedRectangle(
            topLeadingRadius: top && left ? radius : 0, bottomLeadingRadius: bottom && left ? radius : 0,
            bottomTrailingRadius: bottom && right ? radius : 0, topTrailingRadius: top && right ? radius : 0,
            style: .continuous
        )
    }

    private func cell(_ row: Int, _ column: Int) -> some View {
        let heading = table.rows.first.flatMap { $0.cells.indices.contains(column) ? $0.cells[column] : nil }
        let covered = writes && spot?.row == row && spot?.column == column
        let here = NoteSpot(part: spot?.part ?? 0, row: row, column: column)
        return RichTableCell(
            spans: table.rows[row].cells[column].spans,
            heading: row > 0 ? heading?.spans.map(\.text).joined() ?? "" : "",
            top: row == 0, last: row == table.rows.count - 1, first: column == 0,
            align: table.aligns.indices.contains(column) ? table.aligns[column] : .start,
            covered: covered, writable: onCell != nil, typeSize: typeSize,
            frame: { frame in
                if let line { places?.frames[ProseSpot(line: line, row: row, column: column)] = frame }
            },
            onTap: onTap, onCell: { onCell?(here, $0) }
        )
        .equatable()
    }
}

extension KitRichTable where Editor == EmptyView {
    init(
        table: Centraid_Core_V1_RoomRichTable, line: Int? = nil, places: ProsePlaces? = nil, onTap: @escaping (String) -> Void
    ) {
        self.init(table: table, line: line, places: places, onTap: onTap) { EmptyView() }
    }
}

private struct RichTableCell: View, Equatable {
    let spans: [Centraid_Core_V1_RoomRichSpan]
    let heading: String
    let top: Bool
    let last: Bool
    let first: Bool
    let align: Centraid_Core_V1_RoomRichAlign
    let covered: Bool
    let writable: Bool
    let typeSize: DynamicTypeSize
    let frame: (CGRect) -> Void
    let onTap: (String) -> Void
    let onCell: (CGPoint) -> Void

    nonisolated static func == (a: Self, b: Self) -> Bool {
        a.spans == b.spans && a.heading == b.heading && a.top == b.top && a.last == b.last && a.first == b.first
            && a.align == b.align && a.covered == b.covered && a.writable == b.writable && a.typeSize == b.typeSize
    }

    private var spoken: String {
        [heading, spans.map(\.text).joined()].filter { !$0.isEmpty }.joined(separator: ", ")
    }

    var body: some View {
        let type = NoteTableType.resolve(heading: top, typeSize)
        let rise = NoteTableType.rise(type)
        let words = KitRichWords(spans: spans, face: .cell(heading: top), align: align, spokenLabel: spoken, onTap: onTap)
            .modifier(NoteCellType(type: type, heading: top))
            .foregroundStyle(Surface.ink)
            .frame(minHeight: type.lineHeight, alignment: .top)
            .allowsHitTesting(!writable)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(ProsePlaces.space)) } action: { frame($0) }
            .opacity(covered ? 0 : 1)
            .padding(.horizontal, NoteTableType.inset)
            .padding(.vertical, rise)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            .overlay(alignment: .leading) {
                if !first { Rectangle().fill(Surface.line).frame(width: 1) }
            }
            .overlay(alignment: .bottom) {
                if !last { Rectangle().fill(top ? Surface.border : Surface.line).frame(height: 1) }
            }
            .contentShape(Rectangle())
            .accessibilityHidden(covered)
            .accessibilityAddTraits(top ? .isHeader : [])
        if writable {
            words
                .onTapGesture { onCell(CGPoint(x: $0.x - NoteTableType.inset, y: $0.y - rise)) }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(spoken)
                .accessibilityAddTraits(.isButton)
                .accessibilityAction { onCell(CGPoint(x: CGFloat.greatestFiniteMagnitude, y: 0)) }
        } else {
            words
        }
    }
}

private struct NoteCellType: ViewModifier {
    let type: CentraidResolvedType
    let heading: Bool

    func body(content: Content) -> some View {
        let delta = max(0, type.lineHeight - type.font.lineHeight)
        content
            .font(.custom(centraidTypeFaces["sans"]?[heading ? 600 : 400] ?? type.font.fontName, size: NoteTableType.size, relativeTo: .subheadline))
            .lineSpacing(delta)
            .padding(.vertical, delta / 2)
    }
}
