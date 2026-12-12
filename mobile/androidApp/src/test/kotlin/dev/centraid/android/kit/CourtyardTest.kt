package dev.centraid.android.kit

import centraid.core.v1.CourtyardMark
import java.time.Duration
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class CourtyardTest {
    @Test
    fun theMasksNameTheRoomsAToDInOrder() {
        assertEquals(listOf(0, 1, 2, 3), CourtyardRooms.rooms(CourtyardRooms.ALL))
        assertEquals(listOf(1, 3), CourtyardRooms.rooms(CourtyardRooms.B or CourtyardRooms.D))
        assertEquals(emptyList<Int>(), CourtyardRooms.rooms(0))
    }

    @Test
    fun aRoomIsLitHalfComingOrNeutralInThatOrder() {
        val mark = CourtyardMark(lit = CourtyardRooms.A, half = CourtyardRooms.C or CourtyardRooms.A, coming = CourtyardRooms.B or CourtyardRooms.A)
        assertEquals(CourtyardRooms.Look.Lit, CourtyardRooms.look(mark, 0))
        assertEquals(CourtyardRooms.Look.Coming, CourtyardRooms.look(mark, 1))
        assertEquals(CourtyardRooms.Look.Half, CourtyardRooms.look(mark, 2))
        assertEquals(CourtyardRooms.Look.Neutral, CourtyardRooms.look(mark, 3))
    }

    @Test
    fun aBarIsTheOneRoomLitElseComingElseTheNamedOne() {
        assertEquals(2, CourtyardRooms.barRoom(CourtyardMark(bar = true, lit = CourtyardRooms.C)))
        assertEquals(3, CourtyardRooms.barRoom(CourtyardMark(bar = true, coming = CourtyardRooms.D)))
        assertEquals(0, CourtyardRooms.barRoom(CourtyardMark(bar = true, half = CourtyardRooms.A)))
        assertEquals(1, CourtyardRooms.barRoom(CourtyardMark(bar = true, room = CourtyardRooms.B)))
        assertEquals(-1, CourtyardRooms.barRoom(CourtyardMark(bar = true)))
    }

    @Test
    fun onlyTheRoomsThatJustFilledAreNew() {
        assertEquals(CourtyardRooms.C, CourtyardRooms.newlyLit(CourtyardRooms.A or CourtyardRooms.B, CourtyardRooms.ALL and CourtyardRooms.D.inv()))
        assertEquals(0, CourtyardRooms.newlyLit(CourtyardRooms.ALL, CourtyardRooms.A))
    }

    @Test
    fun everyMotionIsSixHundredMillisecondsOrLess() {
        assertTrue(CourtyardTiming.all.all { it in 1..CourtyardTiming.LIMIT_MS })
        assertEquals(600, CourtyardTiming.LAUNCH_TOTAL_MS)
        assertEquals(60, CourtyardTiming.LAUNCH_STAGGER_MS)
    }

    @Test
    fun theLoaderLightsTheRoomsOneAfterAnotherGoingRound() {
        val headAt = (0 until 4).map { quarter ->
            (0 until 4).maxBy { CourtyardTiming.loaderGlow(it, quarter / 4f + 0.01f) }
        }
        assertEquals(listOf(0, 1, 2, 3), headAt)
        assertEquals(0f, CourtyardTiming.loaderGlow(2, 0.01f), 0f)
    }

    @Test
    fun theBreathStaysInRangeAndEachRoomFollowsTheLast() {
        val samples = (0..20).flatMap { step -> (0 until 4).map { CourtyardTiming.breath(it, step / 20f) } }
        assertTrue(samples.all { it in 0.4f..1f })
        assertEquals(CourtyardTiming.breath(0, 0f), CourtyardTiming.breath(1, CourtyardTiming.BREATH_STAGGER_MS / CourtyardTiming.BREATH_MS.toFloat()), 0.001f)
    }

    @Test
    fun thePullTurnsTheMarkUpToAQuarterAndNoFurther() {
        assertEquals(0f, CourtyardTiming.turn(0f, 100f), 0f)
        assertEquals(45f, CourtyardTiming.turn(50f, 100f), 0.001f)
        assertEquals(90f, CourtyardTiming.turn(500f, 100f), 0f)
        assertEquals(0f, CourtyardTiming.turn(-20f, 100f), 0f)
    }

    @Test
    fun theLaunchTickWaitsForTheLastRoomAndIsNeverLate() {
        val start = Instant.ofEpochMilli(1_000)
        val length = Duration.ofMillis(600)
        assertEquals(400, LaunchTick.remaining(start, length, Instant.ofEpochMilli(1_200)))
        assertEquals(600, LaunchTick.remaining(start, length, Instant.ofEpochMilli(0)))
        assertEquals(-1, LaunchTick.remaining(start, length, Instant.ofEpochMilli(1_700)))
    }
}
