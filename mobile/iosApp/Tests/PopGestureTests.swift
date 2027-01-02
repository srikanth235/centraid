import SwiftUI
import UIKit
import XCTest

@testable import CentraidApp

/// THE EDGE SWIPE BACK WORKS WITH THE SYSTEM'S BACK BUTTON HIDDEN (#1202). Every page draws its own
/// chevron, and UIKit puts the interactive pop gesture away with the system button.
@MainActor
final class PopGestureTests: XCTestCase {
    private struct FullWidthTarget: UIViewRepresentable {
        let target: UIView
        func makeUIView(context: Context) -> UIView { target }
        func updateUIView(_ view: UIView, context: Context) {}
    }

    func testLeadingSwipeDoesNotInterceptTapsOnTheFirstPhoto() throws {
        let target = UIView()
        let view = FullWidthTarget(target: target)
            .overlay(alignment: .leading) { EdgeSwipeHome { XCTFail("Unexpected navigation") } }
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 402, height: 400))
        window.rootViewController = UIHostingController(rootView: view)
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        window.layoutIfNeeded()
        let bounds = target.convert(target.bounds, to: window)
        XCTAssertGreaterThan(bounds.width, EdgeSwipeHome.width)
        for x: CGFloat in [2, 12, 22] {
            let point = CGPoint(x: bounds.minX + x, y: bounds.midY)
            let hit = try XCTUnwrap(window.hitTest(point, with: nil))
            XCTAssertTrue(hit === target)
        }
    }

    func testTheChatDrawerUsesTheSameLeadingSwipeWithoutCoveringTaps() {
        var room = Centraid_Core_V1_Room()
        room.kind = .chat
        room.header.keys = [.with { key in
            key.role = .leading
            key.selectorID = "chats"
        }]
        XCTAssertEqual(EdgeSwipeHome.navigationSelector(in: room, active: true), "chats")
        XCTAssertNil(EdgeSwipeHome.navigationSelector(in: room, active: false))
        room.search.open = true
        XCTAssertNil(EdgeSwipeHome.navigationSelector(in: room, active: true))
    }

    func testTheNavigationControllerIsTheDelegateOfTheEdgeSwipe() {
        let nav = UINavigationController(rootViewController: UIViewController())
        nav.loadViewIfNeeded()
        XCTAssertTrue(nav.interactivePopGestureRecognizer?.delegate === nav)
    }

    func testOnlyAnAppRootWithAHomeActionCanSwipeHome() {
        var room = Centraid_Core_V1_Room()
        room.kind = .appPlace
        XCTAssertNil(EdgeSwipeHome.selector(in: room))
        room.band.homeSelectorID = "band/home"
        XCTAssertEqual(EdgeSwipeHome.selector(in: room), "band/home")

        room.search.open = true
        XCTAssertNil(EdgeSwipeHome.selector(in: room))
        room.search.open = false
        room.selection.on = true
        XCTAssertNil(EdgeSwipeHome.selector(in: room))
        room.selection.on = false
        room.header.back.selectorID = "back"
        XCTAssertNil(EdgeSwipeHome.selector(in: room))

        room.clearHeader()
        for kind: Centraid_Core_V1_RoomKind in [.home, .pushedPage, .editor, .sheet, .stage, .chat] {
            room.kind = kind
            XCTAssertNil(EdgeSwipeHome.selector(in: room))
        }
    }

    func testAnActivePushedRoomUsesItsOwnBackActionInsteadOfHome() {
        var room = Centraid_Core_V1_Room()
        room.kind = .pushedPage
        room.ready = .init()
        room.band.homeSelectorID = "band/home"
        XCTAssertNil(EdgeSwipeHome.navigationSelector(in: room, active: true))
        room.header.back.selectorID = "back/to-inbox"
        XCTAssertEqual(EdgeSwipeHome.navigationSelector(in: room, active: true), "back/to-inbox")
        XCTAssertNil(EdgeSwipeHome.navigationSelector(in: room, active: false))

        room.selection.on = true
        XCTAssertNil(EdgeSwipeHome.navigationSelector(in: room, active: true))
        room.selection.on = false
        room.search.open = true
        XCTAssertNil(EdgeSwipeHome.navigationSelector(in: room, active: true))
        room.search.open = false
        room.header.lockup = .init()
        XCTAssertNil(EdgeSwipeHome.navigationSelector(in: room, active: true))
        room.header.clearLockup()
        room.loading = .init()
        XCTAssertNil(EdgeSwipeHome.navigationSelector(in: room, active: true))
    }

    func testEdgeNavigationDoesNotCancelAnEditorOrSheet() {
        var room = Centraid_Core_V1_Room()
        room.ready = .init()
        room.header.back.selectorID = "cancel"
        for kind: Centraid_Core_V1_RoomKind in [.editor, .sheet, .stage, .drawer, .chat, .systemPlace, .home] {
            room.kind = kind
            XCTAssertNil(EdgeSwipeHome.navigationSelector(in: room, active: true))
        }
    }

    func testHomeRequiresAPredominantlyInwardSwipeFromTheLeadingEdge() {
        XCTAssertTrue(EdgeSwipeHome.accepts(CGSize(width: 90, height: -12), rightToLeft: false))
        XCTAssertTrue(EdgeSwipeHome.accepts(CGSize(width: -90, height: 12), rightToLeft: true))
        XCTAssertFalse(EdgeSwipeHome.accepts(CGSize(width: 90, height: 12), rightToLeft: true))
        XCTAssertFalse(EdgeSwipeHome.accepts(CGSize(width: -90, height: 12), rightToLeft: false))
        XCTAssertFalse(EdgeSwipeHome.accepts(CGSize(width: 12, height: 1), rightToLeft: false))
        XCTAssertFalse(EdgeSwipeHome.accepts(CGSize(width: 90, height: 120), rightToLeft: false))
    }

    func testTheSwipeBeginsOnlyWithAPageToGoBackTo() {
        XCTAssertFalse(UINavigationController.popMayBegin(depth: 1))
        XCTAssertTrue(UINavigationController.popMayBegin(depth: 2))
    }
}
