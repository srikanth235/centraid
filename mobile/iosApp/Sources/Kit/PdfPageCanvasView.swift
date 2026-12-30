import SwiftUI

/// One page of a PDF being worked on, as large as the page is wide. The core sends the marks, form
/// fields and handles in the page's own units and is told of every touch in them.
struct PdfPageCanvasView: View {
    let page: PdfPageMessage
    let callbacks: RoomCallbacks

    @State private var files = PdfFiles()
    @State private var path: String?
    @State private var picture: Picture?
    @State private var ownSize: CGSize = .zero
    @State private var view: CGSize = .zero
    @State private var sight = PdfSight()
    @State private var resting: PdfSight?
    @State private var grip = Grip.none
    @State private var start: CGPoint = .zero
    @State private var last: CGPoint = .zero
    @State private var travelled = false
    @State private var stroke: [CGPoint] = []
    @State private var wash = PdfWords()
    @State private var wanted: CGPoint?
    @State private var asking = false
    @State private var held: PdfHeld?
    @State private var released = 0
    @State private var found: [[CGRect]] = []
    @State private var lines: [PdfWords] = []
    @Environment(\.appAccent) private var accent
    @Environment(\.displayScale) private var displayScale
    @Environment(\.accessibilityVoiceOverEnabled) private var voiceOver
    @Environment(\.keyboardRaised) private var keyboardRaised
    @Environment(\.layoutDirection) private var direction

    private enum Grip: Equatable {
        case none, page, draw, wash
        case move(String, CGRect)
        case resize(String, CGRect)
    }

    private struct Picture {
        let source: Source
        let image: UIImage
    }

    private struct Source: Hashable {
        let hash: String
        let page: UInt32
    }

    private struct Focus: Equatable {
        let id: String
        let box: CGRect
        var size: CGFloat?
    }

    private var source: Source { Source(hash: page.file.contentHash, page: page.page) }

    private var size: CGSize {
        if page.width > 0, page.height > 0 { return CGSize(width: page.width, height: page.height) }
        return ownSize.width > 0 ? ownSize : CGSize(width: 595, height: 842)
    }

    private var place: PdfPlace { sight.place(size, in: view) }

    var body: some View {
        VStack(spacing: 0) {
            stage
                .environment(\.layoutDirection, .leftToRight)
                .onGeometryChange(for: CGSize.self) { $0.size } action: { view = $0 }
            PdfPageFoot(page: page, bare: keyboardRaised, onTap: callbacks.tap)
        }
        .task(id: page.file.contentHash) { path = await callbacks.documentFile?(page.file.contentHash) }
        .task(id: PictureKey(path: path, source: source, longest: longest)) { await draw() }
        .task(id: FindKey(path: path, page: page.page, find: page.find)) { await find() }
        .task(id: LinesKey(path: path, page: page.page, wanted: voiceOver && page.tool == .highlight)) { await readLines() }
        .onChange(of: page.marks) { _, _ in settle() }
        .task(id: released) { await letGo() }
        .onChange(of: page.page) { _, _ in
            settle()
            sight = PdfSight()
            resting = nil
        }
        .onChange(of: focus) { was, now in follow(was, now) }
        .onChange(of: view) { _, _ in follow(focus, focus) }
    }

    /// The page lies over the room it is given, which must not grow with it.
    private var stage: some View {
        Color.clear
            .overlay(alignment: .topLeading) {
                if view.width > 0 { onStage }
            }
            .clipped()
    }

    private var onStage: some View {
        ZStack(alignment: .topLeading) {
            PdfPagePaper(
                page: page,
                image: picture?.source == source ? picture?.image : nil,
                place: place,
                size: size,
                held: held,
                found: found,
                accent: accent.fill
            )
            .allowsHitTesting(false)
            .accessibilityHidden(true)
            live
            touches
            spoken
            ForEach(page.marks.filter { $0.picked && $0.hasRemove }, id: \.selectorID) { removeKey($0) }
            entry
        }
        .frame(width: view.width, height: view.height, alignment: .topLeading)
    }

    private var live: some View {
        Canvas { context, _ in
            context.clip(to: Path(place.screen(CGRect(origin: .zero, size: size))))
            if !stroke.isEmpty {
                let style = StrokeStyle(lineWidth: max(page.ink.width * place.scale, 0.5), lineCap: .round, lineJoin: .round)
                context.stroke(Path.line(stroke.map(place.screen(_:))), with: .color(page.ink.color), style: style)
            }
            context.opacity = page.ink.cover
            for wash in wash.washes {
                context.fill(Path(place.screen(wash)), with: .color(page.ink.color))
            }
        }
        .blendMode(page.tool == .highlight ? .multiply : .normal)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private var touches: some View {
        PdfTouches(onTouch: touched)
            .accessibilityElement()
            .accessibilityLabel(page.file.alt)
            .accessibilityValue(page.caption)
            .accessibilityAddTraits(.isImage)
            .accessibilityIdentifier(page.selectorID)
            .accessibilityDirectTouch(page.tool == .pen, options: .requiresActivation)
            .modifier(PdfPageAction(acts: page.tool == .text || page.tool == .place) {
                send { $0.pdfTap = Centraid_Core_V1_RoomPdfPoint(CGPoint(x: size.width / 2, y: size.height / 2)) }
            })
    }

    private var spoken: some View {
        ZStack(alignment: .topLeading) {
            Color.clear
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                target(line.washes.reduce(.null) { $0.union($1) })
                    .accessibilityLabel(line.words)
                    .accessibilityAction { send(line) }
            }
            ForEach(page.fields, id: \.selectorID) { field in
                if !field.hasEntry {
                    target(field.box.frame)
                        .accessibilityLabel(field.label)
                        .accessibilityValue(field.value)
                        .accessibilityAddTraits(field.readOnly ? .isStaticText : .isButton)
                        .accessibilityAddTraits(field.on ? .isSelected : [])
                        .accessibilityAction { if !field.readOnly { callbacks.tap(field.selectorID) } }
                        .accessibilityIdentifier(field.selectorID)
                }
            }
            ForEach(page.marks, id: \.selectorID) { mark in
                target(mark.box.frame)
                    .accessibilityLabel(mark.label)
                    .accessibilityAddTraits(mark.picked ? [.isButton, .isSelected] : .isButton)
                    .accessibilityAction { callbacks.tap(mark.selectorID) }
                    .accessibilityActions {
                        ForEach(mark.moves + (mark.hasRemove ? [mark.remove] : []), id: \.selectorID) { action in
                            Button(action.label) { callbacks.tap(action.selectorID) }
                        }
                    }
                    .accessibilityIdentifier(mark.selectorID)
            }
        }
        .allowsHitTesting(false)
    }

    private func target(_ box: CGRect) -> some View {
        let shown = place.screen(box)
        return Color.clear
            .frame(width: max(shown.width, 12), height: max(shown.height, 12))
            .offset(x: shown.minX, y: shown.minY)
            .accessibilityElement()
    }

    private func removeKey(_ mark: Centraid_Core_V1_RoomPdfMark) -> some View {
        let box = held?.mover == mark.moveSelectorID ? held?.box ?? mark.box.frame : mark.box.frame
        let shown = place.screen(box)
        // Beside a short mark, so that it covers neither the words nor the corner.
        let clear: CGFloat = shown.height < 40 ? 12 : 0
        return Button { callbacks.tap(mark.remove.selectorID) } label: {
            CentraidIconView(iconKey: "X", tint: .white, size: 12)
                .frame(width: 24, height: 24)
                .background(.black, in: Circle())
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(mark.remove.label)
        .accessibilityIdentifier(mark.remove.selectorID)
        .offset(x: min(shown.maxX + clear, view.width - 14) - 22, y: max(shown.minY - clear, 14) - 22)
    }

    @ViewBuilder private var entry: some View {
        if let field = page.fields.first(where: \.hasEntry) {
            let shown = place.screen(field.box.frame)
            PdfPageEntry(field: field.entry, size: field.size * place.scale, baseline: field.baseline * place.scale, ink: .black, callbacks: callbacks)
                .id(field.entry.selectorID)
                .frame(width: shown.width, height: shown.height, alignment: .topLeading)
                .background(.white)
                .overlay { RoundedRectangle(cornerRadius: 3).strokeBorder(accent.fill, lineWidth: 2).padding(-2) }
                .offset(x: shown.minX, y: shown.minY)
        } else if let mark = page.marks.first(where: { $0.text.hasEntry }) {
            let shown = place.screen(mark.box.frame)
            let size = mark.text.size * place.scale
            PdfPageEntry(field: mark.text.entry, size: size, baseline: size, ink: mark.ink.color, callbacks: callbacks)
                .id(mark.text.entry.selectorID)
                .frame(width: shown.width, alignment: .topLeading)
                .frame(minHeight: shown.height, alignment: .topLeading)
                .fixedSize(horizontal: false, vertical: true)
                .offset(x: shown.minX, y: shown.minY)
        }
    }

    private func touched(_ touch: PdfTouch) {
        switch touch {
        case .down(let at):
            settle()
            start = at
            last = at
            travelled = false
            grip = grip(at)
        case .drag(let points):
            drag(points)
        case .up(let at):
            if travelled { finish(at) } else { tap(at) }
            grip = .none
            released += 1
        case .lost:
            settle()
            grip = .none
        case .pinch(let from, let to, let by):
            resting = nil
            sight = sight.pinched(from: from, to: to, by: by, size, in: view)
        }
    }

    private func grip(_ at: CGPoint) -> Grip {
        if let mark = page.marks.last(where: { $0.picked && !$0.moveSelectorID.isEmpty }) {
            let box = mark.box.frame
            let shown = place.screen(box)
            if hypot(at.x - shown.maxX, at.y - shown.maxY) < 26 { return .resize(mark.moveSelectorID, box) }
            if shown.insetBy(dx: -8, dy: -8).contains(at) { return .move(mark.moveSelectorID, box) }
        }
        switch page.tool {
        case .pen: return .draw
        case .highlight: return .wash
        default: return .page
        }
    }

    private func drag(_ points: [CGPoint]) {
        guard let now = points.last else { return }
        if !travelled {
            let slop: CGFloat = grip == .draw ? 2 : 6
            guard hypot(now.x - start.x, now.y - start.y) > slop else { return }
            travelled = true
            if grip == .draw { stroke = [place.page(start)] }
        }
        let step = CGSize(width: now.x - last.x, height: now.y - last.y)
        last = now
        let across = (now.x - start.x) / place.scale
        let down = (now.y - start.y) / place.scale
        switch grip {
        case .none: break
        case .page: sight = sight.moved(by: step, size, in: view)
        case .draw:
            for point in points.map(place.page(_:)) {
                guard let end = stroke.last, hypot(point.x - end.x, point.y - end.y) * place.scale > 1 else { continue }
                stroke.append(point)
            }
        case .wash: ask(now)
        case .move(let mover, let box):
            held = PdfHeld(mover: mover, box: box.offsetBy(dx: across, dy: down))
        case .resize(let mover, let box):
            let shape = box.width / max(box.height, 0.01)
            let wide = max(box.width + max(across, down * shape), 12 * shape)
            held = PdfHeld(mover: mover, box: CGRect(x: box.minX, y: box.minY, width: wide, height: wide / shape))
        }
    }

    private func finish(_ at: CGPoint) {
        switch grip {
        case .none: break
        case .page: turn(CGSize(width: at.x - start.x, height: at.y - start.y))
        case .draw:
            guard stroke.count > 1 else { return }
            let points = stroke
            send { $0.pdfDrawn = drawn { $0.stroke.points = points.map(Centraid_Core_V1_RoomPdfPoint.init) } }
        case .wash:
            wanted = nil
            let from = place.page(start)
            let to = place.page(at)
            Task {
                let found = await words { $0.between(from, to) }
                wash = found
                send(found)
            }
        case .move, .resize:
            if let held { send(held.mover) { $0.pdfMoved = Centraid_Core_V1_RoomPdfRect(held.box) } }
        }
    }

    private func turn(_ way: CGSize) {
        guard sight.zoom < 1.05, abs(way.width) > 60, abs(way.width) > abs(way.height) * 2 else { return }
        let onward = (way.width < 0) == (direction == .leftToRight)
        if onward, page.hasNextPage {
            callbacks.tap(page.nextPage.selectorID)
        } else if !onward, page.hasPreviousPage {
            callbacks.tap(page.previousPage.selectorID)
        }
    }

    private func tap(_ at: CGPoint) {
        let point = place.page(at)
        if let selector = touchedItem(at) {
            callbacks.tap(selector)
        } else if page.tool == .pen {
            let dot = [point, CGPoint(x: point.x + 0.1, y: point.y + 0.1)]
            stroke = dot
            send { $0.pdfDrawn = drawn { $0.stroke.points = dot.map(Centraid_Core_V1_RoomPdfPoint.init) } }
        } else if page.tool == .highlight {
            Task {
                let found = await words { $0.word(at: point) }
                if found.washes.isEmpty { tapPage(point) } else { send(found) }
            }
        } else {
            tapPage(point)
        }
    }

    private func tapPage(_ point: CGPoint) {
        if focus?.size == nil {
            UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
        }
        send { $0.pdfTap = Centraid_Core_V1_RoomPdfPoint(point) }
    }

    /// The mark or field under a finger, each at least a finger wide. A pen takes only what it lands on.
    private func touchedItem(_ at: CGPoint) -> String? {
        let pen = page.tool == .pen
        var items = page.marks.reversed().map { ($0.selectorID, $0.box.frame) }
        items += page.fields.filter { !$0.readOnly }.map { ($0.selectorID, $0.box.frame) }
        var nearest: (String, CGFloat)?
        for (selector, box) in items {
            let shown = place.screen(box)
            let across = max(shown.minX - at.x, 0, at.x - shown.maxX)
            let down = max(shown.minY - at.y, 0, at.y - shown.maxY)
            let reach = CGSize(width: max(6, 22 - shown.width / 2), height: max(6, 22 - shown.height / 2))
            guard pen ? hypot(across, down) < 1 : across <= reach.width && down <= reach.height else { continue }
            let away = hypot(across, down)
            if away < nearest?.1 ?? .infinity { nearest = (selector, away) }
        }
        return nearest?.0
    }

    private func words(_ use: @Sendable @escaping (PdfPageWords) -> PdfWords) async -> PdfWords {
        guard let path else { return PdfWords() }
        let index = Int(page.page) - 1
        return await files.read(path) { $0.page(at: index).map { use(PdfPageWords($0)) } } ?? PdfWords()
    }

    /// Asks for the lines under the finger, one question at a time: only the newest place matters.
    private func ask(_ at: CGPoint) {
        wanted = at
        guard !asking else { return }
        asking = true
        let from = place.page(start)
        Task {
            while let next = wanted {
                wanted = nil
                let to = place.page(next)
                let found = await words { $0.between(from, to) }
                if grip == .wash { wash = found }
            }
            asking = false
        }
    }

    private func find() async {
        guard let path, !page.find.isEmpty else {
            found = []
            return
        }
        let index = Int(page.page) - 1
        let asked = page.find
        let places = await files.read(path) { $0.page(at: index).map { PdfPageWords($0).find(asked) } } ?? []
        guard !Task.isCancelled else { return }
        found = places
        send {
            $0.pdfFound = .with {
                $0.page = page.page
                $0.find = asked
                $0.count = UInt32(places.count)
            }
        }
    }

    private func readLines() async {
        guard let path, voiceOver, page.tool == .highlight else {
            lines = []
            return
        }
        let index = Int(page.page) - 1
        lines = await files.read(path) { $0.page(at: index).map { PdfPageWords($0).lines() } } ?? []
    }

    private var longest: Int {
        guard view.width > 0 else { return 0 }
        let step: CGFloat = sight.zoom < 1.05 ? 1 : sight.zoom < 2.1 ? 2 : 4
        let shown = max(size.width, size.height) * PdfSight.fit(size, in: view) * step * displayScale
        return Int(min(shown, 3200))
    }

    private func draw() async {
        guard let path, longest > 0 else { return }
        let source = source
        if picture?.source == source { try? await Task.sleep(for: .milliseconds(150)) }
        guard !Task.isCancelled else { return }
        if page.width == 0 {
            let index = Int(page.page) - 1
            ownSize = await files.read(path) { $0.page(at: index).map(PdfFiles.size(of:)) } ?? .zero
        }
        guard let image = await files.image(path: path, page: Int(source.page), longest: CGFloat(longest)), !Task.isCancelled else { return }
        picture = Picture(source: source, image: image)
    }

    private var focus: Focus? {
        if let field = page.fields.first(where: \.hasEntry) {
            return Focus(id: field.selectorID, box: field.box.frame, size: field.size)
        }
        if let mark = page.marks.first(where: { $0.text.hasEntry }) {
            var box = mark.box.frame
            box.size.width = min(box.width, mark.text.size * 10)
            box.size.height = mark.text.size * 1.5
            return Focus(id: mark.selectorID, box: box, size: mark.text.size)
        }
        if let field = page.fields.first(where: \.current) {
            return Focus(id: field.selectorID, box: field.box.frame)
        }
        let at = Int(page.findCurrent) - 1
        guard found.indices.contains(at) else { return nil }
        return Focus(id: "find", box: found[at].reduce(.null) { $0.union($1) })
    }

    private func follow(_ was: Focus?, _ now: Focus?) {
        guard view.width > 0 else { return }
        withAnimation(.easeOut(duration: 0.2)) {
            if let now {
                if now.size != nil, resting == nil { resting = sight }
                sight = sight.showing(now.box, size: now.size, size, in: view)
            }
            if now?.size == nil, was?.size != nil, let resting {
                sight = resting
                self.resting = nil
            }
        }
    }

    /// The core may answer a touch by changing nothing, so what the finger drew does not wait for a change.
    private func letGo() async {
        guard released > 0 else { return }
        try? await Task.sleep(for: .milliseconds(700))
        if !Task.isCancelled, grip == .none { settle() }
    }

    private func settle() {
        stroke = []
        wash = PdfWords()
        held = nil
    }

    private func send(_ selector: String? = nil, _ fill: (inout Centraid_Core_V1_RoomCanvasEvent) -> Void) {
        callbacks.canvas(.with {
            $0.selectorID = selector ?? page.selectorID
            fill(&$0)
        })
    }

    private func drawn(_ fill: (inout Centraid_Core_V1_RoomPdfDrawn) -> Void) -> Centraid_Core_V1_RoomPdfDrawn {
        .with {
            $0.page = page.page
            fill(&$0)
        }
    }

    private func send(_ found: PdfWords) {
        guard !found.washes.isEmpty else {
            settle()
            return
        }
        send {
            $0.pdfDrawn = drawn {
                $0.washes = found.washes.map(Centraid_Core_V1_RoomPdfRect.init)
                $0.words = found.words
            }
        }
    }

    private struct PictureKey: Hashable {
        let path: String?
        let source: Source
        let longest: Int
    }

    private struct FindKey: Hashable {
        let path: String?
        let page: UInt32
        let find: String
    }

    private struct LinesKey: Hashable {
        let path: String?
        let page: UInt32
        let wanted: Bool
    }
}

private struct PdfPageAction: ViewModifier {
    let acts: Bool
    let action: () -> Void

    func body(content: Content) -> some View {
        if acts { content.accessibilityAction(.default, action) } else { content }
    }
}

private struct PdfPageFoot: View {
    let page: PdfPageMessage
    let bare: Bool
    let onTap: (String) -> Void

    var body: some View {
        let keys = !bare && (page.hasPreviousPage || page.hasNextPage)
        if keys || !page.caption.isEmpty {
            HStack(spacing: 12) {
                if keys { key(page.hasPreviousPage ? page.previousPage : nil) }
                Text(page.caption)
                    .kitType(.meta)
                    .foregroundStyle(Surface.body)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity)
                    .accessibilityIdentifier("pdf-page-caption")
                if keys { key(page.hasNextPage ? page.nextPage : nil) }
            }
            .padding(.horizontal, CentraidGeometry.pageMargin)
            .padding(.vertical, 8)
        }
    }

    @ViewBuilder private func key(_ action: Centraid_Core_V1_RoomAction?) -> some View {
        if let action {
            Button { onTap(action.selectorID) } label: {
                CentraidIconView(iconKey: action.icon, tint: Surface.ink, size: 18)
                    .flipsForRightToLeftLayoutDirection(true)
                    .frame(width: 44, height: 44)
                    .bandGround(Circle())
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(action.label)
            .accessibilityIdentifier(action.selectorID)
        } else {
            Color.clear.frame(width: 44, height: 44).accessibilityHidden(true)
        }
    }
}

private struct PdfPageEntry: View {
    let field: Centraid_Core_V1_RoomField
    let size: CGFloat
    let baseline: CGFloat
    let ink: Color
    let callbacks: RoomCallbacks

    var body: some View {
        InPlaceEntry(field: field, font: .custom("Helvetica", fixedSize: size), ink: ink, callbacks: callbacks)
            .padding(.leading, max(size * 0.08, 1))
            .padding(.top, max(baseline - size * 0.92, 0))
    }
}

/// Words typed where they are drawn.
struct InPlaceEntry: View {
    let field: Centraid_Core_V1_RoomField
    let font: Font
    let ink: Color
    var hint = Color(paper: 0x6F6B64)
    let callbacks: RoomCallbacks

    @State private var typed = ""
    @State private var sync = RoomTextSync()
    @FocusState private var focused: Bool
    @Environment(\.roomTyping) private var typing
    @Environment(\.appAccent) private var accent

    private var text: Centraid_Core_V1_RoomText { field.text }

    var body: some View {
        let lines = text.kind == .paragraph
        TextField(
            "",
            text: $typed.onTyping(edited),
            prompt: Text(field.hint).foregroundColor(hint),
            axis: lines ? .vertical : .horizontal
        )
        .font(font)
        .foregroundStyle(ink)
        .tint(accent.fill)
        .textFieldStyle(.plain)
        .autocorrectionDisabled(!lines)
        .submitLabel(lines || text.submitSelectorID.isEmpty ? .return : .next)
        .onSubmit { if !text.submitSelectorID.isEmpty { callbacks.tap(text.submitSelectorID) } }
        .focused($focused)
        .environment(\.colorScheme, .light)
        .accessibilityLabel(field.label)
        .accessibilityHint(field.error)
        .accessibilityIdentifier(field.selectorID)
        .onAppear(perform: take)
        .onChange(of: text.value) { _, remote in adopt(remote) }
        .onChange(of: text.acceptedSeq) { _, _ in adopt(text.value) }
    }

    private func take() {
        sync = typing?.fields[field.selectorID] ?? RoomTextSync()
        let shown = sync.appear(remoteValue: text.value, acceptedSeq: text.acceptedSeq)
        typed = shown.text
        typing?.fields[field.selectorID] = sync
        if let again = shown.again { callbacks.change(field.selectorID, again, .text(shown.text)) }
        focused = field.focused
    }

    private func edited(_ next: String) {
        let kept = RoomTextField.limited(next, to: text.maxChars)
        if kept != next { typed = kept }
        guard sync.sent?.utf8.elementsEqual(kept.utf8) != true else { return }
        let seq = sync.send(kept)
        typing?.fields[field.selectorID] = sync
        callbacks.change(field.selectorID, seq, .text(kept))
    }

    private func adopt(_ remote: String) {
        let taken = sync.take(remote, acceptedSeq: text.acceptedSeq, shown: typed)
        typing?.fields[field.selectorID] = sync
        if let taken { typed = taken }
    }
}
