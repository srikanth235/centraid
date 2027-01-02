import AVFoundation
import XCTest

@testable import CentraidApp

final class PhotoVideoTests: XCTestCase {
    func testTheScrubberStaysInsideTheTrack() {
        XCTAssertEqual(MediaPlaybackMath.progress(position: 10, duration: 0), 0)
        XCTAssertEqual(MediaPlaybackMath.progress(position: 25, duration: 60), 25.0 / 60.0, accuracy: 0.0001)
        XCTAssertEqual(MediaPlaybackMath.progress(position: 70, duration: 60), 1)
        XCTAssertEqual(MediaPlaybackMath.progress(position: -5, duration: 60), 0)
        XCTAssertEqual(MediaPlaybackMath.progress(position: .nan, duration: 60), 0)
    }

    func testTheBarsGoBlackOnlyWhileTheControlsAreHiddenAndNothingElseIsOpen() {
        XCTAssertTrue(PhotoGridMath.barsHidden(chromeHidden: true, detailsOpen: false, slideshow: false))
        XCTAssertFalse(PhotoGridMath.barsHidden(chromeHidden: false, detailsOpen: false, slideshow: false))
        XCTAssertFalse(PhotoGridMath.barsHidden(chromeHidden: true, detailsOpen: true, slideshow: false))
        XCTAssertFalse(PhotoGridMath.barsHidden(chromeHidden: true, detailsOpen: false, slideshow: true))
    }

    func testTheStripStandsUnderEveryKindWhileTheControlsShow() {
        XCTAssertTrue(PhotoGridMath.showsStrip(chromeHidden: false, detailsOpen: false, slideshow: false, neighbours: 5))
        XCTAssertFalse(PhotoGridMath.showsStrip(chromeHidden: true, detailsOpen: false, slideshow: false, neighbours: 5))
        XCTAssertFalse(PhotoGridMath.showsStrip(chromeHidden: false, detailsOpen: true, slideshow: false, neighbours: 5))
        XCTAssertFalse(PhotoGridMath.showsStrip(chromeHidden: false, detailsOpen: false, slideshow: true, neighbours: 5))
        XCTAssertFalse(PhotoGridMath.showsStrip(chromeHidden: false, detailsOpen: false, slideshow: false, neighbours: 1))
    }

    func testAPickerTileIsFadedChosenOrOpen() {
        XCTAssertEqual(PhotoGridMath.pickMark(selecting: true, selected: true, existing: true), .existing)
        XCTAssertEqual(PhotoGridMath.pickMark(selecting: true, selected: true, existing: false), .chosen)
        XCTAssertEqual(PhotoGridMath.pickMark(selecting: true, selected: false, existing: false), .open)
        XCTAssertEqual(PhotoGridMath.pickMark(selecting: false, selected: true, existing: false), .none)
    }

    @MainActor
    func testALivePhotosClipPlaysFromMemoryAndAgainFromItsStart() async throws {
        let repository = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let bytes = try Data(contentsOf: repository.appendingPathComponent("crates/demo/assets/waves.mp4"))
        let clip = LivePhotoClip(bytes: bytes)
        let (playable, tracks) = try await clip.asset.load(.isPlayable, .tracks)
        XCTAssertTrue(playable)
        XCTAssertTrue(tracks.contains { $0.mediaType == .video })

        let playback = LivePhotoPlayback()
        playback.load(clip)
        for _ in 0..<200 where !playback.ready { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertTrue(playback.ready)
        playback.show(plays: 1)
        XCTAssertTrue(playback.moving)
        for _ in 0..<200 where playback.moving { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertFalse(playback.moving)
        playback.show(plays: 2)
        XCTAssertTrue(playback.moving)
        playback.close()
    }
}
