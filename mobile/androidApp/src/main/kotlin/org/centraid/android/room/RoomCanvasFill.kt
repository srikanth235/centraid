package org.centraid.android.room

import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableIntState
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt
import kotlinx.coroutines.flow.first

/** A canvas that holds the whole page: its head and tools stay put and only its body scrolls. */
internal val LocalCanvasFills = compositionLocalOf { false }

/** Kept clear below a canvas's last line, which scrolls on under the page's bar. */
internal val LocalCanvasFoot = compositionLocalOf { 0.dp }

/** How much of the page's foot its own toolbar takes, so the page's message stands above it. */
internal val LocalPageToolbarHeight = compositionLocalOf<MutableIntState> { mutableIntStateOf(0) }

internal val LocalMessageAnchor = compositionLocalOf<CanvasMessageAnchor?> { null }

/** Keep the page's single message over the visible preview as its tools resize or scroll. */
internal class CanvasMessageAnchor {
    private var page by mutableStateOf(Rect.Zero)
    private var preview by mutableStateOf(Rect.Zero)

    fun placePage(coordinates: LayoutCoordinates) { page = coordinates.boundsInRoot() }
    fun placePreview(coordinates: LayoutCoordinates) { preview = coordinates.boundsInRoot() }

    fun offset(footer: Int, message: Int): IntOffset {
        val bottom = page.bottom - footer
        val target = preview.bottom.coerceAtLeast(page.top + message)
        return IntOffset(0, (target - bottom).roundToInt().coerceAtMost(0))
    }
}

@Composable
internal fun Modifier.messageAnchor(): Modifier {
    val anchor = LocalMessageAnchor.current ?: return this
    return onGloballyPositioned(anchor::placePreview)
}

@Composable
internal fun ColumnScope.FillScroll(
    spacing: Dp = 8.dp,
    opensAt: Dp = 0.dp,
    state: ScrollState = rememberScrollState(),
    page: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    if (LocalCanvasFills.current) {
        val opening = with(androidx.compose.ui.platform.LocalDensity.current) { opensAt.roundToPx() }
        if (opening > 0) {
            LaunchedEffect(opening) {
                snapshotFlow { state.maxValue }.first { it > 0 }
                state.scrollTo(opening)
            }
        }
        Column(Modifier.weight(1f).then(page).verticalScroll(state).padding(bottom = LocalCanvasFoot.current), verticalArrangement = Arrangement.spacedBy(spacing), content = content)
    } else {
        content()
    }
}
