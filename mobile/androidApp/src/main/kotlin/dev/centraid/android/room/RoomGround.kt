package dev.centraid.android.room

import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import centraid.core.v1.Room
import centraid.core.v1.RoomKind
import dev.centraid.android.kit.Surface

internal fun roomOnPlainPage(room: Room): Boolean {
    if (room.kind == RoomKind.ROOM_KIND_CHAT || room.plain_page) return true
    val blocks = room.ready?.blocks.orEmpty()
    val rows = blocks.any { it.row != null || it.trash != null || it.section?.blocks.orEmpty().any { child -> child.row != null } }
    return rows && blocks.none { it.facts != null || it.form != null || it.figure != null || it.widgets != null || it.hero?.carded == true }
}

/** THE ONE PAGE GROUND: the room draws it and the window paints the same behind the system bars. */
@Composable
internal fun roomGround(room: Room?): Color = when {
    PhotoViewerChrome.hidden -> Color.Black
    room != null && roomOnPlainPage(room) -> Surface.plainPage
    else -> Surface.page
}
