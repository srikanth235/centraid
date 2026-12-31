import UIKit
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
        app.launchEnvironment["CENTRAID_UI_TEST_RUN"] = runID
        if let size { app.launchArguments = ["-UIPreferredContentSizeCategoryName", size] }
        app.launch()
        let home = app.el("tab/home")
        XCTAssertTrue(home.waitForExistence(timeout: 40))
        XCTAssertTrue(home.isSelected)
        XCTAssertTrue(app.el("kit-header-title").waitForExistence(timeout: 10))
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        for label in ["Don’t Allow", "Don't Allow", "Not Now"] {
            let button = springboard.buttons[label].firstMatch
            if button.exists { button.tap() }
        }
    }

    @MainActor private func open(_ name: String) {
        let tile = app.el("tile/\(name)")
        for _ in 0..<14 {
            if tile.exists {
                let title = tile.staticTexts.firstMatch
                let target = title.exists ? title : tile
                let frame = target.frame
                let scroll = app.scrollViews.firstMatch
                let bottom = min(
                    app.el("tab/home").frame.minY - 12,
                    scroll.exists ? scroll.frame.maxY - 20 : app.frame.maxY - 100
                )
                if frame.midY > 65 && frame.midY < bottom {
                    target.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
                    if name == "photos" { app.goOnToPhotoLibrary() }
                    XCTAssertTrue(app.el("band/home").waitForExistence(timeout: 10), "\(name) root opens")
                    return
                }
                let top: CGFloat = 100
                let middle = (top + bottom) / 2
                let distance = max(top - bottom, min(bottom - top, frame.midY - middle))
                let startY = distance > 0 ? bottom : top
                let origin = app.coordinate(withNormalizedOffset: .zero)
                let start = origin.withOffset(CGVector(dx: 10, dy: startY))
                let end = origin.withOffset(CGVector(dx: 10, dy: startY - distance))
                start.press(forDuration: 0.05, thenDragTo: end, withVelocity: 450, thenHoldForDuration: 0.2)
                continue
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
            if !["photos", "locker"].contains(name) { assertScrollsClearOfBand(name) }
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

    @MainActor private func assertScrollsClearOfBand(_ name: String) {
        let bar = app.el("band/home").frame.minY
        let pages = app.scrollViews.allElementsBoundByIndex.filter {
            $0.frame.width > app.frame.width * 0.7 && $0.frame.minY < bar && $0.frame.maxY > bar
        }
        XCTAssertFalse(pages.isEmpty, "\(name) has content under the bar to scroll")
        for page in pages {
            var end = lowestContent(page)
            for _ in 0..<40 {
                let from = app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: app.frame.midX, dy: bar - 16))
                let reach = bar - 32 - max(page.frame.minY, 120)
                from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: 0, dy: -reach)),
                           withVelocity: .fast, thenHoldForDuration: 0)
                let next = lowestContent(page)
                if next == end { break }
                end = next
            }
            XCTAssertGreaterThan(end, 0, "\(name) has content")
            XCTAssertLessThanOrEqual(end, bar + 1, "\(name) scrolls its last content clear of the bar")
        }
        capture("\(name)-root-end")
    }

    @MainActor private func lowestContent(_ page: XCUIElement) -> CGFloat {
        func leaves(_ node: any XCUIElementSnapshot) -> [CGFloat] {
            let below = node.children.flatMap(leaves)
            return node.label.isEmpty || node.frame.isEmpty ? below : below + [node.frame.maxY]
        }
        return (try? page.snapshot()).map { leaves($0).max() ?? 0 } ?? 0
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
        let person = "Audit Person \(runID)"
        launch(); open("people"); add()
        guard let name = formField("people", "field/name") else { return }
        name.tap(); name.typeText(person)
        capture("people-draft-before-relaunch")
        launch(); open("people"); add()
        saveRestoredForm("people", "field/name", person)
        launch(); open("people")
        XCTAssertTrue(app.staticTexts[person].firstMatch.waitForExistence(timeout: 10), "people saved item survives relaunch")
        capture("people-saved-after-relaunch")

        let event = "Audit Event \(runID)"
        launch(); open("calendar"); add()
        let line = app.textFields.matching(identifier: "field/quick").firstMatch
        XCTAssertTrue(line.waitForExistence(timeout: 10), "Calendar adds in one line")
        guard line.exists else { capture("calendar-quick-line-missing"); return }
        line.typeText(event)
        capture("calendar-line-before-relaunch")
        launch(); open("calendar"); add()
        XCTAssertTrue(line.waitForExistence(timeout: 10))
        XCTAssertEqual(line.value as? String, event, "calendar keeps the unsaved line after a kill")
        app.el("quick/more").tap()
        guard let title = formField("calendar", "field/title") else { return }
        XCTAssertEqual(title.value as? String, event, "More options takes the typed line along")
        capture("calendar-draft-before-relaunch")
        launch(); open("calendar"); add()
        XCTAssertTrue(line.waitForExistence(timeout: 10))
        XCTAssertNotEqual(line.value as? String, event, "The line moved into the form")
        app.el("quick/more").tap()
        saveRestoredForm("calendar", "field/title", event)
        launch(); open("calendar")
        XCTAssertTrue(app.el("band/search").waitForExistence(timeout: 10))
        app.el("band/search").tap()
        let search = app.textFields.matching(NSPredicate(format: "identifier BEGINSWITH %@", "search/input/")).firstMatch
        XCTAssertTrue(search.waitForExistence(timeout: 5))
        if search.exists { search.typeText(event) }
        XCTAssertTrue(app.staticTexts[event].firstMatch.waitForExistence(timeout: 10), "calendar saved item survives relaunch")
        capture("calendar-saved-after-relaunch")
    }

    @MainActor private func formField(_ name: String, _ id: String) -> XCUIElement? {
        let field = app.textFields.matching(identifier: id).firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 10), "\(name) primary field exists")
        guard field.exists else { capture("\(name)-durable-field-missing"); return nil }
        let action = app.buttons.matching(identifier: "form/save").firstMatch
        XCTAssertTrue(action.exists)
        if action.exists {
            XCTAssertGreaterThanOrEqual(action.frame.width, 60, "The Save label fits between its horizontal insets")
            let heading = app.el("kit-header-title")
            XCTAssertEqual(heading.frame.midX, app.frame.midX, accuracy: 1)
            XCTAssertLessThan(heading.frame.maxX, action.frame.minX)
        }
        return field
    }

    @MainActor private func saveRestoredForm(_ name: String, _ id: String, _ title: String) {
        guard let restored = formField(name, id) else { return }
        XCTAssertEqual(restored.value as? String, title, "\(name) keeps the unsaved draft after a kill")
        capture("\(name)-draft-restored")
        let save = app.buttons.matching(identifier: "form/save").firstMatch
        XCTAssertTrue(save.exists && save.isEnabled)
        if save.exists && save.isEnabled { save.tap() }
        capture("\(name)-saved")
    }

    @MainActor func testSavedReminderTitleAcceptsCaptionTapAndRevealsInvalidSave() {
        launch(size: UIContentSizeCategory.extraSmall.rawValue)
        open("reminders")
        app.el("list/inbox").tap()
        let row = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@", "inbox-task/")).firstMatch
        guard row.waitForExistence(timeout: 10) else { return XCTFail("Expected a saved Inbox reminder") }
        row.tap()
        app.el("key/edit").tap()
        guard let title = formField("reminders", "field/title") else { return }
        XCTAssertGreaterThanOrEqual(title.frame.height, 43.9)
        title.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.12)).tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 5))
        title.coordinate(withNormalizedOffset: CGVector(dx: 0.98, dy: 0.76)).tap()
        let count = (title.value as? String)?.count ?? 0
        title.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: count))
        app.swipeUp()
        let save = app.el("form/save")
        save.tap()
        let error = app.staticTexts["Enter a title."].firstMatch
        XCTAssertTrue(waitFor {
            error.exists && error.frame.minY > save.frame.maxY && error.frame.maxY < self.app.keyboards.firstMatch.frame.minY
        })
        self.capture("reminder-title-error")
        app.el("form/cancel").tap()
        app.el("confirm/yes").tap()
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
        let title = app.textViews.matching(identifier: "editor-title").firstMatch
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
        XCTAssertTrue(app.staticTexts["first item"].firstMatch.waitForExistence(timeout: 10))
        capture("notes-autosave-after-relaunch")
    }

    @MainActor func testWordsAboveAWrappedLinkEditTheNoteAndTheLinkStillOpens() throws {
        launch()
        open("notes")
        add()
        let title = app.textViews["editor-title"]
        let body = app.textViews["editor-body"]
        let destination = "Trip \(runID) and tickets"
        XCTAssertTrue(title.waitForExistence(timeout: 10))
        title.tap()
        title.typeText(destination)
        body.tap()
        body.typeText("A second page")
        let status = app.staticTexts["note-autosave-status"]
        XCTAssertTrue(waitFor { status.exists && status.label.hasPrefix("Saved") })
        app.el("back").tap()
        add()
        XCTAssertTrue(title.waitForExistence(timeout: 10))
        title.tap()
        title.typeText("Packing list \(runID)")
        body.tap()
        body.typeText("The untouched page. Before travel [[Trip \(runID)")
        let match = app.buttons.matching(NSPredicate(
            format: "identifier BEGINSWITH 'suggest/' AND label CONTAINS %@", destination
        )).firstMatch
        XCTAssertTrue(match.waitForExistence(timeout: 10))
        match.tap()
        app.el("note-format-hide").tap()
        let link = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'link/'")).firstMatch
        XCTAssertTrue(link.waitForExistence(timeout: 10))
        let above = link.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0.5))
            .withOffset(CGVector(dx: 34, dy: -link.frame.height))
        above.tap()
        XCTAssertTrue(body.waitForExistence(timeout: 5))
        app.el("note-format-hide").tap()
        link.tap()
        XCTAssertTrue(waitFor { title.value as? String == destination })
    }

    @MainActor func testSavedNoteIncludesTheLastLineAfterRelaunch() {
        launch(); open("notes"); add()
        let title = "Last line \(runID)"
        let field = app.textViews["editor-title"]
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        field.tap()
        field.typeText(title)
        let body = app.textViews["editor-body"]
        body.tap()
        body.typeText("Train tickets\nKeep the receipt for the final leg")
        let status = app.staticTexts["note-autosave-status"]
        XCTAssertTrue(waitFor { status.exists && status.label.hasPrefix("Saved") })
        capture("notes-confirmed")
        launch(); open("notes")
        let row = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", title)).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        row.tap()
        XCTAssertTrue(app.staticTexts["Keep the receipt for the final leg"].firstMatch.waitForExistence(timeout: 10))
        capture("notes-confirmed-reopened")
    }

    @MainActor func testHealthMetricControlKeepsItsContext() {
        launch(); open("health")
        let exercise = app.buttons["metric/exercise_min"]
        XCTAssertTrue(exercise.waitForExistence(timeout: 10))
        XCTAssertTrue(exercise.label.contains("Exercise"))
        XCTAssertTrue(exercise.label.contains("Typical"))
        let sleep = app.buttons["metric/sleep_min"]
        XCTAssertTrue(sleep.label.contains("Last night"))
        XCTAssertTrue(sleep.label.contains("Within your typical"))
        capture("health-metric-context")
    }

    @MainActor func testMoneyAnnouncesTheDayWithItsTotal() throws {
        launch(); open("money")
        let day = app.descendants(matching: .any).matching(
            NSPredicate(format: "label BEGINSWITH %@ AND label CONTAINS %@", "Today", "₹")
        ).firstMatch
        XCTAssertTrue(day.waitForExistence(timeout: 10))
        capture("money-day-total")
        try app.performAccessibilityAudit(for: .sufficientElementDescription)
    }

    @MainActor func testLockLockerMenuOpensByTheChevronsFromTheWholeRow() {
        continueAfterFailure = false
        launch()
        app.el("tile/settings").tap()
        let row = app.buttons["choice/locker-lock"].firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 5))
        if !row.isHittable {
            let start = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.7))
            let end = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.4))
            start.press(forDuration: 0.05, thenDragTo: end, withVelocity: .slow, thenHoldForDuration: 0)
        }
        XCTAssertTrue(row.isHittable)
        let original = row.label
        let frame = row.frame
        let card = app.buttons["row/apps"].firstMatch
        XCTAssertTrue(card.waitForExistence(timeout: 5))
        XCTAssertEqual(frame.minX, card.frame.minX, accuracy: 1)
        XCTAssertEqual(frame.maxX, card.frame.maxX, accuracy: 1)
        app.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: card.frame.minX + 2, dy: frame.midY)).tap()
        let option = app.buttons["minute"].firstMatch
        XCTAssertTrue(option.waitForExistence(timeout: 5))
        if UIView.userInterfaceLayoutDirection(for: .unspecified) == .rightToLeft {
            XCTAssertLessThanOrEqual(option.frame.minX, frame.minX)
        } else {
            XCTAssertGreaterThanOrEqual(option.frame.maxX, frame.maxX)
        }
        XCTAssertFalse(option.frame.intersects(frame))
        capture("settings-lock-menu")
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.1, dy: 0.18)).tap()
        XCTAssertEqual(row.label, original)
    }

    @MainActor func testMoneyMenuOffersSelectionBeforeFilters() {
        continueAfterFailure = false
        launch()
        open("money")
        let menu = app.buttons["money/filter"].firstMatch
        menu.tap()
        let select = app.buttons["filter/select"].firstMatch
        let filter = app.buttons["filter/open"].firstMatch
        XCTAssertTrue(filter.waitForExistence(timeout: 5))
        XCTAssertLessThan(select.frame.midY, filter.frame.midY)
        capture("money-filter-menu")
        select.tap()
        let done = app.buttons["selection/done"].firstMatch
        XCTAssertTrue(done.waitForExistence(timeout: 5))
        done.tap()
        menu.tap()
        filter.tap()
        XCTAssertTrue(app.el("filter/sheet").waitForExistence(timeout: 5))
    }

    @MainActor func testPersonCardInsetsOpenTheChoiceAndDisclosureSeparately() {
        continueAfterFailure = false
        launch()
        open("people")
        app.buttons["key/add"].firstMatch.tap()
        let menu = app.buttons["field/cadence_every/choice"].firstMatch
        let more = app.buttons["field/more"].firstMatch
        XCTAssertTrue(menu.waitForExistence(timeout: 10))
        XCTAssertTrue(more.waitForExistence(timeout: 5))
        let cancel = app.buttons["form/cancel"].firstMatch.frame
        let save = app.buttons["form/save"].firstMatch.frame
        let left = min(cancel.minX, save.minX)
        let right = max(cancel.maxX, save.maxX)
        let origin = app.coordinate(withNormalizedOffset: .zero)
        origin.withOffset(CGVector(dx: left + 2, dy: menu.frame.midY)).tap()
        let current = app.buttons["never"].firstMatch
        XCTAssertTrue(current.waitForExistence(timeout: 5))
        current.tap()
        XCTAssertTrue(current.waitForNonExistence(timeout: 5))
        XCTAssertFalse(app.el("field/org").exists)
        origin.withOffset(CGVector(dx: right - 2, dy: more.frame.midY)).tap()
        XCTAssertTrue(app.el("field/org").waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["form/save"].firstMatch.isEnabled)
        app.buttons["form/cancel"].firstMatch.tap()
    }

    @MainActor func testTypingAnOrganizationLeavesTheNextPersonFieldsUntouched() {
        continueAfterFailure = false
        launch()
        open("people")
        add()
        let more = app.buttons["field/more"].firstMatch
        more.tap()
        let organization = app.textFields["field/org"].firstMatch
        let role = app.textFields["field/role"].firstMatch
        let department = app.textFields["field/department"].firstMatch
        XCTAssertTrue(organization.waitForExistence(timeout: 5))
        let originalRole = role.value as? String
        let originalDepartment = department.value as? String
        organization.tap()
        app.typeText("K")
        XCTAssertEqual(organization.value as? String, "K")
        XCTAssertGreaterThan(organization.frame.minY, more.frame.maxY)
        app.typeText("ite Works")
        XCTAssertEqual(organization.value as? String, "Kite Works")
        XCTAssertEqual(role.value as? String, originalRole)
        XCTAssertEqual(department.value as? String, originalDepartment)
        more.tap()
        XCTAssertTrue(waitFor { organization.frame.maxY < more.frame.minY })
        XCTAssertEqual(organization.value as? String, "Kite Works")
        more.tap()
        XCTAssertTrue(role.waitForExistence(timeout: 5))
        XCTAssertEqual(role.value as? String, originalRole)
        XCTAssertEqual(department.value as? String, originalDepartment)
        app.buttons["form/cancel"].firstMatch.tap()
        app.buttons["confirm/yes"].firstMatch.tap()
    }

    @MainActor func testMoneyTransactionSurvivesRelaunch() {
        launch()
        open("money")
        app.buttons["key/add"].firstMatch.tap()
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
        XCTAssertFalse(app.el("photo-viewer-date").exists)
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
        let close = app.buttons.matching(NSPredicate(format: "label == %@", "Back")).firstMatch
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
        let opener = app.el("kit-header-title").label
        XCTAssertFalse(opener.isEmpty)
        pdf.tap()
        XCTAssertTrue(app.el("doc/preview").waitForExistence(timeout: 10))
        capture("docs-settled-preview-and-parent")
        let back = app.buttons.matching(identifier: "back").firstMatch
        print("DOC-BACK|\(back.label)")
        XCTAssertEqual(back.label, "Back to \(opener)", "Document back names the page it was opened from")
        back.tap()
        XCTAssertTrue(app.el("band/home").waitForExistence(timeout: 10))
        capture("docs-back-to-the-list")
        pdf.tap()
        XCTAssertTrue(app.el("doc/preview").waitForExistence(timeout: 10))
        app.el("doc/preview").tap()
        let readerBack = app.buttons.matching(identifier: "doc-preview-back").firstMatch
        XCTAssertTrue(readerBack.waitForExistence(timeout: 10), "PDF opens in the reader")
        XCTAssertTrue(app.staticTexts["Lease agreement"].exists, "The reader names the document")
        XCTAssertTrue(app.el("doc-preview-share").exists, "The reader shares the document")
        capture("docs-reader")
        readerBack.tap()
        XCTAssertTrue(waitFor { !readerBack.exists && self.app.el("doc/preview").exists }, "Back returns to the document")
        launch(); open("people")
        let ana = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@ AND label BEGINSWITH %@", "row/", "Ana Díaz")).firstMatch
        XCTAssertTrue(ana.exists)
        ana.tap()
        XCTAssertTrue(app.el("back").waitForExistence(timeout: 10))
        capture("people-settled-ana-detail")
    }
    @MainActor func testUndoMessageRestoresPreviousContactHistory() {
        launch()
        open("people")
        let match = NSPredicate(format: "label BEGINSWITH %@", "Bea Okafor,")
        let person = app.buttons.matching(match).firstMatch
        XCTAssertTrue(person.waitForExistence(timeout: 10))
        guard person.exists else { return }
        let original = person.label
        XCTAssertFalse(original.localizedCaseInsensitiveContains("last touch"), original)
        if person.frame.maxY > app.frame.maxY - 100 {
            let start = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.65))
            start.press(forDuration: 0.05, thenDragTo: start.withOffset(CGVector(dx: 0, dy: -180)),
                        withVelocity: 300, thenHoldForDuration: 0.2)
        }
        person.tap()
        app.el("reach/log").tap()
        app.el("kind/touch_kind:message").tap()
        app.el("status/undo").tap()
        XCTAssertTrue(app.staticTexts["Undone"].waitForExistence(timeout: 10))
        XCTAssertFalse(app.staticTexts["Last touch today"].exists)
        capture("people-message-undone")
        launch()
        open("people")
        let restored = app.buttons.matching(match).firstMatch
        XCTAssertTrue(restored.waitForExistence(timeout: 10))
        XCTAssertEqual(restored.label, original)
        capture("people-history-after-relaunch")
    }

    @MainActor func testTodayChecksNameTheirReminder() {
        launch()
        capture("home-reminder-alignment")
        open("reminders")
        app.el("smart/today").tap()
        let checks = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@ AND identifier ENDSWITH %@", "task/", "/check"))
        XCTAssertTrue(checks.firstMatch.waitForExistence(timeout: 10))
        for check in checks.allElementsBoundByIndex {
            XCTAssertFalse(check.label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            XCTAssertGreaterThanOrEqual(check.frame.width, 43.9)
            XCTAssertGreaterThanOrEqual(check.frame.height, 43.9)
        }
        let single = app.staticTexts.matching(NSPredicate(format: "label ENDSWITH %@", "Renew passport")).firstMatch
        XCTAssertTrue(single.exists)
        guard single.exists else { return }
        for name in ["Renew passport", "Pay electricity bill and confirm"] {
            let title = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", name)).firstMatch
            let ring = checks.matching(NSPredicate(format: "label CONTAINS %@", name)).firstMatch
            XCTAssertTrue(title.exists && ring.exists)
            guard title.exists && ring.exists else { continue }
            XCTAssertEqual(ring.frame.midY, title.frame.minY + single.frame.height / 2, accuracy: 1,
                           "Completion stays beside the first line when there is a date below the title")
        }
        capture("today-named-checks")
    }

    @MainActor private func openCalendarDay() {
        open("calendar")
        XCTAssertTrue(app.el("header/period").waitForExistence(timeout: 10))
    }

    @MainActor func testCalendarReminderControlsHaveAccessibleTargets() {
        launch()
        openCalendarDay()
        let checks = app.buttons.matching(NSPredicate(format: "identifier ENDSWITH %@", "/check")).allElementsBoundByIndex
        XCTAssertFalse(checks.isEmpty)
        let pixelsPerPoint = CGFloat(app.screenshot().image.cgImage?.width ?? 0) / app.frame.width
        XCTAssertGreaterThan(pixelsPerPoint, 0)
        for check in checks {
            XCTAssertGreaterThanOrEqual((check.frame.width * pixelsPerPoint).rounded(), 44 * pixelsPerPoint)
            XCTAssertGreaterThanOrEqual((check.frame.height * pixelsPerPoint).rounded(), 44 * pixelsPerPoint)
            XCTAssertFalse(check.label.isEmpty, "A reminder control names its task")
        }
        let overdue = overdueLine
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
            XCTAssertLessThanOrEqual(name.frame.maxX, app.frame.maxX - 20, "Roster names stay out of the margin the alphabet rail stands in")
        }
    }

    @MainActor private var overdueLine: XCUIElement {
        app.buttons.matching(NSPredicate(format: "label ENDSWITH 'overdue reminders'")).firstMatch
    }

    @MainActor func testCalendarShowsThreeAllDayItemsAndOpensOverdueInReminders() {
        launch()
        openCalendarDay()
        let third = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Ana Díaz’s birthday'")).firstMatch
        XCTAssertTrue(third.waitForExistence(timeout: 10))
        XCTAssertFalse(app.buttons["calendar-all-day-more"].exists, "Three items are not folded")
        overdueLine.tap()
        XCTAssertTrue(app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'task/'")).firstMatch.waitForExistence(timeout: 10))
        capture("calendar-overdue-in-reminders")
    }

    @MainActor private func launch(room: String) {
        app.terminate()
        app = XCUIApplication()
        app.launchEnvironment["CENTRAID_DEV_SEED"] = ProcessInfo.processInfo.environment["CENTRAID_DEV_SEED"]
        app.launchEnvironment["CENTRAID_UI_TEST_RUN"] = runID
        app.launchEnvironment["CENTRAID_DEV_ROOM"] = room
        app.launch()
    }

    @MainActor func testCustomRepeatDaysAreSevenEqualKeys() {
        launch(room: "calendar/new")
        let repeats = app.buttons["field/repeat/choice"].firstMatch
        XCTAssertTrue(repeats.waitForExistence(timeout: 40))
        guard repeats.exists else { return }
        repeats.tap()
        app.buttons["Custom repeat"].firstMatch.tap()
        let days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].map { app.buttons[$0].firstMatch }
        XCTAssertTrue(days[0].waitForExistence(timeout: 10))
        capture("calendar-custom-repeat")
        guard days.allSatisfy(\.exists) else { XCTFail("Each day has a key"); return }
        XCTAssertEqual(Set(days.map { Int($0.frame.width.rounded()) }).count, 1)
        XCTAssertEqual(Set(days.map { Int($0.frame.midY.rounded()) }).count, 1)
        XCTAssertTrue(days.allSatisfy { $0.frame.height >= 43.5 })
        app.buttons["field/repeat_ends/choice-on"].firstMatch.tap()
        XCTAssertTrue(app.el("field/until-day").waitForExistence(timeout: 5), "The end date stands in its own row")
        capture("calendar-custom-repeat-on-a-date")
        app.buttons["field/repeat_ends/choice-after"].firstMatch.tap()
        let count = app.textFields["field/count"].firstMatch
        XCTAssertTrue(count.waitForExistence(timeout: 5), "The count stands in its own row")
        capture("calendar-custom-repeat-after")
    }

    @MainActor func testAListSectionIsRenamedAndRemovedFromItsHeading() {
        let name = "Part \(runID)"
        launch(); open("reminders")
        let list = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'list/' AND label BEGINSWITH 'Work'")).firstMatch
        XCTAssertTrue(list.waitForExistence(timeout: 10))
        guard list.exists else { return }
        list.tap()
        XCTAssertTrue(app.el("key/menu").waitForExistence(timeout: 10))
        app.el("key/menu").tap()
        app.buttons["New section"].firstMatch.tap()
        let field = app.textFields["field/title"].firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        field.tap(); field.typeText(name)
        app.el("form/save").tap()
        let more = app.buttons["More, \(name)"].firstMatch
        XCTAssertTrue(more.waitForExistence(timeout: 10), "A section's heading has a menu")
        guard more.exists else { capture("reminders-section-missing"); return }
        more.tap()
        capture("reminders-section-menu")
        app.buttons["Rename"].firstMatch.tap()
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        field.tap(); field.typeText(" two")
        app.el("form/save").tap()
        let renamed = app.buttons["More, \(name) two"].firstMatch
        XCTAssertTrue(renamed.waitForExistence(timeout: 10))
        renamed.tap()
        app.buttons["Remove section"].firstMatch.tap()
        XCTAssertTrue(renamed.waitForNonExistence(timeout: 10))
        XCTAssertTrue(app.buttons["status/undo"].firstMatch.waitForExistence(timeout: 5))
        capture("reminders-section-removed")
    }

    @MainActor func testAReadyWidgetOpensItsFormByTouch() {
        launch()
        app.buttons["Settings"].firstMatch.tap()
        let widgets = app.buttons["Widgets"].firstMatch
        XCTAssertTrue(widgets.waitForExistence(timeout: 10))
        widgets.tap()
        let ready = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'ready/'")).firstMatch
        XCTAssertTrue(ready.waitForExistence(timeout: 10))
        ready.tap()
        XCTAssertTrue(app.buttons["Save and place"].firstMatch.waitForExistence(timeout: 10))
    }

    @MainActor func testCalendarScopeAndHealthDetailChrome() {
        launch(); open("calendar")
        app.el("band/search").tap()
        let search = app.textFields.matching(NSPredicate(format: "identifier BEGINSWITH %@", "search/input/")).firstMatch
        XCTAssertTrue(search.waitForExistence(timeout: 5))
        search.typeText("zzqxv")
        XCTAssertTrue(app.staticTexts["Nothing matches “zzqxv”."].waitForExistence(timeout: 10))
        capture("calendar-correct-search-scope")
        launch(); open("health")
        app.el("metric/steps").tap()
        XCTAssertTrue(app.el("back").waitForExistence(timeout: 10))
        XCTAssertTrue(waitFor { !self.app.el("band/home").exists })
        XCTAssertEqual(app.el("back").label, "Back to Health")
        capture("health-metric-no-root-band")
        app.el("back").tap()
        XCTAssertTrue(app.el("band/home").waitForExistence(timeout: 10))
    }

}
