package dev.centraid.android.room

import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import centraid.core.v1.Room
import centraid.core.v1.RoomKind
import dev.centraid.android.kit.Surface

internal fun roomOnPlainPage(room: Room): Boolean = room.kind == RoomKind.ROOM_KIND_CHAT

/** THE ONE PAGE GROUND: the room draws it and the window paints the same behind the system bars. */
@Composable
internal fun roomGround(room: Room?): Color = when {
    PhotoViewerChrome.hidden -> Color.Black
    room != null && roomOnPlainPage(room) -> Surface.plainPage
    else -> Surface.page
}
