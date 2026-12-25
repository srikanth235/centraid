package org.centraid.android.room.chat

import centraid.core.v1.RoomChatPhase
import org.junit.Assert.assertEquals
import org.junit.Test

class ChatSetupKeysTest {
    @Test
    fun aChoiceOfTwoSitsSideBySideAndLowStorageIsOneOutlinedKey() {
        assertEquals(SetupKeys.CHOICE, setupKeys(RoomChatPhase.ROOM_CHAT_PHASE_ASK_MOBILE_DATA, 2))
        assertEquals(SetupKeys.STACKED, setupKeys(RoomChatPhase.ROOM_CHAT_PHASE_ASK_MOBILE_DATA, 1))
        assertEquals(SetupKeys.OUTLINED_ONLY, setupKeys(RoomChatPhase.ROOM_CHAT_PHASE_LOW_STORAGE, 1))
        assertEquals(SetupKeys.STACKED, setupKeys(RoomChatPhase.ROOM_CHAT_PHASE_OFFER, 2))
    }
}
