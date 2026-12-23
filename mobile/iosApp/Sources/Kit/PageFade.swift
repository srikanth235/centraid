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

private struct PageGroundKey: EnvironmentKey {
    static let defaultValue: Color = Surface.page
}

private struct PageHasBarKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    var pageTop: PageTop? {
        get { self[PageTopKey.self] }
        set { self[PageTopKey.self] = newValue }
    }

    var pageGround: Color {
        get { self[PageGroundKey.self] }
        set { self[PageGroundKey.self] = newValue }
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
    func pageFoot(_ ground: Color) -> some View {
        background(alignment: .top) {
            LinearGradient(colors: [ground.opacity(0), ground], startPoint: .top, endPoint: .bottom)
                .frame(height: PageFadeMetrics.bottom)
                .offset(y: -PageFadeMetrics.bottom)
                .allowsHitTesting(false)
        }
        .background(ground.ignoresSafeArea(edges: .bottom))
    }
}

private struct PageFades: ViewModifier {
    @State private var top = PageTop()
    @Environment(\.pageGround) private var ground
    @Environment(\.pageHasBar) private var hasBar

    func body(content: Content) -> some View {
        content
            .environment(\.pageTop, top)
            .contentMargins(.bottom, hasBar ? PageFadeMetrics.rest : 12, for: .scrollContent)
            .hidesScrollEdges()
            .overlay {
                GeometryReader { geometry in
                    VStack(spacing: 0) {
                        Group {
                            ground.frame(height: geometry.safeAreaInsets.top)
                            LinearGradient(colors: [ground, ground.opacity(0)], startPoint: .top, endPoint: .bottom)
                                .frame(height: PageFadeMetrics.top)
                        }
                        .opacity(top.under ? 1 : 0)
                        Spacer(minLength: 0)
                        if hasBar {
                            LinearGradient(colors: [ground.opacity(0), ground], startPoint: .top, endPoint: .bottom)
                                .frame(height: PageFadeMetrics.bottom)
                            ground.frame(height: geometry.safeAreaInsets.bottom)
                        }
                    }
                    .ignoresSafeArea()
                }
                .allowsHitTesting(false)
                .accessibilityHidden(true)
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
