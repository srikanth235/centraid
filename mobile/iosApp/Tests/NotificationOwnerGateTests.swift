import Foundation
import XCTest

@testable import CentraidApp

@MainActor
final class NotificationOwnerGateTests: XCTestCase {
    func testVaultSwitchInvalidatesDelayedInventoryAndKeepsSameIDOwnedByNewVault() async {
        let gate = NotificationOwnerGate(activeOwner: "vault-A")
        let backend = DelayedNotificationBackend(requests: ["same-id": "vault-B"])
        backend.holdNextInventory = true

        let schedule = Task { @MainActor in
            _ = await Notifications.schedule(makeSchedule(owner: "vault-A"), gate: gate, backend: backend)
        }

        await backend.waitForInventory()
        let transition = Task { @MainActor in
            await Notifications.transitionActiveOwner(
                to: "vault-B",
                gate: gate,
                backend: backend,
                persist: { _ in backend.signalTransitionStarted() }
            )
        }
        await backend.waitForTransitionCount(1)
        XCTAssertEqual(gate.activeOwner, "vault-B")
        backend.releaseInventory()
        await schedule.value
        await transition.value

        let requests = backend.snapshot()
        XCTAssertEqual(requests, ["same-id": "vault-B"])
    }

    func testVaultSwitchDuringDelayedPostRemovesOnlyTheOldOwnersLateRequest() async {
        let gate = NotificationOwnerGate(activeOwner: "vault-A")
        let backend = DelayedNotificationBackend(requests: ["same-id": "vault-B"])
        backend.holdNextPost = true

        let schedule = Task { @MainActor in
            _ = await Notifications.schedule(makeSchedule(owner: "vault-A", immediateID: "late-A"), gate: gate, backend: backend)
        }

        await backend.waitForPost()
        let transition = Task { @MainActor in
            await Notifications.transitionActiveOwner(
                to: "vault-B",
                gate: gate,
                backend: backend,
                persist: { _ in backend.signalTransitionStarted() }
            )
        }
        await backend.waitForTransitionCount(1)
        XCTAssertEqual(gate.activeOwner, "vault-B")
        backend.releasePost()
        await schedule.value
        await transition.value

        let requests = backend.snapshot()
        XCTAssertEqual(requests, ["same-id": "vault-B"])
    }

    func testClearingTheActiveVaultInvalidatesItsTicketAndRemovesItsNotifications() async throws {
        let gate = NotificationOwnerGate(activeOwner: "vault-A")
        let oldTicket = try XCTUnwrap(gate.ticket(for: "vault-A"))
        let backend = DelayedNotificationBackend(requests: ["old": "vault-A", "legacy": ""])
        await Notifications.transitionActiveOwner(to: nil, gate: gate, backend: backend)
        XCTAssertNil(gate.activeOwner)
        XCTAssertFalse(gate.isCurrent(oldTicket))
        XCTAssertNil(gate.ticket(for: "vault-A"))
        let requests = backend.snapshot()
        XCTAssertTrue(requests.isEmpty)
    }

    func testAnOldScheduleCannotDeleteTheSameOwnersNotificationAfterAnAwayAndBackSwitch() async throws {
        let gate = NotificationOwnerGate(activeOwner: "vault-A")
        let staleTicket = try XCTUnwrap(gate.ticket(for: "vault-A"))
        let backend = DelayedNotificationBackend(requests: ["same-id": "vault-A"])
        backend.holdNextInventory = true
        let first = Task { @MainActor in
            await Notifications.transitionActiveOwner(
                to: "vault-B",
                gate: gate,
                backend: backend,
                persist: { _ in backend.signalTransitionStarted() }
            )
        }
        await backend.waitForInventory()
        let second = Task { @MainActor in
            await Notifications.transitionActiveOwner(
                to: "vault-A",
                gate: gate,
                backend: backend,
                persist: { _ in backend.signalTransitionStarted() }
            )
        }
        await backend.waitForTransitionCount(2)
        XCTAssertEqual(gate.activeOwner, "vault-A")
        backend.releaseInventory()
        await first.value
        await second.value
        XCTAssertFalse(gate.isCurrent(staleTicket))
        let requests = backend.snapshot()
        XCTAssertEqual(requests, ["same-id": "vault-A"])
    }

    func testFailedImmediatePostStaysEligibleForTheNextRealSchedule() async {
        let gate = NotificationOwnerGate(activeOwner: "vault-A")
        let backend = DelayedNotificationBackend(requests: [:])
        backend.postFailuresRemaining = 1
        let set = makeSchedule(owner: "vault-A", immediateID: "receipt")

        _ = await Notifications.schedule(set, gate: gate, backend: backend)
        XCTAssertFalse(backend.rememberedImmediates(owner: "vault-A").contains("receipt"))
        _ = await Notifications.schedule(set, gate: gate, backend: backend)

        XCTAssertEqual(backend.postAttempts, 2)
        XCTAssertTrue(backend.rememberedImmediates(owner: "vault-A").contains("receipt"))
    }

    func testAPlaceAlreadyWatchedIsLeftAloneUntilItsWordsChange() async {
        let gate = NotificationOwnerGate(activeOwner: "vault-A")
        let backend = DelayedNotificationBackend(requests: [:])
        var schedule = Centraid_Core_V1_ScheduleNotifications.with {
            $0.ownerVaultID = "vault-A"
            $0.all = [.with {
                $0.notificationID = "market"
                $0.ownerVaultID = "vault-A"
                $0.title = "Buy milk"
                $0.place = .with { $0.radiusM = 150 }
            }]
        }
        for _ in 0..<2 { _ = await Notifications.schedule(schedule, gate: gate, backend: backend) }
        XCTAssertEqual(backend.postAttempts, 1)
        schedule.all[0].title = "Buy oat milk"
        let answer = await Notifications.schedule(schedule, gate: gate, backend: backend)
        XCTAssertEqual(backend.postAttempts, 2)
        XCTAssertEqual(answer.location, .granted)
    }

    func testOnlyTypedUnpairedLaunchClearsThePersistedOwnerSchedule() async throws {
        // The test host may also establish its real notification owner during launch.
        let suite = "NotificationOwnerGateTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let activeOwnerKey = "centraid.notification.active-vault"
        for outcome in [NotifyLaunchTestCore.Outcome.unpaired, .noChange, .transport] {
            let gate = NotificationOwnerGate(activeOwner: "vault-A")
            let backend = DelayedNotificationBackend(requests: ["same-id": "vault-A"])
            defaults.set("vault-A", forKey: activeOwnerKey)
            var request = Centraid_Core_V1_NotifyRequest()
            request.kind = .launched(.init())

            _ = await Notifications.applyNotify(
                request,
                core: NotifyLaunchTestCore(outcome: outcome),
                gate: gate,
                backend: backend,
                defaults: defaults
            )

            if outcome == .unpaired {
                XCTAssertNil(gate.activeOwner)
                XCTAssertTrue(backend.snapshot().isEmpty)
                XCTAssertNil(defaults.string(forKey: activeOwnerKey))
            } else {
                XCTAssertEqual(gate.activeOwner, "vault-A")
                XCTAssertEqual(backend.snapshot(), ["same-id": "vault-A"])
                XCTAssertEqual(defaults.string(forKey: activeOwnerKey), "vault-A")
            }
        }
    }

    private func makeSchedule(owner: String, immediateID: String? = nil) -> Centraid_Core_V1_ScheduleNotifications {
        .with {
            $0.ownerVaultID = owner
            if let immediateID {
                $0.all = [.with {
                    $0.notificationID = immediateID
                    $0.ownerVaultID = owner
                    $0.immediate = true
                }]
            }
        }
    }
}

private actor NotifyLaunchTestCore: ScreenCore {
    enum Outcome: Equatable {
        case unpaired
        case noChange
        case transport
    }

    nonisolated let updates = AsyncStream<Centraid_Core_V1_ScreenUpdate> { $0.finish() }
    private let outcome: Outcome

    init(outcome: Outcome) {
        self.outcome = outcome
    }

    func call(_ request: Centraid_Core_V1_Request) async throws -> Centraid_Core_V1_Response {
        guard case .notify(let notifyRequest)? = request.kind,
              case .launched? = notifyRequest.kind else { return .init() }
        switch outcome {
        case .unpaired:
            throw Core.Failure.refused(.with { $0.code = .rebootstrapRequired })
        case .transport:
            throw TestTransportFailure.failed
        case .noChange:
            return .with { $0.kind = .notify(.init()) }
        }
    }

    func call(_ request: Centraid_Core_V1_Request, lane: Core.Lane) async throws -> Centraid_Core_V1_Response {
        try await call(request)
    }

    private enum TestTransportFailure: Error { case failed }
}

@MainActor
private final class DelayedNotificationBackend: NotificationScheduleBackend {
    private var requests: [String: String]
    private var words: [String: [String]] = [:]
    var holdNextInventory = false
    var holdNextPost = false
    private var inventoryStarted: CheckedContinuation<Void, Never>?
    private var inventoryResult: CheckedContinuation<[String: String], Never>?
    private var postStarted: CheckedContinuation<Void, Never>?
    private var postResult: CheckedContinuation<Void, Never>?
    private var transitionCount = 0
    private var transitionWaiters: [(Int, CheckedContinuation<Void, Never>)] = []
    var postFailuresRemaining = 0
    private(set) var postAttempts = 0
    private var remembered: [String: Set<String>] = [:]

    init(requests: [String: String]) {
        self.requests = requests
    }

    func permissionState() async -> NotificationPermissionState { .granted }

    func requestPermission() async -> Bool { true }

    func locationAccess() async -> Centraid_Core_V1_LocationAccess { .granted }

    func setCategories(_: [Centraid_Core_V1_NotificationCategory]) {}

    func pending() async -> [NotificationOSRecord] {
        if !holdNextInventory { return records() }
        holdNextInventory = false
        let snapshot: [String: String] = await withCheckedContinuation { continuation in
            inventoryResult = continuation
            inventoryStarted?.resume()
            inventoryStarted = nil
        }
        return snapshot.map { NotificationOSRecord(id: $0.key, ownerVaultID: $0.value, sourceFingerprint: "") }
    }

    func waitForInventory() async {
        if inventoryResult != nil { return }
        await withCheckedContinuation { inventoryStarted = $0 }
    }

    func releaseInventory() {
        inventoryResult?.resume(returning: requests)
        inventoryResult = nil
    }

    func delivered() async -> [NotificationOSRecord] { [] }

    func removePending(_ ids: [String]) {
        for id in ids { requests.removeValue(forKey: id) }
    }

    func removeDelivered(_: [String]) {}

    func add(_ item: Centraid_Core_V1_PendingNotification, now _: Date) async throws {
        postAttempts += 1
        if postFailuresRemaining > 0 {
            postFailuresRemaining -= 1
            throw PostFailure.failed
        }
        requests[item.notificationID] = item.ownerVaultID
        words[item.notificationID] = [item.title, item.body]
        guard holdNextPost else { return }
        holdNextPost = false
        await withCheckedContinuation { continuation in
            postResult = continuation
            postStarted?.resume()
            postStarted = nil
        }
    }

    func waitForPost() async {
        if postResult != nil { return }
        await withCheckedContinuation { postStarted = $0 }
    }

    func releasePost() {
        postResult?.resume()
        postResult = nil
    }

    func snapshot() -> [String: String] { requests }

    func rememberedImmediates(owner: String) -> Set<String> { remembered[owner, default: []] }

    func rememberImmediates(_ ids: Set<String>, owner: String) { remembered[owner] = ids }

    func signalTransitionStarted() {
        transitionCount += 1
        let ready = transitionWaiters.filter { $0.0 <= transitionCount }
        transitionWaiters.removeAll { $0.0 <= transitionCount }
        for (_, continuation) in ready { continuation.resume() }
    }

    func waitForTransitionCount(_ count: Int) async {
        if transitionCount >= count { return }
        await withCheckedContinuation { transitionWaiters.append((count, $0)) }
    }

    private func records() -> [NotificationOSRecord] {
        requests.map {
            NotificationOSRecord(id: $0.key, ownerVaultID: $0.value, sourceFingerprint: "", words: words[$0.key] ?? [])
        }
    }

    private enum PostFailure: Error { case failed }
}
