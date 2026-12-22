import SwiftUI
import XCTest

@testable import CentraidApp

@MainActor
final class VaultDamagedViewTests: XCTestCase {
    private var window: UIWindow?
    private var retried = 0
    private var restored = 0

    override func setUp() {
        super.setUp()
        typealias SetAutomation = @convention(c) (Bool) -> Void
        if let library = dlopen("/usr/lib/libAccessibility.dylib", RTLD_NOW),
           let symbol = dlsym(library, "_AXSSetAutomationEnabled") {
            unsafeBitCast(symbol, to: SetAutomation.self)(true)
        }
    }

    override func tearDown() {
        window?.isHidden = true
        window = nil
        super.tearDown()
    }

    private func show(_ issue: ScreenStore.VaultIssue, restorable: Bool = true) -> UIViewController {
        let view = VaultDamagedView(
            issue: issue, proceed: { self.retried += 1 },
            restoreCopy: restorable ? { self.restored += 1 } : nil)
        let host = UIHostingController(rootView: view)
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let window = scene.map(UIWindow.init(windowScene:)) ?? UIWindow()
        window.rootViewController = host
        window.makeKeyAndVisible()
        self.window = window
        settle(host)
        return host
    }

    private func settle(_ host: UIViewController) {
        host.view.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.6))
    }

    private func element(_ identifier: String, in root: UIViewController) -> NSObject? {
        var seen = Set<ObjectIdentifier>()
        func walk(_ object: Any?, depth: Int) -> NSObject? {
            guard depth < 24, let object = object as? NSObject, seen.insert(ObjectIdentifier(object)).inserted else { return nil }
            let named = NSSelectorFromString("accessibilityIdentifier")
            if object.responds(to: named), object.perform(named)?.takeUnretainedValue() as? String == identifier {
                return object
            }
            var children: [Any] = (object as? UIView)?.subviews ?? []
            children += object.accessibilityElements ?? []
            let count = object.accessibilityElementCount()
            for index in 0..<(count == NSNotFound ? 0 : max(0, count)) {
                if let child = object.accessibilityElement(at: index) { children.append(child) }
            }
            for child in children {
                if let found = walk(child, depth: depth + 1) { return found }
            }
            return nil
        }
        return walk(root.view, depth: 0)
    }

    private func press(_ identifier: String, in root: UIViewController) throws {
        let target = try XCTUnwrap(element(identifier, in: root), identifier)
        XCTAssertTrue(target.accessibilityActivate(), identifier)
        settle(root)
    }

    func testAnUnavailableVaultAsksBeforeRestoringAndCancelChangesNothing() throws {
        let host = show(.unavailable)
        try press("vault-unavailable-restore", in: host)
        var sheet = try XCTUnwrap(host.presentedViewController)
        try press("kit-confirm-cancel", in: sheet)
        RunLoop.main.run(until: Date().addingTimeInterval(0.6))
        XCTAssertNil(host.presentedViewController)
        XCTAssertEqual(restored, 0)

        try press("vault-unavailable-restore", in: host)
        sheet = try XCTUnwrap(host.presentedViewController)
        try press("kit-confirm-yes", in: sheet)
        XCTAssertEqual(restored, 1)
        XCTAssertEqual(retried, 0)
    }

    func testTryAgainStillRetries() throws {
        let host = show(.unavailable)
        try press("vault-damaged-restore", in: host)
        XCTAssertEqual(retried, 1)
        XCTAssertEqual(restored, 0)
    }

    func testOtherPagesAndAPageWithoutTheAnswerDrawOneButton() {
        XCTAssertNil(element("vault-unavailable-restore", in: show(.partialUnavailable)))
        XCTAssertNil(element("vault-unavailable-restore", in: show(.unavailable, restorable: false)))
    }

    func testTheSheetSaysWhatTheBoardSays() {
        let confirm = VaultDamagedView.restoreConfirm
        XCTAssertEqual(confirm.title, KitWords.VAULT_RESTORE_COPY_TITLE)
        XCTAssertEqual(confirm.body, KitWords.VAULT_RESTORE_COPY_LINE)
        XCTAssertEqual(confirm.confirmLabel, KitWords.VAULT_DAMAGED_RESTORE)
        XCTAssertFalse(confirm.destructive)
    }
}
