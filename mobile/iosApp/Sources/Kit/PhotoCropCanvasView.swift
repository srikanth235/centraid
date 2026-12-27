import SwiftUI

struct CropPreviewBounds: PreferenceKey {
    static var defaultValue: Anchor<CGRect>? { nil }
    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) {
        value = nextValue() ?? value
    }
}

/// THE PHOTO EDITOR'S CROP, the fifth canvas (owner ruling 2026-12-01): the photo as Rust turned and
/// flipped it, a crop frame the member drags to move and pinches to resize, keeping its shape, and
/// a straighten slider. Each gesture sends one `photo_crop` event when it ends; Rust keeps the frame
/// inside the photo and answers with the frame it kept.
struct PhotoCropCanvasView: View {
    @Environment(\.colorScheme) private var scheme
    let crop: Centraid_Core_V1_RoomPhotoCrop
    let callbacks: RoomCallbacks

    @State private var location: PhotoContentLocation?
    @State private var dragOffset: CGSize = .zero
    @State private var pinchScale: CGFloat = 1
    @State private var straighten: Double = 0
    @State private var adjusting = false

    @Environment(\.appAccent) private var accent

    private var turnedAspect: CGFloat {
        crop.aspectMilli > 0 ? CGFloat(crop.aspectMilli) / 1000 : 1
    }

    private var committed: CGRect {
        CGRect(
            x: CGFloat(crop.cropXMilli) / 1000,
            y: CGFloat(crop.cropYMilli) / 1000,
            width: CGFloat(max(crop.cropWMilli, 1)) / 1000,
            height: CGFloat(max(crop.cropHMilli, 1)) / 1000
        )
    }

    var body: some View {
        Group {
            if crop.sliderOnly {
                straightenCard
            } else {
                cropStage
            }
        }
        .onAppear { straighten = Double(crop.straighten) }
        .onChange(of: crop.straighten) { _, value in straighten = Double(value) }
        .task(id: crop.photo.ref) {
            guard !crop.sliderOnly, let resolve = callbacks.photoPaths,
                  RoomStore.isOpaquePhotoReference(crop.photo.ref) else { return }
            let loaded = await resolve([crop.photo.ref])
            guard !Task.isCancelled else { return }
            location = loaded[crop.photo.ref]
        }
    }

    private var cropStage: some View {
        VStack(spacing: 12) {
            GeometryReader { proxy in
                let frame = fitted(in: proxy.size)
                let live = liveCrop(in: frame)
                ZStack(alignment: .topLeading) {
                    photo(in: frame)
                    CropShade(frame: frame, crop: live)
                        .fill(Color.black.opacity(0.5), style: FillStyle(eoFill: true))
                        .allowsHitTesting(false)
                    CropFrame(showsThirds: true)
                        .frame(width: live.width, height: live.height)
                        .offset(x: live.minX, y: live.minY)
                        .allowsHitTesting(false)
                }
                .contentShape(Rectangle())
                .gesture(moveGesture(frame: frame).simultaneously(with: pinchGesture(frame: frame)))
                .accessibilityElement()
                .accessibilityLabel(crop.photo.alt)
                .accessibilityHint(crop.hint)
                .accessibilityIdentifier(crop.selectorID)
            }
            .frame(minHeight: 240)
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
            }
        }
        .padding(.vertical, 8)
    }

    private var straightenCard: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(crop.straightenLabel)
                .kitType(.row)
                .monospacedDigit()
                .foregroundStyle(Surface.ink)
            straightenSlider
            .tint(accent.fill)
            .accessibilityLabel(crop.straightenLabel)
            .accessibilityIdentifier("\(crop.selectorID)-straighten")
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .kitCard()
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.vertical, 8)
    }

    private func straightened(_ editing: Bool) {
        if !editing { send(committed, straighten: Int32(straighten)) }
    }

    @ViewBuilder
    private var straightenSlider: some View {
        if #available(iOS 26, *) {
            Slider(
                value: $straighten,
                in: -15...15,
                step: 1,
                neutralValue: 0,
                label: { Text(crop.straightenLabel) },
                onEditingChanged: straightened
            )
        } else {
            Slider(value: $straighten, in: -15...15, step: 1, onEditingChanged: straightened)
        }
    }

    /// The turned photo fitted in the canvas, centred, with a margin.
    private func fitted(in size: CGSize) -> CGRect {
        let inset: CGFloat = 12
        let room = CGSize(width: max(size.width - inset * 2, 1), height: max(size.height - inset * 2, 1))
        var width = room.width
        var height = width / turnedAspect
        if height > room.height {
            height = room.height
            width = height * turnedAspect
        }
        return CGRect(x: (size.width - width) / 2, y: (size.height - height) / 2, width: width, height: height)
    }

    private func photo(in frame: CGRect) -> some View {
        let sideways = crop.quarters % 2 == 1
        let tilt = Angle.degrees(Double(crop.quarters % 4) * 90 + straighten)
        // A tilted photo grows until it still covers its frame.
        let radians = abs(straighten) * .pi / 180
        let cover = cos(radians) + sin(radians) * max(turnedAspect, 1 / turnedAspect)
        return Group {
            if let location {
                ContentImage(
                    path: location.path,
                    assetIdentifier: location.assetIdentifier,
                    targetEdge: max(frame.width, frame.height)
                )
            } else {
                Rectangle().fill(KitHue.color(crop.photo.hueKey, scheme: .light) ?? Surface.fill)
            }
        }
        .frame(width: sideways ? frame.height : frame.width, height: sideways ? frame.width : frame.height)
        .clipped()
        .scaleEffect(x: crop.flipHorizontal ? -1 : 1, y: 1)
        .rotationEffect(tilt)
        .scaleEffect(cover)
        .frame(width: frame.width, height: frame.height)
        .clipped()
        .offset(x: frame.minX, y: frame.minY)
        .accessibilityHidden(true)
    }

    /// The frame as the member is moving or pinching it, in the canvas's points.
    private func liveCrop(in frame: CGRect) -> CGRect {
        let base = CGRect(
            x: frame.minX + committed.minX * frame.width,
            y: frame.minY + committed.minY * frame.height,
            width: committed.width * frame.width,
            height: committed.height * frame.height
        )
        let scale = min(pinchScale, frame.width / max(base.width, 1), frame.height / max(base.height, 1))
        let width = base.width * scale
        let height = base.height * scale
        var rect = CGRect(
            x: base.midX - width / 2 + dragOffset.width,
            y: base.midY - height / 2 + dragOffset.height,
            width: width,
            height: height
        )
        rect.origin.x = min(max(rect.minX, frame.minX), frame.maxX - rect.width)
        rect.origin.y = min(max(rect.minY, frame.minY), frame.maxY - rect.height)
        return rect
    }

    private func moveGesture(frame: CGRect) -> some Gesture {
        DragGesture(minimumDistance: 2)
            .onChanged { value in
                adjusting = true
                dragOffset = value.translation
            }
            .onEnded { _ in finish(frame: frame) }
    }

    private func pinchGesture(frame: CGRect) -> some Gesture {
        MagnifyGesture()
            .onChanged { value in
                adjusting = true
                pinchScale = max(value.magnification, 0.05)
            }
            .onEnded { _ in finish(frame: frame) }
    }

    private func finish(frame: CGRect) {
        let live = liveCrop(in: frame)
        let milli = CGRect(
            x: (live.minX - frame.minX) / frame.width,
            y: (live.minY - frame.minY) / frame.height,
            width: live.width / frame.width,
            height: live.height / frame.height
        )
        dragOffset = .zero
        pinchScale = 1
        adjusting = false
        send(milli, straighten: Int32(straighten))
    }

    private func send(_ rect: CGRect, straighten: Int32) {
        var cropped = Centraid_Core_V1_RoomPhotoCropped()
        cropped.cropXMilli = UInt32(max(0, (rect.minX * 1000).rounded()))
        cropped.cropYMilli = UInt32(max(0, (rect.minY * 1000).rounded()))
        cropped.cropWMilli = UInt32(max(0, (rect.width * 1000).rounded()))
        cropped.cropHMilli = UInt32(max(0, (rect.height * 1000).rounded()))
        cropped.straighten = straighten
        var event = Centraid_Core_V1_RoomCanvasEvent()
        event.selectorID = crop.selectorID
        event.kind = .photoCrop(cropped)
        callbacks.canvas(event)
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
