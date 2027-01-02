#if os(iOS)
import BackgroundTasks
import Foundation
import UIKit

/// IN-PROCESS iOS BACKGROUND EXECUTION WINDOWS FOR THE RUST QUIC PASS LOOP.
///
/// Three OS windows keep Rust's in-process iroh QUIC backup passes moving:
///
/// 1. `ForegroundGrace` (`UIApplication.shared.beginBackgroundTask`): ~25-30s on
///    swipe-home so an in-flight QUIC pass finishes cleanly.
/// 2. `BGProcessingTask` / `BGAppRefreshTask`: overnight charger + Wi-Fi multi-GB
///    passes (`org.centraid.upload-pass`), one-off nudges (`org.centraid.nudge-pass`),
///    and short periodic refreshes (`org.centraid.sync-pass`).
/// 3. `BGContinuedProcessingTask` (`#available(iOS 26.0, *)`, `org.centraid.continued-pass`):
///    registered at launch and submitted on foreground "Back up now" / long backup
///    passes with live progress updates so QUIC streams continuously even when the
///    member locks the phone.
///
/// **One identifier per window** (#1188, B7). iOS keeps one pending request per identifier,
/// so each window carries its own identifier and every identifier is listed in
/// `BGTaskSchedulerPermittedIdentifiers` in `project.yml` and `Resources/Info.plist`.
///
/// ## The rules a handler here keeps
///
/// * **Register at launch, before any submit.** `CentraidApp.init()` calls [register].
/// * **`setTaskCompleted` on EVERY path, including expiration, exactly once.**
/// * **The next window is Rust's to ask for, on every path.**
/// * **A cold background launch opens the vaults first.**
enum BackgroundPasses {
    /// The short window: iOS grants a `BGAppRefreshTask` seconds, not minutes.
    ///
    /// All four identifiers are the `BGTaskSchedulerPermittedIdentifiers` array
    /// in `project.yml` too: one fact in two files, and a submit of an identifier
    /// the plist does not list terminates the app.
    static let refreshIdentifier = "org.centraid.sync-pass"

    /// The night shift: minutes, on power, with a network.
    static let processingIdentifier = "org.centraid.upload-pass"

    /// The one-off nudge for what is left when the app is closed: minutes, with a network, and
    /// no charger to wait for. Its own identifier, or it would replace the night shift.
    static let nudgeIdentifier = "org.centraid.nudge-pass"

    /// User-initiated long backup run (`BGContinuedProcessingTask`, iOS 26+).
    static let continuedIdentifier = "org.centraid.continued-pass"

    /// Rust's window names (`crates/screens/src/passes/windows.rs`).
    static let periodicWindow = "centraid-sync-pass"
    static let nightWindow = "centraid-night-shift"
    static let nudgeWindow = "centraid-nudge"
    static let continuedWindow = "centraid-continued"

    /// Which identifier carries a window: the one-off is the nudge, a window that needs the
    /// charger is the night shift, and the rest are the app-refresh window.
    static func identifier(for window: Centraid_Core_V1_Window) -> String {
        if window.periodMinutes == 0 { return nudgeIdentifier }
        return window.requiresCharging ? processingIdentifier : refreshIdentifier
    }

    /// The window Rust named, for the identifier iOS woke the app with.
    static func windowName(for identifier: String) -> String {
        switch identifier {
        case processingIdentifier: return nightWindow
        case nudgeIdentifier: return nudgeWindow
        case continuedIdentifier: return continuedWindow
        default: return periodicWindow
        }
    }

    /// Whether the request for `identifier` is a processing request.
    static func isProcessing(_ identifier: String) -> Bool {
        identifier == processingIdentifier || identifier == nudgeIdentifier
    }

    /// What a refresh window is told it has. iOS documents ~30 seconds and
    /// expires the task itself; this is the budget the pass plans against, and
    /// the expiration handler is the truth.
    static let refreshBudgetSeconds: TimeInterval = 25

    /// What a processing window is told it has. iOS grants minutes and decides
    /// the real figure per device and per state of charge; the pass stops at
    /// whichever arrives first, this or the expiration handler.
    static let processingBudgetSeconds: TimeInterval = 8 * 60

    /// How long a window waits for a cold launch to open the vaults and
    /// install the pass before it completes honestly without one.
    static let installWaitSeconds: TimeInterval = 20

    /// Fifteen minutes, the floor WorkManager enforces on the Android half too.
    static let earliestSeconds: TimeInterval = 15 * 60

    /// The shell publishes this only after the runtime's first snapshot succeeds.
    /// A cold window or notification waits for readiness, not just an allocated store.
    @MainActor static var store: ScreenStore? {
        didSet {
            guard let store else { return }
            let waiting = waiters
            waiters.removeAll()
            waiting.values.forEach { $0.resume(returning: store) }
        }
    }

    @MainActor private static var waiters: [UUID: CheckedContinuation<ScreenStore?, Never>] = [:]

    /// WHETHER THE OS TOOK EVERY PERIODIC WINDOW RUST LAST ASKED FOR (`BackgroundProbe`): nil
    /// before the first `ScheduleWindows`, false when Background App Refresh refused one.
    @MainActor private(set) static var registered: Bool?

    /// Install all handlers. **Called once, at launch, before any submit.**
    static func register() {
        register(identifier: refreshIdentifier, budget: refreshBudgetSeconds)
        register(identifier: processingIdentifier, budget: processingBudgetSeconds)
        register(identifier: nudgeIdentifier, budget: processingBudgetSeconds)
        if #available(iOS 26.0, *) {
            registerContinued()
        }
    }

    /// Begin a foreground-initiated long backup run: keep the screen awake and,
    /// on iOS 26+, submit a `BGContinuedProcessingTask` so QUIC continues streaming
    /// even if the member locks the phone.
    @MainActor static func beginLongRun(title: String) {
        StayAwake.hold("backup")
        if #available(iOS 26.0, *) {
            ContinuedRun.shared.begin(title: title)
        }
    }

    /// Forward live backup progress to the active `BGContinuedProcessingTask` (iOS 26+).
    @MainActor static func updateLongRunProgress(fraction: Double, subtitle: String) {
        if #available(iOS 26.0, *) {
            ContinuedRun.shared.update(fraction: fraction, subtitle: subtitle)
        }
    }

    /// End a foreground-initiated long backup run and complete any continued task.
    @MainActor static func endLongRun(success: Bool = true) {
        StayAwake.release("backup")
        if #available(iOS 26.0, *) {
            ContinuedRun.shared.end(success: success)
        }
    }

    @available(iOS 26.0, *)
    private static func registerContinued() {
        // Delivered on the main queue, so the task never leaves the thread it arrived on.
        BGTaskScheduler.shared.register(forTaskWithIdentifier: continuedIdentifier, using: .main) { task in
            guard let continued = task as? BGContinuedProcessingTask else {
                task.setTaskCompleted(success: false)
                return
            }
            let arrived = ArrivedOnMain(task: continued)
            MainActor.assumeIsolated {
                ContinuedRun.shared.attach(arrived.task)
            }
        }
    }

    /// Keep exactly the windows Rust asked for scheduled (`ScheduleWindows`), and answer which
    /// the OS took. A window that requires charging is a processing request (network and
    /// power); a one-off is one too, on power only if it requires charging; the others are
    /// app-refresh requests; a one-off has no earliest date.
    @MainActor static func schedule(_ windows: [Centraid_Core_V1_Window]) -> Centraid_Core_V1_WindowsScheduled {
        var answer = Centraid_Core_V1_WindowsScheduled()
        var refusals: [String] = []
        for window in windows {
            let carrier = identifier(for: window)
            if let refusal = submit(
                identifier: carrier,
                oneOff: window.periodMinutes == 0,
                requiresCharging: window.requiresCharging
            ) {
                answer.refused.append(window.name)
                refusals.append("\(window.name): \(refusal)")
            } else {
                answer.taken.append(window.name)
            }
        }
        answer.refusal = refusals.joined(separator: "; ")
        registered = tookStanding(windows, refused: answer.refused) ?? registered
        return answer
    }

    /// Whether iOS took every periodic window among `windows`; nil when the one-off came alone.
    static func tookStanding(_ windows: [Centraid_Core_V1_Window], refused: [String]) -> Bool? {
        let standing = windows.filter { $0.periodMinutes > 0 }.map(\.name)
        return standing.isEmpty ? nil : Set(standing).isDisjoint(with: refused)
    }

    private static func register(identifier: String, budget: TimeInterval) {
        BGTaskScheduler.shared.register(forTaskWithIdentifier: identifier, using: nil) { task in
            run(task, identifier: identifier, budget: budget)
        }
    }

    private static func run(_ task: BGTask, identifier: String, budget: TimeInterval) {
        let completion = TaskCompletion(task)
        // The window's name, as Rust scheduled it.
        let name = windowName(for: identifier)
        let work = Task { @MainActor in
            // A COLD BACKGROUND LAUNCH HAS NO SESSION YET: opening it is
            // `ShellModel`'s, and the store is published after its first snapshot.
            _ = ShellModel.shared
            guard let store = await installed(within: installWaitSeconds) else {
                // NOT A FAILURE TO CLAIM AS SUCCESS. `false` is the honest
                // answer: no pass ran in this window.
                completion.finish(false)
                return
            }
            // RUST RUNS THE PASS AND ASKS FOR THE NEXT WINDOW (`ScheduleWindows`) on every path.
            let drained = await store.windowGranted(name, budgetMs: UInt64(budget * 1000))
            completion.finish(drained)
        }
        // EXPIRATION IS iOS TAKING THE WINDOW BACK. Cancelling stops the pass
        // at its next part boundary — the spool never loses a sealed part, so
        // the next window resumes where this one stopped — and
        // `setTaskCompleted` is owed on this path too.
        task.expirationHandler = {
            work.cancel()
            Task { @MainActor in store?.windowExpired(name) }
            completion.finish(false)
        }
    }

    /// First finish runtime startup, then release cold platform callbacks. Startup
    /// effects can run through the store directly without depending on publication.
    @MainActor static func start(store: ScreenStore) async -> Bool {
        guard await store.start() else { return false }
        self.store = store
        return true
    }

    /// The store, now or within [seconds], or nil.
    @MainActor static func installed(within seconds: TimeInterval) async -> ScreenStore? {
        if let store { return store }
        let ticket = UUID()
        return await withCheckedContinuation { continuation in
            waiters[ticket] = continuation
            DispatchQueue.main.asyncAfter(deadline: .now() + seconds) {
                MainActor.assumeIsolated {
                    waiters.removeValue(forKey: ticket)?.resume(returning: nil)
                }
            }
        }
    }

    /// Submit one window; the refusal's words, or nil when iOS took it.
    ///
    /// The request classes are not interchangeable: a refresh identifier takes a
    /// `BGAppRefreshTaskRequest` and a processing identifier takes a
    /// `BGProcessingTaskRequest`, and submitting the wrong class for an
    /// identifier is another exception.
    private static func submit(identifier: String, oneOff: Bool, requiresCharging: Bool) -> String? {
        let request: BGTaskRequest
        if isProcessing(identifier) {
            let processing = BGProcessingTaskRequest(identifier: identifier)
            processing.requiresNetworkConnectivity = true
            // ON POWER (#1080) when the window says so: see the header.
            processing.requiresExternalPower = requiresCharging
            request = processing
        } else {
            request = BGAppRefreshTaskRequest(identifier: identifier)
        }
        // A ONE-OFF has no earliest date: iOS may run it as soon as it likes.
        if !oneOff { request.earliestBeginDate = Date(timeIntervalSinceNow: earliestSeconds) }
        // A REFUSAL IS NOT A CRASH. `submit` throws when Background App Refresh
        // is off, and that is a setting, not a bug: the member is told through
        // the registration Rust words (`WindowsScheduled`).
        do {
            try BGTaskScheduler.shared.submit(request)
            return nil
        } catch {
            return error.localizedDescription
        }
    }
}

/// `setTaskCompleted`, EXACTLY ONCE. The pass's answer and the expiration can
/// both arrive, from two threads, and the second must be a no-op.
private final class TaskCompletion: @unchecked Sendable {
    private let task: BGTask
    private let lock = NSLock()
    private var done = false

    init(_ task: BGTask) {
        self.task = task
    }

    func finish(_ success: Bool) {
        lock.lock()
        defer { lock.unlock() }
        guard !done else { return }
        done = true
        task.setTaskCompleted(success: success)
    }
}

/// A continued task handed from its launch handler, which runs on the main queue, to the main
/// actor on that same thread.
@available(iOS 26.0, *)
private struct ArrivedOnMain: @unchecked Sendable {
    let task: BGContinuedProcessingTask
}

/// iOS 26+ `BGContinuedProcessingTask` controller for foreground-initiated long
/// backup passes ("Back up now"), keeping in-process QUIC streaming alive if the
/// member locks the phone and surfacing live progress to the system UI.
@available(iOS 26.0, *)
@MainActor
private final class ContinuedRun {
    static let shared = ContinuedRun()

    private var active = false
    private var title = ""
    private var subtitle = ""
    private var fraction: Double = 0
    private var task: BGContinuedProcessingTask?
    private var completion: TaskCompletion?

    func begin(title: String) {
        active = true
        self.title = title
        subtitle = ""
        fraction = 0
        let request = BGContinuedProcessingTaskRequest(
            identifier: BackgroundPasses.continuedIdentifier,
            title: title,
            subtitle: subtitle
        )
        try? BGTaskScheduler.shared.submit(request)
    }

    func attach(_ task: BGContinuedProcessingTask) {
        let completion = TaskCompletion(task)
        guard active else {
            completion.finish(true)
            return
        }
        self.task = task
        self.completion = completion
        task.progress.totalUnitCount = 1000
        task.progress.completedUnitCount = Int64((min(max(fraction, 0), 1) * 1000).rounded())
        if !subtitle.isEmpty {
            task.updateTitle(title, subtitle: subtitle)
        }
        task.expirationHandler = {
            Task { @MainActor in
                ContinuedRun.shared.expire()
                BackgroundPasses.store?.windowExpired(BackgroundPasses.continuedWindow)
            }
            completion.finish(false)
        }
    }

    func update(fraction: Double, subtitle: String) {
        guard active else { return }
        self.fraction = min(max(fraction, 0), 1)
        if !subtitle.isEmpty {
            self.subtitle = subtitle
        }
        task?.progress.completedUnitCount = Int64((self.fraction * 1000).rounded())
        if !self.subtitle.isEmpty {
            task?.updateTitle(title, subtitle: self.subtitle)
        }
    }

    func end(success: Bool) {
        active = false
        completion?.finish(success)
        task = nil
        completion = nil
    }

    private func expire() {
        active = false
        task = nil
        completion = nil
    }
}

/// A UIKit background task (~25-30s on swipe-home) held while an in-flight QUIC
/// pass finishes cleanly. `endBackgroundTask` is called idempotently on both
/// pass completion and expiration so iOS never terminates the app.
@MainActor
enum StayAwake {
    private static var holders: Set<String> = []

    static func hold(_ work: String) {
        holders.insert(work)
        UIApplication.shared.isIdleTimerDisabled = true
    }

    static func release(_ work: String) {
        holders.remove(work)
        UIApplication.shared.isIdleTimerDisabled = !holders.isEmpty
    }
}

@MainActor
final class ForegroundGrace {
    private var identifier: UIBackgroundTaskIdentifier = .invalid

    init(name: String) {
        identifier = UIApplication.shared.beginBackgroundTask(withName: name) { [weak self] in
            MainActor.assumeIsolated { self?.end() }
        }
    }

    func end() {
        guard identifier != .invalid else { return }
        UIApplication.shared.endBackgroundTask(identifier)
        identifier = .invalid
    }
}

#endif
