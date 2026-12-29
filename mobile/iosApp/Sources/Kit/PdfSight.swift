import CoreGraphics

/// Turns the page's own units into places on screen and back.
struct PdfPlace: Equatable {
    var origin: CGPoint
    var scale: CGFloat

    func screen(_ point: CGPoint) -> CGPoint {
        CGPoint(x: origin.x + point.x * scale, y: origin.y + point.y * scale)
    }

    func screen(_ rect: CGRect) -> CGRect {
        CGRect(origin: screen(rect.origin), size: CGSize(width: rect.width * scale, height: rect.height * scale))
    }

    func page(_ point: CGPoint) -> CGPoint {
        CGPoint(x: (point.x - origin.x) / scale, y: (point.y - origin.y) / scale)
    }
}

/// How the page is held in the view: as wide as the view at first, up to four times that, and never lost past an edge.
struct PdfSight: Equatable {
    static let side: CGFloat = 20
    static let top: CGFloat = 12
    static let nearest: CGFloat = 4

    var zoom: CGFloat = 1
    var origin = CGPoint(x: PdfSight.side, y: PdfSight.top)

    static func fit(_ page: CGSize, in view: CGSize) -> CGFloat {
        max(view.width - side * 2, 1) / max(page.width, 1)
    }

    func place(_ page: CGSize, in view: CGSize) -> PdfPlace {
        let scale = Self.fit(page, in: view) * zoom
        let wide = page.width * scale
        let tall = page.height * scale
        var at = origin
        if wide <= view.width - Self.side * 2 + 1 {
            at.x = (view.width - wide) / 2
        } else {
            at.x = min(Self.side, max(view.width - Self.side - wide, at.x))
        }
        if tall <= view.height - Self.top * 2 + 1 {
            at.y = Self.top
        } else {
            at.y = min(Self.top, max(view.height - Self.top - tall, at.y))
        }
        return PdfPlace(origin: at, scale: scale)
    }

    func moved(by step: CGSize, _ page: CGSize, in view: CGSize) -> PdfSight {
        let now = place(page, in: view)
        var next = self
        next.origin = CGPoint(x: now.origin.x + step.width, y: now.origin.y + step.height)
        next.origin = next.place(page, in: view).origin
        return next
    }

    /// The place under `from` goes to `to`, `by` times as large.
    func pinched(from: CGPoint, to: CGPoint, by: CGFloat, _ page: CGSize, in view: CGSize) -> PdfSight {
        let held = place(page, in: view).page(from)
        var next = self
        next.zoom = min(Self.nearest, max(1, zoom * by))
        let scale = Self.fit(page, in: view) * next.zoom
        next.origin = CGPoint(x: to.x - held.x * scale, y: to.y - held.y * scale)
        next.origin = next.place(page, in: view).origin
        return next
    }

    /// `box` brought into view, with its words `size` tall large enough to read as they are typed.
    func showing(_ box: CGRect, size: CGFloat?, _ page: CGSize, in view: CGSize) -> PdfSight {
        let fit = Self.fit(page, in: view)
        var next = self
        if let size, size > 0 {
            let readable = 16 / (size * fit)
            let whole = (view.width - 32) / max(box.width * fit, 1)
            next.zoom = min(Self.nearest, max(1, min(readable, max(whole, 1))))
        }
        let scale = fit * next.zoom
        let now = next.place(page, in: view)
        let shown = now.screen(box)
        let clear = CGRect(origin: .zero, size: view).insetBy(dx: 12, dy: 24)
        if size == nil, clear.contains(shown) { return self }
        let x = box.width * scale > clear.width ? 16 : view.width / 2 - box.width * scale / 2
        next.origin = CGPoint(x: x - box.minX * scale, y: view.height * 0.4 - box.midY * scale)
        next.origin = next.place(page, in: view).origin
        return next
    }
}
