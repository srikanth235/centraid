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
}
