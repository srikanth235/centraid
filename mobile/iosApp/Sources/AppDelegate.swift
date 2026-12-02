#if os(iOS)
import UIKit
import UserNotifications

/// Launch-time duties a SwiftUI `App` cannot perform itself: installing the
/// notification centre delegate before launch finishes so cold launches from
/// notifications are delivered.
@MainActor
final class CentraidAppDelegate: NSObject, UIApplicationDelegate {
    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        // Install before launch finishes so cold notification presses are delivered.
        UNUserNotificationCenter.current().delegate = NotificationDelegate.shared
        return true
    }
}
#endif
