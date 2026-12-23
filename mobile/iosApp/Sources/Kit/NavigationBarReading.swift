import SwiftUI

/// Hides the system bar from the screen reader: SwiftUI's own setting does not reach a bar's items.
struct NavigationBarReading: UIViewControllerRepresentable {
    let hidden: Bool

    func makeUIViewController(context: Context) -> Controller { Controller() }

    func updateUIViewController(_ controller: Controller, context: Context) { controller.hidden = hidden }

    static func dismantleUIViewController(_ controller: Controller, coordinator: ()) { controller.hidden = false }

    final class Controller: UIViewController {
        var hidden = false {
            didSet {
                guard hidden != oldValue else { return }
                navigationController?.navigationBar.accessibilityElementsHidden = hidden
            }
        }
    }
}
