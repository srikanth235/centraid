import XCTest

@testable import CentraidApp

/// "Use this phone instead" (#1301): Cancel, a swipe away and Back are one answer, and only Continue
/// confirms. The view sends `declined` for all three dismissals and `confirmed` from Continue alone.
final class BackupUsePhoneTests: XCTestCase {
    func testCancelSwipeAndBackNeverSendTheConfirmEvent() {
        let dismissal = BackupUsePhone.declined
        guard case .usePhoneCancelled? = dismissal.kind else {
            return XCTFail("a dismissal declines")
        }
        if case .usePhoneConfirmed? = dismissal.kind { XCTFail("a dismissal must never confirm") }
    }

    func testOnlyContinueConfirms() {
        guard case .usePhoneConfirmed? = BackupUsePhone.confirmed.kind else {
            return XCTFail("Continue confirms")
        }
        guard case .usePhonePressed? = BackupUsePhone.pressed.kind else {
            return XCTFail("the button only asks")
        }
    }
}
