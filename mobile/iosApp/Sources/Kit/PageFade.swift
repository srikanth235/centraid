import Observation
import SwiftUI

@MainActor
@Observable
final class PageTop {
    var under = false
}

private struct PageTopKey: EnvironmentKey {
    static let defaultValue: PageTop? = nil
}

private struct PageHasBarKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    var pageTop: PageTop? {
        get { self[PageTopKey.self] }
        set { self[PageTopKey.self] = newValue }
    }

    /// The page has a bar floating at its foot (tabs, selecting, search).
    var pageHasBar: Bool {
        get { self[PageHasBarKey.self] }
        set { self[PageHasBarKey.self] = newValue }
    }
}

enum PageFadeMetrics {
    static let top: CGFloat = 16
    static let bottom: CGFloat = 32
    /// What a page keeps clear below its last row, so the row never rests in the fade.
    static let rest: CGFloat = 40
}

extension View {
    /// On a page's vertical `ScrollView`: what scrolls under the page top and the bar fades into the page.
    func pageFades() -> some View { modifier(PageFades()) }

    /// The page's own colour behind a bar the page scrolls under, fading out above it.
    func pageFoot() -> some View {
        background(alignment: .top) {
            LinearGradient(colors: [Surface.page.opacity(0), Surface.page], startPoint: .top, endPoint: .bottom)
                .frame(height: PageFadeMetrics.bottom)
                .offset(y: -PageFadeMetrics.bottom)
                .allowsHitTesting(false)
        }
        .background(Surface.page.ignoresSafeArea(edges: .bottom))
    }
}

private struct PageFades: ViewModifier {
    @State private var top = PageTop()
    @Environment(\.pageHasBar) private var hasBar

    func body(content: Content) -> some View {
        content
            .environment(\.pageTop, top)
            .contentMargins(.bottom, hasBar ? PageFadeMetrics.rest : 12, for: .scrollContent)
            .hidesScrollEdges()
            .overlay(alignment: .top) {
                VStack(spacing: 0) {
                    Surface.page.ignoresSafeArea(edges: .top).frame(height: 1)
                    LinearGradient(colors: [Surface.page, Surface.page.opacity(0)], startPoint: .top, endPoint: .bottom)
                        .frame(height: PageFadeMetrics.top)
                }
                .opacity(top.under ? 1 : 0)
                .allowsHitTesting(false)
            }
            .overlay(alignment: .bottom) {
                if hasBar {
                    VStack(spacing: 0) {
                        LinearGradient(colors: [Surface.page.opacity(0), Surface.page], startPoint: .top, endPoint: .bottom)
                            .frame(height: PageFadeMetrics.bottom)
                        Surface.page.ignoresSafeArea(edges: .bottom).frame(height: 1)
                    }
                    .allowsHitTesting(false)
                }
            }
    }
}

private extension View {
    @ViewBuilder
    func hidesScrollEdges() -> some View {
        if #available(iOS 26, *) {
            scrollEdgeEffectHidden(true, for: .all)
        } else {
            self
        }
    }
}
