import XCTest
@testable import CentraidApp

final class ChatShellTests: XCTestCase {
    func testModelDeleteRefusesAnyDirectoryButTheModelsDirectory() throws {
        ChatModelStore.prepareDirectory()
        let outside = FileManager.default.temporaryDirectory.appendingPathComponent("chat-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: outside, withIntermediateDirectories: true)
        let victim = outside.appendingPathComponent("keep.bin")
        try Data("member data".utf8).write(to: victim)
        defer { try? FileManager.default.removeItem(at: outside) }

        XCTAssertFalse(ChatModelStore.deleteFile(named: "keep.bin", in: outside.path))
        XCTAssertFalse(ChatModelStore.deleteFile(named: "../keep.bin", in: ChatModelStore.directory.path))
        XCTAssertFalse(ChatModelStore.deleteFile(named: "", in: ChatModelStore.directory.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: victim.path))

        let model = ChatModelStore.directory.appendingPathComponent("old-\(UUID().uuidString).gguf")
        try Data("weights".utf8).write(to: model)
        XCTAssertTrue(ChatModelStore.deleteFile(named: model.lastPathComponent, in: ChatModelStore.directory.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: model.path))
        XCTAssertTrue(ChatModelStore.deleteFile(named: model.lastPathComponent, in: ChatModelStore.directory.path))
    }

    func testDebugFactsParseAnySubsetAndIgnoreTheRest() {
        let all = ChatDeviceFacts.parse("network=cellular, free=200000000,memory=2000000000")
        XCTAssertEqual(all.network, .cellular)
        XCTAssertEqual(all.freeBytes, 200_000_000)
        XCTAssertEqual(all.memoryBytes, 2_000_000_000)

        XCTAssertFalse(all.hold)
        XCTAssertNil(all.pendingCap)

        let held = ChatDeviceFacts.parse("hold=1,cap=3")
        XCTAssertTrue(held.hold)
        XCTAssertEqual(held.pendingCap, 3)

        let some = ChatDeviceFacts.parse("network=satellite,free=lots,hold=0,cap=0,colour=red")
        XCTAssertNil(some.network)
        XCTAssertNil(some.freeBytes)
        XCTAssertNil(some.memoryBytes)
        XCTAssertFalse(some.hold)
        XCTAssertNil(some.pendingCap)
    }

    private func answer(_ build: (inout Centraid_Core_V1_RoomChatMessage) -> Void) -> Centraid_Core_V1_RoomChatMessage {
        var message = Centraid_Core_V1_RoomChatMessage()
        message.key = "msg/1"
        message.text = "Lunch today."
        build(&message)
        return message
    }

    func testDrawerKeepsTextTypedBeforeTheSearchFieldOpens() {
        var draft = RoomSearchDraft()
        var search = Centraid_Core_V1_RoomSearch()
        search.selectorID = "search"
        XCTAssertNil(draft.receive(search))
        XCTAssertNil(draft.edit("L", in: search))
        XCTAssertNil(draft.edit("Lis", in: search))
        search.open = true
        search.selectorID = "search/input/1"
        search.acceptedSeq = 3
        XCTAssertEqual(draft.receive(search), 4)
        XCTAssertNil(draft.receive(search))
        XCTAssertEqual(draft.term, "Lis")
        search.term = "Lisbon"
        search.acceptedSeq = 4
        XCTAssertNil(draft.receive(search))
        XCTAssertEqual(draft.term, "Lisbon")
    }

    func testBothShellsDrawTheSameMessagePartsInOrder() throws {
        struct Fixture: Decodable {
            let fields: Set<String>
            let parts: [String]
        }
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let data = try Data(contentsOf: root.appendingPathComponent("contracts/screens/chat-parts.json"))
        let cases = try JSONDecoder().decode([Fixture].self, from: data)
        XCTAssertFalse(cases.isEmpty)
        for fixture in cases {
            let fields = fixture.fields
            var message = Centraid_Core_V1_RoomChatMessage()
            message.mine = fields.contains("mine")
            message.streaming = fields.contains("streaming")
            if fields.contains("text") { message.text = "Lunch" }
            if fields.contains("work") { message.work = .init() }
            if fields.contains("edit") { message.edit = .init() }
            if fields.contains("versions") { message.versions = .init() }
            if fields.contains("chips") { message.chips = [.with { $0.label = "Truncated" }] }
            if fields.contains("items") { message.items = [.init()] }
            if fields.contains("change") { message.change = .with { $0.state = .proposed } }
            if fields.contains("unspecified") { message.change = .init() }
            if fields.contains("dismissed") { message.change = .with { $0.state = .dismissed } }
            if fields.contains("done") {
                message.change = .with {
                    $0.state = .done
                    $0.steps = [.with { $0.receipt = fields.contains("receipt") ? "Saved" : "" }]
                }
            }
            if fields.contains("replyChips") { message.replyChips = [.init()] }
            if fields.contains("ended") { message.ended = .init() }
            if fields.contains("actions") { message.actions = [.init()] }
            XCTAssertEqual(ChatMessageParts.of(message).map(\.rawValue), fixture.parts, String(describing: fields))
        }
    }

    func testAnAnswerDrawsItsPartsInOrderAndOnlyThoseItHas() {
        XCTAssertEqual(ChatMessageParts.of(answer { _ in }), [.answer])

        let full = answer {
            $0.work = .with { $0.label = "Looked in Calendar" }
            $0.items = [Centraid_Core_V1_RoomChatItem()]
            $0.replyChips = [.with { $0.selectorID = "chip/1" }]
            $0.ended = .with { $0.label = "Stopped" }
            $0.actions = [.with { $0.selectorID = "copy" }]
        }
        XCTAssertEqual(ChatMessageParts.of(full), [.work, .answer, .sources, .replyChips, .ended, .actions])

        let streaming = answer {
            $0.work = .with { $0.label = "Looking in Money…"; $0.running = true }
            $0.text = ""
            $0.streaming = true
            $0.actions = [.with { $0.selectorID = "copy" }]
        }
        XCTAssertEqual(ChatMessageParts.of(streaming), [.work])
    }

    func testAQuestionDrawsABubbleOrTheFieldItIsEditedIn() {
        XCTAssertEqual(ChatMessageParts.of(answer { $0.mine = true }), [.question])
        let versions = answer {
            $0.mine = true
            $0.versions = .with { $0.label = "2 / 2" }
        }
        XCTAssertEqual(ChatMessageParts.of(versions), [.question, .versions])
        let editing = answer {
            $0.mine = true
            $0.edit = .with { $0.textSelectorID = "field/edit" }
        }
        XCTAssertEqual(ChatMessageParts.of(editing), [.editField])
    }

    func testAChangeIsACardWhileWaitingAndReceiptsOnceSettled() {
        func change(_ state: Centraid_Core_V1_RoomChatChangeState, receipt: String = "") -> Centraid_Core_V1_RoomChatChange {
            .with {
                $0.state = state
                $0.steps = [.with { $0.receipt = receipt }]
            }
        }
        XCTAssertEqual(ChatChangeDraw.of(change(.proposed)), .card)
        XCTAssertEqual(ChatChangeDraw.of(change(.needsInput)), .card)
        XCTAssertEqual(ChatChangeDraw.of(change(.done, receipt: "Reminder added")), .receipts)
        XCTAssertEqual(ChatChangeDraw.of(change(.undone, receipt: "Undone")), .receipts)
        XCTAssertEqual(ChatChangeDraw.of(change(.done)), .nothing)
        XCTAssertEqual(ChatChangeDraw.of(change(.dismissed, receipt: "Not saved")), .nothing)

        let settled = answer {
            $0.text = ""
            $0.change = change(.done, receipt: "Reminder added")
        }
        XCTAssertEqual(ChatMessageParts.of(settled), [.change])
    }

    func testTheLongPressMenuReadsCopySelectReadAloudThenEditOrTryAgainThenShare() {
        let menu = answer {
            $0.menu = [
                .with { $0.selectorID = "menu/copy" },
                .with { $0.selectorID = "menu/retry" },
            ]
            $0.selectTextLabel = "Select text"
            $0.readAloudLabel = "Read aloud"
            $0.shareLabel = "Share"
        }
        XCTAssertEqual(
            ChatMenu.entries(menu),
            [.core("menu/copy"), .selectText, .readAloud, .core("menu/retry"), .share]
        )

        let question = answer {
            $0.mine = true
            $0.menu = [
                .with { $0.selectorID = "menu/copy" },
                .with { $0.selectorID = "menu/edit" },
            ]
            $0.selectTextLabel = "Select text"
            $0.shareLabel = "Share"
        }
        XCTAssertEqual(ChatMenu.entries(question), [.core("menu/copy"), .selectText, .core("menu/edit"), .share])

        XCTAssertEqual(ChatMenu.entries(answer { $0.text = "" }), [])
    }

    func testTheSendKeyIsFaintEmptyFilledWithWordsAndStopWhileStreaming() {
        func key(streaming: Bool = false, empty: Bool, attachment: Bool = false, enabled: Bool = true) -> ChatSendKey {
            ChatSendKey.of(streaming: streaming, draftIsEmpty: empty, hasAttachment: attachment, enabled: enabled)
        }
        XCTAssertEqual(key(empty: true), .faint)
        XCTAssertEqual(key(empty: false), .ready)
        XCTAssertEqual(key(empty: true, attachment: true), .ready)
        XCTAssertEqual(key(empty: false, enabled: false), .faint)
        XCTAssertEqual(key(streaming: true, empty: false), .stop)
        XCTAssertEqual(key(streaming: true, empty: true), .stop)
    }

    func testTheBandGivesWayToTheKeyboardOnlyInTheChat() {
        XCTAssertTrue(ChatBand.shown(hasBand: true, isChat: true, keyboardUp: false))
        XCTAssertFalse(ChatBand.shown(hasBand: true, isChat: true, keyboardUp: true))
        XCTAssertTrue(ChatBand.shown(hasBand: true, isChat: false, keyboardUp: true))
        XCTAssertFalse(ChatBand.shown(hasBand: false, isChat: true, keyboardUp: false))
    }

    func testAnAnswerGrowingFollowsTheBottomOnlyForAReaderAlreadyThere() {
        XCTAssertTrue(ChatThreadScroll.followsBottom(atBottom: true, held: false, streaming: true))
        XCTAssertFalse(ChatThreadScroll.followsBottom(atBottom: false, held: false, streaming: true))
        XCTAssertFalse(ChatThreadScroll.followsBottom(atBottom: true, held: false, streaming: false))
        XCTAssertFalse(ChatThreadScroll.followsBottom(atBottom: true, held: true, streaming: true))

        let messages = [
            answer { $0.key = "q1"; $0.mine = true },
            answer { $0.key = "a1" },
            answer { $0.key = "q2"; $0.mine = true },
            answer { $0.key = "a2" },
        ]
        XCTAssertEqual(ChatThreadScroll.lastQuestionKey(messages), "q2")
        XCTAssertNil(ChatThreadScroll.lastQuestionKey([messages[1]]))
    }

    @MainActor
    func testADictationThatCannotStartReportsTheFailure() async {
        let dictation = ChatDictation(authorize: { false })
        let failed = expectation(description: "the failure is reported")
        dictation.start(onText: { _ in }, onFailure: { failed.fulfill() })
        await fulfillment(of: [failed], timeout: 2)
        XCTAssertFalse(dictation.listening)
    }

    func testAFieldDrawnAgainResumesAfterTheCoresCountAndOnlyATakenSendEmptiesIt() {
        var sync = RoomTextSync()
        XCTAssertEqual(ChatDraft.appear(remote: "half a thought", acceptedSeq: 9, sync: &sync), "half a thought")
        XCTAssertEqual(sync.nextSeq(), 10)

        XCTAssertEqual(ChatDraft.afterSend(draft: "half a thought", streaming: false), "")
        XCTAssertEqual(ChatDraft.afterSend(draft: "half a thought", streaming: true), "half a thought")

        var afterClear = RoomTextSync()
        let typed = afterClear.nextSeq()
        _ = afterClear.nextSeq()
        XCTAssertFalse(
            afterClear.shouldAdopt(remoteValue: "half a thought", acceptedSeq: typed, localText: ""),
            "an echo of the typed text that arrives after the send never refills the cleared field"
        )
    }

    func testASetupCardDrawsAChoiceSideBySideAndLowStorageAsOneOutlinedKey() {
        XCTAssertEqual(ChatSetupKeys.of(phase: .askMobileData, actions: 2), .choice)
        XCTAssertEqual(ChatSetupKeys.of(phase: .askMobileData, actions: 1), .stacked)
        XCTAssertEqual(ChatSetupKeys.of(phase: .lowStorage, actions: 1), .outlinedOnly)
        XCTAssertEqual(ChatSetupKeys.of(phase: .offer, actions: 2), .stacked)
    }
}
