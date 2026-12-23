import SwiftUI
import UIKit

/// Laid behind an open field or an open swipe: a tap anywhere outside its frame closes it.
struct DismissOnTapOutside: UIViewRepresentable {
    let armed: Bool
    let onClose: () -> Void

    func makeUIView(context: Context) -> Host { Host() }

    func updateUIView(_ view: Host, context: Context) {
        view.onClose = onClose
        view.recognizer.isEnabled = armed
    }

    final class Host: UIView, UIGestureRecognizerDelegate {
        var onClose: () -> Void = {}
        private(set) lazy var recognizer: UITapGestureRecognizer = {
            let tap = UITapGestureRecognizer(target: self, action: #selector(tapped))
            tap.cancelsTouchesInView = false
            tap.delegate = self
            return tap
        }()

        override func willMove(toWindow next: UIWindow?) {
            super.willMove(toWindow: next)
            window?.removeGestureRecognizer(recognizer)
            next?.addGestureRecognizer(recognizer)
        }

        @objc private func tapped() { onClose() }

        func gestureRecognizer(_ gesture: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
            !bounds.contains(touch.location(in: self))
        }

        func gestureRecognizer(
            _ gesture: UIGestureRecognizer,
            shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer
        ) -> Bool { true }
    }
}
