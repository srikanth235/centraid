import SwiftUI

/// The square of a photo a circle shows, measured in the photo's smaller sides.
struct PhotoCircleCut: Equatable {
    let photo: CGSize
    let least: CGFloat
    private(set) var side: CGFloat
    private(set) var middle: CGPoint

    init(pixels: CGSize, circle: Centraid_Core_V1_RoomPhotoCircle) {
        let smaller = max(min(pixels.width, pixels.height), 1)
        photo = CGSize(width: max(pixels.width / smaller, 1), height: max(pixels.height / smaller, 1))
        least = min(max(CGFloat(circle.leastMilli) / 1000, 0.05), 1)
        side = 1
        middle = CGPoint(x: photo.width / 2, y: photo.height / 2)
        guard circle.cropWMilli > 0, circle.cropHMilli > 0 else { return }
        let width = CGFloat(circle.cropWMilli) / 1000
        let height = CGFloat(circle.cropHMilli) / 1000
        side = photo.width < photo.height ? width : height
        middle = CGPoint(
            x: (CGFloat(circle.cropXMilli) / 1000 + width / 2) * photo.width,
            y: (CGFloat(circle.cropYMilli) / 1000 + height / 2) * photo.height
        )
        keepInside()
    }

    /// The photo dragged by `travel` points and pinched by `pinch`, under a circle `across` points wide.
    func moved(by travel: CGSize, pinch: CGFloat, across: CGFloat) -> PhotoCircleCut {
        var next = self
        next.side = side / max(pinch, 0.01)
        next.keepInside()
        let unit = next.side / max(across, 1)
        next.middle.x -= travel.width * unit
        next.middle.y -= travel.height * unit
        next.keepInside()
        return next
    }

    private mutating func keepInside() {
        side = min(max(side, least), 1)
        let half = side / 2
        middle.x = min(max(middle.x, half), photo.width - half)
        middle.y = min(max(middle.y, half), photo.height - half)
    }

    var cropped: Centraid_Core_V1_RoomPhotoCropped {
        func milli(_ part: CGFloat) -> UInt32 { UInt32(max(0, (part * 1000).rounded())) }
        return .with {
            $0.cropXMilli = milli((middle.x - side / 2) / photo.width)
            $0.cropYMilli = milli((middle.y - side / 2) / photo.height)
            $0.cropWMilli = milli(side / photo.width)
            $0.cropHMilli = milli(side / photo.height)
        }
    }
}

/// A photo under a circle that stays where it is: the member drags the photo and pinches it, and it
/// always fills the circle.
struct PhotoCircleCanvasView: View {
    let circle: Centraid_Core_V1_RoomPhotoCircle
    let callbacks: RoomCallbacks

    @Environment(\.colorScheme) private var scheme
    @State private var image: UIImage?
    @State private var travel = CGSize.zero
    @State private var pinch: CGFloat = 1
    /// Where the last gesture left the photo, until the room answers with it.
    @State private var left: PhotoCircleCut?

    private static let height: CGFloat = 420
    private static let widest: CGFloat = 280
    private static let previews: [CGFloat] = [96, 48, 32]

    private var resting: PhotoCircleCut {
        left ?? PhotoCircleCut(pixels: image?.size ?? CGSize(width: 1, height: 1), circle: circle)
    }

    var body: some View {
        VStack(spacing: 0) {
            GeometryReader { proxy in
                let across = min(Self.widest, proxy.size.width - 40)
                stage(across: across, cut: resting.moved(by: travel, pinch: pinch, across: across))
            }
            .frame(height: Self.height)
            .clipShape(Surface.cardShape)
            Text(circle.hint)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 10)
                .accessibilityHidden(true)
            samples
                .padding(.top, 26)
        }
        .environment(\.layoutDirection, .leftToRight)
        .padding(.horizontal, CentraidGeometry.pageMargin)
        .padding(.top, 14)
        .task(id: circle.photo) { await load() }
        .onChange(of: circle) { left = nil }
    }

    private func stage(across: CGFloat, cut: PhotoCircleCut) -> some View {
        ZStack {
            Theme.color("stage", scheme)
            photo(cut, across: across)
            CircleShade(across: across)
                .fill(Color.black.opacity(0.5), style: FillStyle(eoFill: true))
            Circle()
                .strokeBorder(Color.white, lineWidth: 2)
                .frame(width: across, height: across)
        }
        .contentShape(Rectangle())
        .highPriorityGesture(gesture(across: across))
        .focusable()
        .onKeyPress(keys: Self.keys) { press in
            step(press.key, across: across)
            return .handled
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(circle.photo.alt)
        .accessibilityHint(circle.hint)
        .accessibilityValue(sizeValue)
        .accessibilityAdjustableAction { direction in
            settle(resting.moved(by: .zero, pinch: direction == .increment ? 1.1 : 1 / 1.1, across: across))
        }
        .accessibilityScrollAction { edge in
            settle(resting.moved(by: Self.push(toward: edge, across / 8), pinch: 1, across: across))
        }
        .accessibilityIdentifier(circle.selectorID)
    }

    private var sizeValue: String {
        "\(circle.sizeLabel) \(Int((100 / resting.side).rounded()))%"
    }

    private var samples: some View {
        let widest = Self.widest
        let cut = resting.moved(by: travel, pinch: pinch, across: widest)
        return HStack(spacing: 28) {
            ForEach(Self.previews, id: \.self) { side in
                photo(cut, across: side)
                    .frame(width: side, height: side)
                    .clipShape(Circle())
            }
        }
        .accessibilityHidden(true)
    }

    /// The photo placed so that the cut fills a circle in the middle of whatever it is drawn over.
    private func photo(_ cut: PhotoCircleCut, across: CGFloat) -> some View {
        let unit = across / cut.side
        let size = CGSize(width: cut.photo.width * unit, height: cut.photo.height * unit)
        let shift = CGSize(
            width: size.width / 2 - cut.middle.x * unit,
            height: size.height / 2 - cut.middle.y * unit
        )
        return Color.clear
            .overlay {
                Group {
                    if let image {
                        Image(uiImage: image).resizable()
                    } else {
                        KitHue.color(circle.photo.hueKey, scheme: .light) ?? Surface.fill
                    }
                }
                .frame(width: size.width, height: size.height)
                .offset(shift)
            }
            .clipped()
    }

    private func gesture(across: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 0)
            .simultaneously(with: MagnifyGesture())
            .onChanged { value in
                if let drag = value.first { travel = drag.translation }
                if let spread = value.second { pinch = spread.magnification }
            }
            .onEnded { _ in
                settle(resting.moved(by: travel, pinch: pinch, across: across))
            }
    }

    private static let keys: Set<KeyEquivalent> = [
        .leftArrow, .rightArrow, .upArrow, .downArrow, "+", "=", "-",
    ]

    private func step(_ key: KeyEquivalent, across: CGFloat) {
        let hop = across / 24
        let next: PhotoCircleCut
        switch key {
        case .leftArrow: next = resting.moved(by: CGSize(width: -hop, height: 0), pinch: 1, across: across)
        case .rightArrow: next = resting.moved(by: CGSize(width: hop, height: 0), pinch: 1, across: across)
        case .upArrow: next = resting.moved(by: CGSize(width: 0, height: -hop), pinch: 1, across: across)
        case .downArrow: next = resting.moved(by: CGSize(width: 0, height: hop), pinch: 1, across: across)
        case "-": next = resting.moved(by: .zero, pinch: 1 / 1.1, across: across)
        default: next = resting.moved(by: .zero, pinch: 1.1, across: across)
        }
        settle(next)
    }

    private static func push(toward edge: Edge, _ hop: CGFloat) -> CGSize {
        switch edge {
        case .top: CGSize(width: 0, height: hop)
        case .bottom: CGSize(width: 0, height: -hop)
        case .leading: CGSize(width: hop, height: 0)
        case .trailing: CGSize(width: -hop, height: 0)
        }
    }

    private func settle(_ cut: PhotoCircleCut) {
        travel = .zero
        pinch = 1
        guard image != nil else { return }
        let moved = cut.cropped != PhotoCircleCut(pixels: image?.size ?? .zero, circle: circle).cropped
        guard moved || circle.cropWMilli == 0 else { return }
        left = cut
        callbacks.canvas(.with {
            $0.selectorID = circle.selectorID
            $0.photoCrop = cut.cropped
        })
    }

    private func load() async {
        let found: UIImage?
        if circle.photo.contentHash.isEmpty {
            let ref = circle.photo.ref
            let place = await callbacks.photoPaths?([ref])[ref]
            found = await PhotoCircleImage.load(place)
        } else {
            let path = await callbacks.documentFile?(circle.photo.contentHash)
            found = await PhotoCircleImage.load(PhotoContentLocation(path: path, assetIdentifier: nil))
        }
        guard !Task.isCancelled, let found else { return }
        image = found
        if circle.cropWMilli == 0 {
            settle(PhotoCircleCut(pixels: found.size, circle: circle))
        }
    }
}

private enum PhotoCircleImage {
    static let edge = 2048

    @MainActor
    static func load(_ place: PhotoContentLocation?) async -> UIImage? {
        guard let place else { return nil }
        if let asset = place.assetIdentifier,
           let image = await ImageCache.shared.image(forAsset: asset, targetEdge: CGFloat(edge)) {
            return image
        }
        guard let path = place.path else { return nil }
        return await Task.detached(priority: .userInitiated) {
            PhotoEditRenderer.bounded(path: path, edge: edge).map { UIImage(cgImage: $0) }
        }.value
    }
}

private struct CircleShade: Shape {
    let across: CGFloat

    func path(in rect: CGRect) -> Path {
        var path = Path(rect)
        path.addEllipse(in: CGRect(
            x: rect.midX - across / 2, y: rect.midY - across / 2, width: across, height: across
        ))
        return path
    }
}
