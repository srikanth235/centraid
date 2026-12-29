import CoreLocation
import XCTest
@testable import CentraidApp

@MainActor
final class CurrentLocationRequestTests: XCTestCase {
    private final class Manager: CLLocationManager {
        var access = CLAuthorizationStatus.notDetermined
        var asks = 0
        var reads = 0
        var stops = 0
        var onRead: ((Manager) -> Void)?

        override var authorizationStatus: CLAuthorizationStatus { access }
        var accuracy = CLAccuracyAuthorization.fullAccuracy
        override var accuracyAuthorization: CLAccuracyAuthorization { accuracy }

        override func requestWhenInUseAuthorization() {
            asks += 1
            access = .authorizedWhenInUse
            delegate?.locationManagerDidChangeAuthorization?(self)
        }

        override func requestLocation() {
            reads += 1
            onRead?(self)
        }

        override func stopUpdatingLocation() { stops += 1 }

        func returnLocation() {
            let fix = CLLocation(latitude: 12.9, longitude: 77.6)
            delegate?.locationManager?(self, didUpdateLocations: [fix])
        }
    }

    private func perform(
        _ purpose: CurrentLocationRequest.Purpose,
        _ manager: Manager,
        enabled: Bool = true,
        foreground: @escaping () -> Bool = { true }
    ) async -> CurrentLocationRequest.Outcome {
        let request = CurrentLocationRequest(purpose, manager: manager, foreground: foreground)
        defer { request.cancel() }
        return await withCheckedContinuation { reply in
            request.start(servicesEnabled: { enabled }) { reply.resume(returning: $0) }
        }
    }

    func testOnlyConnectCanAskAndThePromptDoesNotReadAPosition() async {
        let manager = Manager()
        for purpose in [CurrentLocationRequest.Purpose.status, .read] {
            let reply = await perform(purpose, manager)
            XCTAssertEqual(reply, .grant(.with { $0.grant = .unspecified }))
        }
        XCTAssertEqual(manager.asks, 0)
        for purpose in [CurrentLocationRequest.Purpose.connect, .connect, .status] {
            let reply = await perform(purpose, manager)
            XCTAssertEqual(reply, .grant(.with { $0.grant = .granted }))
        }
        XCTAssertEqual(manager.asks, 1)
        XCTAssertEqual(manager.reads, 0)
    }

    func testDenialRestrictionsAndDisabledServicesNeverStartARead() async {
        let manager = Manager()
        for purpose in [CurrentLocationRequest.Purpose.status, .read, .connect] {
            manager.access = .notDetermined
            let disabled = await perform(purpose, manager, enabled: false)
            XCTAssertEqual(disabled, .grant(.with { $0.grant = .unavailable }))
            manager.access = .denied
            let denied = await perform(purpose, manager)
            XCTAssertEqual(denied, .grant(.with { $0.grant = .refused }))
            manager.access = .restricted
            let restricted = await perform(purpose, manager)
            XCTAssertEqual(restricted, .grant(.with { $0.grant = .restricted }))
        }
        XCTAssertEqual(manager.asks, 0)
        XCTAssertEqual(manager.reads, 0)
    }

    func testOneReducedAccuracyReadingAndNoReauthorizationAfterExpiry() async {
        let manager = Manager()
        manager.access = .authorizedWhenInUse
        manager.onRead = { $0.returnLocation() }
        let reply = await perform(.read, manager)
        guard case .position(let position) = reply else { return XCTFail("Expected a position") }
        XCTAssertEqual(position.latitude, 12.9)
        XCTAssertEqual(position.longitude, 77.6)
        XCTAssertEqual(manager.desiredAccuracy, kCLLocationAccuracyReduced)
        XCTAssertEqual(manager.stops, 1)
        XCTAssertNil(manager.delegate)
        manager.access = .notDetermined
        let expired = await perform(.read, manager)
        XCTAssertEqual(expired, .grant(.with { $0.grant = .unspecified }))
        XCTAssertEqual(manager.reads, 1)
        XCTAssertEqual(manager.asks, 0)
    }

    func testAPlaceIsReadToWithinMetresAndNeverAsks() async {
        let manager = Manager()
        let unasked = await perform(.precise, manager)
        XCTAssertEqual(unasked, .grant(.with { $0.grant = .unspecified }))
        manager.access = .authorizedWhenInUse
        manager.onRead = { $0.returnLocation() }
        let reply = await perform(.precise, manager)
        guard case .position = reply else { return XCTFail("Expected a position") }
        XCTAssertEqual(manager.desiredAccuracy, kCLLocationAccuracyNearestTenMeters)
        XCTAssertEqual(manager.stops, 1)
        XCTAssertEqual(manager.asks, 0)
    }

    func testAPlaceAlertNeedsServicesAccessAndThePreciseLocation() async {
        let manager = Manager()
        func access(on: Bool = true) async -> Centraid_Core_V1_LocationAccess {
            await CurrentLocationRequest.placeAccess(manager: manager, servicesEnabled: { on })
        }
        let unasked = await access()
        XCTAssertEqual(unasked, .notAsked)
        manager.access = .authorizedWhenInUse
        let precise = await access()
        XCTAssertEqual(precise, .granted)
        manager.accuracy = .reducedAccuracy
        let rough = await access()
        XCTAssertEqual(rough, .imprecise)
        manager.access = .denied
        let refused = await access()
        XCTAssertEqual(refused, .denied)
        let off = await access(on: false)
        XCTAssertEqual(off, .switchedOff)
    }

    func testRevocationOrLeavingTheForegroundDiscardsAnIncomingFix() async {
        let manager = Manager()
        manager.access = .authorizedWhenInUse
        manager.onRead = { provider in
            provider.access = .denied
            provider.returnLocation()
        }
        let revoked = await perform(.read, manager)
        XCTAssertEqual(revoked, .grant(.with { $0.grant = .refused }))
        manager.access = .authorizedWhenInUse
        manager.onRead = { $0.returnLocation() }
        let away = await perform(.read, manager, foreground: { manager.reads < 2 })
        XCTAssertEqual(away, .grant(.with { $0.grant = .cancelled }))
        let inactive = await perform(.read, manager, foreground: { false })
        XCTAssertEqual(inactive, away)
        XCTAssertEqual(manager.reads, 2)
    }

    func testFailureFinishesOnceEvenIfAPositionArrivesLater() async {
        let manager = Manager()
        manager.access = .authorizedWhenInUse
        manager.onRead = { provider in
            let error = NSError(domain: kCLErrorDomain, code: CLError.Code.locationUnknown.rawValue)
            provider.delegate?.locationManager?(provider, didFailWithError: error)
            provider.returnLocation()
        }
        let reply = await perform(.read, manager)
        XCTAssertEqual(reply, .failed(.with { $0.reason = EffectReason.unavailable }))
        XCTAssertNil(manager.delegate)
        XCTAssertEqual(manager.stops, 1)
    }

    func testCancellationPreventsAQueuedPromptAndAnswersOnce() {
        let manager = Manager()
        let request = CurrentLocationRequest(.connect, manager: manager, foreground: { true })
        var replies: [CurrentLocationRequest.Outcome] = []
        request.start(servicesEnabled: { true }) { replies.append($0) }
        request.cancel()
        request.cancel()
        XCTAssertEqual(replies, [.grant(.with { $0.grant = .cancelled })])
        XCTAssertEqual(manager.asks, 0)
    }

    func testOnlyFreshValidFixesCarryTheirMeasurementTime() {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        func fix(_ age: TimeInterval, accuracy: Double = 500, lat: Double = 12.9, lon: Double = 77.6) -> Centraid_Core_V1_ShellPosition? {
            let point = CLLocation(
                coordinate: .init(latitude: lat, longitude: lon), altitude: 0,
                horizontalAccuracy: accuracy, verticalAccuracy: -1, timestamp: now.addingTimeInterval(-age)
            )
            return CurrentLocationRequest.position(point, now: now)
        }
        XCTAssertEqual(fix(60)?.measuredAtMs, 1_799_999_940_000)
        XCTAssertEqual(fix(1.25)?.accuracyM, 500)
        XCTAssertNil(fix(61))
        XCTAssertNil(fix(-1))
        XCTAssertNil(fix(0, accuracy: -1))
        XCTAssertNil(fix(0, accuracy: .infinity))
        XCTAssertNil(fix(0, lat: 91))
        XCTAssertNil(fix(0, lon: -181))
    }

    func testAppRequestsOnlyForegroundApproximateAccess() {
        let info = Bundle.main.infoDictionary ?? [:]
        XCTAssertNotNil(info["NSLocationWhenInUseUsageDescription"])
        XCTAssertEqual(info["NSLocationDefaultAccuracyReduced"] as? Bool, true)
        XCTAssertNil(info["NSLocationAlwaysAndWhenInUseUsageDescription"])
        XCTAssertFalse((info["UIBackgroundModes"] as? [String] ?? []).contains("location"))
    }
}
