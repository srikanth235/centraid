import UIKit
import XCTest
@testable import CentraidApp

@MainActor
final class FrontPageTests: XCTestCase {
    func testASheetAskedForWhileAMenuClosesOpensOverThePageLeftBehind() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        let page = UIViewController()
        window.rootViewController = page
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let menu = UIViewController()
        await withCheckedContinuation { shown in page.present(menu, animated: false) { shown.resume() } }

        menu.dismiss(animated: true)
        XCTAssertTrue(menu.isBeingDismissed)
        let sheet = UIViewController()
        let shown = await withCheckedContinuation { done in FrontPage.present(sheet) { done.resume(returning: $0) } }

        XCTAssertTrue(shown)
        XCTAssertTrue(page.presentedViewController === sheet)
    }
}
