import CoreLocation
import Foundation
import UserNotifications
import XCTest

@testable import CentraidApp

/// THE ONE FIXTURE BOTH SHELLS READ (`contracts/notify/reconcile-cases.json`, #1188): each case is a
/// set from Rust, the explicit withdrawals, what the OS holds pending and delivered, and the plan
/// that follows. The Android shell's `NotifyPlanTest` reads the same file.
final class NotificationPlanTests: XCTestCase {
    func testOnlyFloatingAlertsKeepTheSameLocalTimeAfterTravel() throws {
        var device = Calendar(identifier: .gregorian)
        device.timeZone = try XCTUnwrap(TimeZone(identifier: "Asia/Kolkata"))
        let wall = DateComponents(year: 2030, month: 4, day: 12, hour: 22, minute: 19)
        let instant = try XCTUnwrap(device.date(from: wall))
        let now = instant.addingTimeInterval(-3600)
        var item = Centraid_Core_V1_PendingNotification()
        item.notificationID = "travel"
        item.zone = device.timeZone.identifier
        item.fireLocal = "2030-04-12T22:19"
        item.fireAtMs = Int64(instant.timeIntervalSince1970 * 1000)

        let fixed = try XCTUnwrap(Notifications.request(item, now: now)?.trigger as? UNCalendarNotificationTrigger)
        item.followsDeviceZone = true
        let floating = try XCTUnwrap(Notifications.request(item, now: now)?.trigger as? UNCalendarNotificationTrigger)
        XCTAssertEqual(fixed.dateComponents.timeZone, device.timeZone)
        XCTAssertNil(floating.dateComponents.timeZone)
        XCTAssertEqual(device.date(from: floating.dateComponents), instant)

        device.timeZone = try XCTUnwrap(TimeZone(identifier: "Asia/Dubai"))
        XCTAssertEqual(device.date(from: fixed.dateComponents), instant)
        XCTAssertEqual(device.date(from: floating.dateComponents), device.date(from: wall))
        XCTAssertNotEqual(device.date(from: floating.dateComponents), instant)
    }

    func testChangingZonePolicyDoesNotReschedulePastAlertsOrDelayReceipts() throws {
        let now = Date(timeIntervalSince1970: 60)
        var item = Centraid_Core_V1_PendingNotification()
        item.notificationID = "past"
        item.fireAtMs = 60_000
        item.fireLocal = "1970-01-01T00:01"
        item.zone = "UTC"
        for follows in [false, true] {
            item.followsDeviceZone = follows
            item.immediate = false
            XCTAssertNil(Notifications.request(item, now: now))
            item.immediate = true
            let receipt = try XCTUnwrap(Notifications.request(item, now: now))
            XCTAssertNil(receipt.trigger)
        }
    }

    func testAPlaceIsWatchedOnTheWayInOrOutForAsLongAsItIsWanted() throws {
        for leave in [false, true] {
            let item: Centraid_Core_V1_PendingNotification = .with {
                $0.notificationID = "market"
                $0.place = .with { $0.lat = 12.97; $0.lon = 77.59; $0.radiusM = 150; $0.leave = leave }
            }
            let request = try XCTUnwrap(Notifications.request(item, now: Date()))
            let trigger = try XCTUnwrap(request.trigger as? UNLocationNotificationTrigger)
            let region = try XCTUnwrap(trigger.region as? CLCircularRegion)
            XCTAssertTrue(trigger.repeats)
            XCTAssertEqual([region.notifyOnEntry, region.notifyOnExit], [!leave, leave])
            XCTAssertEqual(region.radius, 150)
            XCTAssertEqual(region.center.latitude, 12.97)
        }
    }

    private func fixture() throws -> [String: Any] {
        // Tests/ -> iosApp -> mobile -> the repository root.
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let data = try Data(contentsOf: root.appendingPathComponent("contracts/notify/reconcile-cases.json"))
        return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    func testTheSharedFixtureHoldsOnThisShell() throws {
        let root = try fixture()
        let now = try XCTUnwrap(root["now_ms"] as? Int64)
        let cases = try XCTUnwrap(root["cases"] as? [[String: Any]])
        XCTAssertGreaterThanOrEqual(cases.count, 9)
        for entry in cases {
            let name = entry["name"] as? String ?? "?"
            let wanted = (entry["wanted"] as? [[String: Any]] ?? []).map { item -> Centraid_Core_V1_PendingNotification in
                var out = Centraid_Core_V1_PendingNotification()
                out.notificationID = item["id"] as? String ?? ""
                out.fireAtMs = (item["fire_at_ms"] as? NSNumber)?.int64Value ?? 0
                out.immediate = item["immediate"] as? Bool ?? false
                if item["place"] as? Bool == true { out.place = .init() }
                return out
            }
            let plan = NotificationPlan.reconcile(
                wanted: wanted,
                pending: entry["pending"] as? [String] ?? [],
                delivered: entry["showing"] as? [String] ?? [],
                nowMs: now,
                cancelDeliveredIDs: try XCTUnwrap(entry["cancel"] as? [String])
            )
            let expected = try XCTUnwrap(entry["plan"] as? [String: [String]], name)
            XCTAssertEqual(plan.removePending, expected["removePending"], name)
            XCTAssertEqual(plan.removeDelivered, expected["removeShowing"], name)
            XCTAssertEqual(plan.schedule.map(\.notificationID), expected["schedule"], name)
            XCTAssertEqual(plan.post.map(\.notificationID), expected["post"], name)
        }
    }

    func testADoseOffersTakenSkipAndSnoozeAndEachPressKeepsItsVerb() throws {
        var category = Centraid_Core_V1_NotificationCategory()
        category.categoryID = "alert.medicine"
        let pairs: [(Centraid_Core_V1_NotificationVerb, String)] = [(.done, "Taken"), (.skip, "Skip")]
        category.actions = pairs.map { verb, label in
            var action = Centraid_Core_V1_NotificationAction()
            action.verb = verb
            action.label = label
            return action
        }
        let built = try XCTUnwrap(Notifications.notificationCategories(from: [category]).first)
        XCTAssertEqual(built.actions.map(\.title), ["Taken", "Skip"])
        let verbs = built.actions.map { Notifications.verb(forActionIdentifier: $0.identifier) }
        XCTAssertEqual(verbs, [.done, .skip])
    }

    func testRetainedFiredCardSurvivesAnEmptyFutureAndLiveSet() {
        let plan = NotificationPlan.reconcile(
            wanted: [], pending: [], delivered: ["fired"], nowMs: 10_000
        )
        XCTAssertTrue(plan.removeDelivered.isEmpty)
    }

    func testExplicitChangedSourceWithdrawalWinsEvenWhenTheNextAlarmUsesTheSameID() {
        let wanted: Centraid_Core_V1_PendingNotification = .with {
            $0.notificationID = "edited"; $0.fireAtMs = 20_000
        }
        let plan = NotificationPlan.reconcile(
            wanted: [wanted], pending: [],
            delivered: ["edited", "unrelated"], nowMs: 10_000,
            cancelDeliveredIDs: ["edited"]
        )
        XCTAssertEqual(plan.removeDelivered, ["edited"])
        XCTAssertEqual(plan.schedule.map(\.notificationID), ["edited"])
    }

    func testAnExplicitWithdrawalDoesNotDependOnAnOSInventoryRace() {
        let plan = NotificationPlan.reconcile(
            wanted: [], pending: [], delivered: [], nowMs: 10_000,
            cancelDeliveredIDs: ["obsolete"]
        )
        XCTAssertEqual(plan.removeDelivered, ["obsolete"])
    }

    func testDismissedImmediateReceiptIsNotPostedAgainAndExpiryDropsItsHistory() {
        let first = NotificationPlan.rememberedImmediates(current: ["receipt"], previous: [], delivered: ["receipt"])
        XCTAssertEqual(first, ["receipt"])
        let afterDismissAndRestart = NotificationPlan.rememberedImmediates(
            current: ["receipt"], previous: first, delivered: []
        )
        XCTAssertEqual(afterDismissAndRestart, ["receipt"])
        XCTAssertTrue(NotificationPlan.rememberedImmediates(current: [], previous: afterDismissAndRestart, delivered: []).isEmpty)
        XCTAssertTrue(NotificationPlan.rememberedImmediates(current: ["next"], previous: afterDismissAndRestart, delivered: []).isEmpty)
    }
}
