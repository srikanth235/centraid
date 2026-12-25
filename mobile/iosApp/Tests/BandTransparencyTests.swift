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

    func testAPageScrollsUnderGlassWithoutAFadeAndFadesIntoASolidBar() {
        XCTAssertFalse(PageBar.glass.fadesPage(isGlass: true))
        XCTAssertTrue(PageBar.glass.fadesPage(isGlass: false))
        XCTAssertTrue(PageBar.solid.fadesPage(isGlass: true))
        XCTAssertFalse(PageBar.none.fadesPage(isGlass: false))
    }
}
