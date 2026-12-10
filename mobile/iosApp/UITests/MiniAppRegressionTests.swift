import XCTest

final class MiniAppRegressionTests: XCTestCase {
    @MainActor private var app = XCUIApplication()
    private let names = ["calendar", "reminders", "notes", "people", "docs", "money", "health", "photos", "locker"]
    private var serial = 0
    private let runID = String(UUID().uuidString.prefix(8))

    override func setUpWithError() throws { continueAfterFailure = true }

    @MainActor private func launch(_ scheme: String = "light", size: String? = nil) {
        app.terminate()
        app = XCUIApplication()
        app.launchEnvironment["CENTRAID_UI_APPEARANCE"] = scheme
        app.launchEnvironment["CENTRAID_DEV_SEED"] = ProcessInfo.processInfo.environment["CENTRAID_DEV_SEED"]
        if let size { app.launchArguments = ["-UIPreferredContentSizeCategoryName", size] }
        app.launch()
        XCTAssertTrue(app.el("tile/people").waitForExistence(timeout: 40))
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        for label in ["Don’t Allow", "Don't Allow", "Not Now"] {
            let button = springboard.buttons[label].firstMatch
            if button.exists { button.tap() }
        }
    }

    @MainActor private func open(_ name: String) {
        let tile = app.el("tile/\(name)")
        for _ in 0..<8 {
            if tile.exists {
                let title = tile.staticTexts.firstMatch
                let frame = title.exists ? title.frame : tile.frame
                if frame.minY > 80 && frame.maxY < app.frame.maxY - 115 {
                    app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: frame.midX, dy: frame.midY)).tap()
                    XCTAssertTrue(app.el("band/home").waitForExistence(timeout: 10), "\(name) root opens")
                    return
                }
                if frame.minY < 80 { app.swipeDown(); continue }
            }
            app.swipeUp()
        }
        XCTFail("Could not reach \(name) tile")
    }

    @MainActor private func capture(_ name: String) {
        serial += 1
        let filename = String(format: "%03d-%@", serial, name)
        let image = app.screenshot()
        let attachment = XCTAttachment(screenshot: image)
        attachment.name = filename
        attachment.lifetime = .keepAlways
        add(attachment)
        if let dir = ProcessInfo.processInfo.environment["CENTRAID_UI_PROOF_DIR"] {
            try? image.pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(filename).png"))
            try? app.debugDescription.write(toFile: "\(dir)/\(filename).txt", atomically: true, encoding: .utf8)
        }
        print("EXPLORE|\(filename)")
    }

    @MainActor func testExploreAllApps() {
        for name in names {
            launch()
            open(name)
            capture("\(name)-root-light")
            if name == "locker" { continue }
            let tabs = app.buttons.allElementsBoundByIndex.map(\.identifier).filter { $0.hasPrefix("tab/") && !["tab/home", "tab/chat", "tab/backup"].contains($0) }
            for id in Array(Set(tabs)).sorted() {
                let tab = app.el(id)
                if app.hittable(tab) {
                    tab.tap()
                    capture("\(name)-\(id.replacingOccurrences(of: "/", with: "-"))")
                }
            }
            launch()
            open(name)
            if app.hittable(app.el("band/search")) {
                app.el("band/search").tap()
                let search = app.textFields.matching(NSPredicate(format: "identifier BEGINSWITH %@", "search/input/")).firstMatch
                if search.waitForExistence(timeout: 5) {
                    search.tap()
                    search.typeText("zzqxv")
                    capture("\(name)-search-no-match")
                    XCTAssertTrue(app.el("search/close").exists, "\(name) search can close")
                } else { capture("\(name)-search-unreachable"); XCTFail("\(name) search field missing") }
            }
            launch()
            open(name)
            if app.hittable(app.el("band/more")) {
                app.el("band/more").tap()
                capture("\(name)-more")
            }
            launch()
            open(name)
            let add = app.el("key/add").exists ? app.el("key/add") : app.el("header/add")
            if app.hittable(add) {
                add.tap()
                capture("\(name)-add")
            }
            launch()
            open(name)
            let prefixes = ["row/", "note/", "starred/", "doc/", "tile/", "metric/", "task/", "cal/item/"]
            let row = app.buttons.allElementsBoundByIndex.first {
                let id = $0.identifier
                return prefixes.contains(where: { id.hasPrefix($0) }) && !id.contains("/menu") && !id.contains("/check") && app.hittable($0)
            }
            if let row {
                row.tap()
                capture("\(name)-first-detail")
            }
        }
    }

    @MainActor func testRootsDarkAndLargestText() {
        for mode in ["dark", "largest"] {
            for name in names {
                launch(mode == "dark" ? "dark" : "light", size: mode == "largest" ? "UICTContentSizeCategoryAccessibilityXXXL" : nil)
                open(name)
                capture("\(name)-root-\(mode)")
            }
        }
    }

    @MainActor private func add() {
        let key = app.buttons.matching(identifier: "key/add").firstMatch
        let header = app.buttons.matching(identifier: "header/add").firstMatch
        if key.exists { key.tap() } else { header.tap() }
    }

    @MainActor private func waitFor(_ condition: @escaping @MainActor () -> Bool) -> Bool {
        let predicate = NSPredicate { _, _ in MainActor.assumeIsolated { condition() } }
        let expectation = XCTNSPredicateExpectation(predicate: predicate, object: nil)
        return XCTWaiter.wait(for: [expectation], timeout: 10) == .completed
    }

    @MainActor func testDurablePersonAndEventForms() {
        for (name, fieldID, title) in [
            ("people", "field/name", "Audit Person \(runID)"),
            ("calendar", "field/title", "Audit Event \(runID)")
        ] {
            launch(); open(name); add()
            let field = app.textFields.matching(identifier: fieldID).firstMatch
            XCTAssertTrue(field.waitForExistence(timeout: 10), "\(name) primary field exists")
            guard field.exists else { capture("\(name)-durable-field-missing"); continue }
            field.tap(); field.typeText(title)
            capture("\(name)-draft-before-relaunch")
            launch(); open(name); add()
            let restored = app.textFields.matching(identifier: fieldID).firstMatch
            XCTAssertTrue(restored.waitForExistence(timeout: 10))
            XCTAssertEqual(restored.value as? String, title, "\(name) keeps the unsaved draft after a kill")
            capture("\(name)-draft-restored")
            let save = app.buttons.matching(identifier: "form/save").firstMatch
            XCTAssertTrue(save.exists && save.isEnabled)
            if save.exists && save.isEnabled { save.tap() }
            capture("\(name)-saved")
            launch(); open(name)
            if name == "calendar", app.el("band/search").exists {
                app.el("band/search").tap()
                let search = app.textFields.matching(NSPredicate(format: "identifier BEGINSWITH %@", "search/input/")).firstMatch
                if search.waitForExistence(timeout: 5) { search.typeText(title) }
            }
            XCTAssertTrue(app.staticTexts[title].firstMatch.waitForExistence(timeout: 10), "\(name) saved item survives relaunch")
            capture("\(name)-saved-after-relaunch")
        }
    }

    @MainActor func testReminderInlineAndNoteAutosave() {
        launch(); open("reminders"); add()
        let reminder = app.textFields.matching(identifier: "field/quick").firstMatch
        XCTAssertTrue(reminder.waitForExistence(timeout: 10), "Reminder capture is inline")
        if reminder.exists {
            reminder.typeText("Audit Reminder \(runID) tomorrow")
            capture("reminders-inline-date-preview")
            reminder.typeText("\n")
            capture("reminders-inline-added")
            XCTAssertTrue(app.staticTexts["Audit Reminder \(runID)"].firstMatch.waitForExistence(timeout: 10))
        }
        launch(); open("notes"); add()
        let title = app.textFields.matching(identifier: "editor-title").firstMatch
        XCTAssertTrue(title.waitForExistence(timeout: 10))
        if title.exists { title.tap(); title.typeText("Audit Note \(runID)") }
        let body = app.textViews.matching(identifier: "editor-body").firstMatch
        XCTAssertTrue(body.exists)
        if body.exists { body.tap(); body.typeText("Offline audit content\n- first item\n") }
        capture("notes-autosave-before-relaunch")
        launch(); open("notes")
        XCTAssertTrue(app.staticTexts["Audit Note \(runID)"].firstMatch.waitForExistence(timeout: 10), "Note autosaves across relaunch")
        let row = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Audit Note \(runID)")).firstMatch
        if row.exists { row.tap() }
        XCTAssertEqual(app.el("back").label, "Back to Notes")
        XCTAssertGreaterThan(app.el("back").frame.width, 60)
        XCTAssertTrue(waitFor { self.app.debugDescription.contains("Offline audit content") })
        capture("notes-autosave-after-relaunch")
    }

    @MainActor func testMoneyTransactionSurvivesRelaunch() {
        launch(); open("money"); add()
        let amount = app.textFields.matching(identifier: "field/amount").firstMatch
        XCTAssertTrue(amount.waitForExistence(timeout: 10))
        if amount.exists { amount.tap(); amount.typeText("12.34") }
        let payee = app.textFields.matching(identifier: "field/title").firstMatch
        if payee.exists { payee.tap(); payee.typeText("Audit Purchase \(runID)") }
        capture("money-new-transaction-filled")
        let save = app.buttons.matching(identifier: "form/save").firstMatch
        if save.exists && save.isEnabled { save.tap() } else { XCTFail("Money transaction can be saved") }
        capture("money-new-transaction-saved")
        launch(); open("money")
        app.el("band/search").tap()
        let search = app.textFields.matching(NSPredicate(format: "identifier BEGINSWITH %@", "search/input/")).firstMatch
        if search.waitForExistence(timeout: 5) { search.typeText("Audit Purchase \(runID)") }
        XCTAssertTrue(app.staticTexts["Audit Purchase \(runID)"].firstMatch.waitForExistence(timeout: 10))
        capture("money-new-transaction-after-relaunch")
    }

    @MainActor func testPhotoViewerControlsHaveStableIdentifiers() {
        launch(); open("photos")
        let photo = app.buttons.allElementsBoundByIndex.first {
            $0.identifier.hasPrefix("tile/") && $0.frame.midY > 200 && $0.frame.midY < 740 && app.hittable($0)
        }
        XCTAssertNotNil(photo)
        photo?.tap()
        let info = app.buttons.matching(NSPredicate(format: "label == %@", "Info")).firstMatch
        XCTAssertTrue(info.waitForExistence(timeout: 10), "Visible Info control opens with a photograph")
        guard info.exists else { capture("photos-visible-touch-failed"); return }
        capture("photos-settled-viewer")
        XCTAssertEqual(info.identifier, "viewer/verb/info")
        XCTAssertTrue(app.el("photo-viewer-date").exists)
        info.tap()
        XCTAssertTrue(waitFor { info.isSelected })
        capture("photos-settled-inline-info")
        info.tap()
        XCTAssertTrue(waitFor { !info.isSelected })
        let star = app.buttons.matching(NSPredicate(format: "label == %@ OR label == %@", "Star", "Unstar")).firstMatch
        let original = star.label
        star.tap()
        XCTAssertTrue(waitFor { star.label != original })
        capture("photos-settled-star")
        let undo = app.buttons.matching(identifier: "status/undo").firstMatch
        XCTAssertTrue(undo.waitForExistence(timeout: 5))
        if undo.exists { undo.tap() }
        XCTAssertTrue(waitFor { star.label == original })
        let media = app.images.matching(identifier: "viewer/media").firstMatch
        XCTAssertTrue(media.exists)
        if media.exists {
            media.tap()
            XCTAssertTrue(waitFor { !info.exists })
            capture("photos-settled-chrome-hidden")
            media.tap()
            XCTAssertTrue(info.waitForExistence(timeout: 5))
            capture("photos-settled-chrome-restored")
        }
        let close = app.buttons.matching(NSPredicate(format: "label == %@", "Dismiss")).firstMatch
        XCTAssertTrue(close.exists)
        XCTAssertEqual(close.identifier, "back")
        if close.exists { close.tap() }
        XCTAssertTrue(app.el("photo-subtitle").waitForExistence(timeout: 10), "Photo back key returns to Library")
        capture("photos-back-outcome")
    }

    @MainActor func testDocsAndPeopleSettledDetails() {
        launch(); open("docs")
        let pdf = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@ AND label BEGINSWITH %@", "doc/", "Lease agreement")).firstMatch
        XCTAssertTrue(pdf.exists)
        pdf.tap()
        XCTAssertTrue(app.el("doc/preview").waitForExistence(timeout: 10))
        capture("docs-settled-preview-and-parent")
        let back = app.buttons.matching(identifier: "back").firstMatch
        print("DOC-BACK|\(back.label)")
        XCTAssertEqual(back.label, "Back to Recents", "Document back names the page it was opened from")
        back.tap()
        XCTAssertTrue(app.el("band/home").waitForExistence(timeout: 10))
        capture("docs-back-to-recents")
        pdf.tap()
        XCTAssertTrue(app.el("doc/preview").waitForExistence(timeout: 10))
        app.el("doc/preview").tap()
        let done = app.buttons.matching(identifier: "QLOverlayDoneButtonAccessibilityIdentifier").firstMatch
        XCTAssertTrue(done.waitForExistence(timeout: 10), "PDF opens in the system preview")
        capture("docs-system-preview")
        launch(); open("people")
        let ana = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@ AND label BEGINSWITH %@", "row/", "Ana Díaz")).firstMatch
        XCTAssertTrue(ana.exists)
        ana.tap()
        XCTAssertTrue(app.el("back").waitForExistence(timeout: 10))
        capture("people-settled-ana-detail")
    }
    @MainActor func testCalendarReminderControlsHaveAccessibleTargets() {
        launch()
        open("calendar")
        let checks = app.buttons.matching(NSPredicate(format: "identifier ENDSWITH %@", "/check")).allElementsBoundByIndex
        XCTAssertFalse(checks.isEmpty)
        let pixelsPerPoint = CGFloat(app.screenshot().image.cgImage?.width ?? 0) / app.frame.width
        XCTAssertGreaterThan(pixelsPerPoint, 0)
        for check in checks {
            XCTAssertGreaterThanOrEqual((check.frame.width * pixelsPerPoint).rounded(), 44 * pixelsPerPoint)
            XCTAssertGreaterThanOrEqual((check.frame.height * pixelsPerPoint).rounded(), 44 * pixelsPerPoint)
            XCTAssertFalse(check.label.isEmpty, "A reminder control names its task")
        }
        let overdue = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Overdue,")).firstMatch
        XCTAssertTrue(overdue.exists)
        if overdue.exists {
            XCTAssertGreaterThanOrEqual((overdue.frame.height * pixelsPerPoint).rounded(), 44 * pixelsPerPoint)
        }
        let events = app.buttons.matching(NSPredicate(format: "identifier CONTAINS %@", "/event/")).allElementsBoundByIndex
        XCTAssertFalse(events.isEmpty)
        for event in events {
            XCTAssertGreaterThanOrEqual((event.frame.width * pixelsPerPoint).rounded(), 44 * pixelsPerPoint)
            XCTAssertGreaterThanOrEqual((event.frame.height * pixelsPerPoint).rounded(), 44 * pixelsPerPoint)
        }
        capture("calendar-check-targets")
    }

    @MainActor func testPeopleIndexContrastAtLargestText() throws {
        launch(size: "UICTContentSizeCategoryAccessibilityXXXL")
        open("people")
        for position in 0..<2 {
            var railIssues: [String] = []
            let railLeft = app.frame.maxX - 60
            try app.performAccessibilityAudit(for: .contrast) { issue in
                if let snapshot = try? issue.element?.snapshot(),
                   snapshot.label.count == 1, snapshot.frame.minX >= railLeft {
                    railIssues.append(snapshot.label)
                }
                return true
            }
            XCTAssertTrue(railIssues.isEmpty, "Alphabet rail contrast: \(railIssues)")
            capture("people-index-largest-\(position)")
            if position == 0 { app.swipeUp() }
        }
        let names = app.staticTexts.matching(NSPredicate(format: "identifier BEGINSWITH %@", "people-row-name/")).allElementsBoundByIndex
        XCTAssertFalse(names.isEmpty)
        for name in names {
            XCTAssertLessThanOrEqual(name.frame.maxX, app.frame.maxX - 22, "Roster names leave a gutter for the alphabet rail")
        }
    }

    @MainActor func testCalendarLongOverdueTitleRemainsReadable() {
        launch()
        open("calendar")
        let title = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Pay electricity bill and confirm")).firstMatch
        XCTAssertTrue(title.waitForExistence(timeout: 10))
        guard title.exists else { return }
        XCTAssertGreaterThan(title.frame.height, 30, "The long overdue title wraps instead of ending in an ellipsis")
        let scroll = app.scrollViews.containing(.staticText, identifier: title.label).allElementsBoundByIndex
            .min { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }
        if let scroll {
            for _ in 0..<4 where !scroll.frame.contains(title.frame) {
                let distance = title.frame.maxY > scroll.frame.maxY
                    ? title.frame.maxY - scroll.frame.maxY + 24
                    : title.frame.minY - scroll.frame.minY - 24
                let origin = app.coordinate(withNormalizedOffset: .zero)
                let start = origin.withOffset(CGVector(dx: scroll.frame.maxX - 8, dy: scroll.frame.midY))
                let end = origin.withOffset(CGVector(dx: scroll.frame.maxX - 8, dy: scroll.frame.midY - distance))
                start.press(forDuration: 0.05, thenDragTo: end, withVelocity: 100, thenHoldForDuration: 0.2)
            }
            XCTAssertTrue(scroll.frame.contains(title.frame), "The complete title can be scrolled into view")
        }
        capture("calendar-overdue-title-wrapped")
    }

    @MainActor func testCalendarScopeAndHealthDetailChrome() {
        launch(); open("calendar")
        app.el("band/search").tap()
        let search = app.textFields.matching(NSPredicate(format: "identifier BEGINSWITH %@", "search/input/")).firstMatch
        XCTAssertTrue(search.waitForExistence(timeout: 5))
        search.typeText("zzqxv")
        XCTAssertTrue(app.staticTexts["No event matches “zzqxv”."].waitForExistence(timeout: 10))
        capture("calendar-correct-search-scope")
        launch(); open("health")
        app.el("metric/steps").tap()
        XCTAssertTrue(app.el("back").waitForExistence(timeout: 10))
        XCTAssertTrue(waitFor { !self.app.el("band/home").exists })
        XCTAssertEqual(app.el("back").label, "Back to Summary")
        capture("health-metric-no-root-band")
        app.el("back").tap()
        XCTAssertTrue(app.el("band/home").waitForExistence(timeout: 10))
    }

}
