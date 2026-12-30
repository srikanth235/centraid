import SwiftUI

/// The drawing on the finished frame and the finger that draws it. Places go to the core in
/// ten-thousandths of the frame; what the finger draws stays until the core answers.
struct PhotoDrawLayer: View {
    let crop: Centraid_Core_V1_RoomPhotoCrop
    let frame: CGRect
    let callbacks: RoomCallbacks

    private enum Grip: Equatable {
        case none, draw, erase
        case move(String, CGPoint)
        case resize(String, CGRect)
    }

    private enum Held: Equatable {
        case moved(String, CGSize)
        case resized(String, CGFloat)
    }

    @Environment(\.appAccent) private var accent
    @State private var grip = Grip.none
    @State private var start = CGPoint.zero
    @State private var travelled = false
    @State private var path: [CGPoint] = []
    @State private var held: Held?
    @State private var released = 0

    /// Twice as wide as the core's eraser reaches to either side.
    private static let eraser: CGFloat = 240

    private var drawing: Centraid_Core_V1_RoomPhotoDrawing { crop.drawing }
    private var selected: Centraid_Core_V1_RoomPhotoMark? { drawing.marks.first(where: \.selected) }
    private var typed: Centraid_Core_V1_RoomPhotoMark? { drawing.marks.first { $0.words.hasEntry } }

    var body: some View {
        ZStack(alignment: .topLeading) {
            PhotoMarks(marks: shown)
                .frame(width: frame.width, height: frame.height)
                .clipped()
                .offset(x: frame.minX, y: frame.minY)
            touches
            spoken
            if let selected, !selected.words.hasEntry { outline(selected) }
            if let typed { entry(typed) }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onChange(of: drawing.marks) { _, _ in settle() }
        .task(id: released) { await letGo() }
    }

    private var shown: [PhotoMark] {
        var marks = drawing.marks.filter { !$0.words.hasEntry }.map(drawn)
        if !path.isEmpty {
            switch grip {
            case .erase, .none where drawing.tool == .eraser:
                marks.append(PhotoMark(rgb: 0xffffff, opacity: 0.6, kind: .stroke(points: path, width: Self.eraser)))
            default:
                var pen = PhotoMark(drawing.pen)
                if case .stroke(_, let width) = pen.kind { pen.kind = .stroke(points: path, width: width) }
                marks.append(pen)
            }
        }
        return marks
    }

    private func drawn(_ mark: Centraid_Core_V1_RoomPhotoMark) -> PhotoMark {
        let made = PhotoMark(mark)
        switch held {
        case .moved(mark.id, let by): return made.moved(by: by)
        case .resized(mark.id, let size): return made.resized(size)
        default: return made
        }
    }

    private func bounds(_ mark: Centraid_Core_V1_RoomPhotoMark) -> CGRect {
        drawn(mark).bounds(over: frame.size).offsetBy(dx: frame.minX, dy: frame.minY)
    }

    private var touches: some View {
        PdfTouches(edge: 0, onTouch: touched)
            .accessibilityElement()
            .accessibilityLabel(crop.photo.alt)
            .accessibilityHint(crop.hint)
            .accessibilityAddTraits(.isImage)
            .accessibilityIdentifier(crop.selectorID)
            .accessibilityDirectTouch(drawing.tool == .pen || drawing.tool == .marker, options: .requiresActivation)
    }

    private var spoken: some View {
        ZStack(alignment: .topLeading) {
            Color.clear
            ForEach(drawing.marks, id: \.id) { mark in
                let shown = bounds(mark)
                if !mark.words.hasEntry {
                    Color.clear
                        .frame(width: max(shown.width, 12), height: max(shown.height, 12))
                        .offset(x: shown.minX, y: shown.minY)
                        .accessibilityElement()
                        .accessibilityLabel(mark.a11YLabel)
                        .accessibilityAddTraits(mark.selected ? [.isButton, .isSelected] : .isButton)
                        .accessibilityAction { callbacks.tap(mark.selectorID) }
                        .accessibilityActions {
                            if mark.hasRemove { Button(mark.remove.label) { callbacks.tap(mark.remove.selectorID) } }
                        }
                        .accessibilityIdentifier(mark.selectorID)
                }
            }
        }
        .allowsHitTesting(false)
    }

    private func outline(_ mark: Centraid_Core_V1_RoomPhotoMark) -> some View {
        let shown = bounds(mark).insetBy(dx: -4, dy: -4)
        let clear: CGFloat = shown.height < 40 ? 12 : 0
        return ZStack(alignment: .topLeading) {
            Rectangle()
                .stroke(Color.white, lineWidth: 1.5)
                .background(Rectangle().stroke(Color.black.opacity(0.4), lineWidth: 3))
                .frame(width: shown.width, height: shown.height)
                .offset(x: shown.minX, y: shown.minY)
            if mark.hasWords {
                Circle()
                    .fill(accent.fill)
                    .strokeBorder(Color.white, lineWidth: 2)
                    .frame(width: 20, height: 20)
                    .offset(x: shown.maxX - 10, y: shown.maxY - 10)
            }
            Color.clear
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .overlay(alignment: .topLeading) {
            if mark.hasRemove {
                Button { callbacks.tap(mark.remove.selectorID) } label: {
                    CentraidIconView(iconKey: "X", tint: .white, size: 12)
                        .frame(width: 24, height: 24)
                        .background(.black, in: Circle())
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(mark.remove.label)
                .accessibilityIdentifier(mark.remove.selectorID)
                .offset(x: min(shown.maxX + clear, frame.maxX - 14) - 22, y: max(shown.minY - clear, frame.minY + 14) - 22)
            }
        }
    }

    private func entry(_ mark: Centraid_Core_V1_RoomPhotoMark) -> some View {
        let size = CGFloat(mark.words.size) * max(frame.width, frame.height) / PhotoMark.units
        let ink = Color(paper: mark.rgb)
        let centre = place(CGPoint(x: Int(mark.words.x), y: Int(mark.words.y)))
        return InPlaceEntry(
            field: mark.words.entry, font: .system(size: size, weight: .bold), ink: ink, hint: ink.opacity(0.6),
            callbacks: callbacks
        )
        .multilineTextAlignment(.center)
        .fixedSize(horizontal: false, vertical: true)
        .frame(width: frame.width)
        .id(mark.words.entry.selectorID)
        .position(centre)
    }

    private func touched(_ touch: PdfTouch) {
        switch touch {
        case .down(let at):
            settle()
            start = at
            travelled = false
            grip = grip(at)
        case .drag(let points):
            drag(points)
        case .up(let at):
            if travelled { finish() } else { tap(at) }
            grip = .none
            released += 1
        case .lost:
            settle()
            grip = .none
        case .pinch:
            break
        }
    }

    private func grip(_ at: CGPoint) -> Grip {
        if typed != nil { return .none }
        if let selected {
            let shown = bounds(selected)
            if selected.hasWords, hypot(at.x - shown.maxX - 4, at.y - shown.maxY - 4) < 26 { return .resize(selected.id, shown) }
            if shown.insetBy(dx: min(-8, shown.width / 2 - 22), dy: min(-8, shown.height / 2 - 22)).contains(at) {
                return .move(selected.id, CGPoint(x: shown.midX, y: shown.midY))
            }
        }
        switch drawing.tool {
        case .pen, .marker: return drawing.hasPen ? .draw : .none
        case .eraser: return .erase
        default: return .none
        }
    }

    private func drag(_ points: [CGPoint]) {
        guard let now = points.last else { return }
        if !travelled {
            let slop: CGFloat = grip == .draw ? 2 : 6
            guard hypot(now.x - start.x, now.y - start.y) > slop else { return }
            travelled = true
            if grip == .draw || grip == .erase { path = [units(start)] }
        }
        switch grip {
        case .none: break
        case .draw, .erase:
            for point in points {
                guard let end = path.last.map(place), hypot(point.x - end.x, point.y - end.y) > 1 else { continue }
                path.append(units(point))
            }
        case .move(let id, _):
            let by = CGSize(width: now.x - start.x, height: now.y - start.y)
            held = .moved(id, CGSize(
                width: by.width / frame.width * PhotoMark.units, height: by.height / frame.height * PhotoMark.units
            ))
        case .resize(let id, let box):
            let from = hypot(start.x - box.midX, start.y - box.midY)
            let to = hypot(now.x - box.midX, now.y - box.midY)
            let size = CGFloat(selected?.words.size ?? 0) * to / max(from, 1)
            held = .resized(id, min(max(size, 50), PhotoMark.units))
        }
    }

    private func finish() {
        switch grip {
        case .none: break
        case .draw: send { $0.draw.points = told(path) }
        case .erase: send { $0.erase.points = told(path) }
        case .move(let id, let centre):
            guard case .moved(_, let by)? = held else { return }
            let from = units(centre)
            send { $0.move = point(CGPoint(x: from.x + by.width, y: from.y + by.height), mark: id) }
        case .resize(let id, _):
            guard case .resized(_, let size)? = held else { return }
            send {
                $0.resize.markID = id
                $0.resize.size = UInt32(size.rounded())
            }
        }
    }

    /// Selects with the text tool or while a mark is chosen; a pen leaves a dot, an eraser wipes one place.
    private func tap(_ at: CGPoint) {
        if typed != nil || selected != nil || drawing.tool == .text {
            if typed != nil {
                UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
            }
            send { $0.tap = point(units(at), mark: mark(at)) }
        } else if grip == .draw {
            path = [units(at)]
            send { $0.draw.points = told(path) }
        } else if grip == .erase {
            path = [units(at)]
            send { $0.erase.points = told(path) }
        }
    }

    /// The mark under a finger, each at least a finger wide; the top one when two are as near.
    private func mark(_ at: CGPoint) -> String {
        var nearest: (String, CGFloat)?
        for mark in drawing.marks.reversed() {
            let shown = bounds(mark)
            let across = max(shown.minX - at.x, 0, at.x - shown.maxX)
            let down = max(shown.minY - at.y, 0, at.y - shown.maxY)
            guard across <= max(6, 22 - shown.width / 2), down <= max(6, 22 - shown.height / 2) else { continue }
            let away = hypot(across, down)
            if away < nearest?.1 ?? .infinity { nearest = (mark.id, away) }
        }
        return nearest?.0 ?? ""
    }

    private func units(_ at: CGPoint) -> CGPoint {
        CGPoint(
            x: (at.x - frame.minX) / frame.width * PhotoMark.units, y: (at.y - frame.minY) / frame.height * PhotoMark.units
        )
    }

    private func place(_ at: CGPoint) -> CGPoint {
        CGPoint(
            x: frame.minX + at.x / PhotoMark.units * frame.width, y: frame.minY + at.y / PhotoMark.units * frame.height
        )
    }

    private func told(_ points: [CGPoint]) -> [Int32] {
        points.flatMap { [Int32($0.x.rounded()), Int32($0.y.rounded())] }
    }

    private func point(_ at: CGPoint, mark: String) -> Centraid_Core_V1_RoomPhotoPoint {
        .with {
            $0.markID = mark
            $0.x = Int32(at.x.rounded())
            $0.y = Int32(at.y.rounded())
        }
    }

    private func settle() {
        path = []
        held = nil
    }

    /// The core may answer by changing nothing, so what the finger drew does not wait for a change.
    private func letGo() async {
        guard released > 0 else { return }
        try? await Task.sleep(for: .milliseconds(700))
        if !Task.isCancelled, grip == .none { settle() }
    }

    private func send(_ fill: (inout Centraid_Core_V1_RoomPhotoDrawn) -> Void) {
        callbacks.canvas(.with {
            $0.selectorID = crop.selectorID
            fill(&$0.photoDrawn)
        })
    }
}

private extension Centraid_Core_V1_RoomPhotoMark {
    var hasWords: Bool {
        if case .words? = kind { return true }
        return false
    }
}
