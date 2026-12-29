import SwiftUI
import UIKit

/// One finger works on the page; a second one gives up what the first began and moves or enlarges the page.
enum PdfTouch {
    case down(CGPoint)
    case drag([CGPoint])
    case up(CGPoint)
    case lost
    case pinch(from: CGPoint, to: CGPoint, by: CGFloat)
}

struct PdfTouches: UIViewRepresentable {
    /// How much of the leading edge stays the system's, for a swipe back.
    var edge: CGFloat = 16
    let onTouch: (PdfTouch) -> Void

    func makeUIView(context: Context) -> UIView {
        let view = UIView()
        view.isMultipleTouchEnabled = true
        view.addGestureRecognizer(PdfTouchReader(edge: edge, onTouch: onTouch))
        return view
    }

    func updateUIView(_ view: UIView, context: Context) {
        (view.gestureRecognizers?.first as? PdfTouchReader)?.onTouch = onTouch
    }
}

private final class PdfTouchReader: UIGestureRecognizer, UIGestureRecognizerDelegate {
    var onTouch: (PdfTouch) -> Void
    private var fingers: [UITouch] = []
    private var pinching = false
    private let edge: CGFloat

    init(edge: CGFloat, onTouch: @escaping (PdfTouch) -> Void) {
        self.edge = edge
        self.onTouch = onTouch
        super.init(target: nil, action: nil)
        delegate = self
        cancelsTouchesInView = false
    }

    func gestureRecognizer(_: UIGestureRecognizer, shouldBeRequiredToFailBy _: UIGestureRecognizer) -> Bool { true }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        guard let view else { return }
        for touch in touches {
            let at = touch.location(in: view)
            if fingers.isEmpty {
                let leading = view.effectiveUserInterfaceLayoutDirection == .leftToRight ? at.x : view.bounds.width - at.x
                if leading < edge {
                    state = .failed
                    return
                }
                fingers = [touch]
                pinching = false
                state = .began
                onTouch(.down(at))
            } else if fingers.count == 1, !pinching {
                fingers.append(touch)
                pinching = true
                onTouch(.lost)
            } else {
                ignore(touch, for: event)
            }
        }
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
        guard let view else { return }
        if pinching {
            guard fingers.count == 2 else { return }
            let now = fingers.map { $0.location(in: view) }
            let was = fingers.map { $0.previousLocation(in: view) }
            let by = apart(now) / max(apart(was), 1)
            onTouch(.pinch(from: middle(was), to: middle(now), by: by))
        } else if let finger = fingers.first, touches.contains(finger) {
            let all = event.coalescedTouches(for: finger) ?? [finger]
            onTouch(.drag(all.map { $0.location(in: view) }))
        }
        state = .changed
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) {
        if !pinching, let finger = fingers.first, touches.contains(finger), let view {
            onTouch(.up(finger.location(in: view)))
        }
        lift(touches, as: .ended)
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) {
        if !pinching { onTouch(.lost) }
        lift(touches, as: .cancelled)
    }

    override func reset() {
        fingers = []
        pinching = false
    }

    private func lift(_ touches: Set<UITouch>, as end: UIGestureRecognizer.State) {
        fingers.removeAll { touches.contains($0) }
        if fingers.isEmpty { state = end }
    }

    private func middle(_ points: [CGPoint]) -> CGPoint {
        CGPoint(x: (points[0].x + points[1].x) / 2, y: (points[0].y + points[1].y) / 2)
    }

    private func apart(_ points: [CGPoint]) -> CGFloat {
        hypot(points[0].x - points[1].x, points[0].y - points[1].y)
    }
}
