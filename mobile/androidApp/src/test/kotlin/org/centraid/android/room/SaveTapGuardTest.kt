package org.centraid.android.room

import centraid.core.v1.Room
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomExplicitSave
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKey
import centraid.core.v1.RoomKeyRole
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomShown
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SaveTapGuardTest {
    private val guard = SaveTapGuard()
    private val detail = RoomShown(
        instance = 7,
        tab = "home",
        room = Room(
            kind = RoomKind.ROOM_KIND_PUSHED_PAGE,
            header_ = RoomHeader(
                keys = listOf(RoomKey(selector_id = "edit", role = RoomKeyRole.ROOM_KEY_ROLE_WORD)),
            ),
        ),
    )
    private val editor = RoomShown(
        instance = 8,
        tab = "home",
        room = Room(
            kind = RoomKind.ROOM_KIND_EDITOR,
            ready = RoomReady(
                blocks = listOf(
                    RoomBlock(
                        form = RoomForm(
                            explicit = RoomExplicitSave(save_selector_id = "save", save_enabled = true),
                        ),
                    ),
                ),
            ),
        ),
    )

    private fun tap(shown: RoomShown, selector: String, at: Long = 1000, up: Long = at): Boolean {
        guard.released(at, up)
        return guard.accepts(shown, selector, doubleTapMillis = 300)
    }

    private fun save() {
        assertTrue(tap(detail, "edit", 100))
        assertTrue(tap(editor, "list", 200))
        assertTrue(tap(editor, "save"))
    }

    @Test
    fun repeatedSaveLandingOnTheOriginalEditKeyIsConsumedOnce() {
        save()
        assertFalse(tap(detail, "edit", 1125))
        assertTrue(tap(detail, "edit", 1200))
    }

    @Test
    fun windowRunsFromFirstReleaseToSecondPressEvenWhenTheClickIsDeliveredLate() {
        assertTrue(tap(detail, "edit", 100))
        assertTrue(tap(editor, "save", 800, 1000))
        assertFalse(tap(detail, "edit", 1125, 1400))
        save()
        assertFalse(tap(detail, "edit", 1300, 1500))
    }

    @Test
    fun undoAndBackRemainImmediate() {
        for (action in listOf("undo", "back", "star")) {
            save()
            assertTrue(tap(detail, action, 1010))
            assertTrue(tap(detail, "edit", 1020))
        }
    }

    @Test
    fun nonTouchSaveAndEditRemainImmediate() {
        assertTrue(tap(detail, "edit", 100))
        assertTrue(guard.accepts(editor, "save", doubleTapMillis = 0))
        assertTrue(tap(detail, "edit", 1010))
        assertTrue(tap(editor, "save", 1200))
        assertTrue(guard.accepts(detail, "edit", doubleTapMillis = 0))
        save()
        assertTrue(guard.accepts(detail, "edit", doubleTapMillis = 300))
    }

    @Test
    fun laterEditOrAnotherDetailIsAllowed() {
        save()
        assertTrue(tap(detail, "edit", 1301))
        save()
        assertTrue(tap(detail.copy(instance = 9), "edit", 1050))
        save()
        assertTrue(tap(detail.copy(tab = "other"), "edit", 1050))
    }

    @Test
    fun cancelOrOpeningFromAnotherActionNeverBlocksEdit() {
        assertTrue(tap(detail, "edit", 100))
        assertTrue(tap(editor, "cancel"))
        assertTrue(tap(detail, "edit", 1010))
        assertTrue(tap(detail, "other", 1100))
        assertTrue(tap(editor, "save", 1200))
        assertTrue(tap(detail, "edit", 1210))
    }
}
