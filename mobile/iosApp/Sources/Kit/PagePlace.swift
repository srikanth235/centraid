import SwiftUI
import UIKit

/// How far down each open page was scrolled. A page under another is not kept drawn, so it reads this to
/// come back where it was left.
@MainActor
final class PagePlaces {
    private var distances: [UInt64: [String: CGFloat]] = [:]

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
    /// scroll views one page can show; `underBar` is a page whose bar comes and goes over its content.
    func keepsPlace(_ part: String = "", underBar: Bool = false) -> some View {
        background(PlaceKeeper(part: part, underBar: underBar))
    }
}

private struct PlaceKeeper: UIViewRepresentable {
    let part: String
    let underBar: Bool
    @Environment(\.pagePlace) private var place
    @Environment(\.pageTop) private var top

    func makeUIView(context: Context) -> Host { Host() }

    func updateUIView(_ view: Host, context: Context) {
        view.place = place
        view.top = top
        view.part = part
        view.underBar = underBar
    }

    final class Host: UIView {
        var place: PagePlace?
        var top: PageTop?
        var part = ""
        var underBar = false
        private weak var scroll: UIScrollView?
        private var watches: [NSKeyValueObservation] = []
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

        private func mark(_ scroll: UIScrollView) {
            guard let top else { return }
            let under = scroll.contentOffset.y + scroll.adjustedContentInset.top > 1
            guard top.under != under else { return }
            DispatchQueue.main.async { top.under = under }
        }

        private func settle() {
            guard let scroll else { return }
            defer { mark(scroll) }
            guard let place else { return }
            let inset = scroll.adjustedContentInset.top
            let top = underBar ? 0 : inset
            guard let returning, !scroll.isTracking else {
                self.returning = nil
                place.keep(scroll.contentOffset.y + top, part)
                return
            }
            let lowest = scroll.contentSize.height + scroll.adjustedContentInset.bottom - scroll.bounds.height
            let target = max(min(returning - top, lowest), -inset)
            if abs(scroll.contentOffset.y - target) > 0.5 { scroll.contentOffset.y = target }
            guard returning - top <= lowest else { return }
            DispatchQueue.main.async { [weak self] in self?.returning = nil }
        }
    }
}
