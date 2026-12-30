import UIKit

/// The app's `AppWindow` for a process that has no `UIApplication`.
@MainActor enum AppWindow {
    static let safeAreaBottom: CGFloat = 0
    static func hideKeyboard() {}
}
