import Foundation

struct NoteSpot: Hashable, Sendable {
    var part: Int
    var row = 0
    var column = 0
}

enum NoteCell {
    private static let bar = UInt16(ascii: "|")
    private static let slash = UInt16(ascii: "\\")

    static func written(_ words: String) -> String {
        words.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline)
            .joined(separator: " ")
            .replacingOccurrences(of: "|", with: "\\|")
    }

    static func writtenLength(_ words: String, upTo place: Int) -> Int {
        let units = words.utf16.prefix(max(place, 0))
        return units.count + units.filter { $0 == bar }.count
    }

    static func place(_ words: String, at written: Int) -> Int {
        var left = written
        var place = 0
        for unit in words.utf16 {
            left -= unit == bar ? 2 : 1
            guard left >= 0 else { break }
            place += 1
        }
        return place
    }
}

private extension UInt32 {
    func moved(_ grown: Int) -> UInt32 { UInt32(clamping: Int(self) + grown) }
}

private extension Centraid_Core_V1_RoomRichTable {
    mutating func move(_ grown: Int, after spot: NoteSpot? = nil) {
        for row in rows.indices {
            for column in rows[row].cells.indices {
                let here = spot.map { row == $0.row && column == $0.column } ?? false
                guard here || spot.map({ (row, column) > ($0.row, $0.column) }) ?? true else { continue }
                if !here { rows[row].cells[column].start = rows[row].cells[column].start.moved(grown) }
                rows[row].cells[column].end = rows[row].cells[column].end.moved(grown)
            }
        }
    }
}

private extension Centraid_Core_V1_RoomNotePart {
    mutating func move(_ grown: Int) {
        start = start.moved(grown)
        end = end.moved(grown)
        if hasCode {
            code.start = code.start.moved(grown)
            code.end = code.end.moved(grown)
        }
        if hasTable {
            var moved = table
            moved.move(grown)
            table = moved
        }
    }
}

struct NotePage: Equatable {
    private(set) var body: String
    private(set) var parts: [Centraid_Core_V1_RoomNotePart]

    init(_ editor: Centraid_Core_V1_RoomNoteEditor) {
        self.init(body: editor.body, parts: editor.parts)
    }

    init(body: String, parts: [Centraid_Core_V1_RoomNotePart]) {
        self.body = body
        self.parts = Self.whole(parts, of: body)
    }

    private static func whole(
        _ parts: [Centraid_Core_V1_RoomNotePart], of body: String
    ) -> [Centraid_Core_V1_RoomNotePart] {
        guard parts.isEmpty else { return parts }
        return [.with { $0.kind = .text; $0.end = UInt32(body.utf16.count) }]
    }

    var length: Int { body.utf16.count }

    func cell(_ spot: NoteSpot) -> Centraid_Core_V1_RoomRichCell? {
        guard parts.indices.contains(spot.part) else { return nil }
        let rows = parts[spot.part].table.rows
        guard rows.indices.contains(spot.row), rows[spot.row].cells.indices.contains(spot.column) else { return nil }
        return rows[spot.row].cells[spot.column]
    }

    func range(_ spot: NoteSpot) -> NSRange? {
        guard parts.indices.contains(spot.part) else { return nil }
        let part = parts[spot.part]
        let (start, end): (UInt32, UInt32)
        switch part.kind {
        case .table:
            guard let cell = cell(spot) else { return nil }
            (start, end) = (cell.start, cell.end)
        case .code: (start, end) = (part.code.start, part.code.end)
        case .picture: return nil
        default: (start, end) = (part.start, part.end)
        }
        let range = NSRange(location: Int(start), length: Int(end) - Int(start))
        return range.length >= 0 && NSMaxRange(range) <= length ? range : nil
    }

    func words(_ spot: NoteSpot) -> String {
        if let cell = cell(spot) { return cell.text }
        guard let range = range(spot) else { return "" }
        return (body as NSString).substring(with: range)
    }

    /// A row can be written with fewer cells than are drawn: the bars it lacks up to the cell at `spot`.
    private func bars(before spot: NoteSpot) -> String {
        guard kind(spot) == .table else { return "" }
        let cells = parts[spot.part].table.rows[spot.row].cells
        var column = spot.column
        while column > 0 {
            let start = Int(cells[column - 1].end)
            let between = NSRange(location: start, length: max(Int(cells[column].start) - start, 0))
            guard !(body as NSString).substring(with: between).contains("|") else { break }
            column -= 1
        }
        return String(repeating: " | ", count: spot.column - column)
    }

    mutating func write(_ words: String, at spot: NoteSpot) {
        guard let old = range(spot) else { return }
        let bars = bars(before: spot)
        let written = bars + (kind(spot) == .table ? NoteCell.written(words) : words)
        body = (body as NSString).replacingCharacters(in: old, with: written)
        let grown = written.utf16.count - old.length

        var part = parts[spot.part]
        part.end = part.end.moved(grown)
        switch part.kind {
        case .table:
            var table = part.table
            table.rows[spot.row].cells[spot.column].text = words
            table.rows[spot.row].cells[spot.column].spans = [.with { $0.text = NoteMarkup.drawn(words, caret: nil) }]
            table.move(grown, after: spot)
            table.rows[spot.row].cells[spot.column].start = UInt32(old.location + bars.utf16.count)
            part.table = table
        case .code:
            part.code.text = words
            part.code.end = part.code.end.moved(grown)
        default: break
        }
        parts[spot.part] = part
        guard grown != 0 else { return }
        for index in parts.indices.dropFirst(spot.part + 1) { parts[index].move(grown) }
    }

    /// The core leaves out the spaces around a cell, so the one being typed in keeps its own: a space just
    /// typed would vanish before the next letter.
    mutating func read(_ parts: [Centraid_Core_V1_RoomNotePart], writing spot: NoteSpot?) {
        let held = spot.flatMap { spot in cell(spot).map { (spot, $0) } }
        self.parts = Self.whole(parts, of: body)
        guard let (spot, before) = held, let read = cell(spot), read.text != before.text,
              before.start <= read.start, before.end >= read.end,
              read.text == before.text.trimmingCharacters(in: .whitespaces) else { return }
        self.parts[spot.part].table.rows[spot.row].cells[spot.column].text = before.text
        self.parts[spot.part].table.rows[spot.row].cells[spot.column].start = before.start
        self.parts[spot.part].table.rows[spot.row].cells[spot.column].end = before.end
    }

    func place(_ words: NSRange, in spot: NoteSpot) -> NSRange {
        guard let range = range(spot) else { return NSRange(location: length, length: 0) }
        guard let cell = cell(spot) else { return NSRange(location: range.location + words.location, length: words.length) }
        let start = NoteCell.writtenLength(cell.text, upTo: words.location)
        let end = NoteCell.writtenLength(cell.text, upTo: NSMaxRange(words))
        return NSRange(location: range.location + start, length: end - start)
    }

    func words(_ place: NSRange, in spot: NoteSpot) -> NSRange {
        guard let range = range(spot) else { return NSRange(location: 0, length: 0) }
        func within(_ at: Int) -> Int { min(max(at - range.location, 0), range.length) }
        var (start, end) = (within(place.location), within(NSMaxRange(place)))
        if let cell = cell(spot) {
            start = NoteCell.place(cell.text, at: start)
            end = NoteCell.place(cell.text, at: end)
        }
        return NSRange(location: start, length: end - start)
    }

    func place(_ tap: ProseTap, on line: Centraid_Core_V1_RoomRichLine) -> (spot: NoteSpot, line: Int, end: Int)? {
        guard let source = NoteCaret.line(Int(line.sourceLine), in: body as NSString) else { return nil }
        var spot = spot(at: source.location)
        if line.kind == .table || line.kind == .code {
            (spot.row, spot.column) = (tap.row, tap.column)
            return range(spot).map { (spot, 0, NSMaxRange($0)) }
        }
        let start = words(source, in: spot).location
        let above = (words(spot) as NSString).substring(to: start).filter(\.isNewline).count
        return range(spot) == nil ? nil : (spot, above, NSMaxRange(source))
    }

    /// Two empty cells can share a place, so `spot` stays when it still holds it.
    func spot(at place: Int, near spot: NoteSpot? = nil) -> NoteSpot {
        func holds(_ range: NSRange) -> Bool { range.location <= place && place <= NSMaxRange(range) }
        if let spot, let range = range(spot), holds(range) { return spot }
        let index = parts.lastIndex { Int($0.start) <= place } ?? 0
        guard parts[index].kind == .table else { return NoteSpot(part: index) }
        var nearest = NoteSpot(part: index)
        for (row, cells) in parts[index].table.rows.enumerated() {
            for (column, cell) in cells.cells.enumerated() where Int(cell.start) <= place {
                nearest = NoteSpot(part: index, row: row, column: column)
                if place <= Int(cell.end) { return nearest }
            }
        }
        return nearest
    }

    func kind(_ spot: NoteSpot) -> Centraid_Core_V1_RoomNotePartKind {
        parts.indices.contains(spot.part) ? parts[spot.part].kind : .text
    }

    func heading(_ spot: NoteSpot) -> String {
        spot.row > 0 ? cell(NoteSpot(part: spot.part, column: spot.column))?.text ?? "" : ""
    }

    func apart(before index: Int) -> Bool {
        let (above, below) = (NoteSpot(part: index - 1), NoteSpot(part: index))
        if kind(below) == .text { return ["", "\n"].contains(words(below).prefix(1)) }
        return kind(above) == .text && ["", "\n"].contains(words(above).suffix(1))
    }

    /// The empty line under a table is not deleted: without it the table would take the words as its next row.
    func joinsAbove(_ spot: NoteSpot, from place: Int) -> Bool {
        guard kind(spot) == .text, spot.part > 0 else { return false }
        guard place > 0 else { return true }
        let units = words(spot).utf16.prefix(2).map { $0 }
        let newline = UInt16(ascii: "\n")
        return place == 1 && parts[spot.part - 1].kind == .table && units.count == 2 && units[0] == newline && units[1] != newline
    }

    /// Whether the Return just typed at `caret` in what were `words` may be one the core answers by closing
    /// a new code block or leaving this one.
    func opensOrLeavesCode(_ spot: NoteSpot, words: String, caret: Int) -> Bool {
        let now = self.words(spot) as NSString
        guard caret > 0, now.length == words.utf16.count + 1, now.character(at: caret - 1) == 10 else { return false }
        let line = now.substring(with: now.lineRange(for: NSRange(location: caret - 1, length: 0)))
        let typed = line.trimmingCharacters(in: .whitespacesAndNewlines)
        return kind(spot) == .code ? typed.isEmpty : kind(spot) == .text && (typed.hasPrefix("```") || typed.hasPrefix("~~~"))
    }

    var endsInWords: Bool { parts.last?.kind == .text }

    var end: Int { Int(parts.last { $0.kind == .text }?.end ?? UInt32(length)) }
}
