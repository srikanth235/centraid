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

    func testRoomProgressUsesTheKitBarWhenThereIsNoSpokenCount() throws {
        var progress = Centraid_Core_V1_RoomProgress.with {
            $0.label = "Importing"
            $0.done = 2
            $0.total = 5
        }
        let window = drawn(RoomProgressBlock(progress: progress, onTap: { _ in }))
        defer { window.isHidden = true }
        let bar = try XCTUnwrap(AccessibilityTree.first(in: window) { $0.accessibilityLabel == "Importing" })
        XCTAssertEqual(bar.accessibilityValue, "40 percent")

        progress.countLabel = "2 of 5"
        let counted = drawn(RoomProgressBlock(progress: progress, onTap: { _ in }))
        defer { counted.isHidden = true }
        XCTAssertNotNil(AccessibilityTree.first(in: counted) { $0.accessibilityLabel == "2 of 5" })
        XCTAssertNil(AccessibilityTree.first(in: counted) { $0.accessibilityValue == "40 percent" })
    }

    func testAnEditSliderSaysWhatItChangesAndItsValue() throws {
        let slider = Centraid_Core_V1_RoomPhotoSlider.with {
            $0.label = "Warmth"
            $0.valueLabel = "+64"
            $0.value = 64
            $0.least = -100
            $0.most = 100
        }
        let callbacks = RoomCallbacks(
            tap: { _ in }, send: { _, _, _ in }, change: { _, _, _ in }, canvas: { _ in },
            photoPaths: nil, photoTilePaths: nil, videoSource: nil, documentFile: nil, photoScope: ""
        )
        let window = drawn(PhotoSliderCard(slider: slider, selectorID: "edit/slider", callbacks: callbacks))
        defer { window.isHidden = true }
        let track = try XCTUnwrap(AccessibilityTree.element("edit/slider", in: window))
        XCTAssertEqual(track.accessibilityLabel, "Warmth")
        XCTAssertEqual(track.accessibilityValue, "+64")
    }

    func testASetupStepIsSpokenWithItsNumber() {
        let guide = Centraid_Core_V1_SetupGuide.with {
            $0.title = "Set up your computer"
            $0.steps = [
                .with { $0.title = "Install the program"; $0.detail = "On your computer." },
                .with { $0.title = "Start it"; $0.detail = "Leave it open." },
            ]
        }
        let window = drawn(SetupGuideView(guide: guide, onReady: {}))
        defer { window.isHidden = true }
        for spoken in ["1, Install the program, On your computer.", "2, Start it, Leave it open."] {
            XCTAssertNotNil(AccessibilityTree.first(in: window) { $0.accessibilityLabel == spoken }, spoken)
        }
    }
}
