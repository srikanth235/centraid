import Foundation

/// Where a mention (`[[Title]]`, `@name`) stands in a note. A `#tag` typed in the words stays words: its
/// one chip is in the note's row of tags.
enum NoteMentionSpans {
    private static let patterns: [NSRegularExpression] = [
        #"\[\[[^\]]+\]\]"#,
        #"(?<=^|\s)@[\p{L}\p{N}_.-]+"#,
    ].compactMap { try? NSRegularExpression(pattern: $0, options: [.anchorsMatchLines]) }

    static func ranges(in text: String) -> [NSRange] {
        let whole = NSRange(location: 0, length: (text as NSString).length)
        return patterns.flatMap { $0.matches(in: text, range: whole).map(\.range) }
    }
}

/// What the editor draws over the markdown it holds: the vault text stays markdown, and the markup
/// of each token is hidden until the caret is inside that token.
struct NoteMarkupPlan: Equatable {
    struct Check: Equatable {
        let line: NSRange
        let indent: Int
        let prefix: NSRange
        let checked: Bool
    }

    struct ListItem: Equatable {
        let line: NSRange
        let indent: NSRange
        let marker: NSRange
    }

    struct Link: Equatable {
        let range: NSRange
        let lastDrawn: Int?
    }

    var hidden: [NSRange] = []
    var chips: [NSRange] = []
    var bold: [NSRange] = []
    var italic: [NSRange] = []
    var strike: [NSRange] = []
    var highlight: [NSRange] = []
    var code: [NSRange] = []
    var links: [Link] = []
    var headings: [NSRange] = []
    var checks: [Check] = []
    var lists: [ListItem] = []
}

/// A run of words between its marks, `range` with the first `open` and the last `close` units being the marks.
struct NoteToken: Equatable {
    enum Kind: Equatable {
        case bold, italic, strike, highlight, code, wiki, link, address
    }

    let kind: Kind
    let range: NSRange
    let open: Int
    let close: Int

    func holds(_ place: NSRange) -> Bool { range.location <= place.location && NSMaxRange(place) <= NSMaxRange(range) }
    func reaches(_ caret: NSRange) -> Bool { caret.location <= NSMaxRange(range) && NSMaxRange(caret) >= range.location }
}

extension UInt16 {
    init(ascii scalar: Unicode.Scalar) { self.init(UInt8(ascii: scalar)) }
}

/// The marks inside one line, read by the rules of `crates/vault/src/rich_text.rs`, so the words look the
/// same while they are written.
struct NoteInlineReader {
    private let text: [UInt16]
    private(set) var tokens: [NoteToken] = []
    /// Where the line's last `](` stands: a `[` after it opens no link.
    private var lastLink = -1

    static func tokens(in words: String) -> [NoteToken] {
        var reader = NoteInlineReader(text: Array(words.utf16))
        var start = 0
        for at in 0 ... reader.text.count where at == reader.text.count || reader.text[at] == newline {
            reader.lastLink = (start ..< at).last { reader.text[$0] == paren && $0 > start && reader.text[$0 - 1] == closes } ?? -1
            reader.read(start, at, [])
            start = at + 1
        }
        return reader.tokens
    }

    private init(text: [UInt16]) { self.text = text }

    private static let newline = UInt16(ascii: "\n")
    private static let star = UInt16(ascii: "*")
    private static let tilde = UInt16(ascii: "~")
    private static let equals = UInt16(ascii: "=")
    private static let tick = UInt16(ascii: "`")
    private static let opens = UInt16(ascii: "[")
    private static let closes = UInt16(ascii: "]")
    private static let paren = UInt16(ascii: "(")
    private static let parenEnd = UInt16(ascii: ")")
    private static let escape = UInt16(ascii: "\\")
    private static let schemes = ["http:", "https:", "mailto:", "tel:"].map { Array($0.utf16) }
    private static let bare = ["http://", "https://", "www."].map { Array($0.utf16) }

    private mutating func read(_ from: Int, _ to: Int, _ inside: [NoteToken.Kind]) {
        var at = from
        while at < to {
            at = token(at, from, to, inside) ?? at + 1
        }
    }

    private mutating func token(_ at: Int, _ from: Int, _ to: Int, _ inside: [NoteToken.Kind]) -> Int? {
        switch text[at] {
        case Self.opens: return wiki(at, to) ?? link(at, to)
        case Self.tick: return code(at, to)
        case Self.star:
            let double = at + 1 < to && text[at + 1] == Self.star
            if double {
                return inside.contains(.bold) ? nil : marked(at, from, to, 2, .bold, inside)
            }
            return inside.contains(.italic) ? nil : marked(at, from, to, 1, .italic, inside)
        case Self.tilde, Self.equals:
            let kind: NoteToken.Kind = text[at] == Self.tilde ? .strike : .highlight
            guard at + 1 < to, text[at + 1] == text[at], !inside.contains(kind),
                  at + 2 >= to || text[at + 2] != text[at] else { return nil }
            return marked(at, from, to, 2, kind, inside)
        case UInt16(ascii: "h"), UInt16(ascii: "w"), UInt16(ascii: "H"), UInt16(ascii: "W"): return address(at, from, to)
        default: return nil
        }
    }

    private mutating func wiki(_ at: Int, _ to: Int) -> Int? {
        guard at + 1 < to, text[at + 1] == Self.opens else { return nil }
        var close = at + 2
        while close + 1 < to, !(text[close] == Self.closes && text[close + 1] == Self.closes) {
            if text[close] == Self.opens, text[close + 1] == Self.opens { return nil }
            close += 1
        }
        guard close + 1 < to, text[(at + 2) ..< close].contains(where: { !Self.isSpace($0) }) else { return nil }
        return add(.wiki, at, close + 2, 2, 2)
    }

    private mutating func code(_ at: Int, _ to: Int) -> Int? {
        guard let close = text[(at + 1) ..< to].firstIndex(of: Self.tick), close > at + 1 else { return nil }
        return add(.code, at, close + 1, 1, 1)
    }

    private mutating func link(_ at: Int, _ to: Int) -> Int? {
        guard at < lastLink, let close = bracketEnd(at, to), close + 1 < to, text[close + 1] == Self.paren,
              text[(at + 1) ..< close].contains(where: { !Self.isSpace($0) }), let end = parenEnd(close + 2, to),
              isAddress(close + 2, end) else { return nil }
        return add(.link, at, end + 1, 1, end + 1 - close)
    }

    private func bracketEnd(_ at: Int, _ to: Int) -> Int? {
        var depth = 0
        var escaped = false
        for index in at ..< to {
            if escaped {
                escaped = false
            } else if text[index] == Self.escape {
                escaped = true
            } else if text[index] == Self.opens {
                depth += 1
            } else if text[index] == Self.closes {
                depth -= 1
                if depth == 0 { return index }
            }
        }
        return nil
    }

    private func parenEnd(_ from: Int, _ to: Int) -> Int? {
        var depth = 0
        for index in from ..< to {
            if Self.isSpace(text[index]) { return nil }
            if text[index] == Self.paren { depth += 1 }
            if text[index] == Self.parenEnd {
                if depth == 0 { return index }
                depth -= 1
            }
        }
        return nil
    }

    private func isAddress(_ from: Int, _ to: Int) -> Bool {
        guard let scheme = Self.schemes.first(where: { starts($0, from, to) }) else { return false }
        let rest = text[(from + scheme.count) ..< to]
        guard rest.contains(where: { $0 != Self.slash }) else { return false }
        return scheme.first == UInt16(ascii: "t") || !(rest.first.map(Self.isDigit) ?? false)
    }

    private mutating func address(_ at: Int, _ from: Int, _ to: Int) -> Int? {
        if at > from, Self.isWord(text[at - 1]) { return nil }
        guard let lead = Self.bare.first(where: { starts($0, at, to) }) else { return nil }
        let host = at + lead.count
        var end = host
        while end < to, !Self.isSpace(text[end]), !Self.stops.contains(text[end]) { end += 1 }
        while end > host, Self.trailing.contains(text[end - 1]) || closesNothing(at, end) { end -= 1 }
        guard end > host, Self.isWord(text[host]), lead.count > 4 || text[host ..< end].contains(Self.dot) else { return nil }
        return add(.address, at, end, 0, 0)
    }

    private func closesNothing(_ at: Int, _ end: Int) -> Bool {
        let close = text[end - 1]
        guard close == Self.parenEnd || close == Self.closes else { return false }
        let open = close == Self.parenEnd ? Self.paren : Self.opens
        var depth = 0
        for unit in text[at ..< end] {
            if unit == open { depth += 1 }
            if unit == close { depth -= 1 }
        }
        return depth < 0
    }

    private static let slash = UInt16(ascii: "/")
    private static let dot = UInt16(ascii: ".")
    private static let stops = Set("<>\"`".utf16)
    private static let trailing = Set(".,;:!?'*".utf16)

    private mutating func marked(
        _ at: Int, _ from: Int, _ to: Int, _ width: Int, _ kind: NoteToken.Kind, _ inside: [NoteToken.Kind]
    ) -> Int? {
        let mark = text[at]
        let start = at + width
        guard at == from || !Self.isWord(text[at - 1]), start < to, !Self.isSpace(text[start]) else { return nil }
        var search = start
        while var close = next(mark, width, search, to) {
            if width == 2 {
                var run = close
                while run < to, text[run] == mark { run += 1 }
                close = run - width
            }
            let after = close + width
            if close > start, !Self.isSpace(text[close - 1]),
               after == to || !Self.isWord(text[after]) && (width == 2 || text[after] != mark) {
                _ = add(kind, at, after, width, width)
                read(start, close, inside + [kind])
                return after
            }
            search = after
        }
        return nil
    }

    private func next(_ mark: UInt16, _ width: Int, _ from: Int, _ to: Int) -> Int? {
        guard from + width <= to else { return nil }
        return (from ... to - width).first { text[$0] == mark && (width == 1 || text[$0 + 1] == mark) }
    }

    private mutating func add(_ kind: NoteToken.Kind, _ start: Int, _ end: Int, _ open: Int, _ close: Int) -> Int {
        tokens.append(NoteToken(kind: kind, range: NSRange(location: start, length: end - start), open: open, close: close))
        return end
    }

    private func starts(_ lead: [UInt16], _ at: Int, _ to: Int) -> Bool {
        at + lead.count <= to && zip(lead, text[at...]).allSatisfy { $0 == Self.lowercased($1) }
    }

    private static func lowercased(_ unit: UInt16) -> UInt16 {
        let capitals = UInt16(ascii: "A") ... UInt16(ascii: "Z")
        return capitals.contains(unit) ? unit + 32 : unit
    }

    private static func isWord(_ unit: UInt16) -> Bool {
        Unicode.Scalar(unit).map { $0.properties.isAlphabetic || $0.properties.numericType != nil } ?? false
    }

    private static func isDigit(_ unit: UInt16) -> Bool { unit >= UInt16(ascii: "0") && unit <= UInt16(ascii: "9") }

    private static func isSpace(_ unit: UInt16) -> Bool {
        Unicode.Scalar(unit)?.properties.isWhitespace ?? false
    }
}

enum NoteMarkup {
    private static func regex(_ pattern: String) -> NSRegularExpression {
        // swiftlint:disable:next force_try
        try! NSRegularExpression(pattern: pattern, options: [.anchorsMatchLines])
    }

    private static let heading = regex(#"^(#{1,3} )[^\n]*"#)
    private static let check = regex(#"^( *)[-*+] \[( |x|X)\](?: |$)"#)
    private static let list = regex(#"^( *)([-*+]|\d{1,9}\.) (?!\[[ xX]\](?: |$))"#)

    /// `caret` is nil while the words are not the ones being written, and no mark shows. A cell has no lines of its own.
    static func plan(for text: String, caret: NSRange?, lines: Bool = true) -> NoteMarkupPlan {
        let whole = NSRange(location: 0, length: (text as NSString).length)
        var plan = NoteMarkupPlan()
        let tokens = NoteInlineReader.tokens(in: text)
        for token in tokens {
            let hides = caret.map { !token.reaches($0) } ?? true
            if hides, token.open + token.close > 0 {
                plan.hidden.append(NSRange(location: token.range.location, length: token.open))
                plan.hidden.append(NSRange(location: NSMaxRange(token.range) - token.close, length: token.close))
            }
            switch token.kind {
            case .bold: plan.bold.append(token.range)
            case .italic: plan.italic.append(token.range)
            case .strike: plan.strike.append(token.range)
            case .highlight: plan.highlight.append(token.range)
            case .code: plan.code.append(token.range)
            case .wiki: plan.chips.append(token.range)
            case .link, .address: plan.links.append(.init(range: token.range, lastDrawn: hides ? NSMaxRange(token.range) - token.close - 1 : nil))
            }
        }
        plan.chips += NoteMentionSpans.ranges(in: text).filter { range in
            !tokens.contains { [.wiki, .code, .link, .address].contains($0.kind) && NSIntersectionRange($0.range, range).length > 0 }
        }
        guard lines else { return plan }

        let source = text as NSString
        for match in heading.matches(in: text, range: whole) {
            let line = source.lineRange(for: match.range)
            plan.headings.append(line)
            let reached = caret.map { $0.location <= NSMaxRange(match.range) && NSMaxRange($0) >= match.range.location } ?? false
            if !reached { plan.hidden.append(match.range(at: 1)) }
        }
        for match in check.matches(in: text, range: whole) {
            let revealed = caret.map { $0.location > match.range.location && $0.location < NSMaxRange(match.range) } ?? false
            if revealed { continue }
            plan.hidden.append(match.range)
            plan.checks.append(.init(
                line: source.lineRange(for: match.range), indent: match.range(at: 1).length, prefix: match.range,
                checked: source.substring(with: match.range(at: 2)) != " "
            ))
        }
        plan.lists = list.matches(in: text, range: whole).map {
            .init(line: source.lineRange(for: $0.range), indent: $0.range(at: 1), marker: $0.range(at: 2))
        }
        return plan
    }

    static func drawn(_ text: String, caret: NSRange?) -> String {
        let shown = NSMutableString(string: text)
        for range in plan(for: text, caret: caret, lines: false).hidden.sorted(by: { $0.location > $1.location }) {
            shown.deleteCharacters(in: range)
        }
        return shown as String
    }

    /// The text with the box on `line` flipped, `- [ ] ` to `- [x] ` and back.
    static func toggled(_ text: String, prefixAt location: Int) -> String? {
        let source = text as NSString
        let box = NSRange(location: location + 3, length: 1)
        guard NSMaxRange(box) <= source.length else { return nil }
        let now = source.substring(with: box)
        guard [" ", "x", "X"].contains(now) else { return nil }
        return source.replacingCharacters(in: box, with: now == " " ? "x" : " ")
    }
}

enum NoteMarkdownFormat {
    typealias Format = Centraid_Core_V1_RoomNoteFormat

    private struct Line {
        let range: NSRange
        let kind: Format?
        let indent: Int

        var isItem: Bool { kind != nil && kind != .heading }
    }

    // swiftlint:disable:next force_try
    private static let mark = try! NSRegularExpression(pattern: #"^(?:#{1,6} | *([-*+] \[[ xX]\](?: |$)|[-*+] |\d{1,9}\. ))"#)

    static func place(_ page: NotePage, _ spot: NoteSpot, _ selection: NSRange) -> Centraid_Core_V1_RoomNotePlace {
        switch page.kind(spot) {
        case .table: return .table
        case .code: return .code
        default:
            let words = page.words(spot) as NSString
            return line(words, at: page.words(selection, in: spot).location).isItem ? .list : .text
        }
    }

    static func inForce(_ page: NotePage, _ spot: NoteSpot, _ selection: NSRange) -> Set<Format> {
        guard page.kind(spot) != .code else { return [] }
        let whole = page.words(spot) as NSString
        var place = page.words(selection, in: spot)
        let lines = lines(whole, place)
        let start = lines[0].range.location
        let words = whole.substring(with: NSRange(location: start, length: NSMaxRange(lines[lines.count - 1].range) - start))
        place.location = min(place.location, whole.length) - start
        var on: Set<Format> = []
        let tokens = NoteInlineReader.tokens(in: words)
        let chosen = pieces(words as NSString, place)
        func set(_ format: Format, _ kinds: [NoteToken.Kind]) {
            let held = chosen.allSatisfy { piece in tokens.contains { kinds.contains($0.kind) && $0.holds(piece) } }
            if held, !chosen.isEmpty { on.insert(format) }
        }
        set(.bold, [.bold])
        set(.italic, [.italic])
        set(.strike, [.strike])
        set(.highlight, [.highlight])
        set(.link, [.link, .address])
        if page.kind(spot) == .table {
            let aligns = page.parts[spot.part].table.aligns
            switch aligns.indices.contains(spot.column) ? aligns[spot.column] : .start {
            case .center: on.insert(.alignCenter)
            case .end: on.insert(.alignEnd)
            default: on.insert(.alignStart)
            }
            return on
        }
        let kinds = Set(lines.map(\.kind))
        if kinds.count == 1, let kind = kinds.first ?? nil { on.insert(kind) }
        return on
    }

    static func idle(_ page: NotePage, _ spot: NoteSpot, _ selection: NSRange) -> Set<Format> {
        let words = page.words(spot) as NSString
        let lines = lines(words, page.words(selection, in: spot))
        if page.kind(spot) == .code { return lines.contains { $0.indent > 0 } ? [] : [.outdent] }
        var idle: Set<Format> = [.indent, .outdent]
        var above = lines.first.flatMap { $0.range.location > 0 ? line(words, at: $0.range.location - 1) : nil }
        for line in lines {
            if line.isItem, line.indent > 1 { idle.remove(.outdent) }
            if line.isItem, let above, above.isItem, line.indent / 2 <= above.indent / 2 { idle.remove(.indent) }
            above = line
        }
        return idle
    }

    /// Replace a single Return before the next keystroke can outrun the core's list continuation.
    static func listReturn(in body: String, range: NSRange, replacement: String) -> (range: NSRange, text: String)? {
        guard replacement == "\n", range.length == 0 else { return nil }
        let source = body as NSString
        guard range.location <= source.length else { return nil }
        let line = source.lineRange(for: range)
        let head = source.substring(with: NSRange(location: line.location, length: range.location - line.location)) as NSString
        guard let found = mark.firstMatch(in: head as String, range: NSRange(location: 0, length: head.length)),
              found.range(at: 1).length > 0 else { return nil }
        let item = found.range(at: 1)
        let written = head.substring(with: item)
        let next: String
        if written.contains("[") {
            next = String(written.prefix(2)) + "[ ] "
        } else if written.first?.isNumber == true {
            guard let number = Int(written.dropLast(2)) else { return nil }
            next = "\(number + 1). "
        } else {
            next = written
        }
        let start = line.location + NSMaxRange(item)
        let words = NSRange(location: start, length: NSMaxRange(line) - start)
        if source.substring(with: words).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return (NSRange(location: line.location, length: head.length), "")
        }
        return (range, "\n" + head.substring(to: item.location) + next)
    }

    private static func line(_ words: NSString, at place: Int) -> Line {
        let range = words.lineRange(for: NSRange(location: min(place, words.length), length: 0))
        let text = words.substring(with: range)
        let indent = text.prefix { $0 == " " }.count
        guard let found = mark.firstMatch(in: text, range: NSRange(location: 0, length: range.length)) else {
            return Line(range: range, kind: nil, indent: indent)
        }
        let item = found.range(at: 1)
        let written = item.length > 0 ? (text as NSString).substring(with: item) : ""
        let kind: Format = written.isEmpty ? .heading
            : written.contains("[") ? .checklist
            : written.first?.isNumber == true ? .numbers : .bullets
        return Line(range: range, kind: kind, indent: indent)
    }

    private static func lines(_ words: NSString, _ place: NSRange) -> [Line] {
        var lines: [Line] = []
        var at = min(place.location, words.length)
        repeat {
            lines.append(line(words, at: at))
            at = NSMaxRange(lines[lines.count - 1].range)
        } while at < NSMaxRange(place)
        return lines
    }

    private static func pieces(_ words: NSString, _ place: NSRange) -> [NSRange] {
        guard place.length > 0 else { return [place] }
        return lines(words, place).compactMap { line in
            var piece = NSIntersectionRange(line.range, place)
            let text = words.substring(with: piece)
            piece.location += text.prefix(while: \.isWhitespace).utf16.count
            piece.length = text.trimmingCharacters(in: .whitespacesAndNewlines).utf16.count
            return piece.length > 0 ? piece : nil
        }
    }
}

enum NoteTriggerDetector {
    struct Match: Equatable, Sendable {
        let trigger: String
        let query: String
    }

    static func detect(in text: String, cursor: Int? = nil) -> Match? {
        let utf16 = text.utf16
        let offset = min(max(cursor ?? utf16.count, 0), utf16.count)
        let end = String.Index(utf16Offset: offset, in: text)
        let prefix = text[..<end]
        let line: Substring
        if let nl = prefix.lastIndex(of: "\n") {
            line = prefix[prefix.index(after: nl)...]
        } else {
            line = prefix
        }

        if let openRange = line.range(of: "[[", options: .backwards) {
            let after = line[openRange.upperBound...]
            if !after.contains("]") && !after.contains("[") && after.utf16.count <= 64 {
                // A pick replaces only the typed prefix. Do not open suggestions inside a complete link.
                let rest = text[end...].prefix { !$0.isNewline && $0 != "[" }
                if !rest.contains("]]") { return Match(trigger: "[[", query: String(after)) }
            }
        }

        if let hashIndex = line.lastIndex(of: "#") {
            let atBoundary = hashIndex == line.startIndex
                || line[line.index(before: hashIndex)].isWhitespace
                || "(,".contains(line[line.index(before: hashIndex)])
            let after = line[line.index(after: hashIndex)...]
            if atBoundary, after.utf16.count <= 60, after.allSatisfy({ $0.isLetter || $0.isNumber || "_-/".contains($0) }),
               after.first.map({ $0.isLetter || $0 == "_" }) ?? true {
                return Match(trigger: "#", query: String(after))
            }
        }

        if let atIndex = line.lastIndex(of: "@") {
            let validBoundary: Bool
            if atIndex == line.startIndex {
                validBoundary = true
            } else {
                let before = line[line.index(before: atIndex)]
                validBoundary = before.isWhitespace
            }
            if validBoundary {
                let after = line[line.index(after: atIndex)...]
                let invalidChars = ".,;:[]@"
                if after.utf16.count <= 32 && after.allSatisfy({ !invalidChars.contains($0) }) {
                    return Match(trigger: "@", query: String(after))
                }
            }
        }

        return nil
    }
}
