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

/// What stands at a page's foot: a floating glass bar (tabs, selecting, search), or one on the page's own colour.
enum PageBar {
    case none, glass, solid

    func fadesPage(isGlass: Bool) -> Bool { self == .solid || (self == .glass && !isGlass) }
}

private struct PageBarKey: EnvironmentKey {
    static let defaultValue = PageBar.none
}

extension EnvironmentValues {
    var pageTop: PageTop? {
        get { self[PageTopKey.self] }
        set { self[PageTopKey.self] = newValue }
    }

    var pageBar: PageBar {
        get { self[PageBarKey.self] }
        set { self[PageBarKey.self] = newValue }
    }
}

enum PageFadeMetrics {
    static let top: CGFloat = 16
    static let bottom: CGFloat = 32
    /// What a page keeps clear between its last row and the bar.
    static let rest: CGFloat = 40
}

extension View {
    /// On a page's vertical `ScrollView`: what scrolls under the page top or a solid bar fades into the page.
    /// A glass bar needs none.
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
    @Environment(\.pageBar) private var bar
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast

    private var fadesAtFoot: Bool {
        bar.fadesPage(isGlass: BandMetrics.isGlass(reduceTransparency: reduceTransparency, contrast: contrast))
    }

    func body(content: Content) -> some View {
        content
            .environment(\.pageTop, top)
            .contentMargins(.bottom, bar == .none ? 12 : PageFadeMetrics.rest, for: .scrollContent)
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
                if fadesAtFoot {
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
