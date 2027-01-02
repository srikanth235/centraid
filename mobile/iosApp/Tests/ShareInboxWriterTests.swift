import Foundation
import Security
import XCTest
@testable import CentraidApp

final class ShareInboxWriterTests: XCTestCase {
    private func makeTempDir() throws -> URL {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("centraid-share-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        return dir
    }

    func testShareBatchCountsOnlyCommittedBytesAndKeepsGoodItemsAfterRefusal() throws {
        let inbox = try makeTempDir()
        let file = inbox.appendingPathComponent("item")
        try Data([1, 2, 3]).write(to: file)
        var writer = ShareInboxWriter(inboxDirectory: inbox, byteLimit: 5)
        let first = try writer.writeFile(at: file, utiOrMime: "image/png")
        writer.record(first)
        XCTAssertEqual(writer.remainingBytes, 2)
        XCTAssertThrowsError(try writer.writeFile(at: file, utiOrMime: "image/png"))
        XCTAssertThrowsError(try writer.writeData(Data([4, 5, 6]), kind: .file, utiOrMime: "image/png"))
        let url = try XCTUnwrap(URL(string: "https://centraid.org"))
        XCTAssertThrowsError(try writer.writeURL(url))
        XCTAssertThrowsError(try writer.writeText("abc"))
        let last = try writer.writeText("ok")
        writer.record(last)
        XCTAssertEqual(writer.remainingBytes, 0)
        XCTAssertEqual(writer.savedCount, 2)
        XCTAssertTrue(FileManager.default.fileExists(atPath: first.directory.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: last.directory.path))
    }

    func testRetryReadsCurrentSizeWhenProviderReusesAFileURL() throws {
        let dir = try makeTempDir()
        let source = dir.appendingPathComponent("updated.bin")
        var writer = ShareInboxWriter(inboxDirectory: dir.appendingPathComponent("inbox"), byteLimit: 3)
        try Data([1, 2, 3, 4]).write(to: source)
        XCTAssertEqual(try source.resourceValues(forKeys: [.fileSizeKey]).fileSize, 4)
        XCTAssertThrowsError(try writer.writeFile(at: source, utiOrMime: "public.data")) {
            XCTAssertEqual($0 as? ShareInboxWriter.Failure, .payloadTooLarge)
        }
        XCTAssertEqual(writer.remainingBytes, 3)

        let update = Data([5, 6, 7])
        try update.write(to: source, options: .atomic)
        let item = try writer.writeFile(at: source, utiOrMime: "public.data")
        writer.record(item)
        XCTAssertEqual(try Data(contentsOf: item.directory.appendingPathComponent("payload")), update)
        XCTAssertEqual(writer.savedCount, 1)
        XCTAssertEqual(writer.remainingBytes, 0)
    }

    func testWriteTextAndURLFollowD2ManifestContract() throws {
        let inbox = try makeTempDir()
        let writer = ShareInboxWriter(inboxDirectory: inbox)
        XCTAssertFalse(ShareInboxWriter.hasPendingItems(in: inbox))

        let textItem = try writer.writeText(
            "Remember the groceries",
            name: "Quick note",
            fromApp: "Notes",
            receivedAtMs: 1_732_680_000_000,
            uuid: "01930000-0000-7000-8000-000000000001"
        )
        XCTAssertTrue(ShareInboxWriter.hasPendingItems(in: inbox))

        let payloadData = try Data(contentsOf: textItem.directory.appendingPathComponent("payload"))
        XCTAssertEqual(String(data: payloadData, encoding: .utf8), "Remember the groceries")

        let manifestData = try Data(contentsOf: textItem.directory.appendingPathComponent("manifest.json"))
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: manifestData) as? [String: Any])
        XCTAssertEqual(json["v"] as? Int, 1)
        XCTAssertEqual(json["type"] as? String, "text")
        XCTAssertEqual(json["uti_or_mime"] as? String, "public.plain-text")
        XCTAssertEqual(json["name"] as? String, "Quick note")
        XCTAssertEqual(json["from_app"] as? String, "Notes")
        XCTAssertEqual(json["received_at"] as? Int64, 1_732_680_000_000)

        let url = try XCTUnwrap(URL(string: "https://example.org/recipe"))
        let urlItem = try writer.writeURL(
            url,
            fromApp: "Safari",
            receivedAtMs: 1_732_680_001_000,
            uuid: "01930000-0000-7000-8000-000000000002"
        )
        let urlPayload = try Data(contentsOf: urlItem.directory.appendingPathComponent("payload"))
        XCTAssertEqual(String(data: urlPayload, encoding: .utf8), "https://example.org/recipe")
        XCTAssertEqual(urlItem.manifest.type, .url)
        XCTAssertEqual(urlItem.manifest.utiOrMime, "public.url")
    }

    func testWriteFileCopiesPayloadAtomicallyAndRejectsBadInputs() throws {
        let dir = try makeTempDir()
        let inbox = dir.appendingPathComponent("share-inbox", isDirectory: true)
        let source = dir.appendingPathComponent("receipt.pdf")
        let bytes = Data([0x25, 0x50, 0x44, 0x46, 0x2D])
        try bytes.write(to: source)

        let writer = ShareInboxWriter(inboxDirectory: inbox)
        let item = try writer.writeFile(
            at: source,
            utiOrMime: "application/pdf",
            fromApp: "Files",
            receivedAtMs: 1_732_680_002_000,
            uuid: "01930000-0000-7000-8000-000000000003"
        )
        XCTAssertEqual(item.manifest.type, .file)
        XCTAssertEqual(item.manifest.name, "receipt.pdf")
        XCTAssertEqual(try Data(contentsOf: item.directory.appendingPathComponent("payload")), bytes)

        XCTAssertThrowsError(try writer.writeText("", uuid: "01930000-0000-7000-8000-000000000004"))
        XCTAssertThrowsError(try writer.writeText("hi", uuid: "../escape"))
        XCTAssertThrowsError(try writer.writeText("hi", uuid: ".hidden"))
    }

    func testInterruptedShareRemovesPartialCopyAndKeepsCommittedItems() throws {
        let dir = try makeTempDir()
        let writer = ShareInboxWriter(inboxDirectory: dir.appendingPathComponent("inbox"))
        let previous = try writer.writeText("keep")
        let source = dir.appendingPathComponent("large.bin")
        try Data(repeating: 1, count: 2 << 20).write(to: source)
        let partial = writer.inboxDirectory.appendingPathComponent(".staging-interrupted/payload")
        XCTAssertThrowsError(try writer.writeFile(
            at: source, utiOrMime: "application/octet-stream", uuid: "interrupted",
            checkCancellation: {
                if let attrs = try? FileManager.default.attributesOfItem(atPath: partial.path),
                   let size = attrs[.size] as? NSNumber, size.intValue > 0 {
                    throw CancellationError()
                }
            }
        )) { XCTAssertTrue($0 is CancellationError) }
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: writer.inboxDirectory.path), [previous.uuid])
    }

    func testInboxDrainSweepsOnlyDayOldStagingDirectories() throws {
        let inbox = try makeTempDir()
        let old = inbox.appendingPathComponent(".staging-old", isDirectory: true)
        let fresh = inbox.appendingPathComponent(".staging-fresh", isDirectory: true)
        try FileManager.default.createDirectory(at: old, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: fresh, withIntermediateDirectories: true)
        let now = Date()
        try FileManager.default.setAttributes(
            [.modificationDate: now.addingTimeInterval(-ShareInboxWriter.abandonedStagingAge - 1)],
            ofItemAtPath: old.path
        )

        XCTAssertFalse(ShareInboxWriter.hasPendingItems(in: inbox))
        XCTAssertFalse(FileManager.default.fileExists(atPath: old.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: fresh.path))
    }

    @MainActor
    func testNotificationOutboxWritesVersionedD7Envelope() async throws {
        let dir = try makeTempDir()
        let store = NotificationOutboxStore(fileURL: dir.appendingPathComponent("outbox.json"))

        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        let added = await NotificationOutbox.add(
            notificationID: "alert|rem1|2026-11-27T09:00",
            verb: Centraid_Core_V1_NotificationVerb.done.rawValue,
            entityID: "task-123",
            ownerVaultId: "vault-a",
            atMs: nowMs,
            store: store
        )
        let press = try XCTUnwrap(added)

        let raw = try Data(contentsOf: store.fileURL)
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: raw) as? [String: Any])
        XCTAssertEqual(json["v"] as? Int, 1)
        let items = try XCTUnwrap(json["items"] as? [[String: Any]])
        XCTAssertEqual(items.count, 1)
        XCTAssertEqual(items[0]["id"] as? String, press.pressID)
        XCTAssertEqual(items[0]["action"] as? String, "done")
        XCTAssertEqual(items[0]["entity"] as? String, "task-123")
        XCTAssertEqual(items[0]["key"] as? String, press.pressID)
        XCTAssertEqual(items[0]["owner_vault_id"] as? String, "vault-a")

        let loaded = await NotificationOutbox.pending(store: store)
        let pending = try XCTUnwrap(loaded)
        XCTAssertEqual(pending.count, 1)
        XCTAssertEqual(pending[0].proto()?.verb, .done)
        XCTAssertEqual(pending[0].proto()?.entityID, "task-123")
        XCTAssertEqual(pending[0].proto()?.ownerVaultID, "vault-a")

        await NotificationOutbox.remove(press.pressID, store: store)
        let remaining = await NotificationOutbox.pending(store: store)
        XCTAssertEqual(remaining, [])
    }

    @MainActor
    func testOutboxExpiresOldPressesAndCapsRetainedEntries() async throws {
        let dir = try makeTempDir()
        let store = NotificationOutboxStore(fileURL: dir.appendingPathComponent("outbox.json"))
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        let old = NotificationOutbox.Press(
            pressID: "expired", notificationID: "expired", verb: 1,
            atMs: now - NotificationOutbox.retentionMilliseconds - 1
        )
        let recent = (0...NotificationOutbox.maximumPending).map { index in
            NotificationOutbox.Press(
                pressID: "press-\(index)", notificationID: "notification-\(index)", verb: 1,
                atMs: now - Int64(NotificationOutbox.maximumPending - index)
            )
        }
        XCTAssertTrue(store.write([old] + recent))
        let loaded = await NotificationOutbox.pending(store: store, nowMs: now)
        let pending = try XCTUnwrap(loaded)
        XCTAssertEqual(pending.count, NotificationOutbox.maximumPending)
        XCTAssertFalse(pending.contains(where: { $0.pressID == "expired" }))
        XCTAssertFalse(pending.contains(where: { $0.pressID == "press-0" }))
    }

    @MainActor
    func testOutboxRetainsFutureSkewedPressesOnClockRollback() async throws {
        let dir = try makeTempDir()
        let store = NotificationOutboxStore(fileURL: dir.appendingPathComponent("outbox.json"))
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        let futurePress = NotificationOutbox.Press(
            pressID: "future-press",
            notificationID: "alert-1",
            verb: Centraid_Core_V1_NotificationVerb.done.rawValue,
            atMs: now + 600_000
        )
        XCTAssertTrue(store.write([futurePress]))

        let loaded = await NotificationOutbox.pending(store: store, nowMs: now)
        let pending = try XCTUnwrap(loaded)
        XCTAssertEqual(pending.map(\.pressID), ["future-press"])
        XCTAssertEqual(store.read()?.map(\.pressID), ["future-press"])
    }

    func testShareInboxEnforcesTextURLAndFileSizeCaps() throws {
        let dir = try makeTempDir()
        let inbox = dir.appendingPathComponent("share-inbox", isDirectory: true)
        let writer = ShareInboxWriter(inboxDirectory: inbox)

        let oversizedText = String(repeating: "a", count: ShareInboxWriter.maxTextBytes + 1)
        XCTAssertThrowsError(try writer.writeText(oversizedText, uuid: "01930000-0000-7000-8000-000000000010")) { error in
            XCTAssertEqual(error as? ShareInboxWriter.Failure, .payloadTooLarge)
        }

        let oversizedURL = try XCTUnwrap(URL(string: "https://example.org/" + String(repeating: "b", count: ShareInboxWriter.maxTextBytes)))
        XCTAssertThrowsError(try writer.writeURL(oversizedURL, uuid: "01930000-0000-7000-8000-000000000011")) { error in
            XCTAssertEqual(error as? ShareInboxWriter.Failure, .payloadTooLarge)
        }

        let source = dir.appendingPathComponent("large.bin")
        try Data(repeating: 0x42, count: 64).write(to: source)
        XCTAssertThrowsError(try writer.writeFile(
            at: source,
            utiOrMime: "application/octet-stream",
            uuid: "01930000-0000-7000-8000-000000000012",
            maxBytes: 32
        )) { error in
            XCTAssertEqual(error as? ShareInboxWriter.Failure, .payloadTooLarge)
        }
        XCTAssertFalse(ShareInboxWriter.hasPendingItems(in: inbox))
    }

    @MainActor
    func testKeychainReadPropagatesOSErrorsInsteadOfMaskingAsNotFound() {
        if case let .keychain(missing) = ScreenStore.keychainReadOutcome(
            status: errSecItemNotFound,
            data: nil
        ) {
            XCTAssertFalse(missing.found)
        } else {
            XCTFail("expected .keychain(found: false) for errSecItemNotFound")
        }

        if case let .failed(locked) = ScreenStore.keychainReadOutcome(
            status: errSecInteractionNotAllowed,
            data: nil
        ) {
            XCTAssertEqual(locked.reason, EffectReason.unavailable)
        } else {
            XCTFail("expected .failed for errSecInteractionNotAllowed")
        }

        if case let .failed(other) = ScreenStore.keychainReadOutcome(
            status: errSecAuthFailed,
            data: nil
        ) {
            XCTAssertEqual(other.reason, EffectReason.unreadable)
        } else {
            XCTFail("expected .failed for errSecAuthFailed")
        }
    }

    @MainActor
    func testOutboxAddReportsAtomicWriteFailure() async throws {
        let dir = try makeTempDir()
        let fileURL = dir.appendingPathComponent("outbox-as-directory", isDirectory: true)
        try FileManager.default.createDirectory(at: fileURL, withIntermediateDirectories: true)
        let store = NotificationOutboxStore(fileURL: fileURL)
        XCTAssertFalse(store.write([]))

        let added = await NotificationOutbox.add(
            notificationID: "alert",
            verb: Centraid_Core_V1_NotificationVerb.done.rawValue,
            store: store
        )
        XCTAssertNil(added)
    }

    @MainActor
    func testOutboxPreservesUnreadableFilesAndSerializesRecovery() async throws {
        let store = NotificationOutboxStore(fileURL: try makeTempDir().appendingPathComponent("outbox.json"))
        for bytes in [Data("broken".utf8), Data(#"{"v":2,"items":[]}"#.utf8)] {
            try bytes.write(to: store.fileURL)
            let added = await NotificationOutbox.add(notificationID: "test", verb: 1, store: store)
            XCTAssertNil(added)
            await NotificationOutbox.remove("test", store: store)
            let pending = await NotificationOutbox.pending(store: store)
            XCTAssertNil(pending)
            XCTAssertEqual(try Data(contentsOf: store.fileURL), bytes)
        }

        XCTAssertTrue(store.write([]))
        async let first = NotificationOutbox.add(notificationID: "a", verb: 1, store: store)
        async let second = NotificationOutbox.add(notificationID: "b", verb: 1, store: store)
        let added = await [first, second]
        XCTAssertEqual(added.compactMap { $0 }.count, 2)
        XCTAssertEqual(store.read()?.map(\.notificationID).sorted(), ["a", "b"])
    }

    func testOutboxRoundTripsDistinctOwners() throws {
        let dir = try makeTempDir()
        let store = NotificationOutboxStore(fileURL: dir.appendingPathComponent("outbox.json"))
        let old = NotificationOutbox.Press(
            pressID: "first", notificationID: "first-alert",
            verb: Centraid_Core_V1_NotificationVerb.done.rawValue, ownerVaultId: "vault-a"
        )
        let bound = NotificationOutbox.Press(
            pressID: "new-press",
            notificationID: "new-alert",
            verb: Centraid_Core_V1_NotificationVerb.done.rawValue,
            entityID: "same-id",
            ownerVaultId: "vault-b"
        )
        store.write([old, bound])
        let roundTrip = try XCTUnwrap(store.read())
        XCTAssertEqual(roundTrip.map(\.ownerVaultId), ["vault-a", "vault-b"])
        XCTAssertEqual(roundTrip[1].proto()?.ownerVaultID, "vault-b")
    }

    #if os(iOS)
    func testNotificationCategoriesCarryTheirSnoozesAndDoneOnlyForTasks() {
        func action(
            _ verb: Centraid_Core_V1_NotificationVerb, _ label: String, _ snooze: String = ""
        ) -> Centraid_Core_V1_NotificationAction {
            var action = Centraid_Core_V1_NotificationAction()
            action.verb = verb
            action.label = label
            action.snooze = snooze
            return action
        }
        let held = ["alert.task", Notifications.eventCategoryID].map { id in
            var category = Centraid_Core_V1_NotificationCategory()
            category.categoryID = id
            category.actions = [
                action(.done, "Done"),
                action(.snooze, "In 10 minutes", "10m"),
                action(.snooze, "Tomorrow morning", "tomorrow"),
            ]
            return category
        }

        let categories = Notifications.notificationCategories(from: held)
        let byID = Dictionary(uniqueKeysWithValues: categories.map { ($0.identifier, $0) })
        XCTAssertEqual(
            byID["alert.task"]?.actions.map(\.identifier),
            [Notifications.doneActionID, "snooze:10m", "snooze:tomorrow"]
        )
        XCTAssertEqual(byID["alert.task"]?.actions.map(\.title), ["Done", "In 10 minutes", "Tomorrow morning"])
        XCTAssertEqual(
            byID[Notifications.eventCategoryID]?.actions.map(\.identifier),
            ["snooze:10m", "snooze:tomorrow"]
        )

        XCTAssertEqual(Notifications.verb(forActionIdentifier: "done"), .done)
        XCTAssertEqual(Notifications.verb(forActionIdentifier: "snooze:tomorrow"), .snooze)
        XCTAssertEqual(Notifications.snooze(forActionIdentifier: "snooze:tomorrow"), "tomorrow")
        XCTAssertEqual(Notifications.snooze(forActionIdentifier: "done"), "")
        XCTAssertEqual(
            Notifications.verb(forActionIdentifier: String(Centraid_Core_V1_NotificationVerb.done.rawValue)),
            .done
        )
    }

    func testASnoozePressKeepsItsAlertAndItsChoice() throws {
        let press = NotificationOutbox.Press(
            pressID: "press-1",
            notificationID: "alert|r1",
            verb: Centraid_Core_V1_NotificationVerb.snooze.rawValue,
            entityID: "event-1",
            reminderID: "reminder-1",
            snooze: "10m",
            atMs: 1,
            ownerVaultId: "vault-a"
        )
        let kept = try JSONDecoder().decode(NotificationOutbox.Press.self, from: JSONEncoder().encode(press))
        XCTAssertEqual(kept, press)
        let proto = try XCTUnwrap(kept.proto())
        XCTAssertEqual(proto.verb, .snooze)
        XCTAssertEqual(proto.reminderID, "reminder-1")
        XCTAssertEqual(proto.snooze, "10m")
    }
    #endif
}
