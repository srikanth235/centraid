import Foundation
import Security
import XCTest

@testable import CentraidApp

final class SecretReadTests: XCTestCase {
    @MainActor
    func testKeychainWorkRunsOffTheMainThread() async {
        let onMainThread = await SecretStores.serialized { Thread.isMainThread }
        XCTAssertFalse(onMainThread)
    }

    func testListingDistinguishesMissingLockedAndDamagedItems() {
        func list(_ status: OSStatus, _ items: [[String: Any]]? = nil) -> Centraid_Core_V1_SecretAnswer {
            SecretStores.answerForList(status: status, items: items, strip: "device.", prefix: "")
        }
        XCTAssertTrue(list(errSecItemNotFound).ok)
        XCTAssertFalse(list(errSecInteractionNotAllowed).ok)
        XCTAssertFalse(list(errSecAuthFailed).ok)
        XCTAssertFalse(list(errSecUserCanceled).ok)
        XCTAssertFalse(list(errSecSuccess).ok)
        let item: [String: Any] = [kSecAttrAccount as String: "device.key", kSecValueData as String: Data("value".utf8)]
        XCTAssertEqual(list(errSecSuccess, [item]).entries.first?.key, "key")
        let malformed = list(errSecSuccess, [item, [:]])
        XCTAssertFalse(malformed.ok)
        XCTAssertTrue(malformed.entries.isEmpty)
    }

    func testReplacementOnlyAddsWhenTheItemIsMissing() {
        for status in [errSecSuccess, errSecInteractionNotAllowed, errSecAuthFailed, errSecItemNotFound] {
            var added = false
            let result = SecretStores.upsert([:], value: Data("value".utf8),
                access: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
                update: { _, _ in status }, add: { _ in added = true; return errSecSuccess })
            XCTAssertEqual(added, status == errSecItemNotFound)
            XCTAssertEqual(result, added ? errSecSuccess : status)
        }
    }

    func testUnavailableKeychainIsNotAnAbsentReceipt() {
        for status in [errSecInteractionNotAllowed, errSecAuthFailed, errSecDecode] {
            let answer = SecretStores.answerForRead(status: status, data: nil)
            XCTAssertFalse(answer.ok)
            XCTAssertFalse(answer.found)
            XCTAssertTrue(answer.value.isEmpty)
        }
    }

    func testMissingAndFoundValuesRemainDistinctSuccessfulReads() {
        let missing = SecretStores.answerForRead(status: errSecItemNotFound, data: nil)
        XCTAssertTrue(missing.ok)
        XCTAssertFalse(missing.found)
        let value = Data("receipt metadata".utf8)
        let present = SecretStores.answerForRead(status: errSecSuccess, data: value)
        XCTAssertTrue(present.ok)
        XCTAssertTrue(present.found)
        XCTAssertEqual(present.value, value)
    }

    func testASecretMustContainValidText() {
        let invalid: [Data?] = [nil, Data(), Data([0xff])]
        for value in invalid {
            XCTAssertFalse(SecretStores.answerForRead(status: errSecSuccess, data: value).ok)
        }
    }
}
