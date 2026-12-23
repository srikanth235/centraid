import SwiftUI
import XCTest
@testable import CentraidApp

@MainActor
final class NextPageTests: XCTestCase {
    private var asked: [String] = []

    private func settle() {
        for _ in 0..<10 { RunLoop.main.run(until: Date().addingTimeInterval(0.02)) }
    }

    private func host(_ view: some View) -> (UIWindow, UIHostingController<AnyView>) {
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 800))
        let host = UIHostingController(rootView: AnyView(view))
        window.rootViewController = host
        window.isHidden = false
        window.layoutIfNeeded()
        return (window, host)
    }

    private func list(rows: Int, next: String, failed: String = "") -> AnyView {
        AnyView(ScrollView {
            LazyVStack(spacing: 0) {
                VStack(spacing: 0) {
                    ForEach(0..<rows, id: \.self) { _ in Color.gray.frame(height: 60) }
                    NextPageFoot(selectorID: next, failed: failed) { [weak self] in self?.asked.append($0) }
                }
            }
        })
    }

    private func scrollView(in view: UIView) -> UIScrollView? {
        (view as? UIScrollView) ?? view.subviews.lazy.compactMap { self.scrollView(in: $0) }.first
    }

    func testALongListAsksNearItsEndAndOnceForEachPage() throws {
        let (window, host) = host(list(rows: 50, next: "a/more"))
        defer { window.isHidden = true }
        settle()
        XCTAssertEqual(asked, [], "laid out is not seen")

        let scroll = try XCTUnwrap(scrollView(in: host.view))
        for y in [2000, 2100, 2200] {
            scroll.contentOffset = CGPoint(x: 0, y: y)
            settle()
        }
        XCTAssertEqual(asked, ["a/more"])

        host.rootView = list(rows: 100, next: "a/more/1")
        settle()
        XCTAssertEqual(asked, ["a/more"], "the new rows are still ahead")
        XCTAssertEqual(scroll.contentOffset.y, 2200, accuracy: 1)

        scroll.contentOffset = CGPoint(x: 0, y: 5200)
        settle()
        XCTAssertEqual(asked, ["a/more", "a/more/1"])
    }

    private func room(rows: Int, next: String) -> AnyView {
        var above = Centraid_Core_V1_RoomBlock()
        above.section.selectorID = "above"
        above.section.blocks = [row("above/0")]
        var paged = Centraid_Core_V1_RoomBlock()
        paged.section.selectorID = "paged"
        paged.section.nextPageSelectorID = next
        paged.section.blocks = (0..<rows).map { row("paged/\($0)") }
        return AnyView(RoomReadyContent(
            blocks: [above, paged],
            search: nil,
            restore: nil,
            restoredAnchor: .constant(""),
            readable: false,
            callbacks: RoomCallbacks(
                tap: { [weak self] in self?.asked.append($0) },
                change: { _, _, _ in }, scrolled: { _, _ in }, canvas: { _ in },
                photoPaths: nil, photoTilePaths: nil, videoSource: nil, documentFile: nil, photoScope: ""
            )
        ))
    }

    private func row(_ id: String) -> Centraid_Core_V1_RoomBlock {
        var block = Centraid_Core_V1_RoomBlock()
        block.row.selectorID = id
        block.row.title = id
        return block
    }

    func testRowsAddedToAPageLeaveTheMemberWhereTheyWere() throws {
        let (window, host) = host(room(rows: 50, next: "paged/more"))
        defer { window.isHidden = true }
        settle()
        let scroll = try XCTUnwrap(scrollView(in: host.view))
        while asked.isEmpty, scroll.contentOffset.y < scroll.contentSize.height {
            scroll.contentOffset.y += 200
            settle()
        }
        XCTAssertEqual(asked, ["paged/more"])

        for (rows, next) in [(100, "paged/more/1"), (120, "")] {
            let place = scroll.contentOffset.y + 100
            scroll.setContentOffset(CGPoint(x: 0, y: place), animated: true)
            RunLoop.main.run(until: Date().addingTimeInterval(0.05))
            host.rootView = room(rows: rows, next: next)
            for _ in 0..<5 { settle() }
            XCTAssertEqual(scroll.contentOffset.y, place, accuracy: 1)
            XCTAssertEqual(asked, ["paged/more"], "the new rows are still ahead")
        }
    }

    func testAShortPageGoesOnUntilTheScreenIsFull() throws {
        let (window, host) = host(list(rows: 1, next: "a/more"))
        defer { window.isHidden = true }
        settle()
        host.rootView = list(rows: 1, next: "a/more/1")
        settle()
        host.rootView = list(rows: 60, next: "a/more/2")
        settle()
        XCTAssertEqual(asked, ["a/more", "a/more/1"])
    }

    func testAFailedPageIsNotAskedForAgain() throws {
        let (window, _) = host(list(rows: 1, next: "a/more", failed: "Couldn’t load the rest. Try again."))
        defer { window.isHidden = true }
        settle()
        XCTAssertEqual(asked, [])
    }

    func testNearIsVisibleOrWithinHalfAScreen() {
        func nears(_ top: CGFloat) -> Bool {
            NextPageFoot.nears(visible: CGRect(x: 0, y: top, width: 390, height: 800))
        }
        XCTAssertTrue(nears(-800))
        XCTAssertTrue(nears(-1200))
        XCTAssertFalse(nears(-1201))
        XCTAssertFalse(nears(401))
        XCTAssertFalse(NextPageFoot.nears(visible: .zero))
        XCTAssertTrue(NextPageFoot.nears(visible: nil), "a page that does not scroll shows its end")
    }
}
