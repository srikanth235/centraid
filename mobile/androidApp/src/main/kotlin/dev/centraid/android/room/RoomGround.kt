package dev.centraid.android.room

import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import dev.centraid.android.kit.Surface

/** THE ONE PAGE GROUND: the room draws it and the window paints the same behind the system bars. */
@Composable
internal fun roomGround(): Color = if (PhotoViewerChrome.hidden) Color.Black else Surface.page
