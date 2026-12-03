import Combine
import CryptoKit
import Foundation
import SwiftUI
import LocalAuthentication
#if os(iOS)
import AVFoundation
import Contacts
import EventKit
import Photos
import UIKit
import UniformTypeIdentifiers
import UserNotifications
@preconcurrency import HealthKit
#endif

struct CameraRollCursor: Codable, Equatable {
    var v = 2
    var scan: String
    var deferred: [String]
    var rescan: Bool? = nil

    static let prefix = "ios2:"
    static let deferredLimit = 32
    static let encodedLimit = 4096
    static let pageStageLimit = UInt64(128 * 1024 * 1024)

    static func stagedPageTotal(current: UInt64, incoming: UInt64) -> UInt64? {
        let (total, overflow) = current.addingReportingOverflow(incoming)
        guard !overflow, current == 0 || total <= pageStageLimit else { return nil }
        return total
    }

    static func decode(_ value: String) -> CameraRollCursor? {
        if value.hasPrefix(prefix) {
            var encoded = String(value.dropFirst(prefix.count))
                .replacingOccurrences(of: "-", with: "+")
                .replacingOccurrences(of: "_", with: "/")
            while encoded.count % 4 != 0 { encoded.append("=") }
            guard let data = Data(base64Encoded: encoded, options: .ignoreUnknownCharacters),
                  let cursor = try? JSONDecoder().decode(CameraRollCursor.self, from: data), cursor.v == 2
            else { return nil }
            return cursor
        }
        return CameraRollCursor(scan: value, deferred: [])
    }

    var encoded: String? {
        guard deferred.count <= Self.deferredLimit else { return nil }
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        guard let data = try? encoder.encode(self) else { return nil }
        let token = Self.prefix + data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
        return token.utf8.count <= Self.encodedLimit ? token : nil
    }

    mutating func rememberFailure(_ identifier: String, advancingTo nextScan: String) -> Bool {
        if !deferred.contains(identifier) {
            guard deferred.count < Self.deferredLimit else {
                rescan = true
                scan = nextScan
                return true
            }
            deferred.append(identifier)
            deferred.sort()
            guard encoded != nil else {
                deferred.removeAll { $0 == identifier }
                rescan = true
                scan = nextScan
                return true
            }
        }
        scan = nextScan
        return true
    }

    mutating func finishPage(next: String, exhausted: Bool, full: Bool) -> (hasMore: Bool, complete: Bool) {
        if full { return (true, false) }
        scan = next
        if !exhausted { return (true, false) }
        if rescan == true {
            scan = ""
            rescan = nil
            return (false, false)
        }
        return (false, deferred.isEmpty)
    }

    mutating func resolved(_ identifier: String) {
        deferred.removeAll { $0 == identifier }
    }
}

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
    private let onChange: ([String]) -> Void
    /// Every asset the library lists, tracked so a change names what it REMOVED: the platform's own
    /// deletion signal, the only thing the camera roll's "Deleted on your phone" believes.
    private var tracked: PHFetchResult<PHAsset>

    init(onChange: @escaping ([String]) -> Void) {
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
    @Published private(set) var stage: Centraid_Core_V1_RoomShown?
    @Published private(set) var lastTransition: Centraid_Core_V1_RoomTransition = .unspecified
    @Published private(set) var errorSentence: String? {
        didSet {
            if errorSentence != nil {
                followSentence = nil
                shareInNotice = nil
            }
        }
    }
    @Published private(set) var followSentence: String? {
        didSet {
            if followSentence != nil {
                errorSentence = nil
                shareInNotice = nil
            }
        }
    }
    @Published private(set) var shareInNotice: String? {
        didSet {
            if shareInNotice != nil {
                errorSentence = nil
                followSentence = nil
            }
        }
    }

    var hostStatusSentence: String? {
        Self.hostStatusSentence(error: errorSentence, shareIn: shareInNotice, follow: followSentence)
    }

    static func hostStatusSentence(error: String?, shareIn: String?, follow: String?) -> String? {
        [error, shareIn, follow].compactMap { $0 }.first { !$0.isEmpty }
    }

    var onAppearanceChanged: ((ColorScheme?) -> Void)?
    /// A chat room arrived that this store had not shown: the facts it decides its phase from are
    /// pushed again, since one sent before a vault was open may not have been kept.
    var onChatRoomShown: (() -> Void)?
    private var chatRoomsShown: Set<UInt64> = []
    var onOpenScreenRoute: ((Centraid_Core_V1_Route) -> Void)?

    private let core: any ScreenCore
    let photoContentScope = UUID()
    private let shellEffectPerformer: ShellEffectPerformer?
    private let nativeFollowReader: NativeFollowReader?
    private var claimedEffectIDs: Set<UInt64> = []
    private var answeredEffectIDs: Set<UInt64> = []
    private var pumpTask: Task<Void, Never>?
    private var effectTask: Task<Void, Never>?
    private var coreEffectTasks: [UUID: Task<Void, Never>] = [:]
    private var changeTask: Task<Void, Never>?
    private var widgetSyncGeneration: UInt64 = 0
    private var started = false
    private var starting = false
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
    private var cameraRollWatcher: RoomPhotoLibraryWatch?
    private var healthWatchStore: HKHealthStore?
    private weak var activeShareController: UIActivityViewController?
    #endif
    private var healthWatchQueries: [HKObserverQuery] = []
    private var filesWatchers: [String: RoomFileWatch] = [:]
    private var roomFilesWalks: [String: FileFollowWalk] = [:]
    private var fileTriggerScheduled = false
    private var cameraRollTriggerScheduled = false
    /// What PhotoKit said was deleted since the last pass that carried it (full access only).
    private var cameraRollRemoved: Set<String> = []
    private var shareInDrainInFlight = false

    init(core: any ScreenCore, shellEffectPerformer: ShellEffectPerformer? = nil, nativeFollowReader: NativeFollowReader? = nil) {
        self.core = core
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
                if change.table == "appearance" { await self?.refreshAppearance() }
                if Self.widgetSnapshotTables.contains(change.table) {
                    if change.table == "vault", let self {
                        self.clearWidgetSnapshots()
                        await Notifications.launch(core: self.core)
                    }
                    await self?.refreshWidgetSnapshots()
                }
            }
        }
        await refreshAppearance()
        await open(key: "home", tab: RustScreens.homeTab, root: true)
        started = true
        starting = false
        let deepLinks = pendingDeepLinks
        pendingDeepLinks.removeAll()
        for link in deepLinks { await open(deepLink: link.url, ownerVaultId: link.ownerVaultId) }
        await drainShareInbox()
    }

    func stop() {
        started = false
        starting = false
        pumpTask?.cancel()
        pumpTask = nil
        effectTask?.cancel()
        effectTask = nil
        coreEffectTasks.values.forEach { $0.cancel() }
        coreEffectTasks.removeAll()
        cancelOwnerCheck()
        changeTask?.cancel()
        changeTask = nil
        phoneWatchTokens.values.forEach(NotificationCenter.default.removeObserver)
        phoneWatchTokens.removeAll()
        #if os(iOS)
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
        filesWatchers.values.forEach { $0.cancel() }
        filesWatchers.removeAll()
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
        open.biometry = Self.biometry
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
        open.biometry = Self.biometry
        var roomReq = Centraid_Core_V1_RoomRequest()
        roomReq.kind = .open(open)
        await sendRoomRequest(roomReq)
    }

    private static var biometry: String {
        let context = LAContext()
        var error: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error) else {
            return "passcode"
        }
        switch context.biometryType {
        case .faceID: return "face"
        case .touchID: return "fingerprint"
        case .opticID: return "optic"
        default: return "passcode"
        }
    }

    private static var photoDeleteSupported: Bool {
        #if os(iOS)
        let status = PHPhotoLibrary.authorizationStatus(for: .readWrite)
        return photoDeleteCanProveAbsence(status)
        #else
        return false
        #endif
    }

    func lifecycle(foreground: Bool) {
        if !foreground {
            if !backgrounded {
                secureEpochFloor &+= 1
                backgrounded = true
            }
            cancelOwnerCheck()
            roomFilesWalks.removeAll()
            errorSentence = nil
            for tab in Array(stacks.keys) {
                stacks[tab] = stacks[tab]?.map { $0.room.secure ? Self.maskSecureRoom($0) : $0 }
            }
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) {
                sheet = nil
                stage = nil
            }
            activeShareController?.dismiss(animated: false)
            activeShareController = nil
        } else {
            backgrounded = false
        }
        if foreground, !filesWatchers.isEmpty { scheduleFilesTrigger() }
        var lifecycle = Centraid_Core_V1_RoomLifecycle()
        lifecycle.phase = foreground ? .foreground : .background
        var roomReq = Centraid_Core_V1_RoomRequest()
        roomReq.kind = .lifecycle(lifecycle)
        Task { [weak self] in await self?.sendRoomRequest(roomReq) }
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

    func send(instance: UInt64, event: Centraid_Core_V1_RoomEvent.OneOf_Kind) {
        var roomEvent = Centraid_Core_V1_RoomEvent()
        roomEvent.kind = event
        var send = Centraid_Core_V1_RoomSend()
        send.instance = instance
        send.event = roomEvent
        var roomReq = Centraid_Core_V1_RoomRequest()
        roomReq.kind = .send(send)
        enqueue(roomReq, instance: send.instance)
    }

    /// In order, one at a time: a form's last field change must reach the core before the Save
    /// tap that follows it, or the save reads the field as it was.
    private func enqueue(_ roomReq: Centraid_Core_V1_RoomRequest, instance: UInt64? = nil, quiet: Bool = false) {
        let previous = sendChain
        sendChain = Task { [weak self] in
            await previous?.value
            await self?.sendRoomRequest(roomReq, instance: instance, quiet: quiet)
        }
    }

    func tap(instance: UInt64, selectorID: String) {
        guard !selectorID.isEmpty else { return }
        var tap = Centraid_Core_V1_RoomTap()
        tap.selectorID = selectorID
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

    func scrolled(instance: UInt64, anchorSelectorID: String, anchorFractionMilli: UInt32) {
        guard !anchorSelectorID.isEmpty else { return }
        var scrolled = Centraid_Core_V1_RoomScrolled()
        scrolled.anchorSelectorID = anchorSelectorID
        scrolled.anchorFractionMilli = min(anchorFractionMilli, 999)
        send(instance: instance, event: .scrolled(scrolled))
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

    func dismissSheet() {
        guard let openSheet = sheet else { return }
        closeInCore(openSheet)
        sheet = nil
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

    private static let widgetSnapshotTables: Set<String> = [
        "event", "task", "entity", "vault", "measurement", "workout", "reading",
    ]

    func refreshWidgetSnapshots() async {
        widgetSyncGeneration &+= 1
        let generation = widgetSyncGeneration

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
        widgetSyncGeneration &+= 1
        TodayGlanceWriter.clear()
        HealthGlanceWriter.clear()
    }

    func photoContentPaths(_ references: [String], instance: UInt64) async -> [String: String] {
        let refs = Array(Set(references.filter(Self.isOpaquePhotoReference))).sorted()
        guard !refs.isEmpty else { return [:] }
        guard isActivePhotoRoom(instance) else { return [:] }

        var paths: [String: String] = [:]
        for start in stride(from: 0, to: refs.count, by: 100) {
            guard !Task.isCancelled, isActivePhotoRoom(instance) else { return [:] }
            let slice = Array(refs[start..<min(start + 100, refs.count)])
            var request = Centraid_Core_V1_Request()
            request.contentUrls = .with {
                $0.refs = slice.map { id in
                    .with {
                        $0.contentID = id
                        $0.ownerType = "photo"
                        $0.ownerID = id
                    }
                }
            }
            guard
                let response = try? await core.call(request),
                case .contentUrls(let answer)? = response.kind
            else { continue }
            guard !Task.isCancelled, isActivePhotoRoom(instance) else { return [:] }
            for url in answer.urls where url.source == .store && url.embeddable && url.mediaType.hasPrefix("image/") {
                guard slice.contains(url.contentID), url.hasPath, !url.path.isEmpty,
                      FileManager.default.fileExists(atPath: url.path)
                else { continue }
                paths[url.contentID] = url.path
            }
        }
        return Task.isCancelled || !isActivePhotoRoom(instance) ? [:] : paths
    }

    private func isActivePhotoRoom(_ instance: UInt64) -> Bool {
        topRoom?.instance == instance || sheet?.instance == instance || stage?.instance == instance
    }

    nonisolated static func isOpaquePhotoReference(_ value: String) -> Bool {
        guard !value.isEmpty else { return false }
        if value.hasPrefix("/") || FileManager.default.fileExists(atPath: value) { return false }
        if value.contains("://") { return false }
        return !["file:", "http:", "https:", "content:", "ph:", "assets-library:"]
            .contains { value.lowercased().hasPrefix($0) }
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
        do {
            let response = try await core.call(request)
            guard case .device(let answer)? = response.kind else { return }
            onAppearanceChanged?(answer.found ? Self.parseAppearance(answer.value) : nil)
        } catch let Core.Failure.refused(error) {
            errorSentence = error.sentence
        } catch let Core.Failure.poisoned(_, sentence) {
            errorSentence = sentence
        } catch {
            errorSentence = Self.coreFailureSentence(error)
        }
    }

    @discardableResult
    func drainShareInbox(inboxURL: URL? = ShareInboxWriter.inboxDirectoryURL()) async -> [Centraid_Core_V1_ShareInItem] {
        guard !shareInDrainInFlight,
              let inboxURL,
              ShareInboxWriter.hasPendingItems(in: inboxURL) else { return [] }
        shareInDrainInFlight = true
        defer { shareInDrainInFlight = false }
        errorSentence = nil
        var shareIn = Centraid_Core_V1_ShareInRequest()
        shareIn.inboxDir = inboxURL.path
        var request = Centraid_Core_V1_Request()
        request.kind = .shareIn(shareIn)
        do {
            let response = try await core.call(request)
            guard case .shareIn(let answer)? = response.kind else {
                errorSentence = KitWords.CORE_REQUEST_FAILED
                return []
            }
            shareInNotice = Self.shareInNotice(answer.items)
            return answer.items
        } catch {
            errorSentence = Self.coreFailureSentence(error)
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

    static func shareInNotice(_ items: [Centraid_Core_V1_ShareInItem]) -> String? {
        let kept = items.filter { $0.fate == .kept }
        let details = kept.map(\.detail).filter { !$0.isEmpty }
        return details.isEmpty ? nil : details.joined(separator: "\n")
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
        if !quiet { errorSentence = nil }
        var request = Centraid_Core_V1_Request()
        request.kind = .room(roomReq)
        let response: Centraid_Core_V1_Response
        do {
            response = try await core.call(request)
        } catch {
            if !quiet { errorSentence = Self.coreFailureSentence(error) }
            return false
        }
        guard case .room(let answer)? = response.kind else {
            if !quiet { errorSentence = KitWords.CORE_REQUEST_FAILED }
            return false
        }
        let responseEpoch = answer.secureEpoch
        secureEpochFloor = max(secureEpochFloor, responseEpoch)
        var inactiveSecureReloads = Set<UInt64>()
        for shown in answer.shown {
            let tab = shown.tab.isEmpty ? activeTab : shown.tab
            if shown.room.secure, shown.transition == .reload,
               !isVisiblePresentation(instance: shown.instance, tab: tab) {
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
            let result: (Centraid_Core_V1_FollowGrant, String)
            if let nativeFollowReader {
                result = await nativeFollowReader(read)
            } else {
                result = await nativeSnapshot(read: read)
            }
            guard !Task.isCancelled else { return }
            let grant = result.0
            let inputJSON = result.1
            guard let request = Self.followAnswer(effect, grant: grant, inputJSON: inputJSON) else { return }
            do {
                let response = try await core.call(request)
                if case .follow(let answer)? = response.kind, !answer.sentence.isEmpty {
                    followSentence = answer.sentence
                }
            } catch let Core.Failure.refused(error) {
                errorSentence = error.sentence
            } catch let Core.Failure.poisoned(_, sentence) {
                errorSentence = sentence
            } catch {
                errorSentence = Self.coreFailureSentence(error)
            }
        case .phoneWatch(let watch)?:
            _ = await setPhoneWatch(watch.system, on: watch.on, folderRefs: watch.folderRefs)
        case .releaseGrant(let release)?:
            _ = await deviceDelete("grant.\(release.ref)")
        default:
            break
        }
    }

    private func nativeSnapshot(read: Centraid_Core_V1_ShellStoreRead) async -> (Centraid_Core_V1_FollowGrant, String) {
        switch read.system {
        case "camera_roll": return await cameraRollSnapshot(read: read)
        case "contacts":
            let result = await Self.contactsSnapshot(askPermission: read.askPermission)
            return (result.grant, result.inputJSON)
        case "calendar":
            let result = await Self.calendarSnapshot(askPermission: read.askPermission, daysBack: Int(read.daysBack), daysOn: Int(read.daysOn))
            return (result.grant, result.inputJSON)
        case "reminders":
            let result = await Self.remindersSnapshot(askPermission: read.askPermission)
            return (result.grant, result.inputJSON)
        case "files": return await filesSnapshot(read: read)
        case "health":
            return await Self.healthSnapshot(
                askPermission: read.askPermission,
                chosen: read.chosen,
                cursor: read.cursor,
                workoutsSinceMs: read.workoutsSinceMs,
                daysBack: Int(read.daysBack)
            )
        default: return (.unavailable, "")
        }
    }

    @discardableResult
    private func setPhoneWatch(_ system: String, on: Bool, folderRefs: [String] = []) async -> Bool {
        if system == "camera_roll" {
            if !on {
                if let watcher = cameraRollWatcher {
                    PHPhotoLibrary.shared().unregisterChangeObserver(watcher)
                    cameraRollWatcher = nil
                }
                return true
            }
            guard cameraRollWatcher == nil else { return true }
            let watcher = RoomPhotoLibraryWatch { [weak self] removed in
                Task { @MainActor in
                    self?.cameraRollRemoved.formUnion(removed)
                    _ = self?.scheduleCameraRollTrigger()
                }
            }
            cameraRollWatcher = watcher
            PHPhotoLibrary.shared().register(watcher)
            return true
        }
        if system == "files" {
            if !on {
                filesWatchers.values.forEach { $0.cancel() }
                filesWatchers.removeAll()
                return true
            }
            var replacements: [String: RoomFileWatch] = [:]
            for ref in Set(folderRefs).sorted() {
                guard let value = await deviceGet("grant.\(ref)"),
                      let grant = FileGrantStore.decode(ref: ref, value: value) else { continue }
                guard let resolved = try? FileGrantStore.resolve(grant),
                      resolved.url.startAccessingSecurityScopedResource() else {
                    replacements.values.forEach { $0.cancel() }
                    return false
                }
                if resolved.refreshed.bookmark != grant.bookmark,
                   let stored = FileGrantStore.encode(resolved.refreshed),
                   !(await devicePut("grant.\(ref)", value: stored)) {
                    resolved.url.stopAccessingSecurityScopedResource()
                    replacements.values.forEach { $0.cancel() }
                    return false
                }
                let watcher = RoomFileWatch(root: resolved.url, onChange: { [weak self] in
                    Task { @MainActor in self?.scheduleFilesTrigger() }
                })
                NSFileCoordinator.addFilePresenter(watcher)
                replacements[ref] = watcher
            }
            guard replacements.count == Set(folderRefs).count else {
                replacements.values.forEach { $0.cancel() }
                return folderRefs.isEmpty
            }
            filesWatchers.values.forEach { $0.cancel() }
            filesWatchers = replacements
            return true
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
            for type in types {
                let query = HKObserverQuery(sampleType: type, predicate: nil) { [weak self] _, _, error in
                    guard error == nil else { return }
                    Task { @MainActor in
                        await self?.triggerFollow("health")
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
            return true
        }
        guard phoneWatchTokens[system] == nil else { return true }
        let name: Notification.Name
        switch system {
        case "contacts": name = .CNContactStoreDidChange
        case "calendar", "reminders": name = .EKEventStoreChanged
        default: return false
        }
        phoneWatchTokens[system] = NotificationCenter.default.addObserver(
            forName: name,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor in await self?.triggerFollow(system) }
        }
        return true
    }

    private static func healthWatchTypes() -> [HKSampleType] {
        let identifiers: [HKQuantityTypeIdentifier] = [
            .stepCount, .activeEnergyBurned, .appleExerciseTime, .bodyMass,
            .restingHeartRate
        ]
        let quantities: [HKSampleType] = identifiers.compactMap { HKObjectType.quantityType(forIdentifier: $0) }
        let sleep: [HKSampleType] = HKObjectType.categoryType(forIdentifier: .sleepAnalysis).map { [$0] } ?? []
        return quantities + sleep + [HKObjectType.workoutType()]
    }

    private func triggerFollow(_ system: String) async {
        var follow = Centraid_Core_V1_FollowRequest()
        follow.verb = .trigger
        follow.system = system
        var request = Centraid_Core_V1_Request()
        request.kind = .follow(follow)
        do {
            let response = try await core.call(request)
            if case .follow(let answer)? = response.kind, !answer.sentence.isEmpty {
                followSentence = answer.sentence
            }
        } catch let Core.Failure.refused(error) {
            errorSentence = error.sentence
        } catch let Core.Failure.poisoned(_, sentence) {
            errorSentence = sentence
        } catch {
            return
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
    private func cameraRollSnapshot(
        read: Centraid_Core_V1_ShellStoreRead
    ) async -> (Centraid_Core_V1_FollowGrant, String) {
        let status: PHAuthorizationStatus
        if read.askPermission {
            status = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
        } else {
            status = PHPhotoLibrary.authorizationStatus(for: .readWrite)
        }
        let grant = Self.followGrant(status)
        guard grant == .granted || grant == .limited else { return (grant, "") }

        guard var cursor = CameraRollCursor.decode(read.cursor) else { return (.unavailable, "") }
        let page = await PhoneLibrary.page(cursor: cursor.scan, limit: 64)
        var deferredAssets: [RollAssetRecord] = []
        if page.exhausted {
            deferredAssets = await PhoneLibrary.assets(localIdentifiers: cursor.deferred)
            if status == .authorized {
                let found = Set(deferredAssets.map(\.localIdentifier))
                cursor.deferred.removeAll { !found.contains($0) }
            }
        }
        var stagedBytes: UInt64 = 0
        var records: [[String: Any]] = []
        records.reserveCapacity(deferredAssets.count + page.assets.count)
        var pageFull = false

        let candidates = deferredAssets.map { (asset: $0, isDeferred: true) }
            + page.assets.map { (asset: $0, isDeferred: false) }
        var visitedAssets = Set<String>()
        for candidate in candidates {
            let asset = candidate.asset
            guard visitedAssets.insert(asset.localIdentifier).inserted else {
                if !candidate.isDeferred { cursor.scan = asset.after }
                continue
            }
            if stagedBytes >= CameraRollCursor.pageStageLimit {
                pageFull = true
                break
            }
            guard let original = asset.resources.first(where: { if case .original = $0.role { return true }; return false }) else {
                if !candidate.isDeferred {
                    guard cursor.rememberFailure(asset.localIdentifier, advancingTo: asset.after) else {
                        pageFull = true
                        break
                    }
                }
                continue
            }
            let primary = await stageRollResource(original.ref)
            guard case .ready = primary.outcome, let handle = primary.handle else {
                if !candidate.isDeferred {
                    guard cursor.rememberFailure(asset.localIdentifier, advancingTo: asset.after) else {
                        pageFull = true
                        break
                    }
                }
                continue
            }
            var assetBytes = handle.byteSize
            guard CameraRollCursor.stagedPageTotal(current: stagedBytes, incoming: assetBytes) != nil else {
                pageFull = true
                break
            }
            var fields: [String: Any] = [
                "blob": primary.contentHash,
                "media_type": primary.mediaType,
            ]
            if !asset.capturedAt.isEmpty { fields["taken_at"] = asset.capturedAt }
            if asset.width > 0 { fields["width"] = asset.width }
            if asset.height > 0 { fields["height"] = asset.height }
            if asset.video { fields["duration_s"] = asset.durationSeconds }
            if asset.offsetMinutes != 0 { fields["offset_min"] = asset.offsetMinutes }
            if let latitude = asset.latitude, let longitude = asset.longitude {
                fields["lat"] = latitude
                fields["lon"] = longitude
            }
            if !asset.captureGroup.isEmpty { fields["burst"] = asset.captureGroup }

            if let motion = asset.resources.first(where: { if case .pairedVideo = $0.role { return true }; return false }) {
                let staged = await stageRollResource(motion.ref)
                let (total, overflow) = assetBytes.addingReportingOverflow(staged.byteSize)
                if case .ready = staged.outcome, let motionHandle = staged.handle,
                   !overflow {
                    fields["motion_blob"] = staged.contentHash
                    fields["motion_size"] = motionHandle.byteSize
                    assetBytes = total
                } else {
                    if !candidate.isDeferred {
                        guard cursor.rememberFailure(asset.localIdentifier, advancingTo: asset.after) else {
                            pageFull = true
                            break
                        }
                    }
                    continue
                }
            }
            if let camera = asset.resources.first(where: { if case .cameraOriginal = $0.role { return true }; return false }) {
                let staged = await stageRollResource(camera.ref)
                guard case .ready = staged.outcome, let cameraHandle = staged.handle else {
                    if !candidate.isDeferred {
                        _ = cursor.rememberFailure(asset.localIdentifier, advancingTo: asset.after)
                    }
                    continue
                }
                let (total, overflow) = assetBytes.addingReportingOverflow(cameraHandle.byteSize)
                guard !overflow else { return (.unavailable, "") }
                assetBytes = total
                guard CameraRollCursor.stagedPageTotal(current: stagedBytes, incoming: assetBytes) != nil else {
                    pageFull = true
                    break
                }
                var cameraFields = fields
                cameraFields["blob"] = staged.contentHash
                cameraFields["media_type"] = staged.mediaType
                cameraFields.removeValue(forKey: "motion_blob")
                cameraFields.removeValue(forKey: "motion_size")
                records.append(["external_id": camera.ref, "size": cameraHandle.byteSize, "fields": cameraFields])
            }
            guard let total = CameraRollCursor.stagedPageTotal(current: stagedBytes, incoming: assetBytes) else {
                pageFull = true
                break
            }
            stagedBytes = total
            records.append([
                "external_id": asset.localIdentifier,
                "size": handle.byteSize,
                "fields": fields,
            ])
            cursor.resolved(asset.localIdentifier)
            if !candidate.isDeferred { cursor.scan = asset.after }
        }
        let progress = cursor.finishPage(next: page.nextCursor, exhausted: page.exhausted, full: pageFull)
        guard let nextCursor = cursor.encoded else { return (.unavailable, "") }
        let hasMore = progress.hasMore
        let complete = progress.complete
        // The deletion signal is believed under full access only: a limited selection that loses an
        // asset has not deleted it. The report is taken now and dropped with the pass; a photograph
        // whose report is lost is simply not marked.
        let removed = status == .limited ? [] : cameraRollRemoved.sorted()
        if status != .limited { cameraRollRemoved.removeAll() }
        guard let inputJSON = Self.cameraRollInputJSON(
            cursor: nextCursor,
            records: records,
            complete: complete,
            hasMore: hasMore,
            gone: removed
        ) else { return (.unavailable, "") }
        return (grant, inputJSON)
    }

    private func stageRollResource(_ ref: String) async -> LibraryStageOutcome {
        let asked = Centraid_Core_V1_LibraryStage.with {
            $0.ref = ref
            $0.allowNetwork = false
        }
        return await PhoneLibrary.stage(asked, core: core)
    }

    static func cameraRollInputJSON(
        cursor: String,
        records: [[String: Any]],
        complete: Bool,
        hasMore: Bool = false,
        gone: [String] = []
    ) -> String? {
        guard records.allSatisfy({
            guard let externalID = $0["external_id"] as? String, !externalID.isEmpty,
                  let size = $0["size"] as? NSNumber, size.int64Value >= 0,
                  let fields = $0["fields"] as? [String: Any],
                  let blob = fields["blob"] as? String, blob.count == 64,
                  let mediaType = fields["media_type"] as? String, !mediaType.isEmpty
            else { return false }
            return true
        }) else { return nil }
        var payload: [String: Any] = [
            "origin": ["ref": "camera-roll", "label": "Photos", "cursor": cursor],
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


    private static func contactsSnapshot(askPermission: Bool) async -> (grant: Centraid_Core_V1_FollowGrant, inputJSON: String) {
        let store = CNContactStore()
        var status = CNContactStore.authorizationStatus(for: .contacts)
        if askPermission && status == .notDetermined {
            let granted = await withCheckedContinuation { continuation in
                store.requestAccess(for: .contacts) { accepted, _ in continuation.resume(returning: accepted) }
            }
            status = granted ? .authorized : .denied
        }
        let limited: Bool
        if #available(iOS 18.0, *) {
            limited = status == .limited
        } else {
            limited = false
        }
        guard status == .authorized || limited else { return (followGrant(status), "") }
        guard let data = await Task.detached(priority: .utility, operation: {
            Self.contactsRecordsData()
        }).value,
              let records = (try? JSONSerialization.jsonObject(with: data)) as? [[String: Any]]
        else { return (.unavailable, "") }
        let payload: [String: Any] = [
            "origin": ["ref": "contacts", "label": "Contacts"],
            "records": records,
            "complete": !limited,
        ]
        guard let payloadData = try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys]),
              let inputJSON = String(data: payloadData, encoding: .utf8)
        else { return (.unavailable, "") }
        return (limited ? .limited : .granted, inputJSON)
    }

    private nonisolated static func contactsRecordsData() -> Data? {
        let store = CNContactStore()
        let keys: [CNKeyDescriptor] = [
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
            CNContactPhoneNumbersKey as CNKeyDescriptor,
            CNContactEmailAddressesKey as CNKeyDescriptor,
            CNContactUrlAddressesKey as CNKeyDescriptor,
            CNContactPostalAddressesKey as CNKeyDescriptor,
            CNContactBirthdayKey as CNKeyDescriptor,
        ]
        var records: [[String: Any]] = []
        let request = CNContactFetchRequest(keysToFetch: keys)
        do {
            try store.enumerateContacts(with: request) { contact, stop in
                guard !Task.isCancelled else { stop.pointee = true; return }
                if let record = Self.contactRecord(contact) { records.append(record) }
            }
        } catch {
            return nil
        }
        guard !Task.isCancelled else { return nil }
        return try? JSONSerialization.data(withJSONObject: records, options: [.sortedKeys])
    }

    private static func calendarSnapshot(askPermission: Bool, daysBack: Int, daysOn: Int) async -> (grant: Centraid_Core_V1_FollowGrant, inputJSON: String) {
        let store = EKEventStore()
        var status = EKEventStore.authorizationStatus(for: .event)
        if askPermission && status == .notDetermined {
            if #available(iOS 17.0, *) {
                do { _ = try await store.requestFullAccessToEvents() } catch { return (.unavailable, "") }
            } else {
                let granted = await withCheckedContinuation { continuation in
                    store.requestAccess(to: .event) { accepted, _ in continuation.resume(returning: accepted) }
                }
                if !granted { return (.refused, "") }
            }
            status = EKEventStore.authorizationStatus(for: .event)
        }
        guard status == .fullAccess || status == .authorized else { return (followGrant(status), "") }
        let timeZoneID = TimeZone.current.identifier
        guard let inputJSON = await Task.detached(priority: .utility, operation: {
            Self.calendarRecordsJSON(daysBack: daysBack, daysOn: daysOn, timeZoneID: timeZoneID)
        }).value else { return (.unavailable, "") }
        return (.granted, inputJSON)
    }

    private nonisolated static func calendarRecordsJSON(daysBack: Int, daysOn: Int, timeZoneID: String) -> String? {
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
        var calendarClock = Calendar(identifier: .gregorian)
        calendarClock.timeZone = timeZone
        let today = calendarClock.startOfDay(for: Date())
        let from = calendarClock.date(byAdding: .day, value: -max(daysBack, 0), to: today) ?? today
        let until = calendarClock.date(byAdding: .day, value: max(daysOn, 1), to: today) ?? today
        var snapshots: [[String: Any]] = []
        for calendar in calendars {
            guard !Task.isCancelled else { return nil }
            let predicate = store.predicateForEvents(withStart: from, end: until, calendars: [calendar])
            let events = store.events(matching: predicate)
            var seen = Set<String>()
            var records: [[String: Any]] = []
            for event in events {
                guard !Task.isCancelled else { return nil }
                let itemID = event.calendarItemIdentifier
                let recurring = !(event.recurrenceRules ?? []).isEmpty || event.isDetached
                let externalID = recurring
                    ? Self.calendarOccurrenceID(itemID: itemID, occurrenceDate: event.occurrenceDate ?? event.startDate)
                    : (event.eventIdentifier ?? itemID)
                guard !itemID.isEmpty, seen.insert(externalID).inserted else { continue }
                let timing = event.isAllDay ? "all-day" : (event.timeZone == nil ? "floating" : "zoned")
                let starts: String
                let ends: String
                switch timing {
                case "all-day": starts = day.string(from: event.startDate); ends = day.string(from: event.endDate)
                case "floating": starts = floating.string(from: event.startDate); ends = floating.string(from: event.endDate)
                default:
                    starts = iso.string(from: event.startDate)
                    ends = iso.string(from: event.endDate)
                }
                let alarms = (event.alarms ?? []).compactMap { alarm -> Int? in
                    guard alarm.relativeOffset <= 0 else { return nil }
                    return Int((-alarm.relativeOffset / 60).rounded())
                }
                let organizerURL = event.organizer?.url
                let attendees = (event.attendees ?? []).map { participant -> [String: Any] in
                    var guest: [String: Any] = ["name": participant.name, "email": participant.url.absoluteString, "state": Self.participantState(participant.participantStatus)]
                    if let organizerURL, participant.url == organizerURL { guest["organizer"] = true }
                    return guest
                }
                let fields: [String: Any] = [
                    "title": event.title ?? "", "starts": starts, "ends": ends,
                    "timing": timing, "zone": event.timeZone?.identifier as Any? ?? NSNull(),
                    "description": event.notes as Any? ?? NSNull(), "url": event.url?.absoluteString as Any? ?? NSNull(),
                    // EventKit returns expanded occurrences from events(matching:). Persist each
                    // occurrence as a one-off row in this bounded read window, with a stable
                    // per-occurrence external ID. A partial snapshot avoids treating the window
                    // as the entire calendar and avoids inventing a recurrence rule. An instance
                    // moved outside this query may not be returned; never use this window to infer
                    // cancellations or a complete series override set.
                    "location": event.location as Any? ?? NSNull(), "rule": NSNull(),
                    "busy": event.availability == .free ? 0 : 1, "overrides": NSNull(),
                    "reminders": alarms, "attendees": attendees,
                ]
                records.append(["external_id": externalID, "fields": fields])
            }
            let color = calendar.cgColor.components?.map { String(format: "%.4f", $0) }.joined(separator: ",") ?? ""
            snapshots.append([
                "origin": ["ref": "calendar:\(calendar.calendarIdentifier)", "label": calendar.title, "color": color],
                "records": records, "complete": false,
            ])
        }
        guard !Task.isCancelled,
              let data = try? JSONSerialization.data(withJSONObject: ["snapshots": snapshots], options: [.sortedKeys])
        else { return nil }
        return String(data: data, encoding: .utf8)
    }

    private static func remindersSnapshot(askPermission: Bool) async -> (grant: Centraid_Core_V1_FollowGrant, inputJSON: String) {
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

    private func filesSnapshot(read: Centraid_Core_V1_ShellStoreRead) async -> (grant: Centraid_Core_V1_FollowGrant, inputJSON: String) {
        var added: [FileGrantStore.Grant] = []
        if read.askPermission {
            let picked = await withCheckedContinuation { continuation in
                FilePerformer.pickFolders { continuation.resume(returning: $0) }
            }
            if picked.isEmpty { return (.cancelled, "") }
            for url in picked {
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                guard let grant = try? FileGrantStore.make(url: url),
                      let stored = FileGrantStore.encode(grant),
                      await devicePut("grant.\(grant.ref)", value: stored)
                else {
                    for addedGrant in added {
                        _ = await deviceDelete("grant.\(addedGrant.ref)")
                    }
                    return (.unavailable, "")
                }
                added.append(grant)
            }
        }
        var snapshots: [[String: Any]] = []
        if let cursor = read.folderCursors.first {
            guard read.folderRefs.contains(cursor.ref),
                  let snapshot = await existingFileFolderSnapshot(cursor) else {
                for grant in added {
                    _ = await deviceDelete("grant.\(grant.ref)")
                }
                return (Task.isCancelled ? .cancelled : .unavailable, "")
            }
            snapshots.append(snapshot)
        }
        for grant in added {
            guard let snapshot = await newFileFolderSnapshot(grant) else {
                for addedGrant in added {
                    _ = await deviceDelete("grant.\(addedGrant.ref)")
                }
                return (Task.isCancelled ? .cancelled : .unavailable, "")
            }
            snapshots.append(snapshot)
        }
        guard !snapshots.isEmpty else { return (.unavailable, "") }
        return Self.encodeSnapshots(snapshots)
    }

    private func existingFileFolderSnapshot(_ cursor: Centraid_Core_V1_ShellFolderCursor) async -> [String: Any]? {
        guard let persisted = await deviceGet("grant.\(cursor.ref)"),
              let grant = FileGrantStore.decode(ref: cursor.ref, value: persisted),
              let resolved = try? FileGrantStore.resolve(grant) else {
            return nil
        }
        let root = resolved.url
        guard root.startAccessingSecurityScopedResource() else { return nil }
        defer { root.stopAccessingSecurityScopedResource() }
        if resolved.refreshed.bookmark != grant.bookmark {
            guard let value = FileGrantStore.encode(resolved.refreshed),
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

    private func newFileFolderSnapshot(_ grant: FileGrantStore.Grant) async -> [String: Any]? {
        guard let resolved = try? FileGrantStore.resolve(grant) else { return nil }
        let root = resolved.url
        guard root.startAccessingSecurityScopedResource() else { return nil }
        defer { root.stopAccessingSecurityScopedResource() }
        if resolved.refreshed.bookmark != grant.bookmark {
            guard let value = FileGrantStore.encode(resolved.refreshed),
                  await devicePut("grant.\(grant.ref)", value: value) else { return nil }
        }
        guard let walk = await enumerateFileWalk(root: root, grant: resolved.refreshed),
              Self.fileWalkWeight(walk) <= 8 * 1024 * 1024,
              let page = await importFilePage(walk: walk, sourceCursor: "") else { return nil }
        return [
            "origin": ["ref": grant.ref, "label": grant.label, "cursor": page.cursor],
            "records": page.records,
            "complete": page.complete,
        ]
    }

    private struct FileImportPage {
        let records: [[String: Any]]
        let cursor: String
        let hasMore: Bool
        let complete: Bool
        let walkComplete: Bool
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
        return [
            "external_id": entry.externalID,
            "size": handle.byteSize,
            "fields": ["title": entry.title, "blob": digest, "media_type": entry.mediaType, "stat": entry.modified],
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
        walk.entries.reduce(0) { $0 + $1.externalID.utf8.count + $1.path.utf8.count + $1.title.utf8.count + $1.mediaType.utf8.count + $1.modified.utf8.count + 64 }
    }

    private static func reminderTasks(in store: EKEventStore, list: EKCalendar) async -> Data? {
        await withCheckedContinuation { continuation in
            store.fetchReminders(matching: store.predicateForReminders(in: [list])) { reminders in
                continuation.resume(returning: reminders.flatMap(Self.reminderRecordsData))
            }
        }
    }

    private nonisolated static func reminderRecordsData(_ reminders: [EKReminder]) -> Data? {
        let records: [[String: Any]] = reminders.compactMap { task in
            let externalID = task.calendarItemIdentifier
            guard !externalID.isEmpty else { return nil }
            var fields: [String: Any] = ["title": task.title ?? "", "status": task.isCompleted ? "done" : "open"]
            if let due = task.dueDateComponents, let date = Calendar.current.date(from: due) {
                if due.hour == nil, let year = due.year, let month = due.month, let day = due.day {
                    fields["due"] = String(format: "%04d-%02d-%02d", year, month, day)
                } else {
                    let formatter = ISO8601DateFormatter()
                    formatter.timeZone = due.timeZone ?? TimeZone.current
                    fields["due"] = formatter.string(from: date)
                }
                fields["due_timing"] = due.hour == nil ? "all-day" : (due.timeZone == nil ? "floating" : "zoned")
                fields["zone"] = due.timeZone?.identifier as Any? ?? NSNull()
            } else { fields["due"] = NSNull() }
            fields["priority"] = task.priority
            fields["description"] = task.notes as Any? ?? NSNull()
            fields["url"] = task.url?.absoluteString as Any? ?? NSNull()
            fields["done_at"] = task.completionDate.map { ISO8601DateFormatter().string(from: $0) } as Any? ?? NSNull()
            fields["rule"] = task.recurrenceRules?.first.map {
                Self.recurrenceRule(
                    $0,
                    timing: task.dueDateComponents.map { $0.hour == nil ? "all-day" : ($0.timeZone == nil ? "floating" : "zoned") },
                    zone: task.dueDateComponents?.timeZone
                )
            } as Any? ?? NSNull()
            fields["reminders"] = (task.alarms ?? []).compactMap { alarm -> Int? in
                guard alarm.relativeOffset <= 0 else { return nil }
                return Int((-alarm.relativeOffset / 60).rounded())
            }
            return ["external_id": externalID, "fields": fields]
        }
        return try? JSONSerialization.data(withJSONObject: records, options: [.sortedKeys])
    }

    static func encodeSnapshots(_ snapshots: [[String: Any]]) -> (grant: Centraid_Core_V1_FollowGrant, inputJSON: String) {
        guard let data = try? JSONSerialization.data(withJSONObject: ["snapshots": snapshots], options: [.sortedKeys]),
              let json = String(data: data, encoding: .utf8) else { return (.unavailable, "") }
        return (.granted, json)
    }

    private nonisolated static func enumerateRoomFiles(at root: URL, status: RoomDirectoryEnumerationStatus) -> [FileFollowEntry]? {
        guard let enumerator = FileManager.default.enumerator(
            at: root,
            includingPropertiesForKeys: [.isRegularFileKey, .isSymbolicLinkKey, .isHiddenKey, .isPackageKey, .fileSizeKey, .contentModificationDateKey],
            options: [],
            errorHandler: { _, _ in status.fail(); return false }
        ) else { return nil }
        var entries: [FileFollowEntry] = []
        var cacheBytes = 0
        var visited = 0
        for case let url as URL in enumerator {
            if Task.isCancelled { status.fail(); break }
            guard visited < 50_000 else { status.markPartial(); break }
            visited += 1
            let values: URLResourceValues
            do { values = try url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey, .isHiddenKey, .isPackageKey, .fileSizeKey, .contentModificationDateKey]) }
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
            let mediaType = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "application/octet-stream"
            let modified = values.contentModificationDate.map { ISO8601DateFormatter().string(from: $0) } ?? ""
            let entry = FileFollowEntry(
                externalID: relative,
                path: url.path,
                title: url.lastPathComponent,
                mediaType: mediaType,
                size: values.fileSize.map(Int64.init),
                modified: modified
            )
            let entryBytes = relative.utf8.count + url.path.utf8.count + url.lastPathComponent.utf8.count + mediaType.utf8.count + modified.utf8.count + 64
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
        case .pending: return "pending"
        default: return "unknown"
        }
    }

    nonisolated static func calendarOccurrenceID(itemID: String, occurrenceDate: Date) -> String {
        let millis = Int64((occurrenceDate.timeIntervalSince1970 * 1000).rounded(.down))
        return "\(itemID)#\(millis)"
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
        if let end = rule.recurrenceEnd {
            if end.occurrenceCount > 0 {
                parts.append("COUNT=\(end.occurrenceCount)")
            } else if let date = end.endDate {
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
                parts.append("UNTIL=\(formatter.string(from: date))")
            }
        }
        return parts.joined(separator: ";")
    }

    nonisolated static func contactRecord(_ contact: CNContact) -> [String: Any]? {
        let points = contactPoints(contact)
        let displayName = CNContactFormatter.string(from: contact, style: .fullName)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let firstReachable = points.first { ($0["value"] as? String)?.isEmpty == false }?["value"] as? String
        let title = [displayName, contact.organizationName, firstReachable]
            .compactMap { $0?.isEmpty == false ? $0 : nil }
            .first
        guard let title else { return nil }
        var fields: [String: Any] = [
            "title": title,
            "form": contactForm(contact.contactType),
            "points": points,
            "dates": contactDates(contact),
        ]
        let phonetic = [contact.phoneticGivenName, contact.phoneticMiddleName, contact.phoneticFamilyName]
            .filter { !$0.isEmpty }.joined(separator: " ")
        for (key, value) in [
            ("sort_name", displayName), ("given", contact.givenName), ("family", contact.familyName),
            ("phonetic", phonetic), ("nickname", contact.nickname), ("org", contact.organizationName),
            ("role", contact.jobTitle),
        ] {
            fields[key] = value.isEmpty ? NSNull() : value as Any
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
            var point: [String: Any] = ["kind": "handle", "value": String(value.value)]
            if let label, !label.isEmpty { point["label"] = label }
            points.append(point)
        }
        for value in contact.postalAddresses {
            let label = value.label.map(CNLabeledValue<CNPostalAddress>.localizedString(forLabel:))
            var point: [String: Any] = ["kind": "address", "value": CNPostalAddressFormatter.string(from: value.value, style: .mailingAddress)]
            if let label, !label.isEmpty { point["label"] = label }
            points.append(point)
        }
        return points
    }

    private nonisolated static func contactDates(_ contact: CNContact) -> [[String: Any]] {
        guard let birthday = contact.birthday,
              let month = birthday.month,
              let day = birthday.day,
              month > 0,
              day > 0
        else { return [] }
        let date: String
        if let year = birthday.year, year > 0 {
            date = String(format: "%04d-%02d-%02d", year, month, day)
        } else {
            date = String(format: "--%02d-%02d", month, day)
        }
        return [["kind": "birthday", "date": date]]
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
        case .openSettings?:
            guard let url = URL(string: UIApplication.openSettingsURLString) else {
                answer(effect, instance: instance, failed: EffectReason.unsupported)
                return
            }
            UIApplication.shared.open(url, options: [:]) { [weak self] opened in
                self?.answer(effect, instance: instance, done: opened)
            }
        case .openURL(let open)?:
            guard let url = URL(string: open.url),
                  let scheme = url.scheme?.lowercased(),
                  ["https", "http", "mailto", "calshow"].contains(scheme)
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
            var items: [Any] = []
            for item in share.items {
                if !item.text.isEmpty { items.append(item.text) }
                if !item.path.isEmpty {
                    guard FileManager.default.fileExists(atPath: item.path) else {
                        answer(effect, instance: instance, failed: EffectReason.unreadable)
                        return
                    }
                    items.append(URL(fileURLWithPath: item.path))
                }
            }
            guard !items.isEmpty, let controller = Self.frontController() else {
                answer(effect, instance: instance, failed: EffectReason.unavailable)
                return
            }
            let sheet = UIActivityViewController(activityItems: items, applicationActivities: nil)
            activeShareController = sheet
            sheet.completionWithItemsHandler = { [weak self, weak sheet] _, _, _, _ in
                Task { @MainActor in
                    if self?.activeShareController === sheet { self?.activeShareController = nil }
                }
            }
            if !share.subject.isEmpty { sheet.setValue(share.subject, forKey: "subject") }
            sheet.popoverPresentationController?.sourceView = controller.view
            controller.present(sheet, animated: true) { [weak self] in
                self?.answer(effect, instance: instance, done: true)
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
            let context = LAContext()
            ownerContext = context
            var policyError: NSError?
            let available = context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &policyError)
            guard available else {
                ownerContext = nil
                guard ownerTicket == ownerCheckGeneration else { return }
                activeOwnerCheck = nil
                answer(effect, instance: instance, outcome: Self.ownerCheckOutcome(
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
                    self.answer(effect, instance: instance, outcome: Self.ownerCheckOutcome(
                        available: true, errorCode: (error as? LAError)?.code.rawValue, passed: passed
                    ))
                }
            }
        case .permissionStatus(let permission)?:
            var grant = Centraid_Core_V1_ShellGrant()
            switch permission.kind {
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
                        guard let staged = await self?.stagePickedItems(items) else {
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
            FilePerformer.pickPhotos(pick) { [weak self] result in
                Task { @MainActor in
                    switch result {
                    case .success(let items):
                        let prepared: [Centraid_Core_V1_ShellPickedItem]?
                        if pick.forChat {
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
        case .scanDocument?:
            FilePerformer.scanDocument { [weak self] result in
                Task { @MainActor in
                    switch result {
                    case .success(let items):
                        guard let staged = await self?.stagePickedItems(items) else {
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
        case .renderEdit(let edit)?:
            Task { @MainActor [weak self] in
                let drawn = await Task.detached(priority: .userInitiated) { PhotoEditRenderer.render(edit) }.value
                guard let drawn, let staged = await self?.stagePickedItems([drawn]) else {
                    self?.answer(effect, instance: instance, failed: EffectReason.unreadable)
                    return
                }
                var picked = Centraid_Core_V1_ShellPicked()
                picked.items = staged
                self?.answer(effect, instance: instance, picked: picked)
            }
        case .releasePhotos(let batch)?:
            Task { [weak self] in
                guard let self else { return }
                var request = Centraid_Core_V1_Request()
                request.kind = .releasable(batch)
                guard !batch.verify.isEmpty,
                      let response = try? await self.core.call(request, lane: .bulk),
                      case .releasable(let checked)? = response.kind,
                      checked.verified, checked.items == batch.verify, !Task.isCancelled else {
                    self.answer(effect, instance: instance, failed: EffectReason.unreadable)
                    return
                }
                let items = checked.items.map { original in
                    var item = Centraid_Core_V1_ShellPhotoDeleteItem()
                    item.osRef = original.osRef
                    item.contentHash = original.contentHash
                    item.byteSize = original.size
                    return item
                }
                self.answer(effect, instance: instance, outcome: await Self.deletePhonePhotos(items, core: self.core))
            }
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
            Task { [weak self] in
                switch await ChatModelDownloader.shared.startAndWait(asset) {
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

    /// What the phone says of itself, for Chat's model plan; sent at launch and on every change.
    func reportDeviceFacts(_ facts: Centraid_Core_V1_AssistFacts) async -> Bool {
        var report = Centraid_Core_V1_RoomDeviceFacts()
        report.facts = facts
        report.modelsDir = ChatModelStore.directory.path
        report.cacheDir = ChatModelStore.cacheDirectory.path
        var roomReq = Centraid_Core_V1_RoomRequest()
        roomReq.kind = .facts(report)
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
        outcome: Centraid_Core_V1_ShellEffectResult.OneOf_Outcome
    ) {
        guard answeredEffectIDs.insert(effect.effectID).inserted else { return }
        var result = Centraid_Core_V1_ShellEffectResult()
        result.effectID = effect.effectID
        result.outcome = outcome
        send(instance: instance, event: .effectResult(result))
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
    private static func healthSnapshot(
        askPermission: Bool,
        chosen: [String],
        cursor: String,
        workoutsSinceMs: Int64,
        daysBack: Int
    ) async -> (grant: Centraid_Core_V1_FollowGrant, inputJSON: String) {
        guard HKHealthStore.isHealthDataAvailable() else { return (.unavailable, "") }
        let health = HKHealthStore()
        let workoutType = HKObjectType.workoutType()
        let metrics: [(String, HKQuantityTypeIdentifier, HKUnit, HKStatisticsOptions)] = [
            ("steps", .stepCount, .count(), .cumulativeSum),
            ("active_energy_kcal", .activeEnergyBurned, .kilocalorie(), .cumulativeSum),
            ("exercise_min", .appleExerciseTime, .minute(), .cumulativeSum),
            ("resting_hr_bpm", .restingHeartRate, HKUnit.count().unitDivided(by: .minute()), .discreteAverage),
        ]
        let allowed = chosen.isEmpty ? Set(metrics.map(\.0) + ["weight_kg"]) : Set(chosen)
        let selectedMetrics = metrics.filter { allowed.contains($0.0) }
        let weightType = allowed.contains("weight_kg") ? HKObjectType.quantityType(forIdentifier: .bodyMass) : nil
        let quantityTypes = selectedMetrics.compactMap { HKObjectType.quantityType(forIdentifier: $0.1) } + [weightType].compactMap { $0 }
        var readTypes = Set<HKObjectType>([workoutType] + quantityTypes)
        if allowed.contains("sleep_min"), let sleep = HKObjectType.categoryType(forIdentifier: .sleepAnalysis) { readTypes.insert(sleep) }
        if askPermission {
            let authorized: Bool = await withCheckedContinuation { continuation in
                health.requestAuthorization(toShare: [], read: readTypes) { success, error in
                    continuation.resume(returning: success && error == nil)
                }
            }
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
        let workouts: [[String: Any]] = (delta.0 as? [HKWorkout] ?? []).map { workout in
            var fields: [String: Any] = [
                "kind": Self.workoutKind(workout.workoutActivityType),
                "starts": iso.string(from: workout.startDate),
                "ends": iso.string(from: workout.endDate),
                "recorded_by": workout.sourceRevision.source.name,
                "moving_s": Int(workout.duration.rounded()),
            ]
            if let distance = workout.totalDistance { fields["distance_m"] = distance.doubleValue(for: .meter()) }
            if let energy = workout.totalEnergyBurned { fields["energy_kcal"] = energy.doubleValue(for: .kilocalorie()) }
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
            metrics: selectedMetrics,
            includeSleep: allowed.contains("sleep_min"),
            includeWeight: allowed.contains("weight_kg"),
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

    private static func healthReadings(
        _ health: HKHealthStore,
        metrics: [(String, HKQuantityTypeIdentifier, HKUnit, HKStatisticsOptions)],
        includeSleep: Bool,
        includeWeight: Bool,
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
        for (metric, identifier, unit, option) in metrics {
            guard let type = HKObjectType.quantityType(forIdentifier: identifier) else { continue }
            let predicate = HKQuery.predicateForSamples(withStart: start, end: nil, options: .strictStartDate)
            let values: [HKStatistics]? = await withCheckedContinuation { continuation in
                let query = HKStatisticsCollectionQuery(
                    quantityType: type,
                    quantitySamplePredicate: predicate,
                    options: option,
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
                let quantity = option == .cumulativeSum ? statistic.sumQuantity() : statistic.averageQuantity()
                guard let quantity else { continue }
                days.append(["day": dateFormatter.string(from: statistic.startDate), "metric": metric, "value": quantity.doubleValue(for: unit)])
            }
        }
        if includeSleep, let sleepType = HKObjectType.categoryType(forIdentifier: .sleepAnalysis) {
            let predicate = HKQuery.predicateForSamples(withStart: start, end: nil, options: .strictStartDate)
            let samples: [HKCategorySample]? = await withCheckedContinuation { continuation in
                let query = HKSampleQuery(sampleType: sleepType, predicate: predicate, limit: HKObjectQueryNoLimit, sortDescriptors: nil) { _, samples, error in
                    continuation.resume(returning: error == nil ? samples as? [HKCategorySample] : nil)
                }
                health.execute(query)
            }
            guard let samples else { return nil }
            var totals: [String: TimeInterval] = [:]
            for sample in samples where [
                HKCategoryValueSleepAnalysis.asleep.rawValue,
                HKCategoryValueSleepAnalysis.asleepUnspecified.rawValue,
                HKCategoryValueSleepAnalysis.asleepCore.rawValue,
                HKCategoryValueSleepAnalysis.asleepDeep.rawValue,
                HKCategoryValueSleepAnalysis.asleepREM.rawValue,
            ].contains(sample.value) {
                let day = dateFormatter.string(from: sample.endDate)
                totals[day, default: 0] += sample.endDate.timeIntervalSince(sample.startDate)
            }
            for (day, seconds) in totals {
                days.append(["day": day, "metric": "sleep_min", "value": seconds / 60])
            }
        }
        if includeWeight, let weightType = HKObjectType.quantityType(forIdentifier: .bodyMass) {
            let predicate = HKQuery.predicateForSamples(withStart: start, end: nil, options: .strictStartDate)
            let samples: [HKQuantitySample]? = await withCheckedContinuation { continuation in
                let query = HKSampleQuery(sampleType: weightType, predicate: predicate, limit: HKObjectQueryNoLimit, sortDescriptors: nil) { _, samples, error in
                    continuation.resume(returning: error == nil ? samples as? [HKQuantitySample] : nil)
                }
                health.execute(query)
            }
            guard let samples else { return nil }
            for sample in samples {
                records.append([
                    "external_id": sample.uuid.uuidString,
                    "fields": ["metric": "weight_kg", "at": ISO8601DateFormatter().string(from: sample.startDate), "value": sample.quantity.doubleValue(for: .gramUnit(with: .kilo))],
                ])
            }
        }
        return (days, records)
    }

    private static func workoutKind(_ type: HKWorkoutActivityType) -> String {
        switch type {
        case .walking: return "walking"
        case .running: return "running"
        case .cycling: return "cycling"
        case .swimming: return "swimming"
        case .hiking: return "hiking"
        case .yoga: return "yoga"
        case .traditionalStrengthTraining, .functionalStrengthTraining: return "strength"
        default: return "workout-\(type.rawValue)"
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

    static func ownerCheckOutcome(available: Bool, errorCode: Int?, passed: Bool) -> Centraid_Core_V1_ShellEffectResult.OneOf_Outcome {
        var owner = Centraid_Core_V1_ShellOwner()
        if !available {
            if errorCode == LAError.passcodeNotSet.rawValue {
                owner.noPasscode = true
                return .owner(owner)
            }
            var failed = Centraid_Core_V1_ShellFailed()
            failed.grant = .unavailable
            failed.reason = EffectReason.unavailable
            return .failed(failed)
        }
        if passed {
            owner.passed = true
            return .owner(owner)
        }
        if let errorCode, [LAError.userCancel.rawValue, LAError.systemCancel.rawValue, LAError.appCancel.rawValue].contains(errorCode) {
            owner.cancelled = true
            return .owner(owner)
        }
        if errorCode == LAError.passcodeNotSet.rawValue {
            owner.noPasscode = true
            return .owner(owner)
        }
        if errorCode == LAError.authenticationFailed.rawValue {
            return .owner(owner) // The OS denied the owner's check.
        }
        var failed = Centraid_Core_V1_ShellFailed()
        failed.grant = .unavailable
        failed.reason = EffectReason.unavailable
        return .failed(failed)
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

    private static func followGrant(_ status: CNAuthorizationStatus) -> Centraid_Core_V1_FollowGrant {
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

            let outcome: Result<Void, Error> = await withCheckedContinuation { continuation in
                PHPhotoLibrary.shared().performChanges({
                    PHAssetChangeRequest.deleteAssets(current)
                }) { success, error in
                    if success {
                        continuation.resume(returning: .success(()))
                    } else {
                        continuation.resume(returning: .failure(error ?? NSError(domain: "Photos", code: 0)))
                    }
                }
            }
            if case .failure(let error) = outcome {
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

    private static func frontController() -> UIViewController? {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            .first { $0.activationState == .foregroundActive }
        var controller = scene?.windows.first(where: \.isKeyWindow)?.rootViewController
        while let next = controller?.presentedViewController { controller = next }
        return controller
    }

    func apply(_ shown: Centraid_Core_V1_RoomShown) {
        guard !shown.room.secure || shown.secureEpoch >= secureEpochFloor else { return }
        if shown.room.secure,
           let floor = secureRevisionFloorByInstance[shown.instance],
           shown.revision <= floor { return }
        if shown.revision > 0 {
            guard shown.revision > (roomRevisionByInstance[shown.instance] ?? 0) else { return }
            roomRevisionByInstance[shown.instance] = shown.revision
        }
        secureEpochFloor = max(secureEpochFloor, shown.secureEpoch)
        let tab = shown.tab.isEmpty ? activeTab : shown.tab
        if tab == RustScreens.chatTab, chatRoomsShown.insert(shown.instance).inserted { onChatRoomShown?() }
        let maskInactiveReload = shown.room.secure
            && shown.transition == .reload
            && !isVisiblePresentation(instance: shown.instance, tab: tab)
        lastTransition = shown.transition

        if shown.transition != .reload {
            cancelOwnerCheck()
            if tab != activeTab { maskSecureRooms(in: activeTab) }
            switch shown.transition {
            case .push:
                maskCoveredSecureRooms(in: tab, keeping: shown.instance)
                if sheet?.room.secure == true, sheet?.instance != shown.instance { maskSecurePresentation(&sheet) }
                if stage?.room.secure == true, stage?.instance != shown.instance { maskSecurePresentation(&stage) }
            case .pop:
                maskCoveredSecureRooms(in: tab, keeping: shown.instance)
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
            } else if var stack = stacks[tab],
                      stack.contains(where: { $0.instance == shown.instance }) || Int(shown.depth) <= stack.count + 1 {
                let depth = max(Int(shown.depth), 1)
                stack = Array(stack.prefix(depth - 1)) + [value]
                stacks[tab] = stack
            }
        case .push:
            activeTab = tab
            if shown.room.kind == .sheet {
                sheet = shown
            } else if shown.room.kind == .stage {
                stage = shown
            } else {
                var stack = stacks[tab] ?? []
                if let idx = stack.lastIndex(where: { $0.instance == shown.instance }) {
                    stack[idx] = shown
                } else {
                    stack.append(shown)
                }
                stacks[tab] = stack
            }

        case .pop where shown.room.kind == .sheet:
            activeTab = tab
            sheet = shown

        case .pop where shown.room.kind == .stage:
            activeTab = tab
            stage = shown

        case .pop:
            activeTab = tab
            if sheet != nil {
                sheet = nil
            }
            if stage != nil {
                stage = nil
            }
            var stack = stacks[tab] ?? []
            let targetDepth = max(Int(shown.depth), 1)
            if stack.count > targetDepth {
                stack = Array(stack.prefix(targetDepth))
            }
            if stack.isEmpty {
                stack = [shown]
            } else {
                stack[stack.count - 1] = shown
            }
            stacks[tab] = stack

        case .replace, .unspecified, .UNRECOGNIZED:
            activeTab = tab
            sheet = nil
            stage = nil
            stacks[tab] = [shown]
        }
    }

    private func maskSecurePresentation(_ presentation: inout Centraid_Core_V1_RoomShown?) {
        guard let shown = presentation, shown.room.secure else { return }
        recordSecureRevisionFloor(for: shown)
        presentation = Self.maskSecureRoom(shown)
    }

    private func maskCoveredSecureRooms(in tab: String, keeping instance: UInt64) {
        guard var stack = stacks[tab] else { return }
        for index in stack.indices where stack[index].room.secure && stack[index].instance != instance {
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

    private func isVisiblePresentation(instance: UInt64, tab: String) -> Bool {
        guard tab == activeTab else { return false }
        if let stage { return stage.instance == instance }
        if let sheet { return sheet.instance == instance }
        return stacks[tab]?.last?.instance == instance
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
        case .share?: return false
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
        case .ownerCheck?, .clipboardCopy?, .share?: return false
        default: return true
        }
    }
}
