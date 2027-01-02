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

    @MainActor func testOnlyChatTrashLeavesTheCompactBar() {
        XCTAssertTrue(RoomView.compactChatPage("chat/settings"))
        XCTAssertFalse(RoomView.compactChatPage("chat/trash"))
        XCTAssertFalse(RoomView.compactChatPage("notes/trash"))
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
            let message = Self.message(with: fields)
            XCTAssertEqual(ChatMessageParts.of(message).map(\.rawValue), fixture.parts, String(describing: fields))
        }
    }

    private static func message(with fields: Set<String>) -> Centraid_Core_V1_RoomChatMessage {
        var message = Centraid_Core_V1_RoomChatMessage()
        message.mine = fields.contains("mine")
        message.streaming = fields.contains("streaming")
        if fields.contains("looking") { message.looking = "Looking in Money…" }
        if fields.contains("parts") { message.parts = [.init()] }
        if fields.contains("edit") { message.edit = .init() }
        if fields.contains("versions") { message.versions = .init() }
        if fields.contains("chips") { message.chips = [.with { $0.label = "Cut short" }] }
        if fields.contains("items") { message.items = [.init()] }
        if fields.contains("change") { message.change = .init() }
        if fields.contains("ended") { message.ended = .init() }
        var reply = Centraid_Core_V1_RoomChatReply()
        if fields.contains("lead") { reply.lead = .init() }
        if fields.contains("graph") { reply.graph = .init() }
        if fields.contains("rows") { reply.rows = [.init()] }
        if fields.contains("photos") { reply.photos = .init() }
        if fields.contains("faces") { reply.faces = [.init()] }
        if fields.contains("more") { reply.more = .init() }
        if fields.contains("add") { reply.add = .init() }
        if fields.contains("source") { reply.source = .init() }
        if fields.contains("note") { reply.note = "A general answer." }
        if fields.contains("buttons") { reply.buttons = [.init()] }
        if reply != .init() { message.reply = reply }
        return message
    }

    func testTheFirstPhotoIsLargeAndNoneLeavesAHole() {
        let layouts = (1...6).map(ChatPhotoLayout.init(count:))
        XCTAssertEqual(layouts.map(\.beside), [0, 1, 2, 2, 2, 2])
        XCTAssertEqual(layouts.map(\.under), [0, 0, 0, 1, 2, 3])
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
        XCTAssertFalse(ChatThreadScroll.offersLatest(hidden: 200, viewport: 600))
        XCTAssertTrue(ChatThreadScroll.offersLatest(hidden: 201, viewport: 600))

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

    func testASetupCardDrawsAChoiceSideBySideAndLowStorageAsOneOutlinedKey() {
        XCTAssertEqual(ChatSetupKeys.of(phase: .askMobileData, actions: 2), .choice)
        XCTAssertEqual(ChatSetupKeys.of(phase: .askMobileData, actions: 1), .stacked)
        XCTAssertEqual(ChatSetupKeys.of(phase: .lowStorage, actions: 1), .outlinedOnly)
        XCTAssertEqual(ChatSetupKeys.of(phase: .offer, actions: 2), .stacked)
    }
}
