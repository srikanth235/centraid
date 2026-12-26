import SwiftUI
import UIKit

private struct ReservedLeadingSwipeKey: EnvironmentKey {
    static let defaultValue: CGFloat = 0
}

extension EnvironmentValues {
    var reservedLeadingSwipe: CGFloat {
        get { self[ReservedLeadingSwipeKey.self] }
        set { self[ReservedLeadingSwipeKey.self] = newValue }
    }
}

/// A drag that claims the finger only once it moves clearly sideways and leaves every other drag to the page.
/// A SwiftUI `DragGesture` on a row takes the touch from the scroll view before its direction is known.
struct SidewaysPan: UIViewRepresentable {
    var mayBegin: (CGFloat) -> Bool = { _ in true }
    var onMove: (CGFloat) -> Void = { _ in }
    /// The distance when the finger lifts, or nil when the drag was taken away.
    let onEnd: (CGFloat?) -> Void

    static func isSideways(_ move: CGPoint) -> Bool { abs(move.x) > abs(move.y) * 1.5 }

    static func acceptsStart(x: CGFloat, in bounds: CGRect, reserved: CGFloat, rightToLeft: Bool) -> Bool {
        let leadingDistance = rightToLeft ? bounds.maxX - x : x - bounds.minX
        return leadingDistance >= reserved
    }

    func makeUIView(context: Context) -> Host { Host() }

    func updateUIView(_ view: Host, context: Context) {
        view.pan = self
        view.reserved = context.environment.reservedLeadingSwipe
        view.rightToLeft = context.environment.layoutDirection == .rightToLeft
    }

    final class Host: UIView, UIGestureRecognizerDelegate {
        var pan: SidewaysPan?
        var reserved: CGFloat = 0
        var rightToLeft = false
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
            guard bounds.contains(touch.location(in: self)) else { return false }
            // Calendar can install its period pan on the whole page, including the Home gesture strip.
            guard reserved > 0, let page = hostingView else { return true }
            return SidewaysPan.acceptsStart(x: touch.location(in: page).x, in: page.bounds,
                                           reserved: reserved, rightToLeft: rightToLeft)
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
