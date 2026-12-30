import SwiftUI

struct CropPreviewBounds: PreferenceKey {
    static var defaultValue: Anchor<CGRect>? { nil }
    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) {
        value = nextValue() ?? value
    }
}

struct PhotoEditBlock: View {
    let crop: Centraid_Core_V1_RoomPhotoCrop
    let callbacks: RoomCallbacks

    var body: some View {
        if crop.hasSlider {
            PhotoSliderCard(slider: crop.slider, selectorID: crop.selectorID, callbacks: callbacks)
        } else if crop.hasTrim {
            FilmStrip(trim: crop.trim, selectorID: crop.selectorID, callbacks: callbacks)
        } else {
            PhotoEditStage(crop: crop, callbacks: callbacks)
        }
    }
}

/// Where the photo lies on the stage, in points: the frame the member sees and the whole turned photo
/// it is cut from.
struct PhotoEditPlace: Equatable {
    let frame: CGRect
    let whole: CGRect

    init(_ crop: Centraid_Core_V1_RoomPhotoCrop, in stage: CGSize) {
        let cropping = crop.stage == .crop
        let aspect = cropping ? crop.aspectMilli : crop.finishedAspectMilli
        let shape = aspect > 0 ? CGFloat(aspect) / 1_000 : 1
        let inset: CGFloat = cropping ? 12 : 0
        let room = CGSize(width: max(stage.width - inset * 2, 1), height: max(stage.height - inset * 2, 1))
        let width = min(room.width, room.height * shape)
        let size = CGSize(width: width, height: width / shape)
        frame = CGRect(
            x: (stage.width - size.width) / 2, y: (stage.height - size.height) / 2, width: size.width, height: size.height
        )
        guard !cropping else {
            whole = CGRect(origin: .zero, size: size)
            return
        }
        let wide = size.width * 1_000 / CGFloat(max(crop.cropWMilli, 1))
        let high = size.height * 1_000 / CGFloat(max(crop.cropHMilli, 1))
        whole = CGRect(
            x: -wide * CGFloat(crop.cropXMilli) / 1_000, y: -high * CGFloat(crop.cropYMilli) / 1_000,
            width: wide, height: high
        )
    }
}

/// The photo or video being edited, drawn by the same steps as the copy that is saved.
struct PhotoEditStage: View {
    let crop: Centraid_Core_V1_RoomPhotoCrop
    let callbacks: RoomCallbacks

    @Environment(\.colorScheme) private var scheme
    @Environment(\.displayScale) private var displayScale
    @Environment(FilmPreview.self) private var film: FilmPreview?
    @State private var preview = PhotoEditPreview()
    @State private var room: CGFloat = 0
    @State private var holding = false

    private static let mostEdge = 1_600

    private var plan: PhotoEditPlan { PhotoEditPlan(crop, whole: crop.stage == .crop) }
    private var bare: Bool { holding && crop.hasCompare }
    private var colours: PhotoColours { bare ? PhotoColours() : PhotoColours(crop.colours) }

    var body: some View {
        VStack(spacing: 10) {
            GeometryReader { proxy in
                stage(PhotoEditPlace(crop, in: proxy.size))
                    .environment(\.layoutDirection, .leftToRight)
            }
            .frame(minHeight: 240)
            .onGeometryChange(for: CGFloat.self) { max($0.size.width, $0.size.height) } action: { room = $0 }
            .anchorPreference(key: CropPreviewBounds.self, value: .bounds) { $0 }
            .background(Theme.color("stage", scheme))
            .clipShape(Surface.cardShape)
            .padding(.horizontal, CentraidGeometry.pageMargin)
            if !crop.hint.isEmpty {
                Text(crop.hint)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, CentraidGeometry.pageMargin)
                    .accessibilityHidden(true)
            }
        }
        .padding(.vertical, 8)
        .task(id: LoadKey(ref: crop.photo.ref, ready: room > 0)) { await load() }
        .task(id: CountKey(wanted: crop.histogramWanted, loaded: preview.pixels != nil || preview.failed)) { await count() }
        .onChange(of: colours, initial: true) { _, now in
            preview.show(now)
            film?.colour(now)
        }
        .onChange(of: crop.cut) { _, now in film?.keep(now) }
        .onChange(of: crop.playLabel.isEmpty) { _, still in if still { film?.pause() } }
        .onDisappear { film?.close() }
    }

    private func stage(_ place: PhotoEditPlace) -> some View {
        ZStack(alignment: .topLeading) {
            ZStack(alignment: .topLeading) {
                picture(place.whole)
                if !bare, !crop.drawing.marks.isEmpty, crop.stage != .draw {
                    PhotoMarks(marks: crop.drawing.marks.map(PhotoMark.init))
                }
            }
            .frame(width: place.frame.width, height: place.frame.height, alignment: .topLeading)
            .clipped()
            .offset(x: place.frame.minX, y: place.frame.minY)
            .accessibilityHidden(true)
            touched(place)
            corners(place.frame)
        }
    }

    @ViewBuilder private func touched(_ place: PhotoEditPlace) -> some View {
        switch crop.stage {
        case .crop:
            PhotoCropFrame(crop: crop, frame: place.frame, callbacks: callbacks)
        case .draw:
            PhotoDrawLayer(crop: crop, frame: place.frame, callbacks: callbacks)
        case _ where crop.hasCut:
            filmed(place.frame)
        default:
            Color.clear
                .contentShape(Rectangle())
                .onLongPressGesture(minimumDuration: .infinity) {} onPressingChanged: { holding = $0 }
                .accessibilityElement()
                .accessibilityLabel(crop.photo.alt)
                .accessibilityAddTraits(.isImage)
                .accessibilityIdentifier(crop.selectorID)
        }
    }

    @ViewBuilder private func filmed(_ frame: CGRect) -> some View {
        let plays = !crop.playLabel.isEmpty && film?.player != nil
        Color.clear
            .contentShape(Rectangle())
            .onTapGesture { if plays { film?.toggle() } }
            .accessibilityElement()
            .accessibilityLabel(crop.photo.alt)
            .accessibilityAddTraits(.isImage)
            .accessibilityIdentifier(crop.selectorID)
        if plays, let film {
            FilmPlayKey(label: crop.playLabel, selectorID: crop.selectorID, film: film)
                .offset(x: frame.midX - 32, y: frame.midY - 32)
        }
    }

    @ViewBuilder private func corners(_ frame: CGRect) -> some View {
        if !crop.badge.isEmpty, !bare {
            PhotoStagePill(label: crop.badge)
                .offset(x: max(frame.minX, 0) + 12, y: max(frame.minY, 0) + 12)
        }
        if crop.hasCompare {
            PhotoStageKey(action: crop.compare, onTap: callbacks.tap)
                .offset(x: frame.maxX - 52, y: frame.minY + 8)
        }
    }

    private func picture(_ whole: CGRect) -> some View {
        let upright = plan.turned(whole.size)
        let shift = CGAffineTransform(translationX: whole.minX, y: whole.minY)
        return Group {
            if let image = preview.image {
                Image(decorative: image, scale: 1).resizable().interpolation(.high)
            } else {
                Rectangle().fill(KitHue.color(crop.photo.hueKey, scheme: .light) ?? Surface.fill)
            }
        }
        .overlay {
            if crop.hasCut, let player = film?.player { FilmSurface(player: player) }
        }
        .frame(width: upright.width, height: upright.height)
        .transformEffect(plan.turning(upright).concatenating(shift))
    }

    private struct LoadKey: Hashable {
        let ref: String
        let ready: Bool
    }

    private struct CountKey: Hashable {
        let wanted: Bool
        let loaded: Bool
    }

    private func load() async {
        guard room > 0, let resolve = callbacks.photoPaths, RoomStore.isOpaquePhotoReference(crop.photo.ref) else { return }
        let edge = min(Int((room * displayScale).rounded(.up)), Self.mostEdge)
        if crop.hasCut { return await loadFilm(edge: edge) }
        let place = await resolve([crop.photo.ref])[crop.photo.ref]
        guard !Task.isCancelled else { return }
        async let size = place?.measured()
        await preview.load(place, edge: edge)
        guard let size = await size, !Task.isCancelled else { return }
        send {
            $0.photoMeasured.width = UInt32(size.width)
            $0.photoMeasured.height = UInt32(size.height)
        }
    }

    private func loadFilm(edge: Int) async {
        let place = await callbacks.videoSource?(crop.photo.ref)
        guard !Task.isCancelled else { return }
        async let still: Void = preview.load(place, edge: edge)
        let facts = await film?.open(place)
        film?.colour(colours)
        film?.keep(crop.cut)
        await still
        guard let facts, !Task.isCancelled else { return }
        let upright = facts.upright
        send {
            $0.photoMeasured.width = UInt32(upright.width)
            $0.photoMeasured.height = UInt32(upright.height)
            $0.photoMeasured.lengthMs = facts.milliseconds
            $0.photoMeasured.highDynamicRange = facts.highDynamicRange
            $0.photoMeasured.silent = facts.silent
        }
    }

    private func count() async {
        guard crop.histogramWanted, preview.pixels != nil || preview.failed else { return }
        let pixels = preview.pixels
        let counts = await Task.detached { pixels?.brightness() ?? [UInt32](repeating: 0, count: 256) }.value
        guard !Task.isCancelled else { return }
        send { $0.photoHistogram.counts = counts }
    }

    private func send(_ fill: (inout Centraid_Core_V1_RoomCanvasEvent) -> Void) {
        callbacks.canvas(.with {
            $0.selectorID = crop.selectorID
            fill(&$0)
        })
    }
}

/// The drawing over the photo, by the same strokes as the saved file.
struct PhotoMarks: View {
    let marks: [PhotoMark]

    var body: some View {
        Canvas { context, size in
            context.withCGContext { PhotoMark.draw(marks, in: $0, over: size) }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

/// A word on the photo itself ("Fixed", "Live").
struct PhotoStagePill: View {
    let label: String
    var icon = ""

    var body: some View {
        HStack(spacing: 6) {
            if !icon.isEmpty { CentraidIconView(iconKey: icon, tint: Surface.ink, size: 18) }
            Text(label)
                .kitType(.meta)
                .fontWeight(.semibold)
                .foregroundStyle(Surface.ink)
                .lineLimit(1)
        }
        .padding(.leading, icon.isEmpty ? 12 : 9)
        .padding(.trailing, 12)
        .frame(minHeight: 28)
        .background(Surface.card, in: Capsule())
        .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
        .accessibilityElement(children: .combine)
    }
}

/// A round key on the photo itself.
struct PhotoStageKey: View {
    let action: Centraid_Core_V1_RoomAction
    let onTap: (String) -> Void

    var body: some View {
        Button { onTap(action.selectorID) } label: {
            CentraidIconView(iconKey: action.icon, tint: Surface.ink, size: 18)
                .frame(width: 44, height: 44)
                .background(Surface.card, in: Circle())
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .disabled(!action.enabled)
        .accessibilityLabel(action.label)
        .accessibilityIdentifier(action.selectorID)
    }
}

/// The crop over the whole turned photo: dragged to move it, pinched or pulled by a corner to resize
/// it, always in its shape. The keyboard's arrows move it and plus and minus resize it.
private struct PhotoCropFrame: View {
    let crop: Centraid_Core_V1_RoomPhotoCrop
    let frame: CGRect
    let callbacks: RoomCallbacks

    private enum Grip: Equatable {
        case none, inside
        case corner(right: Bool, bottom: Bool)
    }

    @State private var grip = Grip.none
    @State private var travel = CGSize.zero
    @State private var pinch: CGFloat = 1

    private static let least: CGFloat = 0.05

    private var kept: CGRect {
        CGRect(
            x: CGFloat(crop.cropXMilli) / 1_000, y: CGFloat(crop.cropYMilli) / 1_000,
            width: CGFloat(max(crop.cropWMilli, 1)) / 1_000, height: CGFloat(max(crop.cropHMilli, 1)) / 1_000
        )
    }

    private var live: CGRect {
        switch grip {
        case .corner(let right, let bottom): return pulled(right: right, bottom: bottom)
        default: return resized(by: pinch).moved(travel.width / frame.width, travel.height / frame.height)
        }
    }

    var body: some View {
        let shown = onStage(live)
        ZStack(alignment: .topLeading) {
            CropShade(frame: frame, crop: shown)
                .fill(Color.black.opacity(0.5), style: FillStyle(eoFill: true))
            CropFrame(showsThirds: true)
                .frame(width: shown.width, height: shown.height)
                .offset(x: shown.minX, y: shown.minY)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .contentShape(Rectangle())
        .highPriorityGesture(drag.simultaneously(with: spread))
        .focusable()
        .onKeyPress(keys: Self.keys) { press in
            step(press.key)
            return .handled
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(crop.photo.alt)
        .accessibilityHint(crop.hint)
        .accessibilityValue("\(Int((live.width * 100).rounded())) × \(Int((live.height * 100).rounded()))%")
        .accessibilityAdjustableAction { send(resized(by: $0 == .increment ? 1.1 : 1 / 1.1)) }
        .accessibilityScrollAction { edge in
            switch edge {
            case .top: send(kept.moved(0, -0.05))
            case .bottom: send(kept.moved(0, 0.05))
            case .leading: send(kept.moved(-0.05, 0))
            case .trailing: send(kept.moved(0.05, 0))
            }
        }
        .accessibilityIdentifier(crop.selectorID)
    }

    private var drag: some Gesture {
        DragGesture(minimumDistance: 2)
            .onChanged { value in
                if grip == .none { grip = taken(at: value.startLocation) }
                travel = value.translation
            }
            .onEnded { _ in finish() }
    }

    private var spread: some Gesture {
        MagnifyGesture()
            .onChanged { value in
                grip = .inside
                pinch = max(value.magnification, 0.05)
            }
            .onEnded { _ in finish() }
    }

    private static let keys: Set<KeyEquivalent> = [.leftArrow, .rightArrow, .upArrow, .downArrow, "+", "=", "-"]

    private func step(_ key: KeyEquivalent) {
        switch key {
        case .leftArrow: send(kept.moved(-0.02, 0))
        case .rightArrow: send(kept.moved(0.02, 0))
        case .upArrow: send(kept.moved(0, -0.02))
        case .downArrow: send(kept.moved(0, 0.02))
        case "-": send(resized(by: 1 / 1.1))
        default: send(resized(by: 1.1))
        }
    }

    private func onStage(_ part: CGRect) -> CGRect {
        CGRect(
            x: frame.minX + part.minX * frame.width, y: frame.minY + part.minY * frame.height,
            width: part.width * frame.width, height: part.height * frame.height
        )
    }

    private func taken(at point: CGPoint) -> Grip {
        let shown = onStage(kept)
        let reach = min(28, min(shown.width, shown.height) / 3)
        let right = abs(point.x - shown.maxX) < reach
        let bottom = abs(point.y - shown.maxY) < reach
        guard right || abs(point.x - shown.minX) < reach, bottom || abs(point.y - shown.minY) < reach else { return .inside }
        return .corner(right: right, bottom: bottom)
    }

    private func resized(by scale: CGFloat) -> CGRect {
        let most = min(1 / kept.width, 1 / kept.height)
        let least = max(Self.least / kept.width, Self.least / kept.height)
        let scale = min(max(scale, least), most)
        let size = CGSize(width: kept.width * scale, height: kept.height * scale)
        return CGRect(x: kept.midX - size.width / 2, y: kept.midY - size.height / 2, width: size.width, height: size.height)
            .moved(0, 0)
    }

    /// The opposite corner stays where it is.
    private func pulled(right: Bool, bottom: Bool) -> CGRect {
        let across = travel.width / frame.width * (right ? 1 : -1)
        let down = travel.height / frame.height * (bottom ? 1 : -1)
        let wanted = max((kept.width + across) / kept.width, (kept.height + down) / kept.height)
        let widest = (right ? 1 - kept.minX : kept.maxX) / kept.width
        let highest = (bottom ? 1 - kept.minY : kept.maxY) / kept.height
        let least = max(Self.least / kept.width, Self.least / kept.height)
        let scale = min(max(wanted, least), widest, highest)
        let size = CGSize(width: kept.width * scale, height: kept.height * scale)
        return CGRect(
            x: right ? kept.minX : kept.maxX - size.width, y: bottom ? kept.minY : kept.maxY - size.height,
            width: size.width, height: size.height
        )
    }

    private func finish() {
        let part = live
        grip = .none
        travel = .zero
        pinch = 1
        send(part)
    }

    private func send(_ part: CGRect) {
        func milli(_ value: CGFloat) -> UInt32 { UInt32(max(0, (value * 1_000).rounded())) }
        callbacks.canvas(.with {
            $0.selectorID = crop.selectorID
            $0.photoCrop.cropXMilli = milli(part.minX)
            $0.photoCrop.cropYMilli = milli(part.minY)
            $0.photoCrop.cropWMilli = milli(part.width)
            $0.photoCrop.cropHMilli = milli(part.height)
        })
    }
}

private extension CGRect {
    func moved(_ across: CGFloat, _ down: CGFloat) -> CGRect {
        CGRect(
            x: min(max(minX + across, 0), max(1 - width, 0)), y: min(max(minY + down, 0), max(1 - height, 0)),
            width: width, height: height
        )
    }
}

/// The dim outside the crop: the photo's frame with the crop cut out (even-odd).
private struct CropShade: Shape {
    let frame: CGRect
    let crop: CGRect

    func path(in _: CGRect) -> Path {
        var path = Path(frame)
        path.addRect(crop)
        return path
    }
}

/// The crop's border, its corner handles and, while it moves, the rule-of-thirds lines.
private struct CropFrame: View {
    let showsThirds: Bool

    var body: some View {
        GeometryReader { proxy in
            let size = proxy.size
            ZStack {
                Rectangle().stroke(Color.white, lineWidth: 1)
                if showsThirds {
                    Path { path in
                        for third in [1.0 / 3, 2.0 / 3] {
                            path.move(to: CGPoint(x: size.width * third, y: 0))
                            path.addLine(to: CGPoint(x: size.width * third, y: size.height))
                            path.move(to: CGPoint(x: 0, y: size.height * third))
                            path.addLine(to: CGPoint(x: size.width, y: size.height * third))
                        }
                    }
                    .stroke(Color.white.opacity(0.6), lineWidth: 0.5)
                }
                Path { path in
                    let arm: CGFloat = 18
                    for (x, y, dx, dy) in [
                        (0.0, 0.0, 1.0, 1.0), (size.width, 0.0, -1.0, 1.0),
                        (0.0, size.height, 1.0, -1.0), (size.width, size.height, -1.0, -1.0),
                    ] {
                        path.move(to: CGPoint(x: x + dx * arm, y: y))
                        path.addLine(to: CGPoint(x: x, y: y))
                        path.addLine(to: CGPoint(x: x, y: y + dy * arm))
                    }
                }
                .stroke(Color.white, style: StrokeStyle(lineWidth: 3, lineCap: .square))
            }
        }
    }
}
