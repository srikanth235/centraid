package org.centraid.android.room

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PhotoWindowTest {
    @Test
    fun anEmptyLibraryShowsNoRowsAndRequestsNothing() {
        val empty = PhotoWindow(emptyList(), newer = 0, total = 0, columns = 4)

        assertEquals(0, empty.rowCount)
        assertNull(empty.itemFor(0))
        assertNull(empty.request(0, 0))
    }

    @Test
    fun loadedPhotosKeepTheirAbsoluteRowsWhenTheWindowMoves() {
        val first = PhotoWindow(List(50) { 4 }, newer = 2_000, total = 4_151, columns = 4)
        val next = PhotoWindow(List(50) { 4 }, newer = 2_080, total = 4_151, columns = 4)

        assertEquals(500, first.firstRow)
        assertEquals(1_038, first.rowCount)
        assertEquals(first.rowCount, next.rowCount)
        assertNull(first.itemFor(1_999))
        assertEquals(500, first.itemFor(2_000))
        assertEquals(525, first.itemFor(2_101))
        assertEquals(525, next.itemFor(2_101))
        assertEquals(549, first.itemFor(2_199))
        assertNull(first.itemFor(2_200))
    }

    @Test
    fun approachingEitherEdgeAndJumpingIntoAGapRequestTheVisibleMiddle() {
        val window = PhotoWindow(List(50) { 4 }, newer = 2_000, total = 4_151, columns = 4)

        assertNull(window.request(520, 529))
        assertEquals(2_020, window.request(500, 509))
        assertEquals(2_180, window.request(540, 549))
        assertEquals(420, window.request(100, 109))
        assertEquals(3_020, window.request(750, 759))
    }

    @Test
    fun aMovingGridDefersPagingUntilItSettlesOrHasOnlyThreeRowsLeft() {
        val window = PhotoWindow(List(50) { 4 }, newer = 200, total = 4_151, columns = 4)

        assertNull(window.request(83, 90, moving = true))
        assertEquals(348, window.request(83, 90))
        assertEquals(372, window.request(89, 96, moving = true))
        assertNull(window.request(59, 66, moving = true))
        assertEquals(252, window.request(59, 66))
        assertEquals(228, window.request(53, 60, moving = true))
    }

    @Test
    fun pagingStopsAtTheNewestRowAndThePartialOldestRow() {
        val newest = PhotoWindow(List(50) { 4 }, newer = 0, total = 4_151, columns = 4)
        val oldest = PhotoWindow(List(49) { 4 } + 3, newer = 3_952, total = 4_151, columns = 4)

        assertNull(newest.request(0, 9))
        assertEquals(1_037, oldest.itemFor(4_150))
        assertEquals(4_148, oldest.before(1_037))
        assertEquals(4_151, oldest.before(1_038))
        assertNull(oldest.itemFor(4_151))
        assertNull(oldest.request(1_028, 1_037))
    }

    @Test
    fun aGroupedWindowRestoresTheVisiblePhotoAcrossHeadingsAndShortRows() {
        val old = PhotoWindow(listOf(2, 3, 0, 3, 0, 2), newer = 100, total = 144, columns = 0)
        val next = PhotoWindow(listOf(1, 0, 3, 0, 2, 3, 0), newer = 104, total = 144, columns = 0)

        val anchor = old.before(3)
        assertEquals(105, anchor)
        assertEquals(3, old.itemFor(anchor))
        assertEquals(2, next.itemFor(anchor))
        assertEquals(anchor, next.before(2))
        assertEquals(102, old.request(0, 1))
        assertEquals(107, old.request(3, 5))
    }
}
