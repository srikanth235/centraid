import LocalAuthentication
import Security
import SwiftUI
import XCTest

@testable import CentraidApp

@MainActor final class LockerFillTests: XCTestCase {
    private let keys = LockerFillKeys(service: "org.centraid.locker-fill.test", group: LockerFillStore.keychainGroup)
    private var folder = URL(fileURLWithPath: NSTemporaryDirectory())

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        VaultFileProtection.secure(fill: folder)
        keys.delete()
    }

    override func tearDown() async throws {
        keys.delete()
        try? FileManager.default.removeItem(at: folder)
    }

    private func say(_ core: FillTestCore, fills: Bool) async {
        let fill = LockerFill(core: core, folder: folder, keys: keys) { fills }
        fill.say()
        await fill.saying?.value
    }

    func testAKeyIsMadeWhenTheCoreAsksForOneAndSaidAgain() async {
        let core = FillTestCore([.newKey, .kept, .newKey, .kept])
        await say(core, fills: true)
        let first = await core.said
        XCTAssertEqual(first.map(\.key.count), [0, 32])
        XCTAssertEqual(first.map(\.off), [false, false])
        XCTAssertEqual(keys.own(), first[1].key)

        await say(core, fills: true)
        let after = await core.said
        XCTAssertEqual(after[2].key, first[1].key)
        XCTAssertNotEqual(after[3].key, first[1].key, "a key the core would not take is never kept")
        XCTAssertEqual(keys.own(), after[3].key)
    }

    func testTurningFillingOffDeletesTheKey() async {
        XCTAssertTrue(keys.mint())
        let core = FillTestCore([.off])
        await say(core, fills: false)
        let said = await core.said
        XCTAssertEqual(said.map(\.off), [true])
        XCTAssertEqual(said.first?.key.count, 32, "what waits beside the copy is written with it first")
        XCTAssertNil(keys.own())
        XCTAssertFalse(keys.hasShared())
    }

    func testAnUnansweredCoreLeavesTheKeyAlone() async {
        XCTAssertTrue(keys.mint())
        let key = keys.own()
        await say(FillTestCore([]), fills: true)
        XCTAssertEqual(keys.own(), key)
    }

    func testAKeyIsOnThisPhoneAloneAndTheAppsOwnIsOutOfTheExtensionsReach() throws {
        XCTAssertTrue(keys.mint())
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: keys.service,
            kSecAttrAccount as String: "app-key",
            kSecAttrSynchronizable as String: kSecAttrSynchronizableAny,
            kSecReturnAttributes as String: true,
        ]
        var found: CFTypeRef?
        XCTAssertEqual(SecItemCopyMatching(query as CFDictionary, &found), errSecSuccess)
        let entry = try XCTUnwrap(found as? [String: Any])
        XCTAssertEqual(
            entry[kSecAttrAccessible as String] as? String,
            kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly as String
        )
        XCTAssertNotEqual(entry[kSecAttrSynchronizable as String] as? Bool, true)
        XCTAssertNotEqual(entry[kSecAttrAccessGroup as String] as? String, LockerFillStore.keychainGroup)

        query[kSecAttrAccessGroup as String] = LockerFillStore.keychainGroup
        XCTAssertEqual(SecItemCopyMatching(query as CFDictionary, nil), errSecItemNotFound)
    }

    /// iOS drops the shared entry with the phone's passcode; the app puts it back once there is one again.
    func testALostSharedKeyIsPutBackFromTheAppsOwn() throws {
        XCTAssertTrue(keys.mint())
        try XCTSkipUnless(keys.hasShared(), "this phone has no passcode, so it takes no entry that needs one")
        let key = keys.own()
        SecItemDelete(LockerFillStore.sharedKey(service: keys.service, group: keys.group) as CFDictionary)
        XCTAssertFalse(keys.hasShared())
        XCTAssertEqual(keys.current(), key)
        XCTAssertTrue(keys.hasShared())
    }

    func testTheFolderStaysOutOfEveryBackup() throws {
        let copy = folder.appendingPathComponent("copy")
        try Data("sealed".utf8).write(to: copy)
        VaultFileProtection.secure(fill: folder)
        for url in [folder, copy] {
            XCTAssertEqual(try url.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup, true)
        }
    }

    func testAWallAsksForTheOwnerOnceAsItAppears() {
        var wall = Centraid_Core_V1_RoomWall()
        wall.title = "Locker is locked"
        wall.unlock = .with { $0.selectorID = "unlock"; $0.label = "Unlock" }
        func taps(_ wall: Centraid_Core_V1_RoomWall) -> [String] {
            var tapped: [String] = []
            let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 600))
            window.rootViewController = UIHostingController(rootView: RoomWallBlock(wall: wall) { tapped.append($0) })
            window.isHidden = false
            window.layoutIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.2))
            window.isHidden = true
            return tapped
        }
        XCTAssertEqual(taps(wall), [])
        wall.askNow = true
        XCTAssertEqual(taps(wall), ["unlock"])
    }
}

/// What is inside the built extension: no way to a vault, to the recovery seed or to the network.
final class LockerFillExtensionTests: XCTestCase {
    private func binaries() throws -> [Data] {
        let plugIns = try XCTUnwrap(Bundle.main.builtInPlugInsURL)
        let extensionURL = plugIns.appendingPathComponent("CentraidFill.appex", isDirectory: true)
        let files = try FileManager.default.contentsOfDirectory(at: extensionURL, includingPropertiesForKeys: nil)
        let machO = files.compactMap { try? Data(contentsOf: $0, options: .mappedIfSafe) }
            .filter { [Data([0xcf, 0xfa, 0xed, 0xfe]), Data([0xca, 0xfe, 0xba, 0xbe])].contains($0.prefix(4)) }
        XCTAssertFalse(machO.isEmpty)
        return machO
    }

    private func entitlements(_ binaries: [Data]) -> [[String: Any]] {
        binaries.flatMap { binary -> [[String: Any]] in
            var found: [[String: Any]] = []
            var from = binary.startIndex
            while let start = binary.range(of: Data("<?xml".utf8), in: from..<binary.endIndex),
                  let end = binary.range(of: Data("</plist>".utf8), in: start.upperBound..<binary.endIndex) {
                let plist = binary[start.lowerBound..<end.upperBound]
                let read = try? PropertyListSerialization.propertyList(from: Data(plist), format: nil)
                if let read = read as? [String: Any], read["keychain-access-groups"] != nil { found.append(read) }
                from = end.upperBound
            }
            return found
        }
    }

    func testTheExtensionCanReachOneKeychainGroupAndItIsNotTheSeeds() throws {
        let entitled = entitlements(try binaries())
        XCTAssertFalse(entitled.isEmpty)
        for entitlements in entitled {
            let groups = try XCTUnwrap(entitlements["keychain-access-groups"] as? [String])
            XCTAssertEqual(groups, [try XCTUnwrap(LockerFillStore.keychainGroup)])
        }

        let key = "locker-fill-test"
        var write = Centraid_Core_V1_SecretOp()
        write.store = .device
        write.key = key
        write.op = .set
        write.value = Data("made up".utf8)
        var remove = write
        remove.op = .delete
        XCTAssertTrue(SecretStores.run(.with { $0.ops = [write] }).answers.allSatisfy(\.ok))
        defer { _ = SecretStores.run(.with { $0.ops = [remove] }) }
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrAccount as String: "centraid.v1." + key,
            kSecReturnAttributes as String: true,
        ]
        var found: CFTypeRef?
        XCTAssertEqual(SecItemCopyMatching(query as CFDictionary, &found), errSecSuccess)
        let group = (found as? [String: Any])?[kSecAttrAccessGroup as String] as? String
        XCTAssertNotNil(group)
        XCTAssertNotEqual(group, LockerFillStore.keychainGroup)
    }

    func testTheExtensionHoldsNoCoreNoNetworkAndNoNameOfTheSeedsEntry() throws {
        let binaries = try binaries()
        func names(_ word: String) -> Bool { binaries.contains { $0.range(of: Data(word.utf8)) != nil } }
        XCTAssertTrue(names("centraid_fill_open"), "the extension is not the one these names were looked for in")
        let absent = ["centraid_open", "centraid.v1.", "recovery-seed", "recovery-words", "vault-seed", "reqwest", "tokio"]
        for word in absent {
            XCTAssertFalse(names(word), word)
        }
    }
}

private actor FillTestCore: ScreenCore {
    nonisolated let updates = AsyncStream<Centraid_Core_V1_ScreenUpdate> { $0.finish() }
    private var answers: [Centraid_Core_V1_LockerFillCopied]
    private(set) var said: [Centraid_Core_V1_LockerFillCopy] = []

    init(_ answers: [Centraid_Core_V1_LockerFillCopied]) { self.answers = answers }

    func call(_ request: Centraid_Core_V1_Request) async throws -> Centraid_Core_V1_Response {
        guard case .lockerFill(let fill)? = request.kind, case .copy(let copy)? = fill.kind else { return .init() }
        said.append(copy)
        var answer = Centraid_Core_V1_LockerFillResponse()
        if !answers.isEmpty { answer.copied = answers.removeFirst() }
        return .with { $0.kind = .lockerFill(answer) }
    }

    func call(_ request: Centraid_Core_V1_Request, lane: Core.Lane) async throws -> Centraid_Core_V1_Response {
        try await call(request)
    }
}
