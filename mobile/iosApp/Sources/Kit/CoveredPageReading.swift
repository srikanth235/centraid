import SwiftUI
import UIKit

/// Takes the page and its bar out of what a screen reader finds while a sheet of the same room covers them.
struct CoveredPageReading: UIViewControllerRepresentable {
    let covered: Bool

    func makeUIViewController(context: Context) -> Controller { Controller() }

    func updateUIViewController(_ controller: Controller, context: Context) { controller.covered = covered }

    static func dismantleUIViewController(_ controller: Controller, coordinator: ()) { controller.covered = false }

    final class Controller: UIViewController {
        var covered = false {
            didSet {
                guard covered != oldValue else { return }
                navigationController?.navigationBar.accessibilityElementsHidden = covered
                navigationController?.viewControllers.forEach { $0.view.accessibilityElementsHidden = covered }
            }
        }
    }
}
