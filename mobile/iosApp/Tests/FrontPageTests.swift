import SwiftUI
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

    func testASheetAskedForInTheTurnThatClosesAnotherIsNotClosedWithIt() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        let question = OpenQuestion()
        let page = UIHostingController(rootView: QuestionPage(question: question))
        window.rootViewController = page
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        await until { page.presentedViewController?.isBeingPresented == false }

        question.open = false
        let sheet = UIViewController()
        FrontPage.present(sheet)

        await until { page.presentedViewController === sheet && !sheet.isBeingPresented }
        XCTAssertTrue(page.presentedViewController === sheet)
    }

    private func until(_ holds: @escaping @MainActor () -> Bool) async {
        await fulfillment(of: [expectation(for: NSPredicate { _, _ in MainActor.assumeIsolated { holds() } }, evaluatedWith: nil)], timeout: 20)
    }
}

@Observable
@MainActor
private final class OpenQuestion {
    var open = true
}

private struct QuestionPage: View {
    @Bindable var question: OpenQuestion

    var body: some View {
        Color.clear.sheet(isPresented: $question.open) { Color.clear }
    }
}
