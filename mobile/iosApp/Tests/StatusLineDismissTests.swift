import SwiftUI
import XCTest

@testable import CentraidApp

final class StatusLineDismissTests: XCTestCase {
    func testASwipeDownOrSidewaysDismissesADoneLine() {
        XCTAssertTrue(StatusLineDismiss.dismisses(CGSize(width: 0, height: 40)))
        XCTAssertTrue(StatusLineDismiss.dismisses(CGSize(width: -70, height: 4)))
        XCTAssertTrue(StatusLineDismiss.dismisses(CGSize(width: 60, height: 0)))
    }

    func testAKeyOfAFewWordsStandsUnderTheSentence() {
        XCTAssertFalse(StatusLineVerb.standsBelow("Undo", largest: false))
        XCTAssertFalse(StatusLineVerb.standsBelow("Try again", largest: false))
        XCTAssertTrue(StatusLineVerb.standsBelow("Do the same for all Corner Grocer", largest: false))
        XCTAssertTrue(StatusLineVerb.standsBelow("Undo", largest: true))
    }

    func testANudgeOrAnUpwardDragDoesNot() {
        XCTAssertFalse(StatusLineDismiss.dismisses(CGSize(width: 10, height: 12)))
        XCTAssertFalse(StatusLineDismiss.dismisses(CGSize(width: 0, height: -60)))
    }
}

@MainActor
final class StatusLineDismissActionTests: XCTestCase {
    override func setUp() {
        super.setUp()
        AccessibilityTree.turnOn()
    }

    private func customActionNames(of status: Centraid_Core_V1_StatusLine) -> [String] {
        let host = UIHostingController(rootView: StatusLineView(status: status, onAct: {}))
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 402, height: 874))
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.view.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        var names: [String] = []
        var seen = Set<ObjectIdentifier>()
        func walk(_ object: Any?, depth: Int = 0) {
            guard depth < 12, let object = object as? NSObject, seen.insert(ObjectIdentifier(object)).inserted else { return }
            names += (object.accessibilityCustomActions ?? []).map(\.name)
            if let view = object as? UIView { view.subviews.forEach { walk($0, depth: depth + 1) } }
            (object.accessibilityElements ?? []).forEach { walk($0, depth: depth + 1) }
            let count = object.accessibilityElementCount()
            for index in 0..<(count == NSNotFound ? 0 : max(0, count)) {
                walk(object.accessibilityElement(at: index), depth: depth + 1)
            }
        }
        walk(host.view)
        return names
    }

    private func line(_ kind: Centraid_Core_V1_StatusKind, refused: Bool = false) -> Centraid_Core_V1_StatusLine {
        var status = Centraid_Core_V1_StatusLine()
        status.sentence = "Person added"
        status.kind = kind
        status.refused = refused
        return status
    }

    func testRoomMessagesAndLocalNoticesShareFieldsButRouteActionsIndependently() {
        var line = Centraid_Core_V1_RoomStatusLine.with {
            $0.sentence = "Unable to read file"
            $0.refused = true
            $0.actionLabel = "Retry"
            $0.actionSelectorID = "docs/retry"
            $0.seq = 42
        }
        var calls: [String] = []
        let room = StatusLineView(roomStatus: line) { calls.append($0) }
        XCTAssertEqual(room.status.sentence, line.sentence)
        XCTAssertEqual(room.status.actionLabel, line.actionLabel)
        XCTAssertTrue(room.status.refused)
        XCTAssertEqual(room.status.seq, 42)
        XCTAssertEqual(room.identifier, "docs/retry")
        XCTAssertNil(room.onDismiss)
        room.onAct?()

        let notice = StatusLineView(notice: line) { calls.append("dismiss") }
        XCTAssertEqual(notice.status, room.status)
        XCTAssertEqual(notice.identifier, "status-dismiss")
        notice.onAct?()
        notice.onDismiss?()
        XCTAssertEqual(calls, ["docs/retry", "dismiss", "dismiss"])

        line.actionSelectorID = ""
        line.kind = .done
        let passive = StatusLineView(roomStatus: line) { _ in XCTFail("A passive message cannot dispatch") }
        XCTAssertEqual(passive.status.kind, .done)
        XCTAssertNil(passive.onAct)
    }

    func testADoneLineARefusalAndAProgressLineAllOfferDismiss() {
        XCTAssertTrue(customActionNames(of: line(.done)).contains(KitWords.DISMISS))
        XCTAssertTrue(customActionNames(of: line(.unspecified, refused: true)).contains(KitWords.DISMISS))
        XCTAssertTrue(customActionNames(of: line(.unspecified)).contains(KitWords.DISMISS))
    }
}

@MainActor
final class StatusLineReturnTests: XCTestCase {
    override func setUp() {
        super.setUp()
        AccessibilityTree.turnOn()
    }

    private final class Shown: ObservableObject {
        @Published var status: Centraid_Core_V1_StatusLine
        init(_ status: Centraid_Core_V1_StatusLine) { self.status = status }
    }

    private struct Page: View {
        @ObservedObject var shown: Shown
        var body: some View { StatusLineView(status: shown.status) }
    }

    private func line(_ seq: UInt64) -> Centraid_Core_V1_StatusLine {
        var status = Centraid_Core_V1_StatusLine()
        status.sentence = "Paired with Study computer"
        status.kind = .done
        status.seq = seq
        return status
    }

    private func settle() { RunLoop.main.run(until: Date().addingTimeInterval(0.5)) }

    private func dismissAction(in root: UIView) -> UIAccessibilityCustomAction? {
        var seen = Set<ObjectIdentifier>()
        func walk(_ object: Any?, depth: Int = 0) -> UIAccessibilityCustomAction? {
            guard depth < 12, let object = object as? NSObject, seen.insert(ObjectIdentifier(object)).inserted else { return nil }
            if let action = (object.accessibilityCustomActions ?? []).first(where: { $0.name == KitWords.DISMISS }) { return action }
            var children: [Any?] = (object as? UIView)?.subviews ?? []
            children += object.accessibilityElements ?? []
            let count = object.accessibilityElementCount()
            children += (0..<(count == NSNotFound ? 0 : max(0, count))).map { object.accessibilityElement(at: $0) }
            for child in children { if let found = walk(child, depth: depth + 1) { return found } }
            return nil
        }
        return walk(root)
    }

    func testAMessageThatWentStaysGoneWhenItsPageComesBackAndANewOneShows() throws {
        let shown = Shown(line(1))
        let page = UIHostingController(rootView: Page(shown: shown))
        let stack = UINavigationController(rootViewController: page)
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 402, height: 874))
        window.rootViewController = stack
        window.makeKeyAndVisible()
        settle()

        let dismiss = try XCTUnwrap(dismissAction(in: page.view))
        _ = dismiss.actionHandler?(dismiss)
        settle()
        XCTAssertNil(dismissAction(in: page.view))

        stack.pushViewController(UIViewController(), animated: false)
        settle()
        stack.popViewController(animated: false)
        settle()
        XCTAssertNil(dismissAction(in: page.view))

        shown.status = line(2)
        settle()
        XCTAssertNotNil(dismissAction(in: page.view))
    }
}

@MainActor
final class StatusLineVerbTests: XCTestCase {
    override func setUp() {
        super.setUp()
        AccessibilityTree.turnOn()
    }

    private func verbWidth(beside sentence: String, width: CGFloat) -> CGFloat {
        var status = Centraid_Core_V1_StatusLine()
        status.sentence = sentence
        status.actionLabel = "Undo"
        status.kind = .done
        let host = UIHostingController(rootView: StatusLineView(status: status, onAct: {}))
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: width, height: 400))
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.view.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        var found: CGFloat = 0
        var seen = Set<ObjectIdentifier>()
        func walk(_ object: Any?, depth: Int = 0) {
            guard depth < 12, let object = object as? NSObject, seen.insert(ObjectIdentifier(object)).inserted else { return }
            if object.accessibilityTraits.contains(.button), object.accessibilityLabel == "Undo" {
                found = object.accessibilityFrame.width
            }
            if let view = object as? UIView { view.subviews.forEach { walk($0, depth: depth + 1) } }
            (object.accessibilityElements ?? []).forEach { walk($0, depth: depth + 1) }
            let count = object.accessibilityElementCount()
            for index in 0..<(count == NSNotFound ? 0 : max(0, count)) {
                walk(object.accessibilityElement(at: index), depth: depth + 1)
            }
        }
        walk(host.view)
        return found
    }

    func testTheVerbKeepsItsWholeWidthBesideAShortAndALongSentence() {
        let whole = verbWidth(beside: "Done", width: 402)
        XCTAssertGreaterThan(whole, 0)
        XCTAssertEqual(verbWidth(beside: "Done", width: 150), whole, accuracy: 0.5)
        XCTAssertEqual(
            verbWidth(beside: "Moved the quarterly planning reminder to the trash", width: 150),
            whole,
            accuracy: 0.5
        )
    }
}
