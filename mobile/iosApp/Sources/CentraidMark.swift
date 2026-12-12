import SwiftUI

/// The Centraid mark (#1173, courtyard system #1273): four interlocking rounded rooms in a 3×3
/// courtyard around an open square heart, from `design/mockups/CourtyardIcon.dc.html`.
///
/// The geometry is the board's, on a 120 grid centred on (60, 60): an 84×84 courtyard
/// (`[18..102]`) of four 54×24 rounded rooms (`rx = 8`) separated by 6-unit gaps around an open
/// 24×24 square heart (`[48..72]`). Gaps and heart are empty space, so the mark sits cleanly on
/// any surface. The four colours are the brand colours from `design/tokens.toml` (`[brand]`); they
/// do not change in dark.
///
/// A room lit is its colour; a half room is the neutral fill with its colour over the first half,
/// clockwise; a room coming is a dashed outline in its colour; the rest are the neutral fill. A
/// room newly lit fills in; Reduce Motion makes it the plain change.
enum CourtyardGrid {
    static let roomRadius: CGFloat = 8
    static let extent: CGFloat = 92
    static let origin: CGFloat = 14
    static let dash: [CGFloat] = [4, 4]
}

enum CourtyardPalette {
    static let unlit = Surface.fill
    static func brand(_ room: CourtyardRoom) -> Color { Color(room.brandAsset) }
}

struct CourtyardMark: View {
    let face: CourtyardFace
    var size: CGFloat = 32
    var poses: [CourtyardPose] = []
    var celebrates = false
    var label = ""
    var animatesFill = true

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    init(_ wire: Centraid_Core_V1_CourtyardMark, size: CGFloat = 32, celebrates: Bool = false) {
        self.face = CourtyardFace(wire)
        self.size = size
        self.celebrates = celebrates
    }

    init(face: CourtyardFace = .whole, size: CGFloat = 32, poses: [CourtyardPose] = [], celebrates: Bool = false, label: String = "", animatesFill: Bool = true) {
        self.face = face
        self.size = size
        self.poses = poses
        self.celebrates = celebrates
        self.label = label
        self.animatesFill = animatesFill
    }

    var body: some View {
        ZStack(alignment: .topLeading) {
            ForEach(CourtyardRoom.allCases, id: \.rawValue) { room in
                CourtyardRoomView(
                    room: room,
                    state: face.state(of: room),
                    pose: poses.indices.contains(room.rawValue) ? poses[room.rawValue] : CourtyardPose()
                )
            }
        }
        .frame(width: CourtyardGrid.extent, height: CourtyardGrid.extent, alignment: .topLeading)
        .courtyardAnimation(.easeOut(duration: CourtyardTiming.fill), value: face, reduced: reduceMotion || !animatesFill)
        .scaleEffect(size / CourtyardGrid.extent, anchor: .topLeading)
        .frame(width: size, height: size, alignment: .topLeading)
        .onChange(of: face.lit) { old, new in
            if celebrates, new & ~old != 0 { ScreenStore.play(.success) }
        }
        .accessibilityElement()
        .accessibilityLabel(label)
        .accessibilityHidden(label.isEmpty)
    }
}

private struct CourtyardRoomView: View {
    let room: CourtyardRoom
    let state: CourtyardRoomState
    let pose: CourtyardPose

    private var frame: CGRect { room.frame.offsetBy(dx: -CourtyardGrid.origin, dy: -CourtyardGrid.origin) }

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: CourtyardGrid.roomRadius, style: .continuous)
                .fill(CourtyardPalette.unlit)
                .opacity(state == .unlit || state == .half ? 1 : 0)
            RoundedRectangle(cornerRadius: CourtyardGrid.roomRadius, style: .continuous)
                .fill(CourtyardPalette.brand(room))
                .mask(alignment: room.halfAlignment) {
                    Rectangle().frame(
                        width: room.isWide ? frame.width / 2 : frame.width,
                        height: room.isWide ? frame.height : frame.height / 2
                    )
                }
                .opacity(state == .half ? 1 : 0)
            RoundedRectangle(cornerRadius: CourtyardGrid.roomRadius - 1, style: .continuous)
                .inset(by: 1)
                .stroke(CourtyardPalette.brand(room), style: StrokeStyle(lineWidth: 2, dash: CourtyardGrid.dash))
                .opacity(state == .coming ? 1 : 0)
            RoundedRectangle(cornerRadius: CourtyardGrid.roomRadius, style: .continuous)
                .fill(CourtyardPalette.brand(room))
                .opacity(state == .lit ? 1 : 0)
        }
        .frame(width: frame.width, height: frame.height)
        .scaleEffect(pose.scale)
        .offset(x: frame.minX + pose.offset.width, y: frame.minY + pose.offset.height)
        .opacity(pose.opacity)
    }
}

/// One room as the small vertical bar that marks a step: the room's colour solid when it is in, its
/// lower half in colour when it is partly in, a dashed outline in its colour when it is the next
/// step, the neutral fill otherwise.
struct CourtyardBar: View {
    let face: CourtyardFace

    @ScaledMetric(relativeTo: .body) private var height: CGFloat = 22
    @ScaledMetric(relativeTo: .body) private var width: CGFloat = 10
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    init(_ wire: Centraid_Core_V1_CourtyardMark) {
        self.face = CourtyardFace(wire)
    }

    var body: some View {
        let state = face.barState
        let color = face.barRoom.map(CourtyardPalette.brand) ?? CourtyardPalette.unlit
        ZStack {
            RoundedRectangle(cornerRadius: 4, style: .continuous)
                .fill(CourtyardPalette.unlit)
                .opacity(state == .unlit || state == .half ? 1 : 0)
            RoundedRectangle(cornerRadius: 4, style: .continuous)
                .fill(color)
                .mask(alignment: .bottom) { Rectangle().frame(height: state == .half ? height / 2 : height) }
                .opacity(state == .lit || state == .half ? 1 : 0)
            RoundedRectangle(cornerRadius: 3, style: .continuous)
                .inset(by: 1)
                .stroke(color, style: StrokeStyle(lineWidth: 2, dash: [3, 3]))
                .opacity(state == .coming ? 1 : 0)
        }
        .frame(width: width, height: height)
        .courtyardAnimation(.easeOut(duration: CourtyardTiming.fill), value: face, reduced: reduceMotion)
        .accessibilityHidden(true)
    }
}

/// The assistant's avatar in Chat and every place the whole mark stands plain.
struct CentraidMark: View {
    var size: CGFloat = 32

    var body: some View {
        CourtyardMark(face: .whole, size: size)
    }
}
