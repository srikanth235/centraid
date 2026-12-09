package dev.centraid.android.kit

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * The bare Centraid mark (#1173): four interlocking rounded rooms in a 3×3
 * courtyard around an open square heart, from `design/mockups/CourtyardIcon.dc.html`.
 * It shares its geometry with the app icon; the courtyard's moments and markers are `CourtyardMark.kt`
 * and `CourtyardMotion.kt`.
 *
 * The geometry is the board's, on a 120 grid centred on (60, 60): an 84×84
 * courtyard (`[18..102]`) of four 54×24 rounded rooms (`rx = 8`) separated by
 * 6-unit gaps around an open 24×24 square heart (`[48..72]`). Gaps and heart
 * are empty space, so the mark sits cleanly on any surface. The four colours
 * are the brand colours from `design/tokens.toml` (`[brand]`); they do not
 * change in dark.
 */
@Composable
public fun CentraidMark(modifier: Modifier = Modifier, size: Dp = 32.dp) {
    CourtyardCanvas(modifier, size) { RoomPaint(CourtyardRooms.Look.Lit) }
}
