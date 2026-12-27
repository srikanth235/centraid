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

    private final class TypeSize: ObservableObject {
        @Published var value: DynamicTypeSize = .large
    }

    private struct ResizingForm: View {
        @ObservedObject var size: TypeSize
        let content: AnyView
        var body: some View { content.dynamicTypeSize(size.value) }
    }

    private func pairPage(_ state: Centraid_Core_V1_PairLaptopState) -> AnyView {
        AnyView(PairLaptopPageView(state: state, send: { _ in }, onDone: { [weak self] in self?.asked.append("close") }))
    }

    func testPairingCancelClosesTheGuideAsWellAsThePairingForm() {
        for guide in [true, false] {
            var state = Centraid_Core_V1_PairLaptopState()
            if guide { state.guide = .init() }
            asked.removeAll()
            let (window, controller) = host(pairPage(state))
            defer { window.isHidden = true }
            settle()
            XCTAssertTrue(asked.isEmpty)
            state.finished = true
            controller.rootView = pairPage(state)
            settle()
            XCTAssertEqual(asked, ["close"])
        }
    }

    func testPhotoStatusClearsTheToolbarAndTheStripWhenShown() {
        for hasStrip in [false, true] {
            var grid = Centraid_Core_V1_RoomPhotoGrid()
            grid.viewer.ownsChrome = true
            grid.viewer.toolbar = [.with { $0.action.icon = "Info" }]
            if hasStrip {
                grid.viewer.strip = [.with { $0.current = true }, .with { $0.index = 1 }]
            }
            var height: CGFloat = 0
            let view = PhotoGridCanvasView(grid: grid, callbacks: callbacks)
                .onPreferenceChange(PageToolbarHeight.self) { height = $0 }
            let (window, _) = host(view)
            defer { window.isHidden = true }
            settle()
            XCTAssertGreaterThanOrEqual(height, hasStrip ? 116 : 64)
        }
    }

    func testTextResizingRevealsTheInlineReminderDraft() {
        var form = Centraid_Core_V1_RoomForm()
        var field = Centraid_Core_V1_RoomField()
        field.infoSelectorID = "capture/details"
        field.text = Centraid_Core_V1_RoomText()
        form.fields = [field]
        let content = RoomFormBlock(form: form, callbacks: callbacks)
            .environment(\.roomReveal, RoomReveal { [weak self] in self?.asked.append($0) })
        let size = TypeSize()
        let (window, _) = host(ResizingForm(size: size, content: AnyView(content)))
        defer { window.isHidden = true }
        settle()
        asked.removeAll()
        size.value = .accessibility3
        settle()
        XCTAssertTrue(asked.contains("capture-row"))
    }

    func testAStandaloneConfirmScrollsOnlyInsideItsOwnSheet() throws {
        var block = Centraid_Core_V1_RoomBlock()
        block.confirm.title = "Discard changes?"
        block.confirm.body = "Your latest changes will be lost."
        block.confirm.confirmLabel = "Discard"
        block.confirm.cancelLabel = "Keep editing"
        for size in [DynamicTypeSize.large, .accessibility3] {
            let (window, host) = host(page([block]).dynamicTypeSize(size))
            defer { window.isHidden = true }
            settle()
            let sheet = try XCTUnwrap(scrollView(in: host.view))
            XCTAssertFalse(sheet.subviews.contains { scrollView(in: $0) != nil })
        }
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
        return page([above, paged])
    }

    private func page(_ blocks: [Centraid_Core_V1_RoomBlock]) -> AnyView {
        AnyView(RoomReadyContent(
            blocks: blocks,
            search: nil,
            readable: false,
            callbacks: callbacks
        ))
    }

    private var callbacks: RoomCallbacks {
        RoomCallbacks(
            tap: { [weak self] in self?.asked.append($0) },
            send: { _, _, _ in },
            change: { _, _, _ in }, canvas: { _ in },
            photoPaths: nil, photoTilePaths: nil, videoSource: nil, documentFile: nil, photoScope: ""
        )
    }

    private func row(_ id: String) -> Centraid_Core_V1_RoomBlock {
        var block = Centraid_Core_V1_RoomBlock()
        block.row.selectorID = id
        block.row.title = id
        return block
    }

    func testLongRowSectionsDeferWorkExceptForMixedOrReorderableContent() {
        var section = Centraid_Core_V1_RoomSection()
        section.blocks = [row("short")]
        XCTAssertFalse(RoomSectionBlock.defersRows(in: section))

        section.blocks = (0..<64).map { row("person/\($0)") }
        section.rail = true
        XCTAssertTrue(RoomSectionBlock.defersRows(in: section))
        section.blocks[63].row.moveSelectorID = "move"
        XCTAssertFalse(RoomSectionBlock.defersRows(in: section))
        section.blocks[63].prose.text = "More"
        XCTAssertFalse(RoomSectionBlock.defersRows(in: section))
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

    func testAPageWithOneTallBlockKeepsItsHeightAsItIsScrolled() throws {
        let blocks: [Centraid_Core_V1_RoomBlock] = [
            .with { $0.hero.title = "Everyday card"; $0.hero.lines = ["Card, never used"] },
            .with {
                $0.facts.facts = ["Name on the card", "Card number", "Expiry", "Security code", "Brand"].map { label in
                    .with { $0.label = label; $0.value = "Not set yet"; $0.copySelectorID = label }
                }
            },
            .with { $0.prose.text = "Copies stay until they expire." },
            .with { $0.section.heading = "Linked"; $0.section.blocks = [row("link/add")] },
            .with { $0.prose.text = "Created today" },
        ]
        XCTAssertEqual(try heights(of: page(blocks)).count, 1)
    }

    func testAChatKeepsItsHeightAsItIsScrolled() throws {
        let thread = Centraid_Core_V1_RoomChatThread.with {
            $0.messages = (0..<24).map { index in
                .with {
                    $0.key = "message/\(index)"
                    $0.mine = index % 2 == 0
                    $0.text = String(repeating: "Two trains leave before nine. ", count: index % 2 == 0 ? 1 : 1 + index * 3 % 20)
                }
            }
        }
        XCTAssertEqual(try heights(of: RoomChatThreadBlock(thread: thread, callbacks: callbacks)).count, 1)
    }

    /// Every height a page has while it is scrolled down, up and down. A page that guesses one moves what is on
    /// the screen, which moves the guess, and that can go on without end.
    private func heights(of view: some View) throws -> Set<CGFloat> {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIHostingController(rootView: NavigationStack { view }.dynamicTypeSize(.accessibility5))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        settle()
        let scroll = try XCTUnwrap(scrollView(in: window))
        XCTAssertGreaterThan(scroll.contentSize.height, scroll.bounds.height)
        var heights: Set<CGFloat> = []
        for step in 0..<600 {
            let along = CGFloat(step % 200) / 199
            scroll.contentOffset.y = (scroll.contentSize.height - scroll.bounds.height) * (step / 200 == 1 ? 1 - along : along)
            RunLoop.main.run(until: Date().addingTimeInterval(0.004))
            heights.insert(scroll.contentSize.height)
        }
        return heights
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
