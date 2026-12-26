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

    @MainActor
    func testASolidFootLeavesTheLastLineAboveItUntouched() throws {
        let page = Color.red.frame(width: 48, height: 40)
        let foot = Color.clear.frame(width: 48, height: 44)
        let actual = ImageRenderer(content: VStack(spacing: 0) {
            page
            foot.pageFoot()
        })
        let expected = ImageRenderer(content: VStack(spacing: 0) {
            page
            foot.background(Surface.page)
        })
        XCTAssertEqual(try XCTUnwrap(actual.uiImage?.pngData()), try XCTUnwrap(expected.uiImage?.pngData()))
    }
}
