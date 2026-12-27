import CoreGraphics
import Observation
import XCTest
@testable import CentraidApp

final class PhotoWindowTests: XCTestCase {
    private func window(
        _ range: Range<Int>,
        total: Int = 4_151,
        zoom: Centraid_Core_V1_RoomPhotoZoom = .all,
        windowed: Bool = true
    ) -> PhotoGridWindow {
        var section = Centraid_Core_V1_RoomPhotoSection()
        section.date = "November 2020"
        section.heading = "November 2020"
        section.tiles = range.map { index in
            .with { $0.selectorID = "tile/\(index)" }
        }
        return PhotoGridWindow(
            sections: PhotoGridMath.buildSections([section], containerWidth: 402, zoom: zoom, library: true),
            total: total,
            newer: windowed ? total - range.upperBound : nil,
            zoom: zoom
        )
    }

    func testScrubberLeavesTheLastColumnFreeWhenTheLibraryFits() {
        let small = window(0..<8, total: 8, windowed: false)
        XCTAssertFalse(small.needsScrubber(contentHeight: 200, viewport: 700))
        XCTAssertFalse(small.needsScrubber(contentHeight: 200, viewport: 200))
        XCTAssertTrue(small.needsScrubber(contentHeight: 200, viewport: 199))
        let partial = window(999..<1_007, zoom: .months)
        XCTAssertTrue(partial.needsScrubber(contentHeight: 200, viewport: 700))
    }

    func testAnOldestJumpDoesNotSettleOnTheFirstLoadedPhoto() {
        let newest = window(3_951..<4_151)
        let request = newest.scrub(to: 0)
        XCTAssertTrue(request.windowed)
        XCTAssertEqual(request.position, 4_151)
        XCTAssertNil(newest.row(containing: 0))
        let oldest = window(0..<199)
        XCTAssertEqual(oldest.row(containing: 0)?.items.first?.id, "tile/0")
        XCTAssertEqual(oldest.row(containing: 0)?.indices, 0..<3)
        XCTAssertNil(oldest.row(containing: 199))
        XCTAssertEqual(oldest.scrub(to: 4_150).position, 1)
        XCTAssertEqual(newest.row(containing: 4_150)?.indices, 4_147..<4_151)
    }

    func testMovingTheWindowPreservesOverlappingRowsAndTotalHeight() {
        let oldest = window(0..<199)
        let middle = window(99..<299)
        let newest = window(3_951..<4_151)
        XCTAssertEqual(oldest.row(containing: 151)?.id, middle.row(containing: 151)?.id)
        for grid in [oldest, middle, newest] {
            XCTAssertEqual(grid.leadingHeight + CGFloat(grid.rows.count) * grid.pitch + grid.trailingHeight, 1_038 * grid.pitch)
            XCTAssertEqual(grid.visibleRange(top: 100, inset: 100, height: 100 + 3 * grid.pitch), 0..<11)
            let top = 100 - 1_035 * grid.pitch
            XCTAssertEqual(grid.visibleRange(top: top, inset: 100, height: 100 + 3 * grid.pitch), 4_139..<4_151)
        }
    }

    func testTheInitialPageAndFirstWindowHaveTheSameFootBeforeAndAfterOptIn() {
        let initial = window(4_101..<4_151, windowed: false)
        let newest = window(3_951..<4_151)
        XCTAssertTrue(initial.uniform)
        XCTAssertFalse(initial.windowed)
        XCTAssertNil(initial.request(for: 4_101..<4_129))
        XCTAssertEqual(initial.rows.last?.id, newest.rows.last?.id)
        XCTAssertEqual(
            initial.leadingHeight + CGFloat(initial.rows.count) * initial.pitch,
            newest.leadingHeight + CGFloat(newest.rows.count) * newest.pitch
        )
    }

    func testWindowRequestsCoverBothEdgesAndFlingAcrossAnUnloadedGap() {
        let middle = window(999..<1_199)
        XCTAssertEqual(middle.request(for: 999..<1_027), 1_013)
        XCTAssertEqual(middle.request(for: 1_171..<1_199), 1_185)
        XCTAssertEqual(middle.request(for: 3_011..<3_039), 3_025)
        XCTAssertNil(middle.request(for: 1_071..<1_103))
        XCTAssertNil(window(0..<199).request(for: 0..<19))
        XCTAssertNil(window(3_951..<4_151).request(for: 4_123..<4_151))
        XCTAssertNil(window(0..<20, total: 20).request(for: 0..<20))
        XCTAssertNil(PhotoGridWindow().request(for: 0..<0))
    }

    func testDenseGroupedScrubUsesTheRequestedRowAndShowsTheHeadingOnce() throws {
        for zoom: Centraid_Core_V1_RoomPhotoZoom in [.months, .years] {
            let grouped = window(999..<1_199, zoom: zoom)
            let row = try XCTUnwrap(grouped.row(containing: 1_150))
            XCTAssertTrue(row.items.contains { $0.id == "tile/1150" })
            XCTAssertEqual(grouped.rows.filter { !$0.heading.isEmpty }.count, 1)
            XCTAssertTrue(row.heading.isEmpty)
            XCTAssertEqual(row.date, "November 2020")
            let visible = grouped.visibleRange(
                tops: [grouped.rows[0].id: -300, row.id: 130, "stale": 110],
                inset: 130, height: 800
            )
            XCTAssertEqual(visible, row.indices)
        }
    }

    func testScrollingDateOnlyInvalidatesTheSubtitle() {
        let position = PhotoScrollState()
        position.date = "November 2020"
        XCTAssertEqual(position.subtitle(fallback: "4151 photos"), "4151 photos")
        position.away = true
        withObservationTracking {
            _ = (position.away, position.underBar)
        } onChange: {
            XCTFail("Changing the month invalidated the surrounding room")
        }
        position.date = "December 2020"
        XCTAssertEqual(position.subtitle(fallback: "4151 photos"), "December 2020")
    }

    func testHeaderDateComesFromTheVisibleRowAfterAPageMoves() throws {
        var november = Centraid_Core_V1_RoomPhotoSection()
        november.date = "November 2020"
        november.tiles = (0..<4).map { i in .with { $0.selectorID = "nov-\(i)" } }
        var december = Centraid_Core_V1_RoomPhotoSection()
        december.date = "December 2020"
        december.tiles = (0..<8).map { i in .with { $0.selectorID = "dec-\(i)" } }
        let sections = PhotoGridMath.buildSections([november, december], containerWidth: 402, zoom: .all, library: true)
        let grid = PhotoGridWindow(sections: sections, total: 2_004, newer: 800)
        let visible = try XCTUnwrap(grid.visibleRange(top: 146 - grid.leadingHeight, inset: 146, height: 720))
        XCTAssertEqual(grid.row(containing: visible.lowerBound)?.date, "November 2020")
        let next = try XCTUnwrap(grid.visibleRange(top: 146 - grid.leadingHeight - grid.pitch, inset: 146, height: 720))
        XCTAssertEqual(grid.row(containing: next.lowerBound)?.date, "December 2020")
    }

    func testGroupedJumpsIgnoreIntermediateOffsetsButAllowTheNextFling() throws {
        let months = window(1_975..<2_175, zoom: .months)
        let target = try XCTUnwrap(months.row(containing: 2_075))
        var restore = PhotoViewportRestore.row(target.indices)
        XCTAssertFalse(restore.accepts(1_975..<2_010, loaded: months.loaded))
        XCTAssertFalse(restore.accepts(2_104..<2_170, loaded: months.loaded))
        XCTAssertTrue(restore.accepts(2_058..<2_094, loaded: months.loaded))
        XCTAssertTrue(restore.accepts(1_850..<1_884, loaded: months.loaded))
        restore = .row(target.indices)
        XCTAssertTrue(restore.accepts(0..<4, loaded: 0..<4))
    }

    func testFlingWhileLoadingRechecksTheLatestViewportAfterTheReply() throws {
        let first = window(3_951..<4_151)
        let second = window(3_867..<4_067)
        var request = PhotoWindowRequest()
        XCTAssertTrue(request.begin())
        request.observe(3_843..<3_871)
        XCTAssertFalse(request.begin())
        request.observe(3_047..<3_075)
        XCTAssertNil(request.finish(from: first, to: first))
        XCTAssertTrue(request.inFlight)
        let latest = try XCTUnwrap(request.finish(from: first, to: second))
        XCTAssertEqual(second.request(for: latest), 3_061)
        XCTAssertFalse(request.inFlight)
        XCTAssertTrue(request.begin())
        XCTAssertNil(request.finish(from: second, to: window(2_963..<3_163)))
        XCTAssertFalse(request.inFlight)
    }

    func testAlignedCenterIsNotRequestedTwiceInATallViewport() {
        let grid = window(999..<1_199, zoom: .years)
        XCTAssertNil(grid.request(for: 999..<1_197))
        XCTAssertNotNil(grid.request(for: 999..<1_090))
        let newest = window(3_951..<4_151, zoom: .years)
        XCTAssertNil(newest.request(for: 3_951..<4_151))
    }

    func testAGroupedWindowRestoresTheSamePhotoAcrossZoomAndPaging() throws {
        let all = window(999..<1_199)
        let anchor = try XCTUnwrap(all.row(containing: 1_043))
        let years = window(919..<1_119, zoom: .years)
        let restored = try XCTUnwrap(years.restoring(anchor))
        XCTAssertTrue(restored.items.contains { $0.id == "tile/1043" })
        XCTAssertNil(window(0..<199).restoring(anchor))
    }

    func testTheIdleThumbAndLiftAgreeAtBothEndsAndBetweenThem() {
        for (first, expected) in [(0, 0), (1_024, 1_038), (3_474, 3_488), (4_123, 4_150)] {
            let thumb = PhotoIndicatorMath.thumb(topIndex: first, visible: 28, total: 4_151, unloaded: 0)
            let y = 14 + thumb.position * (620 - 28)
            let lifted = PhotoIndicatorMath.target(y: y, track: 620, height: 28, total: 4_151)
            XCTAssertEqual(lifted, expected)
        }
    }

    func testLiftCoordinatesClampToBothEndsOfTheScrubber() {
        for (y, expected) in [(-2, 0), (8, 0), (310, 2_075), (612, 4_150), (637, 4_150)] {
            XCTAssertEqual(PhotoIndicatorMath.target(y: CGFloat(y), track: 620, height: 28, total: 4_151), expected)
        }
    }
}
