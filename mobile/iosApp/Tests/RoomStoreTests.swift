import SwiftUI
import Contacts
import CoreLocation
import EventKit
import HealthKit
import ImageIO
import LocalAuthentication
import PDFKit
import Photos
import UIKit
import XCTest
import os
@testable import CentraidApp

@MainActor
final class RoomStoreTests: XCTestCase {
    func testTypingKeepsTheLatestTextAndPreservesReturnsAndOtherActions() async {
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core)
        var shown = Centraid_Core_V1_RoomShown()
        shown.instance = 7
        var editor = Centraid_Core_V1_RoomNoteEditor()
        editor.autosave.label = "Saved"
        var block = Centraid_Core_V1_RoomBlock()
        block.kind = .noteEditor(editor)
        shown.room.state = .ready(.with { $0.blocks = [block] })
        func status() -> String? {
            guard case .ready(let ready)? = store.presentingEdits(in: shown).room.state,
                  case .noteEditor(let note)? = ready.blocks.first?.kind else { return nil }
            return note.autosave.label
        }
        func type(_ seq: UInt64, _ text: String) {
            store.canvas(instance: 7, selectorID: "editor", kind: .noteEdit(.with {
                $0.seq = seq
                $0.body = text
                $0.caret = UInt32(text.utf16.count)
            }))
        }
        type(1, "a")
        type(2, "ab")
        type(3, "abc")
        type(4, "abc\n")
        type(5, "abc\nd")
        store.tap(instance: 7, selectorID: "menu")
        type(6, "abc\nde")
        XCTAssertEqual(status(), KitWords.PENDING)
        _ = await store.reportDeviceFacts(.init())
        XCTAssertEqual(status(), "Saved")
        var calls: [String] = []
        for await request in core.requests {
            guard case .room(let room)? = request.kind else { continue }
            if case .facts? = room.kind { break }
            guard case .send(let send)? = room.kind else { continue }
            switch send.event.kind {
            case .canvas(let event)?:
                if case .noteEdit(let edit)? = event.kind { calls.append(edit.body) }
            case .tap(let tap)?: calls.append(tap.selectorID)
            default: break
            }
        }
        XCTAssertEqual(calls, ["abc", "abc\n", "abc\nd", "menu", "abc\nde"])
    }

    func testLettersWaitingInTheMiddleOfANoteGoAsOneAndAKeyStandsBetweenThem() async {
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core)
        func type(_ seq: UInt64, _ marked: String) {
            let parts = marked.components(separatedBy: "^")
            store.canvas(instance: 7, selectorID: "editor", kind: .noteEdit(.with {
                $0.seq = seq
                $0.body = parts.joined()
                $0.caret = UInt32(parts[0].utf16.count)
            }))
        }
        type(1, "| a^ |\nend")
        type(2, "| ab^ |\nend")
        type(3, "| abb^ |\nend")
        store.canvas(instance: 7, selectorID: "editor", kind: .noteFormat(.with { $0.seq = 4 }))
        type(5, "| abbc^ |\nend")
        type(6, "| abbc |\n\n^end")
        type(7, "| abbc |\n\nx^end")
        type(8, "| abbc |\n\nxy^end")
        type(9, "| ab^ |\n\nxyend")
        _ = await store.reportDeviceFacts(.init())
        var calls: [String] = []
        for await request in core.requests {
            guard case .room(let room)? = request.kind else { continue }
            if case .facts? = room.kind { break }
            guard case .send(let send)? = room.kind, case .canvas(let event)? = send.event.kind else { continue }
            switch event.kind {
            case .noteEdit(let edit)?: calls.append(edit.body)
            case .noteFormat(let key)?: calls.append("key \(key.seq)")
            default: break
            }
        }
        XCTAssertEqual(calls, [
            "| abb |\nend", "key 4", "| abbc |\nend", "| abbc |\n\nend", "| abbc |\n\nxyend", "| ab |\n\nxyend",
        ])
    }

    func testWaitingLettersAreJoinedOnlyToTheEndOfAWordAndWhereTheCaretWas() async {
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core)
        func send(_ seq: UInt64, _ title: String, _ marked: String) {
            let parts = marked.components(separatedBy: "^")
            store.canvas(instance: 7, selectorID: "editor", kind: .noteEdit(.with {
                $0.seq = seq
                $0.title = title
                $0.body = parts.joined()
                $0.caret = UInt32(parts[0].utf16.count)
            }))
        }
        send(1, "T", "^")
        send(2, "Tr", "^")
        send(3, "Tr ", "^")
        send(4, "Tr x", "^")
        store.tap(instance: 7, selectorID: "menu")
        send(5, "Tr x", "a^")
        send(6, "Tr x", "aa^")
        send(7, "Tr x", "aa.^")
        send(8, "Tr x", "aa. ^")
        send(9, "Tr x", "aa. b^")
        send(10, "Tr x", "aa. b\u{1F600}^")
        send(11, "Tr x", "c^aa. b\u{1F600}")
        send(12, "Tr x", "cc^aa. b\u{1F600}")
        _ = await store.reportDeviceFacts(.init())
        var calls: [String] = []
        for await request in core.requests {
            guard case .room(let room)? = request.kind else { continue }
            if case .facts? = room.kind { break }
            guard case .send(let send)? = room.kind, case .canvas(let event)? = send.event.kind,
                  case .noteEdit(let edit)? = event.kind else { continue }
            calls.append("\(edit.title)|\(edit.body)")
        }
        XCTAssertEqual(calls, [
            "Tr |", "Tr x|", "Tr x|aa. ", "Tr x|aa. b\u{1F600}", "Tr x|ccaa. b\u{1F600}",
        ])
    }

    func testAFieldsLettersWaitingForTheCoreGoAsOneAndKeepTheirPlace() async {
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core)
        store.change(instance: 7, selectorID: "field/quick", seq: 1, value: .text("L"))
        store.change(instance: 7, selectorID: "field/quick", seq: 2, value: .text("Lu"))
        store.change(instance: 7, selectorID: "field/quick", seq: 3, value: .text("Lun"))
        store.change(instance: 7, selectorID: "field/place", seq: 1, value: .text("C"))
        store.tap(instance: 7, selectorID: "save")
        store.change(instance: 7, selectorID: "field/place", seq: 2, value: .text("Ca"))
        store.change(instance: 8, selectorID: "field/place", seq: 3, value: .text("Caf"))
        store.change(instance: 8, selectorID: "field/place", seq: 4, value: .option("a"))
        store.change(instance: 8, selectorID: "field/place", seq: 5, value: .option("b"))
        _ = await store.reportDeviceFacts(.init())
        var calls: [String] = []
        for await request in core.requests {
            guard case .room(let room)? = request.kind else { continue }
            if case .facts? = room.kind { break }
            guard case .send(let send)? = room.kind else { continue }
            switch send.event.kind {
            case .change(let change)?:
                switch change.value {
                case .text(let text)?: calls.append("\(send.instance) \(change.seq) \(text)")
                case .option(let option)?: calls.append("\(send.instance) \(change.seq) \(option)")
                default: break
                }
            case .tap(let tap)?: calls.append(tap.selectorID)
            default: break
            }
        }
        XCTAssertEqual(calls, ["7 3 Lun", "7 1 C", "save", "7 2 Ca", "8 3 Caf", "8 4 a", "8 5 b"])
    }

    func testPickedFilesAreCoordinatedAndCopiedWithTheirOriginalNames() throws {
        let sourceDirectory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: sourceDirectory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: sourceDirectory) }

        for (name, bytes, mediaType) in [
            ("Harbour.txt", Data("Harbour notes".utf8), "text/plain"),
            ("Visual.png", Data([0x89, 0x50, 0x4e, 0x47]), "image/png"),
            ("ticket.pdf", Data("%PDF".utf8), "application/pdf"),
        ] {
            let source = sourceDirectory.appendingPathComponent(name)
            try bytes.write(to: source)
            let picked = try FilePerformer.copyPickedFile(source)
            let destination = URL(fileURLWithPath: picked.path)
            XCTAssertEqual(picked.name, name)
            XCTAssertEqual(picked.mediaType, mediaType)
            XCTAssertEqual(picked.size, UInt64(bytes.count))
            XCTAssertEqual(try Data(contentsOf: destination), bytes)
            try FileManager.default.removeItem(at: destination)
        }
    }

    func testRecentAndContainerRowsScrollAboveTheSearchField() throws {
        func descendants(_ root: UIView) -> [UIView] {
            root.subviews.flatMap { [$0] + descendants($0) }
        }
        let rows = (0..<10).map { index in
            Centraid_Core_V1_RoomRow.with {
                $0.selectorID = "result/\(index)"
                $0.title = "Lisbon \(index)"
            }
        }
        for recents in [true, false] {
            let shown = Centraid_Core_V1_RoomShown.with {
                $0.instance = 1
                $0.room = .with { room in
                    room.key = "notes"
                    room.kind = .appPlace
                    room.ready = .init()
                    room.search = .with { search in
                        search.open = true
                        search.selectorID = "search"
                        if recents { search.recent = rows } else { search.containers = rows }
                    }
                }
            }
            let view = RoomView(shown: shown, store: RoomStore(core: RoomEffectTestCore()))
                .frame(width: 360, height: 270)
            let host = UIHostingController(rootView: view)
            let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 360, height: 270))
            window.rootViewController = host
            window.isHidden = false
            defer {
                window.isHidden = true
                window.rootViewController = nil
            }
            host.view.setNeedsLayout()
            host.view.layoutIfNeeded()

            let views = descendants(host.view)
            let scroll = try XCTUnwrap(views.compactMap { $0 as? UIScrollView }.first {
                $0.bounds.height > 0 && $0.contentSize.height > max(270, $0.bounds.height)
            })
            let field = try XCTUnwrap(views.compactMap { $0 as? UITextField }.first)
            XCTAssertFalse(field.isDescendant(of: scroll))
        }
    }

    func testRoomTextSyncAcceptedSeqRule() {
        var sync = RoomTextSync()
        XCTAssertTrue(sync.shouldAdopt(remoteValue: "hello", acceptedSeq: 0, localText: ""))

        let s1 = sync.nextSeq()
        XCTAssertEqual(s1, 1)
        let s2 = sync.nextSeq()
        XCTAssertEqual(s2, 2)

        XCTAssertFalse(sync.shouldAdopt(remoteValue: "late response", acceptedSeq: 1, localText: "he"))
        XCTAssertFalse(sync.shouldAdopt(remoteValue: "he", acceptedSeq: 2, localText: "he"))
        XCTAssertTrue(sync.shouldAdopt(remoteValue: "server value", acceptedSeq: 2, localText: "he"))
    }

    func testASecretFieldTakesRustsTextOnceAndHidesItWhenTheAppLeaves() {
        var drawn = Centraid_Core_V1_RoomSecret()
        drawn.acceptedSeq = 2
        var sight = RoomSecretSight(lines: false)
        XCTAssertFalse(sight.shown)
        XCTAssertNil(sight.take(drawn, after: 2), "an answer with no value clears nothing typed")

        drawn.value = "made-up"
        drawn.rev = 3
        drawn.shown = true
        XCTAssertNil(sight.take(drawn, after: 3), "a newer edit is in flight")
        XCTAssertEqual(sight.take(drawn, after: 2), "made-up")
        XCTAssertTrue(sight.shown)
        XCTAssertNil(sight.take(drawn, after: 2))

        sight.left(holding: "made-up")
        XCTAssertFalse(sight.shown)
        sight.turn()
        XCTAssertTrue(sight.shown)

        var lines = RoomSecretSight(lines: true)
        XCTAssertTrue(lines.shown)
        lines.left(holding: "one\ntwo")
        XCTAssertFalse(lines.shown)
        lines.left(holding: "")
        XCTAssertTrue(lines.shown)
    }

    func testRoomTextSyncResumesAfterTheCoresSeq() {
        var redrawn = RoomTextSync()
        redrawn.resume(after: 6)
        XCTAssertEqual(redrawn.nextSeq(), 7, "a redrawn field's next keystroke must not read as stale")
        redrawn.resume(after: 3)
        XCTAssertEqual(redrawn.nextSeq(), 8)

        XCTAssertFalse(redrawn.isEcho("Sim-pa", remoteValue: "Sim-pa", acceptedSeq: 7), "an edit is in flight")
        XCTAssertTrue(redrawn.isEcho("Sim-pa", remoteValue: "Sim-pa", acceptedSeq: 8))
        XCTAssertFalse(redrawn.isEcho("Sim-pass", remoteValue: "Sim-pa", acceptedSeq: 8))
    }

    func testAFieldDrawnAgainMidTypingKeepsTheNewerText() {
        var sync = RoomTextSync()
        XCTAssertEqual(sync.appear(remoteValue: "", acceptedSeq: 0).text, "")
        _ = sync.send("Friday")
        _ = sync.send("Friday 1pm")

        let shown = sync.appear(remoteValue: "Friday", acceptedSeq: 1)
        XCTAssertEqual(shown.text, "Friday 1pm", "an older value must not replace typing in flight")
        XCTAssertEqual(shown.again, 3, "the page may have dropped what was typed, so it is said again")
        XCTAssertEqual(sync.nextSeq(), 4)

        let half = sync.appear(remoteValue: "half a thought", acceptedSeq: 9)
        XCTAssertEqual(half.text, "half a thought")
        XCTAssertNil(half.again)
        XCTAssertEqual(sync.nextSeq(), 10, "a field drawn again counts on after the core")
    }

    func testAnAnswerToSentWordsDoesNotBringThemBack() {
        var sync = RoomTextSync()
        XCTAssertEqual(sync.send("When is lunch?"), 1)
        XCTAssertEqual(sync.send(""), 2)
        XCTAssertNil(sync.take("When is lunch?", acceptedSeq: 1, shown: ""))
        XCTAssertNil(sync.take("", acceptedSeq: 2, shown: ""))
        XCTAssertEqual(sync.take("When is lunch?", acceptedSeq: 2, shown: ""), "When is lunch?", "a refused send comes back")
    }

    func testParseAppearance() {
        XCTAssertEqual(RoomStore.parseAppearance(#"{"v":1,"value":"light"}"#), .light)
        XCTAssertEqual(RoomStore.parseAppearance(#"{"v":1,"value":"dark"}"#), .dark)
        XCTAssertNil(RoomStore.parseAppearance(#"{"v":1,"value":"system"}"#))
        XCTAssertNil(RoomStore.parseAppearance("not json"))
    }

    func testAppearanceChangeEventReloadsMissingValueBackToSystem() async {
        let core = RoomEffectTestCore(appearance: #"{"v":1,"value":"dark"}"#)
        let store = RoomStore(core: core)
        let systemReset = expectation(description: "appearance key deletion resets to system")
        var schemes: [ColorScheme?] = []
        store.onAppearanceChanged = { scheme in
            schemes.append(scheme)
            if schemes.count == 2 { systemReset.fulfill() }
        }
        await store.start()
        XCTAssertEqual(schemes.count, 1)
        XCTAssertEqual(schemes[0], .dark)
        await core.setAppearance(nil)
        await core.emitChange(table: "appearance")
        await fulfillment(of: [systemReset], timeout: 2)
        XCTAssertNil(schemes[1])
        store.stop()
    }

    func testTheKeptAppearanceIsReadOnceAVaultIsInFrontAndNotTakenAwayBefore() async {
        let core = RoomEffectTestCore(appearance: #"{"v":1,"value":"dark"}"#)
        await core.closeVault(true)
        let store = RoomStore(core: core)
        let applied = expectation(description: "the kept appearance is applied")
        var schemes: [ColorScheme?] = []
        store.onAppearanceChanged = { scheme in
            schemes.append(scheme)
            applied.fulfill()
        }
        await store.start()
        XCTAssertTrue(schemes.isEmpty)
        XCTAssertNil(store.notice)
        await core.closeVault(false)
        await core.emitChange(table: "shelf")
        await fulfillment(of: [applied], timeout: 2)
        XCTAssertEqual(schemes, [.dark])
        store.stop()
    }

    func testAlertsArePlannedOnceTheVaultIsOpenEvenWhenTheLaunchCameBefore() async {
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core)
        await store.start()
        let planned = expectation(description: "the core hears the launch again")
        let reading = Task {
            for await request in core.requests {
                if case .notify(let notify)? = request.kind, case .launched? = notify.kind {
                    planned.fulfill()
                    return
                }
            }
        }
        await core.emitChange(table: "shelf")
        await fulfillment(of: [planned], timeout: 2)
        reading.cancel()
        store.stop()
    }

    func testAMosaicAsksForItsPicturesAgainWhenAPreviewOrTheOriginalArrives() {
        func key(_ pictures: [Centraid_Core_V1_RoomThumbPicture]) -> String {
            PhotoCellsKey.resolve(scope: "s", refs: ["a", "b"], pictures: pictures)
        }
        let absent = key([.absent, .absent])
        let preview = key([.standIn, .absent])
        let whole = key([.whole, .absent])
        XCTAssertEqual(Set([absent, preview, whole]).count, 3)
        XCTAssertEqual(key([.absent, .absent]), absent)
    }

    func testGenericCoreBridgeFailureUsesMemberCopyAndPreservesCoreSentences() {
        XCTAssertEqual(
            RoomStore.coreFailureSentence(NSError(domain: "bridge", code: 1)),
            KitWords.CORE_REQUEST_FAILED
        )
        let refused = Centraid_Core_V1_Error.with { $0.sentence = "The vault is locked." }
        XCTAssertEqual(RoomStore.coreFailureSentence(Core.Failure.refused(refused)), "The vault is locked.")
        XCTAssertEqual(
            RoomStore.coreFailureSentence(Core.Failure.poisoned(diagnosticID: "d1", sentence: "Vault damaged.")),
            "Vault damaged."
        )
    }

    func testOpenScreenEffectForwardsRustRouteAndAcknowledgesOnce() async throws {
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core)
        let expected = Centraid_Core_V1_Route.with {
            $0.screen = "home.export"
            $0.sheet = true
        }
        var received: Centraid_Core_V1_Route?
        store.onOpenScreenRoute = { received = $0 }

        let answerTask = Task {
            var iterator = core.answers.makeAsyncIterator()
            return await iterator.next()
        }
        let effect = Centraid_Core_V1_ShellEffect.with {
            $0.effectID = 407
            $0.kind = .openScreen(.with { $0.route = expected })
        }
        await store.performResponseEffects([effect], instance: 73, responseEpoch: 0)

        XCTAssertEqual(received, expected)
        let answer = await answerTask.value
        XCTAssertEqual(answer?.effectID, 407)
        guard case .done? = answer?.outcome else {
            return XCTFail("forwarded screen route was not acknowledged as done")
        }
        let answerCount = await core.roomEffectAnswerCount()
        XCTAssertEqual(answerCount, 1)
    }

    func testShareInBridgeFailureSurfacesMemberSentence() async throws {
        let inbox = FileManager.default.temporaryDirectory
            .appendingPathComponent("centraid-room-share-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: inbox, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: inbox) }
        try ShareInboxWriter(inboxDirectory: inbox).writeText(
            "Keep this note",
            uuid: "01930000-0000-7000-8000-000000000011"
        )
        let core = RoomEffectTestCore(failShareIn: true)
        let store = RoomStore(core: core)

        let items = await store.drainShareInbox(inboxURL: inbox)
        XCTAssertTrue(items.isEmpty)
        XCTAssertEqual(store.notice?.sentence, KitWords.CORE_REQUEST_FAILED)
        let notice = try XCTUnwrap(store.notice)
        XCTAssertEqual(notice.actionLabel, KitWords.DISMISS)
        store.dismissNotice(notice.seq + 1)
        XCTAssertEqual(store.notice, notice)
        store.dismissNotice(notice.seq)
        XCTAssertNil(store.notice)
    }

    func testShareInWaitsUntilHomeHasAnOpenVault() async throws {
        let inbox = FileManager.default.temporaryDirectory
            .appendingPathComponent("centraid-room-share-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: inbox) }
        try ShareInboxWriter(inboxDirectory: inbox).writeText("A cold launch", uuid: "01930000-0000-7000-8000-000000000013")
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core)
        store.requestShareInboxDrain(inboxURL: inbox)
        var home = shown(instance: 1, depth: 1, key: "home", secure: false, transition: .replace)
        home.room.kind = .home
        home.room.state = .loading(.init())
        store.apply(home)
        store.requestShareInboxDrain(inboxURL: inbox)
        let before = await core.shareInRequestCount()
        XCTAssertEqual(before, 0)
        home.transition = .reload
        home.room.state = .ready(.init())
        store.apply(home)
        await core.waitForShareInRequest()
        store.apply(home)
        let after = await core.shareInRequestCount()
        XCTAssertEqual(after, 1)
    }

    func testShareInDrainRunsOnlyOneCoreRequestAtATime() async throws {
        let inbox = FileManager.default.temporaryDirectory
            .appendingPathComponent("centraid-room-share-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: inbox, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: inbox) }
        try ShareInboxWriter(inboxDirectory: inbox).writeText("One item", uuid: "01930000-0000-7000-8000-000000000012")
        let core = RoomEffectTestCore()
        await core.holdShareInRequest()
        let store = RoomStore(core: core)
        let first = Task { await store.drainShareInbox(inboxURL: inbox) }
        await core.waitForShareInRequest()
        let second = Task { await store.drainShareInbox(inboxURL: inbox) }
        let countWhileHeld = await core.shareInRequestCount()
        XCTAssertEqual(countWhileHeld, 1)
        await core.releaseShareInRequest()
        _ = await first.value
        _ = await second.value
        let finalCount = await core.shareInRequestCount()
        XCTAssertEqual(finalCount, 1)
    }

    func testMissingFolderStillWatchesAvailableSiblingsAndReleasesOldOnes() async {
        let watches = RoomStore.FolderWatches()
        var active: Set<String> = []
        let initial = await watches.replace(["old"]) { ref in
            active.insert(ref)
            return { active.remove(ref) }
        }
        XCTAssertTrue(initial)
        let complete = await watches.replace(["a", "b", "c", "c"]) { ref in
            if ref == "b" { return nil }
            XCTAssertTrue(active.insert(ref).inserted)
            return { XCTAssertNotNil(active.remove(ref)) }
        }
        XCTAssertFalse(complete)
        XCTAssertEqual(active, ["a", "c"])
        watches.cancel()
        XCTAssertTrue(active.isEmpty)
    }

    func testStoppingDuringFolderResolutionCannotReinstallTheOldWatch() async {
        let watches = RoomStore.FolderWatches()
        var released: [String] = []
        let finished = await watches.replace(["a", "b", "c"]) { ref in
            if ref == "b" { watches.cancel() }
            return { released.append(ref) }
        }
        XCTAssertFalse(finished)
        XCTAssertEqual(released, ["a", "b"])
        watches.cancel()
        XCTAssertEqual(released, ["a", "b"])
    }

    func testFolderCredentialsAreRetainedOnlyAfterAnAcceptedPass() async {
        typealias Answer = Centraid_Core_V1_FollowResponse
        let outcomes: [(Centraid_Core_V1_FollowGrant, Answer?, Bool)] = [
            (.granted, Answer(), true),
            (.granted, Answer.with { $0.declined = true }, false),
            (.granted, Answer.with { $0.stale = true }, false),
            (.granted, nil, false),
            (.unavailable, Answer(), false),
            (.cancelled, Answer(), false),
        ]
        for (grant, answer, accepted) in outcomes {
            let pending = RoomStore.PendingStoreRead(core: RoomEffectTestCore(), system: "files", id: 42)
            var retained: Set<String> = ["existing", "newA", "newB"]
            pending.stagedFileGrant("newA")
            pending.stagedFileGrant("newB")
            await pending.finish(grant: grant) { answer } discard: { ref in
                XCTAssertNotNil(retained.remove(ref))
            }
            XCTAssertEqual(retained, accepted ? ["existing", "newA", "newB"] : ["existing"])
            await pending.finish(grant: .cancelled) { nil } discard: { _ in XCTFail("Already resolved") }
        }
    }

    func testStaleOrCancelledFolderReadDiscardsGrantsWithoutSendingAPass() async {
        for stale in [true, false] {
            let task = Task { @MainActor in
                let pending = RoomStore.PendingStoreRead(core: RoomEffectTestCore(), system: "files", id: 42)
                pending.stagedFileGrant("new")
                if stale {
                    _ = await pending.check()
                    XCTAssertTrue(pending.stale)
                }
                var discarded: [String] = []
                await pending.finish(grant: .granted) {
                    XCTFail("No answer should reach the old read")
                    return nil
                } discard: { ref in
                    XCTAssertFalse(Task.isCancelled)
                    discarded.append(ref)
                }
                XCTAssertEqual(discarded, ["new"])
            }
            if !stale { task.cancel() }
            await task.value
        }
    }

    func testPendingReadChecksItsExactIDBeforeAccessAndAfterAPrompt() async {
        let core = RoomEffectTestCore()
        await core.setCurrentRead(42)
        let pending = RoomStore.PendingStoreRead(core: core, system: "calendar", id: 42)
        let initial = await pending.check()
        XCTAssertTrue(initial)
        await core.setCurrentRead(43)
        let resumed = await pending.check()
        XCTAssertFalse(resumed)
        XCTAssertTrue(pending.stale)
        await core.setCurrentRead(42)
        let reused = await pending.check()
        XCTAssertFalse(reused)
        let invalid = RoomStore.PendingStoreRead(core: core, system: "calendar", id: 0)
        let zero = await invalid.check()
        XCTAssertFalse(zero)
        let failed = RoomStore.PendingStoreRead(core: RoomEffectTestCore(failsEveryCall: true), system: "files", id: 1)
        let unavailable = await failed.check()
        XCTAssertFalse(unavailable)
    }

    func testQueuedReadWithoutAnActiveRequestStopsAtStatus() async {
        let core = RoomEffectTestCore()
        await core.setCurrentRead(0)
        let store = RoomStore(core: core)
        var requests = core.requests.makeAsyncIterator()
        await store.answerCoreEffect(.with {
            $0.effectID = 42
            $0.kind = .storeRead(.with { $0.system = "contacts" })
        })
        guard case .follow(let check)? = await requests.next()?.kind else { return XCTFail("Missing read status") }
        XCTAssertEqual(check.system, "contacts")
        XCTAssertEqual(check.askID, 42)
        XCTAssertEqual(check.verb, .status)
        let submitted = await core.followPassCount()
        XCTAssertEqual(submitted, 0)
    }

    func testAStoreReadCannotSubmitItsPreviousScopeAfterRevocation() async {
        let revoked: [Centraid_Core_V1_FollowGrant] = [.refused, .restricted, .unspecified]
        for system in ["contacts", "calendar", "reminders", "camera_roll"] {
            for current in revoked {
                let answer = await RoomStore.checkedStoreRead(
                    .with { $0.system = system },
                    access: { XCTAssertEqual($0, system); return current },
                    snapshot: { _ in (.granted, #"{"complete":true,"records":[],"gone":["secret"]}"#) }
                )
                XCTAssertEqual(answer.0, current == .unspecified ? .unavailable : current)
                XCTAssertTrue(answer.1.isEmpty)
            }
        }
    }

    func testAReadNarrowedToLimitedStartsOverWithoutAPromptOrRemovalHints() async {
        for system in ["contacts", "camera_roll"] {
            var attempts: [Centraid_Core_V1_ShellStoreRead] = []
            let answer = await RoomStore.checkedStoreRead(
                .with {
                    $0.system = system
                    $0.askPermission = true
                    $0.cursor = "previous-scope"
                },
                access: { _ in .limited },
                snapshot: { read in
                    attempts.append(read)
                    return attempts.count == 1 ? (.granted, "previous") : (.limited, "selected")
                }
            )
            XCTAssertEqual(attempts.map(\.askPermission), [true, false])
            XCTAssertEqual(attempts.map(\.cursor), ["previous-scope", ""])
            XCTAssertEqual(answer.0, .limited)
            XCTAssertEqual(answer.1, "selected")
        }
    }

    func testUnstableAccessDiscardsBothAttemptsAndHealthKeepsItsOwnReadResult() async {
        var attempts = 0
        let uncertain = await RoomStore.checkedStoreRead(
            .with { $0.system = "camera_roll" },
            access: { _ in attempts == 1 ? .limited : .granted },
            snapshot: { _ in
                attempts += 1
                return (attempts == 1 ? .granted : .limited, "stale")
            }
        )
        XCTAssertEqual(attempts, 2)
        XCTAssertEqual(uncertain.0, .unavailable)
        XCTAssertTrue(uncertain.1.isEmpty)
        let health = await RoomStore.checkedStoreRead(
            .with { $0.system = "health" },
            access: { _ in nil },
            snapshot: { _ in (.granted, "sample") }
        )
        XCTAssertEqual(health.0, .granted)
        XCTAssertEqual(health.1, "sample")
    }

    private func contactsRead(
        askPermission: Bool,
        authorization: () -> CNAuthorizationStatus,
        request: () async -> Void,
        read: (Bool) async -> String?
    ) async -> (grant: Centraid_Core_V1_FollowGrant, inputJSON: String) {
        await RoomStore.checkedStoreRead(
            .with { $0.system = "contacts"; $0.askPermission = askPermission },
            access: { system in
                XCTAssertEqual(system, "contacts")
                return RoomStore.followGrant(authorization())
            },
            snapshot: { attempt in
                await RoomStore.readContacts(
                    askPermission: attempt.askPermission, authorization: authorization,
                    request: { await request(); return true }, read: read
                )
            }
        )
    }

    func testContactsAbandonAReadWhenTheConnectionStopsDuringAPrompt() async {
        let result = await RoomStore.readContacts(
            askPermission: true, authorization: { .notDetermined }, request: { false },
            read: { _ in XCTFail("A disconnected prompt cannot start a read"); return nil }
        )
        XCTAssertEqual(result.0, .cancelled)
        XCTAssertTrue(result.1.isEmpty)
    }

    @available(iOS 18.0, *)
    func testContactsInitialLimitedChoiceNeverReportsACompleteRead() async {
        var status = CNAuthorizationStatus.notDetermined
        let answer = await contactsRead(
            askPermission: true,
            authorization: { status },
            request: { status = .limited },
            read: { complete in
                XCTAssertFalse(complete)
                return "selected"
            }
        )
        XCTAssertEqual(answer.grant, .limited)
        XCTAssertEqual(answer.inputJSON, "selected")
    }

    @available(iOS 18.0, *)
    func testContactsRescanWhenAccessNarrowsAndDiscardRevokedData() async {
        var status = CNAuthorizationStatus.authorized
        var reads: [Bool] = []
        let limited = await contactsRead(
            askPermission: false,
            authorization: { status },
            request: { XCTFail("A refresh cannot request permission") },
            read: { complete in
                reads.append(complete)
                status = .limited
                return complete ? "obsolete" : "selected"
            }
        )
        XCTAssertEqual(reads, [true, false])
        XCTAssertEqual(limited.grant, .limited)
        XCTAssertEqual(limited.inputJSON, "selected")
        let revoked = await contactsRead(
            askPermission: false,
            authorization: { status },
            request: { XCTFail("A refresh cannot request permission") },
            read: { _ in
                status = .denied
                return "obsolete"
            }
        )
        XCTAssertEqual(revoked.grant, .refused)
        XCTAssertTrue(revoked.inputJSON.isEmpty)
    }

    @available(iOS 18.0, *)
    func testContactsRepeatedScopeChangesDiscardBothReads() async {
        var status = CNAuthorizationStatus.limited
        var reads: [Bool] = []
        let answer = await contactsRead(
            askPermission: false,
            authorization: { status },
            request: { XCTFail("A refresh cannot request permission") },
            read: { complete in
                reads.append(complete)
                status = complete ? .limited : .authorized
                return "obsolete"
            }
        )
        XCTAssertEqual(reads, [false, true])
        XCTAssertEqual(answer.grant, .unavailable)
        XCTAssertTrue(answer.inputJSON.isEmpty)
    }

    func testCoreStoreStoreReadFollowAnswerPreservesAskAndGrant() throws {
        let effect = Centraid_Core_V1_ShellEffect.with {
            $0.effectID = 81
            $0.kind = .storeRead(.with { $0.system = "calendar" })
        }
        let request = try XCTUnwrap(RoomStore.followAnswer(effect, grant: .granted, inputJSON: #"{"origin":{"ref":"contacts","label":"Contacts"},"records":[],"complete":true}"#))
        guard case .follow(let pass)? = request.kind else {
            return XCTFail("Store read did not become a follow answer")
        }
        XCTAssertEqual(pass.verb, .pass)
        XCTAssertEqual(pass.system, "calendar")
        XCTAssertEqual(pass.askID, 81)
        XCTAssertEqual(pass.grant, .granted)
        XCTAssertEqual(pass.inputJson, #"{"origin":{"ref":"contacts","label":"Contacts"},"records":[],"complete":true}"#)
    }

    func testForegroundLimitedGrantDoesNotReplaceTheFirstPhotoSelectionWithAnEmptyRead() async throws {
        let core = RoomEffectTestCore()
        await core.setCurrentRead(42)
        let store = RoomStore(core: core)
        let pending = RoomStore.PendingStoreRead(core: core, system: "camera_roll", id: 42)
        var status = PHAuthorizationStatus.notDetermined
        var selected: [RollAssetRecord] = []
        var pages = 0
        let result = await store.cameraRollSnapshot(
            read: .with { $0.system = "camera_roll"; $0.askPermission = true },
            pending: pending,
            authorization: { status },
            request: {
                status = .limited
                let foreground = store.observedStoreAccess { _ in .limited }
                XCTAssertEqual(foreground.verb, .observeAccess)
                XCTAssertNil(foreground.access["camera_roll"])
                XCTAssertEqual(foreground.access["contacts"], .limited)
                XCTAssertEqual(pages, 0)
                selected = [RollAssetRecord(
                    localIdentifier: "chosen", versionToken: "v1",
                    resources: [.init(ref: "chosen", role: .original, mediaType: "image/jpeg")]
                )]
            },
            readPage: { cursor in
                XCTAssertTrue(cursor.isEmpty)
                pages += 1
                return RollPageResult(assets: selected, exhausted: true)
            }
        )
        XCTAssertEqual(result.0, .limited)
        XCTAssertEqual(pages, 1)
        let page = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(result.1.utf8)) as? [String: Any])
        let items = try XCTUnwrap(page["records"] as? [[String: Any]])
        XCTAssertEqual(items.compactMap { $0["external_id"] as? String }, ["chosen"])
        XCTAssertEqual(page["complete"] as? Bool, false)
        XCTAssertEqual(store.observedStoreAccess { _ in .limited }.access["camera_roll"], .limited)
    }

    func testFinishedPhotoSelectionCanBeGenuinelyEmpty() async throws {
        for permission in [PHAuthorizationStatus.limited, .authorized] {
            let core = RoomEffectTestCore()
            await core.setCurrentRead(42)
            let store = RoomStore(core: core)
            var status = PHAuthorizationStatus.notDetermined
            let answer = await store.cameraRollSnapshot(
                read: .with { $0.system = "camera_roll"; $0.askPermission = true },
                pending: .init(core: core, system: "camera_roll", id: 42),
                authorization: { status },
                request: { status = permission },
                readPage: { _ in RollPageResult(exhausted: true) }
            )
            XCTAssertEqual(answer.0, permission == .limited ? .limited : .granted)
            let page = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(answer.1.utf8)) as? [String: Any])
            XCTAssertEqual((page["records"] as? [Any])?.count, 0)
            XCTAssertEqual(page["complete"] as? Bool, permission == .authorized)
            XCTAssertEqual(page["has_more"] as? Bool, false)
        }
    }

    func testPhotoDenialStaysVisibleDuringAndAfterThePrompt() async {
        let core = RoomEffectTestCore()
        await core.setCurrentRead(42)
        let store = RoomStore(core: core)
        var status = PHAuthorizationStatus.notDetermined
        var prompts = 0
        for ask in [true, false] {
            let answer = await store.cameraRollSnapshot(
                read: .with { $0.system = "camera_roll"; $0.askPermission = ask },
                pending: .init(core: core, system: "camera_roll", id: 42),
                authorization: { status },
                request: {
                    prompts += 1
                    status = .denied
                    XCTAssertEqual(store.observedStoreAccess { _ in .refused }.access["camera_roll"], .refused)
                },
                readPage: { _ in XCTFail("No read without access"); return .init() }
            )
            XCTAssertEqual(answer.0, .refused)
            XCTAssertTrue(answer.1.isEmpty)
        }
        XCTAssertEqual(prompts, 1)
        XCTAssertEqual(store.observedStoreAccess { _ in .limited }.access["camera_roll"], .limited)
        XCTAssertEqual(store.observedStoreAccess { _ in .restricted }.access["camera_roll"], .restricted)
    }

    func testRevokingALimitedPhotoGrantDuringARefreshDiscardsThePage() async {
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core)
        var current = Centraid_Core_V1_FollowGrant.limited
        let result = await RoomStore.checkedStoreRead(
            .with { $0.system = "camera_roll" },
            access: { store.observedStoreAccess { _ in current }.access[$0] },
            snapshot: { read in
                await store.cameraRollSnapshot(
                    read: read, pending: .init(core: core, system: "camera_roll", id: 42),
                    authorization: { .limited },
                    request: { XCTFail("A refresh cannot prompt for access") },
                    readPage: { _ in
                        current = .refused
                        return RollPageResult(exhausted: true)
                    }
                )
            }
        )
        XCTAssertEqual(result.0, .refused)
        XCTAssertTrue(result.1.isEmpty)
    }

    func testDisconnectWhileChoosingPhotosDiscardsTheReadAndReleasesThePrompt() async {
        let core = RoomEffectTestCore()
        await core.setCurrentRead(42)
        let store = RoomStore(core: core)
        let answer = await store.cameraRollSnapshot(
            read: .with { $0.system = "camera_roll"; $0.askPermission = true },
            pending: .init(core: core, system: "camera_roll", id: 42),
            authorization: { .notDetermined },
            request: { await core.setCurrentRead(0) },
            readPage: { _ in XCTFail("The original connection was dropped"); return .init() }
        )
        XCTAssertEqual(answer.0, .cancelled)
        XCTAssertTrue(answer.1.isEmpty)
        XCTAssertEqual(store.observedStoreAccess { _ in .limited }.access["camera_roll"], .limited)
    }

    func testCameraRollInputNamesWhatThePlatformDeletedAndOnlyThat() throws {
        let none = try XCTUnwrap(RoomStore.cameraRollInputJSON(
            cursor: "k|opaque", records: [], complete: true))
        let nonePayload = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(none.utf8)) as? [String: Any])
        XCTAssertNil(nonePayload["gone"], "a walk says nothing of deletion")

        let json = try XCTUnwrap(RoomStore.cameraRollInputJSON(
            cursor: "k|opaque", records: [], complete: false, gone: ["asset-1", "asset-2"]))
        let payload = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any])
        XCTAssertEqual(payload["gone"] as? [String], ["asset-1", "asset-2"])
    }

    func testCameraRollPageUsesMetadataAndDoesNotReadOrNameFileBytes() throws {
        let asset = RollAssetRecord(
            localIdentifier: "asset-local-id", after: "after", video: false,
            versionToken: "version-1", capturedAt: "2026-11-27T10:20:30Z",
            width: 1600, height: 1200,
            resources: [RollResourceRecord(ref: "asset-local-id", role: .original, mediaType: "image/heic")]
        )
        let json = try XCTUnwrap(RoomStore.cameraRollInputJSON(
            cursor: "k|opaque-next|asset-local-id",
            records: [RoomStore.cameraRollMetadata(asset)], complete: false, hasMore: true
        ))
        let payload = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any])
        let origin = try XCTUnwrap(payload["origin"] as? [String: Any])
        XCTAssertEqual(origin["cursor"] as? String, "k|opaque-next|asset-local-id")
        XCTAssertEqual(payload["metadata_only"] as? Bool, true)
        XCTAssertEqual(payload["has_more"] as? Bool, true)
        XCTAssertNil(payload["gone"])
        let row = try XCTUnwrap((payload["records"] as? [[String: Any]])?.first)
        let fields = try XCTUnwrap(row["fields"] as? [String: Any])
        XCTAssertEqual(row["version_token"] as? String, "version-1")
        XCTAssertNil(fields["blob"])
        XCTAssertEqual(fields["media_type"] as? String, "image/heic")
    }

    func testPhotoDeleteRequiresExactHashAndSizeAndAcknowledgesOnlyAbsentRefs() {
        func item(
            _ ref: String,
            hashByte: UInt8 = 0xab,
            size: UInt64 = 19
        ) -> Centraid_Core_V1_ShellPhotoDeleteItem {
            .with {
                $0.osRef = ref
                $0.contentHash = Data(repeating: hashByte, count: 32)
                $0.byteSize = size
            }
        }

        let camera = item("asset-1#camera")
        let duplicate = item("asset-1#camera")
        let paired = item("asset-1#pairedVideo")
        let other = item("asset-2#r1700000000000")

        XCTAssertEqual(RoomStore.uniquePhotoDeleteItems([camera, duplicate, paired])?.count, 2)
        XCTAssertNil(RoomStore.uniquePhotoDeleteItems([
            camera,
            item("asset-1#camera", hashByte: 0xcd),
        ]))
        XCTAssertNil(RoomStore.uniquePhotoDeleteItems([item("asset-1#unknown")]))
        XCTAssertNil(RoomStore.uniquePhotoDeleteItems([item("asset-1#camera", size: 0)]))
        XCTAssertTrue(RoomStore.photoDeleteWitnessMatches(
            camera,
            hash: String(repeating: "ab", count: 32),
            byteSize: 19
        ))
        XCTAssertFalse(RoomStore.photoDeleteWitnessMatches(
            camera,
            hash: String(repeating: "cd", count: 32),
            byteSize: 19
        ))
        XCTAssertFalse(RoomStore.photoDeleteWitnessMatches(
            camera,
            hash: String(repeating: "ab", count: 32),
            byteSize: 20
        ))
        XCTAssertEqual(
            RoomStore.photoDeleteAcknowledgedRefs(
                [camera, paired, other],
                deletedAssetIdentifiers: ["asset-1"],
                authorization: .authorized
            ),
            ["asset-1#camera", "asset-1#pairedVideo"]
        )
        XCTAssertTrue(RoomStore.photoDeleteCanProveAbsence(.authorized))
    }

    func testPhotoDeleteDoesNotAcknowledgeAbsenceWhenAuthorizationFallsToLimited() {
        let item = Centraid_Core_V1_ShellPhotoDeleteItem.with {
            $0.osRef = "asset-1#camera"
            $0.contentHash = Data(repeating: 0xab, count: 32)
            $0.byteSize = 19
        }
        XCTAssertFalse(RoomStore.photoDeleteCanProveAbsence(.limited))
        XCTAssertTrue(
            RoomStore.photoDeleteAcknowledgedRefs(
                [item],
                deletedAssetIdentifiers: ["asset-1"],
                authorization: .limited
            ).isEmpty,
            "an authorization loss after deletion must not release the held original"
        )
    }

    func testCameraRollPartialMetadataPageDoesNotRequestAnImmediateHotLoop() throws {
        let json = try XCTUnwrap(RoomStore.cameraRollInputJSON(
            cursor: "k|opaque-partial-cursor",
            records: [],
            complete: false,
            hasMore: false
        ))
        let payload = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any])
        XCTAssertEqual(payload["complete"] as? Bool, false)
        XCTAssertEqual(payload["has_more"] as? Bool, false)
        XCTAssertTrue((payload["records"] as? [Any] ?? []).isEmpty)
    }

    func testCameraRollMetadataKeepsTheLivePhotoAsOnePairedPhoto() throws {
        let asset = RollAssetRecord(
            localIdentifier: "capture", versionToken: "version-2",
            resources: [
                RollResourceRecord(ref: "capture", role: .original, mediaType: "image/heic"),
                RollResourceRecord(ref: "capture::paired", role: .pairedVideo, mediaType: "video/quicktime"),
            ]
        )
        let row = RoomStore.cameraRollMetadata(asset)
        let fields = try XCTUnwrap(row["fields"] as? [String: Any])
        let roles = try XCTUnwrap(fields["paired_roles"] as? [[String: Any]])
        XCTAssertEqual(fields["form"] as? String, "image")
        XCTAssertEqual(roles.compactMap { $0["role"] as? String }, ["original", "motion"])
        XCTAssertNil(fields["motion_blob"])
    }

    func testFiveHundredMetadataRowsFitOnePageWithoutAFileByteBudget() throws {
        let rows = (0..<500).map { index in
            RoomStore.cameraRollMetadata(RollAssetRecord(
                localIdentifier: "asset-\(index)", versionToken: "version-1",
                resources: [RollResourceRecord(ref: "asset-\(index)", role: .original, mediaType: "image/heic")]
            ))
        }
        let json = try XCTUnwrap(RoomStore.cameraRollInputJSON(cursor: "next", records: rows, complete: false, hasMore: true))
        let payload = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any])
        XCTAssertEqual((payload["records"] as? [Any])?.count, 500)
        XCTAssertNil(RoomStore.cameraRollInputJSON(cursor: "next", records: rows + [rows[0]], complete: false))
    }

    func testCameraRollPageRejectsUnstagedOrMalformedRecords() {
        XCTAssertNil(RoomStore.cameraRollInputJSON(
            cursor: "",
            records: [["external_id": "asset", "size": 1, "fields": ["media_type": "image/jpeg"]]],
            complete: true
        ))
    }

    func testStoreReadEffectFromCoreAnswersOneUnavailableFollowRequest() async throws {
        let core = RoomEffectTestCore()
        var readerCalls = 0
        let store = RoomStore(core: core, nativeFollowReader: { read in
            readerCalls += 1
            XCTAssertEqual(read.system, "calendar")
            XCTAssertFalse(read.askPermission)
            return (.unavailable, "")
        })
        var effect = Centraid_Core_V1_ShellEffect()
        effect.effectID = 101
        effect.kind = .storeRead(.with { $0.system = "calendar" })
        var requests = core.requests.makeAsyncIterator()
        await store.answerCoreEffect(effect)
        let next = await requests.next()
        let request = try XCTUnwrap(next)
        guard case .follow(let pass)? = request.kind else { return XCTFail("Expected FollowRequest") }
        XCTAssertEqual(pass.verb, .pass)
        XCTAssertEqual(pass.system, "calendar")
        XCTAssertEqual(pass.askID, 101)
        XCTAssertEqual(pass.grant, .unavailable)
        XCTAssertEqual(readerCalls, 1)
    }

    func testNativeReaderAdapterFeedsSnapshotIntoExactlyOneCorePass() async throws {
        let core = RoomEffectTestCore()
        var readerCalls: [(String, Bool)] = []
        let payload = #"{"snapshots":[{"origin":{"ref":"calendar:work","label":"Work"},"records":[],"complete":true}]}"#
        let store = RoomStore(core: core, nativeFollowReader: { read in
            readerCalls.append((read.system, read.askPermission))
            return (.granted, payload)
        })
        var effect = Centraid_Core_V1_ShellEffect()
        effect.effectID = 234
        effect.kind = .storeRead(.with { $0.system = "calendar"; $0.askPermission = true })
        var requests = core.requests.makeAsyncIterator()
        await store.answerCoreEffect(effect)
        let next = await requests.next()
        let request = try XCTUnwrap(next)
        XCTAssertEqual(readerCalls.count, 1)
        XCTAssertEqual(readerCalls.first?.0, "calendar")
        XCTAssertEqual(readerCalls.first?.1, true)
        guard case .follow(let pass)? = request.kind else { return XCTFail("Expected FollowRequest") }
        XCTAssertEqual(pass.verb, .pass)
        XCTAssertEqual(pass.askID, 234)
        XCTAssertEqual(pass.grant, .granted)
        XCTAssertEqual(pass.inputJson, payload)
    }

    func testVaultControlsBypassAnInFlightReaderAndNeverReplyToClosedRooms() async {
        let core = RoomEffectTestCore()
        let readStarted = expectation(description: "native reader is suspended")
        let controlsFinished = expectation(description: "controls after duplicate events completed")
        var resumeRead: CheckedContinuation<(Centraid_Core_V1_FollowGrant, String), Never>?
        var performed: [UInt64] = []
        let store = RoomStore(core: core, shellEffectPerformer: { effect in
            performed.append(effect.effectID)
            switch effect.kind {
            case .ownerCheck(let check)?: XCTAssertTrue(check.cancel)
            case .clipboardCopy(let copy)?:
                XCTAssertTrue(copy.clearOwned_p)
                XCTAssertEqual(copy.ownerVaultID, "previous-vault")
            default: XCTFail("Only lifecycle controls reach this performer")
            }
            if effect.effectID == 504 { controlsFinished.fulfill() }
            return .done(.init())
        }, nativeFollowReader: { _ in
            await withCheckedContinuation { continuation in
                resumeRead = continuation
                readStarted.fulfill()
            }
        })
        defer {
            store.stop()
            resumeRead?.resume(returning: (.cancelled, ""))
        }
        await store.start()
        await core.emitEffect(.with {
            $0.effectID = 501
            $0.kind = .storeRead(.with { $0.system = "contacts" })
        })
        await fulfillment(of: [readStarted], timeout: 2)
        let cancel = Centraid_Core_V1_ShellEffect.with {
            $0.effectID = 502
            $0.kind = .ownerCheck(.with { $0.cancel = true })
        }
        let clear = Centraid_Core_V1_ShellEffect.with {
            $0.effectID = 503
            $0.kind = .clipboardCopy(.with {
                $0.clearOwned_p = true
                $0.ownerVaultID = "previous-vault"
            })
        }
        for effect in [cancel, clear, cancel, clear] { await core.emitEffect(effect) }
        await core.emitEffect(.with {
            $0.effectID = 504
            $0.kind = .ownerCheck(.with { $0.cancel = true })
        })
        await fulfillment(of: [controlsFinished], timeout: 2)
        XCTAssertEqual(performed, [502, 503, 504])
        let replies = await core.roomEffectAnswerCount()
        XCTAssertEqual(replies, 0)
    }

    func testEventKitWatchLivesUntilBothSourcesDisconnectOrTheVaultCloses() async throws {
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core)
        func watch(_ system: String, _ on: Bool) async {
            await store.answerCoreEffect(.with {
                $0.kind = .phoneWatch(.with {
                    $0.system = system
                    $0.on = on
                })
            })
        }
        await watch("contacts", true)
        XCTAssertNil(store.eventWatchStore)
        await watch("calendar", true)
        let observed = try XCTUnwrap(store.eventWatchStore)
        await watch("reminders", true)
        await watch("calendar", true)
        XCTAssertTrue(store.eventWatchStore === observed)
        await watch("calendar", false)
        XCTAssertTrue(store.eventWatchStore === observed)
        NotificationCenter.default.post(name: .EKEventStoreChanged, object: observed)
        for _ in 0..<100 {
            if await core.followTriggerCount() > 0 { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        let count = await core.followTriggerCount()
        XCTAssertEqual(count, 1)
        await watch("reminders", false)
        XCTAssertNil(store.eventWatchStore)
        await watch("reminders", true)
        XCTAssertNotNil(store.eventWatchStore)
        XCTAssertFalse(store.eventWatchStore === observed)
        store.stop()
        XCTAssertNil(store.eventWatchStore)
    }

    func testWorkThePhoneDoesByItselfIsNeverSaidOverThePage() async throws {
        let read = Centraid_Core_V1_ShellEffect.with {
            $0.effectID = 102
            $0.kind = .storeRead(.with { $0.system = "contacts" })
        }
        for core in [
            RoomEffectTestCore(followSentence: "The phone's contacts could not be added."),
            RoomEffectTestCore(failsEveryCall: true),
        ] {
            let store = RoomStore(core: core)
            await store.answerCoreEffect(read)
            XCTAssertTrue(store.scheduleFilesTrigger())
            for await request in core.requests {
                if case .follow(let follow)? = request.kind, follow.verb == .trigger { break }
            }
            _ = await store.reportDeviceFacts(.init())
            XCTAssertNil(store.notice)
        }
    }

    func testAnActTheCoreRefusedIsSaidUntilTheNextOne() async throws {
        let core = RoomEffectTestCore(failsEveryCall: true)
        let store = RoomStore(core: core)
        await store.open(key: "notes")
        let first = try XCTUnwrap(store.notice)
        XCTAssertEqual(first.sentence, KitWords.CORE_REQUEST_FAILED)
        await store.open(key: "notes")
        XCTAssertNotEqual(store.notice?.seq, first.seq)
    }

    func testASheetLeavesThePageUnderItAsItWas() {
        let store = RoomStore(core: RoomEffectTestCore())
        let locker = shown(instance: 1, depth: 1, key: "locker", secure: true, transition: .replace, revision: 1)
        let item = shown(instance: 2, depth: 2, key: "locker/item/a", secure: true, transition: .push, revision: 2)
        var history = shown(instance: 3, depth: 3, key: "locker/item/a/versions", secure: true, transition: .push, revision: 4)
        history.room.kind = .sheet
        [locker, item, history].forEach(store.apply)
        XCTAssertEqual(store.currentStack.map(\.room.key), ["", "locker/item/a"])

        store.apply(shown(instance: 2, depth: 2, key: "locker/item/a", secure: true, transition: .reload, revision: 3))
        XCTAssertEqual(store.currentStack.last?.room.key, "locker/item/a")
        XCTAssertEqual(store.sheet?.instance, 3)

        store.lifecycle(foreground: false)
        XCTAssertEqual(store.currentStack.map(\.room.key), ["", ""])
    }

    func testContactSnapshotMapsEveryFollowedFieldAndChildRow() throws {
        let contact = CNMutableContact()
        contact.givenName = "Ada"
        contact.familyName = "Lovelace"
        contact.organizationName = "Analytical Engines"
        contact.jobTitle = "Mathematician"
        contact.nickname = "Augusta"
        contact.phoneNumbers = [
            CNLabeledValue(label: CNLabelPhoneNumberMain, value: CNPhoneNumber(stringValue: "+1 (555) 010-1000")),
        ]
        contact.emailAddresses = [
            CNLabeledValue(label: CNLabelHome, value: "ada@example.test" as NSString),
        ]
        contact.birthday = DateComponents(month: 12, day: 10)

        let record = try XCTUnwrap(RoomStore.contactRecord(contact))
        let fields = try XCTUnwrap(record["fields"] as? [String: Any])
        XCTAssertEqual(record["external_id"] as? String, contact.identifier)
        XCTAssertEqual(fields["title"] as? String, "Ada Lovelace")
        XCTAssertEqual(fields["org"] as? String, "Analytical Engines")
        XCTAssertEqual(fields["role"] as? String, "Mathematician")
        XCTAssertEqual(fields["nickname"] as? String, "Augusta")
        let points = try XCTUnwrap(fields["points"] as? [[String: Any]])
        XCTAssertEqual(points.count, 2)
        XCTAssertEqual(points[0]["kind"] as? String, "phone")
        XCTAssertEqual(points[1]["kind"] as? String, "email")
        let dates = try XCTUnwrap(fields["dates"] as? [[String: Any]])
        XCTAssertEqual(dates.count, 1)
        XCTAssertEqual(dates[0]["kind"] as? String, "birthday")
        XCTAssertEqual(dates[0]["date"] as? String, "--12-10")
    }

    func testContactOrganizationTypeMapsOrganizationForm() {
        XCTAssertEqual(RoomStore.contactForm(.organization), "org")
        XCTAssertEqual(RoomStore.contactForm(.person), "person")
    }

    func testContactSnapshotSendsNullForClearedOptionalScalars() throws {
        let contact = CNMutableContact()
        contact.givenName = "Ada"
        contact.nickname = "Augusta"
        contact.organizationName = "Analytical Engines"
        contact.jobTitle = "Mathematician"
        let populatedRecord = try XCTUnwrap(RoomStore.contactRecord(contact))
        let populated = try XCTUnwrap(populatedRecord["fields"] as? [String: Any])
        XCTAssertEqual(populated["nickname"] as? String, "Augusta")
        XCTAssertEqual(populated["org"] as? String, "Analytical Engines")
        XCTAssertEqual(populated["role"] as? String, "Mathematician")
        contact.nickname = ""
        contact.organizationName = ""
        contact.jobTitle = ""
        let record = try XCTUnwrap(RoomStore.contactRecord(contact))
        let fields = try XCTUnwrap(record["fields"] as? [String: Any])
        XCTAssertEqual(fields["form"] as? String, "person")
        XCTAssertEqual(fields["sort_name"] as? String, "Ada")
        for key in ["family", "phonetic", "nickname", "org", "role"] {
            XCTAssertTrue(fields[key] is NSNull, "cleared contact field \(key) must be explicit null")
        }
    }

    func testContactWithNothingToCallItIsStillSentAndSaysItHasNoPhoto() throws {
        let record = RoomStore.contactRecord(CNMutableContact())
        let fields = try XCTUnwrap(record["fields"] as? [String: Any])
        XCTAssertEqual(fields["title"] as? String, "")
        XCTAssertTrue(fields["avatar"] is NSNull)
    }

    func testHealthWatchAsksNothingOnInstallAndOncePerBurst() {
        var gate = HealthWatchGate(installing: ["steps", "heart"])
        XCTAssertEqual(["steps", "heart"].filter { gate.heard($0, failed: false) }.count, 0)
        XCTAssertEqual((0..<24).filter { _ in gate.heard("steps", failed: false) }.count, 1)
        gate.readStarted()
        XCTAssertEqual((0..<24).filter { _ in gate.heard("heart", failed: false) }.count, 1)
    }

    func testCalendarOccurrenceIdentityUsesOriginalOccurrenceDate() throws {
        let formatter = ISO8601DateFormatter()
        let monday = try XCTUnwrap(formatter.date(from: "2026-11-02T09:00:00Z"))
        let thursday = try XCTUnwrap(formatter.date(from: "2026-11-05T09:00:00Z"))
        let mondayID = RoomStore.calendarOccurrenceID(itemID: "series-1", occurrenceDate: monday)
        let thursdayID = RoomStore.calendarOccurrenceID(itemID: "series-1", occurrenceDate: thursday)
        XCTAssertEqual(mondayID, "series-1#\(Int64(monday.timeIntervalSince1970 * 1000))")
        XCTAssertNotEqual(mondayID, thursdayID)
        // A detached event can change its actual start while its original occurrence key stays put.
        XCTAssertEqual(
            RoomStore.calendarOccurrenceID(itemID: "series-1", occurrenceDate: monday),
            mondayID
        )
    }

    func testCalendarExpandedOccurrencesAreOneOffsInAnIncompleteWindow() throws {
        let formatter = ISO8601DateFormatter()
        let dates = try [
            XCTUnwrap(formatter.date(from: "2026-11-02T09:00:00Z")),
            XCTUnwrap(formatter.date(from: "2026-11-05T09:00:00Z")),
        ]
        let records: [[String: Any]] = dates.map { date in
            [
                "external_id": RoomStore.calendarOccurrenceID(itemID: "series-1", occurrenceDate: date),
                "fields": ["title": "Standup", "rule": NSNull(), "overrides": NSNull()] as [String: Any],
            ]
        }
        let encoded = RoomStore.encodeSnapshots([[
            "origin": ["ref": "calendar:work", "label": "Work"],
            "records": records,
            "complete": false,
        ]])
        XCTAssertEqual(encoded.grant, .granted)
        let payload = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(encoded.inputJSON.utf8)) as? [String: Any])
        let snapshots = try XCTUnwrap(payload["snapshots"] as? [[String: Any]])
        XCTAssertEqual(snapshots[0]["complete"] as? Bool, false)
        let rows = try XCTUnwrap(snapshots[0]["records"] as? [[String: Any]])
        XCTAssertEqual(rows.count, 2)
        XCTAssertNotEqual(rows[0]["external_id"] as? String, rows[1]["external_id"] as? String)
        for row in rows {
            let fields = try XCTUnwrap(row["fields"] as? [String: Any])
            XCTAssertTrue(fields["rule"] is NSNull)
        }
    }

    func testReminderRecurrencePreservesWeekdaysAndUntil() throws {
        let endDate = try XCTUnwrap(ISO8601DateFormatter().date(from: "2026-12-31T23:59:59Z"))
        let weekdays = [
            EKRecurrenceDayOfWeek(.tuesday),
            EKRecurrenceDayOfWeek(.thursday),
        ]
        let recurrence = EKRecurrenceRule(
            recurrenceWith: .weekly,
            interval: 1,
            daysOfTheWeek: weekdays,
            daysOfTheMonth: nil,
            monthsOfTheYear: nil,
            weeksOfTheYear: nil,
            daysOfTheYear: nil,
            setPositions: nil,
            end: EKRecurrenceEnd(end: endDate)
        )
        XCTAssertEqual(
            RoomStore.recurrenceRule(recurrence),
            "FREQ=WEEKLY;BYDAY=TU,TH;UNTIL=20261231T235959Z"
        )
    }

    func testCalendarAndRemindersSnapshotsUseCoreBatchAndSingleContracts() throws {
        let event = ["external_id": "event-1", "fields": [
            "title": "Planning", "starts": "2026-11-27T10:00:00Z", "timing": "zoned",
            "busy": 1, "overrides": [], "reminders": [10], "attendees": [["name": "Ada", "email": "ada@example.test", "state": "accepted"]],
        ] as [String: Any]] as [String: Any]
        let calendar = RoomStore.encodeSnapshots([[
            "origin": ["ref": "calendar:work", "label": "Work", "color": "0.1,0.2,0.3,1"],
            "records": [event], "complete": true,
        ]])
        XCTAssertEqual(calendar.grant, .granted)
        let calendarJSON = try XCTUnwrap(calendar.inputJSON.data(using: .utf8))
        let batch = try XCTUnwrap(JSONSerialization.jsonObject(with: calendarJSON) as? [String: Any])
        let snapshots = try XCTUnwrap(batch["snapshots"] as? [[String: Any]])
        XCTAssertEqual(snapshots.count, 1)
        XCTAssertEqual((snapshots[0]["origin"] as? [String: Any])?["ref"] as? String, "calendar:work")
        XCTAssertEqual(((snapshots[0]["records"] as? [[String: Any]])?.first?["external_id"] as? String), "event-1")

        let reminder = RoomStore.encodeSnapshot(
            origin: ["ref": "list:home", "label": "Reminders"],
            records: [["external_id": "task-1", "fields": ["title": "Call", "status": "open", "due": NSNull(), "reminders": [10]]]],
            complete: true
        )
        XCTAssertEqual(reminder.grant, .granted)
        let reminderJSON = try XCTUnwrap(reminder.inputJSON.data(using: .utf8))
        let snapshot = try XCTUnwrap(JSONSerialization.jsonObject(with: reminderJSON) as? [String: Any])
        XCTAssertNil(snapshot["snapshots"])
        XCTAssertEqual((snapshot["origin"] as? [String: Any])?["ref"] as? String, "list:home")
        XCTAssertEqual((snapshot["records"] as? [[String: Any]])?.count, 1)
    }

    func testReminderListGrowthKeepsTheFirstOriginAndIdentifiersStable() throws {
        let first = [
            "origin": ["ref": "list:home-list", "label": "Home"],
            "records": [["external_id": "task-1", "fields": ["title": "Call", "status": "open"]]],
            "complete": true,
        ] as [String: Any]
        let second = [
            "origin": ["ref": "list:work-list", "label": "Work"],
            "records": [["external_id": "task-2", "fields": ["title": "Plan", "status": "open"]]],
            "complete": true,
        ] as [String: Any]
        let before = RoomStore.encodeSnapshots([first])
        let after = RoomStore.encodeSnapshots([first, second])
        let beforePayload = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(before.inputJSON.utf8)) as? [String: Any])
        let afterPayload = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(after.inputJSON.utf8)) as? [String: Any])
        let beforeSnapshots = try XCTUnwrap(beforePayload["snapshots"] as? [[String: Any]])
        let afterSnapshots = try XCTUnwrap(afterPayload["snapshots"] as? [[String: Any]])
        XCTAssertEqual(afterSnapshots.count, 2)
        XCTAssertEqual(
            (beforeSnapshots[0]["origin"] as? [String: Any])?["ref"] as? String,
            (afterSnapshots[0]["origin"] as? [String: Any])?["ref"] as? String
        )
        XCTAssertEqual(
            ((beforeSnapshots[0]["records"] as? [[String: Any]])?.first?["external_id"] as? String),
            ((afterSnapshots[0]["records"] as? [[String: Any]])?.first?["external_id"] as? String)
        )
    }

    func testHealthCursorInputPreservesDeltaDeletesAndIncompleteGrants() throws {
        let json = try XCTUnwrap(RoomStore.healthInputJSON(
            workouts: [
                "origin": ["ref": "healthkit", "label": "Health", "cursor": "opaque-anchor"],
                "records": [["external_id": "workout-1", "fields": ["kind": "walking", "starts": "2026-11-27T10:00:00Z"]]],
                "complete": false,
                "gone": ["deleted-workout"],
            ],
            readings: [
                "origin": ["ref": "healthkit-readings", "label": "Health"],
                "records": [["external_id": "weight-sample-1", "fields": ["metric": "weight_kg", "at": "2026-11-27T10:00:00Z", "value": 70.5]]],
                "complete": false,
            ],
            totals: [
                "origin": ["system": "health", "ref": "healthkit"],
                "days": [["day": "2026-11-27", "metric": "steps", "value": 20]],
            ]
        ))
        let payload = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any])
        let workouts = try XCTUnwrap(payload["workouts"] as? [String: Any])
        XCTAssertEqual(workouts["complete"] as? Bool, false)
        XCTAssertEqual(workouts["gone"] as? [String], ["deleted-workout"])
        XCTAssertEqual((workouts["origin"] as? [String: Any])?["cursor"] as? String, "opaque-anchor")
        let readings = try XCTUnwrap(payload["readings"] as? [String: Any])
        XCTAssertEqual(readings["complete"] as? Bool, false)
        XCTAssertEqual((readings["records"] as? [[String: Any]])?.count, 1)
        XCTAssertEqual(((readings["records"] as? [[String: Any]])?.first?["fields"] as? [String: Any])?["metric"] as? String, "weight_kg")
        let totals = try XCTUnwrap(payload["totals"] as? [String: Any])
        XCTAssertEqual((totals["days"] as? [[String: Any]])?.first?["metric"] as? String, "steps")
    }

    func testModelTransferRejectsWrongHashAndTruncationWithoutReplacingVerifiedFile() throws {
        ChatModelStore.prepareDirectory()
        let final = ChatModelStore.directory.appendingPathComponent("fixture-\(UUID().uuidString).bin")
        let staging = ChatModelStore.directory.appendingPathComponent("fixture-\(UUID().uuidString).part")
        defer { try? FileManager.default.removeItem(at: final); try? FileManager.default.removeItem(at: staging) }
        let old = Data("previous verified model".utf8)
        try old.write(to: final)
        let truncated = Data("short".utf8)
        try truncated.write(to: staging)
        let wrongHash = ChatAsset(
            vision: false, url: "https://models.example/model.bin", fileName: final.lastPathComponent,
            sha256: String(repeating: "0", count: 64), bytes: 100, directory: ChatModelStore.directory.path
        )
        XCTAssertFalse(ChatModelDownloader.verified(staging, asset: wrongHash))
        XCTAssertFalse(ChatModelDownloader.keep(staging, as: wrongHash))
        XCTAssertEqual(try Data(contentsOf: final), old)

        let correctDigest = try XCTUnwrap(ChatModelDownloader.sha256(of: final))
        let wrongLength = ChatAsset(
            vision: false, url: "https://models.example/model.bin", fileName: final.lastPathComponent,
            sha256: correctDigest, bytes: UInt64(old.count + 1), directory: ChatModelStore.directory.path
        )
        try truncated.write(to: staging)
        XCTAssertFalse(ChatModelDownloader.verified(staging, asset: wrongLength))
        XCTAssertFalse(ChatModelDownloader.keep(staging, as: wrongLength))
        XCTAssertEqual(try Data(contentsOf: final), old)
    }

    func testCancelledWorkerDoesNotHashAnInstalledModel() async throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        try Data("installed model".utf8).write(to: file)
        let worker = BlockingIO("test-digest")
        XCTAssertNotNil(ChatModelDownloader.sha256(of: file))
        let task = Task { @MainActor in
            await worker.run { ChatModelDownloader.sha256(of: file) }
        }
        task.cancel()
        let digest = await task.value
        XCTAssertNil(digest)
    }

    func testModelWaitRejectsCancellationBeforeStartingTransfer() async {
        let asset = ChatAsset(
            vision: false, url: "https://models.example/model.bin", fileName: "cancel-fixture.bin",
            sha256: String(repeating: "0", count: 64), bytes: 12, directory: ChatModelStore.directory.path
        )
        let task = Task { @MainActor in
            await Task.yield()
            return await ChatModelDownloader.shared.startAndWait(asset)
        }
        task.cancel()
        let result = await task.value
        XCTAssertEqual(result, .cancelled)
    }

    func testModelWaitCancelsUnderlyingTransferWhenLastWaiterLeaves() async throws {
        let asset = ChatAsset(
            vision: false, url: "https://models.example/model.bin", fileName: "cancel-transfer-fixture.bin",
            sha256: String(repeating: "0", count: 64), bytes: 12, directory: ChatModelStore.directory.path
        )
        let started = expectation(description: "transfer start callback ran")
        let cancelled = expectation(description: "last waiter cancelled the transfer")
        let task = Task { @MainActor in
            await ChatModelDownloader.shared.waitForTransfer(
                asset,
                startTransfer: { started.fulfill() },
                cancelTransfer: { cancelled.fulfill() }
            )
        }
        await fulfillment(of: [started], timeout: 2)
        task.cancel()
        let result = await task.value
        await fulfillment(of: [cancelled], timeout: 2)
        XCTAssertEqual(result, .cancelled)
    }

    func testModelTransferCancellationRechecksAfterANewWaiterSubscribes() async throws {
        let asset = ChatAsset(
            vision: false, url: "https://models.example/model.bin", fileName: "subscriber-race-fixture.bin",
            sha256: String(repeating: "1", count: 64), bytes: 12, directory: ChatModelStore.directory.path
        )
        let session = URLSession(configuration: .ephemeral)
        defer { session.invalidateAndCancel() }
        let transfer = session.downloadTask(with: try XCTUnwrap(URL(string: asset.url)))
        let trackedAsset = ChatModelDownloader.shared.trackTransfer(asset, task: transfer)
        let expectedTransferID = try XCTUnwrap(trackedAsset.transferID)
        defer { ChatModelDownloader.shared.forgetTransfer(trackedAsset) }

        var delayedCancellation: (() -> Void)?
        var cancelCount = 0
        let firstStarted = expectation(description: "first waiter subscribed")
        let first = Task { @MainActor in
            await ChatModelDownloader.shared.waitForTransfer(
                asset,
                startTransfer: { firstStarted.fulfill() },
                cancelTransfer: {
                    delayedCancellation = {
                        _ = ChatModelDownloader.shared.cancelTransferIfUnclaimed(
                            key: asset.key,
                            expectedTransferID: expectedTransferID,
                            tasks: [transfer],
                            cancel: { _ in cancelCount += 1 }
                        )
                    }
                }
            )
        }
        await fulfillment(of: [firstStarted], timeout: 2)
        first.cancel()
        let firstResult = await first.value
        XCTAssertEqual(firstResult, .cancelled)

        let secondStarted = expectation(description: "replacement waiter subscribed")
        let second = Task { @MainActor in
            await ChatModelDownloader.shared.waitForTransfer(
                asset,
                startTransfer: { secondStarted.fulfill() },
                cancelTransfer: {}
            )
        }
        await fulfillment(of: [secondStarted], timeout: 2)
        let cancelPendingTransfer = try XCTUnwrap(delayedCancellation)
        cancelPendingTransfer()
        XCTAssertEqual(cancelCount, 0, "old waiter cleanup cannot cancel a transfer adopted by a new waiter")
        second.cancel()
        let secondResult = await second.value
        XCTAssertEqual(secondResult, .cancelled)
    }

    func testLateCompletionFromPreviousTransferCannotResolveReplacementWaiter() async throws {
        let asset = ChatAsset(
            vision: false, url: "https://models.example/model.bin", fileName: "replacement-transfer-fixture.bin",
            sha256: String(repeating: "2", count: 64), bytes: 12, directory: ChatModelStore.directory.path
        )
        let session = URLSession(configuration: .ephemeral)
        defer { session.invalidateAndCancel() }
        let url = try XCTUnwrap(URL(string: asset.url))
        let oldTask = session.downloadTask(with: url)
        let oldAsset = ChatModelDownloader.shared.trackTransfer(asset, task: oldTask)
        defer { ChatModelDownloader.shared.forgetTransfer(oldAsset) }

        let replacementTask = session.downloadTask(with: url)
        let replacementAsset = ChatModelDownloader.shared.trackTransfer(asset, task: replacementTask)
        defer { ChatModelDownloader.shared.forgetTransfer(replacementAsset) }

        let started = expectation(description: "replacement waiter subscribes")
        let waiter = Task { @MainActor in
            await ChatModelDownloader.shared.waitForTransfer(
                asset,
                startTransfer: { started.fulfill() },
                cancelTransfer: {}
            )
        }
        await fulfillment(of: [started], timeout: 2)

        ChatModelDownloader.shared.finish(oldAsset, kept: true)
        ChatModelDownloader.shared.finish(replacementAsset, kept: false)
        let result = await waiter.value
        XCTAssertEqual(result, .failed, "the previous generation must not resolve the replacement transfer's waiter")
    }

    func testModelRedirectAllowsBoundedHTTPSCDNAndRejectsDowngradeOrCredentials() throws {
        let source = try XCTUnwrap(URL(string: "https://models.example/model.bin"))
        let cdn = try XCTUnwrap(URL(string: "https://cdn.example/model.bin?signature=abc"))
        let insecure = try XCTUnwrap(URL(string: "http://cdn.example/model.bin"))
        let credentialed = try XCTUnwrap(URL(string: "https://member@cdn.example/model.bin"))
        XCTAssertTrue(ChatModelDownloader.redirectAllowed(source: source, destination: cdn, redirectCount: 1))
        XCTAssertTrue(ChatModelDownloader.redirectAllowed(source: source, destination: cdn, redirectCount: 5))
        XCTAssertFalse(ChatModelDownloader.redirectAllowed(source: source, destination: cdn, redirectCount: 6))
        XCTAssertFalse(ChatModelDownloader.redirectAllowed(source: source, destination: insecure, redirectCount: 1))
        XCTAssertFalse(ChatModelDownloader.redirectAllowed(source: source, destination: credentialed, redirectCount: 1))
    }

    func testModelTransferRejectsUnsafeURLAndPathBeforeWaiting() async {
        let unsafeURL = ChatAsset(
            vision: false, url: "http://models.example/model.bin", fileName: "model.bin",
            sha256: String(repeating: "0", count: 64), bytes: 12, directory: ChatModelStore.directory.path
        )
        let unsafePath = ChatAsset(
            vision: false, url: "https://models.example/model.bin", fileName: "../model.bin",
            sha256: String(repeating: "0", count: 64), bytes: 12, directory: ChatModelStore.directory.path
        )
        let badURL = await ChatModelDownloader.shared.startAndWait(unsafeURL)
        let badPath = await ChatModelDownloader.shared.startAndWait(unsafePath)
        XCTAssertEqual(badURL, .failed)
        XCTAssertEqual(badPath, .failed)
    }

    func testShareInShowsOnlyTheBatchNoticeWhenKeptItemsRemain() async throws {
        let inbox = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: inbox) }
        try ShareInboxWriter(inboxDirectory: inbox).writeText("One")
        let sentence = "Contacts added\nMissing calendar"
        let store = RoomStore(core: RoomEffectTestCore(shareNotice: sentence))
        let items = await store.drainShareInbox(inboxURL: inbox)
        XCTAssertEqual(items.first?.detail, "Already reported")
        XCTAssertEqual(store.notice?.sentence, sentence)
        let retry = await store.drainShareInbox(inboxURL: inbox)
        XCTAssertEqual(retry, items)
        XCTAssertNil(store.notice)
    }

    func testRoomEffectDispatcherSendsOneTypedAnswerPerEffectID() async throws {
        let core = RoomEffectTestCore()
        var performed: [UInt64] = []
        let store = RoomStore(core: core) { effect in
            performed.append(effect.effectID)
            switch effect.kind {
            case .storeRead?:
                return .grant(.with { $0.grant = .granted })
            case .ownerCheck?:
                return .owner(.with { $0.passed = true })
            case .pickFile?:
                return .picked(.with { $0.items = [.with { $0.path = "/picked/file"; $0.name = "file" }] })
            case .pickPhoto?:
                return .picked(.with { $0.items = [.with { $0.path = "/picked/photo"; $0.name = "photo" }] })
            case .scanDocument?:
                return .picked(.with { $0.items = [.with { $0.path = "/picked/scan"; $0.name = "scan.pdf" }] })
            case .permissionStatus?:
                return .grant(.with { $0.grant = .granted })
            case .currentLocation(let location)?:
                if location.askPermission { return .grant(.with { $0.grant = .granted }) }
                return .position(.with { $0.accuracyM = 750 })
            default:
                return .done(.init())
            }
        }
        let effects = roomEffects()
        var answers = core.answers.makeAsyncIterator()
        for (index, effect) in effects.enumerated() {
            store.answerEffects([effect, effect], instance: 77)
            let next = await answers.next()
            let answer = try XCTUnwrap(next)
            XCTAssertEqual(answer.effectID, UInt64(index + 1))
            switch index {
            case 0, 13, 14:
                guard case .grant(let grant)? = answer.outcome else { return XCTFail("Expected a grant") }
                XCTAssertEqual(grant.grant, .granted)
            case 15:
                guard case .position(let position)? = answer.outcome else { return XCTFail("Expected a position") }
                XCTAssertEqual(position.accuracyM, 750)
            case 4:
                guard case .owner(let owner)? = answer.outcome else { return XCTFail("Expected owner check") }
                XCTAssertTrue(owner.passed)
            case 7, 8, 9:
                guard case .picked(let picked)? = answer.outcome else { return XCTFail("Expected picked files") }
                XCTAssertEqual(picked.items.count, 1)
                let expectedPath = ["/picked/file", "/picked/photo", "/picked/scan"][index - 7]
                XCTAssertEqual(picked.items[0].path, expectedPath)
            default:
                guard case .done? = answer.outcome else { return XCTFail("Expected completion") }
            }
        }
        XCTAssertEqual(performed, effects.map(\.effectID))
    }

    func testRoomEffectCancellationIsForwardedAsCancelledFailure() async throws {
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core) { _ in
            var failed = Centraid_Core_V1_ShellFailed()
            failed.grant = .cancelled
            failed.reason = EffectReason.cancelled
            failed.cancelled = true
            return .failed(failed)
        }
        var effect = Centraid_Core_V1_ShellEffect()
        effect.effectID = 99
        effect.kind = .pickFile(.init())
        var answers = core.answers.makeAsyncIterator()
        store.answerEffects([effect, effect], instance: 4)
        let next = await answers.next()
        let answer = try XCTUnwrap(next)
        XCTAssertEqual(answer.effectID, 99)
        guard case .failed(let failure)? = answer.outcome else { return XCTFail("Expected cancellation") }
        XCTAssertTrue(failure.cancelled)
        XCTAssertEqual(failure.grant, .cancelled)
        XCTAssertEqual(failure.reason, EffectReason.cancelled)
    }

    func testNativePickerCallbackMapsEmptySelectionToCancelled() {
        switch FilePerformer.pickerResult([]) {
        case .success: XCTFail("An empty picker selection is cancellation")
        case .failure(let failure): XCTAssertEqual(failure.effectReason, EffectReason.cancelled)
        }
    }

    func testNestedFilePresenterChangesCoalesceToOneFilesTrigger() async throws {
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core)
        XCTAssertTrue(store.scheduleFilesTrigger())
        XCTAssertFalse(store.scheduleFilesTrigger())
        var requests = core.requests.makeAsyncIterator()
        let next = await requests.next()
        let request = try XCTUnwrap(next)
        guard case .follow(let follow)? = request.kind else { return XCTFail("Expected a follow trigger") }
        XCTAssertEqual(follow.verb, .trigger)
        XCTAssertEqual(follow.system, "files")
        let triggerCount = await core.followTriggerCount()
        XCTAssertEqual(triggerCount, 1)
    }

    func testPickedFileIsStagedBeforeNativeShellPickedContainsHandle() async throws {
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core)
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("room-picks", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let url = directory.appendingPathComponent("room-picked-\(UUID().uuidString).txt")
        let bytes = Data("staged picker bytes".utf8)
        try bytes.write(to: url)
        let item = Centraid_Core_V1_ShellPickedItem.with {
            $0.path = url.path
            $0.name = url.lastPathComponent
            $0.mediaType = "text/plain"
            $0.size = UInt64(bytes.count)
        }
        let stagedResult = await store.stagePickedItems([item])
        let staged = try XCTUnwrap(stagedResult)
        XCTAssertEqual(staged.count, 1)
        XCTAssertTrue(staged[0].hasStageHandle)
        XCTAssertEqual(staged[0].stageHandle.byteSize, UInt64(bytes.count))
        XCTAssertEqual(staged[0].stageHandle.contentHash.count, 64)
        XCTAssertFalse(FileManager.default.fileExists(atPath: url.path))
        let count = await core.stageRequestCount()
        XCTAssertEqual(count, 3)
        let verbs = await core.stageRequestVerbs()
        XCTAssertEqual(verbs, ["begin", "chunk", "end"])
    }

    func testPickedFileCleanupOnlyTouchesShellOwnedTemporaryCopies() throws {
        let testRoot = FileManager.default.temporaryDirectory.appendingPathComponent("room-cleanup-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: testRoot, withIntermediateDirectories: true)
        let manager = RoomTestFileManager(root: testRoot)
        let ownedDirectory = testRoot.appendingPathComponent("room-scans", isDirectory: true)
        let otherDirectory = testRoot.appendingPathComponent("member-files", isDirectory: true)
        try FileManager.default.createDirectory(at: ownedDirectory, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: otherDirectory, withIntermediateDirectories: true)
        let owned = ownedDirectory.appendingPathComponent("scan.jpg")
        let other = otherDirectory.appendingPathComponent("document.pdf")
        try Data([1]).write(to: owned)
        try Data([2]).write(to: other)
        defer { try? FileManager.default.removeItem(at: testRoot) }

        XCTAssertTrue(RoomStore.isTemporaryPickedFile(owned, fileManager: manager))
        XCTAssertFalse(RoomStore.isTemporaryPickedFile(other, fileManager: manager))
        RoomStore.cleanupTemporaryPickedFiles(fileManager: manager)

        XCTAssertFalse(FileManager.default.fileExists(atPath: owned.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: other.path))
    }

    func testPickerTemporaryCopiesAreRemovedWhenStagingFailsPartway() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("room-picks", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let urls = ["first", "second"].map { directory.appendingPathComponent("\($0)-\(UUID().uuidString).txt") }
        for url in urls { try Data("picker bytes".utf8).write(to: url) }
        let items = urls.map { url in
            Centraid_Core_V1_ShellPickedItem.with {
                $0.path = url.path
                $0.name = url.lastPathComponent
                $0.mediaType = "text/plain"
            }
        }
        let store = RoomStore(core: RoomEffectTestCore(failStageRequestAt: 4))

        let staged = await store.stagePickedItems(items)
        XCTAssertNil(staged)
        for url in urls { XCTAssertFalse(FileManager.default.fileExists(atPath: url.path)) }
    }

    func testLaunchRemovesAbandonedSharesAndPreviewsButKeepsTheOriginalAndInbox() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let manager = RoomTestFileManager(root: root)
        try manager.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? manager.removeItem(at: root) }
        let original = root.appendingPathComponent("original")
        let bytes = Data("original bytes".utf8)
        try bytes.write(to: original)
        let share = FilePerformer.shareDirectory(fileManager: manager)
        let preview = FilePerformer.previewDirectory(fileManager: manager)
        for directory in [share, preview] {
            _ = try DocumentPreview.link(original.path, as: "Photo.jpg", mediaType: "image/jpeg", in: directory)
        }
        let protected = [ShareInboxWriter.inboxFolderName, "Share-neighbor", "Previews"].map {
            root.appendingPathComponent($0, isDirectory: true)
        }
        for directory in protected {
            try manager.createDirectory(at: directory, withIntermediateDirectories: true)
            try bytes.write(to: directory.appendingPathComponent("pending"))
        }

        FilePerformer.removeAbandonedCopies(fileManager: manager)
        FilePerformer.removeAbandonedCopies(fileManager: manager)

        XCTAssertFalse(manager.fileExists(atPath: share.path))
        XCTAssertFalse(manager.fileExists(atPath: preview.path))
        XCTAssertEqual(try Data(contentsOf: original), bytes)
        for directory in protected {
            XCTAssertEqual(try Data(contentsOf: directory.appendingPathComponent("pending")), bytes)
        }
    }

    func testLaunchRemovesOnlyPhotoLibraryExportFilesWithTheGeneratedName() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let manager = RoomTestFileManager(root: root)
        try manager.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? manager.removeItem(at: root) }
        let export = root.appendingPathComponent("library-\(UUID().uuidString).bin")
        let directory = root.appendingPathComponent("library-\(UUID().uuidString).bin", isDirectory: true)
        let other = ["library-notes.bin", "library-\(UUID().uuidString).jpg", "library-copy-\(UUID().uuidString).bin"]
        try manager.createDirectory(at: directory, withIntermediateDirectories: true)
        try Data([1]).write(to: export)
        for name in other { try Data([2]).write(to: root.appendingPathComponent(name)) }

        FilePerformer.removeAbandonedCopies(fileManager: manager)

        XCTAssertFalse(manager.fileExists(atPath: export.path))
        XCTAssertTrue(manager.fileExists(atPath: directory.path))
        for name in other { XCTAssertEqual(try Data(contentsOf: root.appendingPathComponent(name)), Data([2])) }
    }

    func testAnAbandonedExportIsRemovedAndNothingElse() throws {
        let manager = FileManager.default
        let export = try FilePerformer.temporaryExportURL(name: "a.txt")
        try Data("a".utf8).write(to: export)
        let other = manager.temporaryDirectory.appendingPathComponent("other-\(UUID().uuidString)")
        try Data("b".utf8).write(to: other)
        defer { try? manager.removeItem(at: other) }
        FilePerformer.removeAbandonedCopies()
        XCTAssertFalse(manager.fileExists(atPath: export.deletingLastPathComponent().path))
        XCTAssertTrue(manager.fileExists(atPath: other.path))
    }

    func testAFileToReadIsCopiedOnceUnderFullProtectionAndNotLeftBehind() throws {
        let manager = FileManager.default
        let source = manager.temporaryDirectory.appendingPathComponent("made-up-\(UUID().uuidString).csv")
        try Data("name,url\n".utf8).write(to: source)
        defer { try? manager.removeItem(at: source) }

        let picked = try FilePerformer.copyForReading(source)

        let copy = URL(fileURLWithPath: picked.path)
        XCTAssertEqual(try Data(contentsOf: copy), Data("name,url\n".utf8))
        XCTAssertEqual(picked.name, source.lastPathComponent)
        XCTAssertFalse(picked.hasStageHandle)
        XCTAssertFalse(copy.lastPathComponent.contains("made-up"))
        FilePerformer.removeAbandonedCopies()
        XCTAssertFalse(manager.fileExists(atPath: picked.path))
        XCTAssertTrue(manager.fileExists(atPath: source.path))
    }

    func testTemporaryExportNamesAreSanitizedAndIsolated() throws {
        let first = try FilePerformer.temporaryExportURL(name: "../../private.txt")
        let second = try FilePerformer.temporaryExportURL(name: "../../private.txt")
        defer {
            FilePerformer.removeTemporaryExport(at: first)
            FilePerformer.removeTemporaryExport(at: second)
        }
        XCTAssertEqual(first.lastPathComponent, "private.txt")
        XCTAssertNotEqual(first.deletingLastPathComponent(), second.deletingLastPathComponent())
        XCTAssertEqual(first.deletingLastPathComponent().deletingLastPathComponent(), FileManager.default.temporaryDirectory)
    }

    func testFolderKeyTracksTheDirectoryAndNeverItsNameOrContents() throws {
        let files = FileManager.default
        let base = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? files.removeItem(at: base) }
        let root = base.appendingPathComponent("First/Receipts", isDirectory: true)
        let sibling = base.appendingPathComponent("Second/Receipts", isDirectory: true)
        for url in [root, sibling] { try files.createDirectory(at: url, withIntermediateDirectories: true) }
        let key = try XCTUnwrap(FileGrantStore.rootKey(root))
        XCTAssertNotEqual(key, try XCTUnwrap(FileGrantStore.rootKey(sibling)))
        XCTAssertFalse(key.contains("Receipts"))
        let file = root.appendingPathComponent("invoice.txt")
        try Data("one".utf8).write(to: file)
        XCTAssertNil(FileGrantStore.rootKey(file))
        XCTAssertEqual(key, FileGrantStore.rootKey(root))
        let moved = base.appendingPathComponent("Moved", isDirectory: true)
        try files.moveItem(at: root, to: moved)
        XCTAssertEqual(key, FileGrantStore.rootKey(moved))
        try files.createDirectory(at: root, withIntermediateDirectories: false)
        XCTAssertNotEqual(key, try XCTUnwrap(FileGrantStore.rootKey(root)))
    }

    func testRepickingFolderRotatesItsCredentialAndLinksOnlyTheInitialSnapshot() async throws {
        let files = FileManager.default
        let root = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try files.createDirectory(at: root, withIntermediateDirectories: false)
        defer { try? files.removeItem(at: root) }
        let prior = try FileGrantStore.make(url: root)
        let index = [try XCTUnwrap(FileGrantStore.rootKey(root)): prior.ref]
        var active = FileGrantStore.Selection(active: [prior.ref])
        let alreadyConnected = try await active.pick(root) { index[$0] }
        XCTAssertNil(alreadyConnected)
        var selection = FileGrantStore.Selection(active: [])
        let picked = try await selection.pick(root) { index[$0] }
        let grant = try XCTUnwrap(picked)
        let repeated = try await selection.pick(root) { index[$0] }
        XCTAssertNil(repeated)
        XCTAssertNotEqual(grant.ref, prior.ref)
        XCTAssertEqual(grant.pickedOrigin(cursor: "")["previous_ref"], prior.ref)
        let persisted = try XCTUnwrap(FileGrantStore.encode(grant))
        let decoded = try XCTUnwrap(FileGrantStore.decode(ref: grant.ref, value: persisted))
        XCTAssertNil(decoded.pickedOrigin(cursor: "")["previous_ref"])
        XCTAssertEqual(decoded.ref, grant.ref)
        var otherVault = FileGrantStore.Selection(active: [])
        let first = try await otherVault.pick(root) { _ in nil }
        XCTAssertNil(try XCTUnwrap(first).previousRef)
    }

    func testPickedFolderRequestsAnotherPageOnlyWithProgress() throws {
        let grant = FileGrantStore.Grant(ref: "new", label: "Receipts", bookmark: Data(), previousRef: "retired")
        let cursor = try XCTUnwrap(FileFollowCursor(afterExternalID: "file-064", fingerprint: "walk").encoded)
        let records = (1...FileFollowPaging.recordLimit).map { ["id": "\($0)"] }
        func snapshot(_ token: String, more: Bool, complete: Bool = false) -> [String: Any] {
            RoomStore.FileImportPage(records: records, cursor: token, hasMore: more, complete: complete,
                                     walkComplete: true).pickedSnapshot(for: grant)
        }
        let page = snapshot(cursor, more: true)
        XCTAssertEqual(page["has_more"] as? Bool, true)
        XCTAssertEqual((page["origin"] as? [String: String])?["cursor"], cursor)
        XCTAssertEqual((page["origin"] as? [String: String])?["previous_ref"], "retired")
        XCTAssertNil(snapshot(cursor, more: false, complete: true)["has_more"])
        XCTAssertNil(snapshot(cursor, more: false)["has_more"])
        XCTAssertNil(snapshot("", more: true)["has_more"])
        XCTAssertNil(snapshot("iosfiles1:?", more: true)["has_more"])
        XCTAssertNil(snapshot(try XCTUnwrap(FileFollowCursor().encoded), more: true)["has_more"])
    }

    func testStaleFolderBookmarkRefreshKeepsGrantIdentity() throws {
        let grant = FileGrantStore.Grant(ref: "folder:stable", label: "Receipts", bookmark: Data([1]))
        let url = URL(fileURLWithPath: "/tmp/receipts")
        let refreshed = try FileGrantStore.refreshedGrant(grant, url: url, stale: true) { _ in Data([2, 3]) }
        XCTAssertEqual(refreshed.ref, grant.ref)
        XCTAssertEqual(refreshed.label, grant.label)
        XCTAssertEqual(refreshed.bookmark, Data([2, 3]))

        let current = try FileGrantStore.refreshedGrant(grant, url: url, stale: false) { _ in XCTFail("fresh bookmarks are not rewritten"); return Data() }
        XCTAssertEqual(current.bookmark, grant.bookmark)
    }

    func testOwnerCheckCapabilityErrorsDoNotCountAsDenials() {
        let unavailable = RoomStore.ownerCheckOutcome(available: false, errorCode: LAError.biometryNotAvailable.rawValue, passed: false)
        guard case .failed(let noCapability) = unavailable else { return XCTFail("Expected unavailable") }
        XCTAssertEqual(noCapability.reason, EffectReason.unavailable)

        let noPasscode = RoomStore.ownerCheckOutcome(available: false, errorCode: LAError.passcodeNotSet.rawValue, passed: false)
        guard case .owner(let ownerNoPasscode) = noPasscode else { return XCTFail("Expected no-passcode owner result") }
        XCTAssertTrue(ownerNoPasscode.noPasscode)

        let denial = RoomStore.ownerCheckOutcome(available: true, errorCode: LAError.authenticationFailed.rawValue, passed: false)
        guard case .owner(let ownerDenied) = denial else { return XCTFail("Expected an owner denial") }
        XCTAssertFalse(ownerDenied.passed)
        XCTAssertFalse(ownerDenied.cancelled)

        let cancel = RoomStore.ownerCheckOutcome(available: true, errorCode: LAError.userCancel.rawValue, passed: false)
        guard case .owner(let ownerCancelled) = cancel else { return XCTFail("Expected cancellation") }
        XCTAssertTrue(ownerCancelled.cancelled)
    }

    func testALateReloadOfAClosedRoomDoesNotBringItBack() {
        let store = RoomStore(core: RoomEffectTestCore())
        func room(_ instance: UInt64, _ key: String, depth: UInt32, _ transition: Centraid_Core_V1_RoomTransition, revision: UInt64) -> Centraid_Core_V1_RoomShown {
            var value = Centraid_Core_V1_RoomShown()
            value.tab = RustScreens.homeTab
            value.instance = instance
            value.depth = depth
            value.transition = transition
            value.revision = revision
            value.room.key = key
            value.room.state = .ready(.init())
            return value
        }
        store.apply(room(1, "photos", depth: 1, .push, revision: 1))
        store.apply(room(2, "photos/photo/a", depth: 2, .push, revision: 1))
        store.apply(room(1, "photos", depth: 1, .pop, revision: 2))
        store.apply(room(2, "photos/photo/a", depth: 2, .reload, revision: 2))
        XCTAssertEqual(store.currentStack.map(\.room.key), ["photos"])
    }

    func testTheNextPhotoTakesThePlaceOfTheOneBeforeIt() {
        let store = RoomStore(core: RoomEffectTestCore())
        store.apply(shown(instance: 1, depth: 1, key: "photos", secure: false, transition: .replace, revision: 1))
        store.apply(shown(instance: 2, depth: 2, key: "photos/photo/a", secure: false, transition: .push, revision: 2))
        store.apply(shown(instance: 3, depth: 2, key: "photos/photo/b", secure: false, transition: .push, revision: 3))
        XCTAssertEqual(store.currentStack.map(\.room.key), ["photos", "photos/photo/b"])
        store.apply(shown(instance: 2, depth: 2, key: "photos/photo/a", secure: false, transition: .reload, revision: 4))
        XCTAssertEqual(store.currentStack.map(\.room.key), ["photos", "photos/photo/b"])
    }

    func testALateReloadOfACoveredRoomKeepsTheRoomAboveIt() {
        let store = RoomStore(core: RoomEffectTestCore())
        func room(_ instance: UInt64, _ key: String, depth: UInt32, _ transition: Centraid_Core_V1_RoomTransition, revision: UInt64) -> Centraid_Core_V1_RoomShown {
            var value = shown(instance: instance, depth: depth, key: key, secure: false, transition: transition)
            value.revision = revision
            return value
        }
        store.apply(room(1, "home", depth: 1, .replace, revision: 1))
        store.apply(room(2, "calendar", depth: 2, .push, revision: 3))
        store.apply(room(1, "home/late", depth: 1, .reload, revision: 2))
        XCTAssertEqual(store.currentStack.map(\.room.key), ["home/late", "calendar"])
        store.apply(room(1, "home/after", depth: 1, .reload, revision: 4))
        XCTAssertEqual(store.currentStack.map(\.room.key), ["home/after"])
    }

    func testBackgroundMasksLockerDataAndRetainsNonSecureRoom() {
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core)
        var notes = Centraid_Core_V1_RoomShown()
        notes.tab = RustScreens.homeTab
        notes.instance = 1
        notes.depth = 1
        notes.transition = .push
        notes.room.key = "notes"
        notes.room.state = .ready(.init())
        store.apply(notes)

        var locker = Centraid_Core_V1_RoomShown()
        locker.tab = RustScreens.homeTab
        locker.instance = 2
        locker.depth = 2
        locker.transition = .push
        locker.room.key = "locker/item/example"
        locker.room.secure = true
        locker.room.state = .ready(.init())
        store.apply(locker)

        store.lifecycle(foreground: false)

        XCTAssertEqual(store.currentStack.count, 2)
        XCTAssertEqual(store.currentStack[0].room.key, "notes")
        XCTAssertTrue(store.currentStack[1].room.secure)
        guard case .loading? = store.currentStack[1].room.state else { return XCTFail("Expected a masked room") }
        XCTAssertTrue(store.currentStack[1].room.key.isEmpty)

        var wall = locker
        wall.transition = .reload
        wall.room.key = "locker"
        wall.secureEpoch = 1
        wall.room.state = .ready(.init())
        store.apply(wall)
        XCTAssertEqual(store.currentStack.last?.room.key, "locker")
        XCTAssertTrue(store.currentStack.last?.room.secure == true)
    }

    func testALockerLeftOpenLocksWhenItsTimeIsUpAndTheSheetOverItCloses() async {
        let locker = shown(instance: 1, depth: 1, key: "locker", secure: true, transition: .replace, revision: 1)
        let item = shown(instance: 2, depth: 2, key: "locker/item/a", secure: true, transition: .push, revision: 2)
        var form = shown(instance: 3, depth: 3, key: "locker/item/a/edit", secure: true, transition: .push, revision: 3)
        form.room.kind = .sheet
        let wall = shown(instance: 1, depth: 1, key: "locker", secure: true, transition: .reload, revision: 4)
        let core = RoomEffectTestCore { request in
            guard case .lifecycle(let lifecycle)? = request.kind, lifecycle.phase == .idle else {
                return .with { $0.locksInMs = 90_000 }
            }
            return .with { $0.shown = [wall] }
        }
        let store = RoomStore(core: core)
        for room in [locker, item, form] { store.apply(room) }
        XCTAssertEqual(store.sheet?.room.key, "locker/item/a/edit")

        let waited = expectation(description: "uses the core deadline without additional tolerance")
        let earliest = ContinuousClock().now.advanced(by: .seconds(90))
        store.waitForLock = { deadline, tolerance in
            let latest = ContinuousClock().now.advanced(by: .seconds(90))
            if (earliest...latest).contains(deadline) && tolerance == .zero { waited.fulfill() }
        }
        _ = await store.reportDeviceFacts(.init())
        await store.lockTimer?.value

        await fulfillment(of: [waited], timeout: 0)
        XCTAssertNil(store.sheet)
        XCTAssertEqual(store.currentStack.map(\.room.key), ["locker"])
        XCTAssertNil(store.lockTimer)
    }

    func testACancelledLockerWaitCannotClearItsReplacement() async throws {
        let core = RoomEffectTestCore { _ in .with { $0.locksInMs = 300_000 } }
        let store = RoomStore(core: core)
        let started = expectation(description: "the first wait started")
        let gate = AsyncStream<Void>.makeStream()
        store.waitForLock = { _, _ in
            started.fulfill()
            for await _ in gate.stream { break }
        }
        _ = await store.reportDeviceFacts(.init())
        await fulfillment(of: [started], timeout: 2)
        let previous = try XCTUnwrap(store.lockTimer)
        store.waitForLock = { _, _ in try await Task.sleep(for: .seconds(60)) }
        _ = await store.reportDeviceFacts(.init())
        let current = try XCTUnwrap(store.lockTimer)
        defer { current.cancel() }
        gate.continuation.finish()
        await previous.value
        XCTAssertEqual(store.lockTimer, current)
    }

    func testMinuteWaitUsesTheWallBoundaryEvenWhenTheClockMovesDuringARequest() {
        func wait(_ start: TimeInterval, _ now: TimeInterval) -> Duration {
            RoomStore.nextMinuteWait(
                start: Date(timeIntervalSince1970: start),
                now: Date(timeIntervalSince1970: now)
            )
        }
        XCTAssertEqual(wait(60, 60), .seconds(60))
        XCTAssertEqual(wait(60, 91), .seconds(29))
        XCTAssertEqual(wait(119, 119.75), .milliseconds(250))
        XCTAssertEqual(wait(119, 119.9999), .milliseconds(1))
        XCTAssertEqual(wait(119, 120), .milliseconds(1))
        XCTAssertEqual(wait(120, 31), .milliseconds(1))
        XCTAssertEqual(wait(31, 31), .seconds(29))
    }

    func testTheFrontRoomThatSaysHowLongAgoIsAskedWhenItComesInFrontAndEachMinuteAfter() async {
        var home = shown(instance: 1, depth: 1, key: "home", secure: false, transition: .replace, revision: 1)
        home.room.tellsTime = true
        let note = shown(instance: 2, depth: 2, key: "notes/a", secure: false, transition: .push, revision: 2)
        let sent = OSAllocatedUnfairLock(initialState: [UInt64]())
        let core = RoomEffectTestCore { request in
            if case .send(let send)? = request.kind, case .minute? = send.event.kind {
                sent.withLock { $0.append(send.instance) }
            }
            return .init()
        }
        let store = RoomStore(core: core)
        store.apply(home)
        XCTAssertEqual(store.agingInstance, 1)

        let waits = OSAllocatedUnfairLock(initialState: 0)
        store.waitForMinute = { _ in
            let count = waits.withLock { $0 += 1; return $0 }
            if count == 3 { throw CancellationError() }
        }
        await store.keepTime(of: 1)
        XCTAssertEqual(sent.withLock { $0 }, [1, 1, 1])
        XCTAssertNil(store.notice)

        store.apply(note)
        XCTAssertNil(store.agingInstance, "the page over it says no such time")
    }

    func testBackgroundDismissesPresentationsBeforeCoreLifecycleReturns() {
        let store = RoomStore(core: RoomEffectTestCore())
        var sheet = shown(instance: 7, depth: 2, key: "money/transaction", secure: false, transition: .push)
        sheet.room.kind = .sheet
        store.apply(sheet)
        var stage = shown(instance: 8, depth: 2, key: "photos/viewer", secure: false, transition: .push)
        stage.room.kind = .stage
        store.apply(stage)

        XCTAssertNotNil(store.sheet)
        XCTAssertNotNil(store.stage)
        DocumentPreview.shared.showing = .init(
            instance: 7, source: .file(URL(fileURLWithPath: "/clip.mp4")), name: "clip.mp4", mediaType: "video/mp4", kind: .video, playOnOpen: true
        )
        store.lifecycle(foreground: false)
        XCTAssertNil(store.sheet)
        XCTAssertNil(store.stage)
        XCTAssertNil(DocumentPreview.shared.showing)
    }

    func testLatePreBackgroundSecureRoomCannotResurrectAfterForeground() {
        let store = RoomStore(core: RoomEffectTestCore())
        let home = shown(instance: 1, depth: 1, key: "home", secure: false, transition: .push)
        let locker = shown(instance: 2, depth: 2, key: "locker", secure: true, transition: .push)
        store.apply(home)
        store.apply(locker)

        store.lifecycle(foreground: false)
        store.lifecycle(foreground: true)

        var wall = shown(instance: 2, depth: 2, key: "locker", secure: true, transition: .reload)
        wall.secureEpoch = 1
        store.apply(wall)
        var lateDetail = shown(instance: 3, depth: 3, key: "locker/item/revealed", secure: true, transition: .push)
        lateDetail.secureEpoch = 0
        store.apply(lateDetail)

        XCTAssertEqual(store.currentStack.map(\.room.key), ["home", "locker"])
        XCTAssertTrue(store.currentStack[1].room.secure)
        guard case .ready? = store.currentStack[1].room.state else {
            return XCTFail("Expected the authoritative foreground wall")
        }
    }

    #if DEBUG
    func testOnlyADemoVaultLaunchThatAsksForItAnswersTheOwnerCheckItself() {
        XCTAssertTrue(DevOwner.isOn(["CENTRAID_DEV_OWNER": "1", "CENTRAID_DEV_SEED": "00"]))
        XCTAssertFalse(DevOwner.isOn(["CENTRAID_DEV_OWNER": "1"]))
        XCTAssertFalse(DevOwner.isOn(["CENTRAID_DEV_OWNER": "1", "CENTRAID_DEV_SEED": ""]))
        XCTAssertFalse(DevOwner.isOn(["CENTRAID_DEV_OWNER": "0", "CENTRAID_DEV_SEED": "00"]))
        XCTAssertFalse(DevOwner.isOn(["CENTRAID_DEV_SEED": "00"]))
        XCTAssertFalse(DevOwner.present)
    }
    #else
    func testReleaseNeverAnswersTheOwnerCheckItself() {
        XCTAssertFalse(DevOwner.present)
    }
    #endif

    func testStaleRoomResponseSuppressesSensitiveEffectsButKeepsLifecycleControls() {
        let ownerCheck = Centraid_Core_V1_ShellEffect.with {
            $0.kind = .ownerCheck(.init())
        }
        let clipboard = Centraid_Core_V1_ShellEffect.with {
            $0.kind = .clipboardCopy(.init())
        }
        let share = Centraid_Core_V1_ShellEffect.with {
            $0.kind = .share(.init())
        }
        let settings = Centraid_Core_V1_ShellEffect.with {
            $0.kind = .openSettings(.init())
        }
        let ownerCancel = Centraid_Core_V1_ShellEffect.with {
            $0.kind = .ownerCheck(.with { $0.cancel = true })
        }
        let clearOwned = Centraid_Core_V1_ShellEffect.with {
            $0.kind = .clipboardCopy(.with { $0.clearOwned_p = true })
        }

        XCTAssertFalse(RoomStore.allows(effect: ownerCheck, responseEpoch: 0, secureEpochFloor: 1))
        XCTAssertFalse(RoomStore.allows(effect: clipboard, responseEpoch: 0, secureEpochFloor: 1))
        XCTAssertFalse(RoomStore.allows(effect: share, responseEpoch: 0, secureEpochFloor: 1))
        XCTAssertTrue(RoomStore.allows(effect: settings, responseEpoch: 0, secureEpochFloor: 1))
        XCTAssertTrue(RoomStore.allows(effect: ownerCancel, responseEpoch: 0, secureEpochFloor: 1))
        XCTAssertTrue(RoomStore.allows(effect: clearOwned, responseEpoch: 0, secureEpochFloor: 1))
        XCTAssertTrue(RoomStore.allows(effect: ownerCheck, responseEpoch: 1, secureEpochFloor: 1))
    }

    func testQueuedOwnerEffectIsRecheckedAgainstEpochImmediatelyBeforePerformer() async {
        let core = RoomEffectTestCore()
        var performed: [UInt64] = []
        let store = RoomStore(core: core) { effect in
            performed.append(effect.effectID)
            return .done(.init())
        }
        store.lifecycle(foreground: false)

        let old = Centraid_Core_V1_ShellEffect.with {
            $0.effectID = 41
            $0.kind = .ownerCheck(.init())
        }
        await store.performResponseEffects([old], instance: 9, responseEpoch: 0)
        XCTAssertTrue(performed.isEmpty, "a queued pre-background prompt must not run")

        let current = Centraid_Core_V1_ShellEffect.with {
            $0.effectID = 42
            $0.kind = .ownerCheck(.init())
        }
        await store.performResponseEffects([current], instance: 9, responseEpoch: 1)
        XCTAssertEqual(performed, [42], "an effect from the authoritative epoch remains usable")
    }

    func testLockerReloadUsesCoreDepthAndRetainsNonLockerSuffix() {
        let store = RoomStore(core: RoomEffectTestCore())
        let home = shown(instance: 1, depth: 1, key: "home", secure: false, transition: .push, revision: 1)
        let locker = shown(instance: 2, depth: 2, key: "locker", secure: true, transition: .push, revision: 1)
        let detail = shown(instance: 3, depth: 3, key: "locker/detail", secure: true, transition: .push, revision: 1)
        let people = shown(instance: 4, depth: 4, key: "people/person", secure: false, transition: .push, revision: 1)
        [home, locker, detail, people].forEach(store.apply)

        XCTAssertEqual(store.currentStack.map(\.room.key), ["home", "", "", "people/person"], "covered secure rooms are masked before reload")
        XCTAssertTrue(store.currentStack[1].room.secure)
        XCTAssertTrue(store.currentStack[2].room.secure)
        guard case .loading? = store.currentStack[1].room.state else { return XCTFail("Expected covered Locker room to be masked") }
        guard case .loading? = store.currentStack[2].room.state else { return XCTFail("Expected covered detail room to be masked") }

        let wall = shown(instance: 2, depth: 2, key: "locker", secure: true, transition: .reload, revision: 2)
        store.apply(wall)
        XCTAssertEqual(store.currentStack.map(\.room.key), ["home", ""], "reload honors Core depth and retains only the masked Locker entry")
        XCTAssertTrue(store.currentStack[1].room.secure)

        let returnedPeople = shown(instance: 4, depth: 3, key: "people/person", secure: false, transition: .reload, revision: 2)
        store.apply(returnedPeople)
        XCTAssertEqual(store.currentStack.map(\.room.key), ["home", "", "people/person"], "the non-Locker suffix remains while secure content stays masked")
        XCTAssertTrue(store.currentStack[1].room.secure)
    }

    func testRoomStoreIgnoresOlderSnapshotForSameInstance() {
        let store = RoomStore(core: RoomEffectTestCore())
        var current = shown(instance: 55, depth: 1, key: "notes", secure: false, transition: .push, revision: 8)
        current.room.header.title = "Current"
        store.apply(current)

        var stale = shown(instance: 55, depth: 1, key: "notes", secure: false, transition: .reload, revision: 7)
        stale.room.header.title = "Stale"
        store.apply(stale)

        XCTAssertEqual(store.topRoom?.room.header.title, "Current")
        XCTAssertEqual(store.topRoom?.revision, 8)
    }

    func testCoveredSecureRoomMasksAndRequiresFreshRevisionAfterReturn() {
        let store = RoomStore(core: RoomEffectTestCore())
        store.apply(shown(instance: 1, depth: 1, key: "home", secure: false, transition: .push, revision: 1))
        var revealed = shown(instance: 2, depth: 2, key: "locker/item/revealed", secure: true, transition: .push, revision: 7)
        revealed.room.header.title = "Private item"
        store.apply(revealed)

        store.apply(shown(instance: 3, depth: 3, key: "people/person", secure: false, transition: .push, revision: 1))
        XCTAssertTrue(store.stacks[RustScreens.homeTab]?[1].room.secure == true)
        XCTAssertEqual(store.stacks[RustScreens.homeTab]?[1].room.key, "")
        XCTAssertNotEqual(store.stacks[RustScreens.homeTab]?[1].room.header.title, "Private item")

        var staleReturn = revealed
        staleReturn.depth = 2
        staleReturn.transition = .pop
        store.apply(staleReturn)
        XCTAssertEqual(store.currentStack.last?.instance, 3, "an equal-revision pre-cover DTO cannot reappear immediately after return")

        var inactiveRefresh = revealed
        inactiveRefresh.transition = .reload
        inactiveRefresh.revision = 8
        store.apply(inactiveRefresh)
        XCTAssertEqual(store.stacks[RustScreens.homeTab]?[1].room.key, "", "a newer reload cannot put revealed content back into a covered stack")

        var freshReturn = revealed
        freshReturn.depth = 2
        freshReturn.transition = .pop
        freshReturn.revision = 9
        store.apply(freshReturn)
        XCTAssertEqual(store.currentStack.last?.room.header.title, "Private item", "a higher same-epoch Owner-checked snapshot is accepted")

        staleReturn.transition = .reload
        store.apply(staleReturn)
        XCTAssertEqual(store.currentStack.last?.room.header.title, "Private item", "the old DTO remains rejected after a fresh snapshot arrives")
    }

    func testInactiveSecureReloadSuppressesSensitiveEffectsButKeepsLifecycleControls() {
        let ownerPrompt = Centraid_Core_V1_ShellEffect.with { $0.kind = .ownerCheck(.init()) }
        let ownerCancel = Centraid_Core_V1_ShellEffect.with { $0.kind = .ownerCheck(.with { $0.cancel = true }) }
        let sealedCopy = Centraid_Core_V1_ShellEffect.with {
            $0.kind = .clipboardCopy(.with { $0.sealed = true; $0.text = "private" })
        }
        let clearOwned = Centraid_Core_V1_ShellEffect.with {
            $0.kind = .clipboardCopy(.with { $0.sealed = true; $0.clearOwned_p = true })
        }
        let share = Centraid_Core_V1_ShellEffect.with { $0.kind = .share(.init()) }
        let unrelated = Centraid_Core_V1_ShellEffect.with { $0.kind = .openSettings(.init()) }

        XCTAssertFalse(RoomStore.allowsInactiveSecureOriginEffect(ownerPrompt))
        XCTAssertTrue(RoomStore.allowsInactiveSecureOriginEffect(ownerCancel))
        XCTAssertFalse(RoomStore.allowsInactiveSecureOriginEffect(sealedCopy))
        XCTAssertTrue(RoomStore.allowsInactiveSecureOriginEffect(clearOwned))
        XCTAssertFalse(RoomStore.allowsInactiveSecureOriginEffect(share))
        let location = Centraid_Core_V1_ShellEffect.with { $0.kind = .currentLocation(.init()) }
        XCTAssertFalse(RoomStore.allowsInactiveSecureOriginEffect(location))
        XCTAssertFalse(RoomStore.allows(effect: location, responseEpoch: 4, secureEpochFloor: 5))
        XCTAssertTrue(RoomStore.allows(effect: location, responseEpoch: 5, secureEpochFloor: 5))
        let preview = Centraid_Core_V1_ShellEffect.with { $0.kind = .previewFile(.init()) }
        XCTAssertFalse(RoomStore.allowsInactiveSecureOriginEffect(preview))
        XCTAssertFalse(RoomStore.allows(effect: preview, responseEpoch: 4, secureEpochFloor: 5))
        XCTAssertTrue(RoomStore.allows(effect: preview, responseEpoch: 5, secureEpochFloor: 5))
        XCTAssertTrue(RoomStore.allowsInactiveSecureOriginEffect(unrelated))
    }

    func testSelectingAnotherTabMasksInactiveSecureCache() {
        let store = RoomStore(core: RoomEffectTestCore())
        store.apply(shown(instance: 1, depth: 1, key: "home", secure: false, transition: .push, revision: 1))
        var revealed = shown(instance: 2, depth: 2, key: "locker/item/revealed", secure: true, transition: .push, revision: 5)
        revealed.room.header.title = "Private item"
        store.apply(revealed)

        var backup = shown(instance: 7, depth: 1, key: "backup", secure: false, transition: .replace, revision: 1)
        backup.tab = RustScreens.backupTab
        store.apply(backup)

        XCTAssertEqual(store.activeTab, RustScreens.backupTab)
        XCTAssertEqual(store.stacks[RustScreens.homeTab]?[1].room.key, "")
        XCTAssertNotEqual(store.stacks[RustScreens.homeTab]?[1].room.header.title, "Private item")
    }

    func testCoveredRoomInvalidatesSuspendedOwnerCheckResult() async {
        let core = RoomEffectTestCore()
        let entered = expectation(description: "the production effect performer starts the owner check")
        var resume: CheckedContinuation<Centraid_Core_V1_ShellEffectResult.OneOf_Outcome, Never>?
        let store = RoomStore(core: core) { _ in
            entered.fulfill()
            return await withCheckedContinuation { resume = $0 }
        }
        store.apply(shown(instance: 1, depth: 1, key: "locker", secure: true, transition: .push, revision: 4))
        let effect = Centraid_Core_V1_ShellEffect.with {
            $0.effectID = 901
            $0.kind = .ownerCheck(.init())
        }
        let answerTask = Task {
            var iterator = core.answers.makeAsyncIterator()
            return await iterator.next()
        }
        let task = Task { await store.performResponseEffects([effect], instance: 1, responseEpoch: 0) }
        await fulfillment(of: [entered], timeout: 2)

        store.apply(shown(instance: 2, depth: 2, key: "people/person", secure: false, transition: .push, revision: 1))
        resume?.resume(returning: .done(.init()))
        await task.value

        let answer = await answerTask.value
        let answerCount = await core.roomEffectAnswerCount()
        XCTAssertEqual(answerCount, 1, "navigation settles the pending OwnerCheck once")
        guard case .failed(let failure)? = answer?.outcome else {
            return XCTFail("navigation should settle the old OwnerCheck as cancelled")
        }
        XCTAssertTrue(failure.cancelled)
    }

    private func shown(
        instance: UInt64,
        depth: UInt32,
        key: String,
        secure: Bool,
        transition: Centraid_Core_V1_RoomTransition,
        revision: UInt64 = 0
    ) -> Centraid_Core_V1_RoomShown {
        var shown = Centraid_Core_V1_RoomShown()
        shown.tab = RustScreens.homeTab
        shown.instance = instance
        shown.depth = depth
        shown.transition = transition
        shown.revision = revision
        shown.room.key = key
        shown.room.secure = secure
        shown.room.state = .ready(.init())
        return shown
    }

    private func roomEffects() -> [Centraid_Core_V1_ShellEffect] {
        let effects: [Centraid_Core_V1_ShellEffect] = [
            .with { $0.kind = .storeRead(.init()) },
            .with { $0.kind = .phoneWatch(.init()) },
            .with { $0.kind = .openSettings(.init()) },
            .with { $0.kind = .releaseGrant(.init()) },
            .with { $0.kind = .ownerCheck(.init()) },
            .with { $0.kind = .share(.init()) },
            .with { $0.kind = .saveFile(.init()) },
            .with { $0.kind = .pickFile(.init()) },
            .with { $0.kind = .pickPhoto(.init()) },
            .with { $0.kind = .scanDocument(.init()) },
            .with { $0.kind = .clipboardCopy(.init()) },
            .with { $0.kind = .photoDelete(.init()) },
            .with { $0.kind = .modelDownload(.init()) },
            .with { $0.kind = .permissionStatus(.init()) },
            .with { $0.kind = .currentLocation(.with { $0.askPermission = true }) },
            .with { $0.kind = .currentLocation(.init()) },
        ]
        return effects.enumerated().map { index, effect in
            var identified = effect
            identified.effectID = UInt64(index + 1)
            return identified
        }
    }

    func testGlanceSnapshotURLIsForwardedRawToCore() async throws {
        let json = """
        {"v":1,"owner_vault_id":"vault-a","title":"Today","day":"2026-11-26","summary":"1 event","lines":[{"text":"Dentist","url":"centraid://open/event/ev1","kind":"event"}],"refresh_after_ms":1795651200000,"stale_sentence":"Open Centraid to refresh"}
        """
        let snapshot = try XCTUnwrap(TodayGlanceSnapshot.decode(Data(json.utf8)))
        XCTAssertEqual(snapshot.title, "Today")
        XCTAssertEqual(snapshot.lines.count, 1)
        XCTAssertEqual(snapshot.lines[0].text, "Dentist")
        XCTAssertEqual(snapshot.ownerVaultId, "vault-a")
        XCTAssertEqual(snapshot.staleSentence, "Open Centraid to refresh")
        XCTAssertTrue(snapshot.isStale(now: Date(timeIntervalSince1970: 1_795_651_200)))

        let url = try XCTUnwrap(URL(string: snapshot.lines[0].url))
        let core = RoomEffectTestCore()
        let store = RoomStore(core: core)
        var requests = core.requests.makeAsyncIterator()
        await store.open(deepLink: url, ownerVaultId: "vault-a")
        await store.start()
        var openedKeys: [String] = []
        var openedDeepLink: String?
        var openedOwner = ""
        while let request = await requests.next() {
            guard case .room(let room)? = request.kind,
                  case .open(let open)? = room.kind else { continue }
            openedKeys.append(open.key)
            if !open.deepLink.isEmpty {
                openedDeepLink = open.deepLink
                openedOwner = open.ownerVaultID
                break
            }
        }
        XCTAssertEqual(openedKeys.first, "home")
        XCTAssertEqual(openedDeepLink, url.absoluteString)
        XCTAssertEqual(openedOwner, "vault-a")
        store.stop()

        XCTAssertNil(TodayGlanceSnapshot.decode(Data(#"{"v":2,"title":"Today","day":"2026-11-26","summary":"","lines":[]}"#.utf8)))
    }

    func testWidgetOwnerURLBindingRequiresOneNonemptyOwnerParameter() throws {
        XCTAssertEqual(
            ShellModel.ownerVaultID(from: try XCTUnwrap(URL(string: "centraid://open/event/same-id?owner_vault_id=vault-a"))),
            "vault-a"
        )
        XCTAssertNil(ShellModel.ownerVaultID(from: try XCTUnwrap(URL(string: "centraid://open/event/same-id"))))
        XCTAssertNil(ShellModel.ownerVaultID(from: try XCTUnwrap(URL(string: "centraid://open/event/same-id?owner_vault_id="))))
        XCTAssertNil(ShellModel.ownerVaultID(from: try XCTUnwrap(URL(string: "centraid://open/event/same-id?owner_vault_id=vault-a&owner_vault_id=vault-b"))))
    }

    func testContactStage2FieldsUrlDatesOrgsRelationsListsAndNotes() throws {
        let contact = CNMutableContact()
        contact.namePrefix = "Dr."
        contact.givenName = "Grace"
        contact.middleName = "Brewster"
        contact.familyName = "Hopper"
        contact.nameSuffix = "PhD"
        contact.organizationName = "US Navy"
        contact.jobTitle = "Rear Admiral"
        contact.departmentName = "Computation"
        contact.note = "Compiler pioneer"
        contact.urlAddresses = [
            CNLabeledValue(label: CNLabelHome, value: "https://example.test/grace" as NSString),
        ]
        contact.socialProfiles = [
            CNLabeledValue(label: "GitHub", value: CNSocialProfile(urlString: nil, username: "ghopper", userIdentifier: nil, service: "GitHub")),
        ]
        contact.instantMessageAddresses = [
            CNLabeledValue(label: "Signal", value: CNInstantMessageAddress(username: "@grace", service: "Signal")),
        ]
        contact.contactRelations = [
            CNLabeledValue(label: CNLabelContactRelationColleague, value: CNContactRelation(name: "Ada Lovelace")),
        ]
        contact.birthday = DateComponents(year: 1906, month: 12, day: 9)
        contact.nonGregorianBirthday = DateComponents(calendar: Calendar(identifier: .chinese), year: 42, month: 10, day: 24)
        contact.dates = [
            CNLabeledValue(label: CNLabelDateAnniversary, value: DateComponents(year: 1930, month: 6, day: 15) as NSDateComponents),
            CNLabeledValue(label: "Award", value: DateComponents(month: 11, day: 22) as NSDateComponents),
        ]

        let record = try XCTUnwrap(RoomStore.contactRecord(contact, lists: ["Pioneers", "Engineering", "Pioneers"]))
        let fields = try XCTUnwrap(record["fields"] as? [String: Any])
        XCTAssertEqual(fields["prefix"] as? String, "Dr.")
        XCTAssertEqual(fields["middle"] as? String, "Brewster")
        XCTAssertEqual(fields["suffix"] as? String, "PhD")
        XCTAssertEqual(fields["department"] as? String, "Computation")
        XCTAssertEqual(fields["notes"] as? String, "Compiler pioneer")
        XCTAssertEqual(fields["lists"] as? [String], ["Engineering", "Pioneers"])

        let orgs = try XCTUnwrap(fields["orgs"] as? [[String: Any]])
        XCTAssertEqual(orgs.count, 1)
        XCTAssertEqual(orgs[0]["org"] as? String, "US Navy")
        XCTAssertEqual(orgs[0]["role"] as? String, "Rear Admiral")
        XCTAssertEqual(orgs[0]["department"] as? String, "Computation")

        let points = try XCTUnwrap(fields["points"] as? [[String: Any]])
        XCTAssertTrue(points.contains { ($0["kind"] as? String) == "url" && ($0["value"] as? String) == "https://example.test/grace" })
        XCTAssertTrue(points.contains { ($0["kind"] as? String) == "social" && ($0["value"] as? String) == "ghopper" })
        XCTAssertTrue(points.contains { ($0["kind"] as? String) == "im" && ($0["value"] as? String) == "@grace" })

        let relationships = try XCTUnwrap(fields["relationships"] as? [[String: Any]])
        XCTAssertEqual(relationships.count, 1)
        XCTAssertEqual(relationships[0]["name"] as? String, "Ada Lovelace")

        let dates = try XCTUnwrap(fields["dates"] as? [[String: Any]])
        XCTAssertTrue(dates.contains { ($0["kind"] as? String) == "birthday" && ($0["date"] as? String) == "1906-12-09" })
        XCTAssertTrue(dates.contains { ($0["kind"] as? String) == "anniversary" && ($0["date"] as? String) == "1930-06-15" })
        XCTAssertTrue(dates.contains { ($0["kind"] as? String) == "other" && ($0["date"] as? String) == "--11-22" })
        XCTAssertEqual(dates.count, 4)
    }

    func testCalendarPaletteMappingAndEventMetadata() throws {
        let validPalette: Set<String> = [
            "blue", "mustard", "violet", "petrol", "indigo", "graphite",
            "raspberry", "orchid", "rose", "amber", "ochre", "forest", "teal", "slate",
        ]
        XCTAssertEqual(RoomStore.paletteColorKey(red: 0.5, green: 0.5, blue: 0.5), "graphite")
        XCTAssertEqual(RoomStore.paletteColorKey(red: 0.17, green: 0.48, blue: 0.32), "forest")
        XCTAssertEqual(RoomStore.paletteColorKey(red: 0.12, green: 0.45, blue: 0.86), "blue")
        XCTAssertTrue(validPalette.contains(RoomStore.calendarPaletteColor(nil)))

        XCTAssertEqual(RoomStore.eventAvailability(.tentative), "tentative")
        XCTAssertEqual(RoomStore.eventAvailability(.free), "free")
        XCTAssertEqual(RoomStore.eventAvailability(.busy), "busy")

        XCTAssertEqual(RoomStore.eventStatus(.confirmed), "confirmed")
        XCTAssertEqual(RoomStore.eventStatus(.tentative), "tentative")
        XCTAssertEqual(RoomStore.eventStatus(.canceled), "cancelled")

        XCTAssertEqual(RoomStore.participantRole(.required), "required")
        XCTAssertEqual(RoomStore.participantRole(.optional), "optional")
        XCTAssertEqual(RoomStore.participantRole(.nonParticipant), "non-participant")

        let store = EKEventStore()
        let event = EKEvent(eventStore: store)
        event.title = "Design sync"
        event.startDate = Date(timeIntervalSince1970: 1_795_651_200)
        event.endDate = Date(timeIntervalSince1970: 1_795_654_800)
        event.availability = .tentative
        event.notes = "Join at https://meet.google.com/abc-defg-hij"
        let loc = EKStructuredLocation(title: "Studio")
        loc.geoLocation = CLLocation(latitude: 37.7749, longitude: -122.4194)
        event.structuredLocation = loc

        let iso = ISO8601DateFormatter()
        let day = DateFormatter()
        day.dateFormat = "yyyy-MM-dd"
        let floating = DateFormatter()
        floating.dateFormat = "yyyy-MM-dd'T'HH:mm:ss"
        let fields = RoomStore.calendarEventFields(event, rule: NSNull(), overrides: NSNull(), iso: iso, day: day, floating: floating)
        XCTAssertEqual(RoomStore.eventAvailability(.tentative), "tentative")
        XCTAssertEqual(RoomStore.eventAvailability(.free), "free")
        XCTAssertEqual(RoomStore.eventAvailability(.busy), "busy")
        // An event in no calendar keeps no availability of its own, so the field is checked
        // against the mapping of what EventKit reports.
        XCTAssertEqual(fields["availability"] as? String, RoomStore.eventAvailability(event.availability))
        XCTAssertEqual(fields["conference_url"] as? String, "https://meet.google.com/abc-defg-hij")
        let structured = try XCTUnwrap(fields["structured_location"] as? [String: Any])
        XCTAssertEqual(structured["title"] as? String, "Studio")
        XCTAssertEqual(structured["lat"] as? Double, 37.7749)
        XCTAssertEqual(structured["lon"] as? Double, -122.4194)
    }

    func testReminderKeepsWallTimeSeparateFromZonedInstantsAndDays() throws {
        let store = EKEventStore()
        func fields(_ components: DateComponents) throws -> [String: Any] {
            let reminder = EKReminder(eventStore: store)
            reminder.title = "Stationery"
            reminder.dueDateComponents = components
            return try XCTUnwrap(RoomStore.reminderRecord(reminder)?["fields"] as? [String: Any])
        }
        var due = DateComponents(year: 2026, month: 12, day: 28)
        let day = try fields(due)
        XCTAssertEqual(day["due"] as? String, "2026-12-28")
        XCTAssertEqual(day["due_timing"] as? String, "all-day")
        due.hour = 12
        due.minute = 51
        let floating = try fields(due)
        XCTAssertEqual(floating["due"] as? String, "2026-12-28T12:51")
        XCTAssertEqual(floating["due_timing"] as? String, "floating")
        XCTAssertTrue(floating["zone"] is NSNull)
        due.timeZone = try XCTUnwrap(TimeZone(identifier: "Asia/Kolkata"))
        let zoned = try fields(due)
        XCTAssertEqual(zoned["due"] as? String, "2026-12-28T12:51:00+05:30")
        XCTAssertEqual(zoned["due_timing"] as? String, "zoned")
        XCTAssertEqual(zoned["zone"] as? String, due.timeZone?.identifier)
    }

    func testReminderStage2ExternalIdScheduledOnMultiRuleAndGeofence() throws {
        let store = EKEventStore()
        let reminder = EKReminder(eventStore: store)
        reminder.title = "Pick up parcels"
        reminder.startDateComponents = DateComponents(year: 2026, month: 12, day: 15)
        reminder.dueDateComponents = DateComponents(year: 2026, month: 12, day: 16)
        let ruleMon = EKRecurrenceRule(recurrenceWith: .weekly, interval: 1, daysOfTheWeek: [EKRecurrenceDayOfWeek(.monday)], daysOfTheMonth: nil, monthsOfTheYear: nil, weeksOfTheYear: nil, daysOfTheYear: nil, setPositions: nil, end: nil)
        let ruleWed = EKRecurrenceRule(recurrenceWith: .weekly, interval: 1, daysOfTheWeek: [EKRecurrenceDayOfWeek(.wednesday)], daysOfTheMonth: nil, monthsOfTheYear: nil, weeksOfTheYear: nil, daysOfTheYear: nil, setPositions: nil, end: nil)
        reminder.recurrenceRules = [ruleMon, ruleWed]

        let loc = EKStructuredLocation(title: "Post Office")
        loc.geoLocation = CLLocation(latitude: 40.7128, longitude: -74.0060)
        loc.radius = 120
        let alarm = EKAlarm()
        alarm.structuredLocation = loc
        alarm.proximity = .leave
        reminder.alarms = [alarm]

        let record = try XCTUnwrap(RoomStore.reminderRecord(reminder))
        XCTAssertFalse((record["external_id"] as? String ?? "").isEmpty)
        let fields = try XCTUnwrap(record["fields"] as? [String: Any])
        XCTAssertEqual(fields["scheduled_on"] as? String, "2026-12-15")
        XCTAssertEqual(fields["rule"] as? String, "FREQ=WEEKLY;BYDAY=MO,WE")
        let structured = try XCTUnwrap(fields["structured_location"] as? [String: Any])
        XCTAssertEqual(structured["title"] as? String, "Post Office")
        XCTAssertEqual(structured["lat"] as? Double, 40.7128)
        XCTAssertEqual(structured["lon"] as? Double, -74.0060)
        XCTAssertEqual(structured["radius_m"] as? Double, 120)
        XCTAssertEqual(structured["proximity"] as? String, "leave")
    }

    func testHealthWorkoutKindAndOffsetMapping() {
        XCTAssertEqual(RoomStore.workoutKind(.running), "run")
        XCTAssertEqual(RoomStore.workoutKind(.walking), "walk")
        XCTAssertEqual(RoomStore.workoutKind(.cycling), "cycle")
        XCTAssertEqual(RoomStore.workoutKind(.traditionalStrengthTraining), "strength")
        XCTAssertEqual(RoomStore.workoutKind(.swimming), "swim")
        XCTAssertEqual(RoomStore.workoutKind(.hiking), "hike")
        XCTAssertEqual(RoomStore.workoutKind(.yoga), "yoga")
        XCTAssertEqual(RoomStore.workoutKind(.other), "other")
        XCTAssertEqual(RoomStore.workoutKind(.rowing), "Rowing")
        XCTAssertEqual(RoomStore.workoutKind(.highIntensityIntervalTraining), "HIIT")

        let offset = RoomStore.healthOffsetMinutes(
            metadata: [HKMetadataKeyTimeZone: "Asia/Kolkata"],
            date: Date(timeIntervalSince1970: 1_795_651_200)
        )
        XCTAssertEqual(offset, 330)
    }

    func testCameraRollStage2MetadataAndCompanionRole() throws {
        let asset = RollAssetRecord(
            localIdentifier: "raw-pair",
            versionToken: "v1",
            capturedAt: "2026-12-01T10:00:00Z",
            offsetMinutes: 330,
            burstIdentifier: "burst-9",
            width: 4032,
            height: 3024,
            starred: true,
            hidden: true,
            albums: ["Trips"],
            caption: "Mountain sunrise",
            exif: ["make": .string("Apple"), "iso": .int(100), "f_number": .double(1.8)],
            resources: [
                RollResourceRecord(ref: "raw-pair", role: .original, mediaType: "image/jpeg"),
                RollResourceRecord(ref: "raw-pair#companion", role: .companion, mediaType: "image/x-adobe-dng"),
            ]
        )
        let row = RoomStore.cameraRollMetadata(asset)
        let fields = try XCTUnwrap(row["fields"] as? [String: Any])
        XCTAssertEqual(fields["offset_min"] as? Int, 330)
        XCTAssertEqual(fields["starred"] as? Bool, true)
        XCTAssertEqual(fields["hidden"] as? Bool, true)
        XCTAssertEqual(fields["albums"] as? [String], ["Trips"])
        XCTAssertEqual(fields["caption"] as? String, "Mountain sunrise")
        XCTAssertEqual(fields["burst"] as? String, "burst-9")
        let exif = try XCTUnwrap(fields["exif"] as? [String: Any])
        XCTAssertEqual(exif["make"] as? String, "Apple")
        XCTAssertEqual(exif["iso"] as? Int, 100)
        let roles = try XCTUnwrap(fields["paired_roles"] as? [[String: Any]])
        XCTAssertEqual(roles.count, 2)
        XCTAssertEqual(roles[1]["role"] as? String, "companion")
        XCTAssertEqual(roles[1]["os_ref"] as? String, "raw-pair#companion")
        XCTAssertEqual(roles[1]["media_type"] as? String, "image/x-adobe-dng")
        XCTAssertTrue(LibraryRefs.isKnown("raw-pair#companion"))

        let extracted = PhoneLibrary.extractExifMetadata(from: [
            kCGImagePropertyTIFFDictionary: [kCGImagePropertyTIFFMake: "Apple"],
            kCGImagePropertyIPTCDictionary: [kCGImagePropertyIPTCCaptionAbstract: "Sunset"],
            kCGImagePropertyExifDictionary: [kCGImagePropertyExifOffsetTimeOriginal: "+05:30", kCGImagePropertyExifISOSpeedRatings: [64]],
        ])
        XCTAssertEqual(extracted.offsetMinutes, 330)
        XCTAssertEqual(extracted.caption, "Sunset")
        XCTAssertEqual(extracted.exif["make"], .string("Apple"))
        XCTAssertEqual(extracted.exif["iso"], .int(64))
    }

    func testDocumentScanCombinesMultiplePagesIntoSinglePDF() throws {
        func blankPage(color: UIColor) -> UIImage {
            UIGraphicsImageRenderer(size: CGSize(width: 64, height: 64)).image { ctx in
                color.setFill()
                ctx.fill(CGRect(x: 0, y: 0, width: 64, height: 64))
            }
        }
        let data = try XCTUnwrap(FilePerformer.combinedScanPDF(images: [blankPage(color: .white), blankPage(color: .lightGray)]))
        XCTAssertTrue(data.starts(with: Data("%PDF-".utf8)))
        let doc = try XCTUnwrap(PDFDocument(data: data))
        XCTAssertEqual(doc.pageCount, 2)
    }
}

private final class RoomTestFileManager: FileManager {
    private let root: URL

    init(root: URL) {
        self.root = root
        super.init()
    }

    override var temporaryDirectory: URL { root }
}

private actor RoomEffectTestCore: ScreenCore {
    nonisolated let updates: AsyncStream<Centraid_Core_V1_ScreenUpdate>
    nonisolated let effects: AsyncStream<Centraid_Core_V1_ShellEffect>
    nonisolated let answers: AsyncStream<Centraid_Core_V1_ShellEffectResult>
    nonisolated let requests: AsyncStream<Centraid_Core_V1_Request>
    nonisolated let changes: AsyncStream<Centraid_Core_V1_ChangeEvent>
    private nonisolated let answerSink: AsyncStream<Centraid_Core_V1_ShellEffectResult>.Continuation
    private nonisolated let requestSink: AsyncStream<Centraid_Core_V1_Request>.Continuation
    private nonisolated let changeSink: AsyncStream<Centraid_Core_V1_ChangeEvent>.Continuation
    private nonisolated let effectSink: AsyncStream<Centraid_Core_V1_ShellEffect>.Continuation
    private let followSentence: String?
    private let failShareIn: Bool
    private let shareNotice: String
    private let failsEveryCall: Bool
    private let failStageRequestAt: Int?
    private let roomAnswer: @Sendable (Centraid_Core_V1_RoomRequest) -> Centraid_Core_V1_RoomResponse
    private var appearance: String?
    private var vaultClosed = false
    private var stageCount = 0
    private var stageVerbs: [String] = []
    private var followTriggers = 0
    private var currentRead: UInt64?
    private var followPasses = 0
    private var roomAnswers = 0
    private var shareInCount = 0
    private var holdShareIn = false
    private var shareInStarted = false
    private var shareInGate: CheckedContinuation<Void, Never>?
    private var shareInStartWaiters: [CheckedContinuation<Void, Never>] = []

    init(
        followSentence: String? = nil,
        appearance: String? = nil,
        failShareIn: Bool = false,
        shareNotice: String = "",
        failsEveryCall: Bool = false,
        failStageRequestAt: Int? = nil,
        roomAnswer: @escaping @Sendable (Centraid_Core_V1_RoomRequest) -> Centraid_Core_V1_RoomResponse = { _ in .init() }
    ) {
        self.roomAnswer = roomAnswer
        self.followSentence = followSentence
        self.appearance = appearance
        self.failShareIn = failShareIn
        self.shareNotice = shareNotice
        self.failsEveryCall = failsEveryCall
        self.failStageRequestAt = failStageRequestAt
        updates = AsyncStream { $0.finish() }
        let stream = AsyncStream<Centraid_Core_V1_ShellEffectResult>.makeStream()
        answers = stream.stream
        answerSink = stream.continuation
        let requests = AsyncStream<Centraid_Core_V1_Request>.makeStream()
        self.requests = requests.stream
        requestSink = requests.continuation
        let changes = AsyncStream<Centraid_Core_V1_ChangeEvent>.makeStream()
        self.changes = changes.stream
        changeSink = changes.continuation
        let effects = AsyncStream<Centraid_Core_V1_ShellEffect>.makeStream()
        self.effects = effects.stream
        effectSink = effects.continuation
    }

    func call(_ request: Centraid_Core_V1_Request) async throws -> Centraid_Core_V1_Response {
        requestSink.yield(request)
        if failsEveryCall { throw RoomTestBridgeFailure.failed }
        if case .shareIn? = request.kind {
            shareInCount += 1
            shareInStarted = true
            shareInStartWaiters.forEach { $0.resume() }
            shareInStartWaiters.removeAll()
            if holdShareIn {
                await withCheckedContinuation { shareInGate = $0 }
            }
            if failShareIn { throw RoomTestBridgeFailure.failed }
            var reply = Centraid_Core_V1_ShareInResponse()
            reply.items = [.with { $0.fate = .kept; $0.detail = "Already reported" }]
            if shareInCount == 1 { reply.notice = shareNotice }
            return .with { $0.kind = .shareIn(reply) }
        }
        if case .stage(let stage)? = request.kind {
            stageCount += 1
            if stageCount == failStageRequestAt { throw RoomTestBridgeFailure.failed }
            var answer = Centraid_Core_V1_StageResponse()
            switch stage.kind {
            case .begin?:
                stageVerbs.append("begin")
                answer.kind = .begun(.with { $0.stagingID = "stage-fixture"; $0.chunkBytes = 1024 })
            case .chunk?:
                stageVerbs.append("chunk")
                answer.kind = .chunked(.with { $0.received = 1 })
            case .end?:
                stageVerbs.append("end")
                answer.kind = .handle(.with { $0.contentHash = String(repeating: "1", count: 64); $0.byteSize = 19 })
            default:
                break
            }
            var response = Centraid_Core_V1_Response()
            response.kind = .stage(answer)
            return response
        }
        if case .follow(let follow)? = request.kind, follow.verb == .trigger {
            followTriggers += 1
        }
        if case .follow(let follow)? = request.kind {
            if follow.verb == .pass { followPasses += 1 }
            if follow.verb == .status, let currentRead {
                var status = Centraid_Core_V1_FollowResponse()
                status.stale = follow.askID != currentRead
                status.status.asking = currentRead != 0
                return .with { $0.kind = .follow(status) }
            }
        }
        if case .device(let device)? = request.kind, case .get(let get)? = device.kind, get.key == "settings.appearance" {
            if vaultClosed { throw RoomTestBridgeFailure.failed }
            var answer = Centraid_Core_V1_DeviceResponse()
            answer.found = appearance != nil
            answer.value = appearance ?? ""
            var response = Centraid_Core_V1_Response()
            response.kind = .device(answer)
            return response
        }
        if case .room(let room)? = request.kind,
           case .send(let send)? = room.kind,
           case .effectResult(let answer)? = send.event.kind
        {
            roomAnswers += 1
            answerSink.yield(answer)
        }
        if case .follow? = request.kind, let followSentence {
            var follow = Centraid_Core_V1_FollowResponse()
            follow.declined = true
            follow.sentence = followSentence
            var response = Centraid_Core_V1_Response()
            response.kind = .follow(follow)
            return response
        }
        guard case .room(let room)? = request.kind else { return .with { $0.kind = .room(.init()) } }
        return .with { $0.kind = .room(roomAnswer(room)) }
    }

    func setAppearance(_ value: String?) { appearance = value }

    func closeVault(_ closed: Bool) { vaultClosed = closed }

    func stageRequestCount() -> Int { stageCount }

    func stageRequestVerbs() -> [String] { stageVerbs }

    func followTriggerCount() -> Int { followTriggers }

    func setCurrentRead(_ id: UInt64) { currentRead = id }

    func followPassCount() -> Int { followPasses }

    func roomEffectAnswerCount() -> Int { roomAnswers }

    func holdShareInRequest() { holdShareIn = true }

    func waitForShareInRequest() async {
        guard !shareInStarted else { return }
        await withCheckedContinuation { shareInStartWaiters.append($0) }
    }

    func releaseShareInRequest() {
        holdShareIn = false
        shareInGate?.resume()
        shareInGate = nil
    }

    func shareInRequestCount() -> Int { shareInCount }

    func emitEffect(_ effect: Centraid_Core_V1_ShellEffect) { effectSink.yield(effect) }

    func emitChange(table: String) {
        var change = Centraid_Core_V1_ChangeEvent()
        change.table = table
        changeSink.yield(change)
    }

    func call(_ request: Centraid_Core_V1_Request, lane: Core.Lane) async throws -> Centraid_Core_V1_Response {
        try await call(request)
    }
}

private enum RoomTestBridgeFailure: Error {
    case failed
}

final class RepeatedPhotoWorkTests: XCTestCase {
    @MainActor
    func testAnUnchangedContactPhotoIsOneCoreCallAndItsSizeIsSaidOnTheRecord() async {
        let core = HeldPhotoCore()
        var photos = HeldContactPhotos(known: [:])
        func pass(_ photo: Data) async -> [String: Any] {
            photos = HeldContactPhotos(known: photos.seen)
            var record: [String: Any] = ["external_id": "a", "fields": [String: Any]()]
            await RoomStore.attachContactPhoto(photo, to: &record, core: core, photos: &photos)
            return record
        }

        let first = await pass(Data([1, 2, 3]))
        var verbs = await core.taken()
        XCTAssertEqual(verbs, ["begin", "chunk", "end"])
        XCTAssertEqual(first["size"] as? Int64, 3)
        XCTAssertNil((first["fields"] as? [String: Any])?["avatar_size"])

        let again = await pass(Data([1, 2, 3]))
        verbs = await core.taken()
        XCTAssertEqual(verbs, ["begin"])
        XCTAssertEqual(NSDictionary(dictionary: again), NSDictionary(dictionary: first))

        _ = await pass(Data([4, 5, 6]))
        verbs = await core.taken()
        XCTAssertEqual(verbs, ["begin", "chunk", "end"])

        await core.forget()
        _ = await pass(Data([4, 5, 6]))
        verbs = await core.taken()
        XCTAssertEqual(verbs, ["begin", "chunk", "end"])
    }

    func testOneWalkReadsItsChangeListOnce() {
        var fetches = 0
        let walk = ChangeWalk { token in
            fetches += 1
            return token == "expired" ? nil : .init(identifiers: ["\(fetches)"], inserted: [], newest: "next")
        }

        for offered in [0, 500, 1000, 1500, 2000] {
            XCTAssertEqual(walk.changes(since: "t", offered: offered)?.identifiers, ["1"])
        }
        XCTAssertEqual(fetches, 1)
        XCTAssertEqual(walk.changes(since: "t", offered: 0)?.identifiers, ["2"])
        XCTAssertEqual(walk.changes(since: "u", offered: 500)?.identifiers, ["3"])
        walk.done()
        XCTAssertEqual(walk.changes(since: "u", offered: 500)?.identifiers, ["4"])
        XCTAssertNil(walk.changes(since: "expired", offered: 500))
        XCTAssertNil(walk.changes(since: "expired", offered: 500))
        XCTAssertEqual(fetches, 6)
    }

    func testStagingDoesNotReopenAPhotographDiscoveryRead() async {
        let offsets = DiscoveredOffsets()
        var opens = 0
        let open: () async -> Int? = { opens += 1; return 60 }
        offsets.note(330, of: "a", version: "1")
        offsets.note(nil, of: "b", version: "1")

        var answer = await offsets.offset(of: "a", version: "1", open: open)
        XCTAssertEqual(answer, 330)
        answer = await offsets.offset(of: "b", version: "1", open: open)
        XCTAssertNil(answer)
        XCTAssertEqual(opens, 0)

        answer = await offsets.offset(of: "a", version: "2", open: open)
        XCTAssertEqual(answer, 60)
        _ = await offsets.offset(of: "unread", version: "1", open: open)
        XCTAssertEqual(opens, 2)
    }

    func testAPageAsksEachAlbumOnceAndNamesTheSameAlbumsAsAskingEachPhotograph() {
        var memberReads = 0
        var assetReads = 0
        let membership = ["Trips": ["1", "3"], " home ": ["1"], "Home": ["1"], "": ["2"]]
        let albums = membership.keys.sorted().map { title in
            (title: title, members: { () -> [String] in memberReads += 1; return membership[title] ?? [] })
        }
        let containing: (String) -> [String] = { id in
            assetReads += 1
            return membership.keys.sorted().filter { membership[$0]?.contains(id) == true }
        }

        let many = PhoneLibrary.albumTitles(for: ["1", "2", "3", "4", "5"], albums: albums, containing: containing)
        XCTAssertEqual(memberReads, 4)
        XCTAssertEqual(assetReads, 0)
        let few = PhoneLibrary.albumTitles(for: ["1", "2", "3"], albums: albums, containing: containing)
        XCTAssertEqual(assetReads, 3)
        XCTAssertEqual(memberReads, 4)
        for id in ["1", "2", "3"] { XCTAssertEqual(many[id] ?? [], few[id] ?? []) }
        XCTAssertEqual(many["1"]?.map { $0.lowercased() }, ["home", "trips"])
    }

    func testBothTiersComeFromOneDecodeAtTheirOwnSizes() async {
        func drawn(_ width: CGFloat, _ height: CGFloat) -> UIImage {
            let format = UIGraphicsImageRendererFormat()
            format.scale = 1
            return UIGraphicsImageRenderer(size: CGSize(width: width, height: height), format: format)
                .image { $0.fill(CGRect(x: 0, y: 0, width: width, height: height)) }
        }
        func pixels(_ data: Data?) -> [Int] {
            guard let image = data.flatMap(UIImage.init(data:))?.cgImage else { return [] }
            return [image.width, image.height]
        }
        for (preview, thumb) in [([2048, 1365], [360, 240]), ([204, 2048], [36, 360]), ([2048, 204], [360, 36])] {
            var edges: [CGFloat] = []
            let made = await PhoneLibrary.renderTiers(["thumb", "preview"]) { edge in
                edges.append(edge)
                return drawn(CGFloat(preview[0]), CGFloat(preview[1]))
            }
            XCTAssertEqual(edges, [2048])
            XCTAssertEqual(pixels(made["preview"]), preview)
            XCTAssertEqual(pixels(made["thumb"]), thumb)
        }
        for missing in [nil, drawn(200, 100)] {
            var edges: [CGFloat] = []
            let made = await PhoneLibrary.renderTiers(["thumb", "preview"]) { edge in
                edges.append(edge)
                return edge == 360 ? drawn(360, 180) : missing
            }
            XCTAssertEqual(edges, [2048, 360])
            XCTAssertEqual(pixels(made["thumb"]), [360, 180])
            XCTAssertEqual(made["preview"] == nil, missing == nil)
        }
    }
}

private actor HeldPhotoCore: ScreenCore {
    nonisolated let updates = AsyncStream<Centraid_Core_V1_ScreenUpdate> { $0.finish() }
    private var held: Set<Data> = []
    private var verbs: [String] = []
    private var payload = Data()
    private var minted: UInt8 = 0

    func taken() -> [String] {
        defer { verbs = [] }
        return verbs
    }

    func forget() { held = [] }

    func call(_ request: Centraid_Core_V1_Request) async throws -> Centraid_Core_V1_Response {
        var answer = Centraid_Core_V1_StageResponse()
        guard case .stage(let stage)? = request.kind else { return .init() }
        switch stage.kind {
        case .begin(let begin)?:
            verbs.append("begin")
            if held.contains(begin.heldHash) {
                answer.handle = .with {
                    $0.contentHash = begin.heldHash.map { String(format: "%02x", $0) }.joined()
                    $0.byteSize = begin.byteSize
                }
            } else {
                payload = Data()
                answer.begun = .with { $0.stagingID = "s"; $0.chunkBytes = 1024 }
            }
        case .chunk(let chunk)?:
            verbs.append("chunk")
            payload.append(chunk.payload)
            answer.chunked = .init()
        default:
            verbs.append("end")
            minted += 1
            let named = Data(repeating: minted, count: 32)
            held.insert(named)
            answer.handle = .with {
                $0.contentHash = named.map { String(format: "%02x", $0) }.joined()
                $0.byteSize = UInt64(payload.count)
            }
        }
        return .with { $0.stage = answer }
    }

    func call(_ request: Centraid_Core_V1_Request, lane: Core.Lane) async throws -> Centraid_Core_V1_Response {
        try await call(request)
    }
}

@MainActor
final class CalendarFollowReadTests: XCTestCase {
    private let ref = "calendar:home"

    func testCalendarWindowUsesLocalMidnightsAndIncludesItsLastDay() throws {
        let now = Date(timeIntervalSince1970: 0)
        let iso = ISO8601DateFormatter()
        for (date, name, start, hours) in [
            ("2020-03-08", "America/New_York", "2020-03-08T05:00:00Z", 23),
            ("2030-11-03", "America/New_York", "2030-11-03T04:00:00Z", 25),
            ("2032-02-29", "Pacific/Kiritimati", "2032-02-28T10:00:00Z", 24)
        ] {
            var read = Centraid_Core_V1_ShellStoreRead()
            read.calendarWindow.firstDay = date
            read.calendarWindow.lastDay = date
            let zone = try XCTUnwrap(TimeZone(identifier: name))
            let bounds = try XCTUnwrap(RoomStore.calendarBounds(read, zone: zone, now: now))
            XCTAssertEqual(iso.string(from: bounds.from), start)
            XCTAssertEqual(bounds.until.timeIntervalSince(bounds.from), Double(hours * 3600))
        }
    }

    private func gone(
        known: [String],
        listed: Set<String> = [],
        refs: Set<String> = ["calendar:home"],
        held: Set<String> = [],
        allowed: Bool = true,
        asked: ((String) -> Void)? = nil
    ) -> [String: [String]]? {
        RoomStore.calendarGone(
            known: [ref: known],
            refs: refs,
            listed: listed,
            holds: { asked?($0); return held.contains($0) },
            stillAllowed: { allowed }
        )
    }

    func testAnEventTheStoreNoLongerHoldsIsGone() {
        XCTAssertEqual(gone(known: ["a", "b"], listed: ["a"]), [ref: ["b"]])
    }

    func testAnEventTheStoreStillHoldsIsNotGone() {
        XCTAssertEqual(gone(known: ["moved", "old", "far"], held: ["moved", "old", "far"]), [:])
    }

    func testARemovedCalendarProvesNothing() {
        XCTAssertEqual(gone(known: ["a"], refs: []), [:])
    }

    func testPermissionLostMidwayDiscardsTheRead() {
        XCTAssertNil(gone(known: ["a"], allowed: false))
    }

    func testACancelledReadProvesNothing() async {
        let task = Task { @MainActor in
            while !Task.isCancelled { await Task.yield() }
            return self.gone(known: ["a"])
        }
        task.cancel()
        let answer = await task.value
        XCTAssertNil(answer)
    }

    func testAnUnchangedCalendarOfFiveHundredEventsIsAskedNothingById() {
        let ids = (0..<500).map { "e\($0)" }
        var asked = 0
        XCTAssertEqual(gone(known: ids, listed: Set(ids), asked: { _ in asked += 1 }), [:])
        XCTAssertEqual(asked, 0)
    }

    func testTheExternalIdentifierFollowsTheCalendarPrefix() {
        XCTAssertEqual(RoomStore.calendarExternalID("CAL-1:uid@example.com"), "uid@example.com")
        XCTAssertEqual(RoomStore.calendarExternalID("plain"), "plain")
    }

    func testAnAllDayEventSaysItsLastDayAndNoZone() throws {
        var clock = Calendar(identifier: .gregorian)
        clock.timeZone = .current
        let day = DateFormatter()
        day.calendar = clock
        day.locale = Locale(identifier: "en_US_POSIX")
        day.timeZone = .current
        day.dateFormat = "yyyy-MM-dd"
        let store = EKEventStore()
        for (length, last) in [(1, "2026-12-25"), (3, "2026-12-27")] {
            let event = EKEvent(eventStore: store)
            event.startDate = clock.date(from: DateComponents(year: 2026, month: 12, day: 25))
            event.endDate = clock.date(from: DateComponents(year: 2026, month: 12, day: 24 + length, hour: 23, minute: 59, second: 59))
            event.isAllDay = true
            let fields = RoomStore.calendarEventFields(
                event, rule: NSNull(), overrides: NSNull(),
                iso: ISO8601DateFormatter(), day: day, floating: day
            )
            XCTAssertEqual(fields["timing"] as? String, "all-day")
            XCTAssertEqual(fields["starts"] as? String, "2026-12-25")
            XCTAssertEqual(fields["ends"] as? String, last)
            XCTAssertTrue(fields["zone"] is NSNull)
        }
    }
}
