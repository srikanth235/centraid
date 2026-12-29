import SwiftUI

typealias PdfPageMessage = Centraid_Core_V1_RoomPdfPage

extension Centraid_Core_V1_RoomPdfRect {
    var frame: CGRect { CGRect(x: x, y: y, width: w, height: h) }

    init(_ rect: CGRect) {
        self = .with {
            $0.x = rect.minX
            $0.y = rect.minY
            $0.w = rect.width
            $0.h = rect.height
        }
    }
}

extension Centraid_Core_V1_RoomPdfPoint {
    var point: CGPoint { CGPoint(x: x, y: y) }

    init(_ point: CGPoint) {
        self = .with {
            $0.x = point.x
            $0.y = point.y
        }
    }
}

extension Centraid_Core_V1_RoomPdfInk {
    var color: Color { Color(paper: rgb) }
    var cover: Double { Double(coverMilli) / 1000 }
}

/// A mark's box while a finger moves it.
struct PdfHeld: Equatable {
    let mover: String
    var box: CGRect
}

/// The page and everything on it, drawn on white paper on a light and a dark phone alike.
struct PdfPagePaper: View {
    let page: PdfPageMessage
    let image: UIImage?
    let place: PdfPlace
    let size: CGSize
    let held: PdfHeld?
    let found: [[CGRect]]
    let accent: Color

    private static let match = Color(paper: 0xFBE9B0)
    private static let current = Color(paper: 0xF2B01E)

    var body: some View {
        let sheet = place.screen(CGRect(origin: .zero, size: size))
        RoundedRectangle(cornerRadius: 4, style: .continuous)
            .fill(.white)
            .shadow(color: .black.opacity(0.16), radius: 12, y: 6)
            .frame(width: sheet.width, height: sheet.height)
            .offset(x: sheet.minX, y: sheet.minY)
        Canvas { context, _ in
            context.clip(to: Path(roundedRect: sheet, cornerRadius: 4))
            if let image { context.draw(Image(uiImage: image), in: sheet) }
            drawFound(&context)
            for mark in page.marks { draw(mark, &context) }
            for field in page.fields { draw(field, &context) }
        }
        Canvas { context, _ in
            for mark in page.marks where mark.picked { outline(mark, &context) }
        }
    }

    private func drawFound(_ context: inout GraphicsContext) {
        guard !found.isEmpty else { return }
        context.drawLayer { layer in
            layer.blendMode = .multiply
            for (index, washes) in found.enumerated() {
                let color = index + 1 == Int(page.findCurrent) ? Self.current : Self.match
                for wash in washes {
                    layer.fill(Path(roundedRect: place.screen(wash).insetBy(dx: -1, dy: -1), cornerRadius: 2), with: .color(color))
                }
            }
        }
    }

    private func box(of mark: Centraid_Core_V1_RoomPdfMark) -> CGRect {
        if let held, held.mover == mark.moveSelectorID { return held.box }
        return mark.box.frame
    }

    private func draw(_ mark: Centraid_Core_V1_RoomPdfMark, _ context: inout GraphicsContext) {
        let was = mark.box.frame
        let now = box(of: mark)
        let wide = now.width / max(was.width, 0.01)
        let tall = now.height / max(was.height, 0.01)
        let moved = { (point: CGPoint) in
            place.screen(CGPoint(x: now.minX + (point.x - was.minX) * wide, y: now.minY + (point.y - was.minY) * tall))
        }
        if !mark.washes.isEmpty {
            var washing = context
            washing.blendMode = .multiply
            washing.opacity = mark.ink.cover
            for wash in mark.washes {
                washing.fill(Path(place.screen(wash.frame)), with: .color(mark.ink.color))
            }
        }
        let style = StrokeStyle(lineWidth: max(mark.ink.width * tall * place.scale, 0.5), lineCap: .round, lineJoin: .round)
        for stroke in mark.strokes {
            context.stroke(Path.line(stroke.points.map { moved($0.point) }), with: .color(mark.ink.color), style: style)
        }
        if mark.hasText, !mark.text.hasEntry {
            let size = mark.text.size * wide
            write(mark.text.words, size: size, x: now.minX + 1, baseline: now.minY + size, color: mark.ink.color, &context)
        }
    }

    private func write(_ words: String, size: CGFloat, x: CGFloat, baseline: CGFloat, color: Color, _ context: inout GraphicsContext) {
        var at = baseline
        for line in words.components(separatedBy: "\n") {
            let text = context.resolve(Text(line).font(.custom("Helvetica", fixedSize: size * place.scale)).foregroundColor(color))
            let room = CGSize(width: CGFloat.greatestFiniteMagnitude, height: .greatestFiniteMagnitude)
            var corner = place.screen(CGPoint(x: x, y: at))
            corner.y -= text.firstBaseline(in: room)
            context.draw(text, at: corner, anchor: .topLeading)
            at += size * 1.15
        }
    }

    private func draw(_ field: Centraid_Core_V1_RoomPdfField, _ context: inout GraphicsContext) {
        let box = field.box.frame
        let shown = place.screen(box)
        if field.changed, !field.hasEntry {
            context.fill(Path(place.screen(box.insetBy(dx: 1, dy: 1))), with: .color(.white))
            var inside = context
            inside.clip(to: Path(shown))
            switch field.kind {
            case .tick, .radio:
                if field.on { draw(on: field.kind, in: shown, &inside) }
            default:
                write(field.value, size: field.size, x: box.minX + 1, baseline: box.minY + field.baseline, color: .black, &inside)
            }
        }
        if field.current {
            context.stroke(Path(roundedRect: shown.insetBy(dx: -1, dy: -1), cornerRadius: 3), with: .color(accent), lineWidth: 2)
        }
    }

    private func draw(on kind: Centraid_Core_V1_RoomPdfFieldKind, in box: CGRect, _ context: inout GraphicsContext) {
        if kind == .radio {
            let side = min(box.width, box.height) * 0.5
            let dot = CGRect(x: box.midX - side / 2, y: box.midY - side / 2, width: side, height: side)
            context.fill(Path(ellipseIn: dot), with: .color(.black))
            return
        }
        let tick = Path.line([
            CGPoint(x: box.minX + box.width * 0.22, y: box.minY + box.height * 0.54),
            CGPoint(x: box.minX + box.width * 0.42, y: box.minY + box.height * 0.74),
            CGPoint(x: box.minX + box.width * 0.78, y: box.minY + box.height * 0.28),
        ])
        context.stroke(tick, with: .color(.black), style: StrokeStyle(lineWidth: max(box.height * 0.1, 1), lineCap: .round, lineJoin: .round))
    }

    private func outline(_ mark: Centraid_Core_V1_RoomPdfMark, _ context: inout GraphicsContext) {
        let shown = place.screen(box(of: mark))
        context.stroke(Path(shown.insetBy(dx: -1, dy: -1)), with: .color(accent), style: StrokeStyle(lineWidth: 1.5, dash: [5, 3]))
        guard !mark.moveSelectorID.isEmpty else { return }
        let corner = CGRect(x: shown.maxX - 9, y: shown.maxY - 9, width: 18, height: 18)
        context.fill(Path(ellipseIn: corner), with: .color(accent))
    }
}

extension Path {
    static func line(_ points: [CGPoint]) -> Path {
        var path = Path()
        path.addLines(points)
        return path
    }
}
