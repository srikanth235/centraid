import CoreGraphics
import SwiftUI

/// THE FOUR ROOMS OF THE COURTYARD, clockwise from the top: A teal (Apps), B violet (Backups),
/// C gold (Chat), D rose (Data). The bit is the wire's (`CourtyardMark.lit`).
enum CourtyardRoom: Int, CaseIterable {
    case apps, backups, chat, data

    var bit: UInt32 { 1 << UInt32(rawValue) }

    var brandAsset: String {
        switch self {
        case .apps: CentraidAsset.brandTeal
        case .backups: CentraidAsset.brandViolet
        case .chat: CentraidAsset.brandGold
        case .data: CentraidAsset.brandRose
        }
    }

    var frame: CGRect {
        switch self {
        case .apps: CGRect(x: 18, y: 18, width: 54, height: 24)
        case .backups: CGRect(x: 78, y: 18, width: 24, height: 54)
        case .chat: CGRect(x: 48, y: 78, width: 54, height: 24)
        case .data: CGRect(x: 18, y: 48, width: 24, height: 54)
        }
    }

    /// A top or bottom room is wide; its half runs along its width.
    var isWide: Bool { self == .apps || self == .chat }

    /// Where a half-filled room's colour sits: its first half, clockwise.
    var halfAlignment: Alignment {
        switch self {
        case .apps: .leading
        case .backups: .top
        case .chat: .trailing
        case .data: .bottom
        }
    }

    /// The direction a room slides in from, in grid units.
    var entry: CGSize {
        switch self {
        case .apps: CGSize(width: -40, height: 0)
        case .backups: CGSize(width: 0, height: -40)
        case .chat: CGSize(width: 40, height: 0)
        case .data: CGSize(width: 0, height: 40)
        }
    }

    /// The rooms in a mask, clockwise from the top.
    static func rooms(in mask: UInt32) -> [CourtyardRoom] {
        allCases.filter { mask & $0.bit != 0 }
    }
}

enum CourtyardRoomState: Equatable {
    case lit
    case half
    case coming
    case unlit
}

/// A `CourtyardMark` off the wire, with the rules for reading it in one place.
struct CourtyardFace: Equatable {
    var lit: UInt32 = 0
    var half: UInt32 = 0
    var coming: UInt32 = 0
    var bar = false
    var room: UInt32 = 0

    static let whole = CourtyardFace(lit: 0b1111)

    init(lit: UInt32 = 0, half: UInt32 = 0, coming: UInt32 = 0, bar: Bool = false, room: UInt32 = 0) {
        self.lit = lit
        self.half = half
        self.coming = coming
        self.bar = bar
        self.room = room
    }

    init(_ wire: Centraid_Core_V1_CourtyardMark) {
        self.init(lit: wire.lit, half: wire.half, coming: wire.coming, bar: wire.bar, room: wire.room)
    }

    func state(of room: CourtyardRoom) -> CourtyardRoomState {
        if lit & room.bit != 0 { return .lit }
        if half & room.bit != 0 { return .half }
        if coming & room.bit != 0 { return .coming }
        return .unlit
    }

    /// The room a bar marker is: the one named by `lit`, `half` or `coming`, else `room`; nil is the neutral bar.
    var barRoom: CourtyardRoom? {
        for mask in [lit, half, coming, room] {
            if let first = CourtyardRoom.rooms(in: mask).first { return first }
        }
        return nil
    }

    var barState: CourtyardRoomState {
        guard let barRoom else { return .unlit }
        return state(of: barRoom)
    }

    /// The rooms newly lit going from `old` to this face.
    func gained(since old: CourtyardFace) -> [CourtyardRoom] {
        CourtyardRoom.rooms(in: lit & ~old.lit)
    }
}

/// EVERY MOTION IS 600 MS OR LESS (design/behaviour.md): the table is the one place durations live.
enum CourtyardTiming {
    static let ceiling: Double = 0.6
    static let launchRoom: Double = 0.36
    static let launchStagger: Double = 0.06
    static let handoff: Double = 0.45
    static let fill: Double = 0.45
    static let doors: Double = 0.4
    static let loaderCycle: Double = 0.6
    static let breathCycle: Double = 0.6
    static let breathStagger: Double = 0.1
    static let snapBack: Double = 0.3
    static let rise: Double = 0.3
    static let riseStagger: Double = 0.08
    static let welcomeRows = 4

    static var launchTotal: Double { launchRoom + launchStagger * Double(CourtyardRoom.allCases.count - 1) }

    static var riseTotal: Double { rise + riseStagger * Double(welcomeRows - 1) }

    static var all: [Double] {
        [launchTotal, handoff, fill, doors, loaderCycle, breathCycle, snapBack, riseTotal]
    }
}

/// REDUCE MOTION, DECIDED ONCE: a motion is its plain change, so a view gets no animation and
/// the loader stands still.
enum CourtyardMotion {
    static func animation(_ animation: Animation, reduced: Bool) -> Animation? {
        reduced ? nil : animation
    }
}

extension View {
    func courtyardAnimation<V: Equatable>(_ animation: Animation, value: V, reduced: Bool) -> some View {
        self.animation(CourtyardMotion.animation(animation, reduced: reduced), value: value)
    }
}

/// WHERE A ROOM IS, AND HOW IT IS DRAWN, at a moment of a motion.
struct CourtyardPose: Equatable {
    var offset = CGSize.zero
    var opacity = 1.0
    var scale = 1.0
}

/// THE PURE SIDE OF EACH MOTION: a pose, or the room lit, for a time since it began.
enum CourtyardChoreography {
    private static func progress(_ t: Double, start: Double, length: Double) -> Double {
        guard length > 0 else { return 1 }
        return min(max((t - start) / length, 0), 1)
    }

    /// Ease out with a small overshoot, as the launch board's curve.
    static func settle(_ p: Double) -> Double {
        let c1 = 0.9
        let c3 = c1 + 1
        let x = p - 1
        return 1 + c3 * x * x * x + c1 * x * x
    }

    /// The launch: each room slides in from its side, 60 ms after the last.
    static func launch(room: CourtyardRoom, at t: Double) -> CourtyardPose {
        let p = progress(t, start: CourtyardTiming.launchStagger * Double(room.rawValue), length: CourtyardTiming.launchRoom)
        let eased = settle(p)
        let remaining = 1 - eased
        return CourtyardPose(
            offset: CGSize(width: room.entry.width * remaining, height: room.entry.height * remaining),
            opacity: min(p * 3, 1)
        )
    }

    /// When the last room lands, and the launch tick plays.
    static var launchLanded: Double { CourtyardTiming.launchTotal }

    /// The loader: one room lit at a time, going round.
    static func loaderLit(at t: Double) -> UInt32 {
        let step = CourtyardTiming.loaderCycle / Double(CourtyardRoom.allCases.count)
        let index = Int((max(t, 0) / step).rounded(.down)) % CourtyardRoom.allCases.count
        return CourtyardRoom.allCases[index].bit
    }

    /// Doors open: the rooms step out 2 pt, along the way each one sits from the heart, and back.
    static func doors(room: CourtyardRoom, at t: Double) -> CourtyardPose {
        let p = progress(t, start: 0, length: CourtyardTiming.doors)
        let out = sin(p * .pi) * 2
        let away: CGSize
        switch room {
        case .apps: away = CGSize(width: -out, height: -out)
        case .backups: away = CGSize(width: out, height: -out)
        case .chat: away = CGSize(width: out, height: out)
        case .data: away = CGSize(width: -out, height: out)
        }
        return CourtyardPose(offset: away)
    }

    /// Breathing, in order: each room's swell peaks a step after the one before.
    static func breath(room: CourtyardRoom, at t: Double) -> CourtyardPose {
        let cycle = CourtyardTiming.breathCycle * 2
        let shifted = t - CourtyardTiming.breathStagger * Double(room.rawValue)
        let phase = (shifted.truncatingRemainder(dividingBy: cycle) + cycle).truncatingRemainder(dividingBy: cycle) / cycle
        let swell = (1 - cos(phase * 2 * .pi)) / 2
        return CourtyardPose(opacity: 0.55 + 0.45 * swell, scale: 0.94 + 0.06 * swell)
    }

    /// Pull to turn: the lockup mark follows the pull up to a quarter turn.
    static func pullAngle(pull: CGFloat, threshold: CGFloat = 120) -> Double {
        guard threshold > 0 else { return 0 }
        return 90 * Double(min(max(pull, 0), threshold) / threshold)
    }
}

/// THE ALTERNATE APP ICONS: the wire names three, and Light is the default icon.
enum CourtyardAppIcon {
    static let alternates: [String: String?] = ["light": nil, "dark": "AppIconDark", "mono": "AppIconMono"]

    /// The alternate icon's name for the wire's, `.some(nil)` for the default, nil when unknown.
    static func resolve(_ name: String) -> String?? {
        alternates[name]
    }
}
