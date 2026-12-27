import CoreGraphics

struct PhotoGridWindow: Equatable, Sendable {
    struct Row: Equatable, Sendable, Identifiable {
        let id: String
        let heading: String
        let note: Bool
        let date: String
        let items: [PhotoSquareItem]
        let indices: Range<Int>
    }

    let rows: [Row]
    let loaded: Range<Int>
    let total: Int
    let windowed: Bool
    let zoom: Centraid_Core_V1_RoomPhotoZoom
    let pitch: CGFloat
    private let rowForID: [String: Int]
    private let rowForTile: [Int]

    init(
        sections: [PhotoSectionLayout] = [],
        total: Int = 0,
        newer: Int? = nil,
        zoom: Centraid_Core_V1_RoomPhotoZoom = .all
    ) {
        let count = sections.reduce(0) { $0 + $1.rows.reduce(0) { $0 + $1.items.count } }
        self.total = max(total, count)
        let end = max(count, self.total - max(0, newer ?? 0))
        loaded = (end - count)..<end
        self.zoom = zoom
        windowed = newer != nil
        var rows: [Row] = []
        var indices: [String: Int] = [:]
        var positions: [Int] = []
        for section in sections {
            for (index, row) in section.rows.enumerated() {
                guard let first = row.items.first else { continue }
                let start = end - count + positions.count
                let id = "photo-row-\(first.id)"
                indices[id] = rows.count
                positions.append(contentsOf: repeatElement(rows.count, count: row.items.count))
                rows.append(Row(
                    id: id,
                    heading: index == 0 ? section.heading : "",
                    note: section.note,
                    date: section.date,
                    items: row.items,
                    indices: start..<(start + row.items.count)
                ))
            }
        }
        self.rows = rows
        rowForID = indices
        rowForTile = positions
        pitch = (rows.first?.items.first?.side ?? 0) + PhotoGridMath.tileGap
    }

    var uniform: Bool { zoom == .all && (windowed || loaded.count < total) }
    private var columns: Int { PhotoGridMath.columns(for: zoom) }
    private var lineCount: Int { (total + columns - 1) / columns }

    var trailingHeight: CGFloat {
        uniform ? CGFloat((total - loaded.upperBound) / columns) * pitch : 0
    }

    var leadingHeight: CGFloat {
        uniform ? max(0, CGFloat(lineCount - rows.count) * pitch - trailingHeight) : 0
    }

    func needsScrubber(contentHeight: CGFloat, viewport: CGFloat) -> Bool {
        loaded.count < total || contentHeight > viewport
    }

    func row(containing index: Int) -> Row? {
        guard loaded.contains(index) else { return nil }
        return rows[rowForTile[index - loaded.lowerBound]]
    }

    func restoring(_ anchor: Row) -> Row? {
        guard let id = anchor.items.first?.id else { return nil }
        return rows.first { row in row.items.contains { $0.id == id } }
            ?? row(containing: anchor.indices.lowerBound)
    }

    func visibleRange(top: CGFloat, inset: CGFloat, height: CGFloat) -> Range<Int>? {
        guard uniform, total > 0, pitch > 0 else { return nil }
        let first = min(lineCount - 1, max(0, Int(((inset - top) / pitch).rounded(.down))))
        let end = min(lineCount, max(first + 1, Int(((height - top) / pitch).rounded(.up))))
        return max(0, total - (lineCount - first) * columns)..<(total - (lineCount - end) * columns)
    }

    func visibleRange(tops: [String: CGFloat], inset: CGFloat, height: CGFloat) -> Range<Int>? {
        var first = Int.max
        var last = 0
        for (id, top) in tops where top < height && top + pitch > inset {
            guard let index = rowForID[id] else { continue }
            let range = rows[index].indices
            first = min(first, range.lowerBound)
            last = max(last, range.upperBound)
        }
        return first < last ? first..<last : nil
    }

    func request(for visible: Range<Int>) -> Int? {
        guard windowed, !visible.isEmpty, !loaded.isEmpty, loaded.count < total else { return nil }
        let margin = max(0, min(40, (loaded.count - visible.count) / 3))
        let older = loaded.lowerBound > 0 && visible.lowerBound <= loaded.lowerBound + margin
        let newer = loaded.upperBound < total && visible.upperBound >= loaded.upperBound - margin
        let target = min(total - 1, max(0, visible.lowerBound + visible.count / 2))
        let middle = loaded.upperBound - loaded.count / 2
        let alignment = PhotoGridMath.columns(for: .all)
        guard (older && target < middle - alignment) || (newer && target >= middle) else { return nil }
        return target
    }

    func scrub(to index: Int) -> Centraid_Core_V1_RoomPhotoScrubbed {
        var request = Centraid_Core_V1_RoomPhotoScrubbed()
        request.position = UInt32(clamping: max(total - max(index, 0), 1))
        request.windowed = true
        return request
    }
}

/// The first layout after a jump can report the previous offset in the new page.
/// Wait for the destination before interpreting those rows as a paging gesture.
enum PhotoViewportRestore {
    case initial
    case row(Range<Int>)
    case tracking

    var trackingScroll: Bool {
        if case .tracking = self { return true }
        return false
    }

    mutating func accepts(_ visible: Range<Int>, loaded: Range<Int>) -> Bool {
        switch self {
        case .tracking: return true
        case .initial:
            guard visible.overlaps(loaded) else { return false }
        case .row(let target):
            guard visible.overlaps(target.overlaps(loaded) ? target : loaded) else { return false }
        }
        self = .tracking
        return true
    }
}

struct PhotoWindowRequest {
    private(set) var inFlight = false
    private var latest: Range<Int>?

    mutating func begin() -> Bool {
        guard !inFlight else { return false }
        inFlight = true
        return true
    }

    mutating func observe(_ visible: Range<Int>) {
        if inFlight { latest = visible }
    }

    mutating func finish(from before: PhotoGridWindow, to after: PhotoGridWindow) -> Range<Int>? {
        guard before.loaded != after.loaded || before.windowed != after.windowed else { return nil }
        defer { self = PhotoWindowRequest() }
        guard before.uniform, after.uniform, before.total == after.total else { return nil }
        return latest
    }
}
