import XCTest

final class BackupBandTests: XCTestCase {
    @MainActor
    func testChatHomeAndALinkLeaveTheBackupPlace() {
        let app = XCUIApplication()
        app.launchEnvironment["CENTRAID_DEV_SEED"] = ProcessInfo.processInfo.environment["CENTRAID_DEV_SEED"]
        app.launch()
        func el(_ id: String) -> XCUIElement { app.descendants(matching: .any)[id].firstMatch }
        func tapBand(_ share: CGFloat) {
            app.coordinate(withNormalizedOffset: .zero)
                .withOffset(CGVector(dx: app.frame.width * share, dy: app.frame.height - 48)).tap()
        }
        func openBackup() {
            tapBand(0.7)
            XCTAssertTrue(el("backup").waitForExistence(timeout: 10), "Backup opens")
        }
        XCTAssertTrue(el("tab/home").waitForExistence(timeout: 40))

        openBackup()
        tapBand(0.5)
        XCTAssertTrue(el("backup").waitForNonExistence(timeout: 10), "Chat leaves Backup")
        XCTAssertTrue(el("tab/chat").waitForExistence(timeout: 10))
        XCTAssertTrue(el("tab/chat").isSelected, "Chat is the place the tap chose")

        openBackup()
        tapBand(0.18)
        XCTAssertTrue(el("backup").waitForNonExistence(timeout: 10), "Home leaves Backup")

        openBackup()
        app.open(URL(string: "centraid://open/health")!)
        XCTAssertTrue(el("backup").waitForNonExistence(timeout: 10), "a link leaves Backup for its page")
    }
}
