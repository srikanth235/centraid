import XCTest

@testable import CentraidApp

final class CourtyardFaceTests: XCTestCase {
    private func wire(lit: UInt32 = 0, coming: UInt32 = 0, outline: Bool = false, bar: Bool = false, room: UInt32 = 0) -> Centraid_Core_V1_CourtyardMark {
        var mark = Centraid_Core_V1_CourtyardMark()
        mark.lit = lit
        mark.coming = coming
        mark.outline = outline
        mark.bar = bar
        mark.room = room
        return mark
    }

    func testRoomsInAMaskComeClockwiseFromTheTop() {
        XCTAssertEqual(CourtyardRoom.rooms(in: 0b1111), [.apps, .backups, .chat, .data])
        XCTAssertEqual(CourtyardRoom.rooms(in: 0b1010), [.backups, .data])
        XCTAssertEqual(CourtyardRoom.rooms(in: 0), [])
    }

    func testEachRoomOwnsOneBitOfTheWire() {
        XCTAssertEqual(CourtyardRoom.allCases.map(\.bit), [1, 2, 4, 8])
    }

    func testAMarkReadsLitThenComingThenTheNeutralRest() {
        let face = CourtyardFace(wire(lit: 0b0011, coming: 0b0100, outline: true))
        XCTAssertEqual(face.state(of: .apps), .lit)
        XCTAssertEqual(face.state(of: .backups), .lit)
        XCTAssertEqual(face.state(of: .chat), .coming)
        XCTAssertEqual(face.state(of: .data), .outlined)
        XCTAssertEqual(CourtyardFace(wire(lit: 0b0001)).state(of: .data), .unlit)
    }

    func testLitWinsWhereBothMasksNameARoom() {
        XCTAssertEqual(CourtyardFace(wire(lit: 0b0100, coming: 0b0100)).state(of: .chat), .lit)
    }

    func testABarIsTheRoomLitThenComingThenNamed() {
        XCTAssertEqual(CourtyardFace(wire(lit: 0b0010, bar: true, room: 0b0010)).barRoom, .backups)
        XCTAssertEqual(CourtyardFace(wire(lit: 0b0010, bar: true, room: 0b0010)).barState, .lit)
        XCTAssertEqual(CourtyardFace(wire(coming: 0b0100, bar: true, room: 0b0100)).barState, .coming)
        let next = CourtyardFace(wire(bar: true, room: 0b1000))
        XCTAssertEqual(next.barRoom, .data)
        XCTAssertEqual(next.barState, .outlined)
        XCTAssertNil(CourtyardFace(wire(bar: true)).barRoom)
        XCTAssertEqual(CourtyardFace(wire(bar: true)).barState, .outlined)
    }

    func testTheRoomsAFaceGainedAreTheOnesNewlyLit() {
        let old = CourtyardFace(lit: 0b0001)
        let new = CourtyardFace(lit: 0b0111)
        XCTAssertEqual(new.gained(since: old), [.backups, .chat])
        XCTAssertEqual(old.gained(since: new), [])
    }

    func testTheWholeMarkLightsAllFour() {
        XCTAssertEqual(CourtyardFace.whole.lit, 0b1111)
    }
}

final class CourtyardMotionTests: XCTestCase {
    func testEveryMotionIsSixHundredMillisecondsOrLess() {
        for duration in CourtyardTiming.all {
            XCTAssertGreaterThan(duration, 0)
            XCTAssertLessThanOrEqual(duration, CourtyardTiming.ceiling)
        }
    }

    func testReduceMotionIsThePlainChange() {
        XCTAssertNil(CourtyardMotion.animation(.easeOut(duration: 0.3), reduced: true))
        XCTAssertNotNil(CourtyardMotion.animation(.easeOut(duration: 0.3), reduced: false))
    }

    func testTheLaunchSlidesRoomsInFromTheirSidesAndLandsAtRest() {
        for room in CourtyardRoom.allCases {
            let first = CourtyardChoreography.launch(room: room, at: 0)
            XCTAssertEqual(first.offset.width, room.entry.width, accuracy: 0.001)
            XCTAssertEqual(first.offset.height, room.entry.height, accuracy: 0.001)
            XCTAssertEqual(first.opacity, 0)
            let last = CourtyardChoreography.launch(room: room, at: CourtyardTiming.launchTotal)
            XCTAssertEqual(last.offset, .zero)
            XCTAssertEqual(last.opacity, 1)
        }
    }

    func testTheLaunchStaggersTheRoomsClockwise() {
        let early = CourtyardTiming.launchStagger
        let moving = CourtyardRoom.allCases.map { CourtyardChoreography.launch(room: $0, at: early).opacity }
        XCTAssertGreaterThan(moving[0], moving[1])
        XCTAssertEqual(moving[2], 0)
        XCTAssertEqual(moving[3], 0)
    }

    func testTheLoaderLightsOneRoomAtATimeGoingRound() {
        let step = CourtyardTiming.loaderCycle / 4
        let lit = (0..<8).map { CourtyardChoreography.loaderLit(at: (Double($0) + 0.5) * step) }
        XCTAssertEqual(lit, [1, 2, 4, 8, 1, 2, 4, 8])
    }

    func testTheDoorsStepOutTwoPointsAndBack() {
        for room in CourtyardRoom.allCases {
            let rest = CourtyardChoreography.doors(room: room, at: 0)
            XCTAssertEqual(rest.offset.width, 0, accuracy: 0.0001)
            let peak = CourtyardChoreography.doors(room: room, at: CourtyardTiming.doors / 2)
            XCTAssertEqual(abs(peak.offset.width), 2, accuracy: 0.0001)
            XCTAssertEqual(abs(peak.offset.height), 2, accuracy: 0.0001)
            let back = CourtyardChoreography.doors(room: room, at: CourtyardTiming.doors)
            XCTAssertEqual(back.offset.width, 0, accuracy: 0.0001)
        }
    }

    func testTheRoomsBreatheInOrderAndStayInRange() {
        var peaks: [Double] = []
        for room in CourtyardRoom.allCases {
            var best = 0.0
            var bestTime = 0.0
            for tick in 0..<240 {
                let t = Double(tick) * 0.005
                let pose = CourtyardChoreography.breath(room: room, at: t)
                XCTAssertTrue((0.55...1.0).contains(pose.opacity))
                XCTAssertTrue((0.94...1.0).contains(pose.scale))
                if pose.opacity > best {
                    best = pose.opacity
                    bestTime = t
                }
            }
            peaks.append(bestTime)
        }
        XCTAssertEqual(peaks, peaks.sorted())
    }

    func testPullingTurnsTheMarkUpToAQuarter() {
        XCTAssertEqual(CourtyardChoreography.pullAngle(pull: -20), 0)
        XCTAssertEqual(CourtyardChoreography.pullAngle(pull: 60), 45, accuracy: 0.0001)
        XCTAssertEqual(CourtyardChoreography.pullAngle(pull: 120), 90, accuracy: 0.0001)
        XCTAssertEqual(CourtyardChoreography.pullAngle(pull: 600), 90, accuracy: 0.0001)
    }
}

final class CourtyardAppIconTests: XCTestCase {
    func testLightIsTheDefaultIconAndTheOthersAreAlternates() {
        guard case .some(let light) = CourtyardAppIcon.resolve("light") else {
            return XCTFail("light is a known icon")
        }
        XCTAssertNil(light)
        guard case .some(let dark) = CourtyardAppIcon.resolve("dark"), case .some(let mono) = CourtyardAppIcon.resolve("mono") else {
            return XCTFail("dark and mono are known icons")
        }
        XCTAssertEqual(dark, "AppIconDark")
        XCTAssertEqual(mono, "AppIconMono")
    }

    func testAnUnknownNameIsNotAnIcon() {
        XCTAssertNil(CourtyardAppIcon.resolve("neon"))
        XCTAssertNil(CourtyardAppIcon.resolve(""))
    }

    @MainActor
    func testAnUnknownNameIsRefusedBeforeTheSystemIsAsked() async {
        let outcome = await AppIconPerformer.set("neon")
        XCTAssertEqual(outcome, .unsupported)
    }
}

@MainActor
final class LaunchHandoffTests: XCTestCase {
    func testTheOverlayLandsThenGlidesThenIsDone() {
        let launch = LaunchHandoff()
        XCTAssertEqual(launch.phase, .landing)
        XCTAssertTrue(launch.hidesTarget)
        launch.beginGlide()
        XCTAssertEqual(launch.phase, .gliding)
        XCTAssertTrue(launch.hidesTarget)
        launch.finish()
        XCTAssertEqual(launch.phase, .done)
        XCTAssertFalse(launch.hidesTarget)
    }

    func testAGlideBeginsOnceAndNeverFromDone() {
        let launch = LaunchHandoff()
        launch.finish()
        launch.beginGlide()
        XCTAssertEqual(launch.phase, .done)
    }

    func testTheFirstScreenIsNotedOnce() {
        let launch = LaunchHandoff()
        XCTAssertFalse(launch.screenReady)
        launch.firstScreenDrawn()
        launch.firstScreenDrawn()
        XCTAssertTrue(launch.screenReady)
    }

    func testAWarmStartHasNothingToHideBehind() {
        XCTAssertFalse(LaunchHandoff(playing: false).hidesTarget)
    }

    func testAnOwnerCheckThatPassesOpensTheDoorsOnce() {
        let moments = CourtyardMoments()
        let before = moments.doorsTick
        moments.doorsOpened()
        XCTAssertEqual(moments.doorsTick, before + 1)
    }
}
