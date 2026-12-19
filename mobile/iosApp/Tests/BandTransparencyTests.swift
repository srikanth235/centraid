import SwiftUI
import XCTest

@testable import CentraidApp

final class BandTransparencyTests: XCTestCase {
    func testTheBandIsSolidUnderReduceTransparencyOrIncreasedContrast() {
        XCTAssertTrue(BandMetrics.isGlass(reduceTransparency: false, contrast: .standard))
        XCTAssertFalse(BandMetrics.isGlass(reduceTransparency: true, contrast: .standard))
        XCTAssertFalse(BandMetrics.isGlass(reduceTransparency: false, contrast: .increased))
        XCTAssertFalse(BandMetrics.usesLiquidGlass(reduceTransparency: true, contrast: .standard))
    }
}
