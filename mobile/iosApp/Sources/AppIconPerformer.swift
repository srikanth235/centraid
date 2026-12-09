import UIKit

/// `ShellSetAppIcon`: the member chose Light, Dark or Mono in Settings. Light is the
/// default icon, the other two are the alternate icon sets the bundle carries.
@MainActor
enum AppIconPerformer {
    enum Outcome: Equatable {
        case done
        case unsupported
        case failed
    }

    static func set(_ name: String) async -> Outcome {
        guard let alternate = CourtyardAppIcon.resolve(name) else { return .unsupported }
        let application = UIApplication.shared
        guard application.supportsAlternateIcons else { return .unsupported }
        if application.alternateIconName == alternate { return .done }
        do {
            try await application.setAlternateIconName(alternate)
            return .done
        } catch {
            return .failed
        }
    }
}
