import SwiftUI
import XCTest

@testable import CentraidApp

final class StatusLineDismissTests: XCTestCase {
    func testASwipeDownOrSidewaysDismissesADoneLine() {
        XCTAssertTrue(StatusLineDismiss.dismisses(CGSize(width: 0, height: 40)))
        XCTAssertTrue(StatusLineDismiss.dismisses(CGSize(width: -70, height: 4)))
        XCTAssertTrue(StatusLineDismiss.dismisses(CGSize(width: 60, height: 0)))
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
        typealias SetAutomation = @convention(c) (Bool) -> Void
        if let library = dlopen("/usr/lib/libAccessibility.dylib", RTLD_NOW),
           let symbol = dlsym(library, "_AXSSetAutomationEnabled") {
            unsafeBitCast(symbol, to: SetAutomation.self)(true)
        }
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

    func testADoneLineARefusalAndAProgressLineAllOfferDismiss() {
        XCTAssertTrue(customActionNames(of: line(.done)).contains(KitWords.DISMISS))
        XCTAssertTrue(customActionNames(of: line(.unspecified, refused: true)).contains(KitWords.DISMISS))
        XCTAssertTrue(customActionNames(of: line(.unspecified)).contains(KitWords.DISMISS))
    }
}
