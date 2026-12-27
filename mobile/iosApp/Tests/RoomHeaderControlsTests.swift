import SwiftUI
import XCTest

@testable import CentraidApp

/// The Room header's controls are distinct from the older KitAccentKey/ToolbarIcon helpers:
/// each concrete Room control must retain its 44-point target and the filter must speak the
/// Rust-authored menu heading.
@MainActor
final class RoomHeaderControlsTests: XCTestCase {
    private func size<V: View>(_ view: V) -> CGSize {
        let host = UIHostingController(rootView: view)
        host.view.setNeedsLayout()
        host.view.layoutIfNeeded()
        return host.sizeThatFits(in: CGSize(width: 400, height: 400))
    }

    private func assertTarget(_ value: CGSize, _ name: String, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertGreaterThanOrEqual(value.width, 44, "\(name) is only \(value.width) pt wide", file: file, line: line)
        XCTAssertGreaterThanOrEqual(value.height, 44, "\(name) is only \(value.height) pt tall", file: file, line: line)
    }

    private func menu() -> Centraid_Core_V1_RoomMenu {
        .with { menu in
            menu.selectorID = "calendar-view"
            menu.sections = [
                .with { section in
                    section.heading = "Calendar view"
                    section.items = [
                        .with { item in
                            item.selectorID = "view/month"
                            item.label = "Month"
                            item.enabled = true
                        },
                    ]
                },
            ]
        }
    }

    func testChevronOnlyBackControlMirrorsWithTheLayout() throws {
        let back = KitBackItem(words: "", parent: "Docs", roomScheme: .light, identifier: "back", action: {})
        func render(_ direction: LayoutDirection) throws -> Data {
            let face = back.face.environment(\.layoutDirection, direction)
            assertTarget(size(face), "Back")
            return try XCTUnwrap(ImageRenderer(content: face).uiImage?.pngData())
        }
        XCTAssertNotEqual(try render(.leftToRight), try render(.rightToLeft))
    }

    func testBackInkAndPlateFollowTheRoomWhenScrollingChangesTheToolbarScheme() throws {
        for words in ["Docs", ""] {
            func render(room: ColorScheme, bar: ColorScheme) throws -> Data {
                let back = KitBackItem(words: words, parent: "Docs", roomScheme: room, identifier: "back", action: {})
                let face = back.face.environment(\.colorScheme, bar)
                assertTarget(size(face), "Back")
                return try XCTUnwrap(ImageRenderer(content: face).uiImage?.pngData())
            }
            let dark = try render(room: .dark, bar: .dark)
            let light = try render(room: .light, bar: .light)
            XCTAssertNotEqual(dark, light)
            XCTAssertEqual(try render(room: .dark, bar: .light), dark)
            XCTAssertEqual(try render(room: .light, bar: .dark), light)
        }
    }

    func testHeroHeadingIncludesTheSuppliedStarLabelOnlyWhenPresent() throws {
        AccessibilityTree.turnOn()
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for (star, expected) in [("", "Post letter"), ("Star", "Post letter, Star"), ("Favori", "Post letter, Favori")] {
            let hero = Centraid_Core_V1_RoomHero.with {
                $0.title = "Post letter"
                $0.starred = star
            }
            let window = UIWindow(windowScene: scene)
            defer { window.isHidden = true }
            window.rootViewController = UIHostingController(rootView: RoomHeroBlock(hero: hero, onTap: { _ in }))
            window.makeKeyAndVisible()
            window.layoutIfNeeded()
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.05))
            let heading = try XCTUnwrap(AccessibilityTree.first(in: window) { $0.accessibilityTraits.contains(.header) })
            XCTAssertEqual(heading.accessibilityLabel, expected)
        }
    }

    func testRoomHeaderMenuKeyUsesTheHeaderTarget() {
        let key = Centraid_Core_V1_RoomKey.with { key in
            key.selectorID = "calendar-options"
            key.role = .menu
            key.icon = "MoreHoriz"
            key.label = "Calendar options"
            key.enabled = true
            key.menu = menu()
        }
        assertTarget(size(RoomHeaderKeyView(key: key, onTap: { _ in })), "Room header menu key")
    }

    func testRoomFilterUsesTheHeaderTargetAndMenuHeadingForVoiceOver() {
        let filter = Centraid_Core_V1_RoomFilterMenu.with { filter in
            filter.menu = menu()
        }
        let button = RoomFilterButton(filter: filter, onTap: { _ in })
        XCTAssertEqual(button.filterAccessibilityLabel, "Calendar view")
        assertTarget(size(button), "Room filter button")
    }

    func testAFunnelWithOnlyFiltersIsNamedByItsSheet() {
        let filter = Centraid_Core_V1_RoomFilterMenu.with { filter in
            filter.menu = Centraid_Core_V1_RoomMenu.with { $0.selectorID = "photos-filter-menu" }
            filter.filters = Centraid_Core_V1_RoomMenu.with { $0.title = "Filter"; $0.sheet = true }
        }
        let button = RoomFilterButton(filter: filter, onTap: { _ in })
        XCTAssertEqual(button.filterAccessibilityLabel, "Filter")
        assertTarget(size(button), "Room filter button")
    }

    func testFilterButtonAnnouncesSelectionBeforeTheMenuOrSheetHeading() {
        var filter = Centraid_Core_V1_RoomFilterMenu()
        let select = Centraid_Core_V1_RoomMenuItem.with {
            $0.selectorID = "filter/select"
            $0.label = "Select"
        }
        filter.menu.sections = [
            .with { $0.items = [select] },
            .with { $0.heading = "Show" },
        ]
        XCTAssertEqual(RoomFilterButton(filter: filter, onTap: { _ in }).filterAccessibilityLabel, "Select, Show")
        filter.menu.sections.removeLast()
        XCTAssertEqual(RoomFilterButton(filter: filter, onTap: { _ in }).filterAccessibilityLabel, "Select")
        filter.filters.title = "Filter"
        XCTAssertEqual(RoomFilterButton(filter: filter, onTap: { _ in }).filterAccessibilityLabel, "Select, Filter")
    }

    func testRoomBandMorePrefersItsMenuToItsAnchor() {
        let band = Centraid_Core_V1_RoomBand.with { band in
            band.moreSelectorID = "band/more"
            band.more = menu()
        }

        XCTAssertEqual(RoomMoreRoute.resolve(hasBand: true, band: band), .menu)
    }

    func testRoomBandMoreUsesItsSelectorWhenItHasNoMenu() {
        let band = Centraid_Core_V1_RoomBand.with { band in
            band.moreSelectorID = "band/more"
        }

        XCTAssertEqual(RoomMoreRoute.resolve(hasBand: true, band: band), .selector("band/more"))
    }

    func testRoomBandMoreUsesItsSelectorWhenTheDeclaredMenuHasNoItems() {
        let band = Centraid_Core_V1_RoomBand.with { band in
            band.moreSelectorID = "band/more"
            band.more = Centraid_Core_V1_RoomMenu()
        }

        XCTAssertEqual(RoomMoreRoute.resolve(hasBand: true, band: band), .selector("band/more"))
    }

    func testRoomBandMoreHasNoRouteWithoutMenuOrSelector() {
        let band = Centraid_Core_V1_RoomBand()

        XCTAssertEqual(RoomMoreRoute.resolve(hasBand: true, band: band), .none)
    }

    func testRoomBandMoreIgnoresMenuWhenTheBandIsAbsent() {
        let band = Centraid_Core_V1_RoomBand.with { band in
            band.more = menu()
        }

        XCTAssertEqual(RoomMoreRoute.resolve(hasBand: false, band: band), .none)
    }
}
