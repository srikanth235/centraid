import SwiftUI
import XCTest
@testable import CentraidApp

@MainActor
final class PagePlaceTests: XCTestCase {
    private let places = PagePlaces()

    func testAPageOpensWhereItWasLeft() throws {
        let first = try open(page: 1, rows: 80)
        first.contentOffset.y = 640
        close(first)
        XCTAssertEqual(try open(page: 1, rows: 80).contentOffset.y, 640, accuracy: 0.5)
        XCTAssertEqual(try open(page: 2, rows: 80).contentOffset.y, 0, accuracy: 0.5)
    }

    func testAShorterPageOpensAtItsEndAndAClosedOneIsForgotten() throws {
        let first = try open(page: 1, rows: 80)
        first.contentOffset.y = 2_000
        close(first)

        let shorter = try open(page: 1, rows: 30)
        XCTAssertEqual(shorter.contentOffset.y, shorter.contentSize.height - shorter.bounds.height, accuracy: 0.5)
        close(shorter)

        places.forget([1])
        XCTAssertEqual(try open(page: 1, rows: 80).contentOffset.y, 0, accuracy: 0.5)
    }

    func testAPageUnderABarThatChangesHeightOpensAtTheSameRow() throws {
        let first = try open(page: 1, rows: 80, bar: 120)
        first.contentOffset.y = 640
        close(first)
        XCTAssertEqual(try open(page: 1, rows: 80, bar: 60).contentOffset.y, 640, accuracy: 0.5)
    }

    private func open(page: UInt64, rows: Int, bar: CGFloat? = nil) throws -> UIScrollView {
        let view = ScrollView {
            VStack(spacing: 0) { ForEach(0..<rows, id: \.self) { Text("\($0)").frame(height: 40) } }
                .keepsPlace(underBar: bar != nil)
        }
        .contentMargins(.top, bar ?? 0, for: .scrollContent)
        .ignoresSafeArea()
        .environment(\.pagePlace, PagePlace(places: places, page: page))
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 300, height: 600))
        window.rootViewController = UIHostingController(rootView: view)
        window.isHidden = false
        windows.append(window)
        addTeardownBlock { @MainActor in window.isHidden = true }
        for _ in 0..<3 {
            window.layoutIfNeeded()
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02))
        }
        return try XCTUnwrap(scrollView(in: window))
    }

    private var windows: [UIWindow] = []

    private func close(_ scroll: UIScrollView) {
        guard let window = scroll.window else { return }
        window.rootViewController = nil
        window.isHidden = true
    }

    private func scrollView(in view: UIView) -> UIScrollView? {
        (view as? UIScrollView) ?? view.subviews.lazy.compactMap { self.scrollView(in: $0) }.first
    }
}
