import SwiftUI

/// THE SMALL MOMENTS OF THE COURTYARD (#1273): each plays once per event, takes 600 ms or less, never
/// holds the member and is the plain change under Reduce Motion.

/// THE COURTYARD LOADER, for long waits only (a restore, a model download, an import): one room lit
/// at a time, going round. Short waits keep the system spinner. Reduce Motion: the mark stands still
/// with one room lit.
struct CourtyardLoader: View {
    var size: CGFloat = 44

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var began = Date()

    var body: some View {
        TimelineView(.animation(paused: reduceMotion)) { context in
            let lit = reduceMotion ? CourtyardRoom.apps.bit : CourtyardChoreography.loaderLit(at: context.date.timeIntervalSince(began))
            CourtyardMark(face: CourtyardFace(lit: lit), size: size, animatesFill: false)
        }
    }
}

/// PULL TO TURN: how far Home is pulled past its rest, read from the scroll offset.
private struct CourtyardPullKey: EnvironmentKey {
    static let defaultValue: CGFloat = 0
}

extension EnvironmentValues {
    var courtyardPull: CGFloat {
        get { self[CourtyardPullKey.self] }
        set { self[CourtyardPullKey.self] = newValue }
    }
}

private struct PullReader: UIViewRepresentable {
    let onPull: (CGFloat) -> Void

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> UIView {
        let view = UIView()
        view.isUserInteractionEnabled = false
        return view
    }

    func updateUIView(_ view: UIView, context: Context) {
        context.coordinator.onPull = onPull
        DispatchQueue.main.async { context.coordinator.attach(to: view) }
    }

    @MainActor
    final class Coordinator: NSObject {
        var onPull: (CGFloat) -> Void = { _ in }
        private weak var scroll: UIScrollView?
        private var pull: CGFloat = 0

        deinit {
            MainActor.assumeIsolated { scroll?.removeObserver(self, forKeyPath: "contentOffset") }
        }

        func attach(to view: UIView) {
            var up = view.superview
            while let candidate = up, !(candidate is UIScrollView) { up = candidate.superview }
            guard let found = up as? UIScrollView, found !== scroll else { return }
            scroll?.removeObserver(self, forKeyPath: "contentOffset")
            scroll = found
            found.addObserver(self, forKeyPath: "contentOffset", options: [.new], context: nil)
        }

        override func observeValue(forKeyPath keyPath: String?, of object: Any?, change: [NSKeyValueChangeKey: Any]?, context: UnsafeMutableRawPointer?) {
            guard let scroll = object as? UIScrollView else { return }
            let next = max(0, -(scroll.contentOffset.y + scroll.adjustedContentInset.top))
            guard next != pull else { return }
            pull = next
            onPull(next)
        }
    }
}

struct PullToTurn: ViewModifier {
    let on: Bool

    @State private var pull: CGFloat = 0

    func body(content: Content) -> some View {
        if on {
            content
                .background(PullReader { pull = $0 })
                .environment(\.courtyardPull, pull)
        } else {
            content
        }
    }
}

/// The Welcome rows rise into place, a beat apart.
struct CourtyardRise: ViewModifier {
    let index: Int

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var risen = false

    func body(content: Content) -> some View {
        content
            .opacity(risen || reduceMotion ? 1 : 0)
            .offset(y: risen || reduceMotion ? 0 : 10)
            .onAppear {
                withAnimation(.easeOut(duration: CourtyardTiming.rise).delay(CourtyardTiming.riseStagger * Double(index))) { risen = true }
            }
    }
}
