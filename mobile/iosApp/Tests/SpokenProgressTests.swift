import SwiftUI
import XCTest

@testable import CentraidApp

@MainActor
final class SpokenProgressTests: XCTestCase {
    override func setUp() {
        super.setUp()
        AccessibilityTree.turnOn()
    }

    private func drawn(_ view: some View) -> UIWindow {
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 402, height: 874))
        window.rootViewController = UIHostingController(rootView: view)
        window.makeKeyAndVisible()
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        return window
    }

    func testTheBackupBarSaysWhatItIsAndHowFarItGot() throws {
        let state = Centraid_Core_V1_BackupHomeState.with { state in
            state.data.card = .with {
                $0.title = "Backing up"
                $0.running = true
                $0.progressKnown = true
                $0.progressFraction = 0.4
            }
        }
        let window = drawn(BackupHomeView(state: state, shell: ShellModel.shared, send: { _ in }, open: { _ in }))
        defer { window.isHidden = true }
        let bar = try XCTUnwrap(AccessibilityTree.element("backup-progress", in: window))
        XCTAssertEqual(bar.accessibilityLabel, "Backing up")
        XCTAssertEqual(bar.accessibilityValue, "40 percent")
    }
}
