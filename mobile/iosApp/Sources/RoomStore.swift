import Combine
import CryptoKit
import Foundation
import SwiftUI
import LocalAuthentication
import os
#if os(iOS)
import AVFoundation
import Contacts
import CoreLocation
import EventKit
import Photos
import UIKit
import UniformTypeIdentifiers
import UserNotifications
import VisionKit
@preconcurrency import HealthKit
#endif

private final class RoomDirectoryEnumerationStatus: @unchecked Sendable {
    private let lock = NSLock()
    private var failed = false
    private var partial = false
    var complete: Bool {
        lock.lock()
        defer { lock.unlock() }
        return !failed && !partial
    }
    var canCommit: Bool {
        lock.lock()
        defer { lock.unlock() }
        return !failed
    }
    func fail() {
        lock.lock()
        failed = true
        lock.unlock()
    }
    func markPartial() {
        lock.lock()
        partial = true
        lock.unlock()
    }
}

#if os(iOS)
struct HealthWatchGate {
    private var installing: Set<String>
    private var passWanted = false

    init(installing: Set<String> = []) {
        self.installing = installing
    }

    mutating func heard(_ type: String, failed: Bool) -> Bool {
        let first = installing.remove(type) != nil
        guard !first, !failed, !passWanted else { return false }
        passWanted = true
        return true
    }

    mutating func readStarted() {
        passWanted = false
    }
}

private final class RoomFileWatch: NSObject, NSFilePresenter {
    let presentedItemOperationQueue: OperationQueue
    let presentedItemURL: URL?
    private let root: URL

    init(root: URL, onChange: @escaping () -> Void) {
        self.root = root
        presentedItemURL = root
        presentedItemOperationQueue = OperationQueue()
        presentedItemOperationQueue.maxConcurrentOperationCount = 1
        self.onChange = onChange
        super.init()
    }

    private let onChange: () -> Void

    func presentedItemDidChange() { onChange() }
    func presentedSubitemDidChange(at url: URL) { onChange() }
    func presentedSubitemDidAppear(at url: URL) { onChange() }
    func presentedSubitem(at url: URL, didGain version: NSFileVersion) { onChange() }
    func presentedSubitem(at url: URL, didLose version: NSFileVersion) { onChange() }

    func cancel() {
        NSFileCoordinator.removeFilePresenter(self)
        root.stopAccessingSecurityScopedResource()
    }
}

private final class RoomPhotoLibraryWatch: NSObject, PHPhotoLibraryChangeObserver {
    private let onChange: @Sendable ([String]) -> Void
    /// Every asset the library lists, tracked so a change names what it REMOVED: the platform's own
    /// deletion signal, the only thing the camera roll's "Deleted on your phone" believes.
    private var tracked: PHFetchResult<PHAsset>

    init(onChange: @escaping @Sendable ([String]) -> Void) {
        self.onChange = onChange
        self.tracked = PHAsset.fetchAssets(with: nil)
        super.init()
    }

    func photoLibraryDidChange(_ changeInstance: PHChange) {
        var removed: [String] = []
        if let details = changeInstance.changeDetails(for: tracked) {
            removed = details.removedObjects.map(\.localIdentifier)
            tracked = details.fetchResultAfterChanges
        }
        onChange(removed)
    }
}
#endif

@MainActor
final class RoomStore: ObservableObject {
    typealias ShellEffectPerformer = @MainActor (Centraid_Core_V1_ShellEffect) async -> Centraid_Core_V1_ShellEffectResult.OneOf_Outcome
    typealias NativeFollowReader = @MainActor (Centraid_Core_V1_ShellStoreRead) async -> (Centraid_Core_V1_FollowGrant, String)
    @Published private(set) var activeTab: String = RustScreens.homeTab
    @Published private(set) var stacks: [String: [Centraid_Core_V1_RoomShown]] = [:]
    @Published private(set) var sheet: Centraid_Core_V1_RoomShown?
    /// A CONFIRM A ROOM ASKS OVER ITSELF (discard this form, delete this photo): the room stays
    /// drawn and the confirm is a sheet over it, not the room's body.
    @Published private(set) var overlays: [UInt64: Centraid_Core_V1_RoomShown] = [:]
    @Published private(set) var stage: Centraid_Core_V1_RoomShown?
    /// CHAT'S LIST OF CHATS, drawn over the Chat room from the leading edge; the room under it stays.
    @Published private(set) var drawer: Centraid_Core_V1_RoomShown?
    @Published private(set) var lastTransition: Centraid_Core_V1_RoomTransition = .unspecified
    /// What the member's own act came to when no room could say it. Work the phone does by itself never
    /// lands here: it is logged, and the app that owns it says how it stands.
    @Published private(set) var notice: Centraid_Core_V1_RoomStatusLine?
    /// The room whose photo picker is up, until the core has its answer.
    @Published private(set) var picking: UInt64?
    private var noticeSeq: UInt64 = 0
    private static let logger = Logger(subsystem: "org.centraid.Centraid", category: "Rooms")

    private var presentedRoom: Centraid_Core_V1_RoomShown? { sheet ?? stage ?? drawer ?? topRoom }
    var frontInstance: UInt64? { presentedRoom?.instance }
    /// The front room, when it says how long ago something was.
    var agingInstance: UInt64? { presentedRoom.flatMap { $0.room.tellsTime ? $0.instance : nil } }

    func tell(_ sentence: String?) {
        guard let sentence, !sentence.isEmpty else { return }
        noticeSeq += 1
        notice = .with {
            $0.sentence = sentence
            $0.seq = noticeSeq
            $0.actionLabel = KitWords.DISMISS
        }
    }

    func dismissNotice(_ seq: UInt64) {
        guard notice?.seq == seq else { return }
        notice = nil
    }

    private static func log(_ work: String, _ error: Error) {
        logger.error("\(work, privacy: .public): \(coreFailureSentence(error), privacy: .public)")
    }

    var onAppearanceChanged: ((ColorScheme?) -> Void)?
    /// A chat room arrived that this store had not shown: the facts it decides its phase from are
    /// pushed again, since one sent before a vault was open may not have been kept.
    var onChatRoomShown: (() -> Void)?
    private var chatRoomsShown: Set<UInt64> = []
    var onOpenScreenRoute: ((Centraid_Core_V1_Route) -> Void)?

    private let core: any ScreenCore
    @Published private(set) var photoContentScope = UUID()
    private let shellEffectPerformer: ShellEffectPerformer?
    private let nativeFollowReader: NativeFollowReader?
    private let lockerFill: LockerFill?
    private var claimedEffectIDs: Set<UInt64> = []
    private var answeredEffectIDs: Set<UInt64> = []
    private var pumpTask: Task<Void, Never>?
    private var effectTask: Task<Void, Never>?
    private var coreEffectTasks: [UUID: Task<Void, Never>] = [:]
    private struct Render {
        let instance: UInt64
        let task: Task<Void, Never>
    }

    private var renders: [String: Render] = [:]
    private var locationRequests: [UInt64: CurrentLocationRequest] = [:]
    private var changeTask: Task<Void, Never>?
    private let documentText = DocumentTextIndex()
    private var widgetSyncGeneration: UInt64 = 0
    private var started = false
    private var starting = false
    private var widgetRoom: (owner: String, key: String)?

    func openWidgetRoom(_ key: String, owner: String) async {
        guard !key.isEmpty, Notifications.widgetOwner == owner else { return }
        guard started else {
            widgetRoom = (owner, key)
            return
        }
        await open(key: key)
    }
    private var pendingDeepLinks: [(url: URL, ownerVaultId: String)] = []
    private var ownerContext: LAContext?
    private var activeOwnerCheck: (effect: Centraid_Core_V1_ShellEffect, instance: UInt64)?
    private var ownerCheckGeneration: UInt64 = 0
    private var secureEpochFloor: UInt64 = 0
    private var roomRevisionByInstance: [UInt64: UInt64] = [:]
    private var secureRevisionFloorByInstance: [UInt64: UInt64] = [:]
    private var backgrounded = false
    private var phoneWatchTokens: [String: NSObjectProtocol] = [:]
    #if os(iOS)
    // EventKit posts changes through live stores. The snapshot readers release theirs
    // after each pass, so both connected sources share one store for notifications.
    private(set) var eventWatchStore: EKEventStore?
    private var cameraRollWatcher: RoomPhotoLibraryWatch?
    private var cameraRollPrompts = 0
    private var healthWatchStore: HKHealthStore?
    private weak var activeShareController: UIActivityViewController?
    #endif
    private var healthWatchQueries: [HKObserverQuery] = []
    private var healthWatchGate = HealthWatchGate()
    private let filesWatchers = FolderWatches()
    private var roomFilesWalks: [String: FileFollowWalk] = [:]
    private var fileTriggerScheduled = false
    private var cameraRollTriggerScheduled = false
    /// What PhotoKit said was deleted since the last pass that carried it (full access only).
    private var cameraRollRemoved: Set<String> = []
    private var shareInDrainInFlight = false
    private var shareInboxReady = false
    private var pendingShareInbox: URL?

    init(
        core: any ScreenCore, shellEffectPerformer: ShellEffectPerformer? = nil,
        nativeFollowReader: NativeFollowReader? = nil, lockerFill: LockerFill? = nil
    ) {
        self.core = core
        self.lockerFill = lockerFill
        self.shellEffectPerformer = shellEffectPerformer
        self.nativeFollowReader = nativeFollowReader
    }

    var currentStack: [Centraid_Core_V1_RoomShown] {
        stacks[activeTab] ?? []
    }

    var topRoom: Centraid_Core_V1_RoomShown? {
        currentStack.last
    }

    func start() async {
        guard !started, !starting else { return }
        starting = true
        Self.cleanupTemporaryPickedFiles()
        let stream = core.roomUpdates
        pumpTask = Task { [weak self] in
            for await shown in stream {
                if Task.isCancelled { break }
                self?.apply(shown)
            }
        }
        let effects = core.effects
        effectTask = Task { [weak self] in
            for await effect in effects {
                if Task.isCancelled { break }
                if case .storeRead? = effect.kind {
                    self?.scheduleCoreEffect(effect)
                } else {
                    await self?.answerCoreEffect(effect)
                }
            }
        }
        let changes = core.changes
        changeTask = Task { [weak self] in
            for await change in changes {
                if Task.isCancelled { break }
                if let self, self.started, !self.backgrounded,
                   ["document", "shelf", "vault"].contains(change.table) {
                    self.documentText.refresh(core: self.core, switched: change.table != "document")
                }
                if change.table == "vault" {
                    self?.cancelLocationRequests()
                    self?.resetPhotoContent()
                }
                if change.table == "appearance" || change.table == "shelf" { await self?.refreshAppearance() }
                if change.table == "shelf" || change.table == LockerFill.change { self?.lockerFill?.say() }
                if change.table == "shelf" || change.table == "vault" {
                    await self?.observeStoreAccess()
                }
                if change.table == "shelf" || change.table == "vault", let self {
                    if change.table == "vault" { self.clearGlances() }
                    await Notifications.launch(core: self.core)
                    await self.refreshWidgetSnapshots()
                } else if change.table == "widget.snapshots" {
                    await self?.refreshWidgetSnapshots()
                }
            }
        }
        await refreshAppearance()
        await observeStoreAccess()
        await open(key: "home", tab: RustScreens.homeTab, root: true)
        started = true
        starting = false
        if let link = widgetRoom {
            widgetRoom = nil
            await openWidgetRoom(link.key, owner: link.owner)
        }
        if !backgrounded { documentText.refresh(core: core) }
        let deepLinks = pendingDeepLinks
        pendingDeepLinks.removeAll()
        for link in deepLinks { await open(deepLink: link.url, ownerVaultId: link.ownerVaultId) }
        #if DEBUG
        if let key = ProcessInfo.processInfo.environment["CENTRAID_DEV_ROOM"], !key.isEmpty {
            let events = (ProcessInfo.processInfo.environment["CENTRAID_DEV_EVENTS"] ?? "")
                .split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
            Task { await launchDevRoom(key: key, events: events) }
        }
        #endif
        requestShareInboxDrain()
    }

    #if DEBUG
    private var stateWaiters: [CheckedContinuation<Void, Never>] = []

    private func resumeStateWaiters() {
        let waiting = stateWaiters
        stateWaiters.removeAll()
        waiting.forEach { $0.resume() }
    }


    private func settled() async {
        while true {
            if let shown = presentedRoom, case .loading? = shown.room.state {
                await withCheckedContinuation { stateWaiters.append($0) }
            } else if presentedRoom != nil {
                return
            } else {
                await withCheckedContinuation { stateWaiters.append($0) }
            }
        }
    }

    /// `shell:more` and `shell:filter` reach the controls the shell draws itself, through the code a tap on them
    /// runs: the view that owns the control takes the request, whenever it appears.
    private func postShellEvent(_ name: String) async {
        DevShell.shared.pending = name
        for await pending in DevShell.shared.$pending.values where pending == nil { break }
    }

    private var chatThread: Centraid_Core_V1_RoomChatThread? {
        for block in presentedRoom?.room.ready.blocks ?? [] {
            if case .chatThread(let thread)? = block.kind { return thread }
        }
        return nil
    }

    /// `say:What is due?` asks Chat a question and waits for the whole answer. A launch can still replace the
    /// room between typing and sending, so a question the thread does not show is sent again.
    private func say(_ question: String) async {
        let before = chatThread?.messages.count ?? 0
        while (chatThread?.messages.count ?? 0) <= before {
            guard let instance = presentedRoom?.instance, let composer = chatThread?.composer, composer.enabled else {
                await withCheckedContinuation { stateWaiters.append($0) }
                continue
            }
            let seq = composer.draft.acceptedSeq + 1
            var typed = Centraid_Core_V1_RoomChange()
            typed.selectorID = composer.textSelectorID
            typed.seq = seq
            typed.text = question
            await sendRoomRequest(Self.roomSend(instance: instance, event: .change(typed)), instance: instance)
            var tap = Centraid_Core_V1_RoomTap()
            tap.selectorID = composer.sendSelectorID
            tap.fieldSelectorID = composer.textSelectorID
            tap.seq = seq + 1
            await sendRoomRequest(Self.roomSend(instance: instance, event: .tap(tap)), instance: instance)
            if (chatThread?.messages.count ?? 0) <= before {
                await withCheckedContinuation { stateWaiters.append($0) }
            }
        }
        while let thread = chatThread, thread.composer.streaming || thread.messages.last?.mine == true {
            await withCheckedContinuation { stateWaiters.append($0) }
        }
    }

    private func launchDevRoom(key: String, events: [String]) async {
        if key != "home" { await open(key: key) }
        await settled()
        if key != "home", presentedRoom.map({ $0.room.key == "home" || $0.room.key == "welcome" }) ?? true {
            FileHandle.standardOutput.write(Data("centraid-dev-refused\n".utf8))
        }
        for id in events {
            if id.hasPrefix("shell:") {
                await postShellEvent(id)
                continue
            }
            if id.hasPrefix("say:") {
                await say(String(id.dropFirst(4)))
                continue
            }
            guard let target = presentedRoom else { break }
            var tap = Centraid_Core_V1_RoomTap()
            tap.selectorID = String(id.drop(while: { $0 == "#" }))
            await sendRoomRequest(Self.roomSend(instance: target.instance, event: .tap(tap)), instance: target.instance)
            await settled()
        }
        FileHandle.standardOutput.write(Data("centraid-dev-ready\n".utf8))
    }
    #endif

    func stop() {
        cancelLocationRequests()
        documentText.stop()
        resetPhotoContent()
        started = false
        starting = false
        pumpTask?.cancel()
        pumpTask = nil
        effectTask?.cancel()
        effectTask = nil
        coreEffectTasks.values.forEach { $0.cancel() }
        coreEffectTasks.removeAll()
        renders.values.forEach { $0.task.cancel() }
        renders.removeAll()
        cancelOwnerCheck()
        changeTask?.cancel()
        changeTask = nil
        phoneWatchTokens.values.forEach(NotificationCenter.default.removeObserver)
        phoneWatchTokens.removeAll()
        #if os(iOS)
        eventWatchStore = nil
        if let cameraRollWatcher {
            PHPhotoLibrary.shared().unregisterChangeObserver(cameraRollWatcher)
        }
        cameraRollWatcher = nil
        if let healthWatchStore {
            healthWatchQueries.forEach(healthWatchStore.stop)
        }
        healthWatchStore = nil
        #endif
        healthWatchQueries.removeAll()
        filesWatchers.cancel()
        #if os(iOS)
        activeShareController?.dismiss(animated: false)
        activeShareController = nil
        #endif
    }

    func open(key: String, tab: String = RustScreens.homeTab, root: Bool = false) async {
        var open = Centraid_Core_V1_RoomOpen()
        open.key = key
        open.tab = tab
        open.root = root
        open.platform = "ios"
        open.timeZone = TimeZone.current.identifier
        open.photoDeleteSupported = Self.photoDeleteSupported
        open.biometry = OwnerCheckOutcome.biometry
        open.firstWeekday = Self.firstWeekday
        open.currency = Locale.current.currency?.identifier ?? ""
        open.noCamera = !VNDocumentCameraViewController.isSupported
        open.cannotOpen = cannotOpen
        var roomReq = Centraid_Core_V1_RoomRequest()
        roomReq.kind = .open(open)
        await sendRoomRequest(roomReq)
    }

    func open(deepLink: URL, ownerVaultId: String = "") async {
        guard started else {
            pendingDeepLinks.append((deepLink, ownerVaultId))
            return
        }
        var open = Centraid_Core_V1_RoomOpen()
        open.deepLink = deepLink.absoluteString
        open.ownerVaultID = ownerVaultId
        open.platform = "ios"
        open.timeZone = TimeZone.current.identifier
        open.photoDeleteSupported = Self.photoDeleteSupported
        open.biometry = OwnerCheckOutcome.biometry
        open.firstWeekday = Self.firstWeekday
        open.currency = Locale.current.currency?.identifier ?? ""
        open.noCamera = !VNDocumentCameraViewController.isSupported
        open.cannotOpen = cannotOpen
        var roomReq = Centraid_Core_V1_RoomRequest()
        roomReq.kind = .open(open)
        await sendRoomRequest(roomReq)
    }

    private static var firstWeekday: UInt32 {
        UInt32((Calendar.current.firstWeekday + 5) % 7 + 1)
    }

    private lazy var cannotOpen = Self.closedSchemes()

    private static func closedSchemes() -> [String] {
        ["tel", "sms", "mailto"].filter { scheme in
            URL(string: "\(scheme):0").map { !UIApplication.shared.canOpenURL($0) } ?? true
        }
    }

    private static var photoDeleteSupported: Bool {
        #if os(iOS)
        true
        #else
        return false
        #endif
    }

    func lifecycle(foreground: Bool) {
        if !foreground {
            cancelLocationRequests()
            documentText.stop()
            if !backgrounded {
                secureEpochFloor &+= 1
                backgrounded = true
                #if canImport(UIKit)
                ImageCache.shared.clear()
                #endif
            }
            cancelOwnerCheck()
            roomFilesWalks.removeAll()
            notice = nil
            for tab in Array(stacks.keys) {
                stacks[tab] = stacks[tab]?.map { $0.room.secure ? Self.maskSecureRoom($0) : $0 }
            }
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) {
                sheet = nil
                stage = nil
                DocumentPreview.shared.leave()
            }
            activeShareController?.dismiss(animated: false)
            activeShareController = nil
        } else {
            backgrounded = false
            cannotOpen = Self.closedSchemes()
            if started {
                lockerFill?.say()
                documentText.refresh(core: core)
            }
        }
        let roomReq = Self.lifecycleRequest(foreground ? .foreground : .background)
        Task { [weak self] in
            if foreground { await self?.observeStoreAccess() }
            await self?.sendRoomRequest(roomReq, quiet: true)
        }
    }

    private static func lifecycleRequest(_ phase: Centraid_Core_V1_RoomLifecycle.Phase) -> Centraid_Core_V1_RoomRequest {
        .with { $0.kind = .lifecycle(.with { $0.phase = phase }) }
    }

    var waitForLock: @Sendable (ContinuousClock.Instant, Duration) async throws -> Void = {
        try await Task.sleep(until: $0, tolerance: $1, clock: .continuous)
    }
    private(set) var lockTimer: Task<Void, Never>?

    private func askWhenLockIsDue(inMs: UInt64) {
        lockTimer?.cancel()
        lockTimer = nil
        guard inMs > 0 else { return }
        // The core supplies the time remaining. Queueing the task and coalescing
        // its wake with other timers must not extend the unlocked interval.
        let deadline = ContinuousClock().now.advanced(by: .milliseconds(Int64(clamping: inMs)))
        let wait = waitForLock
        lockTimer = Task { [weak self] in
            guard (try? await wait(deadline, .zero)) != nil, !Task.isCancelled else { return }
            self?.lockTimer = nil
            await self?.sendRoomRequest(Self.lifecycleRequest(.idle), quiet: true)
        }
    }

    var waitForMinute: @Sendable (Duration) async throws -> Void = {
        try await Task.sleep(for: $0, tolerance: .zero)
    }

    /// If the request crossed a minute or the clock moved, catch up once before sleeping.
    static func nextMinuteWait(start: Date, now: Date) -> Duration {
        let next = ((start.timeIntervalSince1970 / 60).rounded(.down) + 1) * 60
        let left = next - now.timeIntervalSince1970
        guard left > 0, left <= 60 else { return .milliseconds(1) }
        return max(.milliseconds(1), .seconds(left))
    }

    /// Ask now, then at each wall-minute boundary while this room is in front.
    func keepTime(of instance: UInt64) async {
        while !Task.isCancelled {
            let start = Date()
            await sendRoomRequest(Self.roomSend(instance: instance, event: .minute(.init())), instance: instance, quiet: true)
            let delay = Self.nextMinuteWait(start: start, now: Date())
            do {
                try await waitForMinute(delay)
            } catch {
                return
            }
        }
    }

    // HealthKit deliberately does not reveal read access. Never infer it from
    // write authorization or an empty query.
    private static func currentStoreGrant(_ system: String) -> Centraid_Core_V1_FollowGrant? {
        #if os(iOS)
        switch system {
        case "contacts": return followGrant(CNContactStore.authorizationStatus(for: .contacts))
        case "calendar": return followGrant(EKEventStore.authorizationStatus(for: .event))
        case "reminders": return followGrant(EKEventStore.authorizationStatus(for: .reminder))
        case "camera_roll": return followGrant(PHPhotoLibrary.authorizationStatus(for: .readWrite))
        default: return nil
        }
        #else
        return nil
        #endif
    }

    #if os(iOS)
    func observedStoreAccess(_ access: (String) -> Centraid_Core_V1_FollowGrant?) -> Centraid_Core_V1_FollowRequest {
        var follow = Centraid_Core_V1_FollowRequest()
        follow.verb = .observeAccess
        for system in ["contacts", "calendar", "reminders", "camera_roll"] {
            let grant = access(system)
            if system == "camera_roll", grant == .limited, cameraRollPrompts > 0 { continue }
            follow.access[system] = grant
        }
        return follow
    }
    #endif

    private func observeStoreAccess() async {
        #if os(iOS)
        let follow = observedStoreAccess(Self.currentStoreGrant)
        if follow.access["camera_roll"] != .granted { cameraRollRemoved.removeAll() }
        var request = Centraid_Core_V1_Request()
        request.kind = .follow(follow)
        _ = try? await core.call(request)
        #endif
    }

    private static func isLocked(_ open: Centraid_Core_V1_RoomShown?, by page: Centraid_Core_V1_RoomShown) -> Bool {
        guard let open else { return false }
        return page.room.secure && open.room.secure && open.tab == page.tab && open.revision < page.revision
    }

    private static func maskSecureRoom(_ shown: Centraid_Core_V1_RoomShown) -> Centraid_Core_V1_RoomShown {
        var masked = shown
        var room = Centraid_Core_V1_Room()
        room.secure = true
        room.state = .loading(Centraid_Core_V1_RoomLoading())
        masked.room = room
        return masked
    }

    private var sendChain: Task<Void, Never>?
    private final class QueuedEdit {
        let instance: UInt64
        var event: Centraid_Core_V1_RoomEvent.OneOf_Kind

        init(_ instance: UInt64, _ event: Centraid_Core_V1_RoomEvent.OneOf_Kind) {
            self.instance = instance
            self.event = event
        }

        func extend(_ instance: UInt64, _ next: Centraid_Core_V1_RoomEvent.OneOf_Kind) -> Bool {
            guard self.instance == instance, Self.continues(event, next) else { return false }
            event = next
            return true
        }

        private static func continues(_ held: Centraid_Core_V1_RoomEvent.OneOf_Kind, _ next: Centraid_Core_V1_RoomEvent.OneOf_Kind) -> Bool {
            if case .change(let a) = held, case .change(let b) = next {
                guard case .text? = a.value, case .text? = b.value else { return false }
                return a.selectorID == b.selectorID && b.seq > a.seq
            }
            guard case .canvas(let heldCanvas) = held, case .canvas(let nextCanvas) = next,
                  heldCanvas.selectorID == nextCanvas.selectorID,
                  case .noteEdit(let a)? = heldCanvas.kind, case .noteEdit(let b)? = nextCanvas.kind,
                  b.seq > a.seq else { return false }
            guard a.body == b.body else { return a.title == b.title && typesOn(from: a, to: b) }
            let last = max(a.title.utf16.count - 1, 0)
            return b.title.hasPrefix(a.title) && isOneWord(b.title.utf16.dropFirst(last))
        }

        private static func typesOn(from held: Centraid_Core_V1_RoomNoteEdited, to next: Centraid_Core_V1_RoomNoteEdited) -> Bool {
            let (a, b) = (Array(held.body.utf16), Array(next.body.utf16))
            let (from, to) = (Int(held.caret), Int(next.caret))
            guard from <= a.count, from < to, to - from == b.count - a.count else { return false }
            guard a[..<from] == b[..<from], a[from...] == b[to...] else { return false }
            return isOneWord(b[max(from - 1, 0) ..< to])
        }

        /// The core continues a list from the words before a Return, and takes words with a space between them for a paste.
        private static func isOneWord(_ letters: some Sequence<UInt16>) -> Bool {
            var ended = false
            for letter in letters {
                if letter == 10 || (ended && letter != 32) { return false }
                ended = letter == 32
            }
            return true
        }
    }
    private var editTail: QueuedEdit?
    private var latestEdit: [UInt64: QueuedEdit] = [:]
    @Published private var editStatus: [UInt64: String] = [:]
    #if os(iOS)
    private var editGrace: ForegroundGrace?
    #endif

    func presentingEdits(in shown: Centraid_Core_V1_RoomShown) -> Centraid_Core_V1_RoomShown {
        guard let label = editStatus[shown.instance], case .ready(var ready)? = shown.room.state else { return shown }
        var result = shown
        for index in ready.blocks.indices {
            guard case .noteEditor(var editor)? = ready.blocks[index].kind else { continue }
            if editor.hasAutosave {
                editor.autosave.label = label
                editor.autosave.refused = latestEdit[shown.instance] == nil
                editor.autosave.phase = editor.autosave.refused ? .refused : .saving
                ready.blocks[index].kind = .noteEditor(editor)
                result.room.state = .ready(ready)
            } else {
                result.room.header.title = label
            }
            break
        }
        return result
    }

    /// Letters typed while the core is busy join the edit still waiting, so it answers once for them all.
    private func enqueueEdit(_ instance: UInt64, _ event: Centraid_Core_V1_RoomEvent.OneOf_Kind) {
        if editTail?.extend(instance, event) == true { return }
        let edit = QueuedEdit(instance, event)
        editTail = edit
        if case .canvas = event {
            latestEdit[instance] = edit
            if editStatus[instance] != KitWords.PENDING { editStatus[instance] = KitWords.PENDING }
            #if os(iOS)
            if editGrace == nil { editGrace = ForegroundGrace(name: "Save edits") }
            #endif
        }
        let previous = sendChain
        sendChain = Task { [weak self] in
            await previous?.value
            guard let self else { return }
            if editTail === edit { editTail = nil }
            let request = Self.roomSend(instance: instance, event: edit.event)
            let sent = await sendRoomRequest(request, instance: instance)
            guard latestEdit[instance] === edit else { return }
            latestEdit[instance] = nil
            editStatus[instance] = sent ? nil : KitWords.CORE_REQUEST_FAILED
            #if os(iOS)
            if latestEdit.isEmpty {
                editGrace?.end()
                editGrace = nil
            }
            #endif
        }
    }

    func send(instance: UInt64, event: Centraid_Core_V1_RoomEvent.OneOf_Kind) {
        switch event {
        case .canvas(let canvas):
            switch canvas.kind {
            case .noteEdit, .noteFormat: return enqueueEdit(instance, event)
            default: break
            }
        case .change(let change):
            if case .text? = change.value { return enqueueEdit(instance, event) }
        default: break
        }
        enqueue(Self.roomSend(instance: instance, event: event), instance: instance)
    }

    private static func roomSend(instance: UInt64, event: Centraid_Core_V1_RoomEvent.OneOf_Kind) -> Centraid_Core_V1_RoomRequest {
        var roomEvent = Centraid_Core_V1_RoomEvent()
        roomEvent.kind = event
        var send = Centraid_Core_V1_RoomSend()
        send.instance = instance
        send.event = roomEvent
        var roomReq = Centraid_Core_V1_RoomRequest()
        roomReq.kind = .send(send)
        return roomReq
    }

    /// In order, one at a time: a form's last field change must reach the core before the Save
    /// tap that follows it, or the save reads the field as it was.
    private func enqueue(_ roomReq: Centraid_Core_V1_RoomRequest, instance: UInt64? = nil, quiet: Bool = false) {
        editTail = nil
        let previous = sendChain
        sendChain = Task { [weak self] in
            await previous?.value
            await self?.sendRoomRequest(roomReq, instance: instance, quiet: quiet)
        }
    }

    func tap(instance: UInt64, selectorID: String, field: String = "", seq: UInt64 = 0) {
        guard !selectorID.isEmpty else { return }
        var tap = Centraid_Core_V1_RoomTap()
        tap.selectorID = selectorID
        tap.fieldSelectorID = field
        tap.seq = seq
        send(instance: instance, event: .tap(tap))
    }

    func change(
        instance: UInt64,
        selectorID: String,
        seq: UInt64,
        value: Centraid_Core_V1_RoomChange.OneOf_Value
    ) {
        guard !selectorID.isEmpty else { return }
        var change = Centraid_Core_V1_RoomChange()
        change.selectorID = selectorID
        change.seq = seq
        change.value = value
        send(instance: instance, event: .change(change))
    }

    func sendCanvas(instance: UInt64, event: Centraid_Core_V1_RoomCanvasEvent) {
        guard !event.selectorID.isEmpty else { return }
        send(instance: instance, event: .canvas(event))
    }

    func canvas(instance: UInt64, selectorID: String, kind: Centraid_Core_V1_RoomCanvasEvent.OneOf_Kind) {
        var canvasEvent = Centraid_Core_V1_RoomCanvasEvent()
        canvasEvent.selectorID = selectorID
        canvasEvent.kind = kind
        sendCanvas(instance: instance, event: canvasEvent)
    }

    private func displayedRoom(_ instance: UInt64, tab: String) -> Centraid_Core_V1_RoomShown? {
        if let open = sheet, open.instance == instance { return open }
        if let open = stage, open.instance == instance { return open }
        if let open = drawer, open.instance == instance { return open }
        return stacks[tab]?.last(where: { $0.instance == instance })
    }

    /// A confirm swiped away is the member keeping the room as it was: its cancel answers.
    func dismissOverlay(_ instance: UInt64) {
        guard let over = overlays.removeValue(forKey: instance) else { return }
        if case .ready(let ready)? = over.room.state {
            for block in ready.blocks {
                if case .confirm(let confirm)? = block.kind, !confirm.cancelSelectorID.isEmpty {
                    tap(instance: instance, selectorID: confirm.cancelSelectorID)
                    return
                }
            }
        }
        closeInCore(over)
    }

    func dismissSheet() {
        guard let openSheet = sheet else { return }
        closeInCore(openSheet)
        sheet = nil
    }

    func dismissDrawer() {
        guard let open = drawer else { return }
        closeInCore(open)
        drawer = nil
    }

    func dismissStage() {
        guard let openStage = stage else { return }
        closeInCore(openStage)
        stage = nil
    }

    /// A presentation the member swiped away closes in Rust too, or its room stays on the stack
    /// and the page under it stops answering its back key. A room with a back key closes through
    /// it (its own handler runs); one without says it was dismissed.
    private func closeInCore(_ shown: Centraid_Core_V1_RoomShown) {
        if shown.room.header.hasBack, !shown.room.header.back.selectorID.isEmpty {
            tap(instance: shown.instance, selectorID: shown.room.header.back.selectorID)
        } else {
            send(instance: shown.instance, event: .dismissed(Centraid_Core_V1_RoomDismissed()))
        }
    }

    func deviceGet(_ key: String) async -> String? {
        var get = Centraid_Core_V1_DeviceGet()
        get.key = key
        var device = Centraid_Core_V1_DeviceRequest()
        device.kind = .get(get)
        var request = Centraid_Core_V1_Request()
        request.kind = .device(device)
        guard let response = try? await core.call(request),
              case .device(let answer)? = response.kind,
              answer.found
        else { return nil }
        return answer.value
    }

    func refreshWidgetSnapshots() async {
        widgetSyncGeneration &+= 1
        let generation = widgetSyncGeneration
        WidgetSession.changed()

        if let raw = await deviceGet(TodayGlanceSnapshot.deviceKey),
           let data = raw.data(using: .utf8),
           TodayGlanceSnapshot.decode(data) != nil,
           generation == widgetSyncGeneration {
            try? TodayGlanceWriter.keep(data)
        }
        guard generation == widgetSyncGeneration else { return }

        if let raw = await deviceGet(HealthGlanceSnapshot.deviceKey),
           let data = raw.data(using: .utf8),
           HealthGlanceSnapshot.decode(data) != nil,
           generation == widgetSyncGeneration {
            try? HealthGlanceWriter.keep(document: data)
        }
    }

    func clearWidgetSnapshots() {
        clearGlances()
        WidgetSession.clear()
    }

    private func clearGlances() {
        widgetSyncGeneration &+= 1
        TodayGlanceWriter.clear()
        HealthGlanceWriter.clear()
    }

    private func resetPhotoContent() {
        #if canImport(UIKit)
        ImageCache.shared.clear()
        #endif
        photoContentScope = UUID()
    }

    func photoContentPaths(
        _ references: [String],
        instance: UInt64,
        accepts: @Sendable (String) -> Bool = RoomStore.drawsWhole,
        picture: Bool = true,
        tile: Bool = false
    ) async -> [String: PhotoContentLocation] {
        let scope = photoContentScope
        return await resolvePhotoPaths(references, accepts: accepts, picture: picture, tile: tile) {
            !Task.isCancelled && photoContentScope == scope && isActivePhotoRoom(instance)
        }
    }

    func widgetPhotos(_ ids: [String], owner: String) async -> [String: PhotoContentLocation] {
        let scope = photoContentScope
        return await resolvePhotoPaths(ids, accepts: Self.drawsWhole, picture: true, tile: false) {
            !Task.isCancelled && photoContentScope == scope && Notifications.widgetOwner == owner
        }
    }

    private func resolvePhotoPaths(
        _ references: [String], accepts: @Sendable (String) -> Bool, picture: Bool, tile: Bool,
        active: () -> Bool
    ) async -> [String: PhotoContentLocation] {
        guard active() else { return [:] }
        let refs = Set(references.filter(PhotoContentLocation.isOpaque)).sorted()

        var locations: [String: PhotoContentLocation] = [:]
        for start in stride(from: 0, to: refs.count, by: PhotoContentLocation.batchSize) {
            guard active() else { return [:] }
            let slice = refs[start..<min(start + PhotoContentLocation.batchSize, refs.count)]
            var request = Centraid_Core_V1_Request()
            request.contentUrls = .with {
                $0.refs = slice.map { id in
                    .with {
                        $0.contentID = id
                        $0.ownerType = "photo"
                        $0.ownerID = id
                        $0.picture = picture
                        $0.tile = picture && tile
                    }
                }
            }
            guard
                let response = try? await core.call(request),
                case .contentUrls(let answer)? = response.kind
            else { continue }
            guard active() else { return [:] }
            let requested = Set(slice)
            for url in answer.urls where url.embeddable && accepts(url.mediaType) {
                guard requested.contains(url.contentID) else { continue }
                let videoMediaType = url.mediaType.hasPrefix("video/") ? url.mediaType : nil
                if url.source == .store, url.hasPath, !url.path.isEmpty,
                   FileManager.default.fileExists(atPath: url.path) {
                    locations[url.contentID] = PhotoContentLocation(
                        path: url.path, assetIdentifier: nil, videoMediaType: videoMediaType
                    )
                } else if url.source == .osLibrary, !url.osRef.isEmpty {
                    locations[url.contentID] = PhotoContentLocation(
                        path: url.hasKeptPath ? url.keptPath : nil,
                        assetIdentifier: LibraryRefs.identifier(of: url.osRef),
                        videoMediaType: videoMediaType
                    )
                }
            }
        }
        return active() ? locations : [:]
    }

    func photoVideoSource(_ reference: String, instance: UInt64) async -> PhotoContentLocation? {
        await photoContentPaths(
            [reference], instance: instance, accepts: { $0.hasPrefix("video/") }, picture: false
        )[reference]
    }

    /// A Live Photo's moving part, which the core named as one of this phone's own.
    func livePhotoClip(_ hash: String, instance: UInt64) async -> LivePhotoClip? {
        var request = Centraid_Core_V1_Request()
        request.contentUrls.refs = [.with { $0.contentID = hash }]
        guard let response = try? await core.call(request),
              case .contentUrls(let answer)? = response.kind,
              let place = answer.urls.first, isActivePhotoRoom(instance)
        else { return nil }
        switch place.source {
        case .store where FileManager.default.fileExists(atPath: place.path):
            return LivePhotoClip(file: URL(fileURLWithPath: place.path))
        case .osLibrary where !place.osRef.isEmpty:
            return await PhoneLibrary.clip(ref: place.osRef).map(LivePhotoClip.init(bytes:))
        default:
            return nil
        }
    }

    /// The file a document preview draws from: the blob named by its hex hash, fetched into the Store when it is not there.
    func documentFile(_ hash: String) async -> String? {
        guard hash.count == 64, hash.allSatisfy(\.isHexDigit) else { return nil }
        var bytes = Data()
        var index = hash.startIndex
        while index < hash.endIndex {
            let next = hash.index(index, offsetBy: 2)
            guard let byte = UInt8(hash[index..<next], radix: 16) else { return nil }
            bytes.append(byte)
            index = next
        }
        var request = Centraid_Core_V1_Request()
        request.fetchOriginal = .with { $0.contentHash = bytes }
        guard
            let response = try? await core.call(request),
            case .fetchOriginal(let answer)? = response.kind,
            answer.outcome == .landed || answer.outcome == .alreadyHeld,
            !answer.path.isEmpty,
            FileManager.default.fileExists(atPath: answer.path)
        else { return nil }
        return answer.path
    }

    private func isActivePhotoRoom(_ instance: UInt64) -> Bool {
        topRoom?.instance == instance || sheet?.instance == instance || stage?.instance == instance
    }

    nonisolated static func drawsWhole(_ mediaType: String) -> Bool {
        mediaType.hasPrefix("image/") || mediaType.hasPrefix("application/pdf") || mediaType.hasPrefix("video/")
    }

    @discardableResult
    func devicePut(_ key: String, value: String) async -> Bool {
        var put = Centraid_Core_V1_DevicePut()
        put.key = key
        put.value = value
        var device = Centraid_Core_V1_DeviceRequest()
        device.kind = .put(put)
        var request = Centraid_Core_V1_Request()
        request.kind = .device(device)
        guard let response = try? await core.call(request),
              case .device? = response.kind
        else { return false }
        return true
    }

    @discardableResult
    func deviceDelete(_ key: String) async -> Bool {
        var del = Centraid_Core_V1_DeviceDelete()
        del.key = key
        var device = Centraid_Core_V1_DeviceRequest()
        device.kind = .delete(del)
        var request = Centraid_Core_V1_Request()
        request.kind = .device(device)
        guard let response = try? await core.call(request),
              case .device? = response.kind
        else { return false }
        return true
    }

    func refreshAppearance() async {
        var get = Centraid_Core_V1_DeviceGet()
        get.key = "settings.appearance"
        var device = Centraid_Core_V1_DeviceRequest()
        device.kind = .get(get)
        var request = Centraid_Core_V1_Request()
        request.kind = .device(device)
        guard let response = try? await core.call(request), case .device(let answer)? = response.kind else { return }
        onAppearanceChanged?(answer.found ? Self.parseAppearance(answer.value) : nil)
    }

    func requestShareInboxDrain(inboxURL: URL? = ShareInboxWriter.inboxDirectoryURL()) {
        guard let inboxURL else { return }
        guard shareInboxReady else {
            pendingShareInbox = inboxURL
            return
        }
        Task { [weak self] in
            await self?.drainShareInbox(inboxURL: inboxURL)
        }
    }

    @discardableResult
    func drainShareInbox(inboxURL: URL? = ShareInboxWriter.inboxDirectoryURL()) async -> [Centraid_Core_V1_ShareInItem] {
        guard !shareInDrainInFlight,
              let inboxURL,
              ShareInboxWriter.hasPendingItems(in: inboxURL) else { return [] }
        shareInDrainInFlight = true
        defer { shareInDrainInFlight = false }
        notice = nil
        var shareIn = Centraid_Core_V1_ShareInRequest()
        shareIn.inboxDir = inboxURL.path
        var request = Centraid_Core_V1_Request()
        request.kind = .shareIn(shareIn)
        do {
            let response = try await core.call(request)
            guard case .shareIn(let answer)? = response.kind else {
                tell(KitWords.CORE_REQUEST_FAILED)
                return []
            }
            tell(answer.notice)
            return answer.items
        } catch {
            tell(Self.coreFailureSentence(error))
        }
        return []
    }

    static func coreFailureSentence(_ error: Error) -> String {
        switch error {
        case let Core.Failure.refused(refusal): return refusal.sentence
        case let Core.Failure.poisoned(_, sentence): return sentence
        default: return KitWords.CORE_REQUEST_FAILED
        }
    }

    static func parseAppearance(_ raw: String) -> ColorScheme? {
        guard let data = raw.data(using: .utf8),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let value = object["value"] as? String
        else { return nil }
        switch value {
        case "light": return .light
        case "dark": return .dark
        default: return nil
        }
    }

    /// `quiet` is for what the phone reports on its own (device facts, download progress): the
    /// member did nothing, so a refusal is no sentence of theirs to read.
    @discardableResult
    private func sendRoomRequest(_ roomReq: Centraid_Core_V1_RoomRequest, instance: UInt64? = nil, quiet: Bool = false) async -> Bool {
        if !quiet { notice = nil }
        var request = Centraid_Core_V1_Request()
        request.kind = .room(roomReq)
        let response: Centraid_Core_V1_Response
        do {
            response = try await core.call(request)
        } catch {
            if quiet { Self.log("room", error) } else { tell(Self.coreFailureSentence(error)) }
            return false
        }
        guard case .room(let answer)? = response.kind else {
            if !quiet { tell(KitWords.CORE_REQUEST_FAILED) }
            return false
        }
        let responseEpoch = answer.secureEpoch
        secureEpochFloor = max(secureEpochFloor, responseEpoch)
        var inactiveSecureReloads = Set<UInt64>()
        for shown in answer.shown {
            let tab = shown.tab.isEmpty ? activeTab : shown.tab
            if shown.room.secure, shown.transition == .reload,
               !isVisiblePresentation(shown, tab: tab) {
                inactiveSecureReloads.insert(shown.instance)
            }
            apply(shown)
        }
        let effectOrigin = instance ?? answer.shown.last?.instance
        if let effectOrigin, isSecureInstance(effectOrigin), !isVisiblePresentation(instance: effectOrigin) {
            inactiveSecureReloads.insert(effectOrigin)
        }
        let inactiveSecureOrigin = effectOrigin.map(inactiveSecureReloads.contains) ?? false
        let effects = answer.effects.filter {
            Self.allows(effect: $0, responseEpoch: responseEpoch, secureEpochFloor: secureEpochFloor)
                && (!inactiveSecureOrigin || Self.allowsInactiveSecureOriginEffect($0))
        }
        answerEffects(
            effects,
            instance: instance ?? answer.shown.last?.instance,
            responseEpoch: responseEpoch
        )
        askWhenLockIsDue(inMs: answer.locksInMs)
        return true
    }

    private static func isLifecycleControl(_ effect: Centraid_Core_V1_ShellEffect) -> Bool {
        switch effect.kind {
        case .ownerCheck(let check)?: return check.cancel
        case .clipboardCopy(let copy)?: return copy.clearOwned_p
        default: return false
        }
    }

    private func scheduleCoreEffect(_ effect: Centraid_Core_V1_ShellEffect) {
        let job = UUID()
        coreEffectTasks[job] = Task { [weak self] in
            guard let self else { return }
            await self.answerCoreEffect(effect)
            _ = self.coreEffectTasks.removeValue(forKey: job)
        }
    }

    private func cancelOwnerCheck() {
        ownerCheckGeneration &+= 1
        let context = ownerContext
        ownerContext = nil
        context?.invalidate()
        if let pending = activeOwnerCheck {
            activeOwnerCheck = nil
            answer(pending.effect, instance: pending.instance, failed: EffectReason.cancelled)
        }
    }

    private func cancelLocationRequests() {
        for request in locationRequests.values { request.cancel() }
    }

    private func requestLocation(
        _ purpose: CurrentLocationRequest.Purpose,
        effect: Centraid_Core_V1_ShellEffect,
        instance: UInt64
    ) {
        guard !backgrounded, purpose != .connect || !locationRequests.values.contains(where: { $0.purpose == .connect }) else {
            answer(effect, instance: instance, failed: EffectReason.cancelled)
            return
        }
        let request = CurrentLocationRequest(purpose)
        locationRequests[effect.effectID] = request
        request.start { [weak self] outcome in
            guard let self else { return }
            self.locationRequests[effect.effectID] = nil
            let asked = purpose == .connect || purpose == .precise
            self.answer(effect, instance: instance, outcome: outcome, quiet: !asked)
            guard purpose == .connect else { return }
            Task { await Notifications.launch(core: self.core) }
        }
    }

    func answerCoreEffect(_ effect: Centraid_Core_V1_ShellEffect) async {
        guard !Task.isCancelled else { return }
        if Self.isLifecycleControl(effect) {
            guard claimedEffectIDs.insert(effect.effectID).inserted else { return }
            if let shellEffectPerformer {
                if case .ownerCheck? = effect.kind { cancelOwnerCheck() }
                _ = await shellEffectPerformer(effect)
            } else {
                switch effect.kind {
                case .ownerCheck?: cancelOwnerCheck()
                case .clipboardCopy(let copy)?: LockerClipboardLeaseStore.clearOwnedClipboard(vaultID: copy.ownerVaultID)
                default: break
                }
            }
            return
        }
        switch effect.kind {
        case .storeRead(let read)?:
            if read.system == "health" { healthWatchGate.readStarted() }
            let pending = PendingStoreRead(core: core, system: read.system, id: effect.effectID)
            let result: (Centraid_Core_V1_FollowGrant, String)
            if let nativeFollowReader {
                result = await nativeFollowReader(read)
            } else {
                result = await Self.checkedStoreRead(read, access: Self.currentStoreGrant) { attempt in
                    guard await pending.check() else { return (.cancelled, "") }
                    return await self.nativeSnapshot(read: attempt, pending: pending)
                }
                if !pending.stale, read.system == "camera_roll", result.0 == .limited || result.0 == .refused || result.0 == .restricted {
                    cameraRollRemoved.removeAll()
                }
            }
            let grant = result.0
            let inputJSON = result.1
            await pending.finish(grant: grant) {
                guard let request = Self.followAnswer(effect, grant: grant, inputJSON: inputJSON) else { return nil }
                do {
                    let response = try await core.call(request)
                    guard case .follow(let answer)? = response.kind else { return nil }
                    if !answer.sentence.isEmpty {
                        Self.logger.notice("follow \(read.system, privacy: .public): \(answer.sentence, privacy: .public)")
                    }
                    if read.system == "camera_roll", !answer.stale, !answer.declined,
                       let data = inputJSON.data(using: .utf8),
                       let payload = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                       let removed = payload["gone"] as? [String] {
                        cameraRollRemoved.subtract(removed)
                    }
                    return answer
                } catch {
                    Self.log("follow \(read.system)", error)
                    return nil
                }
            } discard: { ref in
                _ = await self.deviceDelete("grant.\(ref)")
            }
        case .phoneWatch(let watch)?:
            _ = await setPhoneWatch(watch.system, on: watch.on, folderRefs: watch.folderRefs)
        case .releaseGrant(let release)?:
            _ = await deviceDelete("grant.\(release.ref)")
        default:
            break
        }
    }

    /// A queued read can outlive its connection or vault. Once the core can no longer
    /// confirm this exact request, do not touch the provider or answer the old request.
    @MainActor
    final class PendingStoreRead {
        private let core: any ScreenCore
        private let system: String
        private let id: UInt64
        private(set) var stale = false
        private var newFileRefs: Set<String> = []

        init(core: any ScreenCore, system: String, id: UInt64) {
            self.core = core
            self.system = system
            self.id = id
        }

        func stagedFileGrant(_ ref: String) {
            newFileRefs.insert(ref)
        }

        func finish(
            grant: Centraid_Core_V1_FollowGrant,
            submit: () async -> Centraid_Core_V1_FollowResponse?,
            discard: @escaping @MainActor (String) async -> Void
        ) async {
            let answer = stale || Task.isCancelled ? nil : await submit()
            guard !newFileRefs.isEmpty else { return }
            let staged = newFileRefs
            newFileRefs.removeAll()
            if grant == .granted, let answer, !answer.stale, !answer.declined { return }
            // A cancelled reader must still release uncommitted bookmarks.
            await Task { @MainActor in
                for ref in staged { await discard(ref) }
            }.value
        }

        func check() async -> Bool {
            guard !stale, !Task.isCancelled, id != 0 else {
                stale = true
                return false
            }
            var follow = Centraid_Core_V1_FollowRequest()
            follow.verb = .status
            follow.system = system
            follow.askID = id
            let response = try? await core.call(.with { $0.kind = .follow(follow) })
            guard !Task.isCancelled, case .follow(let answer)? = response?.kind,
                  !answer.declined, !answer.stale, answer.status.asking else {
                stale = true
                return false
            }
            return true
        }
    }

    /// Access can change while a read is suspended. Never submit an old scope's data,
    /// including an empty complete snapshot or a list of apparent removals.
    static func checkedStoreRead(
        _ read: Centraid_Core_V1_ShellStoreRead,
        access: (String) -> Centraid_Core_V1_FollowGrant?,
        snapshot: (Centraid_Core_V1_ShellStoreRead) async -> (Centraid_Core_V1_FollowGrant, String)
    ) async -> (Centraid_Core_V1_FollowGrant, String) {
        var attempt = read
        for _ in 0..<2 {
            let result = await snapshot(attempt)
            guard !Task.isCancelled else { return (.cancelled, "") }
            guard result.0 == .granted || result.0 == .limited,
                  let current = access(read.system), current != result.0 else { return result }
            switch current {
            case .refused, .restricted: return (current, "")
            case .limited, .granted:
                // A limited photo page must be read again under the new grant. The
                // previous cursor and any removal hints belong to the old scope.
                attempt.askPermission = false
                attempt.cursor = ""
            default: return (.unavailable, "")
            }
        }
        return (.unavailable, "")
    }

    private func nativeSnapshot(
        read: Centraid_Core_V1_ShellStoreRead, pending: PendingStoreRead
    ) async -> (Centraid_Core_V1_FollowGrant, String) {
        switch read.system {
        case "camera_roll": return await cameraRollSnapshot(read: read, pending: pending)
        case "contacts":
            return await Self.readContacts(
                askPermission: read.askPermission,
                authorization: { CNContactStore.authorizationStatus(for: .contacts) },
                request: {
                    _ = try? await CNContactStore().requestAccess(for: .contacts)
                    return await pending.check()
                },
                read: { complete in
                    await Self.contactsRecordsJSON(core: core, complete: complete, on: Self.snapshots)
                }
            )
        case "calendar":
            let result = await Self.calendarSnapshot(pending: pending, read: read)
            return (result.grant, result.inputJSON)
        case "reminders":
            let result = await Self.remindersSnapshot(askPermission: read.askPermission, pending: pending)
            return (result.grant, result.inputJSON)
        case "files": return await filesSnapshot(read: read, pending: pending)
        case "health":
            return await Self.healthSnapshot(
                pending: pending,
                askPermission: read.askPermission,
                chosen: read.chosen,
                cursor: read.cursor,
                workoutsSinceMs: read.workoutsSinceMs,
                daysBack: Int(read.daysBack)
            )
        default: return (.unavailable, "")
        }
    }

    @MainActor
    final class FolderWatches {
        private var generation: UInt64 = 0
        private var stops: [() -> Void] = []

        func cancel() {
            generation &+= 1
            stops.forEach { $0() }
            stops.removeAll()
        }

        func replace(_ refs: [String], start: (String) async -> (() -> Void)?) async -> Bool {
            generation &+= 1
            let current = generation
            let requested = Set(refs)
            var next: [() -> Void] = []
            for ref in requested.sorted() {
                if let stop = await start(ref) { next.append(stop) }
                guard current == generation, !Task.isCancelled else {
                    next.forEach { $0() }
                    return false
                }
            }
            // One missing bookmark must not stop changes from every accessible folder.
            stops.forEach { $0() }
            stops = next
            return next.count == requested.count
        }
    }

    @discardableResult
    private func setPhoneWatch(_ system: String, on: Bool, folderRefs: [String] = []) async -> Bool {
        if system == "camera_roll" {
            if !on {
                cameraRollRemoved.removeAll()
                if let watcher = cameraRollWatcher {
                    PHPhotoLibrary.shared().unregisterChangeObserver(watcher)
                    cameraRollWatcher = nil
                }
                return true
            }
            guard cameraRollWatcher == nil else { return true }
            let watcher = RoomPhotoLibraryWatch { [weak self] removed in
                Task { @MainActor in
                    if Self.currentStoreGrant("camera_roll") == .granted {
                        self?.cameraRollRemoved.formUnion(removed)
                    } else {
                        self?.cameraRollRemoved.removeAll()
                    }
                    _ = self?.scheduleCameraRollTrigger()
                }
            }
            cameraRollWatcher = watcher
            PHPhotoLibrary.shared().register(watcher)
            return true
        }
        if system == "files" {
            if !on {
                filesWatchers.cancel()
                return true
            }
            return await filesWatchers.replace(folderRefs) { ref in
                guard let value = await deviceGet("grant.\(ref)"),
                      let grant = FileGrantStore.decode(ref: ref, value: value) else { return nil }
                guard let resolved = try? FileGrantStore.resolve(grant),
                      resolved.url.startAccessingSecurityScopedResource() else { return nil }
                if resolved.refreshed.bookmark != grant.bookmark {
                    guard let stored = FileGrantStore.encode(resolved.refreshed),
                          await devicePut("grant.\(ref)", value: stored) else {
                        resolved.url.stopAccessingSecurityScopedResource()
                        return nil
                    }
                }
                // Only the core's committed refs arrive here. This also indexes
                // active bookmarks created before folder reconnect was supported.
                // A later release deletes its own credential, never this new one.
                if let key = FileGrantStore.rootKey(resolved.url), await deviceGet(key) != ref {
                    _ = await devicePut(key, value: ref)
                }
                let watcher = RoomFileWatch(root: resolved.url, onChange: { [weak self] in
                    Task { @MainActor in self?.scheduleFilesTrigger() }
                })
                NSFileCoordinator.addFilePresenter(watcher)
                return { watcher.cancel() }
            }
        }
        if system == "health" {
            guard HKHealthStore.isHealthDataAvailable() else { return false }
            if !on {
                if let healthWatchStore {
                    healthWatchQueries.forEach(healthWatchStore.stop)
                }
                healthWatchQueries.removeAll()
                healthWatchStore = nil
                return true
            }
            guard healthWatchQueries.isEmpty else { return true }
            let store = HKHealthStore()
            healthWatchStore = store
            let types = Self.healthWatchTypes()
            guard !types.isEmpty else { return false }
            healthWatchGate = HealthWatchGate(installing: Set(types.map(\.identifier)))
            for type in types {
                let identifier = type.identifier
                let query = HKObserverQuery(sampleType: type, predicate: nil) { [weak self] _, _, error in
                    let failed = error != nil
                    Task { @MainActor in
                        guard let self, self.healthWatchGate.heard(identifier, failed: failed) else { return }
                        if !(await self.triggerFollow("health")) { self.healthWatchGate.readStarted() }
                    }
                }
                store.execute(query)
                healthWatchQueries.append(query)
            }
            return true
        }
        guard ["contacts", "calendar", "reminders"].contains(system) else { return false }
        if !on {
            if let token = phoneWatchTokens.removeValue(forKey: system) {
                NotificationCenter.default.removeObserver(token)
            }
            if phoneWatchTokens["calendar"] == nil && phoneWatchTokens["reminders"] == nil {
                eventWatchStore = nil
            }
            return true
        }
        guard phoneWatchTokens[system] == nil else { return true }
        let name: Notification.Name
        let sender: EKEventStore?
        switch system {
        case "contacts":
            name = .CNContactStoreDidChange
            sender = nil
        case "calendar", "reminders":
            name = .EKEventStoreChanged
            let store = eventWatchStore ?? EKEventStore()
            eventWatchStore = store
            sender = store
        default: return false
        }
        phoneWatchTokens[system] = NotificationCenter.default.addObserver(
            forName: name,
            object: sender,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor in
                guard let self, self.phoneWatchTokens[system] != nil else { return }
                await self.triggerFollow(system)
            }
        }
        return true
    }

    private static func healthWatchTypes() -> [HKSampleType] {
        let quantityIDs: [HKQuantityTypeIdentifier] = [
            .stepCount, .activeEnergyBurned, .appleExerciseTime, .restingHeartRate, .bodyMass,
            .bloodGlucose, .bodyTemperature, .bloodPressureSystolic, .bloodPressureDiastolic,
        ]
        let quantities: [HKSampleType] = quantityIDs.compactMap { HKObjectType.quantityType(forIdentifier: $0) }
        let sleep = HKObjectType.categoryType(forIdentifier: .sleepAnalysis).map { [$0 as HKSampleType] } ?? []
        return quantities + sleep + [HKObjectType.workoutType()]
    }

    @discardableResult
    private func triggerFollow(_ system: String) async -> Bool {
        var follow = Centraid_Core_V1_FollowRequest()
        follow.verb = .trigger
        follow.system = system
        var request = Centraid_Core_V1_Request()
        request.kind = .follow(follow)
        do {
            let response = try await core.call(request)
            if case .follow(let answer)? = response.kind, !answer.sentence.isEmpty {
                Self.logger.notice("follow \(system, privacy: .public): \(answer.sentence, privacy: .public)")
            }
            return true
        } catch {
            Self.log("follow \(system)", error)
            return false
        }
    }

    @discardableResult
    func scheduleFilesTrigger() -> Bool {
        guard !fileTriggerScheduled else { return false }
        fileTriggerScheduled = true
        Task { @MainActor in
            await Task.yield()
            fileTriggerScheduled = false
            await triggerFollow("files")
        }
        return true
    }

    @discardableResult
    private func scheduleCameraRollTrigger() -> Bool {
        guard !cameraRollTriggerScheduled else { return false }
        cameraRollTriggerScheduled = true
        Task { @MainActor in
            await Task.yield()
            cameraRollTriggerScheduled = false
            await triggerFollow("camera_roll")
        }
        return true
    }

    static func followAnswer(
        _ effect: Centraid_Core_V1_ShellEffect,
        grant: Centraid_Core_V1_FollowGrant,
        inputJSON: String = ""
    ) -> Centraid_Core_V1_Request? {
        guard case .storeRead(let read)? = effect.kind else { return nil }
        var pass = Centraid_Core_V1_FollowRequest()
        pass.verb = .pass
        pass.system = read.system
        pass.askID = effect.effectID
        pass.grant = grant
        pass.inputJson = inputJSON
        var request = Centraid_Core_V1_Request()
        request.kind = .follow(pass)
        return request
    }

    #if os(iOS)
    func cameraRollSnapshot(
        read: Centraid_Core_V1_ShellStoreRead,
        pending: PendingStoreRead,
        authorization: () -> PHAuthorizationStatus = { PHPhotoLibrary.authorizationStatus(for: .readWrite) },
        request: () async -> Void = { _ = await PHPhotoLibrary.requestAuthorization(for: .readWrite) },
        readPage: (String) async -> RollPageResult = { await PhoneLibrary.page(cursor: $0, limit: 500) }
    ) async -> (Centraid_Core_V1_FollowGrant, String) {
        if read.askPermission && authorization() == .notDetermined {
            cameraRollPrompts += 1
            defer { cameraRollPrompts -= 1 }
            await request()
            guard await pending.check() else { return (.cancelled, "") }
        }
        let status = authorization()
        let grant = Self.followGrant(status)
        guard grant == .granted || grant == .limited else { return (grant, "") }

        let page = await readPage(read.cursor)
        let records = page.assets.map(Self.cameraRollMetadata)
        let removed = status == .limited ? [] : cameraRollRemoved.sorted()
        guard let inputJSON = Self.cameraRollInputJSON(
            cursor: page.exhausted && status == .limited ? "" : page.nextCursor,
            records: records,
            complete: page.exhausted && status != .limited,
            hasMore: !page.exhausted,
            gone: removed
        ) else { return (.unavailable, "") }
        return (grant, inputJSON)
    }

    static func cameraRollMetadata(_ asset: RollAssetRecord) -> [String: Any] {
        let original = asset.resources.first { if case .original = $0.role { return true }; return false }
        let roles = asset.resources.map { resource -> [String: Any] in
            let role: String
            switch resource.role {
            case .original: role = "original"
            case .pairedVideo: role = "motion"
            case .cameraOriginal: role = "camera_original"
            case .companion: role = "companion"
            }
            return ["role": role, "os_ref": resource.ref, "media_type": resource.mediaType]
        }
        var fields: [String: Any] = [
            "media_type": original?.mediaType ?? (asset.video ? "video/quicktime" : "image/heic"),
            "form": asset.video ? "video" : "image",
            "paired_roles": roles,
            "starred": asset.starred,
            "hidden": asset.hidden,
            "albums": asset.albums,
        ]
        if !asset.capturedAt.isEmpty { fields["taken_at"] = asset.capturedAt }
        if let offset = asset.offsetMinutes, (-1080...1080).contains(offset) { fields["offset_min"] = offset }
        if asset.width > 0 { fields["width"] = asset.width }
        if asset.height > 0 { fields["height"] = asset.height }
        if asset.video { fields["duration_s"] = asset.durationSeconds }
        if let latitude = asset.latitude, let longitude = asset.longitude {
            fields["lat"] = latitude
            fields["lon"] = longitude
        }
        if !asset.caption.isEmpty { fields["caption"] = asset.caption }
        if !asset.exif.isEmpty { fields["exif"] = asset.exif.mapValues(\.jsonValue) }
        let burst = !asset.burstIdentifier.isEmpty ? asset.burstIdentifier : asset.captureGroup
        if !burst.isEmpty { fields["burst"] = burst }
        return ["external_id": asset.localIdentifier, "version_token": asset.versionToken, "fields": fields]
    }

    static func cameraRollInputJSON(
        cursor: String,
        records: [[String: Any]],
        complete: Bool,
        hasMore: Bool = false,
        gone: [String] = []
    ) -> String? {
        guard records.count <= 500, records.allSatisfy({
            guard let externalID = $0["external_id"] as? String, !externalID.isEmpty,
                  let version = $0["version_token"] as? String, !version.isEmpty,
                  let fields = $0["fields"] as? [String: Any],
                  fields["blob"] == nil,
                  let roles = fields["paired_roles"] as? [[String: Any]], !roles.isEmpty,
                  let mediaType = fields["media_type"] as? String, !mediaType.isEmpty
            else { return false }
            return roles.allSatisfy { ($0["os_ref"] as? String)?.isEmpty == false }
        }) else { return nil }
        var payload: [String: Any] = [
            "origin": ["ref": "camera-roll", "label": "Photos", "cursor": cursor],
            "metadata_only": true,
            "records": records,
            "complete": complete,
            "has_more": hasMore,
        ]
        if !gone.isEmpty { payload["gone"] = gone }
        guard JSONSerialization.isValidJSONObject(payload),
              let data = try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys])
        else { return nil }
        return String(data: data, encoding: .utf8)
    }

    private static let snapshots = BlockingIO("native-snapshots")

    static func readContacts(
        askPermission: Bool,
        authorization: () -> CNAuthorizationStatus,
        request: () async -> Bool,
        read: (Bool) async -> String?
    ) async -> (Centraid_Core_V1_FollowGrant, String) {
        if askPermission && authorization() == .notDetermined {
            guard await request() else { return (.cancelled, "") }
        }
        guard !Task.isCancelled else { return (.cancelled, "") }
        let grant = followGrant(authorization())
        switch grant {
        case .granted, .limited:
            guard let json = await read(grant == .granted) else {
                let current = followGrant(authorization())
                return (current == .refused || current == .restricted ? current : .unavailable, "")
            }
            return (grant, json)
        case .refused, .restricted: return (grant, "")
        default: return (.unavailable, "")
        }
    }

    private static func contactsRecordsJSON(core: any ScreenCore, complete: Bool, on worker: isolated BlockingIO) async -> String? {
        guard !Task.isCancelled else { return nil }
        let store = CNContactStore()
        let baseKeys: [CNKeyDescriptor] = [
            CNContactIdentifierKey as CNKeyDescriptor,
            CNContactTypeKey as CNKeyDescriptor,
            CNContactNamePrefixKey as CNKeyDescriptor,
            CNContactGivenNameKey as CNKeyDescriptor,
            CNContactMiddleNameKey as CNKeyDescriptor,
            CNContactFamilyNameKey as CNKeyDescriptor,
            CNContactNameSuffixKey as CNKeyDescriptor,
            CNContactPhoneticGivenNameKey as CNKeyDescriptor,
            CNContactPhoneticMiddleNameKey as CNKeyDescriptor,
            CNContactPhoneticFamilyNameKey as CNKeyDescriptor,
            CNContactNicknameKey as CNKeyDescriptor,
            CNContactOrganizationNameKey as CNKeyDescriptor,
            CNContactJobTitleKey as CNKeyDescriptor,
            CNContactDepartmentNameKey as CNKeyDescriptor,
            CNContactPhoneNumbersKey as CNKeyDescriptor,
            CNContactEmailAddressesKey as CNKeyDescriptor,
            CNContactUrlAddressesKey as CNKeyDescriptor,
            CNContactPostalAddressesKey as CNKeyDescriptor,
            CNContactSocialProfilesKey as CNKeyDescriptor,
            CNContactInstantMessageAddressesKey as CNKeyDescriptor,
            CNContactRelationsKey as CNKeyDescriptor,
            CNContactBirthdayKey as CNKeyDescriptor,
            CNContactNonGregorianBirthdayKey as CNKeyDescriptor,
            CNContactDatesKey as CNKeyDescriptor,
            CNContactImageDataAvailableKey as CNKeyDescriptor,
            CNContactThumbnailImageDataKey as CNKeyDescriptor,
        ]
        let keysWithNotes = baseKeys + [CNContactNoteKey as CNKeyDescriptor]

        var listsByContactID: [String: [String]] = [:]
        if let groups = try? store.groups(matching: nil) {
            for group in groups {
                guard !Task.isCancelled else { return nil }
                let groupName = group.name.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !groupName.isEmpty else { continue }
                let predicate = CNContact.predicateForContactsInGroup(withIdentifier: group.identifier)
                if let members = try? store.unifiedContacts(matching: predicate, keysToFetch: [CNContactIdentifierKey as CNKeyDescriptor]) {
                    for member in members {
                        listsByContactID[member.identifier, default: []].append(groupName)
                    }
                }
            }
        }

        func enumerate(with keys: [CNKeyDescriptor]) throws -> ([CNContact], Bool) {
            var collected: [CNContact] = []
            let request = CNContactFetchRequest(keysToFetch: keys)
            try store.enumerateContacts(with: request) { contact, stop in
                guard !Task.isCancelled else { stop.pointee = true; return }
                collected.append(contact)
            }
            return (collected, !Task.isCancelled)
        }

        let contacts: [CNContact]
        do {
            let (fetched, completed) = try enumerate(with: keysWithNotes)
            guard completed else { return nil }
            contacts = fetched
        } catch let error as CNError where error.code == .authorizationDenied || error.code == .unauthorizedKeys {
            do {
                let (fetched, completed) = try enumerate(with: baseKeys)
                guard completed else { return nil }
                contacts = fetched
            } catch {
                return nil
            }
        } catch {
            return nil
        }

        var records: [[String: Any]] = []
        var photos = HeldContactPhotos(
            known: UserDefaults.standard.dictionary(forKey: HeldContactPhotos.defaultsKey) as? [String: String] ?? [:])
        for contact in contacts {
            guard !Task.isCancelled else { return nil }
            let lists = listsByContactID[contact.identifier] ?? []
            var record = Self.contactRecord(contact, lists: lists)
            if let avatar = Self.contactAvatarData(contact, in: store) {
                await Self.attachContactPhoto(avatar, to: &record, core: core, photos: &photos)
            }
            records.append(record)
        }
        if !Task.isCancelled { UserDefaults.standard.set(photos.seen, forKey: HeldContactPhotos.defaultsKey) }
        let payload: [String: Any] = [
            "origin": ["ref": "contacts", "label": "Contacts"],
            "records": records,
            "complete": complete,
        ]
        guard !Task.isCancelled, let data = try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys])
        else { return nil }
        return String(data: data, encoding: .utf8)
    }

    static func attachContactPhoto(
        _ photo: Data,
        to record: inout [String: Any],
        core: any ScreenCore,
        photos: inout HeldContactPhotos,
        isolation: isolated (any Actor)? = #isolation
    ) async {
        let mediaType = FileFollowMime.resolve(prefix: photo, declared: "image/jpeg")
        guard let handle = await photos.stage(core, photo, mediaType: mediaType) else { return }
        var fields = record["fields"] as? [String: Any] ?? [:]
        fields["avatar"] = handle.contentHash.lowercased()
        record["fields"] = fields
        record["size"] = Int64(handle.byteSize)
    }

    private nonisolated static func contactAvatarData(_ contact: CNContact, in store: CNContactStore) -> Data? {
        guard contact.isKeyAvailable(CNContactImageDataAvailableKey), contact.imageDataAvailable else { return nil }
        if contact.isKeyAvailable(CNContactThumbnailImageDataKey), let thumb = contact.thumbnailImageData, !thumb.isEmpty {
            return thumb
        }
        let keys = [CNContactImageDataKey as CNKeyDescriptor]
        let full = try? store.unifiedContact(withIdentifier: contact.identifier, keysToFetch: keys).imageData
        return full?.isEmpty == false ? full : nil
    }

    private static func calendarSnapshot(
        pending: PendingStoreRead, read: Centraid_Core_V1_ShellStoreRead
    ) async -> (grant: Centraid_Core_V1_FollowGrant, inputJSON: String) {
        let store = EKEventStore()
        var status = EKEventStore.authorizationStatus(for: .event)
        if read.askPermission && status == .notDetermined {
            if #available(iOS 17.0, *) {
                do { _ = try await store.requestFullAccessToEvents() } catch { return (.unavailable, "") }
            } else {
                let granted = await withCheckedContinuation { continuation in
                    store.requestAccess(to: .event) { accepted, _ in continuation.resume(returning: accepted) }
                }
                if !granted { return (.refused, "") }
            }
            guard await pending.check() else { return (.cancelled, "") }
            status = EKEventStore.authorizationStatus(for: .event)
        }
        guard status == .fullAccess || status == .authorized else { return (followGrant(status), "") }
        let timeZoneID = TimeZone.current.identifier
        guard let inputJSON = await snapshots.run({
            Self.calendarRecordsJSON(read: read, timeZoneID: timeZoneID)
        }), !Task.isCancelled else { return (.unavailable, "") }
        return (.granted, inputJSON)
    }

    nonisolated static func calendarBounds(
        _ read: Centraid_Core_V1_ShellStoreRead, zone: TimeZone, now: Date
    ) -> (from: Date, until: Date)? {
        var clock = Calendar(identifier: .gregorian)
        clock.timeZone = zone
        func midnight(_ day: String) -> Date? {
            let parts = day.split(separator: "-").compactMap { Int($0) }
            guard parts.count == 3,
                  let date = clock.date(from: DateComponents(year: parts[0], month: parts[1], day: parts[2]))
            else { return nil }
            return clock.startOfDay(for: date)
        }
        let today = clock.startOfDay(for: now)
        guard let from = read.hasCalendarWindow ? midnight(read.calendarWindow.firstDay)
                    : clock.date(byAdding: .day, value: -Int(read.daysBack), to: today),
              let last = read.hasCalendarWindow ? midnight(read.calendarWindow.lastDay)
                    : clock.date(byAdding: .day, value: Int(read.daysOn), to: today),
              from <= last,
              let until = clock.date(byAdding: .day, value: 1, to: last)
        else { return nil }
        return (clock.startOfDay(for: from), clock.startOfDay(for: until))
    }

    private nonisolated static func calendarRecordsJSON(read: Centraid_Core_V1_ShellStoreRead, timeZoneID: String) -> String? {
        guard !Task.isCancelled else { return nil }
        let store = EKEventStore()
        let calendars = store.calendars(for: .event)
        let iso = ISO8601DateFormatter()
        iso.timeZone = TimeZone(secondsFromGMT: 0)
        let timeZone = TimeZone(identifier: timeZoneID) ?? .current
        let day = DateFormatter()
        day.calendar = Calendar(identifier: .gregorian)
        day.locale = Locale(identifier: "en_US_POSIX")
        day.timeZone = timeZone
        day.dateFormat = "yyyy-MM-dd"
        let floating = DateFormatter()
        floating.calendar = Calendar(identifier: .gregorian)
        floating.locale = Locale(identifier: "en_US_POSIX")
        floating.timeZone = timeZone
        floating.dateFormat = "yyyy-MM-dd'T'HH:mm:ss"
        let known = Dictionary(read.calendarKnown.map { ($0.ref, $0.externalIds) }, uniquingKeysWith: +)
        guard let (from, until) = calendarBounds(read, zone: timeZone, now: Date()) else { return nil }
        let fromISO = iso.string(from: from)
        let untilISO = iso.string(from: until)

        var snapshots: [[String: Any]] = []
        var listed = Set<String>()
        for calendar in calendars {
            guard !Task.isCancelled else { return nil }
            let predicate = store.predicateForEvents(withStart: from, end: until, calendars: [calendar])
            let events = store.events(matching: predicate)

            var oneOffs: [EKEvent] = []
            var seriesOrder: [String] = []
            var seriesBuckets: [String: [EKEvent]] = [:]
            var seenOneOffs = Set<String>()

            for event in events {
                guard !Task.isCancelled else { return nil }
                let itemID = event.calendarItemIdentifier
                let masterID = event.eventIdentifier ?? itemID
                guard !masterID.isEmpty else { continue }
                let recurring = !(event.recurrenceRules ?? []).isEmpty || event.isDetached
                if recurring {
                    if seriesBuckets[masterID] == nil { seriesOrder.append(masterID) }
                    seriesBuckets[masterID, default: []].append(event)
                } else if seenOneOffs.insert(masterID).inserted {
                    oneOffs.append(event)
                }
            }

            var records: [[String: Any]] = []
            for event in oneOffs {
                guard !Task.isCancelled else { return nil }
                let externalID = event.eventIdentifier ?? event.calendarItemIdentifier
                let fields = Self.calendarEventFields(
                    event,
                    rule: NSNull(),
                    overrides: NSNull(),
                    iso: iso,
                    day: day,
                    floating: floating
                )
                records.append(["external_id": externalID, "fields": fields])
            }

            for masterID in seriesOrder {
                guard !Task.isCancelled else { return nil }
                guard let occurrences = seriesBuckets[masterID], !occurrences.isEmpty else { continue }
                let storedMaster = store.event(withIdentifier: masterID)
                let master = storedMaster ?? occurrences.first(where: { !$0.isDetached }) ?? occurrences[0]
                let masterTiming = Self.eventTiming(master)
                let masterZone = masterTiming == "all-day" ? timeZone : (master.timeZone ?? timeZone)
                let ruleString = Self.combinedRecurrenceRule(
                    master.recurrenceRules,
                    timing: masterTiming,
                    zone: masterZone
                )
                var shown: [String] = []
                var moved: [[String: Any]] = []
                var seenKeys = Set<String>()

                for occurrence in occurrences {
                    guard !Task.isCancelled else { return nil }
                    let originalDate = occurrence.occurrenceDate ?? occurrence.startDate ?? master.startDate ?? from
                    let key = Self.seriesWallKey(
                        date: originalDate,
                        timing: masterTiming,
                        zone: masterZone
                    )
                    guard seenKeys.insert(key).inserted else { continue }
                    if occurrence.isDetached {
                        let occTiming = Self.eventTiming(occurrence)
                        let (occStarts, occEnds) = Self.eventTimes(occurrence, timing: occTiming, iso: iso, day: day, floating: floating)
                        var entry: [String: Any] = [
                            "original_start": key,
                            "starts": occStarts,
                            "ends": occEnds,
                            "timing": occTiming,
                            "title": occurrence.title ?? "",
                        ]
                        if occTiming == "zoned", let occZone = occurrence.timeZone?.identifier {
                            entry["zone"] = occZone
                        }
                        if let notes = occurrence.notes, !notes.isEmpty { entry["description"] = notes }
                        if let url = occurrence.url?.absoluteString, !url.isEmpty { entry["url"] = url }
                        if let location = occurrence.location, !location.isEmpty { entry["location"] = location }
                        moved.append(entry)
                    } else {
                        shown.append(key)
                    }
                }

                let overrides: Any = ruleString != nil ? [
                    "from": fromISO,
                    "to": untilISO,
                    "shown": shown,
                    "moved": moved,
                ] as [String: Any] : NSNull()
                let fields = Self.calendarEventFields(
                    master,
                    rule: ruleString as Any? ?? NSNull(),
                    overrides: overrides,
                    iso: iso,
                    day: day,
                    floating: floating
                )
                records.append(["external_id": masterID, "fields": fields])
            }

            let color = Self.calendarPaletteColor(calendar.cgColor)
            snapshots.append([
                "origin": ["ref": "calendar:\(calendar.calendarIdentifier)", "label": calendar.title, "color": color],
                "records": records,
                "since": floating.string(from: from),
            ])
            listed.formUnion(records.compactMap { $0["external_id"] as? String })
        }
        guard let gone = Self.calendarGone(
            known: known,
            refs: Set(calendars.map { "calendar:\($0.calendarIdentifier)" }),
            listed: listed,
            holds: { Self.calendarHolds(store, $0) },
            stillAllowed: {
                let status = EKEventStore.authorizationStatus(for: .event)
                return status == .fullAccess || status == .authorized
            }
        ) else { return nil }
        for index in snapshots.indices {
            if let origin = snapshots[index]["origin"] as? [String: Any],
               let ref = origin["ref"] as? String, let ids = gone[ref] {
                snapshots[index]["gone"] = ids
            }
        }
        guard !Task.isCancelled,
              let data = try? JSONSerialization.data(withJSONObject: ["snapshots": snapshots], options: [.sortedKeys])
        else { return nil }
        return String(data: data, encoding: .utf8)
    }

    nonisolated static func calendarGone(
        known: [String: [String]],
        refs: Set<String>,
        listed: Set<String>,
        holds: (String) -> Bool,
        stillAllowed: () -> Bool
    ) -> [String: [String]]? {
        var gone: [String: [String]] = [:]
        var asked = false
        for (ref, ids) in known where refs.contains(ref) {
            for id in ids where !listed.contains(id) {
                guard !Task.isCancelled else { return nil }
                asked = true
                if !holds(id) { gone[ref, default: []].append(id) }
            }
        }
        if asked, !stillAllowed() { return nil }
        return gone
    }

    nonisolated static func calendarExternalID(_ eventID: String) -> String {
        eventID.firstIndex(of: ":").map { String(eventID[eventID.index(after: $0)...]) } ?? eventID
    }

    private nonisolated static func calendarHolds(_ store: EKEventStore, _ id: String) -> Bool {
        store.event(withIdentifier: id) != nil
            || store.calendarItem(withIdentifier: id) != nil
            || !store.calendarItems(withExternalIdentifier: calendarExternalID(id)).isEmpty
    }

    private nonisolated static func eventTiming(_ event: EKEvent) -> String {
        event.isAllDay ? "all-day" : (event.timeZone == nil ? "floating" : "zoned")
    }

    private nonisolated static func eventTimes(
        _ event: EKEvent,
        timing: String,
        iso: ISO8601DateFormatter,
        day: DateFormatter,
        floating: DateFormatter
    ) -> (String, String) {
        switch timing {
        case "all-day":
            return (day.string(from: event.startDate), day.string(from: event.endDate))
        case "floating":
            return (floating.string(from: event.startDate), floating.string(from: event.endDate))
        default:
            return (iso.string(from: event.startDate), iso.string(from: event.endDate))
        }
    }

    private nonisolated static func seriesWallKey(date: Date, timing: String, zone: TimeZone) -> String {
        let formatter = DateFormatter()
        formatter.calendar = Calendar(identifier: .gregorian)
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = zone
        formatter.dateFormat = timing == "all-day" ? "yyyy-MM-dd" : "yyyy-MM-dd'T'HH:mm:ss"
        return formatter.string(from: date)
    }

    nonisolated static func calendarEventFields(
        _ event: EKEvent,
        rule: Any,
        overrides: Any,
        iso: ISO8601DateFormatter,
        day: DateFormatter,
        floating: DateFormatter
    ) -> [String: Any] {
        let timing = eventTiming(event)
        let (starts, ends) = eventTimes(event, timing: timing, iso: iso, day: day, floating: floating)
        let alarms = (event.alarms ?? []).compactMap { alarm -> Int? in
            guard alarm.relativeOffset <= 0 else { return nil }
            return Int((-alarm.relativeOffset / 60).rounded())
        }
        let organizerURL = event.organizer?.url
        let attendees = (event.attendees ?? []).map { participant -> [String: Any] in
            var guest: [String: Any] = [
                "email": participant.url.absoluteString,
                "state": Self.participantState(participant.participantStatus),
                "role": Self.participantRole(participant.participantRole),
            ]
            if let name = participant.name, !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                guest["name"] = name
            }
            if let organizerURL, participant.url == organizerURL { guest["organizer"] = true }
            return guest
        }
        var fields: [String: Any] = [
            "title": event.title ?? "",
            "starts": starts,
            "ends": ends,
            "timing": timing,
            "zone": (timing == "all-day" ? nil : event.timeZone?.identifier) as Any? ?? NSNull(),
            "description": event.notes as Any? ?? NSNull(),
            "url": event.url?.absoluteString as Any? ?? NSNull(),
            "location": event.location as Any? ?? NSNull(),
            "rule": rule,
            "availability": Self.eventAvailability(event.availability),
            "status": Self.eventStatus(event.status),
            "overrides": overrides,
            "reminders": alarms,
            "attendees": attendees,
            "attachments": [] as [[String: Any]],
        ]
        if let structured = Self.structuredLocationPayload(event.structuredLocation, proximity: nil) {
            fields["structured_location"] = structured
        }
        if let conference = Self.conferenceURL(for: event) {
            fields["conference_url"] = conference
        } else {
            fields["conference_url"] = NSNull()
        }
        return fields
    }

    private static func remindersSnapshot(
        askPermission: Bool, pending: PendingStoreRead
    ) async -> (grant: Centraid_Core_V1_FollowGrant, inputJSON: String) {
        let store = EKEventStore()
        var status = EKEventStore.authorizationStatus(for: .reminder)
        if askPermission && status == .notDetermined {
            if #available(iOS 17.0, *) {
                do { _ = try await store.requestFullAccessToReminders() } catch { return (.unavailable, "") }
            } else {
                let granted = await withCheckedContinuation { continuation in
                    store.requestAccess(to: .reminder) { accepted, _ in continuation.resume(returning: accepted) }
                }
                if !granted { return (.refused, "") }
            }
            guard await pending.check() else { return (.cancelled, "") }
            status = EKEventStore.authorizationStatus(for: .reminder)
        }
        guard status == .fullAccess || status == .authorized else { return (followGrant(status), "") }
        let lists = store.calendars(for: .reminder)
        var snapshots: [[String: Any]] = []
        for list in lists {
            guard let recordsData = await reminderTasks(in: store, list: list),
                  let records = (try? JSONSerialization.jsonObject(with: recordsData)) as? [[String: Any]] else {
                return (.unavailable, "")
            }
            snapshots.append([
                "origin": ["ref": "list:\(list.calendarIdentifier)", "label": list.title],
                "records": records,
                "complete": true,
            ])
        }
        return encodeSnapshots(snapshots)
    }

    private func filesSnapshot(
        read: Centraid_Core_V1_ShellStoreRead, pending: PendingStoreRead
    ) async -> (grant: Centraid_Core_V1_FollowGrant, inputJSON: String) {
        if !read.askPermission {
            guard read.folderCursors.count == 1, let cursor = read.folderCursors.first,
                  read.folderRefs.contains(cursor.ref),
                  let snapshot = await existingFileFolderSnapshot(cursor, pending: pending) else {
                return (Task.isCancelled ? .cancelled : .unavailable, "")
            }
            return Self.encodeSnapshots([snapshot])
        }
        let picked = await withCheckedContinuation { continuation in
            FilePerformer.pickFolders { continuation.resume(returning: $0) }
        }
        guard await pending.check() else { return (.cancelled, "") }
        var selection = FileGrantStore.Selection(active: read.folderRefs)
        var added: [FileGrantStore.Grant] = []
        for url in picked {
            let scoped = url.startAccessingSecurityScopedResource()
            defer { if scoped { url.stopAccessingSecurityScopedResource() } }
            do {
                guard let grant = try await selection.pick(url, lookup: deviceGet) else { continue }
                guard let stored = FileGrantStore.encode(grant),
                      await pending.check(),
                      await devicePut("grant.\(grant.ref)", value: stored)
                else { throw CocoaError(.fileWriteUnknown) }
                pending.stagedFileGrant(grant.ref)
                added.append(grant)
            } catch {
                return (.unavailable, "")
            }
        }
        guard !added.isEmpty else { return (.cancelled, "") }
        var snapshots: [[String: Any]] = []
        for grant in added {
            guard await pending.check(),
                  let snapshot = await newFileFolderSnapshot(grant, pending: pending),
                  await pending.check() else {
                return (Task.isCancelled ? .cancelled : .unavailable, "")
            }
            snapshots.append(snapshot)
        }
        return Self.encodeSnapshots(snapshots)
    }

    private func existingFileFolderSnapshot(
        _ cursor: Centraid_Core_V1_ShellFolderCursor, pending: PendingStoreRead
    ) async -> [String: Any]? {
        guard let persisted = await deviceGet("grant.\(cursor.ref)"),
              await pending.check(),
              let grant = FileGrantStore.decode(ref: cursor.ref, value: persisted),
              let resolved = try? FileGrantStore.resolve(grant) else {
            return nil
        }
        let root = resolved.url
        guard root.startAccessingSecurityScopedResource() else { return nil }
        defer { root.stopAccessingSecurityScopedResource() }
        if resolved.refreshed.bookmark != grant.bookmark {
            guard let value = FileGrantStore.encode(resolved.refreshed),
                  await pending.check(),
                  await devicePut("grant.\(grant.ref)", value: value) else { return nil }
        }
        let walk: FileFollowWalk
        if let cached = roomFilesWalks[cursor.walkID], cached.ref == cursor.ref {
            walk = cached
        } else {
            guard let enumerated = await enumerateFileWalk(root: root, grant: resolved.refreshed) else { return nil }
            walk = enumerated
            guard Self.fileWalkWeight(walk) <= 8 * 1024 * 1024 else { return nil }
            roomFilesWalks = [cursor.walkID: walk]
        }
        guard walk.fingerprint.utf8.count <= 128 else { return nil }
        if cursor.phase.rawValue == 1 {
            let present = Set(walk.entries.map(\.externalID))
            let gone = walk.complete
                ? cursor.knownExternalIds.filter { !present.contains($0) }
                : []
            return [
                "walk_id": cursor.walkID,
                "origin": ["ref": grant.ref, "label": grant.label, "cursor": cursor.cursor],
                "records": [],
                "complete": false,
                "walk_complete": walk.complete,
                "walk_fingerprint": walk.fingerprint,
                "gone": gone,
            ]
        }
        guard cursor.phase.rawValue == 2,
              cursor.walkFingerprint == walk.fingerprint,
              let page = await importFilePage(walk: walk, sourceCursor: cursor.cursor) else { return nil }
        let hasMore = page.hasMore
        if !hasMore { roomFilesWalks.removeValue(forKey: cursor.walkID) }
        return [
            "walk_id": cursor.walkID,
            "origin": ["ref": grant.ref, "label": grant.label, "cursor": page.cursor],
            "records": page.records,
            "complete": page.complete,
            "has_more": hasMore,
            "walk_complete": page.walkComplete,
            "walk_fingerprint": walk.fingerprint,
        ]
    }

    private func newFileFolderSnapshot(_ grant: FileGrantStore.Grant, pending: PendingStoreRead) async -> [String: Any]? {
        guard let resolved = try? FileGrantStore.resolve(grant) else { return nil }
        let root = resolved.url
        guard root.startAccessingSecurityScopedResource() else { return nil }
        defer { root.stopAccessingSecurityScopedResource() }
        if resolved.refreshed.bookmark != grant.bookmark {
            guard let value = FileGrantStore.encode(resolved.refreshed),
                  await pending.check(),
                  await devicePut("grant.\(grant.ref)", value: value) else { return nil }
        }
        guard let walk = await enumerateFileWalk(root: root, grant: resolved.refreshed),
              Self.fileWalkWeight(walk) <= 8 * 1024 * 1024,
              let page = await importFilePage(walk: walk, sourceCursor: "") else { return nil }
        return page.pickedSnapshot(for: grant)
    }

    struct FileImportPage {
        let records: [[String: Any]]
        let cursor: String
        let hasMore: Bool
        let complete: Bool
        let walkComplete: Bool

        func pickedSnapshot(for grant: FileGrantStore.Grant) -> [String: Any] {
            var snapshot: [String: Any] = [
                "origin": grant.pickedOrigin(cursor: cursor),
                "records": records,
                "complete": complete,
            ]
            if hasMore, !complete, FileFollowCursor.decode(cursor)?.afterExternalID.isEmpty == false {
                snapshot["has_more"] = true
            }
            return snapshot
        }
    }

    private func importFilePage(walk: FileFollowWalk, sourceCursor: String) async -> FileImportPage? {
        guard var cursor = FileFollowCursor.decode(sourceCursor) else { return nil }
        if cursor.fingerprint != walk.fingerprint {
            cursor.afterExternalID = ""
            cursor.fingerprint = walk.fingerprint
        }
        let byID = Dictionary(uniqueKeysWithValues: walk.entries.map { ($0.externalID, $0) })
        var records: [[String: Any]] = []
        var stagedBytes: UInt64 = 0
        var visitedDeferred = Set<String>()
        for externalID in cursor.deferredExternalIDs {
            guard !Task.isCancelled else { return nil }
            visitedDeferred.insert(externalID)
            guard let entry = byID[externalID] else {
                cursor.resolve(externalID)
                continue
            }
            if let record = await stageFileEntry(entry, currentBytes: stagedBytes) {
                let size = record["size"] as? UInt64 ?? 0
                guard let total = FileFollowPaging.nextTotal(current: stagedBytes, adding: size) else {
                    continue
                }
                stagedBytes = total
                records.append(record)
                cursor.resolve(externalID)
            }
            if records.count >= FileFollowPaging.recordLimit { break }
        }
        var stoppedBeforeEntry = false
        if records.count < FileFollowPaging.recordLimit {
            for entry in walk.entries where entry.externalID > cursor.afterExternalID && !visitedDeferred.contains(entry.externalID) {
                guard !Task.isCancelled else { return nil }
                if let size = entry.size, size >= 0,
                   FileFollowPaging.nextTotal(current: stagedBytes, adding: UInt64(size)) == nil,
                   !records.isEmpty {
                    stoppedBeforeEntry = true
                    break
                }
                if let size = entry.size, size < 0 || UInt64(size) > FileFollowPaging.perFileLimit {
                    guard cursor.deferItem(entry.externalID) else { break }
                    cursor.afterExternalID = entry.externalID
                    continue
                }
                guard let record = await stageFileEntry(entry, currentBytes: stagedBytes) else {
                    guard cursor.deferItem(entry.externalID) else { break }
                    cursor.afterExternalID = entry.externalID
                    continue
                }
                let size = record["size"] as? UInt64 ?? 0
                guard let total = FileFollowPaging.nextTotal(current: stagedBytes, adding: size) else {
                    guard cursor.deferItem(entry.externalID) else { break }
                    cursor.afterExternalID = entry.externalID
                    continue
                }
                stagedBytes = total
                records.append(record)
                cursor.afterExternalID = entry.externalID
                if records.count >= FileFollowPaging.recordLimit { break }
            }
        }
        guard let encoded = cursor.encoded else { return nil }
        let remainingNormal = walk.entries.contains {
            $0.externalID > cursor.afterExternalID && !visitedDeferred.contains($0.externalID)
        }
        let hasMore = stoppedBeforeEntry || remainingNormal
        let noDebt = cursor.deferredExternalIDs.isEmpty
        var walkComplete = walk.complete
        if !hasMore && noDebt && walk.complete {
            if let verified = await enumerateFileWalk(rootPath: walk.rootPath, grant: nil) {
                walkComplete = verified.complete && verified.fingerprint == walk.fingerprint
                if !walkComplete { cursor.afterExternalID = "" }
            } else {
                walkComplete = false
                cursor.afterExternalID = ""
            }
        }
        return FileImportPage(
            records: records,
            cursor: cursor.encoded ?? encoded,
            hasMore: hasMore && cursor.encoded != sourceCursor,
            complete: !hasMore && noDebt && walkComplete,
            walkComplete: walkComplete
        )
    }

    private func stageFileEntry(_ entry: FileFollowEntry, currentBytes: UInt64) async -> [String: Any]? {
        let handle: Centraid_Core_V1_StageHandle
        switch await StageDoor.stage(core, file: entry.path, mediaType: entry.mediaType) {
        case .staged(let staged): handle = staged
        case .refused: return nil
        }
        let digest = handle.contentHash.lowercased()
        guard digest.utf8.count == 64,
              digest.utf8.allSatisfy({ ($0 >= 48 && $0 <= 57) || ($0 >= 97 && $0 <= 102) }),
              FileFollowPaging.nextTotal(current: currentBytes, adding: handle.byteSize) != nil else { return nil }
        var fields: [String: Any] = [
            "title": entry.title,
            "blob": digest,
            "media_type": entry.mediaType,
            "stat": entry.modified,
            "folder_path": entry.folderPath,
            "tags": entry.tags,
            "file_created_at": entry.fileCreatedAt as Any? ?? NSNull(),
        ]
        return [
            "external_id": entry.externalID,
            "size": handle.byteSize,
            "fields": fields,
        ]
    }

    private func enumerateFileWalk(root: URL, grant: FileGrantStore.Grant) async -> FileFollowWalk? {
        let status = RoomDirectoryEnumerationStatus()
        let work = Task.detached(priority: .utility) {
            Self.enumerateRoomFiles(at: root, status: status)
        }
        guard let entries = await withTaskCancellationHandler(operation: { await work.value }, onCancel: { work.cancel() }),
              status.canCommit,
              let fingerprint = FileFollowWalk.fingerprint(entries) else { return nil }
        return FileFollowWalk(ref: grant.ref, label: grant.label, rootPath: root.path, entries: entries, fingerprint: fingerprint, complete: status.complete)
    }

    private func enumerateFileWalk(rootPath: String, grant: FileGrantStore.Grant?) async -> FileFollowWalk? {
        let root = URL(fileURLWithPath: rootPath, isDirectory: true)
        let status = RoomDirectoryEnumerationStatus()
        let work = Task.detached(priority: .utility) {
            Self.enumerateRoomFiles(at: root, status: status)
        }
        guard let entries = await withTaskCancellationHandler(operation: { await work.value }, onCancel: { work.cancel() }),
              status.canCommit,
              let fingerprint = FileFollowWalk.fingerprint(entries) else { return nil }
        return FileFollowWalk(ref: grant?.ref ?? "", label: grant?.label ?? "", rootPath: rootPath, entries: entries, fingerprint: fingerprint, complete: status.complete)
    }

    private static func fileWalkWeight(_ walk: FileFollowWalk) -> Int {
        walk.entries.reduce(0) { total, entry in total + fileEntryWeight(entry) }
    }

    private nonisolated static func fileEntryWeight(_ entry: FileFollowEntry) -> Int {
        let tagBytes = entry.tags.reduce(0) { $0 + $1.utf8.count }
        var bytes = entry.externalID.utf8.count + entry.path.utf8.count
        bytes += entry.title.utf8.count + entry.mediaType.utf8.count
        bytes += entry.modified.utf8.count + entry.folderPath.utf8.count
        bytes += entry.fileCreatedAt?.utf8.count ?? 0
        return bytes + tagBytes + 64
    }

    private static func reminderTasks(in store: EKEventStore, list: EKCalendar) async -> Data? {
        await withCheckedContinuation { continuation in
            store.fetchReminders(matching: store.predicateForReminders(in: [list])) { reminders in
                continuation.resume(returning: reminders.flatMap(Self.reminderRecordsData))
            }
        }
    }

    nonisolated static func reminderRecord(_ task: EKReminder) -> [String: Any]? {
        let ext = task.calendarItemExternalIdentifier?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let externalID = ext.isEmpty ? task.calendarItemIdentifier : ext
        guard !externalID.isEmpty else { return nil }
        var fields: [String: Any] = ["title": task.title ?? "", "status": task.isCompleted ? "done" : "open"]
        let dueTiming = task.dueDateComponents.map { $0.hour == nil ? "all-day" : ($0.timeZone == nil ? "floating" : "zoned") }
        if let due = task.dueDateComponents, let date = Calendar.current.date(from: due) {
            if due.hour == nil, let year = due.year, let month = due.month, let day = due.day {
                fields["due"] = String(format: "%04d-%02d-%02d", year, month, day)
            } else if due.timeZone == nil, let year = due.year, let month = due.month,
                      let day = due.day, let hour = due.hour {
                // A floating reminder keeps the same wall clock when travelling. Adding
                // an offset here would make the core treat it as an instant instead.
                fields["due"] = String(format: "%04d-%02d-%02dT%02d:%02d", year, month, day, hour, due.minute ?? 0)
            } else {
                let formatter = ISO8601DateFormatter()
                formatter.timeZone = due.timeZone ?? TimeZone.current
                fields["due"] = formatter.string(from: date)
            }
            fields["due_timing"] = dueTiming
            fields["zone"] = due.timeZone?.identifier as Any? ?? NSNull()
        } else {
            fields["due"] = NSNull()
        }
        if let start = task.startDateComponents,
           let year = start.year, let month = start.month, let day = start.day,
           year > 0, year != NSDateComponentUndefined,
           month > 0, month != NSDateComponentUndefined,
           day > 0, day != NSDateComponentUndefined {
            fields["scheduled_on"] = String(format: "%04d-%02d-%02d", year, month, day)
        } else {
            fields["scheduled_on"] = NSNull()
        }
        fields["priority"] = task.priority
        fields["description"] = task.notes as Any? ?? NSNull()
        fields["url"] = task.url?.absoluteString as Any? ?? NSNull()
        fields["done_at"] = task.completionDate.map { ISO8601DateFormatter().string(from: $0) } as Any? ?? NSNull()
        fields["rule"] = Self.combinedRecurrenceRule(
            task.recurrenceRules,
            timing: dueTiming,
            zone: task.dueDateComponents?.timeZone
        ) as Any? ?? NSNull()
        fields["reminders"] = (task.alarms ?? []).compactMap { alarm -> Int? in
            guard alarm.relativeOffset <= 0 else { return nil }
            return Int((-alarm.relativeOffset / 60).rounded())
        }
        if let locationAlarm = (task.alarms ?? []).first(where: { $0.structuredLocation != nil }),
           let structured = Self.structuredLocationPayload(locationAlarm.structuredLocation, proximity: locationAlarm.proximity) {
            fields["structured_location"] = structured
        } else {
            fields["location_name"] = NSNull()
            fields["location_lat"] = NSNull()
            fields["location_lon"] = NSNull()
            fields["location_radius_m"] = NSNull()
            fields["location_proximity"] = NSNull()
        }
        return ["external_id": externalID, "fields": fields]
    }

    private nonisolated static func reminderRecordsData(_ reminders: [EKReminder]) -> Data? {
        let records = reminders.compactMap(Self.reminderRecord)
        return try? JSONSerialization.data(withJSONObject: records, options: [.sortedKeys])
    }

    static func encodeSnapshots(_ snapshots: [[String: Any]]) -> (grant: Centraid_Core_V1_FollowGrant, inputJSON: String) {
        guard let data = try? JSONSerialization.data(withJSONObject: ["snapshots": snapshots], options: [.sortedKeys]),
              let json = String(data: data, encoding: .utf8) else { return (.unavailable, "") }
        return (.granted, json)
    }

    private nonisolated static func enumerateRoomFiles(at root: URL, status: RoomDirectoryEnumerationStatus) -> [FileFollowEntry]? {
        let resourceKeys: Set<URLResourceKey> = [
            .isRegularFileKey, .isSymbolicLinkKey, .isHiddenKey, .isPackageKey,
            .fileSizeKey, .contentModificationDateKey, .creationDateKey,
        ]
        guard let enumerator = FileManager.default.enumerator(
            at: root,
            includingPropertiesForKeys: Array(resourceKeys),
            options: [],
            errorHandler: { _, _ in status.fail(); return false }
        ) else { return nil }
        let iso = ISO8601DateFormatter()
        iso.timeZone = TimeZone(secondsFromGMT: 0)
        var entries: [FileFollowEntry] = []
        var cacheBytes = 0
        var visited = 0
        for case let url as URL in enumerator {
            if Task.isCancelled { status.fail(); break }
            guard visited < 50_000 else { status.markPartial(); break }
            visited += 1
            let values: URLResourceValues
            do { values = try url.resourceValues(forKeys: resourceKeys) }
            catch { status.fail(); break }
            if values.isHidden == true || values.isSymbolicLink == true {
                status.markPartial()
                continue
            }
            if values.isPackage == true {
                status.markPartial()
                enumerator.skipDescendants()
                continue
            }
            guard values.isRegularFile == true else { continue }
            let relative = String(url.path.dropFirst(root.path.count)).trimmingCharacters(in: CharacterSet(charactersIn: "/"))
            guard !relative.isEmpty else { status.markPartial(); continue }
            let depth = relative.split(separator: "/").count
            guard depth <= 64 else { status.markPartial(); continue }
            let declared = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? FileFollowMime.unknown
            let mediaType = FileFollowMime.resolve(at: url, declared: declared)
            let byteSize = Int64(values.fileSize ?? 0)
            let mtimeMs = Int64(((values.contentModificationDate?.timeIntervalSince1970 ?? 0) * 1000).rounded(.down))
            let stat = "\(byteSize):\(mtimeMs)"
            let folderPath = (relative as NSString).deletingLastPathComponent
            let fileCreatedAt = values.creationDate.flatMap { date -> String? in
                date.timeIntervalSince1970 >= 0 ? iso.string(from: date) : nil
            }
            let entry = FileFollowEntry(
                externalID: relative,
                path: url.path,
                title: url.lastPathComponent,
                mediaType: mediaType,
                size: values.fileSize.map(Int64.init),
                modified: stat,
                folderPath: folderPath,
                fileCreatedAt: fileCreatedAt
            )
            let entryBytes = Self.fileEntryWeight(entry)
            guard cacheBytes + entryBytes <= 8 * 1024 * 1024 else { status.markPartial(); break }
            cacheBytes += entryBytes
            entries.append(entry)
        }
        return entries.sorted { $0.externalID < $1.externalID }
    }

    static func encodeSnapshot(origin: [String: Any], records: [[String: Any]], complete: Bool) -> (grant: Centraid_Core_V1_FollowGrant, inputJSON: String) {
        guard let data = try? JSONSerialization.data(withJSONObject: ["origin": origin, "records": records, "complete": complete], options: [.sortedKeys]),
              let json = String(data: data, encoding: .utf8) else { return (.unavailable, "") }
        return (.granted, json)
    }

    private nonisolated static func participantState(_ status: EKParticipantStatus) -> String {
        switch status {
        case .accepted: return "accepted"
        case .declined: return "declined"
        case .tentative: return "tentative"
        default: return "needs-action"
        }
    }

    nonisolated static func participantRole(_ role: EKParticipantRole) -> String {
        switch role {
        case .optional: return "optional"
        case .nonParticipant: return "non-participant"
        case .required, .chair, .unknown: return "required"
        @unknown default: return "required"
        }
    }

    nonisolated static func eventAvailability(_ availability: EKEventAvailability) -> String {
        switch availability {
        case .free: return "free"
        case .tentative: return "tentative"
        case .busy, .unavailable, .notSupported: return "busy"
        @unknown default: return "busy"
        }
    }

    nonisolated static func eventStatus(_ status: EKEventStatus) -> String {
        switch status {
        case .tentative: return "tentative"
        case .canceled: return "cancelled"
        case .confirmed, .none: return "confirmed"
        @unknown default: return "confirmed"
        }
    }

    nonisolated static func structuredLocationPayload(
        _ location: EKStructuredLocation?,
        proximity: EKAlarmProximity?
    ) -> [String: Any]? {
        guard let location else { return nil }
        var out: [String: Any] = [:]
        if let title = location.title?.trimmingCharacters(in: .whitespacesAndNewlines), !title.isEmpty {
            out["title"] = title
        }
        if let coord = location.geoLocation?.coordinate, CLLocationCoordinate2DIsValid(coord) {
            out["lat"] = coord.latitude
            out["lon"] = coord.longitude
            if location.radius > 0 { out["radius_m"] = location.radius }
            if let proximity {
                switch proximity {
                case .enter: out["proximity"] = "enter"
                case .leave: out["proximity"] = "leave"
                case .none: break
                @unknown default: break
                }
            }
        }
        return out.isEmpty ? nil : out
    }

    nonisolated static func conferenceURL(for event: EKEvent) -> String? {
        let hosts = ["zoom.us", "meet.google.com", "teams.microsoft.com", "teams.live.com", "webex.com", "facetime.apple.com", "meet.jit.si", "whereby.com"]
        func isConferenceURL(_ url: URL) -> Bool {
            guard let host = url.host?.lowercased() else { return false }
            return hosts.contains { host == $0 || host.hasSuffix(".\($0)") }
        }
        if let direct = event.url, isConferenceURL(direct) {
            return direct.absoluteString
        }
        let haystack = [event.location, event.notes].compactMap { $0 }.joined(separator: "\n")
        guard !haystack.isEmpty,
              let detector = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue) else {
            return nil
        }
        let range = NSRange(haystack.startIndex..<haystack.endIndex, in: haystack)
        for match in detector.matches(in: haystack, options: [], range: range) {
            if let url = match.url, isConferenceURL(url) {
                return url.absoluteString
            }
        }
        return nil
    }

    nonisolated static func calendarPaletteColor(_ cgColor: CGColor?) -> String {
        guard let cgColor,
              let srgb = CGColorSpace(name: CGColorSpace.sRGB),
              let converted = cgColor.converted(to: srgb, intent: .defaultIntent, options: nil),
              let components = converted.components,
              components.count >= 3 else {
            return "graphite"
        }
        return paletteColorKey(red: Double(components[0]), green: Double(components[1]), blue: Double(components[2]))
    }

    nonisolated static func paletteColorKey(red: Double, green: Double, blue: Double) -> String {
        func linear(_ channel: Double) -> Double {
            let clamped = min(max(channel, 0.0), 1.0)
            return clamped <= 0.04045 ? clamped / 12.92 : pow((clamped + 0.055) / 1.055, 2.4)
        }
        func oklab(r: Double, g: Double, b: Double) -> (l: Double, a: Double, b: Double) {
            let lr = linear(r), lg = linear(g), lb = linear(b)
            let l = cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb)
            let m = cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb)
            let s = cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb)
            return (
                0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
                1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
                0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s
            )
        }
        let target = oklab(r: red, g: green, b: blue)
        if hypot(target.a, target.b) < 0.03 { return "graphite" }

        let palette: [(String, Double, Double, Double)] = [
            ("blue",      0x1E / 255.0, 0x72 / 255.0, 0xDC / 255.0),
            ("mustard",   0xB0 / 255.0, 0x85 / 255.0, 0x05 / 255.0),
            ("violet",    0xAA / 255.0, 0x71 / 255.0, 0xE3 / 255.0),
            ("petrol",    0x13 / 255.0, 0x99 / 255.0, 0xB5 / 255.0),
            ("indigo",    0x67 / 255.0, 0x85 / 255.0, 0xF5 / 255.0),
            ("graphite",  0x66 / 255.0, 0x72 / 255.0, 0x7F / 255.0),
            ("raspberry", 0xCC / 255.0, 0x42 / 255.0, 0x68 / 255.0),
            ("orchid",    0xD4 / 255.0, 0x62 / 255.0, 0xB2 / 255.0),
            ("rose",      0xE0 / 255.0, 0x3E / 255.0, 0x5A / 255.0),
            ("amber",     0xD9 / 255.0, 0x6B / 255.0, 0x1E / 255.0),
            ("ochre",     0xB5 / 255.0, 0x7A / 255.0, 0x24 / 255.0),
            ("forest",    0x2B / 255.0, 0x7B / 255.0, 0x51 / 255.0),
            ("teal",      0x00 / 255.0, 0x8C / 255.0, 0x8C / 255.0),
            ("slate",     0x3A / 255.0, 0x5E / 255.0, 0x8B / 255.0),
        ]
        return palette.min { lhs, rhs in
            let lo = oklab(r: lhs.1, g: lhs.2, b: lhs.3)
            let ro = oklab(r: rhs.1, g: rhs.2, b: rhs.3)
            let ld = (target.l - lo.l) * (target.l - lo.l) + (target.a - lo.a) * (target.a - lo.a) + (target.b - lo.b) * (target.b - lo.b)
            let rd = (target.l - ro.l) * (target.l - ro.l) + (target.a - ro.a) * (target.a - ro.a) + (target.b - ro.b) * (target.b - ro.b)
            return ld < rd
        }?.0 ?? "graphite"
    }

    nonisolated static func calendarOccurrenceID(itemID: String, occurrenceDate: Date) -> String {
        let millis = Int64((occurrenceDate.timeIntervalSince1970 * 1000).rounded(.down))
        return "\(itemID)#\(millis)"
    }

    nonisolated static func combinedRecurrenceRule(
        _ rules: [EKRecurrenceRule]?,
        timing: String? = nil,
        zone: TimeZone? = nil
    ) -> String? {
        guard let rules, !rules.isEmpty else { return nil }
        if rules.count == 1 { return recurrenceRule(rules[0], timing: timing, zone: zone) }
        let first = rules[0]
        let compatible = rules.dropFirst().allSatisfy {
            $0.frequency == first.frequency && $0.interval == first.interval
        }
        guard compatible else { return recurrenceRule(first, timing: timing, zone: zone) }

        var byDay: [String] = []
        var byMonthDay: [Int] = []
        var byYearDay: [Int] = []
        var byWeekNo: [Int] = []
        var byMonth: [Int] = []
        var bySetPos: [Int] = []
        for rule in rules {
            let names: [EKWeekday: String] = [
                .sunday: "SU", .monday: "MO", .tuesday: "TU", .wednesday: "WE",
                .thursday: "TH", .friday: "FR", .saturday: "SA",
            ]
            for day in rule.daysOfTheWeek ?? [] {
                guard let name = names[day.dayOfTheWeek] else { continue }
                let token = day.weekNumber == 0 ? name : "\(day.weekNumber)\(name)"
                if !byDay.contains(token) { byDay.append(token) }
            }
            for v in rule.daysOfTheMonth ?? [] where !byMonthDay.contains(v.intValue) { byMonthDay.append(v.intValue) }
            for v in rule.daysOfTheYear ?? [] where !byYearDay.contains(v.intValue) { byYearDay.append(v.intValue) }
            for v in rule.weeksOfTheYear ?? [] where !byWeekNo.contains(v.intValue) { byWeekNo.append(v.intValue) }
            for v in rule.monthsOfTheYear ?? [] where !byMonth.contains(v.intValue) { byMonth.append(v.intValue) }
            for v in rule.setPositions ?? [] where !bySetPos.contains(v.intValue) { bySetPos.append(v.intValue) }
        }
        let frequency: String
        switch first.frequency {
        case .daily: frequency = "DAILY"
        case .weekly: frequency = "WEEKLY"
        case .monthly: frequency = "MONTHLY"
        case .yearly: frequency = "YEARLY"
        @unknown default: frequency = "DAILY"
        }
        // EventKit hands a reminder's rules back in no fixed order; sort so one reminder always
        // reads as one rule and a re-read is not mistaken for an edit.
        let weekOrder = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
        func dayKey(_ token: String) -> (Int, Int) {
            let name = String(token.suffix(2))
            return (Int(token.dropLast(2)) ?? 0, weekOrder.firstIndex(of: name) ?? weekOrder.count)
        }
        byDay.sort { dayKey($0) < dayKey($1) }
        byMonthDay.sort()
        byYearDay.sort()
        byWeekNo.sort()
        byMonth.sort()
        bySetPos.sort()
        var parts = ["FREQ=\(frequency)"]
        if first.interval > 1 { parts.append("INTERVAL=\(first.interval)") }
        if !byDay.isEmpty { parts.append("BYDAY=\(byDay.joined(separator: ","))") }
        if !byMonthDay.isEmpty { parts.append("BYMONTHDAY=\(byMonthDay.map(String.init).joined(separator: ","))") }
        if !byYearDay.isEmpty { parts.append("BYYEARDAY=\(byYearDay.map(String.init).joined(separator: ","))") }
        if !byWeekNo.isEmpty { parts.append("BYWEEKNO=\(byWeekNo.map(String.init).joined(separator: ","))") }
        if !byMonth.isEmpty { parts.append("BYMONTH=\(byMonth.map(String.init).joined(separator: ","))") }
        if !bySetPos.isEmpty { parts.append("BYSETPOS=\(bySetPos.map(String.init).joined(separator: ","))") }
        if let endPart = recurrenceEndPart(rules.compactMap(\.recurrenceEnd).first, timing: timing, zone: zone) {
            parts.append(endPart)
        }
        return parts.joined(separator: ";")
    }

    private nonisolated static func recurrenceEndPart(
        _ end: EKRecurrenceEnd?,
        timing: String?,
        zone: TimeZone?
    ) -> String? {
        guard let end else { return nil }
        if end.occurrenceCount > 0 { return "COUNT=\(end.occurrenceCount)" }
        guard let date = end.endDate else { return nil }
        let formatter = DateFormatter()
        formatter.calendar = Calendar(identifier: .gregorian)
        formatter.locale = Locale(identifier: "en_US_POSIX")
        switch timing {
        case "all-day":
            formatter.timeZone = zone ?? TimeZone.current
            formatter.dateFormat = "yyyyMMdd"
        case "floating":
            formatter.timeZone = TimeZone.current
            formatter.dateFormat = "yyyyMMdd'T'HHmmss"
        default:
            formatter.timeZone = TimeZone(secondsFromGMT: 0)
            formatter.dateFormat = "yyyyMMdd'T'HHmmss'Z'"
        }
        return "UNTIL=\(formatter.string(from: date))"
    }

    nonisolated static func recurrenceRule(_ rule: EKRecurrenceRule, timing: String? = nil, zone: TimeZone? = nil) -> String {
        let frequency: String
        switch rule.frequency {
        case .daily: frequency = "DAILY"
        case .weekly: frequency = "WEEKLY"
        case .monthly: frequency = "MONTHLY"
        case .yearly: frequency = "YEARLY"
        @unknown default: frequency = "DAILY"
        }
        var parts = ["FREQ=\(frequency)"]
        if rule.interval > 1 { parts.append("INTERVAL=\(rule.interval)") }
        if let days = rule.daysOfTheWeek, !days.isEmpty {
            let names: [EKWeekday: String] = [
                .sunday: "SU", .monday: "MO", .tuesday: "TU", .wednesday: "WE",
                .thursday: "TH", .friday: "FR", .saturday: "SA",
            ]
            let values = days.compactMap { day -> String? in
                guard let name = names[day.dayOfTheWeek] else { return nil }
                return day.weekNumber == 0 ? name : "\(day.weekNumber)\(name)"
            }
            if !values.isEmpty { parts.append("BYDAY=\(values.joined(separator: ","))") }
        }
        func append(_ key: String, _ values: [NSNumber]?) {
            guard let values, !values.isEmpty else { return }
            parts.append("\(key)=\(values.map(\.stringValue).joined(separator: ","))")
        }
        append("BYMONTHDAY", rule.daysOfTheMonth)
        append("BYYEARDAY", rule.daysOfTheYear)
        append("BYWEEKNO", rule.weeksOfTheYear)
        append("BYMONTH", rule.monthsOfTheYear)
        append("BYSETPOS", rule.setPositions)
        if let endPart = recurrenceEndPart(rule.recurrenceEnd, timing: timing, zone: zone) {
            parts.append(endPart)
        }
        return parts.joined(separator: ";")
    }

    nonisolated static func contactRecord(_ contact: CNContact, lists: [String] = []) -> [String: Any] {
        let points = contactPoints(contact)
        let displayName = CNContactFormatter.string(from: contact, style: .fullName)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let firstReachable = points.first { ($0["value"] as? String)?.isEmpty == false }?["value"] as? String
        let title = [displayName, contact.organizationName, firstReachable]
            .compactMap { $0?.isEmpty == false ? $0 : nil }
            .first ?? ""

        let prefix = contact.isKeyAvailable(CNContactNamePrefixKey) ? contact.namePrefix : ""
        let middle = contact.isKeyAvailable(CNContactMiddleNameKey) ? contact.middleName : ""
        let suffix = contact.isKeyAvailable(CNContactNameSuffixKey) ? contact.nameSuffix : ""
        let department = contact.isKeyAvailable(CNContactDepartmentNameKey) ? contact.departmentName : ""

        var orgs: [[String: Any]] = []
        let trimmedOrg = contact.organizationName.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmedOrg.isEmpty {
            var orgEntry: [String: Any] = ["org": trimmedOrg]
            let trimmedRole = contact.jobTitle.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmedRole.isEmpty { orgEntry["role"] = trimmedRole }
            let trimmedDept = department.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmedDept.isEmpty { orgEntry["department"] = trimmedDept }
            orgs.append(orgEntry)
        }

        let uniqueLists = Array(Set(lists.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }))
            .sorted { $0.localizedCaseInsensitiveCompare($1) == .orderedAscending }

        var fields: [String: Any] = [
            "title": title,
            "form": contactForm(contact.contactType),
            "points": points,
            "dates": contactDates(contact),
            "orgs": orgs,
            "lists": uniqueLists,
            "relationships": contactRelationships(contact),
        ]
        let phonetic = [contact.phoneticGivenName, contact.phoneticMiddleName, contact.phoneticFamilyName]
            .filter { !$0.isEmpty }.joined(separator: " ")
        for (key, value) in [
            ("sort_name", displayName),
            ("prefix", prefix),
            ("given", contact.givenName),
            ("middle", middle),
            ("family", contact.familyName),
            ("suffix", suffix),
            ("phonetic", phonetic),
            ("nickname", contact.nickname),
            ("org", contact.organizationName),
            ("role", contact.jobTitle),
            ("department", department),
        ] {
            fields[key] = value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? NSNull() : value as Any
        }
        if contact.isKeyAvailable(CNContactImageDataAvailableKey), !contact.imageDataAvailable {
            fields["avatar"] = NSNull()
        }
        if contact.isKeyAvailable(CNContactNoteKey) {
            let note = contact.note.trimmingCharacters(in: .whitespacesAndNewlines)
            fields["notes"] = note.isEmpty ? NSNull() : note
        }
        return ["external_id": contact.identifier, "fields": fields]
    }

    nonisolated static func contactForm(_ type: CNContactType) -> String {
        type == .organization ? "org" : "person"
    }

    private nonisolated static func contactPoints(_ contact: CNContact) -> [[String: Any]] {
        var points: [[String: Any]] = []
        for value in contact.phoneNumbers {
            let label = value.label.map(CNLabeledValue<NSString>.localizedString(forLabel:))
            var point: [String: Any] = ["kind": "phone", "value": value.value.stringValue]
            if let label, !label.isEmpty { point["label"] = label }
            points.append(point)
        }
        for value in contact.emailAddresses {
            let label = value.label.map(CNLabeledValue<NSString>.localizedString(forLabel:))
            var point: [String: Any] = ["kind": "email", "value": String(value.value)]
            if let label, !label.isEmpty { point["label"] = label }
            points.append(point)
        }
        for value in contact.urlAddresses {
            let label = value.label.map(CNLabeledValue<NSString>.localizedString(forLabel:))
            var point: [String: Any] = ["kind": "url", "value": String(value.value)]
            if let label, !label.isEmpty { point["label"] = label }
            points.append(point)
        }
        for value in contact.postalAddresses {
            let label = value.label.map(CNLabeledValue<CNPostalAddress>.localizedString(forLabel:))
            var point: [String: Any] = ["kind": "address", "value": CNPostalAddressFormatter.string(from: value.value, style: .mailingAddress)]
            if let label, !label.isEmpty { point["label"] = label }
            points.append(point)
        }
        if contact.isKeyAvailable(CNContactSocialProfilesKey) {
            for value in contact.socialProfiles {
                let profile = value.value
                let raw = !profile.username.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    ? profile.username
                    : profile.urlString
                let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !trimmed.isEmpty else { continue }
                let label = value.label.map(CNLabeledValue<CNSocialProfile>.localizedString(forLabel:))
                    ?? (!profile.service.isEmpty ? profile.service : nil)
                var point: [String: Any] = ["kind": "social", "value": trimmed]
                if let label, !label.isEmpty { point["label"] = label }
                points.append(point)
            }
        }
        if contact.isKeyAvailable(CNContactInstantMessageAddressesKey) {
            for value in contact.instantMessageAddresses {
                let im = value.value
                let trimmed = im.username.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !trimmed.isEmpty else { continue }
                let label = value.label.map(CNLabeledValue<CNInstantMessageAddress>.localizedString(forLabel:))
                    ?? (!im.service.isEmpty ? im.service : nil)
                var point: [String: Any] = ["kind": "im", "value": trimmed]
                if let label, !label.isEmpty { point["label"] = label }
                points.append(point)
            }
        }
        return points
    }

    private nonisolated static func contactRelationships(_ contact: CNContact) -> [[String: Any]] {
        guard contact.isKeyAvailable(CNContactRelationsKey) else { return [] }
        return contact.contactRelations.compactMap { entry in
            let name = entry.value.name.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !name.isEmpty else { return nil }
            let rawLabel = entry.label.map(CNLabeledValue<CNContactRelation>.localizedString(forLabel:))
                ?? entry.label
                ?? "related"
            let kind = rawLabel.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            return ["name": name, "kind": kind.isEmpty ? "related" : kind]
        }
    }

    private nonisolated static func formatContactDate(_ components: DateComponents) -> String? {
        guard let month = components.month, let day = components.day,
              month > 0, month != NSDateComponentUndefined,
              day > 0, day != NSDateComponentUndefined else {
            return nil
        }
        if let year = components.year, year > 0, year != NSDateComponentUndefined {
            return String(format: "%04d-%02d-%02d", year, month, day)
        }
        return String(format: "--%02d-%02d", month, day)
    }

    private nonisolated static func contactDates(_ contact: CNContact) -> [[String: Any]] {
        var dates: [[String: Any]] = []
        if let birthday = contact.birthday, let formatted = formatContactDate(birthday) {
            dates.append(["kind": "birthday", "date": formatted])
        }
        if contact.isKeyAvailable(CNContactNonGregorianBirthdayKey),
           let altBirthday = contact.nonGregorianBirthday {
            let sourceCalendar = altBirthday.calendar ?? Calendar(identifier: .gregorian)
            let gregorian = Calendar(identifier: .gregorian)
            let hasYear = (altBirthday.year ?? 0) > 0 && altBirthday.year != NSDateComponentUndefined
            var resolved: String?
            if let date = sourceCalendar.date(from: altBirthday) {
                let parts = gregorian.dateComponents([.year, .month, .day], from: date)
                if let month = parts.month, let day = parts.day {
                    if hasYear, let year = parts.year, year > 0 {
                        resolved = String(format: "%04d-%02d-%02d", year, month, day)
                    } else {
                        resolved = String(format: "--%02d-%02d", month, day)
                    }
                }
            }
            if resolved == nil {
                resolved = formatContactDate(altBirthday)
            }
            if let resolved {
                dates.append(["kind": "other", "date": resolved, "label": "Alternate birthday"])
            }
        }
        if contact.isKeyAvailable(CNContactDatesKey) {
            for entry in contact.dates {
                let components = entry.value as DateComponents
                guard let formatted = formatContactDate(components) else { continue }
                let rawLabel = entry.label ?? ""
                let localized = entry.label.map(CNLabeledValue<NSDateComponents>.localizedString(forLabel:)) ?? ""
                let isAnniversary = rawLabel == CNLabelDateAnniversary
                    || localized.lowercased().contains("anniversary")
                var item: [String: Any] = [
                    "kind": isAnniversary ? "anniversary" : "other",
                    "date": formatted,
                ]
                let label = localized.trimmingCharacters(in: .whitespacesAndNewlines)
                if !label.isEmpty { item["label"] = label }
                dates.append(item)
            }
        }
        return dates
    }
    #endif

    func answerEffects(
        _ effects: [Centraid_Core_V1_ShellEffect],
        instance: UInt64?,
        responseEpoch: UInt64? = nil
    ) {
        guard let instance else { return }
        let epoch = responseEpoch ?? secureEpochFloor
        Task { [weak self] in
            await self?.performResponseEffects(effects, instance: instance, responseEpoch: epoch)
        }
    }

    func performResponseEffects(
        _ effects: [Centraid_Core_V1_ShellEffect],
        instance: UInt64,
        responseEpoch: UInt64
    ) async {
        for effect in effects {
            guard Self.allows(effect: effect, responseEpoch: responseEpoch, secureEpochFloor: secureEpochFloor) else { continue }
            await perform(effect, instance: instance, responseEpoch: responseEpoch)
        }
    }

    private func perform(
        _ effect: Centraid_Core_V1_ShellEffect,
        instance: UInt64,
        responseEpoch: UInt64
    ) async {
        guard Self.allows(effect: effect, responseEpoch: responseEpoch, secureEpochFloor: secureEpochFloor) else { return }
        guard claimedEffectIDs.insert(effect.effectID).inserted else { return }
        let ownerTicket: UInt64?
        if case .ownerCheck(let check)? = effect.kind, !check.cancel {
            cancelOwnerCheck()
            ownerTicket = ownerCheckGeneration
            activeOwnerCheck = (effect, instance)
        } else {
            ownerTicket = nil
        }
        if let shellEffectPerformer {
            let outcome = await shellEffectPerformer(effect)
            guard Self.allows(effect: effect, responseEpoch: responseEpoch, secureEpochFloor: secureEpochFloor) else { return }
            if let ownerTicket, ownerTicket != ownerCheckGeneration { return }
            if ownerTicket != nil { activeOwnerCheck = nil }
            answer(effect, instance: instance, outcome: outcome)
            return
        }
        switch effect.kind {
        case .openScreen(let openScreen)?:
            guard openScreen.hasRoute, let onOpenScreenRoute else {
                answer(effect, instance: instance, failed: EffectReason.unavailable)
                return
            }
            onOpenScreenRoute(openScreen.route)
            answer(effect, instance: instance, done: true)
        case .openSettings(let open)?:
            if open.choose {
                FrontPage.whenSettled { [weak self] page in
                    guard let page else {
                        self?.answer(effect, instance: instance, failed: EffectReason.noWindow)
                        return
                    }
                    PHPhotoLibrary.shared().presentLimitedLibraryPicker(from: page) { _ in
                        Task { @MainActor in self?.answer(effect, instance: instance, done: true) }
                    }
                }
                return
            }
            let opened = await ScreenStore.openSettings(for: open.system)
            answer(effect, instance: instance, done: opened)
        case .setAppIcon(let icon)?:
            switch await AppIconPerformer.set(icon.name) {
            case .done: answer(effect, instance: instance, done: true)
            case .unsupported: answer(effect, instance: instance, failed: EffectReason.unsupported)
            case .failed: answer(effect, instance: instance, failed: EffectReason.failed)
            }
        case .openURL(let open)?:
            let dials = open.url.hasPrefix("tel:") || open.url.hasPrefix("sms:")
            guard let url = URL(string: dials ? open.url.replacingOccurrences(of: " ", with: "") : open.url),
                  let scheme = url.scheme?.lowercased(),
                  ["https", "http", "mailto", "calshow", "tel", "sms"].contains(scheme)
            else {
                answer(effect, instance: instance, failed: EffectReason.unsupported)
                return
            }
            UIApplication.shared.open(url, options: [:]) { [weak self] opened in
                self?.answer(effect, instance: instance, done: opened)
            }
        case .share(let share)?:
            guard !backgrounded,
                  Self.allows(effect: effect, responseEpoch: responseEpoch, secureEpochFloor: secureEpochFloor)
            else { return }
            let folder = FilePerformer.shareDirectory()
            try? FileManager.default.removeItem(at: folder)
            var items: [Any] = []
            for item in share.items {
                if !item.text.isEmpty { items.append(item.text) }
                if !item.path.isEmpty || !item.osRef.isEmpty {
                    do {
                        items.append(try await ShelfCopyExport.copy(item, in: folder))
                    } catch {
                        try? FileManager.default.removeItem(at: folder)
                        let reason = (error as? ShelfCopyExport.Failure)?.reason ?? EffectReason.unreadable
                        answer(effect, instance: instance, failed: reason)
                        return
                    }
                }
            }
            guard !backgrounded,
                  Self.allows(effect: effect, responseEpoch: responseEpoch, secureEpochFloor: secureEpochFloor)
            else {
                try? FileManager.default.removeItem(at: folder)
                return
            }
            guard !items.isEmpty else {
                answer(effect, instance: instance, failed: EffectReason.unavailable)
                return
            }
            let sheet = UIActivityViewController(activityItems: items, applicationActivities: nil)
            activeShareController = sheet
            sheet.completionWithItemsHandler = { [weak self, weak sheet] activity, completed, _, _ in
                Task { @MainActor in
                    if self?.activeShareController === sheet { self?.activeShareController = nil }
                    guard activity == nil || completed else { return }
                    try? FileManager.default.removeItem(at: folder)
                    self?.answer(effect, instance: instance, done: completed, failed: completed ? nil : EffectReason.cancelled)
                }
            }
            if !share.subject.isEmpty { sheet.setValue(share.subject, forKey: "subject") }
            FrontPage.present(sheet) { [weak self] shown in
                guard !shown else { return }
                try? FileManager.default.removeItem(at: folder)
                self?.answer(effect, instance: instance, failed: EffectReason.unavailable)
            }
        case .clipboardCopy(let copy)?:
            if copy.clearOwned_p {
                LockerClipboardLeaseStore.clearOwnedClipboard(vaultID: copy.ownerVaultID)
                answer(effect, instance: instance, done: true)
                return
            }
            var item: [String: Any] = ["public.utf8-plain-text": copy.text]
            if copy.leaseS > 0 {
                let expiresAt = Date(timeIntervalSinceNow: TimeInterval(copy.leaseS))
                if copy.sealed, !copy.ownerVaultID.isEmpty {
                    let token = UUID().uuidString
                    do {
                        try LockerClipboardLeaseStore.record(
                            vaultID: copy.ownerVaultID,
                            token: token,
                            text: copy.text,
                            expiresAt: expiresAt
                        )
                    } catch {
                        answer(effect, instance: instance, failed: EffectReason.unwritable)
                        return
                    }
                    item[LockerClipboardLeaseStore.markerType] = Data(token.utf8)
                } else {
                    LockerClipboardLeaseStore.remove()
                }
                UIPasteboard.general.setItems(
                    [item],
                    options: copy.sealed ? [.expirationDate: expiresAt, .localOnly: true] : [.expirationDate: expiresAt]
                )
                answer(effect, instance: instance, done: true)
                return
            }
            if copy.sealed {
                answer(effect, instance: instance, failed: EffectReason.unsupported)
                return
            } else {
                LockerClipboardLeaseStore.remove()
                UIPasteboard.general.string = copy.text
            }
            answer(effect, instance: instance, done: true)
        case .ownerCheck(let check)?:
            guard Self.allows(effect: effect, responseEpoch: responseEpoch, secureEpochFloor: secureEpochFloor) else { return }
            if check.cancel {
                cancelOwnerCheck()
                answer(effect, instance: instance, done: true)
                return
            }
            if DevOwner.present {
                activeOwnerCheck = nil
                answer(effect, instance: instance, outcome: OwnerCheckOutcome.of(
                    available: true, errorCode: nil, passed: true
                ))
                return
            }
            let context = LAContext()
            ownerContext = context
            var policyError: NSError?
            let available = context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &policyError)
            guard available else {
                ownerContext = nil
                guard ownerTicket == ownerCheckGeneration else { return }
                activeOwnerCheck = nil
                answer(effect, instance: instance, outcome: OwnerCheckOutcome.of(
                    available: false, errorCode: policyError?.code, passed: false
                ))
                return
            }
            let contextID = ObjectIdentifier(context)
            context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: check.reason) { [weak self] passed, error in
                Task { @MainActor in
                    guard let self,
                          let current = self.ownerContext,
                          ObjectIdentifier(current) == contextID,
                          ownerTicket == self.ownerCheckGeneration,
                          Self.allows(effect: effect, responseEpoch: responseEpoch, secureEpochFloor: self.secureEpochFloor)
                    else { return }
                    self.ownerContext = nil
                    self.activeOwnerCheck = nil
                    self.answer(effect, instance: instance, outcome: OwnerCheckOutcome.of(
                        available: true, errorCode: (error as? LAError)?.code.rawValue, passed: passed
                    ))
                }
            }
        case .currentLocation(let location)?:
            let read: CurrentLocationRequest.Purpose = location.precise ? .precise : .read
            requestLocation(location.askPermission ? .connect : read, effect: effect, instance: instance)
        case .permissionStatus(let permission)?:
            var grant = Centraid_Core_V1_ShellGrant()
            switch permission.kind {
            case "location":
                requestLocation(.status, effect: effect, instance: instance)
                return
            case "photos":
                grant.grant = Self.followGrant(PHPhotoLibrary.authorizationStatus(for: .readWrite))
            case "camera":
                grant.grant = Self.followGrant(AVCaptureDevice.authorizationStatus(for: .video))
            case "contacts":
                grant.grant = Self.followGrant(CNContactStore.authorizationStatus(for: .contacts))
            case "calendar":
                grant.grant = Self.followGrant(EKEventStore.authorizationStatus(for: .event))
            case "reminders":
                grant.grant = Self.followGrant(EKEventStore.authorizationStatus(for: .reminder))
            case "health":
                grant.grant = HKHealthStore.isHealthDataAvailable() ? .limited : .unavailable
            case "notifications":
                let settings = await UNUserNotificationCenter.current().notificationSettings()
                grant.grant = Self.followGrant(settings.authorizationStatus)
            case "autofill":
                grant.grant = await LockerFill.phoneFills() ? .granted : .refused
            default:
                answer(effect, instance: instance, failed: EffectReason.unavailable)
                return
            }
            answer(effect, instance: instance, grant: grant)
        case .phoneWatch(let watch)?:
            if !(await setPhoneWatch(watch.system, on: watch.on, folderRefs: watch.folderRefs)) {
                answer(effect, instance: instance, failed: EffectReason.unavailable)
                return
            }
            answer(effect, instance: instance, done: true)
        case .releaseGrant(let release)?:
            let removed = await deviceDelete("grant.\(release.ref)")
            answer(effect, instance: instance, done: removed, failed: removed ? nil : EffectReason.failed)
        case .storeRead?:
            answer(effect, instance: instance, failed: EffectReason.unavailable)
        case .previewFile(let file)?:
            guard !backgrounded else {
                answer(effect, instance: instance, failed: EffectReason.cancelled)
                return
            }
            DocumentPreview.shared.show(file, in: instance) { [weak self] outcome in
                self?.answer(effect, instance: instance, outcome: outcome)
            }
        case .showSealedFile(let file)?:
            guard !backgrounded else {
                answer(effect, instance: instance, failed: EffectReason.cancelled)
                return
            }
            DocumentPreview.shared.show(sealed: file, in: instance) { [weak self] outcome in
                self?.answer(effect, instance: instance, outcome: outcome)
            }
        case .saveFile(let file)?:
            var save = Centraid_Core_V1_SaveFilePath()
            save.path = file.path
            save.name = file.name
            FilePerformer.savePath(save) { [weak self] outcome in
                self?.answer(effect, instance: instance, outcome: outcome)
            }
        case .pickFile(let pick)?:
            FilePerformer.pickPaths(pick) { [weak self] result in
                Task { @MainActor in
                    switch result {
                    case .success(let items):
                        guard let staged = pick.temporary ? items : await self?.stagePickedItems(items) else {
                            self?.answer(effect, instance: instance, failed: EffectReason.unreadable)
                            return
                        }
                        var picked = Centraid_Core_V1_ShellPicked()
                        picked.items = staged
                        self?.answer(effect, instance: instance, picked: picked)
                    case .failure(let failure):
                        self?.answer(effect, instance: instance, failed: failure.effectReason)
                    }
                }
            }
        case .pickPhoto(let pick)?:
            let pickPhotos = pick.camera
                ? { FilePerformer.takePhoto(temporary: pick.temporary, $0) }
                : { FilePerformer.pickPhotos(pick, $0) }
            picking = instance
            pickPhotos { [weak self] result in
                Task { @MainActor in
                    defer { self?.donePicking() }
                    switch result {
                    case .success(let items):
                        let prepared: [Centraid_Core_V1_ShellPickedItem]?
                        if pick.temporary {
                            prepared = items
                        } else if pick.forChat {
                            defer {
                                for item in items {
                                    let url = URL(fileURLWithPath: item.path)
                                    if Self.isTemporaryPickedFile(url) { try? FileManager.default.removeItem(at: url) }
                                }
                            }
                            if let item = items.first, let image = await ChatImageOcr.prepare(item) {
                                prepared = [image]
                            } else {
                                prepared = nil
                            }
                        } else {
                            prepared = await self?.stagePickedItems(items)
                        }
                        guard let staged = prepared else {
                            self?.answer(effect, instance: instance, failed: EffectReason.unreadable)
                            return
                        }
                        var picked = Centraid_Core_V1_ShellPicked()
                        picked.items = staged
                        self?.answer(effect, instance: instance, picked: picked)
                    case .failure(let failure):
                        self?.answer(effect, instance: instance, failed: failure.effectReason)
                    }
                }
            }
        case .scanDocument(let scan)?:
            FilePerformer.scanDocument(temporary: scan.temporary) { [weak self] result in
                Task { @MainActor in
                    switch result {
                    case .success(let items):
                        guard let staged = scan.temporary ? items : await self?.stagePickedItems(items) else {
                            self?.answer(effect, instance: instance, failed: EffectReason.unreadable)
                            return
                        }
                        var picked = Centraid_Core_V1_ShellPicked()
                        picked.items = staged
                        self?.answer(effect, instance: instance, picked: picked)
                    case .failure(let failure):
                        self?.answer(effect, instance: instance, failed: failure.effectReason)
                    }
                }
            }
        case .scanCode(let scan)?:
            PairScan.run(setup: scan) { [weak self] outcome in
                self?.answer(effect, instance: instance, outcome: outcome)
            }
        case .renderEdit(let edit)?:
            renderEdit(edit, effect: effect, instance: instance)
        case .photoDelete(let deletion)?:
            Task { [weak self] in
                guard let self else { return }
                self.answer(
                    effect,
                    instance: instance,
                    outcome: await Self.deletePhonePhotos(deletion.items, core: self.core)
                )
            }
        case .modelDownload(let download)?:
            guard download.hasTransfer else {
                answer(effect, instance: instance, failed: EffectReason.unsupported)
                return
            }
            let asset = ChatAsset(download.transfer)
            let job = UUID()
            coreEffectTasks[job] = Task { [weak self] in
                defer { self?.coreEffectTasks[job] = nil }
                let result = await ChatModelDownloader.shared.startAndWait(asset)
                guard !Task.isCancelled else { return }
                switch result {
                case .kept:
                    self?.answer(effect, instance: instance, done: true)
                case .failed:
                    self?.answer(effect, instance: instance, failed: EffectReason.failed)
                case .cancelled:
                    self?.answer(effect, instance: instance, failed: EffectReason.cancelled)
                }
            }
        case .modelDownloadPause(let pause)?:
            ChatModelDownloader.shared.pause(fileName: pause.name)
            answer(effect, instance: instance, done: true)
        case .deleteModelFile(let gone)?:
            if ChatModelStore.deleteFile(named: gone.fileName, in: gone.modelsDir) {
                answer(effect, instance: instance, done: true)
            } else {
                answer(effect, instance: instance, failed: EffectReason.unwritable)
            }
        default:
            answer(effect, instance: instance, failed: EffectReason.unavailable)
        }
    }

    private func renderEdit(_ edit: Centraid_Core_V1_ShellRenderEdit, effect: Centraid_Core_V1_ShellEffect, instance: UInt64) {
        let job = edit.jobID
        if edit.cancel {
            renders.removeValue(forKey: job)?.task.cancel()
            answer(effect, instance: instance, failed: EffectReason.cancelled)
            return
        }
        let progress: @Sendable (UInt32) -> Void = { [weak self] permille in
            Task { @MainActor in self?.rendering(edit, permille: permille, instance: instance) }
        }
        let task = Task { [weak self] in
            let grace = edit.hasCut ? ForegroundGrace(name: "org.centraid.film") : nil
            if edit.hasCut { StayAwake.hold(job) }
            defer {
                grace?.end()
                StayAwake.release(job)
                self?.renders[job] = nil
            }
            let made = await PhotoEditRenderer.render(edit, progress: progress)
            switch made {
            case .failure(.cancelled):
                self?.answer(effect, instance: instance, failed: EffectReason.cancelled)
            case .failure(.because(let reason)):
                self?.answer(effect, instance: instance, failed: reason)
            case .success(let item):
                guard let staged = await self?.stagePickedItems([item]), !Task.isCancelled else {
                    self?.answer(effect, instance: instance, failed: Task.isCancelled ? EffectReason.cancelled : EffectReason.failed)
                    return
                }
                self?.answer(effect, instance: instance, picked: .with { $0.items = staged })
            }
        }
        renders[job] = Render(instance: instance, task: task)
    }

    private func rendering(_ edit: Centraid_Core_V1_ShellRenderEdit, permille: UInt32, instance: UInt64) {
        guard !edit.progressSelectorID.isEmpty, renders[edit.jobID] != nil else { return }
        sendCanvas(instance: instance, event: .with {
            $0.selectorID = edit.progressSelectorID
            $0.photoRendering.jobID = edit.jobID
            $0.photoRendering.donePermille = permille
        })
    }

    /// What the phone says of itself, for Chat's model plan; sent at launch and on every change.
    func reportDeviceFacts(_ facts: Centraid_Core_V1_AssistFacts) async -> Bool {
        var report = Centraid_Core_V1_RoomDeviceFacts()
        report.facts = facts
        report.reduceMotion = UIAccessibility.isReduceMotionEnabled
        report.modelsDir = ChatModelStore.directory.path
        report.cacheDir = ChatModelStore.cacheDirectory.path
        var roomReq = Centraid_Core_V1_RoomRequest()
        roomReq.kind = .facts(report)
        editTail = nil
        let previous = sendChain
        let sent = Task { [weak self] () -> Bool in
            await previous?.value
            return await self?.sendRoomRequest(roomReq, quiet: true) ?? false
        }
        sendChain = Task { _ = await sent.value }
        return await sent.value
    }

    private var lastProgress: [String: (permille: UInt64, waiting: Bool)] = [:]

    /// How far a model transfer has come, at most once per tenth of a percent.
    func reportDownloadProgress(fileName: String, done: UInt64, total: UInt64, waiting: Bool) {
        let permille = total == 0 ? 0 : min(1000, done * 1000 / total)
        if let last = lastProgress[fileName], last.permille == permille, last.waiting == waiting { return }
        lastProgress[fileName] = (permille, waiting)
        var progress = Centraid_Core_V1_RoomDownloadProgress()
        progress.fileName = fileName
        progress.doneBytes = done
        progress.totalBytes = total
        progress.waitingForWifi = waiting
        var roomReq = Centraid_Core_V1_RoomRequest()
        roomReq.kind = .progress(progress)
        enqueue(roomReq, quiet: true)
    }

    func stagePickedItems(_ items: [Centraid_Core_V1_ShellPickedItem]) async -> [Centraid_Core_V1_ShellPickedItem]? {
        guard !items.isEmpty else { return nil }
        defer {
            for item in items where !item.path.isEmpty {
                let url = URL(fileURLWithPath: item.path).standardizedFileURL
                guard Self.isTemporaryPickedFile(url) else { continue }
                try? FileManager.default.removeItem(at: url)
            }
        }
        var staged: [Centraid_Core_V1_ShellPickedItem] = []
        staged.reserveCapacity(items.count)
        for var item in items {
            guard !item.path.isEmpty,
                  case .staged(let handle) = await StageDoor.stage(core, file: item.path, mediaType: item.mediaType) else { return nil }
            item.stageHandle = handle
            item.size = handle.byteSize
            staged.append(item)
        }
        return staged
    }

    nonisolated static func isTemporaryPickedFile(_ url: URL, fileManager: FileManager = .default) -> Bool {
        let root = fileManager.temporaryDirectory.standardizedFileURL
        let path = url.standardizedFileURL.path
        for directory in ["room-picks", "room-scans"] {
            let ownedRoot = root.appendingPathComponent(directory, isDirectory: true).standardizedFileURL.path
            if path.hasPrefix(ownedRoot + "/") { return true }
        }
        return false
    }

    static func cleanupTemporaryPickedFiles(fileManager: FileManager = .default) {
        for directory in ["room-picks", "room-scans"] {
            let url = fileManager.temporaryDirectory.appendingPathComponent(directory, isDirectory: true)
            try? fileManager.removeItem(at: url)
        }
    }

    private func answer(
        _ effect: Centraid_Core_V1_ShellEffect,
        instance: UInt64,
        done: Bool = false,
        failed reason: String? = nil,
        owner: Centraid_Core_V1_ShellOwner? = nil,
        grant: Centraid_Core_V1_ShellGrant? = nil
    ) {
        guard answeredEffectIDs.insert(effect.effectID).inserted else { return }
        var result = Centraid_Core_V1_ShellEffectResult()
        result.effectID = effect.effectID
        if done {
            result.outcome = .done(Centraid_Core_V1_ShellDone())
        } else if let reason {
            var failed = Centraid_Core_V1_ShellFailed()
            failed.grant = Self.followGrant(reason)
            failed.reason = reason
            failed.cancelled = reason == EffectReason.cancelled
            result.outcome = .failed(failed)
        } else if let owner {
            result.outcome = .owner(owner)
        } else if let grant {
            result.outcome = .grant(grant)
        } else {
            var failed = Centraid_Core_V1_ShellFailed()
            failed.reason = EffectReason.failed
            result.outcome = .failed(failed)
        }
        send(instance: instance, event: .effectResult(result))
    }

    private func answer(
        _ effect: Centraid_Core_V1_ShellEffect,
        instance: UInt64,
        outcome: Centraid_Core_V1_EffectResult.OneOf_Outcome
    ) {
        guard answeredEffectIDs.insert(effect.effectID).inserted else { return }
        var result = Centraid_Core_V1_ShellEffectResult()
        result.effectID = effect.effectID
        switch outcome {
        case .done:
            result.outcome = .done(Centraid_Core_V1_ShellDone())
        case .failed(let failed):
            var roomFailure = Centraid_Core_V1_ShellFailed()
            roomFailure.grant = Self.followGrant(failed)
            roomFailure.reason = failed.reason
            roomFailure.cancelled = failed.cancelled || failed.reason == EffectReason.cancelled
            result.outcome = .failed(roomFailure)
        default:
            var failure = Centraid_Core_V1_ShellFailed()
            failure.grant = .unavailable
            failure.reason = EffectReason.unsupported
            result.outcome = .failed(failure)
        }
        send(instance: instance, event: .effectResult(result))
    }

    private func answer(
        _ effect: Centraid_Core_V1_ShellEffect,
        instance: UInt64,
        outcome: Centraid_Core_V1_ShellEffectResult.OneOf_Outcome,
        quiet: Bool = false
    ) {
        guard answeredEffectIDs.insert(effect.effectID).inserted else { return }
        var result = Centraid_Core_V1_ShellEffectResult()
        result.effectID = effect.effectID
        result.outcome = outcome
        enqueue(Self.roomSend(instance: instance, event: .effectResult(result)), instance: instance, quiet: quiet)
    }

    private func donePicking() {
        let answered = sendChain
        Task { [weak self] in
            await answered?.value
            self?.picking = nil
        }
    }

    private static func followGrant(_ reason: String) -> Centraid_Core_V1_FollowGrant {
        switch reason {
        case EffectReason.denied: return .refused
        case EffectReason.cancelled: return .cancelled
        case EffectReason.unavailable, EffectReason.unsupported: return .unavailable
        default: return .unspecified
        }
    }

    private static func followGrant(_ failure: Centraid_Core_V1_EffectFailed) -> Centraid_Core_V1_FollowGrant {
        if failure.cancelled { return .cancelled }
        if failure.denied { return .refused }
        if failure.restricted { return .restricted }
        if failure.limited { return .limited }
        return followGrant(failure.reason)
    }

    private func answer(
        _ effect: Centraid_Core_V1_ShellEffect,
        instance: UInt64,
        picked: Centraid_Core_V1_ShellPicked
    ) {
        guard answeredEffectIDs.insert(effect.effectID).inserted else { return }
        var result = Centraid_Core_V1_ShellEffectResult()
        result.effectID = effect.effectID
        result.outcome = .picked(picked)
        send(instance: instance, event: .effectResult(result))
    }

    #if os(iOS)
    private struct HealthTotalSpec {
        let code: String
        let identifier: HKQuantityTypeIdentifier
        let unit: HKUnit
        let option: HKStatisticsOptions
    }

    private struct HealthReadingSpec {
        let code: String
        let identifier: HKQuantityTypeIdentifier
        let unit: HKUnit
    }

    private static let healthTotalSpecs: [HealthTotalSpec] = [
        HealthTotalSpec(code: "steps", identifier: .stepCount, unit: .count(), option: .cumulativeSum),
        HealthTotalSpec(code: "active_energy_kcal", identifier: .activeEnergyBurned, unit: .kilocalorie(), option: .cumulativeSum),
        HealthTotalSpec(code: "exercise_min", identifier: .appleExerciseTime, unit: .minute(), option: .cumulativeSum),
        HealthTotalSpec(code: "resting_hr_bpm", identifier: .restingHeartRate, unit: HKUnit.count().unitDivided(by: .minute()), option: .discreteAverage),
    ]

    private static var healthReadingSpecs: [HealthReadingSpec] {
        let glucose = HKUnit.moleUnit(with: .milli, molarMass: HKUnitMolarMassBloodGlucose).unitDivided(by: .liter())
        return [
            HealthReadingSpec(code: "weight_kg", identifier: .bodyMass, unit: .gramUnit(with: .kilo)),
            HealthReadingSpec(code: "glucose_mmol", identifier: .bloodGlucose, unit: glucose),
            HealthReadingSpec(code: "body_temp_c", identifier: .bodyTemperature, unit: .degreeCelsius()),
        ]
    }

    private static func healthSnapshot(
        pending: PendingStoreRead,
        askPermission: Bool,
        chosen: [String],
        cursor: String,
        workoutsSinceMs: Int64,
        daysBack: Int
    ) async -> (grant: Centraid_Core_V1_FollowGrant, inputJSON: String) {
        guard HKHealthStore.isHealthDataAvailable() else { return (.unavailable, "") }
        let health = HKHealthStore()
        let workoutType = HKObjectType.workoutType()
        let allowed = Set(chosen)

        let selectedTotals = healthTotalSpecs.filter { allowed.contains($0.code) }
        let selectedReadings = healthReadingSpecs.filter { allowed.contains($0.code) }
        let includeSleep = allowed.contains("sleep_min")
        let includeBP = allowed.contains("blood_pressure")

        var readTypes = Set<HKObjectType>([workoutType])
        for spec in selectedTotals {
            if let type = HKObjectType.quantityType(forIdentifier: spec.identifier) { readTypes.insert(type) }
        }
        for spec in selectedReadings {
            if let type = HKObjectType.quantityType(forIdentifier: spec.identifier) { readTypes.insert(type) }
        }
        if includeSleep, let sleep = HKObjectType.categoryType(forIdentifier: .sleepAnalysis) {
            readTypes.insert(sleep)
        }
        if includeBP {
            if let sys = HKObjectType.quantityType(forIdentifier: .bloodPressureSystolic) { readTypes.insert(sys) }
            if let dia = HKObjectType.quantityType(forIdentifier: .bloodPressureDiastolic) { readTypes.insert(dia) }
        }
        if allowed.contains("workouts"), let hr = HKObjectType.quantityType(forIdentifier: .heartRate) {
            readTypes.insert(hr)
        }
        if askPermission {
            let authorized: Bool = await withCheckedContinuation { continuation in
                health.requestAuthorization(toShare: [], read: readTypes) { success, error in
                    continuation.resume(returning: success && error == nil)
                }
            }
            guard await pending.check() else { return (.cancelled, "") }
            guard authorized else { return (.unavailable, "") }
        }

        let previousAnchor: HKQueryAnchor?
        if let data = Data(base64Encoded: cursor), !cursor.isEmpty {
            previousAnchor = try? NSKeyedUnarchiver.unarchivedObject(ofClass: HKQueryAnchor.self, from: data)
        } else {
            previousAnchor = nil
        }
        let start = workoutsSinceMs > 0
            ? Date(timeIntervalSince1970: TimeInterval(workoutsSinceMs) / 1000)
            : Calendar.current.date(byAdding: .day, value: -90, to: Date()) ?? .distantPast
        let predicate = HKQuery.predicateForSamples(withStart: start, end: nil, options: .strictStartDate)
        let delta = await withCheckedContinuation { continuation in
            let query = HKAnchoredObjectQuery(
                type: workoutType,
                predicate: predicate,
                anchor: previousAnchor,
                limit: HKObjectQueryNoLimit
            ) { _, samples, deleted, newAnchor, error in
                continuation.resume(returning: (samples, deleted, newAnchor, error))
            }
            health.execute(query)
        }
        if delta.3 != nil { return (.unavailable, "") }
        guard let newAnchor = delta.2,
              let anchorData = try? NSKeyedArchiver.archivedData(withRootObject: newAnchor, requiringSecureCoding: true)
        else { return (.unavailable, "") }

        let iso = ISO8601DateFormatter()
        iso.timeZone = TimeZone(secondsFromGMT: 0)
        let hrType = HKObjectType.quantityType(forIdentifier: .heartRate)
        let energyType = HKObjectType.quantityType(forIdentifier: .activeEnergyBurned)
        let bpmUnit = HKUnit.count().unitDivided(by: .minute())

        let workouts: [[String: Any]] = (delta.0 as? [HKWorkout] ?? []).map { workout in
            var fields: [String: Any] = [
                "kind": Self.workoutKind(workout.workoutActivityType),
                "starts": iso.string(from: workout.startDate),
                "ends": iso.string(from: workout.endDate),
                "recorded_by": workout.sourceRevision.source.name,
            ]
            if let offset = Self.healthOffsetMinutes(metadata: workout.metadata, date: workout.startDate) {
                fields["offset_min"] = offset
            }
            let movingSeconds = Int(workout.duration.rounded())
            if movingSeconds > 0 { fields["moving_s"] = movingSeconds }
            if let distance = workout.totalDistance {
                let meters = distance.doubleValue(for: .meter())
                if meters.isFinite, meters >= 0 { fields["distance_m"] = meters }
            }
            if let energyType,
               let energy = workout.statistics(for: energyType)?.sumQuantity() {
                let kcal = energy.doubleValue(for: .kilocalorie())
                if kcal.isFinite, kcal >= 0 { fields["energy_kcal"] = kcal }
            }
            if let hrType,
               let avgHR = workout.statistics(for: hrType)?.averageQuantity() {
                let bpm = Int(avgHR.doubleValue(for: bpmUnit).rounded())
                if bpm > 0 { fields["heart_bpm"] = bpm }
            }
            if let climbed = (workout.metadata?[HKMetadataKeyElevationAscended] as? HKQuantity)?.doubleValue(for: .meter()),
               climbed.isFinite, climbed >= 0 {
                fields["climb_m"] = climbed
            }
            return ["external_id": workout.uuid.uuidString, "fields": fields]
        }
        let gone = (delta.1 ?? []).map { $0.uuid.uuidString }
        let origin = ["ref": "healthkit", "label": KitWords.HEALTH_LABEL, "cursor": anchorData.base64EncodedString()]
        let workoutSnapshot: [String: Any] = [
            "origin": origin, "records": workouts,
            "complete": false, "gone": gone,
        ]
        guard let healthData = await healthReadings(
            health,
            totals: selectedTotals,
            readings: selectedReadings,
            includeSleep: includeSleep,
            includeBloodPressure: includeBP,
            daysBack: max(daysBack, 1)
        ) else {
            return (.unavailable, "")
        }
        let readings = healthData.readings
        let totals: [String: Any] = [
            "origin": ["system": "health", "ref": "healthkit", "cursor": anchorData.base64EncodedString()],
            "days": healthData.days,
        ]
        guard let json = healthInputJSON(
            workouts: workoutSnapshot,
            readings: ["origin": ["ref": "healthkit-readings", "label": KitWords.HEALTH_LABEL], "records": readings, "complete": false],
            totals: totals
        ) else { return (.unavailable, "") }
        // HealthKit intentionally does not disclose per-type read permission. An incomplete pass
        // merges observed rows without claiming that an empty query means the member refused access.
        return (.limited, json)
    }

    static func healthInputJSON(workouts: [String: Any], readings: [String: Any], totals: [String: Any] = [:]) -> String? {
        guard let data = try? JSONSerialization.data(withJSONObject: ["workouts": workouts, "readings": readings, "totals": totals], options: [.sortedKeys]) else { return nil }
        return String(data: data, encoding: .utf8)
    }

    nonisolated static func healthOffsetMinutes(metadata: [String: Any]?, date: Date) -> Int? {
        let zone: TimeZone
        if let identifier = metadata?[HKMetadataKeyTimeZone] as? String,
           let parsed = TimeZone(identifier: identifier) {
            zone = parsed
        } else {
            zone = TimeZone.current
        }
        let minutes = zone.secondsFromGMT(for: date) / 60
        return (-1080...1080).contains(minutes) ? minutes : nil
    }

    private static func healthReadings(
        _ health: HKHealthStore,
        totals: [HealthTotalSpec],
        readings: [HealthReadingSpec],
        includeSleep: Bool,
        includeBloodPressure: Bool,
        daysBack: Int
    ) async -> (days: [[String: Any]], readings: [[String: Any]])? {
        var days: [[String: Any]] = []
        var records: [[String: Any]] = []
        let calendar = Calendar.autoupdatingCurrent
        let today = calendar.startOfDay(for: Date())
        let start = calendar.date(byAdding: .day, value: -daysBack, to: today) ?? today
        var interval = DateComponents()
        interval.day = 1
        let anchor = calendar.startOfDay(for: Date(timeIntervalSince1970: 0))
        let dateFormatter = DateFormatter()
        dateFormatter.calendar = calendar
        dateFormatter.locale = Locale(identifier: "en_US_POSIX")
        dateFormatter.timeZone = calendar.timeZone
        dateFormatter.dateFormat = "yyyy-MM-dd"
        let iso = ISO8601DateFormatter()
        iso.timeZone = TimeZone(secondsFromGMT: 0)
        let predicate = HKQuery.predicateForSamples(withStart: start, end: nil, options: .strictStartDate)

        for spec in totals {
            guard let type = HKObjectType.quantityType(forIdentifier: spec.identifier) else { continue }
            let values: [HKStatistics]? = await withCheckedContinuation { continuation in
                let query = HKStatisticsCollectionQuery(
                    quantityType: type,
                    quantitySamplePredicate: predicate,
                    options: spec.option,
                    anchorDate: anchor,
                    intervalComponents: interval
                )
                query.initialResultsHandler = { _, collection, error in
                    continuation.resume(returning: error == nil ? collection.map { Array($0.statistics()) } : nil)
                }
                health.execute(query)
            }
            guard let values else { return nil }
            for statistic in values {
                let quantity: HKQuantity?
                switch spec.option {
                case .cumulativeSum: quantity = statistic.sumQuantity()
                default: quantity = statistic.averageQuantity()
                }
                guard let quantity else { continue }
                let val = quantity.doubleValue(for: spec.unit)
                guard val.isFinite, val >= 0 else { continue }
                days.append(["day": dateFormatter.string(from: statistic.startDate), "metric": spec.code, "value": val])
            }
        }

        if includeSleep, let sleepType = HKObjectType.categoryType(forIdentifier: .sleepAnalysis) {
            let samples: [HKCategorySample]? = await withCheckedContinuation { continuation in
                let query = HKSampleQuery(sampleType: sleepType, predicate: predicate, limit: HKObjectQueryNoLimit, sortDescriptors: nil) { _, samples, error in
                    continuation.resume(returning: error == nil ? samples as? [HKCategorySample] : nil)
                }
                health.execute(query)
            }
            guard let samples else { return nil }
            var asleep: [String: TimeInterval] = [:]
            let asleepValues: Set<Int> = [
                HKCategoryValueSleepAnalysis.asleepUnspecified.rawValue,
                HKCategoryValueSleepAnalysis.asleepCore.rawValue,
                HKCategoryValueSleepAnalysis.asleepDeep.rawValue,
                HKCategoryValueSleepAnalysis.asleepREM.rawValue,
            ]
            for sample in samples where asleepValues.contains(sample.value) {
                let seconds = sample.endDate.timeIntervalSince(sample.startDate)
                guard seconds > 0 else { continue }
                asleep[dateFormatter.string(from: sample.endDate), default: 0] += seconds
            }
            for (day, seconds) in asleep {
                days.append(["day": day, "metric": "sleep_min", "value": seconds / 60])
            }
        }

        for spec in readings {
            guard let type = HKObjectType.quantityType(forIdentifier: spec.identifier) else { continue }
            let samples: [HKQuantitySample]? = await withCheckedContinuation { continuation in
                let query = HKSampleQuery(sampleType: type, predicate: predicate, limit: HKObjectQueryNoLimit, sortDescriptors: nil) { _, samples, error in
                    continuation.resume(returning: error == nil ? samples as? [HKQuantitySample] : nil)
                }
                health.execute(query)
            }
            guard let samples else { return nil }
            for sample in samples {
                let val = sample.quantity.doubleValue(for: spec.unit)
                guard val.isFinite else { continue }
                var fields: [String: Any] = [
                    "metric": spec.code,
                    "at": iso.string(from: sample.startDate),
                    "value": val,
                ]
                if let offset = Self.healthOffsetMinutes(metadata: sample.metadata, date: sample.startDate) {
                    fields["offset_min"] = offset
                }
                records.append(["external_id": sample.uuid.uuidString, "fields": fields])
            }
        }

        if includeBloodPressure,
           let bpType = HKObjectType.correlationType(forIdentifier: .bloodPressure),
           let sysType = HKObjectType.quantityType(forIdentifier: .bloodPressureSystolic),
           let diaType = HKObjectType.quantityType(forIdentifier: .bloodPressureDiastolic) {
            let correlations: [HKCorrelation]? = await withCheckedContinuation { continuation in
                let query = HKSampleQuery(sampleType: bpType, predicate: predicate, limit: HKObjectQueryNoLimit, sortDescriptors: nil) { _, samples, error in
                    continuation.resume(returning: error == nil ? samples as? [HKCorrelation] : nil)
                }
                health.execute(query)
            }
            guard let correlations else { return nil }
            for correlation in correlations {
                guard let sys = (correlation.objects(for: sysType).first as? HKQuantitySample)?.quantity.doubleValue(for: .millimeterOfMercury()),
                      let dia = (correlation.objects(for: diaType).first as? HKQuantitySample)?.quantity.doubleValue(for: .millimeterOfMercury()),
                      sys.isFinite, dia.isFinite else { continue }
                var fields: [String: Any] = [
                    "metric": "blood_pressure",
                    "at": iso.string(from: correlation.startDate),
                    "value": sys,
                    "value2": dia,
                ]
                if let offset = Self.healthOffsetMinutes(metadata: correlation.metadata, date: correlation.startDate) {
                    fields["offset_min"] = offset
                }
                records.append(["external_id": correlation.uuid.uuidString, "fields": fields])
            }
        }

        if days.count > 4000 {
            days.sort {
                let d0 = $0["day"] as? String ?? ""
                let d1 = $1["day"] as? String ?? ""
                if d0 != d1 { return d0 > d1 }
                return ($0["metric"] as? String ?? "") < ($1["metric"] as? String ?? "")
            }
            days = Array(days.prefix(4000))
        }
        return (days, records)
    }

    nonisolated static func workoutKind(_ type: HKWorkoutActivityType) -> String {
        switch type {
        case .running: return "run"
        case .walking: return "walk"
        case .cycling: return "cycle"
        case .traditionalStrengthTraining, .functionalStrengthTraining: return "strength"
        case .swimming: return "swim"
        case .hiking: return "hike"
        case .yoga: return "yoga"
        case .other: return "other"
        case .americanFootball: return "American football"
        case .archery: return "Archery"
        case .australianFootball: return "Australian football"
        case .badminton: return "Badminton"
        case .baseball: return "Baseball"
        case .basketball: return "Basketball"
        case .bowling: return "Bowling"
        case .boxing: return "Boxing"
        case .climbing: return "Climbing"
        case .cricket: return "Cricket"
        case .crossTraining: return "Cross training"
        case .curling: return "Curling"
        case .dance, .danceInspiredTraining, .cardioDance, .socialDance: return "Dance"
        case .elliptical: return "Elliptical"
        case .equestrianSports: return "Equestrian"
        case .fencing: return "Fencing"
        case .fishing: return "Fishing"
        case .golf: return "Golf"
        case .gymnastics: return "Gymnastics"
        case .handball: return "Handball"
        case .hockey: return "Hockey"
        case .hunting: return "Hunting"
        case .lacrosse: return "Lacrosse"
        case .martialArts: return "Martial arts"
        case .mindAndBody: return "Mind and body"
        case .mixedMetabolicCardioTraining, .mixedCardio: return "Mixed cardio"
        case .paddleSports: return "Paddle sports"
        case .play: return "Play"
        case .preparationAndRecovery: return "Recovery"
        case .racquetball: return "Racquetball"
        case .rowing: return "Rowing"
        case .rugby: return "Rugby"
        case .sailing: return "Sailing"
        case .skatingSports: return "Skating"
        case .snowSports, .crossCountrySkiing, .downhillSkiing: return "Skiing"
        case .soccer: return "Soccer"
        case .softball: return "Softball"
        case .squash: return "Squash"
        case .stairClimbing, .stairs, .stepTraining: return "Stair climbing"
        case .surfingSports: return "Surfing"
        case .tableTennis: return "Table tennis"
        case .tennis: return "Tennis"
        case .trackAndField: return "Track and field"
        case .volleyball: return "Volleyball"
        case .waterFitness: return "Water fitness"
        case .waterPolo: return "Water polo"
        case .waterSports: return "Water sports"
        case .wrestling: return "Wrestling"
        case .barre: return "Barre"
        case .coreTraining: return "Core training"
        case .flexibility: return "Flexibility"
        case .highIntensityIntervalTraining: return "HIIT"
        case .jumpRope: return "Jump rope"
        case .kickboxing: return "Kickboxing"
        case .pilates: return "Pilates"
        case .snowboarding: return "Snowboarding"
        case .wheelchairWalkPace: return "Wheelchair walk"
        case .wheelchairRunPace: return "Wheelchair run"
        case .taiChi: return "Tai chi"
        case .handCycling: return "Hand cycling"
        case .discSports: return "Disc sports"
        case .fitnessGaming: return "Fitness gaming"
        case .pickleball: return "Pickleball"
        case .cooldown: return "Cooldown"
        case .swimBikeRun: return "Triathlon"
        case .transition: return "Transition"
        case .underwaterDiving: return "Underwater diving"
        @unknown default: return "other"
        }
    }

    private static func followGrant(_ status: PHAuthorizationStatus) -> Centraid_Core_V1_FollowGrant {
        switch status {
        case .authorized: return .granted
        case .limited: return .limited
        case .denied: return .refused
        case .restricted: return .restricted
        case .notDetermined: return .unspecified
        @unknown default: return .unspecified
        }
    }

    private static func followGrant(_ status: AVAuthorizationStatus) -> Centraid_Core_V1_FollowGrant {
        switch status {
        case .authorized: return .granted
        case .denied: return .refused
        case .restricted: return .restricted
        case .notDetermined: return .unspecified
        @unknown default: return .unspecified
        }
    }

    static func followGrant(_ status: CNAuthorizationStatus) -> Centraid_Core_V1_FollowGrant {
        if #available(iOS 18.0, *), status == .limited { return .limited }
        switch status {
        case .authorized: return .granted
        case .limited:
            if #available(iOS 18.0, *) { return .limited }
            return .unspecified
        case .denied: return .refused
        case .restricted: return .restricted
        case .notDetermined: return .unspecified
        @unknown default: return .unspecified
        }
    }

    private static func followGrant(_ status: EKAuthorizationStatus) -> Centraid_Core_V1_FollowGrant {
        switch status {
        case .fullAccess, .authorized: return .granted
        case .denied: return .refused
        case .restricted: return .restricted
        case .writeOnly: return .restricted
        case .notDetermined: return .unspecified
        @unknown default: return .unspecified
        }
    }

    private static func followGrant(_ status: UNAuthorizationStatus) -> Centraid_Core_V1_FollowGrant {
        switch status {
        case .authorized, .provisional, .ephemeral: return .granted
        case .denied: return .refused
        case .notDetermined: return .unspecified
        @unknown default: return .unspecified
        }
    }

    private static func deletePhonePhotos(
        _ items: [Centraid_Core_V1_ShellPhotoDeleteItem],
        core: any ScreenCore
    ) async -> Centraid_Core_V1_ShellEffectResult.OneOf_Outcome {
        let status = PHPhotoLibrary.authorizationStatus(for: .readWrite)
        guard status == .authorized || status == .limited else {
            return photoDeleteFailure(EffectReason.denied)
        }
        guard let byRef = uniquePhotoDeleteItems(items) else {
            return photoDeleteFailure(EffectReason.unreadable)
        }

        var verified: [String: LibraryHashOutcome] = [:]
        var alreadyAbsentRefs = Set<String>()
        for item in byRef.values {
            let witness = await PhoneLibrary.hashOnly(ref: item.osRef, core: core)
            if witness.outcome == .gone {
                let currentAuthorization = PHPhotoLibrary.authorizationStatus(for: .readWrite)
                guard photoDeleteCanProveAbsence(currentAuthorization) else {
                    let denied = currentAuthorization == .denied || currentAuthorization == .notDetermined
                    return photoDeleteFailure(denied ? EffectReason.denied : EffectReason.unreadable)
                }
                alreadyAbsentRefs.insert(item.osRef)
                continue
            }
            guard witness.outcome == .ready,
                  photoDeleteWitnessMatches(item, hash: witness.contentHash, byteSize: witness.byteSize)
            else {
                let reason = witness.outcome == .cancelled ? EffectReason.cancelled : EffectReason.unreadable
                return photoDeleteFailure(reason, cancelled: reason == EffectReason.cancelled)
            }
            let identifier = witness.assetIdentifier
            if let previous = verified[identifier], previous.modifiedMillis != witness.modifiedMillis {
                return photoDeleteFailure(EffectReason.unreadable)
            }
            verified[identifier] = witness
        }

        // Refetch every asset after hashing. The modification witness closes the window where a
        // member edits or replaces the library resource while the streamed hash is in progress.
        let identifiers = Array(verified.keys).sorted()
        if !identifiers.isEmpty {
            let currentAuthorization = PHPhotoLibrary.authorizationStatus(for: .readWrite)
            guard currentAuthorization == .authorized else {
                let denied = currentAuthorization == .denied || currentAuthorization == .notDetermined
                return photoDeleteFailure(denied ? EffectReason.denied : EffectReason.unreadable)
            }
            let current = PHAsset.fetchAssets(withLocalIdentifiers: identifiers, options: nil)
            guard current.count == identifiers.count else {
                return photoDeleteFailure(EffectReason.unreadable)
            }
            var currentByID: [String: PHAsset] = [:]
            current.enumerateObjects { asset, _, _ in currentByID[asset.localIdentifier] = asset }
            for (identifier, witness) in verified {
                guard let asset = currentByID[identifier],
                      PhoneLibrary.modifiedMillis(of: asset) == witness.modifiedMillis,
                      PhoneLibrary.deletionResourcesMatch(asset, requested: Set(byRef.keys.filter {
                          $0.split(separator: "#", maxSplits: 1).first.map(String.init) == identifier
                      }))
                else {
                    return photoDeleteFailure(EffectReason.unreadable)
                }
            }

            do {
                try await PhoneLibrary.delete(identifiers)
            } catch {
                let nsError = error as NSError
                let reason = nsError.domain == PHPhotosErrorDomain
                    && nsError.code == PHPhotosError.userCancelled.rawValue
                    ? EffectReason.cancelled
                    : EffectReason.ofWrite(error, otherwise: EffectReason.failed)
                return photoDeleteFailure(reason, cancelled: reason == EffectReason.cancelled)
            }

            // A generic OS success is not the acknowledgement. Return only refs whose exact asset
            // is now absent; Core releases only those acknowledged library copies.
            let remaining = PHAsset.fetchAssets(withLocalIdentifiers: identifiers, options: nil)
            var remainingIDs = Set<String>()
            remaining.enumerateObjects { asset, _, _ in remainingIDs.insert(asset.localIdentifier) }
            alreadyAbsentRefs.formUnion(Set(identifiers).subtracting(remainingIDs).flatMap { identifier in
                byRef.keys.filter { LibraryRefs.identifier(of: $0) == identifier }
            })
        }
        // With full library authorization, a ref PhotoKit could not resolve before staging is
        // already absent. Limited-library scope cannot distinguish deletion from lost visibility.
        let finalAuthorization = PHPhotoLibrary.authorizationStatus(for: .readWrite)
        guard photoDeleteCanProveAbsence(finalAuthorization) else {
            let denied = finalAuthorization == .denied || finalAuthorization == .notDetermined
            return photoDeleteFailure(denied ? EffectReason.denied : EffectReason.unreadable)
        }
        let deletedIDs = Set(alreadyAbsentRefs.map(LibraryRefs.identifier(of:)))
        let absentRefs = photoDeleteAcknowledgedRefs(
            items,
            deletedAssetIdentifiers: deletedIDs,
            authorization: finalAuthorization
        )
        guard !absentRefs.isEmpty else {
            return photoDeleteFailure(EffectReason.unreadable)
        }
        var deleted = Centraid_Core_V1_ShellPhotoDeleted()
        deleted.osRefs = Array(absentRefs).sorted()
        return .photoDeleted(deleted)
    }

    private static func photoDeleteFailure(
        _ reason: String,
        cancelled: Bool = false
    ) -> Centraid_Core_V1_ShellEffectResult.OneOf_Outcome {
        var failed = Centraid_Core_V1_ShellFailed()
        failed.grant = Self.followGrant(reason)
        failed.reason = reason
        failed.cancelled = cancelled
        return .failed(failed)
    }

    static func uniquePhotoDeleteItems(
        _ items: [Centraid_Core_V1_ShellPhotoDeleteItem]
    ) -> [String: Centraid_Core_V1_ShellPhotoDeleteItem]? {
        guard !items.isEmpty else { return nil }
        var byRef: [String: Centraid_Core_V1_ShellPhotoDeleteItem] = [:]
        for item in items {
            guard LibraryRefs.isKnown(item.osRef), item.contentHash.count == 32, item.byteSize > 0 else {
                return nil
            }
            if let prior = byRef[item.osRef] {
                guard prior.contentHash == item.contentHash, prior.byteSize == item.byteSize else {
                    return nil
                }
            } else {
                byRef[item.osRef] = item
            }
        }
        return byRef
    }

    static func photoDeleteWitnessMatches(
        _ item: Centraid_Core_V1_ShellPhotoDeleteItem,
        hash: String,
        byteSize: UInt64
    ) -> Bool {
        item.contentHash.count == 32
            && StageDoor.raw(hash) == item.contentHash
            && byteSize == item.byteSize
    }

    static func photoDeleteAcknowledgedRefs(
        _ items: [Centraid_Core_V1_ShellPhotoDeleteItem],
        deletedAssetIdentifiers: Set<String>,
        authorization: PHAuthorizationStatus
    ) -> [String] {
        guard photoDeleteCanProveAbsence(authorization) else { return [] }
        return Array(Set(items.compactMap { item in
            deletedAssetIdentifiers.contains(LibraryRefs.identifier(of: item.osRef)) ? item.osRef : nil
        })).sorted()
    }

    static func photoDeleteCanProveAbsence(_ authorization: PHAuthorizationStatus) -> Bool {
        authorization == .authorized
    }
    #endif

    /// Rooms the core has closed. A change line that was already on its way for one must not put it
    /// back on the stack, where the core no longer answers it.
    let places = PagePlaces()
    private var closedInstances: Set<UInt64> = [] {
        didSet {
            let closed = closedInstances.subtracting(oldValue)
            places.forget(closed)
            for render in renders.values where closed.contains(render.instance) { render.task.cancel() }
        }
    }

    func apply(_ shown: Centraid_Core_V1_RoomShown) {
        #if DEBUG
        defer { resumeStateWaiters() }
        #endif
        guard !shown.room.secure || shown.secureEpoch >= secureEpochFloor else { return }
        if shown.room.secure,
           let floor = secureRevisionFloorByInstance[shown.instance],
           shown.revision <= floor { return }
        if shown.transition == .reload, closedInstances.contains(shown.instance) { return }
        if shown.revision > 0 {
            guard shown.revision > (roomRevisionByInstance[shown.instance] ?? 0) else { return }
            roomRevisionByInstance[shown.instance] = shown.revision
        }
        secureEpochFloor = max(secureEpochFloor, shown.secureEpoch)
        let tab = shown.tab.isEmpty ? activeTab : shown.tab
        if tab == RustScreens.chatTab, chatRoomsShown.insert(shown.instance).inserted { onChatRoomShown?() }
        let maskInactiveReload = shown.room.secure
            && shown.transition == .reload
            && !isVisiblePresentation(shown, tab: tab)
            && !(sheet != nil && isUnderSheet(shown.instance, tab: tab))
        lastTransition = shown.transition

        if shown.transition == .reload {
            if let held = displayedRoom(shown.instance, tab: tab), shown.room.kind == .sheet,
               held.room.kind != .sheet || overlays[shown.instance] != nil {
                overlays[shown.instance] = shown
                return
            }
            overlays[shown.instance] = nil
        } else {
            overlays.removeAll()
        }

        if shown.transition != .reload {
            cancelOwnerCheck()
            if tab != activeTab { maskSecureRooms(in: activeTab) }
            switch shown.transition {
            case .push:
                maskCoveredSecureRooms(in: tab, by: shown)
                if sheet?.room.secure == true, sheet?.instance != shown.instance { maskSecurePresentation(&sheet) }
                if stage?.room.secure == true, stage?.instance != shown.instance { maskSecurePresentation(&stage) }
            case .pop:
                maskCoveredSecureRooms(in: tab, by: shown)
                if sheet?.room.secure == true, sheet?.instance != shown.instance { maskSecurePresentation(&sheet) }
                if stage?.room.secure == true, stage?.instance != shown.instance { maskSecurePresentation(&stage) }
            case .replace, .unspecified, .UNRECOGNIZED:
                maskSecureRooms(in: tab)
                if sheet?.room.secure == true { maskSecurePresentation(&sheet) }
                if stage?.room.secure == true { maskSecurePresentation(&stage) }
            case .reload:
                break
            }
        }

        switch shown.transition {
        case .reload:
            var value = shown
            if maskInactiveReload {
                recordSecureRevisionFloor(for: shown)
                value = Self.maskSecureRoom(shown)
            }
            if sheet?.instance == shown.instance {
                sheet = value
            } else if stage?.instance == shown.instance {
                stage = value
            } else if drawer?.instance == shown.instance {
                drawer = value
            } else if var stack = stacks[tab], let top = stack.last,
                      top.instance != shown.instance, shown.revision < top.revision {
                // Built before the room above it opened: it refreshes its own page and closes nothing.
                if let index = stack.firstIndex(where: { $0.instance == shown.instance }) {
                    stack[index] = value
                    stacks[tab] = stack
                }
            } else if var stack = stacks[tab],
                      stack.contains(where: { $0.instance == shown.instance }) || Int(shown.depth) <= stack.count + 1 {
                let depth = max(Int(shown.depth), 1)
                stack = Array(stack.prefix(depth - 1)) + [value]
                stacks[tab] = stack
                if Self.isLocked(sheet, by: shown) { sheet = nil }
                if Self.isLocked(stage, by: shown) { stage = nil }
            }
        case .push:
            activeTab = tab
            if shown.room.kind == .sheet {
                sheet = shown
            } else if shown.room.kind == .stage {
                stage = shown
            } else if shown.room.kind == .drawer {
                drawer = shown
            } else {
                sheet = nil
                drawer = nil
                var stack = stacks[tab] ?? []
                if let idx = stack.lastIndex(where: { $0.instance == shown.instance }) {
                    stack[idx] = shown
                } else {
                    let under = max(Int(shown.depth), 1) - 1
                    closedInstances.formUnion(stack.dropFirst(under).map(\.instance))
                    stack = Array(stack.prefix(under)) + [shown]
                }
                stacks[tab] = stack
            }

        case .pop where shown.room.kind == .sheet:
            activeTab = tab
            sheet = shown

        case .pop where shown.room.kind == .stage:
            activeTab = tab
            stage = shown

        case .pop where shown.room.kind == .drawer:
            activeTab = tab
            drawer = shown
            if var stack = stacks[tab], stack.count > max(Int(shown.depth) - 1, 1) {
                stack = Array(stack.prefix(max(Int(shown.depth) - 1, 1)))
                stacks[tab] = stack
            }

        case .pop:
            activeTab = tab
            for open in [sheet, stage, drawer].compactMap({ $0 }) where open.instance != shown.instance {
                closedInstances.insert(open.instance)
            }
            sheet = nil
            stage = nil
            drawer = nil
            var stack = stacks[tab] ?? []
            let targetDepth = max(Int(shown.depth), 1)
            if stack.count > targetDepth {
                closedInstances.formUnion(stack.dropFirst(targetDepth).map(\.instance))
                stack = Array(stack.prefix(targetDepth))
            }
            if stack.isEmpty {
                stack = [shown]
            } else {
                if stack[stack.count - 1].instance != shown.instance {
                    closedInstances.insert(stack[stack.count - 1].instance)
                }
                stack[stack.count - 1] = shown
            }
            stacks[tab] = stack

        case .replace, .unspecified, .UNRECOGNIZED:
            activeTab = tab
            sheet = nil
            stage = nil
            drawer = nil
            closedInstances.formUnion((stacks[tab] ?? []).map(\.instance).filter { $0 != shown.instance })
            stacks[tab] = [shown]
        }
        if shown.room.key == "welcome" {
            shareInboxReady = false
        } else if shown.room.kind == .home {
            guard case .ready? = shown.room.state else {
                shareInboxReady = false
                return
            }
            shareInboxReady = true
            if let inbox = pendingShareInbox {
                pendingShareInbox = nil
                requestShareInboxDrain(inboxURL: inbox)
            }
        }
    }

    private func maskSecurePresentation(_ presentation: inout Centraid_Core_V1_RoomShown?) {
        guard let shown = presentation, shown.room.secure else { return }
        recordSecureRevisionFloor(for: shown)
        presentation = Self.maskSecureRoom(shown)
    }

    /// A sheet leaves the page under it in view, so that page stays as it was.
    private func maskCoveredSecureRooms(in tab: String, by shown: Centraid_Core_V1_RoomShown) {
        guard var stack = stacks[tab] else { return }
        for index in stack.indices where stack[index].room.secure && stack[index].instance != shown.instance
            && !(shown.room.kind == .sheet && isUnderSheet(stack[index].instance, tab: tab)) {
            recordSecureRevisionFloor(for: stack[index])
            stack[index] = Self.maskSecureRoom(stack[index])
        }
        stacks[tab] = stack
    }

    private func maskSecureRooms(in tab: String) {
        guard var stack = stacks[tab] else { return }
        for index in stack.indices where stack[index].room.secure {
            recordSecureRevisionFloor(for: stack[index])
            stack[index] = Self.maskSecureRoom(stack[index])
        }
        stacks[tab] = stack
    }

    private func recordSecureRevisionFloor(for shown: Centraid_Core_V1_RoomShown) {
        let revision = max(shown.revision, roomRevisionByInstance[shown.instance] ?? 0)
        secureRevisionFloorByInstance[shown.instance] = max(
            secureRevisionFloorByInstance[shown.instance] ?? 0,
            revision
        )
    }

    /// The page on screen, or the locked wall that has taken its place in the core.
    private func isVisiblePresentation(_ shown: Centraid_Core_V1_RoomShown, tab: String) -> Bool {
        guard tab == activeTab else { return false }
        let open = stage ?? sheet ?? stacks[tab]?.last
        return open?.instance == shown.instance || Self.isLocked(open, by: shown)
    }

    private func isUnderSheet(_ instance: UInt64, tab: String) -> Bool {
        tab == activeTab && stage == nil && stacks[tab]?.last?.instance == instance
    }

    private func isVisiblePresentation(instance: UInt64) -> Bool {
        if let stage { return stage.instance == instance }
        if let sheet { return sheet.instance == instance }
        return stacks[activeTab]?.last?.instance == instance
    }

    private func isSecureInstance(_ instance: UInt64) -> Bool {
        if sheet?.instance == instance { return sheet?.room.secure == true }
        if stage?.instance == instance { return stage?.room.secure == true }
        return stacks.values.contains { stack in
            stack.contains { $0.instance == instance && $0.room.secure }
        }
    }

    static func allowsInactiveSecureOriginEffect(_ effect: Centraid_Core_V1_ShellEffect) -> Bool {
        if isLifecycleControl(effect) { return true }
        switch effect.kind {
        case .ownerCheck(let check)?: return check.cancel
        case .clipboardCopy(let copy)?: return !copy.sealed || copy.clearOwned_p
        case .share?, .previewFile?, .currentLocation?: return false
        default: return true
        }
    }

    static func allows(
        effect: Centraid_Core_V1_ShellEffect,
        responseEpoch: UInt64,
        secureEpochFloor: UInt64
    ) -> Bool {
        guard responseEpoch < secureEpochFloor else { return true }
        if isLifecycleControl(effect) { return true }
        switch effect.kind {
        case .ownerCheck?, .clipboardCopy?, .share?, .previewFile?, .showSealedFile?, .currentLocation?: return false
        default: return true
        }
    }
}

#if DEBUG
@MainActor
final class DevShell: ObservableObject {
    static let shared = DevShell()
    @Published var pending: String?
}
#endif
