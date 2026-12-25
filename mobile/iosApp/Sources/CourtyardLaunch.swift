import SwiftUI
import UIKit

/// THE LAUNCH HAND-OFF (#1273). The launch screen is the still mark on the page colour; this overlay
/// draws the same mark in the same place, slides the rooms in clockwise, ticks as the last lands and,
/// the moment the first screen has drawn, glides the mark up into that screen's lockup and only then
/// uncovers the screen, so the mark never crosses its title. It plays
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
    /// Read before the core opens: opening is what makes the first vault.
    var hadVault = false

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

/// WHAT THE LAUNCH SHOWS WHILE THE VAULT OPENS, decided from plain values.
enum VaultLoading {
    enum Stage: Equatable {
        case mark
        case loader
        case still
    }

    static let loaderAfter: Double = 1
    static let stillAfter: Double = 10

    static func stage(after seconds: Double) -> Stage {
        if seconds >= stillAfter { return .still }
        return seconds >= loaderAfter ? .loader : .mark
    }

    /// The wait ends only on a drawn screen or one that names a problem, never on the clock.
    static func ended(drawn: Bool, problem: Bool) -> Bool { drawn || problem }

    static func title(hadVault: Bool) -> String {
        hadVault ? KitWords.VAULT_OPENING_TITLE : KitWords.VAULT_SETTING_UP_TITLE
    }

    /// One directory per vault under `directory`.
    static func hasVault(in directory: String) -> Bool {
        let files = FileManager.default
        return (try? files.contentsOfDirectory(atPath: directory))?.contains {
            files.fileExists(atPath: "\(directory)/\($0)/vault.db")
        } ?? false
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
    @State private var uncovered = false
    @State private var ticked = false
    @State private var stage = VaultLoading.Stage.mark

    private static let size: CGFloat = 128

    var body: some View {
        ZStack(alignment: .topLeading) {
            Surface.page
                .opacity(uncovered ? 0 : 1)
            Group {
                if stage != .mark, !gliding, !reduceMotion {
                    CourtyardLoader(size: Self.size)
                } else {
                    TimelineView(.animation(paused: launch.phase == .done)) { context in
                        let t = reduceMotion || stage != .mark
                            ? CourtyardChoreography.launchLanded
                            : context.date.timeIntervalSince(began)
                        CourtyardMark(face: .whole, size: Self.size, poses: poses(at: t))
                            .onChange(of: t >= CourtyardChoreography.launchLanded) { _, landed in
                                if landed { tick() }
                            }
                    }
                }
            }
            .frame(width: Self.size, height: Self.size)
            .opacity(gliding && !targetIsMark ? 0 : 1)
            .animation(.easeIn(duration: CourtyardTiming.slide * 0.4).delay(CourtyardTiming.slide * 0.5), value: gliding)
            .scaleEffect(gliding ? scaleAtTarget : 1, anchor: .topLeading)
            .offset(x: gliding ? goal.x : centre.x, y: gliding ? goal.y : centre.y)
            .accessibilityHidden(true)

            if stage != .mark {
                message
                    .offset(y: centre.y + Self.size + 32)
                    .opacity(gliding ? 0 : 1)
                    .transition(.opacity)
            }
        }
        .frame(width: screen.width, height: screen.height, alignment: .topLeading)
        .allowsHitTesting(stage != .mark && !gliding)
        .onAppear {
            began = Date()
            if VaultLoading.ended(drawn: launch.screenReady, problem: false) { glide() }
        }
        .onChange(of: launch.screenReady) { _, ready in if ready { glide() } }
        .task {
            var passed = 0.0
            for moment in [VaultLoading.loaderAfter, VaultLoading.stillAfter] {
                try? await Task.sleep(for: .seconds(moment - passed))
                passed = moment
                guard !Task.isCancelled, launch.phase == .landing, !launch.screenReady else { return }
                withAnimation(.easeIn(duration: CourtyardTiming.rise)) {
                    stage = VaultLoading.stage(after: moment)
                }
                AccessibilityNotification.Announcement(
                    stage == .still ? KitWords.VAULT_STILL_WORKING : VaultLoading.title(hadVault: launch.hadVault)
                ).post()
            }
        }
    }

    private var message: some View {
        VStack(spacing: 6) {
            Text(VaultLoading.title(hadVault: launch.hadVault))
                .kitType(.row)
                .fontWeight(.semibold)
                .foregroundStyle(Surface.ink)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("vault-loading-title")
            Text(KitWords.VAULT_LOADING_LINE)
                .kitType(.meta)
                .foregroundStyle(Surface.meta)
            if stage == .still {
                Text(KitWords.VAULT_STILL_WORKING)
                    .kitType(.meta)
                    .foregroundStyle(Surface.meta)
                    .padding(.top, 14)
                    .accessibilityIdentifier("vault-loading-still")
            }
        }
        .multilineTextAlignment(.center)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, 32)
        .frame(width: screen.width)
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
        withAnimation(.easeInOut(duration: CourtyardTiming.slide)) {
            gliding = true
        } completion: {
            withAnimation(.easeOut(duration: CourtyardTiming.uncover)) {
                uncovered = true
            } completion: {
                launch.finish()
            }
        }
    }
}
