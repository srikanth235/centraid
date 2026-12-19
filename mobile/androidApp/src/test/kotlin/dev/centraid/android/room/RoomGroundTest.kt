package dev.centraid.android.room

import centraid.core.v1.Room
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRow
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RoomGroundTest {
    private fun ready(vararg blocks: RoomBlock) = RoomReady(blocks = blocks.toList())

    @Test
    fun aPlainListChatAndAPlainPageStandOnThePlainGround() {
        assertTrue(roomOnPlainPage(Room(ready = ready(RoomBlock(row = RoomRow())))))
        assertTrue(roomOnPlainPage(Room(kind = RoomKind.ROOM_KIND_CHAT)))
        assertTrue(roomOnPlainPage(Room(plain_page = true, ready = ready(RoomBlock(form = RoomForm())))))
    }

    @Test
    fun aPageOfCardsAndAnEmptyRoomStandOnThePageGround() {
        assertFalse(roomOnPlainPage(Room(ready = ready(RoomBlock(row = RoomRow()), RoomBlock(form = RoomForm())))))
        assertFalse(roomOnPlainPage(Room(ready = ready())))
        assertFalse(roomOnPlainPage(Room()))
    }
}
