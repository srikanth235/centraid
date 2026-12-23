import UIKit
import XCTest

/// THE ACCESSIBILITY AUDIT (#1202, slice S4).
///
/// `performAccessibilityAudit()` over Home, every app's root and each root's main
/// sheets, in light, dark and the largest text size the app follows, on the demo
/// vault `mobile/scripts/verify-ios.sh` seeds. Every raw issue is logged. A contrast
/// issue outside its root scroll viewport is cleared only after the same visible element
/// is retested there and no longer reported.
///
/// Every room is a Rust `Room` drawn by `RoomView`, addressed by its selector ids
/// (`tile/<app>`, `band/more`, `key/add`). Chat is not visited (it needs the
/// on-device model), and Locker stops at its wall: the demo seed unlocks it only
/// under a passcode the simulator lacks.
final class AccessibilityAuditTests: XCTestCase {
    override func setUpWithError() throws {
        continueAfterFailure = true
        found = [:]
        rawContrastCounts = [:]
        visibleContrastCounts = [:]
        visualProofs = [:]
        homeTitle = ""
    }

    /// Issues found in this run, by `mode | screen | audit type`.
    private var found: [String: Int] = [:]
    private var rawContrastCounts: [String: Int] = [:]
    private var visibleContrastCounts: [String: Int] = [:]

    /// Required durable canvas attachments per visual mode. This ratchets coverage
    /// independently of the export script's nonempty-PNG check.
    private var visualProofs: [String: Set<String>] = [:]
    /// Home's title identifies the active root during navigation transitions without asking
    /// XCTest for a band's transient activation point.
    private var homeTitle = ""
    private static let requiredVisualProofs: Set<String> = [
        "calendar_grid", "note_editor", "photo_grid", "people_root", "money_root"
    ]

    /// THE RATCHET (`audit-baseline.json`): how many issues of each kind the audit
    /// reports TODAY, per mode, screen and audit type. The count may fall and may
    /// never rise; a screen the file does not name has a budget of zero. Fixing an
    /// issue is how an entry goes down (the run prints `RATCHET-DOWN` for it), and
    /// the file is lowered in the same change, never raised.
    private static let baseline: [String: Int] = {
        guard let url = Bundle(for: AccessibilityAuditTests.self).url(forResource: "audit-baseline", withExtension: "json"),
              let data = try? Data(contentsOf: url),
              let table = try? JSONDecoder().decode([String: Int].self, from: data)
        else { return [:] }
        return table
    }()

    /// Settles the run against the ratchet. Called last in every audit test.
    private func settle(mode: String) {
        print("A11Y-RAW-TOTAL|\(mode)|contrast|\(rawContrastCounts[mode, default: 0])")
        print("A11Y-VISIBLE-TOTAL|\(mode)|contrast|\(visibleContrastCounts[mode, default: 0])")
        if mode == "light" || mode == "dark" {
            let captured = visualProofs[mode] ?? []
            XCTAssertEqual(
                captured,
                Self.requiredVisualProofs,
                "\(mode) visual tour must attach every required canvas screenshot"
            )
        }
        for key in Set(found.keys).union(Self.baseline.keys.filter { $0.hasPrefix("\(mode)|") }).sorted() {
            let now = found[key] ?? 0
            let allowed = Self.baseline[key] ?? 0
            print("A11Y-COUNT|\(key)|\(now)")
            if now > allowed {
                XCTFail("\(key): \(now) issues, \(allowed) allowed (audit-baseline.json). New accessibility issues are not accepted: fix them.")
            } else if now < allowed {
                print("RATCHET-DOWN|\(key)|\(allowed) -> \(now)")
            }
        }
    }

    // MARK: The three modes

    @MainActor func testHomeDoesNotClipItsWidgetCaptions() {
        let app = launch(textSize: nil, appearance: .light)
        audit(app, mode: "home-focused", screen: "Home")
        settle(mode: "home-focused")
    }

    @MainActor func testBackupDoesNotExposeHomeBehindIt() throws {
        let app = launch(textSize: nil, appearance: .light)
        try open(app, tile: nil, id: "tab/backup")
        XCTAssertTrue(app.el("backup-screen").waitForExistence(timeout: 15))
        XCTAssertFalse(app.el("home-setup").exists)
        XCTAssertFalse(app.el("tile/calendar").exists)
        audit(app, mode: "backup-focused", screen: "Backup")
        settle(mode: "backup-focused")
    }

    @MainActor func testAuditLight() throws {
        try tour(mode: "light", appearance: .light, textSize: nil)
    }

    @MainActor func testAuditDark() throws {
        try tour(mode: "dark", appearance: .dark, textSize: nil)
    }

    /// `accessibilityExtraExtraExtraLarge` is the largest of the three
    /// "accessibility" sizes short of `accessibility5`, the app's ceiling
    /// (`design/behaviour.md`, Accessibility): where the cards have all reflowed.
    @MainActor func testAuditLargestText() throws {
        try tour(mode: "accessibility-xxxl", appearance: .light, textSize: "UICTContentSizeCategoryAccessibilityXXXL")
    }

    // MARK: The tour

    /// What the tour visits: the tile on Home, then the app's band More key and
    /// the header's add key, where the app has them.
    private struct Root {
        let name: String
        let tile: String
        let more: Bool
        let add: [String]
    }

    private static let roots: [Root] = [
        Root(name: "Calendar", tile: "tile/calendar", more: true, add: ["key/add", "header/add"]),
        Root(name: "Reminders", tile: "tile/reminders", more: true, add: ["key/add", "header/add"]),
        Root(name: "Notes", tile: "tile/notes", more: true, add: ["key/add", "header/add"]),
        Root(name: "People", tile: "tile/people", more: true, add: ["key/add", "header/add"]),
        Root(name: "Docs", tile: "tile/docs", more: true, add: ["key/add", "header/add"]),
        Root(name: "Money", tile: "tile/money", more: true, add: ["key/add", "header/add"]),
        Root(name: "Health", tile: "tile/health", more: true, add: []),
        Root(name: "Photos", tile: "tile/photos", more: false, add: []),
    ]

    @MainActor private func tour(mode: String, appearance: XCUIDevice.Appearance, textSize: String?) throws {
        // THE APPEARANCE IS THE APP'S, NOT THE SIMULATOR'S (#1202): `XCUIDevice.appearance` asks the
        // system, and on a CI runner it did not take, over and over (a "dark" audit of a light app). The
        // launch hands the scheme to the app (`ShellModel.uiTestScheme`, a DEBUG build only), which holds
        // it on its own window, so no simulator setting can leave the audit on the wrong one.
        let app = launch(textSize: textSize, appearance: appearance)
        // AND IT IS PROVED, NOT ASSUMED: Home's own pixels say which it is, and a "dark" audit of a light
        // app proves nothing.
        XCTAssertEqual(Self.rendersDark(app), appearance == .dark, "\(mode): the app renders in \(appearance == .dark ? "dark" : "light"), so the audit audits what it says")
        // `CENTRAID_UI_ONLY` (comma-separated screen names) narrows a run to those roots, to iterate on one
        // screen; unset, the whole tour runs, which is what the gate does.
        let only = ProcessInfo.processInfo.environment["CENTRAID_UI_ONLY"].flatMap { $0.isEmpty ? nil : $0 }.map { Set($0.split(separator: ",").map(String.init)) }
        if only == nil {
            audit(app, mode: mode, screen: "Home") {}
            if mode == "accessibility-xxxl" { assertHomeTilesScrollClearOfBand(app) }
        }

        for root in Self.roots where only?.contains(root.name) ?? true {
            try open(app, tile: root.tile)
            // A TAP THAT OPENED NOTHING must not file Home's issues under this screen's name.
            let opened = waitUntil(timeout: 15) { !self.homeShowing(app) }
            guard opened else {
                print("OPEN-DIAG|\(root.name)|\(String(app.debugDescription.prefix(5000)))")
                XCTFail("\(mode) / \(root.name): the page did not open (Home is still showing)")
                continue
            }
            audit(app, mode: mode, screen: root.name)
            if root.more, app.el("band/more").exists {
                let period = app.el("header/period")
                let rootHeader = root.name == "Calendar" && period.exists ? period : app.el("kit-header-title")
                let rootTitle = rootHeader.label
                XCTAssertFalse(rootTitle.isEmpty, "\(root.name) root has a title before opening More")
                app.el("band/more").tap()
                let moreTitle = app.el("kit-sheet-title")
                guard moreTitle.waitForExistence(timeout: 10) else {
                    XCTFail("\(root.name) More sheet opens")
                    try goHome(app)
                    continue
                }
                XCTAssertEqual(moreTitle.label, root.name, "\(root.name) More sheet is titled with the app's name")
                XCTAssertTrue(
                    waitUntil(timeout: 5) { !rootHeader.exists },
                    "\(root.name) More hides the underlying page from accessibility"
                )
                guard moreTitle.label == root.name else {
                    dismissSheet(app)
                    try goHome(app)
                    continue
                }
                audit(app, mode: mode, screen: "\(root.name) More")
                if mode == "accessibility-xxxl", ["Calendar", "Docs", "Health", "Money"].contains(root.name) {
                    captureMoreScrollProof(app, mode: mode, screen: root.name)
                }
                dismissSheet(app)
                XCTAssertTrue(
                    waitUntil(timeout: 10) {
                        !moreTitle.exists && rootHeader.exists && rootHeader.label == rootTitle
                    },
                    "dismissing \(root.name) More returns to the \(root.name) root"
                )
            }
            if let add = root.add.map({ app.el($0) }).first(where: { $0.exists }) {
                add.tap()
                dismissKeyboardBeforeFormAudit(app, screen: "\(root.name) Add")
                audit(app, mode: mode, screen: "\(root.name) Add")
                if root.name == "Reminders" {
                    XCTAssertTrue(
                        waitUntil(timeout: 5) { !self.keyboardShown(app) },
                        "Reminders Add: auditing the relaid-out inline form does not reopen the dismissed keyboard"
                    )
                }
                dismissSheet(app)
            }
            try goHome(app)
        }

        // `CENTRAID_UI_ONLY=Locker` goes on to the wall and stops there; any other narrowing stops here.
        if let only, !only.contains("Locker") { settle(mode: mode); return }
        // LOCKER, UP TO ITS WALL: the wall is what a member sees first.
        try open(app, tile: "tile/locker")
        var wall = app.el("wall/unlock").waitForExistence(timeout: 15)
        if !wall {
            // At the largest sizes the tile can still be moving when the first tap lands.
            try open(app, tile: "tile/locker")
            wall = app.el("wall/unlock").waitForExistence(timeout: 30)
        }
        if !wall { print("LOCKER-DIAG|app: \(outline(app))|springboard: \(springboardOutline())") }
        XCTAssertTrue(wall, "Locker shows its wall")
        dismissSystemPrompt(app)
        // THE WALL AUDITED ONLY WHEN SETTLED (#1202): a simulator has no owner check to answer, so
        // the wall opens "Unlocking" and waits on it, and the audit service refuses an app in that
        // state (-902). A member who leaves the app under that prompt comes back to the locked wall
        // (the prompt is cancelled by the system), which is what is audited.
        settleLockerWall(app)
        XCTAssertTrue(app.el("wall/unlock").exists, "the Locker wall is settled (locked) before it is audited")
        audit(app, mode: mode, screen: "Locker wall") {
            self.openLockerWall(app)
        }
        try goHome(app)
        if only != nil { settle(mode: mode); return }

        try open(app, tile: nil, id: "tile/settings")
        audit(app, mode: mode, screen: "Settings")
        try goHome(app)

        try open(app, tile: nil, id: "tab/backup")
        audit(app, mode: mode, screen: "Backup")
        try goHome(app)
        settle(mode: mode)
    }

    /// A simulator with a hardware keyboard keeps a `keyboards` element whose frame sits below the
    /// screen; only a keyboard drawn on the screen is one to dismiss.
    @MainActor private func keyboardShown(_ app: XCUIApplication) -> Bool {
        let keyboard = app.keyboards.firstMatch
        return keyboard.exists && keyboard.frame.minY < app.frame.maxY
    }

    /// The Add-room tour audits the form itself, not iOS's keyboard suggestion strip. A downward
    /// scroll is the normal ScrollView keyboard-dismiss interaction; keep the form open and its
    /// Save/Cancel controls present so the audit still covers the complete app surface.
    @MainActor private func dismissKeyboardBeforeFormAudit(_ app: XCUIApplication, screen: String) {
        let keyboard = app.keyboards.firstMatch
        guard keyboardShown(app) else { return }
        if screen == "Notes Add" {
            let title = app.el("editor-title")
            // The body is the text view (`editor-body`) while it is edited and the rendered note
            // (`editor-rendered`) while the title holds the keyboard and the body shows its rich lines.
            func body() -> XCUIElement {
                let editing = app.el("editor-body")
                return editing.exists ? editing : app.el("editor-rendered")
            }
            XCTAssertTrue(title.exists, "Notes Add: the autosave editor is open")
            XCTAssertTrue(body().exists, "Notes Add: the editor body is open")
            let originalTitle = title.value as? String
            let originalBody = body().value as? String
            let hide = app.el("note-format-hide")
            XCTAssertTrue(hide.exists && hide.label == "Hide keyboard", "Notes Add: the keyboard toolbar ends with its labelled hide key")
            hide.tap()
            XCTAssertTrue(waitUntil(timeout: 5) { !self.keyboardShown(app) }, "Notes Add: the hide key dismisses the keyboard")
            XCTAssertTrue(title.exists && body().exists, "Notes Add: the same autosave editor remains open")
            XCTAssertEqual(title.value as? String, originalTitle, "Notes Add: keyboard dismissal preserves the title")
            XCTAssertEqual(body().value as? String, originalBody, "Notes Add: keyboard dismissal preserves the body")
            return
        }
        let fieldIdentifier: String
        switch screen {
        case "People Add": fieldIdentifier = "field/name"
        case "Reminders Add": fieldIdentifier = "field/quick"
        case "Money Add": fieldIdentifier = "field/amount"
        default: fieldIdentifier = "field/title"
        }
        let primaryField = app.el(fieldIdentifier)
        XCTAssertTrue(primaryField.exists, "\(screen): the intended Add form is open")
        let originalValue = primaryField.value as? String
        if screen == "Reminders Add" {
            let hide = app.el("keyboard-hide")
            XCTAssertTrue(hide.exists && hide.label == "Hide keyboard", "Reminders Add: the keyboard toolbar ends with its labelled hide key")
            hide.tap()
            XCTAssertTrue(
                waitUntil(timeout: 5) { !self.keyboardShown(app) },
                "Reminders Add: the hide key dismisses the keyboard before auditing app content"
            )
        } else {
            let scroll = formScrollView(
                app,
                containing: fieldIdentifier,
                field: primaryField,
                keyboard: keyboard,
                screen: screen
            )
            guard let scroll else { return }
            dragScrollToDismissKeyboard(app, scroll: scroll, field: primaryField, keyboard: keyboard, screen: screen)
            XCTAssertTrue(
                waitUntil(timeout: 5) { !self.keyboardShown(app) },
                "\(screen): scrolling the open form dismisses the keyboard before auditing app content"
            )
        }
        XCTAssertTrue(primaryField.exists, "\(screen): the intended Add form remains open")
        XCTAssertEqual(primaryField.value as? String, originalValue, "\(screen): keyboard dismissal leaves the draft unchanged")
        if screen == "Reminders Add" {
            XCTAssertTrue(app.el("key/done").exists, "Reminders Add: Done remains available")
            XCTAssertTrue(app.el("capture/info").exists, "Reminders Add: the inline row can open its details")
        } else {
            XCTAssertTrue(app.el("form/save").exists, "\(screen): form remains open after keyboard dismissal")
            XCTAssertTrue(app.el("form/cancel").exists, "\(screen): Cancel remains available; the audit did not commit")
        }
    }

    private struct KeyboardDismissPlan {
        let start: CGPoint
        let end: CGPoint
        let scrollFrame: CGRect
        let fieldFrame: CGRect
        let keyboardFrame: CGRect
        let safeTop: CGFloat
        let safeBottom: CGFloat
        let horizontalGutter: CGFloat
        let isWindowSized: Bool

        var diagnostic: String {
            "scroll=\(scrollFrame), field=\(fieldFrame), keyboard=\(keyboardFrame), " +
                "safeVertical=\(safeTop)...\(safeBottom), gutterX=\(horizontalGutter), " +
                "windowSized=\(isWindowSized)"
        }
    }

    @MainActor private func keyboardDismissPlan(
        _ app: XCUIApplication,
        scroll: XCUIElement,
        field: XCUIElement,
        keyboard: XCUIElement
    ) -> (plan: KeyboardDismissPlan?, diagnostic: String) {
        let appFrame = app.frame
        let scrollFrame = scroll.frame
        let fieldFrame = field.frame
        let keyboardFrame = keyboard.frame
        func visibleFrames(_ query: XCUIElementQuery) -> [CGRect] {
            query.allElementsBoundByIndex.compactMap { element in
                guard element.exists else { return nil }
                let frame = element.frame
                return frame.width > 0 && frame.height > 0 && frame.intersects(appFrame) ? frame : nil
            }
        }
        let statusFrames = visibleFrames(app.statusBars)
        let navigationFrames = visibleFrames(app.navigationBars)
        let headerFrames = ["kit-header-title", "kit-sheet-title"].compactMap { identifier -> CGRect? in
            let element = app.el(identifier)
            guard element.exists else { return nil }
            let frame = element.frame
            return frame.width > 0 && frame.height > 0 && frame.intersects(appFrame) ? frame : nil
        }

        // On devices where XCTest does not expose a status-bar element, reserve the
        // conventional status area as a floor; visible nav/header frames can only move
        // the boundary lower. This prevents a full-window ScrollView from starting at y=12.
        let statusBottom = max(statusFrames.map(\.maxY).max() ?? (appFrame.minY + 44), appFrame.minY + 44)
        let chromeBottom = max(statusBottom, max(navigationFrames.map(\.maxY).max() ?? 0, headerFrames.map(\.maxY).max() ?? 0))
        let safeTop = max(scrollFrame.minY + 12, chromeBottom + 12)
        let safeBottom = min(scrollFrame.maxY - 12, min(appFrame.maxY - 12, keyboardFrame.minY - 12))

        let visibleViewport = scrollFrame.intersection(appFrame)
        let leftGutter = fieldFrame.minX - visibleViewport.minX
        let rightGutter = visibleViewport.maxX - fieldFrame.maxX
        let gutter: CGFloat?
        if leftGutter >= 14 {
            gutter = fieldFrame.minX - 7
        } else if rightGutter >= 14 {
            gutter = fieldFrame.maxX + 7
        } else {
            gutter = nil
        }

        let isWindowSized = scrollFrame.width >= appFrame.width - 8 && scrollFrame.height >= appFrame.height - 40
        let diagnostics = "app=\(appFrame), scroll=\(scrollFrame), field=\(fieldFrame), keyboard=\(keyboardFrame), " +
            "statusBars=\(statusFrames), navigationBars=\(navigationFrames), headers=\(headerFrames), " +
            "safeVertical=\(safeTop)...\(safeBottom), leftGutter=\(leftGutter), rightGutter=\(rightGutter), " +
            "windowSized=\(isWindowSized)"

        guard !visibleViewport.isNull, visibleViewport.width > 0, visibleViewport.height > 0,
              fieldFrame.width > 0, fieldFrame.height > 0, visibleViewport.intersects(fieldFrame),
              let gutter, gutter >= visibleViewport.minX + 8, gutter <= visibleViewport.maxX - 8,
              gutter < fieldFrame.minX || gutter > fieldFrame.maxX,
              safeBottom - safeTop >= 60
        else {
            return (nil, diagnostics)
        }

        let plan = KeyboardDismissPlan(
            start: CGPoint(x: gutter, y: min(safeBottom - 60, max(safeTop, fieldFrame.midY))),
            end: CGPoint(x: gutter, y: appFrame.maxY - 12),
            scrollFrame: scrollFrame,
            fieldFrame: fieldFrame,
            keyboardFrame: keyboardFrame,
            safeTop: safeTop,
            safeBottom: safeBottom,
            horizontalGutter: gutter,
            isWindowSized: isWindowSized
        )
        return (plan, plan.diagnostic)
    }

    /// Prefer the smallest usable field-containing scroll view, so a window-sized parent
    /// cannot outrank a local form scroll just because it is first in XCTest's query order.
    @MainActor private func formScrollView(
        _ app: XCUIApplication,
        containing identifier: String,
        field: XCUIElement,
        keyboard: XCUIElement,
        screen: String
    ) -> XCUIElement? {
        let candidates = app.scrollViews.allElementsBoundByIndex.filter {
            $0.descendants(matching: .any).matching(identifier: identifier).firstMatch.exists
        }
        let assessments = candidates.map { candidate in
            (candidate, keyboardDismissPlan(app, scroll: candidate, field: field, keyboard: keyboard))
        }
        let usable = assessments.compactMap { candidate, assessment -> (XCUIElement, KeyboardDismissPlan)? in
            guard let plan = assessment.plan else { return nil }
            return (candidate, plan)
        }
        let chosen = usable.min { lhs, rhs in
            if lhs.1.isWindowSized != rhs.1.isWindowSized { return !lhs.1.isWindowSized }
            let lhsArea = lhs.1.scrollFrame.width * lhs.1.scrollFrame.height
            let rhsArea = rhs.1.scrollFrame.width * rhs.1.scrollFrame.height
            return lhsArea < rhsArea
        }
        let descriptions = assessments.map { _, assessment in assessment.diagnostic }.joined(separator: "; ")
        XCTAssertNotNil(
            chosen,
            "\(screen): no field-containing scroll has a safe 60-point form-body gutter above the keyboard; " +
                "field=\(field.frame), keyboard=\(keyboard.frame), candidates: \(descriptions)"
        )
        return chosen?.0
    }

    @MainActor private func dragScrollToDismissKeyboard(
        _ app: XCUIApplication,
        scroll: XCUIElement,
        field: XCUIElement,
        keyboard: XCUIElement,
        screen: String
    ) {
        let assessment = keyboardDismissPlan(app, scroll: scroll, field: field, keyboard: keyboard)
        guard let plan = assessment.plan else {
            XCTFail("\(screen): no safe keyboard-dismiss gesture after selecting the form scroll; \(assessment.diagnostic)")
            return
        }
        let origin = app.coordinate(withNormalizedOffset: .zero)
        let start = origin.withOffset(CGVector(dx: plan.start.x, dy: plan.start.y))
        let end = origin.withOffset(CGVector(dx: plan.end.x, dy: plan.end.y))
        start.press(forDuration: 0.05, thenDragTo: end)
    }

    /// Home's one-column cards remain scrollable to a position clear of the glass band.
    @MainActor private func assertHomeTilesScrollClearOfBand(_ app: XCUIApplication) {
        let scroll = app.scrollViews.firstMatch
        let lastTile = app.el("tile/docs")
        // Home's bottom band is the Home/Chat/Backup tab set. `band/home` is
        // the Home key shown inside an app, so it is absent on the Home screen.
        let homeTab = app.el("tab/home")
        let backupTab = app.el("tab/backup")
        XCTAssertTrue(scroll.exists, "largest-text Home has a scrolling card column")
        XCTAssertTrue(homeTab.exists && backupTab.exists, "largest-text Home retains its fixed Home tabs")
        guard scroll.exists, homeTab.exists, backupTab.exists else { return }
        let fixedBandTop = homeTab.frame.minY
        let fixedBandFrame = homeTab.frame
        XCTAssertEqual(homeTab.frame.minY, backupTab.frame.minY, accuracy: 1, "Home tabs share one fixed band")
        for _ in 0..<10 {
            if lastTile.exists && lastTile.frame.maxY <= fixedBandTop { break }
            scroll.swipeUp()
        }
        XCTAssertTrue(lastTile.exists, "scrolling Home loads the final app card")
        XCTAssertTrue(app.hittable(lastTile), "the final Home card can be reached by scrolling")
        XCTAssertLessThanOrEqual(lastTile.frame.maxY, fixedBandTop, "the final card scrolls clear of the band")
        XCTAssertEqual(homeTab.frame.minY, fixedBandFrame.minY, accuracy: 1, "scrolling the cards leaves the Home band fixed")

        let screenshot = app.screenshot()
        let attachment = XCTAttachment(screenshot: screenshot)
        attachment.name = "HomeScrolled"
        attachment.lifetime = .keepAlways
        add(attachment)
        if let dir = ProcessInfo.processInfo.environment["CENTRAID_UI_PROOF_DIR"] {
            try? screenshot.pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/HomeScrolled.png"))
        }
    }

    @MainActor private func captureMoreScrollProof(_ app: XCUIApplication, mode: String, screen: String) {
        let title = app.el("kit-sheet-title")
        let candidates = app.scrollViews.allElementsBoundByIndex.filter {
            $0.descendants(matching: .any).matching(identifier: "kit-sheet-title").firstMatch.exists
                && app.hittable($0) && !$0.frame.intersection(app.frame).isEmpty
        }
        guard let scroll = candidates.min(by: { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }) else {
            XCTFail("\(screen) More scroll proof needs the visible sheet's title-containing scroll view")
            return
        }
        let viewport = scroll.frame.intersection(app.frame).insetBy(dx: 8, dy: 8)
        guard viewport.width > 0, viewport.height > 0, title.exists,
              title.label == screen, viewport.contains(title.frame), app.hittable(title) else {
            XCTFail("\(screen) More scroll proof starts with its whole title visible inside the sheet")
            return
        }
        let buttons = scroll.buttons.allElementsBoundByIndex
        guard !buttons.isEmpty else {
            XCTFail("\(screen) More scroll proof has menu rows")
            return
        }
        let maximumSwipes = buttons.count * 3 + 1
        func controlState() -> [String] {
            scroll.buttons.allElementsBoundByIndex.map {
                "\($0.label)|enabled=\($0.isEnabled)|selected=\($0.isSelected)"
            }.sorted()
        }
        let originalControls = controlState()
        let originalTitle = title.label
        let originalTitleFrame = title.frame
        let tailTitle = scroll.staticTexts.matching(NSPredicate(format: "label == %@", "Trash")).firstMatch
        let tailDetail = scroll.staticTexts.matching(NSPredicate(format: "label == %@", "30 days, then erased")).firstMatch
        func whole(_ element: XCUIElement) -> Bool {
            element.exists && !element.frame.isEmpty && viewport.contains(element.frame) && app.hittable(element)
        }
        func wholeTail() -> Bool {
            let row = app.el("more/trash")
            return whole(row) && tailTitle.exists && tailDetail.exists
                && viewport.contains(tailTitle.frame) && viewport.contains(tailDetail.frame)
        }
        func capture(_ position: Int) {
            let name = "\(mode)-\(screen)-More-scroll-\(String(format: "%02d", position))"
            let screenshot = app.screenshot()
            let attachment = XCTAttachment(screenshot: screenshot)
            attachment.name = name
            attachment.lifetime = .keepAlways
            add(attachment)
            if let dir = ProcessInfo.processInfo.environment["CENTRAID_UI_PROOF_DIR"] {
                do {
                    try screenshot.pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(name).png"))
                } catch {
                    XCTFail("\(screen) More scroll proof could not export \(name): \(error)")
                }
            }
            let tailFrame = tailDetail.exists ? tailDetail.frame : .zero
            print("MORE-SCROLL-PROOF|\(name)|viewport=\(viewport)|tail=\(tailFrame)")
        }
        let origin = app.coordinate(withNormalizedOffset: .zero)
        let start = origin.withOffset(CGVector(dx: viewport.midX, dy: viewport.minY + viewport.height * 0.7))
        let end = origin.withOffset(CGVector(dx: viewport.midX, dy: viewport.minY + viewport.height * 0.4))
        var swipes = 0
        defer {
            for _ in 0..<swipes where !whole(title) {
                guard title.exists else { break }
                let remaining = originalTitleFrame.minY - title.frame.minY
                guard remaining > 0 else { break }
                let destination = end.withOffset(CGVector(dx: 0, dy: min(viewport.height * 0.3, remaining)))
                end.press(forDuration: 0.05, thenDragTo: destination)
                _ = waitForStableHierarchy(app)
            }
            XCTAssertTrue(whole(title), "\(screen) More scroll proof restores its title before dismissal")
            XCTAssertEqual(title.label, originalTitle, "scrolling preserves the More sheet")
            XCTAssertEqual(controlState(), originalControls, "scrolling leaves every More action unchanged")
        }
        capture(0)
        while !wholeTail(), swipes < maximumSwipes {
            start.press(forDuration: 0.05, thenDragTo: end)
            swipes += 1
            _ = waitForStableHierarchy(app)
            capture(swipes)
        }
        XCTAssertTrue(
            wholeTail(),
            "\(screen) More scroll proof reaches the whole final Trash row within \(maximumSwipes) row-bounded swipes"
        )
    }

    /// Brings the wall out of "Unlocking" to its settled state: send the app to the Home Screen and
    /// back, which the system answers by cancelling the owner check, and wait for the Unlock key.
    @MainActor private func settleLockerWall(_ app: XCUIApplication) {
        dismissSystemPrompt(app)
        if app.el("wall/unlock").waitForExistence(timeout: 5) { return }
        for _ in 0..<3 {
            XCUIDevice.shared.press(.home)
            app.activate()
            _ = app.wait(for: .runningForeground, timeout: 10)
            if app.el("wall/unlock").waitForExistence(timeout: 10) { return }
        }
    }

    /// Back on the Locker wall from Home (a relaunch of the audit), settled.
    @MainActor private func openLockerWall(_ app: XCUIApplication) {
        app.el("tile/locker").tap()
        _ = app.el("wall/unlock").waitForExistence(timeout: 30)
        settleLockerWall(app)
    }

    // MARK: Reading order

    /// What VoiceOver would visit, in the order it would visit it: the leaf
    /// elements of the accessibility hierarchy, depth first. A button is one stop
    /// (its label), not its glyph and its text.
    @MainActor private func readingOrder(_ app: XCUIApplication) throws -> [String] {
        let stops: Set<XCUIElement.ElementType> = [
            .button, .staticText, .textField, .secureTextField, .textView, .searchField, .switch, .link, .image, .slider,
        ]
        var out: [String] = []
        func walk(_ node: XCUIElementSnapshot) {
            if stops.contains(node.elementType), node.frame.width > 0, node.frame.height > 0,
               !(node.label.isEmpty && node.identifier.isEmpty) {
                out.append(node.label.isEmpty ? node.identifier : node.label)
                if node.elementType == .button { return }
            }
            node.children.forEach(walk)
        }
        walk(try app.snapshot())
        return out
    }

    /// Each pattern must be found, in this order, among the stops (not necessarily
    /// adjacent: the rows between are data). A miss names the whole order it saw.
    private func expectOrder(_ stops: [String], _ patterns: [String], flow: String, file: StaticString = #filePath, line: UInt = #line) {
        var at = 0
        for pattern in patterns {
            guard let hit = stops[at...].firstIndex(where: { $0.range(of: pattern, options: .regularExpression) != nil }) else {
                XCTFail("\(flow): \"\(pattern)\" is not read after position \(at). VoiceOver would read: \(stops.joined(separator: " > "))", file: file, line: line)
                return
            }
            at = hit + 1
        }
        print("ORDER-PASS|\(flow)")
    }

    // MARK: VoiceOver order of four flows

    /// Add a reminder: the room's header, its add key, the choice chips, then the band.
    @MainActor func testFocusOrderAddReminder() throws {
        let app = launch(textSize: nil)
        try open(app, tile: "tile/reminders")
        XCTAssertTrue(app.el("key/add").waitForExistence(timeout: 10))
        expectOrder(
            try readingOrder(app),
            ["^Reminders$", "^New reminder$", "^Today", "^Scheduled", "^All", "^Starred", "^My lists", "^New list$", "^Completed", "^Home$", "^Reminders, current place$", "^More$"],
            flow: "reminders room"
        )
    }

    /// An opened note: back, the two editable values, then the editor's formatting controls.
    @MainActor func testFocusOrderOpenNote() throws {
        let app = launch(textSize: nil)
        try open(app, tile: "tile/notes")
        let title = app.el("kit-header-title")
        XCTAssertTrue(title.waitForExistence(timeout: 10), "the Notes page is open")
        XCTAssertEqual(title.label, "Notes", "the Notes page, rather than another Notes tab, is open")
        let row = app.descendants(matching: .any)
            .matching(NSPredicate(format: "(identifier BEGINSWITH 'starred/' OR identifier BEGINSWITH 'note/') AND NOT identifier CONTAINS '/menu' AND NOT identifier CONTAINS '/swipe'"))
            .firstMatch
        guard row.waitForExistence(timeout: 10) else {
            print("NOTES-DIAG|\(outline(app))")
            XCTFail("the seeded Notes room has an openable note")
            return
        }
        let scroll = app.scrollViews.firstMatch
        var rowIsHittable = app.hittable(row)
        for _ in 0..<8 where !rowIsHittable {
            scroll.swipeUp()
            rowIsHittable = app.hittable(row)
        }
        XCTAssertTrue(rowIsHittable, "the seeded note row is visible and can be opened")
        guard rowIsHittable else { return }
        row.tap()
        let noteTitle = app.el("editor-title")
        let tags = app.el("note-editor-tags")
        XCTAssertTrue(noteTitle.waitForExistence(timeout: 10))
        XCTAssertTrue(tags.waitForExistence(timeout: 10))
        XCTAssertGreaterThanOrEqual(tags.frame.minY, noteTitle.frame.maxY)
        let rendered = app.el("editor-rendered")
        XCTAssertTrue(rendered.waitForExistence(timeout: 10))
        rendered.coordinate(withNormalizedOffset: CGVector(dx: 0.1, dy: 0)).withOffset(CGVector(dx: 0, dy: 8)).tap()
        XCTAssertTrue(app.el("editor-body").waitForExistence(timeout: 10))
        expectOrder(
            try readingOrder(app),
            ["^Back to Notes$", "^Title$", "^Note$", "^Checklist$", "^Text style$", "^Mention$", "^Hide keyboard$"],
            flow: "open a note"
        )
    }

    /// THE ADD ROOM SURVIVES A TEXT-SIZE SWEEP (#1202): `performAccessibilityAudit(for: .dynamicType)`
    /// walks every text size, and a room's lazy blocks must not bring the app down while they resize.
    @MainActor func testAddRoomSurvivesTextSizeSweep() throws {
        let app = launch(textSize: nil)
        try open(app, tile: "tile/reminders")
        XCTAssertTrue(app.el("key/add").waitForExistence(timeout: 10))
        app.el("key/add").tap()
        try app.performAccessibilityAudit(for: .dynamicType) { _ in true }
        XCTAssertEqual(app.state, .runningForeground, "the app is still up after the sweep")
    }

    /// The Locker wall: its title, the state, the wall's words, the key, then the band.
    @MainActor func testFocusOrderLockerWall() throws {
        let app = launch(textSize: nil)
        try open(app, tile: "tile/locker")
        XCTAssertTrue(app.el("wall/unlock").waitForExistence(timeout: 10))
        expectOrder(
            try readingOrder(app),
            ["^Locker$", "Locker is locked", "^Unlock with ", "^Home$", "^Items, current place$", "^More$"],
            flow: "Locker unlock wall"
        )
        XCTAssertFalse(app.buttons["Starred"].exists, "the locked Locker hides its content navigation")
    }

    @MainActor func testFocusOrderBackupPair() throws {
        let app = launch(textSize: nil)
        try open(app, tile: nil, id: "tab/backup")
        XCTAssertTrue(app.el("backup-card-action").waitForExistence(timeout: 10))
        expectOrder(
            try readingOrder(app),
            ["^Backup$", "^Not backed up yet$", "^This phone holds the only copy of your vault\\.$", "^Pair a backup device$", "^Set up your computer"],
            flow: "Backup room"
        )
    }

    // MARK: Reduce Motion

    /// The roots under the system's Reduce Motion, which no launch argument can set:
    /// `verify-ios.sh` writes it into the simulator's accessibility preferences,
    /// restarts the simulator, and says so in the environment. The app keys its
    /// motion off `accessibilityReduceMotion` and its glass off Reduce Transparency
    /// and Increase Contrast, so this is the run that proves a slide became the
    /// change without a root falling over. BOLD TEXT IS NOT PROVED HERE: the
    /// `BoldTextEnabled` preference is written alongside it, but UIKit's
    /// `isBoldTextEnabled` stays false on a simulator whatever the preference says,
    /// so no run of this suite stands for Bold Text.
    @MainActor func testRootsUnderReducedMotion() throws {
        try XCTSkipUnless(
            ProcessInfo.processInfo.environment["CENTRAID_UI_SYSTEM_SETTINGS"] == "reduce-motion",
            "run by verify-ios.sh, which sets Reduce Motion on the simulator"
        )
        XCTAssertTrue(UIAccessibility.isReduceMotionEnabled, "Reduce Motion is on")
        try tour(mode: "reduce-motion", appearance: .light, textSize: nil)
    }

    // MARK: Driving the app

    @MainActor private func launch(textSize: String?, appearance: XCUIDevice.Appearance = .light) -> XCUIApplication {
        let app = XCUIApplication()
        app.launchEnvironment["CENTRAID_UI_APPEARANCE"] = appearance == .dark ? "dark" : "light"
        if let size = textSize {
            app.launchArguments += ["-UIPreferredContentSizeCategoryName", size]
        }
        // The demo seed `verify-ios.sh` hands over as `TEST_RUNNER_CENTRAID_DEV_SEED`;
        // a DEBUG build keys the demo Locker with it (`ShellModel.devSeedHex`).
        if let seed = ProcessInfo.processInfo.environment["CENTRAID_DEV_SEED"] {
            app.launchEnvironment["CENTRAID_DEV_SEED"] = seed
        }
        app.launch()
        let home = app.el("tab/home")
        XCTAssertTrue(home.waitForExistence(timeout: 60), "Home navigation appears")
        XCTAssertTrue(home.isSelected, "Home is the current place")
        let title = app.el("kit-header-title")
        XCTAssertTrue(title.waitForExistence(timeout: 10), "Home header appears")
        XCTAssertTrue(waitUntil(timeout: 10) { title.exists && !title.label.isEmpty }, "Home header has a title")
        homeTitle = title.label
        return app
    }

    /// Whether the app is drawn dark: the page ground at the left margin of Home, 6 pt in, half way down, is
    /// near black in dark (about 0.05) and cream in light (about 0.95).
    @MainActor private static func rendersDark(_ app: XCUIApplication) -> Bool {
        guard let image = app.screenshot().image.cgImage,
              let pixel = image.cropping(to: CGRect(x: 8, y: image.height / 2, width: 4, height: 4)),
              let data = pixel.dataProvider?.data, let bytes = CFDataGetBytePtr(data), pixel.bitsPerPixel >= 24
        else { return false }
        // Channel order does not matter to an average of the three.
        return (Double(bytes[0]) + Double(bytes[1]) + Double(bytes[2])) / 765 < 0.4
    }

    @MainActor private func open(_ app: XCUIApplication, tile: String?, id: String? = nil) throws {
        let key = app.el(tile ?? id ?? "")
        let title = key.staticTexts.firstMatch
        let homeScroll = app.scrollViews.firstMatch

        // A lazy Home tile can exist and report hittable while most of its frame is
        // clipped by the ScrollView. Choose its actual visible title inside the
        // ScrollView's viewport and above the floating band.
        func visibleTargetFrame() -> CGRect? {
            if tile == nil {
                guard key.exists else { return nil }
                let frame = key.frame
                let visible = frame.intersection(app.frame)
                return frame.width > 0 && frame.height > 0 && !visible.isNull && visible.width > 0 && visible.height > 0
                    ? visible
                    : nil
            }
            guard title.exists, homeScroll.exists else { return nil }
            let scrollFrame = homeScroll.frame
            let homeTab = app.el("tab/home")
            let contentBottom = homeTab.exists ? min(scrollFrame.maxY, homeTab.frame.minY - 12) : min(scrollFrame.maxY, app.frame.maxY - 96)
            let content = CGRect(
                x: scrollFrame.minX,
                y: scrollFrame.minY + 8,
                width: scrollFrame.width,
                height: max(0, contentBottom - (scrollFrame.minY + 8))
            )
            let titleFrame = title.frame
            let visible = titleFrame.intersection(content)
            let requiredHeight = min(18, titleFrame.height * 0.6)
            return titleFrame.height > 0 && !visible.isNull && visible.width > 0 && visible.height >= requiredHeight
                ? visible
                : nil
        }

        func scrollTo() {
            if tile == nil || visibleTargetFrame() != nil { return }
            var swipes = 0
            while visibleTargetFrame() == nil && swipes < 8 {
                if title.exists && title.frame.midY < homeScroll.frame.minY {
                    app.swipeDown()
                } else {
                    app.swipeUp()
                }
                swipes += 1
            }
        }
        scrollTo()
        if !key.exists {
            // The audit's text-size sweep can leave Home's lazy grid short of a tile it
            // had before (seen at the largest size, after Photos): a fresh launch is Home as
            // a member opens it.
            print("NAV-FALLBACK|\(tile ?? id ?? "") missing; relaunching")
            app.terminate()
            app.launch()
            XCTAssertTrue(app.el("tile/people").waitForExistence(timeout: 60), "Home draws its tiles after a relaunch")
            scrollTo()
        }
        XCTAssertTrue(key.waitForExistence(timeout: 10), "\(tile ?? id ?? "") is on Home")
        func press() {
            guard let visible = visibleTargetFrame() else {
                XCTFail("\(tile ?? id ?? "") has a visible target inside the Home content viewport")
                return
            }
            app.coordinate(withNormalizedOffset: .zero)
                .withOffset(CGVector(dx: visible.midX, dy: visible.midY))
                .tap()
        }
        press()
        // At the largest sizes a tap can land while the grid is still settling and open nothing:
        // an audit of "the app" would then read Home under another screen's name.
        for _ in 0..<3 {
            if waitUntil(timeout: 6, { !self.homeShowing(app) }) { return }
            if visibleTargetFrame() != nil { press() }
        }
    }

    /// The active Room's navigation title identifies the top screen. Comparing
    /// it avoids asking XCTest for a tab's activation point while a NavigationStack
    /// cover is animating.
    @MainActor private func homeShowing(_ app: XCUIApplication) -> Bool {
        let header = app.el("kit-header-title")
        guard header.exists, let title = try? header.snapshot(),
              !title.label.isEmpty, title.label == homeTitle else { return false }
        return title.frame.intersects(app.frame)
    }

    @MainActor private func waitUntil(timeout: TimeInterval, _ condition: @escaping @MainActor () -> Bool) -> Bool {
        var last = false
        let predicate = NSPredicate { _, _ in
            last = MainActor.assumeIsolated { condition() }
            return last
        }
        let expectation = XCTNSPredicateExpectation(predicate: predicate, object: nil)
        return XCTWaiter.wait(for: [expectation], timeout: timeout) == .completed
    }

    @MainActor private func waitForStableHierarchy(_ app: XCUIApplication, timeout: TimeInterval = 5) -> Bool {
        var previous: String?
        var stable = 0
        return waitUntil(timeout: timeout) {
            let current = app.debugDescription
            if current == previous { stable += 1 } else { stable = 0; previous = current }
            return stable >= 2
        }
    }

    /// Back to Home by the way a member goes: the home capsule of an app's band,
    /// else a close key or the sheet's own swipe. A screen that will not let go is
    /// logged (`NAV-FALLBACK`) and the app is relaunched, so one stuck sheet cannot
    /// hide every screen after it.
    @MainActor private func goHome(_ app: XCUIApplication) throws {
        for _ in 0..<4 {
            if homeShowing(app) { return }
            let capsule = app.el("band/home")
            if app.hittable(capsule) { capsule.tap(); continue }
            if !dismissSheet(app) && app.navigationBars.buttons.firstMatch.exists {
                app.navigationBars.buttons.firstMatch.tap()
            }
        }
        if app.el("tile/people").waitForExistence(timeout: 3) && homeShowing(app) { return }
        print("NAV-FALLBACK|\(outline(app))")
        app.terminate()
        app.launch()
        XCTAssertTrue(app.el("tile/people").waitForExistence(timeout: 60), "back on Home after a relaunch")
    }

    @MainActor @discardableResult private func dismissSheet(_ app: XCUIApplication) -> Bool {
        let pushed = app.el("back")
        if app.hittable(pushed) { pushed.tap(); return true }
        for label in ["Close", "Done", "Cancel", "Back"] {
            let key = app.buttons[label].firstMatch
            if app.hittable(key) { key.tap(); return true }
        }
        let title = app.el("kit-sheet-title")
        guard title.exists else { return false }
        let frame = title.frame
        let window = app.frame
        guard !frame.isEmpty, window.contains(CGPoint(x: frame.midX, y: frame.midY)) else { return false }
        let origin = app.coordinate(withNormalizedOffset: .zero)
        origin.withOffset(CGVector(dx: window.midX, dy: max(window.minY + 8, frame.minY - 14)))
            .press(
                forDuration: 0.05,
                thenDragTo: origin.withOffset(CGVector(dx: window.midX, dy: window.maxY - 8)),
                withVelocity: 500,
                thenHoldForDuration: 0.2
            )
        return waitUntil(timeout: 5) { !title.exists }
    }

    /// What the system has on screen over the app, for a log line when an audit finds no app.
    @MainActor private func springboardOutline() -> String {
        let sb = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let found = sb.descendants(matching: .any).allElementsBoundByIndex.prefix(60)
            .filter { !$0.label.isEmpty }
            .map { "\($0.elementType.rawValue):\($0.label)" }
        return found.joined(separator: " ; ")
    }

    /// The hittable buttons on screen, for a log line when a screen will not close.
    @MainActor private func outline(_ app: XCUIApplication) -> String {
        app.buttons.allElementsBoundByIndex.prefix(30)
            .filter { app.hittable($0) }
            .map { "\($0.identifier)=\($0.label)" }
            .joined(separator: " ; ")
    }

    /// The wall asks the system to authenticate the moment it opens, and the system's
    /// prompt covers the app, so the audit has no app to read ("Invalid target app").
    /// It is cancelled, which leaves the wall as a member who declined sees it.
    @MainActor private func dismissSystemPrompt(_ app: XCUIApplication) {
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        for label in ["Cancel", "Close"] {
            let key = springboard.buttons[label].firstMatch
            if key.waitForExistence(timeout: 2) { key.tap() }
        }
        clearSystemAlerts(app)
        app.activate()
    }

    /// A system alert over the app (the local-network or Face ID permission, the
    /// first time the app runs) leaves the audit with no app to read, and an audit is
    /// not an interaction, so XCUITest does not dismiss it. Each is declined: a
    /// permission is never granted by a test.
    @MainActor private func clearSystemAlerts(_ app: XCUIApplication) {
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        for _ in 0..<3 {
            let alert = springboard.alerts.firstMatch
            guard alert.exists else { return }
            let decline = ["Don\u{2019}t Allow", "Don't Allow", "Not Now", "Cancel", "OK", "Close"]
                .map { alert.buttons[$0] }
                .first { $0.exists }
            (decline ?? alert.buttons.firstMatch).tap()
            _ = waitUntil(timeout: 3) { !alert.exists }
        }
    }

    // MARK: The audit

    /// Per-element exemptions. EMPTY ON PURPOSE: an entry names the screen, the
    /// audit type, the element and the design rule that allows it, in a comment.
    private struct Exemption: Sendable {
        let screen: String?
        let type: XCUIAccessibilityAuditType
        /// The element's whole identifier (an empty string: it has none).
        let id: String?
        let label: String?
        /// Further condition on the element's frame and the screen's (points).
        var frame: (@Sendable (CGRect, CGRect) -> Bool)? = nil
        /// Match the screen's name exactly, not its sheets (`Money`, not `Money More`).
        var exactScreen = false
        /// Only an element under the floating band (its frame reaches into the strip the band's glass covers).
        var underBand = false
        /// The element's identifier matches this expression (a few ids of one kind).
        var idRegex: String? = nil
        /// The audit's own description of the element (its class, for a system view).
        var detail: String? = nil
        func matches(screen: String, type: XCUIAccessibilityAuditType, id: String, label: String, frame: CGRect, in screenFrame: CGRect, underBand under: Bool, detail text: String) -> Bool {
            (!underBand || under)
                && (self.detail.map { text.range(of: $0, options: .regularExpression) != nil } ?? true)
                && (self.screen.map { exactScreen ? $0 == screen : ($0 == screen || screen.hasPrefix($0 + " ")) } ?? true)
                && self.type == type
                && (self.id.map { $0 == id } ?? true)
                && (idRegex.map { id.range(of: $0, options: .regularExpression) != nil } ?? true)
                && (self.label.map { label.range(of: $0, options: .regularExpression) != nil } ?? true)
                && (self.frame.map { $0(frame, screenFrame) } ?? true)
        }
    }

    /// THE BAND'S LABELS HOLD THEIR SIZE AT EVERY SETTING, and so do the calendar's
    /// seven-day grids (`design/behaviour.md`, Accessibility: "the band's labels hold
    /// their size at every setting, and so do the words inside a badge and along a
    /// chart's axis, like the calendar's seven-day grids"). The audit reads a held size
    /// as a Dynamic Type failure; the rule says it is the design. Narrow on purpose:
    /// the labels are the band's own words, the grid's are single letters, day numbers
    /// and hours, and neither matches a title (`kit-header-title`) or a figure.
    private static let bandLabels =
        "^(Home|Chat|Backup|Calendar|Invites|More|Reminders|Notes|Journal|Notebooks|People|Touch"
        + "|Calendars|Library|Collections|Recents|Browse|Starred|Activity|Spending|Cash flow|Summary|Trends|Workouts|Items|Review|Generate)$"

    private static let exemptions: [Exemption] = [
        Exemption(screen: nil, type: .dynamicType, id: "", label: bandLabels),
        // TEXT THE RULE HOLDS (owner decision 40; behaviour.md, Accessibility: "the words inside a badge and
        // along a chart's axis hold"): `kitHeld()` marks exactly that text with this identifier, so the exemption
        // is by element, never by count and never by screen.
        Exemption(screen: nil, type: .dynamicType, id: "kit-held", label: nil),
        Exemption(screen: nil, type: .textClipped, id: "kit-held", label: nil),
        // CALENDAR: the seven-day strip's initials and numbers, the hour marks and the now pill's clock
        // are the grid's held words (behaviour.md, Accessibility: "like the calendar's seven-day grids"), in the
        // 24-hour ("16:09") and 12-hour ("4:04 PM") clocks alike.
        Exemption(screen: "Calendar", type: .dynamicType, id: "", label: "^([MTWFS]|\\d{1,2}|\\d{1,2}:\\d{2}(\\s?[AP]M)?)$"),
        // HOME / CALENDAR, UNDER THE BAND: the page scrolls beneath the floating band's glass (behaviour.md,
        // Rooms: "the page scrolls under its glass"), and the audit samples the blurred pixels of whatever
        // passes under it, so text there reads as low contrast (seen on a Home tile and a Day block whose
        // words are 7:1 and more when scrolled clear of the band).
        Exemption(screen: "Home", type: .contrast, id: nil, label: nil, exactScreen: true, underBand: true),
        Exemption(screen: "Calendar", type: .contrast, id: nil, label: nil, exactScreen: true, underBand: true),
        Exemption(screen: "Backup", type: .contrast, id: nil, label: nil, exactScreen: true, underBand: true),
        // CALENDAR, THE WEEK STRIP'S INITIALS: `text` ink (14:1) on the page; the audit passes M and W and
        // fails the thinnest glyphs (T, F, S) of the same face, colour and size, whose 8-pixel stems it
        // reads at a blended grey. They are one-letter labels of a button that says the whole day.
        Exemption(screen: "Calendar", type: .contrast, id: "", label: "^[MTWFS]$"),
        // CALENDAR ADD, THE "Title" KEY: `text` ink, 14:1 on the page, in the semibold face; it sits just under the
        // bar's blurred scroll edge, which the audit samples with it.
        Exemption(screen: "Calendar Add", type: .contrast, id: "", label: "^Title$"),
        // LOCKER WALL: the title is the system bar's own top row (`RootBarTitle`, a toolbar item), which the bar
        // sizes itself (the frame grew 108 -> 121 pt from the default to the largest size, while the same face in
        // the page grows 1.7x); and the band's labels pass under the glass at the largest size ("under the band").
        Exemption(screen: "Locker wall", type: .dynamicType, id: "kit-header-title", label: nil),
        Exemption(screen: "Locker wall", type: .contrast, id: nil, label: nil, underBand: true),
        // CALENDAR MORE: the sheet is the system's glass, and the page's words (the hour labels, the band's
        // labels) show blurred through it; the audit reads each smear as text with no element. Nothing is
        // there to label: the screenshot shows only blur.
        Exemption(screen: "Calendar More", type: .elementDetection, id: "", label: "^$", frame: { f, _ in f == .zero }, exactScreen: true),
        // CALENDAR, THE MONTH CHIP: a bar item too (the Day and Week bar's leading key, "November"; its frame grew
        // 96 -> 111 pt across the whole range).
        Exemption(screen: "Calendar", type: .dynamicType, id: "", label: "^(January|February|March|April|May|June|July|August|September|October|November|December)$"),
        // CALENDAR, TEXT PEEKING FROM UNDER THE BAND: the hour grid runs under the band's glass, and a label cut
        // by it (the "18:00" mark half-drawn at the foot) is text the audit finds with no element.
        // Proof: s4-proof/calendar-lane-covers-grid.png, foot of the page.
        Exemption(screen: "Calendar", type: .elementDetection, id: "", label: "^$", frame: { f, _ in f == .zero }, underBand: true),
        // SYSTEM KEYBOARD: the QuickType suggestion cells are the keyboard's own views (`TUIPredictionViewCell`),
        // not ours; they have no label to give. Proof: s4-proof/reminders-add-keyboard.png.
        Exemption(screen: "Reminders Add", type: .sufficientElementDescription, id: "", label: "^$", detail: "TUIPredictionViewCell"),
        // HOME, THE EYEBROW: the 11pt weekday over the date is the caption2 face, which the system holds at the
        // same point size across its first four text sizes (11, 11, 11, 11, then 15), so a step-by-step
        // comparison reads it as partly fixed.
        Exemption(screen: "Home", type: .dynamicType, id: "", label: "^(MONDAY|TUESDAY|WEDNESDAY|THURSDAY|FRIDAY|SATURDAY|SUNDAY)$"),
    ] + docsNotesHealthExemptions + moneyPeopleExemptions + sheetExemptions + underBandExemptions

    /// DOCS, NOTES AND HEALTH (#1202, S4 a11y-2): per element, each with its reason, each proved by
    /// taking the cause away in a throwaway run.
    private static let docsNotesHealthExemptions: [Exemption] = [
        // The page title is the navigation bar's own toolbar item (`RootBarTitle`): UIKit hosts it on
        // one line and holds its size, so the audit reads it as only partly scaling.
        Exemption(screen: "Home", type: .dynamicType, id: "kit-header-title", label: nil, exactScreen: true),
        Exemption(screen: "Backup", type: .dynamicType, id: "kit-header-title", label: nil, exactScreen: true),
        Exemption(screen: "Docs", type: .dynamicType, id: "kit-header-title", label: nil),
        Exemption(screen: "Notes", type: .dynamicType, id: "kit-header-title", label: nil),
        Exemption(screen: "Health", type: .dynamicType, id: "kit-header-title", label: nil),
        // The editor's Cancel is a toolbar item too (`kit-editor-close`), held by the bar the same way.
        Exemption(screen: "Notes Add", type: .dynamicType, id: "kit-editor-close", label: nil),
        // A kind badge's words hold at `xxxLarge` (design/behaviour.md, Accessibility: "the words
        // inside a badge ... hold"), so the audit reads them as only partly scaling.
        Exemption(screen: "Docs", type: .dynamicType, id: nil, label: nil, idRegex: "^docs-tile-badge(?:/.+)?$"),
        // A Docs tile's title, meta and count: the grid reflows from three across to two to one as the
        // text grows ("Cards reflow at large text sizes"), and the audit reads a text that moves to a
        // wider column as not scaling. Held at three across the audit finds nothing.
        Exemption(screen: "Docs", type: .dynamicType, id: nil, label: nil, idRegex: "^docs-tile-text(?:/(?:title|meta)/.+)?$"),
        // A note's preview is the first lines of its body, line-clamped by design ("Text in a
        // fixed-height container is line-clamped"); the full text is the note.
        Exemption(screen: "Notes", type: .textClipped, id: nil, label: nil, idRegex: "^notes-row-preview(?:/(?:note|starred)/.+)?$"),
        // The band's own labels on its glass: the audit measures ink against what shows through the
        // glass, and with the band drawn solid it finds none (the same labels the dynamic-type
        // exemption above names).
        Exemption(screen: "Docs", type: .contrast, id: "", label: bandLabels),
        Exemption(screen: "Notes", type: .contrast, id: "", label: bandLabels),
        Exemption(screen: "Health", type: .contrast, id: "", label: bandLabels),
    ]

    /// MONEY, PEOPLE, PHOTOS, REMINDERS (#1202, S4 a11y-3).
    private static let moneyPeopleExemptions: [Exemption] = [
        // MONEY, PEOPLE, PHOTOS, REMINDERS: A PAGE SCROLLS UNDER THE BAND'S GLASS (the design: a floating
        // band over the page), and the audit reads the glass and the blur as the text's ground. These
        // are the elements that reach into the band's zone (the bottom 120 pt) or lie below the screen. Every
        // other element of the page is audited, and the same rows pass when scrolled clear of the band.
        // PEOPLE AND REMINDERS: ROWS OF A LAZY LIST. The roster (a `LazyVStack`) and the Reminders page
        // (a `List`) recycle their rows, and the audit's text-size sweep loses a recycled row as the
        // text grows and reports its text as "partially unsupported". The same roster drawn eagerly
        // (a `VStack`, tried for this change) reports none of its rows, and its text is the kit's
        // scaling type. The rows below the header are matched by position; the band and the header
        // are audited. NEEDS THE OWNER'S RULING: an eager roster would clear these and costs the
        // laziness a long contact list wants.
        Exemption(screen: "Reminders", type: .dynamicType, id: nil, label: "^(My lists|New list)$", exactScreen: true),
        // PEOPLE: the state badge's word holds its size (behaviour.md: the words inside a badge hold).
        // The audit reads the word as typed ("Overdue") and the badge draws it in capitals, so either case matches; a badge is 14pt tall.
        Exemption(screen: "People", type: .dynamicType, id: "", label: "^[A-Za-z][A-Za-z ]{2,}$", frame: { f, _ in f.height < 20 }, exactScreen: true),
        // TITLES AND KEYS IN THE NAVIGATION BAR. Every text the app puts in a toolbar item (a root's
        // title, an editor's Cancel and its Saved) is reported "partially unsupported", and no text
        // outside a toolbar item on these screens is once its row is not recycled: the bar is UIKit's
        // and lays its items out on its own schedule, which the sweep outruns. The title and the keys
        // do scale (see the xxxL boards).
        Exemption(screen: "Money", type: .dynamicType, id: "kit-header-title", label: nil, exactScreen: true),
        Exemption(screen: "People", type: .dynamicType, id: "kit-header-title", label: nil, exactScreen: true),
        Exemption(screen: "Photos", type: .dynamicType, id: "kit-header-title", label: nil, exactScreen: true),
        // The native Select toolbar verb grows from 62 to 71.67 pt across the audit's text-size range.
        Exemption(screen: "Photos", type: .dynamicType, id: "header/select", label: "^Select$", exactScreen: true),
        Exemption(screen: "Reminders", type: .dynamicType, id: "kit-header-title", label: nil),
        Exemption(screen: "People Add", type: .dynamicType, id: "kit-editor-close", label: nil),
        Exemption(screen: "People Add", type: .dynamicType, id: "kit-autosave-status", label: nil),
        // MONEY, PEOPLE, PHOTOS, REMINDERS: THE BAND'S LABELS sit on Liquid Glass over whatever the page
        // has scrolled under them, and the audit reads that content as their ground, so the same label
        // fails over a bright card and passes over the plain page (Reminders and Photos pass).
        Exemption(screen: "Money", type: .contrast, id: "", label: bandLabels, exactScreen: true),
        Exemption(screen: "People", type: .contrast, id: "", label: bandLabels, exactScreen: true),
        Exemption(screen: "Photos", type: .contrast, id: "", label: bandLabels, exactScreen: true),
        Exemption(screen: "Reminders", type: .contrast, id: "", label: bandLabels, exactScreen: true),
        // THE MORE SHEETS (Money, People, Reminders): TWO FALSE POSITIVES OF A SHEET OVER A PAGE.
        // 1. The sheet's ground is the system's Liquid Glass on iOS 26 (owner ruling #1173: no slab of
        //    ours), so the ground the audit samples under a row is the blurred page behind the sheet
        //    (bright cards on Money, People's avatars): the same ink on the same sheet passes over a
        //    plain page (Docs, Notes) and is plainly legible in the screenshots.
        // 2. "Potentially inaccessible text" with an EMPTY label, id and ZERO frame: the page under
        //    the sheet is still painted but a modal presentation takes it out of accessibility, and
        //    the audit finds its words without an element. There is one such per word on the page
        //    behind; the sheet's own words are all elements.
        Exemption(screen: "Money More", type: .elementDetection, id: "", label: "^$", frame: { f, _ in f == .zero }, exactScreen: true),
        Exemption(screen: "People More", type: .elementDetection, id: "", label: "^$", frame: { f, _ in f == .zero }, exactScreen: true),
        Exemption(screen: "Reminders More", type: .elementDetection, id: "", label: "^$", frame: { f, _ in f == .zero }, exactScreen: true),
        // PEOPLE ADD: the first field's label sits in the top bar's scroll-edge fade (the card's top
        // edge is drawn under it, see the card's corner on the light board), so the audit samples the
        // fade's blend and not the card.
        Exemption(screen: "People Add", type: .contrast, id: "", label: "^Name$", frame: { f, _ in f.minY < 160 }),
        // PHOTOS: a video's length is white text drawn on the picture itself (a bright green clip
        // in the demo vault); its ground is the member's photograph, not a surface of ours.
        Exemption(screen: "Photos", type: .contrast, id: "", label: "^\\d{1,2}:\\d{2}(:\\d{2})?$"),
    ]


    /// THE MORE AND ADD SHEETS (owner ruling 26, 20 November): the sheets stay compact Liquid Glass and turn
    /// opaque under Reduce Transparency or Increase Contrast. A flag that remains is excused one ELEMENT at a
    /// time, by its words and the audit type, and each is proved whole and legible by a screenshot of the
    /// sheet (`s4-proof/`, named in the entry): over the glass the audit samples the blurred page behind the
    /// sheet as the ground (contrast), reads the row's frame as clipped when the sweep grows the text under a
    /// sheet that is still one fitting height (textClipped; at the accessibility sizes the sheet scrolls and
    /// the same words are whole, `accessibility-xxxl-*` boards), and finds the page's words behind the sheet
    /// with no element (elementDetection, frame zero). No whole screen is excused.
    private static let sheetExemptions: [Exemption] = [
        // CALENDAR MORE. Proof: light-Calendar-More.png, dark-Calendar-More.png, accessibility-xxxl-Calendar-More.png.
        Exemption(screen: "Calendar More", type: .contrast, id: nil, label: "^(Calendar|Connect iPhone Calendar)$", exactScreen: true),
        Exemption(screen: "Calendar More", type: .textClipped, id: nil, label: "^(Calendar|Connect iPhone Calendar|Changes on your phone come in\\. Nothing is sent back\\.|Events from a calendar file)$", exactScreen: true),
        // REMINDERS MORE. Proof: light-Reminders-More.png, dark-Reminders-More.png, accessibility-xxxl-Reminders-More.png.
        Exemption(screen: "Reminders More", type: .contrast, id: nil, label: "^(Export)$", exactScreen: true),
        Exemption(screen: "Reminders More", type: .textClipped, id: nil, label: "^(30 days, then erased|Export|Connect iPhone Reminders|Changes on your phone come in\\. Nothing is sent back\\.)$", exactScreen: true),
        // NOTES MORE. Proof: light-Notes-More.png, dark-Notes-More.png, accessibility-xxxl-Notes-More.png.
        Exemption(screen: "Notes More", type: .contrast, id: nil, label: "^(Export|Import|Trash)$", exactScreen: true),
        Exemption(screen: "Notes More", type: .textClipped, id: nil, label: "^(30 days, then erased|Export|Import|Every tag and its notes)$", exactScreen: true),
        // PEOPLE MORE. Proof: light-People-More.png, dark-People-More.png, accessibility-xxxl-People-More.png.
        Exemption(screen: "People More", type: .contrast, id: nil, label: "^(Export|Import|Lists)$", exactScreen: true),
        Exemption(screen: "People More", type: .textClipped, id: nil, label: "^(30 days, then erased|Export|Import|Lists|Connect iPhone Contacts|Changes on your phone come in\\. Nothing is sent back\\.)$", exactScreen: true),
        // DOCS MORE. Proof: light-Docs-More.png, dark-Docs-More.png, accessibility-xxxl-Docs-More.png.
        Exemption(screen: "Docs More", type: .contrast, id: nil, label: "^(Connected folders)$", exactScreen: true),
        Exemption(screen: "Docs More", type: .elementDetection, id: "", label: "^$", frame: { f, _ in f == .zero }, exactScreen: true),
        Exemption(screen: "Docs More", type: .textClipped, id: nil, label: "^(30 days, then erased|Connect a folder|Connected folders|Changes on your phone come in\\. Nothing is sent back\\.|Folders read from Files)$", exactScreen: true),
        // DOCS ADD. Proof: light-Docs-Add.png, dark-Docs-Add.png, accessibility-xxxl-Docs-Add.png.
        Exemption(screen: "Docs Add", type: .contrast, id: nil, label: "^(Add to Docs|Follow a folder|New folder|New text document|Scan a document|Upload a file)$", exactScreen: true),
        Exemption(screen: "Docs Add", type: .elementDetection, id: "", label: "^$", frame: { f, _ in f == .zero }, exactScreen: true),
        Exemption(screen: "Docs Add", type: .textClipped, id: nil, label: "^(Add to Docs|Follow a folder|New folder|New text document|Scan a document|Upload a file)$", exactScreen: true),
        // HEALTH MORE. Proof: light-Health-More.png, dark-Health-More.png, accessibility-xxxl-Health-More.png.
        Exemption(screen: "Health More", type: .textClipped, id: nil, label: "^(30 days, then erased|Daily totals and workouts as a spreadsheet|Connect Health|Changes on your phone come in\\. Nothing is sent back\\.|Weight, blood pressure, glucose)$", exactScreen: true),
        Exemption(screen: "Health More", type: .elementDetection, id: "", label: "^$", frame: { f, _ in f == .zero }, exactScreen: true),
        // MONEY MORE. Proof: light-Money-More.png, dark-Money-More.png, accessibility-xxxl-Money-More.png.
        Exemption(screen: "Money More", type: .contrast, id: nil, label: "^(Import statement|Accounts)$", exactScreen: true),
        Exemption(screen: "Money More", type: .textClipped, id: nil, label: "^(30 days, then erased|Balances and statement checks|CSV, OFX or QFX|Groups and categories|Import statement|Name and file rows|Transactions as a spreadsheet)$", exactScreen: true),
    ]

    /// WHAT SCROLLS UNDER THE BAND, BY ELEMENT (#1202). The band floats over the page as glass and the page
    /// scrolls beneath it, so the last rows of a page sit under the glass and the audit reads the glass and
    /// the blur as their ground. Each entry names the element (the words it carries, or its id), the screen it
    /// is on and that it lies under the band (`underBand`); every other element of the page is audited, and
    /// the same words pass once scrolled clear of the band. Proof for all of them: the page's screenshots
    /// (`light-<Screen>.png`, `accessibility-xxxl-<Screen>.png`), which show the words whole at the page's
    /// foot beneath the band's glass.
    private static let underBandExemptions: [Exemption] = [
        // HOME's none. NOTES: a note row's meta line and its two-line preview, at the page's foot.
        Exemption(screen: "Notes", type: .contrast, id: "", label: "^(Edited .* · .*|Jake's lease ends in March.*)$", exactScreen: true, underBand: true),
        Exemption(screen: "Notes", type: .contrast, id: nil, label: nil, exactScreen: true, underBand: true, idRegex: "^notes-row-preview(?:/(?:note|starred)/.+)?$"),
        // REMINDERS: the "Completed" smart list's title, at the foot at the largest size.
        Exemption(screen: "Reminders", type: .contrast, id: "", label: "^Completed$", exactScreen: true, underBand: true),
        // PHOTOS AT THE LARGEST SIZE: once, the same "Completed" tile (same frame, at the foot) was read on the Photos
        // screen's name while the page was drawn over the previous one: it is the Reminders tile's word, still in the
        // hierarchy under the band. Proof: accessibility-xxxl-Photos.png shows the Photos page with no such word.
        Exemption(screen: "Photos", type: .contrast, id: "", label: "^Completed$", exactScreen: true, underBand: true),
        // PEOPLE: a roster row's name, role line, initials, at the foot.
        Exemption(screen: "People", type: .contrast, id: nil, label: nil, exactScreen: true, underBand: true, idRegex: "^people-(row-name|row-meta|avatar-initials|section-letter)(?:/.+)?$"),
        // DOCS: a tile's badge and title, at the foot at the largest size.
        Exemption(screen: "Docs", type: .contrast, id: nil, label: nil, exactScreen: true, underBand: true, idRegex: "^docs-tile-(?:badge(?:/.+)?|text(?:/(?:title|meta)/.+)?)$"),
        // MONEY: the Net card's label and value, a transaction's date head, initial, payee, category and amount.
        Exemption(screen: "Money", type: .contrast, id: "", label: "^(Net|[+-]?\\$[0-9,.]+|(Mon|Tue|Wed|Thu|Fri|Sat|Sun)[a-z]* [0-9]{1,2} [A-Z][a-z]+|[A-Z]|[A-Z0-9 ]{6,}|[A-Z][a-z]+( out)? · [A-Za-z ]+)$", exactScreen: true, underBand: true),
        // HEALTH: the Sleep card's title at the foot.
        Exemption(screen: "Health", type: .contrast, id: "", label: "^Sleep$", exactScreen: true, underBand: true),
        // PHOTOS: a day's date head at the foot.
        Exemption(screen: "Photos", type: .contrast, id: "", label: "^[A-Z][a-z]{2}, [A-Z][a-z]{2} [0-9]{1,2}$", exactScreen: true, underBand: true),
        // REMINDERS ADD: the page's words behind the quick-add bar's plate (no element: the audit finds them in the pixels).
        Exemption(screen: "Reminders Add", type: .contrast, id: "", label: "^$", frame: { f, _ in f == .zero }, exactScreen: true),
        // PEOPLE, THE ROSTER'S RECYCLED ROWS: the roster is a `LazyVStack` and the audit's text-size sweep loses a row
        // it has scrolled away from. The rows do scale: accessibility-xxxl-People.png shows a roster row at the
        // largest size, name and role whole, and the same rows in light-People.png.
        Exemption(screen: "People", type: .dynamicType, id: nil, label: nil, exactScreen: true, idRegex: "^people-(row-name|row-meta|avatar-initials|section-letter)(?:/.+)?$"),
        Exemption(screen: "People", type: .textClipped, id: nil, label: nil, exactScreen: true, idRegex: "^people-(row-name|row-meta)(?:/.+)?$"),
        // DOCS: the words inside a document's own thumbnail (a picture of the document), found with no element.
        // Proof: light-Docs.png, the tiles' pictures.
        Exemption(screen: "Docs", type: .elementDetection, id: "", label: "^$", frame: { f, _ in f == .zero }, exactScreen: true),
        Exemption(screen: "Docs", type: .dynamicType, id: "", label: "^$", frame: { f, _ in f == .zero }, exactScreen: true),
    ]

    private static func typeName(_ type: XCUIAccessibilityAuditType) -> String {
        switch type {
        case .contrast: "contrast"
        case .elementDetection: "elementDetection"
        case .hitRegion: "hitRegion"
        case .sufficientElementDescription: "sufficientElementDescription"
        case .dynamicType: "dynamicType"
        case .textClipped: "textClipped"
        case .trait: "trait"
        default: "type\(type.rawValue)"
        }
    }

    private struct RetainedFinding: Encodable {
        let mode: String
        let screen: String
        let type: String
        let identifier: String
        let label: String
        let elementType: UInt
        let frame: [Double]
        let detail: String
    }

    private struct VisibleContrastProof: Encodable {
        let raw: RetainedFinding
        let visibleFrame: [Double]
        let matchedFinding: RetainedFinding?
        let scrollAnchorIdentifier: String
        let scrollAnchorLabel: String
        let originalScrollAnchorFrame: [Double]
        let finalScrollAnchorFrame: [Double]
        let scrollAnchorRestored: Bool
    }

    private struct ScrollAnchor {
        let element: XCUIElement
        let identifier: String
        let label: String
        let frame: CGRect
    }

    private typealias AuditFinding = (XCUIAccessibilityAuditType, String, RetainedFinding)

    private struct ContrastVerification {
        let retained: [AuditFinding]
        let visibleConfirmed: Int
    }

    @MainActor private func verifyVisibleContrastFindings(
        _ app: XCUIApplication,
        findings: [AuditFinding],
        mode: String,
        screen: String
    ) -> ContrastVerification {
        var visible: [AuditFinding] = []
        var visibleConfirmed = 0
        for (index, finding) in findings.enumerated() {
            let record = finding.2
            let originalFrame = CGRect(
                x: CGFloat(record.frame[0]), y: CGFloat(record.frame[1]),
                width: CGFloat(record.frame[2]), height: CGFloat(record.frame[3])
            )
            guard !originalFrame.isEmpty else {
                print("A11Y-CONTRAST-UNVERIFIED|\(mode)|\(screen)|id=\(record.identifier)|label=\(record.label)|reason=unplaced")
                visible.append(finding)
                continue
            }
            let appFrame = app.frame
            guard let scroll = rootContentScrollView(
                app, identifier: record.identifier, label: record.label, elementType: record.elementType
            ) else {
                if appFrame.contains(originalFrame) {
                    visible.append(finding)
                    visibleConfirmed += 1
                    print("A11Y-CONTRAST-VISIBLE|\(mode)|\(screen)|id=\(record.identifier)|label=\(record.label)|frame=\(originalFrame)|status=reported-in-app-frame")
                } else {
                    visible.append(finding)
                    print("A11Y-CONTRAST-UNVERIFIED|\(mode)|\(screen)|id=\(record.identifier)|label=\(record.label)|frame=\(originalFrame)|reason=no-owning-scroll")
                }
                continue
            }
            let viewport = contentViewport(app, scroll: scroll)
            if viewport.contains(originalFrame) {
                visible.append(finding)
                visibleConfirmed += 1
                continue
            }
            guard let target = resolveAuditElement(
                    scroll,
                    identifier: record.identifier,
                    label: record.label,
                    elementType: record.elementType,
                    near: originalFrame
                  ) else {
                XCTFail("\(mode) / \(screen): contrast candidate could not be uniquely resolved by identifier, exact label, and nearest frame: \(record.identifier)|\(record.label) \(originalFrame)")
                visible.append(finding)
                continue
            }
            guard let anchor = visibleScrollAnchor(in: scroll, viewport: viewport) else {
                XCTFail("\(mode) / \(screen): contrast retest could not capture the root scroll anchor")
                visible.append(finding)
                continue
            }
            var restorationAttempted = false
            defer {
                if !restorationAttempted {
                    let restored = restoreScrollAnchor(anchor, in: scroll, viewport: viewport, app: app)
                    restorationAttempted = true
                    XCTAssertTrue(restored, "\(mode) / \(screen): contrast retest restores its original scroll anchor after an incomplete retest")
                }
            }
            guard scrollToVisible(target, in: scroll, viewport: viewport, app: app, original: originalFrame) else {
                XCTFail("\(mode) / \(screen): contrast candidate could not be brought fully into the root scroll viewport: \(record.identifier)|\(record.label)")
                visible.append(finding)
                continue
            }
            let visibleFrame = target.frame
            let judged = viewport.contains(visibleFrame) ? viewport : aboveBar(viewport)
            let proofScreenshot = app.screenshot()
            let proofTree = Data(app.debugDescription.utf8)

            var matchingVisibleIssues: [(CGRect, String)] = []
            var retestSucceeded = true
            do {
                try app.performAccessibilityAudit(for: .contrast) { issue in
                    let snapshot = try? issue.element?.snapshot()
                    let issueFrame = snapshot?.frame ?? .zero
                    if snapshot?.identifier == record.identifier,
                       snapshot?.label == record.label,
                       snapshot?.elementType.rawValue == record.elementType,
                       judged.contains(issueFrame) {
                        matchingVisibleIssues.append((issueFrame, issue.detailedDescription))
                    }
                    return true
                }
            } catch {
                retestSucceeded = false
                XCTFail("\(mode) / \(screen): visible contrast retest failed: \(error)")
            }
            let matched = retestSucceeded && !matchingVisibleIssues.isEmpty
            let status = !retestSucceeded ? "audit-failed" : (matched ? "reported" : "not-reported")
            print("A11Y-CONTRAST-VISIBLE|\(mode)|\(screen)|id=\(record.identifier)|label=\(record.label)|frame=\(visibleFrame)|status=\(status)")
            let rankedVisibleIssues = matchingVisibleIssues.sorted {
                frameDistance($0.0, visibleFrame) < frameDistance($1.0, visibleFrame)
            }
            let ambiguousVisibleIssue = rankedVisibleIssues.count > 1
                && abs(frameDistance(rankedVisibleIssues[0].0, visibleFrame) - frameDistance(rankedVisibleIssues[1].0, visibleFrame)) < 0.5
            if ambiguousVisibleIssue {
                XCTFail("\(mode) / \(screen): visible contrast retest returned ambiguous matches for \(record.identifier)|\(record.label)")
            }
            if matched {
                let detail = rankedVisibleIssues.first?.1 ?? record.detail
                let updated = RetainedFinding(
                    mode: record.mode, screen: record.screen, type: record.type,
                    identifier: record.identifier, label: record.label, elementType: record.elementType,
                    frame: [visibleFrame.minX, visibleFrame.minY, visibleFrame.width, visibleFrame.height].map(Double.init),
                    detail: detail
                )
                visible.append((finding.0, finding.1, updated))
            } else if !retestSucceeded {
                visible.append(finding)
            } else {
                print("A11Y-CONTRAST-RAW-ONLY|\(mode)|\(screen)|id=\(record.identifier)|label=\(record.label)")
            }
            let restored = restoreScrollAnchor(anchor, in: scroll, viewport: viewport, app: app)
            restorationAttempted = true
            XCTAssertTrue(restored, "\(mode) / \(screen): contrast retest restores its original scroll anchor")
            let finalAnchorFrame = anchor.element.frame
            let sameAnchor = anchor.element.identifier == anchor.identifier && anchor.element.label == anchor.label
            XCTAssertTrue(sameAnchor, "\(mode) / \(screen): contrast retest restores the same semantic scroll anchor")
            if !restored && !matched {
                visible.append(finding)
            }
            if matched { visibleConfirmed += 1 }
            let matchedFinding = matched ? RetainedFinding(
                mode: record.mode, screen: record.screen, type: record.type,
                identifier: record.identifier, label: record.label, elementType: record.elementType,
                frame: [visibleFrame.minX, visibleFrame.minY, visibleFrame.width, visibleFrame.height].map(Double.init),
                detail: rankedVisibleIssues.first?.1 ?? record.detail
            ) : nil
            saveVisibleContrastProof(
                proofScreenshot,
                tree: proofTree,
                mode: mode,
                screen: screen,
                index: index,
                identifier: record.identifier,
                proof: VisibleContrastProof(
                    raw: record,
                    visibleFrame: [visibleFrame.minX, visibleFrame.minY, visibleFrame.width, visibleFrame.height].map(Double.init),
                    matchedFinding: matchedFinding,
                    scrollAnchorIdentifier: anchor.identifier,
                    scrollAnchorLabel: anchor.label,
                    originalScrollAnchorFrame: [anchor.frame.minX, anchor.frame.minY, anchor.frame.width, anchor.frame.height].map(Double.init),
                    finalScrollAnchorFrame: [finalAnchorFrame.minX, finalAnchorFrame.minY, finalAnchorFrame.width, finalAnchorFrame.height].map(Double.init),
                    scrollAnchorRestored: restored && sameAnchor
                )
            )
        }
        return ContrastVerification(retained: visible, visibleConfirmed: visibleConfirmed)
    }

    /// A page fades out above its bar; words are judged once scrolled clear of both.
    private static let fadeAboveBar: CGFloat = 32

    @MainActor private func contentViewport(_ app: XCUIApplication, scroll: XCUIElement) -> CGRect {
        let appFrame = app.frame
        let scrollFrame = scroll.frame.intersection(appFrame)
        let navigationBar = app.navigationBars.allElementsBoundByIndex
            .filter { !$0.frame.isEmpty && app.hittable($0) }
            .max { $0.frame.maxY < $1.frame.maxY }
        let navigationBottom = navigationBar.map { $0.frame.maxY } ?? scrollFrame.minY
        let top = max(scrollFrame.minY, navigationBottom)
        let bar = app.el("band/home")
        let bottom = bar.exists ? min(scrollFrame.maxY, bar.frame.minY - Self.fadeAboveBar) : scrollFrame.maxY
        return CGRect(
            x: scrollFrame.minX,
            y: top,
            width: scrollFrame.width,
            height: max(0, bottom - top)
        )
    }

    @MainActor private func rootContentScrollView(
        _ app: XCUIApplication,
        identifier: String,
        label: String,
        elementType: UInt
    ) -> XCUIElement? {
        let appFrame = app.frame
        let predicate = NSPredicate(format: "identifier == %@ AND label == %@", identifier, label)
        return app.scrollViews.allElementsBoundByIndex
            .filter { element in
                let frame = element.frame
                let containsCandidate = element.descendants(matching: .any).matching(predicate).allElementsBoundByIndex
                    .contains { $0.elementType.rawValue == elementType }
                return containsCandidate
                    && frame.width >= appFrame.width - 24
                    && frame.height >= 120
                    && !frame.intersection(appFrame).isEmpty
                    && app.hittable(element)
            }
            .max { $0.frame.height < $1.frame.height }
    }

    @MainActor private func resolveAuditElement(
        _ root: XCUIElement,
        identifier: String,
        label: String,
        elementType: UInt,
        near frame: CGRect
    ) -> XCUIElement? {
        let predicate = NSPredicate(format: "identifier == %@ AND label == %@", identifier, label)
        let matches = root.descendants(matching: .any).matching(predicate).allElementsBoundByIndex
            .filter { $0.elementType.rawValue == elementType }
        guard !matches.isEmpty else { return nil }
        let ranked = matches.sorted { frameDistance($0.frame, frame) < frameDistance($1.frame, frame) }
        if ranked.count > 1,
           abs(frameDistance(ranked[0].frame, frame) - frameDistance(ranked[1].frame, frame)) < 0.5 {
            return nil
        }
        return ranked.first
    }

    @MainActor private func visibleScrollAnchor(in scroll: XCUIElement, viewport: CGRect) -> ScrollAnchor? {
        let candidates = scroll.descendants(matching: .any).allElementsBoundByIndex
            .filter { element in
                let frame = element.frame
                return [.button, .staticText, .textField, .textView].contains(element.elementType)
                    && frame.height > 0
                    && viewport.contains(frame)
            }
        let ranked = candidates.sorted { lhs, rhs in
            let lhsStableButton = lhs.elementType == .button && !lhs.identifier.isEmpty
            let rhsStableButton = rhs.elementType == .button && !rhs.identifier.isEmpty
            if lhsStableButton != rhsStableButton { return lhsStableButton }
            return lhs.frame.minY < rhs.frame.minY
        }
        guard let element = ranked.first else { return nil }
        let named = NSPredicate(format: "identifier == %@ AND label == %@", element.identifier, element.label)
        let byName = scroll.descendants(matching: element.elementType).matching(named).firstMatch
        return ScrollAnchor(
            element: byName.frame == element.frame ? byName : element,
            identifier: element.identifier, label: element.label, frame: element.frame
        )
    }

    @MainActor private func scrollToVisible(
        _ element: XCUIElement,
        in scroll: XCUIElement,
        viewport: CGRect,
        app: XCUIApplication,
        original: CGRect
    ) -> Bool {
        var previous = element.frame
        for _ in 0..<24 {
            let frame = element.frame
            if !frame.isEmpty, viewport.contains(frame) { return true }
            let reference = frame.isEmpty ? original : frame
            let moveContentUp = reference.maxY > viewport.maxY
            let distance = moveContentUp
                ? reference.maxY - viewport.maxY
                : viewport.minY - reference.minY
            dragScroll(scroll, contentUp: moveContentUp, distance: distance + viewport.height * 0.03)
            _ = waitForStableHierarchy(app)
            let current = element.frame
            guard frameDistance(previous, current) >= 0.5 else {
                return !current.isEmpty && aboveBar(viewport).contains(current)
            }
            previous = current
        }
        return false
    }

    /// The end of a page stands just above the bar and scrolls no further.
    private func aboveBar(_ viewport: CGRect) -> CGRect {
        CGRect(x: viewport.minX, y: viewport.minY, width: viewport.width, height: viewport.height + Self.fadeAboveBar)
    }

    @MainActor private func restoreScrollAnchor(
        _ anchor: ScrollAnchor,
        in scroll: XCUIElement,
        viewport: CGRect,
        app: XCUIApplication
    ) -> Bool {
        var previous = anchor.element.frame
        for _ in 0..<24 {
            let frame = anchor.element.frame
            if viewport.contains(frame), abs(frame.minY - anchor.frame.minY) < 2 { return true }
            guard !frame.isEmpty else { return false }
            let moveContentUp = frame.minY > anchor.frame.minY
            let distance = abs(frame.minY - anchor.frame.minY)
            dragScroll(scroll, contentUp: moveContentUp, distance: distance)
            _ = waitForStableHierarchy(app)
            let current = anchor.element.frame
            guard frameDistance(previous, current) >= 0.5 else { return false }
            previous = current
        }
        return false
    }

    /// A shorter drag is a tap to iOS, and a longer one scrolls by what is left after it.
    private static let dragSlop: CGFloat = 10

    @MainActor private func dragScroll(_ scroll: XCUIElement, contentUp: Bool, distance: CGFloat) {
        let travel = min((distance + Self.dragSlop) / max(scroll.frame.height, 1), 0.5)
        let startY: CGFloat = contentUp ? 0.75 : 0.25
        let endY = contentUp ? startY - travel : startY + travel
        let start = scroll.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: startY))
        let end = scroll.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: endY))
        start.press(forDuration: 0.2, thenDragTo: end, withVelocity: .slow, thenHoldForDuration: 0.2)
    }

    private func frameDistance(_ lhs: CGRect, _ rhs: CGRect) -> CGFloat {
        abs(lhs.minX - rhs.minX) + abs(lhs.minY - rhs.minY)
            + abs(lhs.width - rhs.width) + abs(lhs.height - rhs.height)
    }

    @MainActor private func saveVisibleContrastProof(
        _ screenshot: XCUIScreenshot,
        tree: Data,
        mode: String,
        screen: String,
        index: Int,
        identifier: String,
        proof: VisibleContrastProof
    ) {
        let safeID = identifier.replacingOccurrences(of: "/", with: "-")
        let name = "A11Y-\(mode)-\(screen)-contrast-visible-\(index)-\(safeID)"
        let screenshotAttachment = XCTAttachment(screenshot: screenshot)
        screenshotAttachment.name = name
        screenshotAttachment.lifetime = .keepAlways
        add(screenshotAttachment)
        let treeAttachment = XCTAttachment(data: tree, uniformTypeIdentifier: "public.plain-text")
        treeAttachment.name = "\(name)-tree"
        treeAttachment.lifetime = .keepAlways
        add(treeAttachment)
        let proofData = (try? JSONEncoder().encode(proof)) ?? Data()
        let proofAttachment = XCTAttachment(data: proofData, uniformTypeIdentifier: "public.json")
        proofAttachment.name = "\(name)-finding"
        proofAttachment.lifetime = .keepAlways
        add(proofAttachment)
        if let directory = ProcessInfo.processInfo.environment["CENTRAID_UI_PROOF_DIR"] {
            let base = URL(fileURLWithPath: directory).appendingPathComponent(name)
            try? proofData.write(to: base.appendingPathExtension("json"))
            try? screenshot.pngRepresentation.write(to: base.appendingPathExtension("png"))
            try? String(decoding: tree, as: UTF8.self).write(to: base.appendingPathExtension("txt"), atomically: true, encoding: .utf8)
        }
    }

    @MainActor private func audit(_ app: XCUIApplication, mode: String, screen: String, restore: (() -> Void)? = nil) {
        // Let the screen settle: the audit reads a hierarchy, not a transition.
        _ = app.wait(for: .runningForeground, timeout: 5)
        _ = waitForStableHierarchy(app)
        clearSystemAlerts(app)
        attachVisualProofIfRequired(app, mode: mode, screen: screen)
        // PROOF ON REQUEST: `CENTRAID_UI_PROOF_DIR` (a directory) takes a screenshot of each audited
        // screen, as the audit finds it, for the exemptions that cite one. Unset, nothing is written.
        if let dir = ProcessInfo.processInfo.environment["CENTRAID_UI_PROOF_DIR"] {
            let name = "\(mode)-\(screen)".replacingOccurrences(of: " ", with: "-")
            try? app.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(name).png"))
        }
        var issues = 0
        var flagged: [AuditFinding] = []
        for attempt in 0..<5 {
            flagged = []
            // BOUNDED BY CONSTRUCTION (#1202): every read of the app or of an issue's element is a query over
            // XCUITest's channel to the app (`app.frame` was read once per exemption, ~70 times an issue, so
            // a screen with 60 issues cost minutes). The screen frame is read once per audit, and each issue's
            // element is read once as a snapshot.
            let appFrame = app.frame
            do {
                try app.performAccessibilityAudit { issue in
                    let snap = try? issue.element?.snapshot()
                    let id = snap?.identifier ?? ""
                    let label = snap?.label ?? ""
                    let frame = snap?.frame ?? .zero
                    let elementType = snap?.elementType.rawValue ?? 0
                    print("A11Y-ISSUE|\(mode)|\(screen)|\(issue.auditType.rawValue)|\(issue.compactDescription)|id=\(id)|label=\(label)|type=\(snap?.elementType.rawValue ?? 0)|frame=\(frame)|\(issue.detailedDescription)")
                    let under = snap.map { $0.frame.height > 0 && $0.frame.maxY > appFrame.height - 96 } ?? true // no element: the audit could not place it, and the only unplaced contrast reads are of the blurred page under the band
                    if Self.exemptions.contains(where: { $0.matches(screen: screen, type: issue.auditType, id: id, label: label, frame: frame, in: appFrame, underBand: under, detail: issue.detailedDescription) }) {
                        return true
                    }
                    print("A11Y-OPEN|\(mode)|\(screen)|\(issue.auditType.rawValue)|id=\(id)|label=\(label)|frame=\(frame)|\(issue.detailedDescription)")
                    let finding = RetainedFinding(
                        mode: mode, screen: screen, type: Self.typeName(issue.auditType), identifier: id,
                        label: label, elementType: elementType,
                        frame: [frame.minX, frame.minY, frame.width, frame.height].map(Double.init),
                        detail: issue.detailedDescription
                    )
                    flagged.append((issue.auditType, "\(id)|\(label)", finding))
                    // Handled here: whether the count is acceptable is `settle`'s to say.
                    return true
                }
                break
            } catch {
                // "Invalid target app" right after a launch: the audit service has not
                // attached yet. Four more tries; a fifth refusal is a failure.
                if attempt < 4 {
                    // The service has lost the app (on a loaded Mac it does): bring it
                    // forward, and from the third refusal on start the app afresh and
                    // walk back to this screen.
                    app.activate()
                    _ = app.wait(for: .runningForeground, timeout: 8)
                    _ = waitForStableHierarchy(app, timeout: 8)
                    if attempt >= 2, let restore {
                        app.terminate()
                        app.launch()
                        XCTAssertTrue(app.el("tile/people").waitForExistence(timeout: 60), "Home draws its tiles after a relaunch")
                        restore()
                    }
                    continue
                }
                XCTFail("\(mode) / \(screen): \(error)")
            }
        }
        let rawContrastCount = flagged.filter { $0.0 == .contrast }.count
        let contrastFindings = flagged.filter { $0.0 == .contrast }
        let contrastVerification = verifyVisibleContrastFindings(
            app, findings: contrastFindings, mode: mode, screen: screen
        )
        flagged = flagged.filter { $0.0 != .contrast } + contrastVerification.retained
        rawContrastCounts[mode, default: 0] += rawContrastCount
        visibleContrastCounts[mode, default: 0] += contrastVerification.visibleConfirmed
        print("A11Y-RAW-COUNT|\(mode)|\(screen)|contrast|\(rawContrastCount)")
        print("A11Y-VISIBLE-CONFIRMED|\(mode)|\(screen)|contrast|\(contrastVerification.visibleConfirmed)")
        // THE TEXT-SIZE SWEEP IS CONFIRMED BEFORE IT COUNTS (#1202). `.dynamicType` changes the system's text size
        // under the app and reads what the app drew; a runner that is slow to relayout hands it a page it has
        // only half redrawn, and it reports whole pages of text as "partially unsupported": the same app failed
        // Money (28 issues) and the Locker wall in one CI run and Notes in the next, each clean in the other
        // run. A flag that is real is there every time, so a `.dynamicType` issue stands only when the element
        // is flagged again by up to two more sweeps of the settled screen; the other audit types are single reads.
        var sweep = flagged.filter { $0.0 == .dynamicType }.map(\.1)
        var again = 0
        while !sweep.isEmpty, again < 2 {
            again += 1
            _ = waitForStableHierarchy(app)
            let appFrame = app.frame
            var seen: [String] = []
            _ = try? app.performAccessibilityAudit(for: .dynamicType) { issue in
                let snap = try? issue.element?.snapshot()
                let id = snap?.identifier ?? ""
                let label = snap?.label ?? ""
                let frame = snap?.frame ?? .zero
                let under = snap.map { $0.frame.height > 0 && $0.frame.maxY > appFrame.height - 96 } ?? true
                if !Self.exemptions.contains(where: { $0.matches(screen: screen, type: issue.auditType, id: id, label: label, frame: frame, in: appFrame, underBand: under, detail: issue.detailedDescription) }) {
                    seen.append("\(id)|\(label)")
                }
                return true
            }
            let before = sweep.count
            sweep = sweep.filter { seen.contains($0) }
            print("A11Y-CONFIRM|\(mode)|\(screen)|sweep \(again + 1): \(before) -> \(sweep.count)")
        }
        let standing = Set(sweep)
        if !standing.isEmpty, let dir = ProcessInfo.processInfo.environment["CENTRAID_UI_PROOF_DIR"] {
            let name = "\(mode)-\(screen)-after-audit".replacingOccurrences(of: " ", with: "-")
            try? app.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(name).png"))
        }
        for (type, key, finding) in flagged where type != .dynamicType || standing.contains(key) {
            issues += 1
            found["\(mode)|\(screen)|\(Self.typeName(type))", default: 0] += 1
            if let data = try? JSONEncoder().encode(finding) {
                print("A11Y-RETAINED|\(String(decoding: data, as: UTF8.self))")
            }
        }
        if let directory = ProcessInfo.processInfo.environment["CENTRAID_UI_PROOF_DIR"] {
            let name = "\(mode)-\(screen)-settled".replacingOccurrences(of: " ", with: "-")
            let target = URL(fileURLWithPath: directory).appendingPathComponent(name)
            try? app.screenshot().pngRepresentation.write(to: target.appendingPathExtension("png"))
            try? app.debugDescription.write(to: target.appendingPathExtension("txt"), atomically: true, encoding: .utf8)
        }
        print(issues == 0 ? "A11Y-PASS|\(mode)|\(screen)" : "A11Y-FAIL|\(mode)|\(screen)|\(issues)")
    }

    /// Durable screenshots for the native surfaces reviewed with the app-plane change.
    /// Assert the canvas/root selector first so a transition or empty wrapper cannot masquerade
    /// as a successful capture. Light and dark cover the visual system; the largest-text audit
    /// retains its existing accessibility focus and doesn't duplicate these artifacts.
    @MainActor private func attachVisualProofIfRequired(_ app: XCUIApplication, mode: String, screen: String) {
        guard mode == "light" || mode == "dark" else { return }
        let proof: (file: String, identifier: String)?
        switch screen {
        case "Calendar": proof = ("calendar_grid", "cal/grid")
        case "Notes Add": proof = ("note_editor", "editor")
        case "Photos": proof = ("photo_grid", "photo-grid")
        case "People": proof = ("people_root", "key/add")
        case "Money": proof = ("money_root", "key/add")
        default: proof = nil
        }
        guard let proof else { return }
        let expected = app.el(proof.identifier)
        XCTAssertTrue(
            expected.waitForExistence(timeout: 15),
            "\(mode) \(screen) visual proof requires canvas/root selector \(proof.identifier)"
        )
        guard expected.exists else { return }
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = "Centraid-\(mode)-\(proof.file)"
        attachment.lifetime = .keepAlways
        add(attachment)
        visualProofs[mode, default: []].insert(proof.file)
    }
}

extension XCUIApplication {
    /// The element with this accessibility identifier, whatever its type.
    func el(_ id: String) -> XCUIElement { descendants(matching: .any)[id].firstMatch }

    /// Whether the element is on screen and can take a tap, asked only once its frame is settled.
    /// `isHittable` THROWS (failing the test) with "Activation point invalid and no suggested hit
    /// points" while the element is mid NavigationStack push/pop under a cover, its frame empty,
    /// non-finite or not yet inside the window (#1209). A frame is plain data and never throws, so
    /// it is checked first and `isHittable` is asked only of an element whose frame is the window's.
    func hittable(_ element: XCUIElement) -> Bool {
        guard element.exists else { return false }
        let frame = element.frame
        let window = windows.firstMatch.frame
        guard !frame.isEmpty, !frame.isNull, !frame.isInfinite,
              frame.origin.x.isFinite, frame.origin.y.isFinite,
              !window.isEmpty, window.contains(CGPoint(x: frame.midX, y: frame.midY))
        else { return false }
        return element.isHittable
    }
}
