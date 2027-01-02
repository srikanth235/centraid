import CoreLocation
import UIKit

@MainActor
final class CurrentLocationRequest: NSObject, @MainActor CLLocationManagerDelegate {
    enum Purpose { case status, connect, read, precise }
    typealias Outcome = Centraid_Core_V1_ShellEffectResult.OneOf_Outcome
    private typealias Grant = Centraid_Core_V1_FollowGrant
    private static let services = BlockingIO("location-services")
    private let manager: CLLocationManager
    private let foreground: () -> Bool
    private var reply: ((Outcome) -> Void)?
    private var probe: Task<Void, Never>?
    private var deadline: Task<Void, Never>?
    let purpose: Purpose

    init(
        _ purpose: Purpose,
        manager: CLLocationManager = CLLocationManager(),
        foreground: (() -> Bool)? = nil
    ) {
        self.purpose = purpose
        self.manager = manager
        // The system's own question leaves the app inactive for a moment after its answer.
        self.foreground = foreground ?? {
            let state = UIApplication.shared.applicationState
            return state == .active || (purpose == .precise && state == .inactive)
        }
    }

    /// Whether an alert at a place can ring. A phone that gives only the rough location rings none.
    static func placeAccess(
        manager: CLLocationManager = CLLocationManager(),
        servicesEnabled: () async -> Bool = CurrentLocationRequest.systemEnabled
    ) async -> Centraid_Core_V1_LocationAccess {
        guard await servicesEnabled() else { return .switchedOff }
        switch manager.authorizationStatus {
        case .notDetermined: return .notAsked
        case .authorizedAlways, .authorizedWhenInUse:
            return manager.accuracyAuthorization == .fullAccuracy ? .granted : .imprecise
        default: return .denied
        }
    }

    private static func systemEnabled() async -> Bool {
        await services.run { CLLocationManager.locationServicesEnabled() }
    }

    func start(
        servicesEnabled: @escaping @MainActor () async -> Bool = CurrentLocationRequest.systemEnabled,
        _ completion: @escaping (Outcome) -> Void
    ) {
        guard foreground(), !Task.isCancelled else {
            completion(.grant(.with { $0.grant = .cancelled }))
            return
        }
        reply = completion
        waitForReply(.seconds(8))
        probe = Task { [weak self] in
            guard !Task.isCancelled else { return }
            let enabled = await servicesEnabled()
            guard !Task.isCancelled else { return }
            self?.begin(servicesEnabled: enabled)
        }
    }

    private func begin(servicesEnabled: Bool) {
        guard foreground() else { return cancel() }
        guard servicesEnabled else { return finishGrant(.unavailable) }
        let access = grant
        switch purpose {
        case .connect where access == .unspecified:
            waitForReply(.seconds(90))
            manager.delegate = self
            manager.requestWhenInUseAuthorization()
        case .read where access == .granted, .precise where access == .granted:
            if purpose == .precise { waitForReply(.seconds(20)) }
            manager.desiredAccuracy = purpose == .precise
                ? kCLLocationAccuracyNearestTenMeters : kCLLocationAccuracyReduced
            manager.delegate = self
            manager.requestLocation()
        default:
            finishGrant(access)
        }
    }

    private var grant: Grant {
        switch manager.authorizationStatus {
        case .authorizedAlways, .authorizedWhenInUse: .granted
        case .denied: .refused
        case .restricted: .restricted
        case .notDetermined: .unspecified
        @unknown default: .unavailable
        }
    }

    func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        guard reply != nil else { return }
        let access = grant
        switch purpose {
        case .connect where access == .unspecified: return
        case .read where access == .granted, .precise where access == .granted: return
        default: finishGrant(access)
        }
    }

    func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
        receive(locations.last)
    }

    func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {
        receive(nil)
    }

    private func receive(_ latest: CLLocation?) {
        guard reply != nil else { return }
        guard foreground() else { return cancel() }
        guard grant == .granted else { return finishGrant(grant) }
        guard purpose != .connect, let latest, let position = Self.position(latest, now: Date()) else {
            return unavailable()
        }
        finish(.position(position))
    }

    static func position(_ fix: CLLocation, now: Date) -> Centraid_Core_V1_ShellPosition? {
        guard fix.coordinate.latitude.isFinite, fix.coordinate.longitude.isFinite,
              CLLocationCoordinate2DIsValid(fix.coordinate),
              fix.horizontalAccuracy.isFinite, fix.horizontalAccuracy >= 0,
              (0...60).contains(now.timeIntervalSince(fix.timestamp)),
              let measured = Int64(exactly: (fix.timestamp.timeIntervalSince1970 * 1_000).rounded(.down))
        else { return nil }
        return .with {
            $0.latitude = fix.coordinate.latitude
            $0.longitude = fix.coordinate.longitude
            $0.accuracyM = fix.horizontalAccuracy
            $0.measuredAtMs = measured
        }
    }

    private func waitForReply(_ timeout: Duration) {
        deadline?.cancel()
        deadline = Task { [weak self] in
            do { try await Task.sleep(for: timeout) } catch { return }
            guard !Task.isCancelled else { return }
            self?.unavailable()
        }
    }

    func cancel() { finishGrant(.cancelled) }

    private func finishGrant(_ value: Grant) {
        finish(.grant(.with { $0.grant = value }))
    }

    private func unavailable() {
        finish(.failed(.with { $0.reason = EffectReason.unavailable }))
    }

    private func finish(_ outcome: Outcome) {
        guard let completion = reply else { return }
        reply = nil
        deadline?.cancel()
        probe?.cancel()
        if manager.delegate != nil {
            manager.delegate = nil
            if purpose != .connect { manager.stopUpdatingLocation() }
        }
        completion(outcome)
    }
}
