package dev.centraid.android.room

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RoomReorderTest {
    private val ids = listOf("a", "b", "", "c")
    private val heights = listOf(10, 10, 10, 10)

    @Test
    fun aDropNamesTheMovableRowItNowStandsBefore() {
        assertEquals("a", droppedBefore(ids, heights, from = 3, dragged = -35f))
        assertEquals("c", droppedBefore(ids, heights, from = 0, dragged = 12f))
        assertEquals("", droppedBefore(ids, heights, from = 0, dragged = 100f))
    }

    @Test
    fun aRowThatDidNotLeaveItsPlaceSendsNothing() {
        assertNull(droppedBefore(ids, heights, from = 1, dragged = 3f))
    }
}
