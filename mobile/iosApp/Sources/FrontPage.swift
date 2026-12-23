import UIKit

/// The page a system sheet is shown over. UIKit drops a sheet presented from one on its way out, so
/// the caller is handed the page left standing once that one has gone.
@MainActor
enum FrontPage {
    static func whenSettled(_ show: @escaping @MainActor (UIViewController?) -> Void) {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let scene = scenes.first { $0.activationState == .foregroundActive } ?? scenes.first
        guard let root = scene?.windows.first(where: \.isKeyWindow)?.rootViewController else { return show(nil) }
        whenSettled(from: root, show)
    }

    static func whenSettled(from root: UIViewController, _ show: @escaping @MainActor (UIViewController?) -> Void) {
        var page = root
        while let next = page.presentedViewController, !next.isBeingDismissed { page = next }
        guard let leaving = page.presentedViewController else { return show(page) }
        let again: @MainActor () -> Void = { whenSettled(from: root, show) }
        guard let coordinator = leaving.transitionCoordinator else {
            DispatchQueue.main.async(execute: again)
            return
        }
        coordinator.animate(alongsideTransition: nil) { _ in DispatchQueue.main.async(execute: again) }
    }

    static func present(_ sheet: UIViewController, shown: @escaping @MainActor (Bool) -> Void = { _ in }) {
        whenSettled { page in
            guard let page else { return shown(false) }
            sheet.popoverPresentationController?.sourceView = page.view
            page.present(sheet, animated: true) { shown(true) }
        }
    }
}
