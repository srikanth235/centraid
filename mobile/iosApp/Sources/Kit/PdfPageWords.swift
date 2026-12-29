import PDFKit

/// What a finger or a search touched on a page, in the page's own units from its top-left corner.
struct PdfWords: Sendable, Equatable {
    var washes: [CGRect] = []
    var words = ""
}

/// Where words stand on one page. Runs on `PdfFiles`' queue alone.
struct PdfPageWords {
    /// How tall a band is where the page has no words of its own, as on a scan.
    private static let band: CGFloat = 14
    /// How far a finger may be from the words it means.
    private static let near: CGFloat = 10

    let page: PDFPage
    private let height: CGFloat
    private let shown: CGAffineTransform

    init(_ page: PDFPage) {
        self.page = page
        height = PdfFiles.size(of: page).height
        shown = page.transform(for: .cropBox)
    }

    private func pdf(_ point: CGPoint) -> CGPoint {
        CGPoint(x: point.x, y: height - point.y).applying(shown.inverted())
    }

    private func onPage(_ rect: CGRect) -> CGRect {
        let turned = rect.applying(shown)
        return CGRect(x: turned.minX, y: height - turned.maxY, width: turned.width, height: turned.height)
    }

    private func words(in selection: PDFSelection) -> PdfWords {
        let lines = selection.selectionsByLine().filter { !($0.string ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        return PdfWords(washes: lines.map { onPage($0.bounds(for: page)) }, words: selection.string ?? "")
    }

    /// The lines of words between two points, or a plain band where there are none.
    func between(_ from: CGPoint, _ to: CGPoint) -> PdfWords {
        if let selection = page.selection(from: pdf(from), to: pdf(to)) {
            let found = words(in: selection)
            let way = CGRect(x: min(from.x, to.x), y: min(from.y, to.y), width: abs(to.x - from.x), height: abs(to.y - from.y))
            if found.washes.contains(where: { $0.intersects(way.insetBy(dx: -Self.near, dy: -Self.near)) }) { return found }
        }
        guard (page.string ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return PdfWords() }
        let tall = max(Self.band, abs(to.y - from.y))
        let top = (from.y + to.y - tall) / 2
        return PdfWords(washes: [CGRect(x: min(from.x, to.x), y: top, width: abs(to.x - from.x), height: tall)])
    }

    func word(at point: CGPoint) -> PdfWords {
        guard let found = page.selectionForWord(at: pdf(point)).map(words(in:)),
              found.washes.contains(where: { $0.insetBy(dx: -Self.near, dy: -Self.near).contains(point) }) else { return PdfWords() }
        return found
    }

    /// Every line of the page, for a screen reader to highlight one at a time.
    func lines() -> [PdfWords] {
        guard let text = page.string, !text.isEmpty,
              let all = page.selection(for: NSRange(location: 0, length: (text as NSString).length)) else { return [] }
        return all.selectionsByLine().compactMap { line in
            let found = words(in: line)
            return found.washes.isEmpty ? nil : found
        }
    }

    /// Each place the words stand, letter case, accents and line ends aside.
    func find(_ asked: String) -> [[CGRect]] {
        let (text, places) = Self.folded(page.string ?? "")
        let (term, _) = Self.folded(asked)
        guard !term.isEmpty, term.count <= text.count else { return [] }
        var found: [[CGRect]] = []
        var at = 0
        while at + term.count <= text.count {
            guard text[at] == term[0], text[at..<(at + term.count)].elementsEqual(term) else {
                at += 1
                continue
            }
            let start = places[at].location
            let last = places[at + term.count - 1]
            let range = NSRange(location: start, length: last.location + last.length - start)
            if let selection = page.selection(for: range) {
                let washes = words(in: selection).washes
                if !washes.isEmpty { found.append(washes) }
            }
            at += term.count
        }
        return found
    }

    private static func folded(_ words: String) -> ([Character], [NSRange]) {
        var letters: [Character] = []
        var places: [NSRange] = []
        var at = 0
        for letter in words {
            let length = letter.utf16.count
            let place = NSRange(location: at, length: length)
            at += length
            if letter.isWhitespace {
                if letters.last != " ", !letters.isEmpty {
                    letters.append(" ")
                    places.append(place)
                }
                continue
            }
            for plain in String(letter).folding(options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive], locale: nil) {
                letters.append(plain)
                places.append(place)
            }
        }
        if letters.last == " " {
            letters.removeLast()
            places.removeLast()
        }
        return (letters, places)
    }
}
