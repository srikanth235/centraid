import SwiftUI
import UIKit

/// THE LAUNCH HAND-OFF (#1273). The launch screen is the still mark on the page colour; this overlay
/// draws the same mark in the same place, slides the rooms in clockwise, ticks as the last lands and,
/// the moment the first screen has drawn, glides the mark up into that screen's lockup. It plays
/// only while the core opens: a core that is ready early ends it early, and it never holds the screen.
@MainActor
final class LaunchHandoff: ObservableObject {
    static let shared = LaunchHandoff()

    enum Phase: Equatable {
        case landing
        case gliding
        case done
    }

    @Published private(set) var phase: Phase
    @Published private(set) var screenReady = false

    init(playing: Bool = true) {
        phase = playing ? .landing : .done
    }

    var hidesTarget: Bool { phase != .done }

    func firstScreenDrawn() {
        guard !screenReady else { return }
        screenReady = true
    }

    func beginGlide() {
        guard phase == .landing else { return }
        phase = .gliding
    }

    func finish() {
        phase = .done
    }
}

struct LaunchHandoffState: Equatable {
    var hidesTarget = false
}

private struct LaunchHandoffKey: EnvironmentKey {
    static let defaultValue = LaunchHandoffState()
}

extension EnvironmentValues {
    var launchHandoff: LaunchHandoffState {
        get { self[LaunchHandoffKey.self] }
        set { self[LaunchHandoffKey.self] = newValue }
    }
}

struct LaunchTarget {
    var anchor: Anchor<CGRect>
    var isMark: Bool
}

struct LaunchTargetKey: PreferenceKey {
    static var defaultValue: LaunchTarget? { nil }
    static func reduce(value: inout LaunchTarget?, nextValue: () -> LaunchTarget?) {
        value = value ?? nextValue()
    }
}

extension View {
    func launchTarget(isMark: Bool) -> some View {
        anchorPreference(key: LaunchTargetKey.self, value: .bounds) { LaunchTarget(anchor: $0, isMark: isMark) }
    }
}

struct LaunchOverlay: View {
    @ObservedObject var launch: LaunchHandoff
    let target: CGRect?
    let targetIsMark: Bool
    let screen: CGSize

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var began = Date()
    @State private var gliding = false
    @State private var ticked = false

    private static let size: CGFloat = 128

    var body: some View {
        ZStack(alignment: .topLeading) {
            Surface.page
                .opacity(gliding ? 0 : 1)
            TimelineView(.animation(paused: launch.phase == .done)) { context in
                let t = reduceMotion ? CourtyardChoreography.launchLanded : context.date.timeIntervalSince(began)
                CourtyardMark(face: .whole, size: Self.size, poses: poses(at: t))
                    .onChange(of: t >= CourtyardChoreography.launchLanded) { _, landed in
                        if landed { tick() }
                    }
            }
            .frame(width: Self.size, height: Self.size)
            .opacity(gliding && !targetIsMark ? 0 : 1)
            .animation(.easeIn(duration: CourtyardTiming.handoff * 0.4).delay(CourtyardTiming.handoff * 0.5), value: gliding)
            .scaleEffect(gliding ? scaleAtTarget : 1, anchor: .topLeading)
            .offset(x: gliding ? goal.x : centre.x, y: gliding ? goal.y : centre.y)
        }
        .frame(width: screen.width, height: screen.height, alignment: .topLeading)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .onAppear {
            began = Date()
            if launch.screenReady { glide() }
        }
        .onChange(of: launch.screenReady) { _, ready in if ready { glide() } }
        .task {
            try? await Task.sleep(for: .seconds(6))
            guard !Task.isCancelled else { return }
            glide()
        }
    }

    private var centre: CGPoint {
        CGPoint(x: (screen.width - Self.size) / 2, y: (screen.height - Self.size) / 2)
    }

    private var goal: CGPoint {
        guard let target else { return CGPoint(x: centre.x, y: centre.y - 120) }
        return target.origin
    }

    private var scaleAtTarget: CGFloat {
        guard let target else { return 0.5 }
        return min(target.width, target.height) / Self.size
    }

    private func poses(at t: Double) -> [CourtyardPose] {
        CourtyardRoom.allCases.map { CourtyardChoreography.launch(room: $0, at: t) }
    }

    private func tick() {
        guard !ticked, !reduceMotion else { return }
        ticked = true
        ScreenStore.play(.selection)
    }

    private func glide() {
        guard launch.phase == .landing else { return }
        launch.beginGlide()
        if reduceMotion {
            launch.finish()
            return
        }
        withAnimation(.easeInOut(duration: CourtyardTiming.handoff)) {
            gliding = true
        } completion: {
            launch.finish()
        }
    }
}
