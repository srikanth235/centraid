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

private struct PageBarKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    @Entry var pageNoticeHeight: CGFloat = 0

    var pageTop: PageTop? {
        get { self[PageTopKey.self] }
        set { self[PageTopKey.self] = newValue }
    }

    var pageHasBar: Bool {
        get { self[PageBarKey.self] }
        set { self[PageBarKey.self] = newValue }
    }
}

enum PageFadeMetrics {
    static let top: CGFloat = 16
    /// What a page keeps clear between its last row and the bar.
    static let rest: CGFloat = 40
}

extension View {
    func pageFades() -> some View { modifier(PageFades()) }

    func pageFoot() -> some View {
        background(Surface.page.ignoresSafeArea(edges: .bottom))
    }
}

private struct PageFades: ViewModifier {
    @State private var top = PageTop()
    @Environment(\.pageHasBar) private var hasBar
    @Environment(\.pageNoticeHeight) private var noticeHeight

    func body(content: Content) -> some View {
        content
            .environment(\.pageTop, top)
            .contentMargins(.bottom, (hasBar ? PageFadeMetrics.rest : 12) + noticeHeight, for: .scrollContent)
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
