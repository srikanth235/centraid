import SwiftUI
import UIKit

/// How far down each open page was scrolled. A page under another is not kept drawn, so it reads this to
/// come back where it was left.
@MainActor
final class PagePlaces {
    private var distances: [UInt64: [String: CGFloat]] = [:]

    func isAway(_ page: UInt64) -> Bool { distances[page]?.values.contains { $0 > 0 } == true }

    func forget(_ pages: some Sequence<UInt64>) { pages.forEach { distances[$0] = nil } }

    subscript(page: UInt64, part: String) -> CGFloat? {
        get { distances[page]?[part] }
        set { distances[page, default: [:]][part] = newValue }
    }
}

@MainActor
struct PagePlace {
    let places: PagePlaces
    let page: UInt64

    func kept(_ part: String) -> CGFloat? { places[page, part] }

    func keep(_ distance: CGFloat, _ part: String) {
        if distance > 0 || kept(part) != nil { places[page, part] = distance }
    }
}

private struct PagePlaceKey: EnvironmentKey {
    static let defaultValue: PagePlace? = nil
}

extension EnvironmentValues {
    var pagePlace: PagePlace? {
        get { self[PagePlaceKey.self] }
        set { self[PagePlaceKey.self] = newValue }
    }
}

extension View {
    /// On the content of a vertical `ScrollView`: opens it where the page was left. `part` tells apart the
    /// scroll views one page can show.
    func keepsPlace(_ part: String = "") -> some View { background(PlaceKeeper(part: part)) }
}

private struct PlaceKeeper: UIViewRepresentable {
    let part: String
    @Environment(\.pagePlace) private var place

    func makeUIView(context: Context) -> Host { Host() }

    func updateUIView(_ view: Host, context: Context) {
        view.place = place
        view.part = part
    }

    final class Host: UIView {
        var place: PagePlace?
        var part = ""
        private weak var scroll: UIScrollView?
        private var watches: [NSKeyValueObservation] = []
        /// Where the page was left, until its content is tall enough to stand there.
        private var returning: CGFloat?

        override func didMoveToWindow() {
            super.didMoveToWindow()
            watches = []
            guard window != nil, let scroll = enclosingScrollView else { return }
            self.scroll = scroll
            returning = place?.kept(part)
            let settle: @Sendable () -> Void = { [weak self] in MainActor.assumeIsolated { self?.settle() } }
            watches = [
                scroll.observe(\.contentOffset) { _, _ in settle() },
                scroll.observe(\.contentSize) { _, _ in settle() },
            ]
            settle()
        }

        private func settle() {
            guard let scroll, let place else { return }
            let top = scroll.adjustedContentInset.top
            guard let returning, !scroll.isTracking else {
                self.returning = nil
                place.keep(scroll.contentOffset.y + top, part)
                return
            }
            let lowest = scroll.contentSize.height + scroll.adjustedContentInset.bottom - scroll.bounds.height
            let target = max(min(returning - top, lowest), -top)
            if abs(scroll.contentOffset.y - target) > 0.5 { scroll.contentOffset.y = target }
            guard returning - top <= lowest else { return }
            DispatchQueue.main.async { [weak self] in self?.returning = nil }
        }
    }
}
