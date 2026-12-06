import AuthenticationServices
import LocalAuthentication
import XCTest
@testable import CentraidApp

final class LockerAutofillTests: XCTestCase {
    func testMatchModesEvaluateDomainHostStartsWithExactRegexAndNever() {
        XCTAssertEqual(LockerAutofill.MatchMode(rawMode: nil), .domain)
        XCTAssertEqual(LockerAutofill.MatchMode(rawMode: ""), .domain)
        XCTAssertEqual(LockerAutofill.MatchMode(rawMode: "starts_with"), .startsWith)
        XCTAssertNil(LockerAutofill.MatchMode(rawMode: "unknown"))

        // Domain mode matches subdomains and two-label public suffixes.
        XCTAssertTrue(LockerAutofill.matches(storedURL: "https://login.example.com", mode: .domain, against: "https://app.example.com/path"))
        XCTAssertTrue(LockerAutofill.matches(storedURL: "https://mail.example.co.uk", mode: .domain, against: "https://accounts.example.co.uk"))
        XCTAssertFalse(LockerAutofill.matches(storedURL: "https://example.co.uk", mode: .domain, against: "https://other.co.uk"))

        // Host mode requires exact hostname and normalized port.
        XCTAssertTrue(LockerAutofill.matches(storedURL: "https://app.example.com:443/a", mode: .host, against: "https://app.example.com/b"))
        XCTAssertFalse(LockerAutofill.matches(storedURL: "https://login.example.com", mode: .host, against: "https://app.example.com"))
        XCTAssertFalse(LockerAutofill.matches(storedURL: "https://app.example.com:8443", mode: .host, against: "https://app.example.com"))

        // Starts-with mode checks normalized scheme/host/path prefix.
        XCTAssertTrue(LockerAutofill.matches(storedURL: "https://example.com/org/acme", mode: .startsWith, against: "https://example.com/org/acme/login"))
        XCTAssertFalse(LockerAutofill.matches(storedURL: "https://example.com/org/acme", mode: .startsWith, against: "https://example.com/org/other"))

        // Exact mode requires matching scheme, host, port, and path.
        XCTAssertTrue(LockerAutofill.matches(storedURL: "https://example.com/login", mode: .exact, against: "https://example.com/login"))
        XCTAssertFalse(LockerAutofill.matches(storedURL: "https://example.com/login", mode: .exact, against: "https://example.com/login?next=1"))

        // Regex mode evaluates pattern against service identifier.
        XCTAssertTrue(LockerAutofill.matches(storedURL: #"^https://[a-z]+\.example\.com/auth$"#, mode: .regex, against: "https://sso.example.com/auth"))
        XCTAssertFalse(LockerAutofill.matches(storedURL: #"^https://[a-z]+\.example\.com/auth$"#, mode: .regex, against: "https://123.example.com/auth"))

        // Never mode never matches.
        XCTAssertFalse(LockerAutofill.matches(storedURL: "https://example.com", mode: .never, against: "https://example.com"))
    }

    func testMatchingItemsWithCredentialServiceIdentifier() {
        let items = [
            LockerAutofill.Item(
                id: "item-1",
                title: "Acme",
                username: "ada@acme.test",
                reprompt: false,
                urls: [LockerAutofill.Address(value: "https://acme.test", matchMode: .domain)]
            ),
            LockerAutofill.Item(
                id: "item-2",
                title: "Blocked",
                username: "ada@acme.test",
                reprompt: true,
                urls: [LockerAutofill.Address(value: "https://acme.test", matchMode: .never)]
            ),
        ]
        let service = ASCredentialServiceIdentifier(identifier: "login.acme.test", type: .domain)
        let matched = LockerAutofill.matchingItems(items, for: service)
        XCTAssertEqual(matched.map(\.id), ["item-1"])

        let identity = LockerAutofill.passwordIdentity(for: matched[0], serviceIdentifier: "https://login.acme.test", type: .URL)
        XCTAssertEqual(identity?.user, "ada@acme.test")
        XCTAssertEqual(identity?.recordIdentifier, "item-1")
    }

    func testPasskeyFormattingAndMatching() {
        let p1 = LockerAutofill.Passkey(
            id: "pk-1",
            itemID: "item-1",
            rpID: "example.com",
            rpName: "Example",
            credentialID: Data([1, 2, 3]),
            userHandle: Data([4, 5, 6]),
            userName: "ada",
            displayName: "Ada Lovelace",
            signCount: 7
        )
        let p2 = LockerAutofill.Passkey(
            id: "pk-2",
            itemID: "item-2",
            rpID: "other.example",
            credentialID: Data([9, 9]),
            userHandle: Data([8, 8]),
            userName: "grace",
            signCount: 1
        )
        let matched = LockerAutofill.matchingPasskeys([p1, p2], rpID: "EXAMPLE.COM")
        XCTAssertEqual(matched, [p1])
        XCTAssertTrue(LockerAutofill.matchingPasskeys([p1], rpID: "example.com", allowedCredentialIDs: [Data([9])]).isEmpty)
        XCTAssertEqual(LockerAutofill.matchingPasskeys([p1], rpID: "example.com", allowedCredentialIDs: [Data([1, 2, 3])]), [p1])

        let descriptor = LockerAutofill.passkeyDescriptor(for: p1)
        XCTAssertEqual(descriptor.rpID, "example.com")
        XCTAssertEqual(descriptor.rpName, "Example")
        XCTAssertEqual(descriptor.userName, "ada")
        XCTAssertEqual(descriptor.signCount, 7)
        XCTAssertTrue(descriptor.summary.contains("Example"))
        XCTAssertTrue(descriptor.summary.contains("ada"))
        XCTAssertTrue(descriptor.summary.contains("7"))

        let identity = LockerAutofill.passkeyIdentity(for: p1)
        XCTAssertEqual(identity.relyingPartyIdentifier, "example.com")
        XCTAssertEqual(identity.userName, "ada")
        XCTAssertEqual(identity.credentialID, Data([1, 2, 3]))
        XCTAssertEqual(identity.userHandle, Data([4, 5, 6]))
        XCTAssertEqual(identity.recordIdentifier, "item-1:pk-1")
    }

    func testRepromptRequiresOwnerCheckOnlyWhenFlagged() async {
        let plain = LockerAutofill.Item(id: "plain", title: "Plain", reprompt: false)
        let guarded = LockerAutofill.Item(id: "guarded", title: "Guarded", reprompt: true)
        XCTAssertFalse(LockerAutofill.requiresReprompt(item: plain))
        XCTAssertTrue(LockerAutofill.requiresReprompt(item: guarded))

        let plainOutcome = await LockerAutofill.authorizeReprompt(item: plain, reason: "Fill password") { _ in
            XCTFail("reprompt=false must not prompt")
            return .failed
        }
        XCTAssertEqual(plainOutcome, .notRequired)

        let passedOutcome = await LockerAutofill.authorizeReprompt(item: guarded, reason: "Fill password") { reason in
            XCTAssertEqual(reason, "Fill password")
            return .passed
        }
        XCTAssertEqual(passedOutcome, .passed)

        XCTAssertEqual(LockerAutofill.outcome(for: LAError(.userCancel)), .cancelled)
        XCTAssertEqual(LockerAutofill.outcome(for: LAError(.biometryLockout)), .lockedOut)
        XCTAssertEqual(LockerAutofill.outcome(for: LAError(.passcodeNotSet)), .unavailable)
        XCTAssertEqual(LockerAutofill.outcome(for: LAError(.authenticationFailed)), .failed)
    }
}
