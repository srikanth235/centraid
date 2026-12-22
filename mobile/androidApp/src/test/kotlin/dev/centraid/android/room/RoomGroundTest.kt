package dev.centraid.android.room

import centraid.core.v1.Room
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRow
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RoomGroundTest {
    @Test
    fun onlyChatStandsOnThePlainGround() {
        assertTrue(roomOnPlainPage(Room(kind = RoomKind.ROOM_KIND_CHAT)))
    }

    @Test
    fun everyOtherRoomStandsOnThePageGround() {
        val rows = RoomReady(blocks = listOf(RoomBlock(row = RoomRow())))
        assertFalse(roomOnPlainPage(Room(kind = RoomKind.ROOM_KIND_APP_PLACE, ready = rows)))
        assertFalse(roomOnPlainPage(Room(kind = RoomKind.ROOM_KIND_PUSHED_PAGE, ready = rows)))
        assertFalse(roomOnPlainPage(Room()))
    }
}
