package dev.centraid.android.room

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.snapshotFlow
import kotlinx.coroutines.flow.first
import androidx.compose.runtime.MutableIntState
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** A canvas that holds the whole page: its head and tools stay put and only its body scrolls. */
internal val LocalCanvasFills = compositionLocalOf { false }

/** Kept clear below a canvas's last line, which scrolls on under the page's bar. */
internal val LocalCanvasFoot = compositionLocalOf { 0.dp }

/** How much of the page's foot its own toolbar takes, so the page's message stands above it. */
internal val LocalPageToolbarHeight = compositionLocalOf<MutableIntState> { mutableIntStateOf(0) }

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
