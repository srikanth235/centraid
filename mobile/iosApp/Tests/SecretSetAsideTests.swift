import Foundation
import Security
import XCTest

@testable import CentraidApp

final class SecretSetAsideTests: XCTestCase {
    private let base = "centraid.test.\(UUID().uuidString)."
    private let pointer = URL.temporaryDirectory.appending(path: "generation-\(UUID().uuidString)")

    private var generations: SecretGenerations { SecretGenerations(pointer: pointer, base: base) }

    override func tearDown() {
        for service in [base, "\(base)1.", "\(base)2."] {
            SecItemDelete([kSecClass: kSecClassGenericPassword, kSecAttrService: service] as CFDictionary)
        }
        try? FileManager.default.removeItem(at: pointer)
        super.tearDown()
    }

    private func run(
        _ kind: Centraid_Core_V1_SecretOp.Op, key: String = "", value: String = "",
        store: Centraid_Core_V1_SecretStore = .device, generations: SecretGenerations? = nil
    ) -> Centraid_Core_V1_SecretAnswer {
        var op = Centraid_Core_V1_SecretOp()
        op.store = store
        op.op = kind
        op.key = key
        op.value = Data(value.utf8)
        var batch = Centraid_Core_V1_SecretBatch()
        batch.ops = [op]
        return SecretStores.run(batch, generations: generations ?? self.generations).answers[0]
    }

    private func damage(_ service: String) {
        let status = SecItemAdd([
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: "centraid.v1.damaged",
            kSecValueData: Data([0xff]),
            kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ] as CFDictionary, nil)
        XCTAssertEqual(status, errSecSuccess)
    }

    private func items(_ service: String) -> Int {
        var found: CFTypeRef?
        let status = SecItemCopyMatching([
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecReturnAttributes: true,
            kSecMatchLimit: kSecMatchLimitAll,
        ] as CFDictionary, &found)
        return status == errSecSuccess ? (found as? [Any])?.count ?? 0 : 0
    }

    func testAReadableStoreIsNotSetAside() {
        XCTAssertTrue(run(.set, key: "root", value: "kept").ok)
        XCTAssertTrue(run(.setAside).ok)
        XCTAssertFalse(FileManager.default.fileExists(atPath: pointer.path))
        XCTAssertEqual(run(.get, key: "root").value, Data("kept".utf8))
    }

    func testAnUnreadableStoreIsSetAsideWithoutDeletingAnythingAndAgainLater() {
        XCTAssertTrue(run(.set, key: "root", value: "first").ok)
        damage(base)
        XCTAssertFalse(run(.list).ok)

        XCTAssertTrue(run(.setAside).ok)
        XCTAssertTrue(run(.list).ok)
        XCTAssertTrue(run(.list).entries.isEmpty)
        XCTAssertTrue(run(.set, key: "root", value: "second").ok)
        XCTAssertEqual(items(base), 2)

        damage("\(base)1.")
        XCTAssertTrue(run(.setAside).ok)
        XCTAssertTrue(run(.list).entries.isEmpty)
        XCTAssertEqual(items(base), 2)
        XCTAssertEqual(items("\(base)1."), 2)
    }

    func testANewStoreKeepsItsItemsOnThisDeviceOnly() throws {
        damage(base)
        XCTAssertTrue(run(.setAside).ok)
        XCTAssertTrue(run(.set, key: "root", value: "second").ok)
        var found: CFTypeRef?
        XCTAssertEqual(SecItemCopyMatching([
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: "\(base)1.",
            kSecReturnAttributes: true,
        ] as CFDictionary, &found), errSecSuccess)
        let item = try XCTUnwrap(found as? [String: Any])
        XCTAssertEqual(
            item[kSecAttrAccessible as String] as? String,
            kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly as String)
        XCTAssertNotEqual((item[kSecAttrSynchronizable as String] as? NSNumber)?.boolValue, true)
    }

    func testASetAsideCutShortLeavesTheOldStoreActive() {
        damage(base)
        var cut = generations
        cut.publish = { _, _ in throw CocoaError(.fileWriteOutOfSpace) }
        XCTAssertFalse(run(.setAside, generations: cut).ok)
        XCTAssertEqual(generations.service(), base)
        XCTAssertFalse(run(.list).ok)
    }

    func testANewStoreThatDoesNotReadIsNotMovedTo() {
        damage(base)
        damage("\(base)1.")
        XCTAssertFalse(run(.setAside).ok)
        XCTAssertEqual(generations.service(), base)
    }

    func testTheSyncedStoreIsNeverSetAside() {
        XCTAssertFalse(run(.setAside, store: .synced).ok)
        XCTAssertFalse(FileManager.default.fileExists(atPath: pointer.path))
    }
}
