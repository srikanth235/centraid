package org.centraid.android.room

import centraid.core.v1.RoomKeyRole
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomShown

/** On a fast pop, the editor's Save and the underlying Edit can receive one tap each. */
internal class SaveTapGuard {
    private data class Opener(val tab: String, val instance: Long, val selector: String)

    private data class Touch(val down: Long, val up: Long)

    private var opener: Opener? = null
    private var savedAt: Long? = null
    private var touch: Touch? = null

    fun released(down: Long, up: Long) {
        touch = Touch(down, up)
    }

    fun accepts(shown: RoomShown, selector: String, doubleTapMillis: Long): Boolean {
        val current = touch
        touch = null
        val room = shown.room ?: return true
        if (room.kind == RoomKind.ROOM_KIND_EDITOR) {
            val save = explicitSaveOf(room.ready?.blocks.orEmpty())
            savedAt = current?.up?.takeIf {
                doubleTapMillis > 0 && save?.save_enabled == true && save.save_selector_id == selector
            }
            return true
        }

        val previous = opener
        val saved = savedAt
        savedAt = null
        val trailing = room.header_?.keys?.lastOrNull()
        opener = if (room.kind == RoomKind.ROOM_KIND_PUSHED_PAGE &&
            trailing?.role == RoomKeyRole.ROOM_KEY_ROLE_WORD && trailing.selector_id == selector
        ) Opener(shown.tab, shown.instance, selector) else null
        return saved == null || previous == null || opener != previous ||
            current == null || doubleTapMillis == 0L || current.down - saved !in 0..doubleTapMillis
    }
}
