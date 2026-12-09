import XCTest

@testable import CentraidApp

final class PhotoVideoTests: XCTestCase {
    func testTheScrubberStaysInsideTheTrack() {
        XCTAssertEqual(PhotoVideoMath.progress(position: 10, duration: 0), 0)
        XCTAssertEqual(PhotoVideoMath.progress(position: 25, duration: 60), 25.0 / 60.0, accuracy: 0.0001)
        XCTAssertEqual(PhotoVideoMath.progress(position: 70, duration: 60), 1)
        XCTAssertEqual(PhotoVideoMath.progress(position: -5, duration: 60), 0)
        XCTAssertEqual(PhotoVideoMath.progress(position: .nan, duration: 60), 0)
    }
}
