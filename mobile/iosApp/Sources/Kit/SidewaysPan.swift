import SwiftUI
import UIKit

/// A drag that claims the finger only once it moves clearly sideways and leaves every other drag to the page.
/// A SwiftUI `DragGesture` on a row takes the touch from the scroll view before its direction is known.
struct SidewaysPan: UIViewRepresentable {
    var mayBegin: (CGFloat) -> Bool = { _ in true }
    var onMove: (CGFloat) -> Void = { _ in }
    /// The distance when the finger lifts, or nil when the drag was taken away.
    let onEnd: (CGFloat?) -> Void

    static func isSideways(_ move: CGPoint) -> Bool { abs(move.x) > abs(move.y) * 1.5 }

    func makeUIView(context: Context) -> Host { Host() }

    func updateUIView(_ view: Host, context: Context) { view.pan = self }

    final class Host: UIView, UIGestureRecognizerDelegate {
        var pan: SidewaysPan?
        private(set) lazy var recognizer: UIPanGestureRecognizer = {
            let recognizer = UIPanGestureRecognizer(target: self, action: #selector(moved))
            recognizer.maximumNumberOfTouches = 1
            recognizer.delegate = self
            return recognizer
        }()

        init() {
            super.init(frame: .zero)
            isUserInteractionEnabled = false
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { nil }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            recognizer.view?.removeGestureRecognizer(recognizer)
            guard window != nil else { return }
            (enclosingScrollView ?? hostingView)?.addGestureRecognizer(recognizer)
        }

        /// The page's own view: a sheet over the page is not in it, so its drags are never taken.
        private var hostingView: UIView? {
            var responder = next
            while let candidate = responder {
                if let controller = candidate as? UIViewController { return controller.view }
                responder = candidate.next
            }
            return nil
        }

        @objc private func moved() {
            let distance = recognizer.translation(in: self).x
            switch recognizer.state {
            case .began, .changed: pan?.onMove(distance)
            case .ended: pan?.onEnd(distance)
            case .cancelled, .failed: pan?.onEnd(nil)
            default: break
            }
        }

        override func gestureRecognizerShouldBegin(_ gesture: UIGestureRecognizer) -> Bool {
            let move = recognizer.translation(in: self)
            return SidewaysPan.isSideways(move) && pan?.mayBegin(move.x) == true
        }

        func gestureRecognizer(_ gesture: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
            bounds.contains(touch.location(in: self))
        }

        func gestureRecognizer(
            _ gesture: UIGestureRecognizer,
            shouldBeRequiredToFailBy other: UIGestureRecognizer
        ) -> Bool {
            other === (gesture.view as? UIScrollView)?.panGestureRecognizer
        }
    }
}

extension UIView {
    var enclosingScrollView: UIScrollView? {
        var ancestor = superview
        while let candidate = ancestor {
            if let scroll = candidate as? UIScrollView { return scroll }
            ancestor = candidate.superview
        }
        return nil
    }
}
