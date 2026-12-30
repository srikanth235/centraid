import os

/// DEBUG-only mechanical startup phases. No notification IDs, words, keys or
/// payload/error descriptions are accepted by this diagnostic boundary.
enum NotificationStartupTrace {
    enum Phase: String, Sendable {
        case callbackEntered
        case callbackCompleted
        case shellModelTouchStarted
        case shellModelTouched
        case shellModelInitStarted
        case coreOpenStarted
        case coreOpenCompleted
        case coreAttachStarted
        case coreAttachCompleted
        case snapshotStarted
        case snapshotCompleted
        case storeWaitStarted
        case storeWaitCompleted
        case storePublished
        case answerWaitRegistered
        case notificationFactStarted
        case notificationFactCompleted
        case notificationScheduleStarted
        case notificationScheduleCompleted
        case matchingAnswerPerformed
        case answerReturned
        case callbackExpired
    }

    #if DEBUG
    private static let logger = Logger(subsystem: "org.centraid.Centraid", category: "NotificationStartup")
    #endif

    nonisolated static func mark(_ phase: Phase, count: Int = 0, succeeded: Bool = true) {
        #if DEBUG
        logger.notice("phase=\(phase.rawValue, privacy: .public) count=\(count, privacy: .public) success=\(succeeded, privacy: .public)")
        #endif
    }
}

#if os(iOS)
import CoreLocation
import Foundation
import UserNotifications

/// Serializes OS notification mutations while letting an owner transition invalidate an
/// in-flight schedule before it waits for that schedule's asynchronous OS calls to finish.
@MainActor
final class NotificationOwnerGate {
    struct Ticket: Equatable {
        let ownerVaultID: String
        let generation: UInt64
    }

    private(set) var activeOwner: String?
    private var generation: UInt64 = 0
    private var held = false
    private var waiters: [CheckedContinuation<Void, Never>] = []

    init(activeOwner: String? = nil) {
        self.activeOwner = activeOwner
    }

    func transition(to owner: String?) -> UInt64 {
        let normalized = owner.flatMap { $0.isEmpty ? nil : $0 }
        if activeOwner != normalized {
            generation &+= 1
            activeOwner = normalized
        }
        return generation
    }

    func ticket(for owner: String) -> Ticket? {
        guard !owner.isEmpty, activeOwner == owner else { return nil }
        return Ticket(ownerVaultID: owner, generation: generation)
    }

    func isCurrent(_ ticket: Ticket) -> Bool {
        ticket.ownerVaultID == activeOwner && ticket.generation == generation
    }

    func isCurrentOwner(_ owner: String?, generation: UInt64) -> Bool {
        let normalized = owner.flatMap { $0.isEmpty ? nil : $0 }
        return normalized == activeOwner && self.generation == generation
    }

    func isActive(_ owner: String) -> Bool {
        !owner.isEmpty && activeOwner == owner
    }

    func acquire() async {
        if !held {
            held = true
            return
        }
        await withCheckedContinuation { continuation in
            waiters.append(continuation)
        }
    }

    func release() {
        if waiters.isEmpty {
            held = false
        } else {
            waiters.removeFirst().resume()
        }
    }
}

enum NotificationPermissionState {
    case notDetermined
    case denied
    case granted
}

struct NotificationOSRecord: Equatable {
    let id: String
    let ownerVaultID: String
    let sourceFingerprint: String
    var words: [String] = []
}

@MainActor
protocol NotificationScheduleBackend {
    func permissionState() async -> NotificationPermissionState
    func requestPermission() async -> Bool
    func locationAccess() async -> Centraid_Core_V1_LocationAccess
    func setCategories(_ categories: [Centraid_Core_V1_NotificationCategory])
    func pending() async -> [NotificationOSRecord]
    func delivered() async -> [NotificationOSRecord]
    func removePending(_ ids: [String])
    func removeDelivered(_ ids: [String])
    func add(_ item: Centraid_Core_V1_PendingNotification, now: Date) async throws
    func rememberedImmediates(owner: String) -> Set<String>
    func rememberImmediates(_ ids: Set<String>, owner: String)
}

enum Notifications {
    private static let idKey = "notification_id"
    private static let fingerprintKey = "notification_source_fingerprint"
    private static let entityIDKey = "notification_entity_id"
    private static let reminderIDKey = "notification_reminder_id"
    private static let channelIDKey = "notification_channel_id"
    private static let openURLKey = "notification_open_url"
    private static let ownerVaultIDKey = "owner_vault_id"
    private static let immediatesKey = "centraid.notification.immediates"
    private static let activeOwnerKey = "centraid.notification.active-vault"
    @MainActor static var widgetOwner: String? { ownerGate.activeOwner }
    @MainActor private static let ownerGate = NotificationOwnerGate(
        activeOwner: UserDefaults.standard.string(forKey: activeOwnerKey)
    )
    static let pendingCap: UInt32 = 64
    static let buttonCap: UInt32 = 4
    /// Core Location watches no more than this for one app.
    static let placeCap: UInt32 = 20
    static let doneActionID = "done"
    private static let snoozeActionPrefix = "snooze:"
    static let eventCategoryID = "alert.event"
    static let personCategoryID = "alert.person"
    static let lockerItemCategoryID = "alert.locker_item"

    @MainActor
    private struct UserNotificationBackend: NotificationScheduleBackend {
        private let center = UNUserNotificationCenter.current()

        func permissionState() async -> NotificationPermissionState {
            switch await center.notificationSettings().authorizationStatus {
            case .notDetermined: return .notDetermined
            case .denied: return .denied
            default: return .granted
            }
        }

        func requestPermission() async -> Bool {
            (try? await center.requestAuthorization(options: [.alert, .sound, .badge])) ?? false
        }

        func locationAccess() async -> Centraid_Core_V1_LocationAccess {
            await CurrentLocationRequest.placeAccess()
        }

        func setCategories(_ categories: [Centraid_Core_V1_NotificationCategory]) {
            center.setNotificationCategories(Set(Notifications.notificationCategories(from: categories)))
        }

        func pending() async -> [NotificationOSRecord] {
            await center.pendingNotificationRequests().map { request in
                NotificationOSRecord(
                    id: request.identifier,
                    ownerVaultID: request.content.userInfo[Notifications.ownerVaultIDKey] as? String ?? "",
                    sourceFingerprint: request.content.userInfo[Notifications.fingerprintKey] as? String ?? "",
                    words: [request.content.title, request.content.body]
                )
            }
        }

        func delivered() async -> [NotificationOSRecord] {
            await center.deliveredNotifications().map { notification in
                NotificationOSRecord(
                    id: notification.request.identifier,
                    ownerVaultID: notification.request.content.userInfo[Notifications.ownerVaultIDKey] as? String ?? "",
                    sourceFingerprint: notification.request.content.userInfo[Notifications.fingerprintKey] as? String ?? ""
                )
            }
        }

        func removePending(_ ids: [String]) {
            center.removePendingNotificationRequests(withIdentifiers: ids)
        }

        func removeDelivered(_ ids: [String]) {
            center.removeDeliveredNotifications(withIdentifiers: ids)
        }

        func add(_ item: Centraid_Core_V1_PendingNotification, now: Date) async throws {
            guard let request = Notifications.request(item, now: now) else { throw NotificationPostError.invalid }
            try await center.add(request)
        }

        func rememberedImmediates(owner: String) -> Set<String> {
            Set(UserDefaults.standard.stringArray(forKey: "\(Notifications.immediatesKey).\(owner)") ?? [])
        }

        func rememberImmediates(_ ids: Set<String>, owner: String) {
            UserDefaults.standard.set(ids.sorted(), forKey: "\(Notifications.immediatesKey).\(owner)")
        }
    }

    private enum NotificationPostError: Error {
        case invalid
    }

    /// Perform `ScheduleNotifications` through the same owner gate used by vault transitions.
    @MainActor static func schedule(_ schedule: Centraid_Core_V1_ScheduleNotifications) async -> Centraid_Core_V1_NotificationsScheduled {
        await Self.schedule(schedule, gate: ownerGate, backend: UserNotificationBackend())
    }

    /// The injectable production path; tests use a delayed OS backend to exercise the exact gate,
    /// inventory, post, and cleanup sequence without depending on notification authorization.
    @MainActor static func schedule(
        _ schedule: Centraid_Core_V1_ScheduleNotifications,
        gate: NotificationOwnerGate,
        backend: any NotificationScheduleBackend
    ) async -> Centraid_Core_V1_NotificationsScheduled {
        await gate.acquire()
        defer { gate.release() }

        var answer = Centraid_Core_V1_NotificationsScheduled()
        guard let ticket = gate.ticket(for: schedule.ownerVaultID) else { return answer }

        answer.location = await backend.locationAccess()
        guard gate.isCurrent(ticket) else { return answer }

        // PERMISSION IS ASKED ONLY WHEN IT IS FIRST NEEDED (`askPermission`), never otherwise.
        var status = await backend.permissionState()
        guard gate.isCurrent(ticket) else { return answer }
        if status == .notDetermined, schedule.askPermission {
            let granted = await backend.requestPermission()
            guard gate.isCurrent(ticket) else { return answer }
            status = granted ? .granted : .denied
        }
        switch status {
        case .notDetermined:
            // NOT ASKED, AND NOT ASKED NOW: schedule nothing, say nothing.
            answer.permission = .notAsked
            answer.held = 0
            return answer
        case .denied:
            // A QUIET STATE: only this vault's notifications are removed.
            let pending = await backend.pending()
            guard gate.isCurrent(ticket) else { return answer }
            let pendingIDs = pending.filter { $0.ownerVaultID == schedule.ownerVaultID }.map(\.id)
            backend.removePending(pendingIDs)
            let delivered = await backend.delivered()
            guard gate.isCurrent(ticket) else { return answer }
            let deliveredIDs = delivered
                .filter { $0.ownerVaultID == schedule.ownerVaultID }
                .map(\.id)
            backend.removeDelivered(deliveredIDs)
            answer.permission = .denied
            answer.held = 0
            return answer
        default:
            answer.permission = .granted
        }

        backend.setCategories(schedule.categories)

        let now = Date()
        let ownerVaultID = schedule.ownerVaultID
        let pendingRequests = await backend.pending()
        guard gate.isCurrent(ticket) else { return answer }
        let unboundPendingIDs = pendingRequests.filter { $0.ownerVaultID.isEmpty }.map(\.id)
        if !unboundPendingIDs.isEmpty {
            backend.removePending(unboundPendingIDs)
        }
        let ownedPendingIDs = pendingRequests
            .filter { $0.ownerVaultID == ownerVaultID }
            .map(\.id)
        let delivered = await backend.delivered()
        guard gate.isCurrent(ticket) else { return answer }
        let unboundDeliveredIDs = delivered.filter { $0.ownerVaultID.isEmpty }.map(\.id)
        if !unboundDeliveredIDs.isEmpty {
            backend.removeDelivered(unboundDeliveredIDs)
        }
        let ownedDeliveredIDs = Set(delivered
            .filter { $0.ownerVaultID == ownerVaultID }
            .map(\.id))
        let plan = NotificationPlan.reconcile(
            wanted: schedule.all,
            pending: ownedPendingIDs,
            delivered: Array(ownedDeliveredIDs),
            nowMs: Int64(now.timeIntervalSince1970 * 1000),
            cancelDeliveredIDs: schedule.cancelDeliveredIds
        )
        if !plan.removePending.isEmpty {
            backend.removePending(plan.removePending)
        }
        if !plan.removeDelivered.isEmpty {
            backend.removeDelivered(plan.removeDelivered)
        }

        // Only IDs are remembered: dismissing an Undo receipt must not resurrect it on
        // refresh or restart. A failed post remains eligible for a later reconciliation.
        let previousImmediates = backend.rememberedImmediates(owner: ownerVaultID)
        let currentImmediates = Set(schedule.all.filter(\.immediate).map(\.notificationID))
        var heldImmediates = NotificationPlan.rememberedImmediates(
            current: currentImmediates, previous: previousImmediates, delivered: ownedDeliveredIDs
        )
        // A place set again while the member is arriving loses that arrival, so one that stands is left.
        let standing = Dictionary(pendingRequests.map { ($0.id, $0.words) }, uniquingKeysWith: { $1 })
        for item in plan.schedule + plan.post {
            if item.immediate, heldImmediates.contains(item.notificationID) { continue }
            if item.hasPlace, standing[item.notificationID] == [item.title, item.body] { continue }
            var posted = false
            do {
                try await backend.add(item, now: now)
                posted = true
            } catch {
                // A failed post was never delivered: allow a subsequent reconciliation to retry.
            }
            guard gate.isCurrent(ticket) else {
                await removeOwnedRequests(ownerVaultID, gate: gate, backend: backend)
                return answer
            }
            if posted, item.immediate { heldImmediates.insert(item.notificationID) }
        }
        guard gate.isCurrent(ticket) else { return answer }
        backend.rememberImmediates(heldImmediates, owner: ownerVaultID)
        let finalPending = await backend.pending()
        guard gate.isCurrent(ticket) else { return answer }
        answer.held = UInt32(finalPending.filter {
            $0.ownerVaultID == ownerVaultID
        }.count)
        let finalDelivered = await backend.delivered()
        guard gate.isCurrent(ticket) else { return answer }
        answer.delivered = finalDelivered.filter {
            $0.ownerVaultID == ownerVaultID
        }.map { notification in
            .with {
                $0.notificationID = notification.id
                $0.sourceFingerprint = notification.sourceFingerprint
                $0.ownerVaultID = notification.ownerVaultID
            }
        }
        return answer
    }

    @MainActor
    private static func removeOwnedRequests(
        _ owner: String,
        gate: NotificationOwnerGate,
        backend: any NotificationScheduleBackend
    ) async {
        guard !owner.isEmpty, !gate.isActive(owner) else { return }
        let pending = await backend.pending()
        guard !gate.isActive(owner) else { return }
        let pendingIDs = pending
            .filter { $0.ownerVaultID == owner }
            .map(\.id)
        backend.removePending(pendingIDs)
        let delivered = await backend.delivered()
        guard !gate.isActive(owner) else { return }
        let deliveredIDs = delivered
            .filter { $0.ownerVaultID == owner }
            .map(\.id)
        backend.removeDelivered(deliveredIDs)
    }

    static func allowsDone(forCategoryID categoryID: String) -> Bool {
        switch categoryID {
        case eventCategoryID, personCategoryID, lockerItemCategoryID:
            return false
        default:
            return true
        }
    }

    static func actionIdentifier(for action: Centraid_Core_V1_NotificationAction) -> String {
        switch action.verb {
        case .done: return doneActionID
        case .snooze: return snoozeActionPrefix + action.snooze
        default: return String(action.verb.rawValue)
        }
    }

    static func verb(forActionIdentifier identifier: String) -> Centraid_Core_V1_NotificationVerb? {
        if identifier == UNNotificationDefaultActionIdentifier {
            return .open
        }
        if identifier == doneActionID {
            return .done
        }
        if identifier.hasPrefix(snoozeActionPrefix) {
            return .snooze
        }
        return Int(identifier).flatMap { Centraid_Core_V1_NotificationVerb(rawValue: $0) }
    }

    static func snooze(forActionIdentifier identifier: String) -> String {
        identifier.hasPrefix(snoozeActionPrefix) ? String(identifier.dropFirst(snoozeActionPrefix.count)) : ""
    }

    static func notificationCategories(
        from categories: [Centraid_Core_V1_NotificationCategory]
    ) -> [UNNotificationCategory] {
        categories.map(category).sorted { $0.identifier < $1.identifier }
    }

    private static func category(_ category: Centraid_Core_V1_NotificationCategory) -> UNNotificationCategory {
        // No `.foreground` and no `.authenticationRequired`: actions run in the background from the
        // lock screen without unlocking (#1188, NA4), and every write is reversible via Undo.
        let canDone = allowsDone(forCategoryID: category.categoryID)
        let actions = category.actions
            .filter { canDone || $0.verb != .done }
            .map { action in
                UNNotificationAction(
                    identifier: actionIdentifier(for: action),
                    title: action.label,
                    options: []
                )
            }
        return UNNotificationCategory(identifier: category.categoryID, actions: actions, intentIdentifiers: [], options: [])
    }

    /// One notification as a request, or nil when it is already past (and not a receipt).
    static func request(_ item: Centraid_Core_V1_PendingNotification, now: Date) -> UNNotificationRequest? {
        let content = UNMutableNotificationContent()
        content.title = item.title
        content.body = item.body
        content.categoryIdentifier = item.categoryID
        content.threadIdentifier = item.threadID
        content.sound = .default
        content.userInfo = [
            idKey: item.notificationID,
            fingerprintKey: item.sourceFingerprint,
            entityIDKey: item.entityID,
            reminderIDKey: item.reminderID,
            channelIDKey: item.channelID,
            openURLKey: item.openURL,
            ownerVaultIDKey: item.ownerVaultID,
        ]

        var trigger: UNNotificationTrigger?
        if item.hasPlace {
            trigger = placeTrigger(item)
        } else if !item.immediate {
            let fires = Date(timeIntervalSince1970: Double(item.fireAtMs) / 1000)
            guard fires > now, var parts = components(item.fireLocal) else { return nil }
            if !item.followsDeviceZone { parts.timeZone = TimeZone(identifier: item.zone) }
            trigger = UNCalendarNotificationTrigger(dateMatching: parts, repeats: false)
        }
        return UNNotificationRequest(identifier: item.notificationID, content: content, trigger: trigger)
    }

    private static func placeTrigger(_ item: Centraid_Core_V1_PendingNotification) -> UNNotificationTrigger {
        let center = CLLocationCoordinate2D(latitude: item.place.lat, longitude: item.place.lon)
        let region = CLCircularRegion(center: center, radius: item.place.radiusM, identifier: item.notificationID)
        region.notifyOnEntry = !item.place.leave
        region.notifyOnExit = item.place.leave
        return UNLocationNotificationTrigger(region: region, repeats: true)
    }

    /// `yyyy-MM-dd'T'HH:mm` as calendar components, or nil when it is not that.
    private static func components(_ local: String) -> DateComponents? {
        let halves = local.split(separator: "T", omittingEmptySubsequences: false)
        guard halves.count == 2 else { return nil }
        let date = halves[0].split(separator: "-").compactMap { Int($0) }
        let time = halves[1].split(separator: ":").compactMap { Int($0) }
        guard date.count == 3, time.count == 2 else { return nil }
        var parts = DateComponents()
        parts.year = date[0]
        parts.month = date[1]
        parts.day = date[2]
        parts.hour = time[0]
        parts.minute = time[1]
        return parts
    }

    /// WHAT THE MEMBER PRESSED, TO RUST: the id exactly as received, the verb as the number it
    /// arrived as. A tap on the notification itself is the default action and means open.
    /// A COLD LAUNCH FROM A NOTIFICATION has no store yet: opening the vaults is `ShellModel`'s
    /// (touched here), and the answer waits a bounded time for the store, as a background window does.
    @MainActor static func answered(
        id: String,
        action: String,
        entityID: String = "",
        reminderID: String = "",
        openURL: String = "",
        ownerVaultID: String = ""
    ) async {
        guard let verb = verb(forActionIdentifier: action) else { return }
        let deepLink = URL(string: openURL)
        let urlOwner = deepLink.flatMap { ShellModel.ownerVaultID(from: $0) }
        let pressOwner = ownerVaultID.isEmpty ? (urlOwner ?? "") : ownerVaultID
        let ownerMatchesURL = urlOwner == nil || ownerVaultID.isEmpty || urlOwner == ownerVaultID
        guard let press = await NotificationOutbox.add(
            notificationID: id,
            verb: verb.rawValue,
            entityID: entityID,
            reminderID: reminderID,
            snooze: snooze(forActionIdentifier: action),
            ownerVaultId: pressOwner
        ) else {
            NotificationStartupTrace.mark(.answerReturned, succeeded: false)
            return
        }
        NotificationStartupTrace.mark(.shellModelTouchStarted)
        _ = ShellModel.shared
        NotificationStartupTrace.mark(.shellModelTouched)
        NotificationStartupTrace.mark(.storeWaitStarted)
        guard let store = await BackgroundPasses.installed(within: BackgroundPasses.installWaitSeconds) else {
            NotificationStartupTrace.mark(.storeWaitCompleted, succeeded: false)
            return
        }
        NotificationStartupTrace.mark(.storeWaitCompleted)
        if let proto = press.proto() {
            let results = await sendPresses([proto], core: store.notifyCore)
            if verb == .open,
               let result = results.first(where: { $0.id == press.pressID }),
               (result.outcome == .applied || result.outcome == .already),
               ownerMatchesURL,
               !pressOwner.isEmpty,
               result.ownerVaultID == pressOwner,
               let deepLink,
               deepLink.scheme == "centraid",
               deepLink.host == "open" {
                ShellModel.shared.handleOpenURL(deepLink, ownerVaultID: pressOwner)
            }
        }
        let matched = await store.answerNotification(
            id: id,
            verb: verb,
            pressID: press.pressID,
            ownerVaultID: pressOwner
        )
        NotificationStartupTrace.mark(.answerReturned, succeeded: matched)
        if matched { await NotificationOutbox.remove(press.pressID) }
    }

    @MainActor static func launch(core: any ScreenCore) async {
        var launched = Centraid_Core_V1_NotifyLaunched()
        launched.pendingCap = ChatDeviceFacts.debugOverride.pendingCap ?? pendingCap
        launched.buttonCap = buttonCap
        launched.placeCap = placeCap
        launched.zone = TimeZone.current.identifier
        launched.locale = Locale.current.identifier
        var notifyReq = Centraid_Core_V1_NotifyRequest()
        notifyReq.kind = .launched(launched)
        await applyNotify(notifyReq, core: core)
    }

    @MainActor static func askPermission(core: any ScreenCore) async {
        var notifyReq = Centraid_Core_V1_NotifyRequest()
        notifyReq.kind = .askPermission(Centraid_Core_V1_NotifyAskPermission())
        await applyNotify(notifyReq, core: core)
    }

    @MainActor @discardableResult
    static func sendPresses(
        _ items: [Centraid_Core_V1_NotifyPress],
        core: any ScreenCore
    ) async -> [Centraid_Core_V1_NotifyPressResult] {
        guard !items.isEmpty else { return [] }
        var presses = Centraid_Core_V1_NotifyPresses()
        presses.items = items
        var notifyReq = Centraid_Core_V1_NotifyRequest()
        notifyReq.kind = .presses(presses)
        return await applyNotify(notifyReq, core: core)
    }

    @MainActor static func applyScheduleAndReport(_ set: Centraid_Core_V1_ScheduleNotifications, core: any ScreenCore) async {
        await applyScheduleAndReport(set, core: core, gate: ownerGate, backend: UserNotificationBackend())
    }

    @MainActor
    static func applyScheduleAndReport(
        _ set: Centraid_Core_V1_ScheduleNotifications,
        core: any ScreenCore,
        gate: NotificationOwnerGate,
        backend: any NotificationScheduleBackend
    ) async {
        guard let ticket = gate.ticket(for: set.ownerVaultID) else { return }
        let scheduled = await schedule(set, gate: gate, backend: backend)
        guard gate.isCurrent(ticket) else { return }
        var notifyReq = Centraid_Core_V1_NotifyRequest()
        notifyReq.kind = .scheduled(scheduled)
        var request = Centraid_Core_V1_Request()
        request.kind = .notify(notifyReq)
        _ = try? await core.call(request)
    }

    @MainActor @discardableResult
    private static func applyNotify(
        _ notifyReq: Centraid_Core_V1_NotifyRequest,
        core: any ScreenCore
    ) async -> [Centraid_Core_V1_NotifyPressResult] {
        await applyNotify(
            notifyReq, core: core, gate: ownerGate, backend: UserNotificationBackend(),
            cards: { WidgetSession.front($0) }
        )
    }

    @MainActor @discardableResult
    static func applyNotify(
        _ notifyReq: Centraid_Core_V1_NotifyRequest,
        core: any ScreenCore,
        gate: NotificationOwnerGate,
        backend: any NotificationScheduleBackend,
        defaults: UserDefaults = .standard,
        cards: (String?) -> Void = { _ in }
    ) async -> [Centraid_Core_V1_NotifyPressResult] {
        func persistOwner(_ owner: String?) {
            if gate === ownerGate, defaults.string(forKey: activeOwnerKey) != owner {
                TodayGlanceWriter.clear()
                HealthGlanceWriter.clear()
            }
            cards(owner)
            if let owner {
                defaults.set(owner, forKey: activeOwnerKey)
            } else {
                defaults.removeObject(forKey: activeOwnerKey)
            }
        }

        var request = Centraid_Core_V1_Request()
        request.kind = .notify(notifyReq)
        let response: Centraid_Core_V1_Response
        do {
            response = try await core.call(request)
        } catch let failure as Core.Failure {
            if case .launched? = notifyReq.kind,
               case .refused(let error) = failure,
               [.rebootstrapRequired, .noVault].contains(error.code) {
                await transitionActiveOwner(
                    to: nil,
                    gate: gate,
                    backend: backend,
                    persist: persistOwner
                )
            }
            return []
        } catch {
            return []
        }
        guard case .notify(let answer)? = response.kind else { return [] }
        for result in answer.results {
            switch result.outcome {
            case .applied, .already, .expired, .wrongVault:
                await NotificationOutbox.remove(result.id)
            case .refused, .unspecified, .UNRECOGNIZED:
                break
            }
        }
        if answer.hasSchedule {
            if case .launched? = notifyReq.kind {
                await transitionActiveOwner(
                    to: answer.schedule.ownerVaultID,
                    gate: gate,
                    backend: backend,
                    persist: persistOwner
                )
            }
            await applyScheduleAndReport(answer.schedule, core: core, gate: gate, backend: backend)
        }
        return answer.results
    }

    /// Shared by launch handling and the race tests: invalidation occurs before the first await,
    /// while inventory cleanup is serialized with scheduling through the same gate/backend path.
    @MainActor
    static func transitionActiveOwner(
        to owner: String?,
        gate: NotificationOwnerGate,
        backend: any NotificationScheduleBackend,
        persist: (String?) -> Void = { _ in }
    ) async {
        let normalizedOwner = owner.flatMap { $0.isEmpty ? nil : $0 }
        let generation = gate.transition(to: normalizedOwner)
        persist(normalizedOwner)
        await gate.acquire()
        defer { gate.release() }
        guard gate.isCurrentOwner(normalizedOwner, generation: generation) else { return }

        let pending = await backend.pending()
        guard gate.isCurrentOwner(normalizedOwner, generation: generation) else { return }
        let pendingToRemove = pending.filter { record in
            guard let normalizedOwner else { return true }
            return record.ownerVaultID != normalizedOwner
        }.map(\.id)
        backend.removePending(pendingToRemove)

        let delivered = await backend.delivered()
        guard gate.isCurrentOwner(normalizedOwner, generation: generation) else { return }
        let deliveredToRemove = delivered.filter { record in
            guard let normalizedOwner else { return true }
            return record.ownerVaultID != normalizedOwner
        }.map(\.id)
        backend.removeDelivered(deliveredToRemove)
    }

    @MainActor static func drain(_ store: ScreenStore) async {
        guard let pending = await NotificationOutbox.pending() else { return }
        let protoPresses = pending.compactMap { $0.proto() }
        if !protoPresses.isEmpty {
            _ = await sendPresses(protoPresses, core: store.notifyCore)
        }
        guard let remaining = await NotificationOutbox.pending() else { return }
        for press in remaining {
            guard let verb = Centraid_Core_V1_NotificationVerb(rawValue: press.verb) else {
                await NotificationOutbox.remove(press.pressID)
                continue
            }
            if await store.answerNotification(id: press.notificationID, verb: verb, pressID: press.pressID) {
                await NotificationOutbox.remove(press.pressID)
            }
        }
    }
}

/// THE CENTRE'S DELEGATE, SET AT LAUNCH (`CentraidAppDelegate`): it must exist before launch
/// finishes, or a notification that launched the app is never delivered.
final class NotificationDelegate: NSObject, UNUserNotificationCenterDelegate, Sendable {
    static let shared = NotificationDelegate()

    /// A notification that fires while the app is in front still shows, with its sound.
    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping @Sendable (UNNotificationPresentationOptions) -> Void
    ) {
        NotificationHandoff.perform(answer: {}) {
            completionHandler([.banner, .list, .sound])
        }
    }

    /// A button or a tap. The response is not Sendable: only its two strings cross.
    /// Use the explicit callback: the async delegate bridge can complete on a cooperative
    /// executor after an await, while UIKit's foreground response completion requires main.
    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping @Sendable () -> Void
    ) {
        NotificationStartupTrace.mark(.callbackEntered)
        let id = response.notification.request.identifier
        let action = response.actionIdentifier
        let userInfo = response.notification.request.content.userInfo
        let entityID = userInfo["notification_entity_id"] as? String ?? ""
        let reminderID = userInfo["notification_reminder_id"] as? String ?? ""
        let openURL = userInfo["notification_open_url"] as? String ?? ""
        let ownerVaultID = userInfo["owner_vault_id"] as? String ?? ""
        NotificationHandoff.perform(answer: {
            await Notifications.answered(
                id: id,
                action: action,
                entityID: entityID,
                reminderID: reminderID,
                openURL: openURL,
                ownerVaultID: ownerVaultID
            )
        }, completion: {
            NotificationStartupTrace.mark(.callbackCompleted)
            completionHandler()
        })
    }
}
/// Keep the OS callback alive through the answer and complete on main even after suspension.
/// The delegate can be called from a background queue; no notification object crosses it.
enum NotificationHandoff {
    @discardableResult
    static func perform(
        answer: @escaping @MainActor @Sendable () async -> Void,
        completion: @escaping @Sendable () -> Void
    ) -> Task<Void, Never> {
        Task { @MainActor in
            await answer()
            completion()
        }
    }
}
#endif
