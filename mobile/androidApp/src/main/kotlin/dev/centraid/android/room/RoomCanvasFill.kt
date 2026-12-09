package dev.centraid.android.room

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** A canvas that holds the whole page: its head and tools stay put and only its body scrolls. */
internal val LocalCanvasFills = compositionLocalOf { false }

@Composable
internal fun ColumnScope.FillScroll(spacing: Dp = 8.dp, content: @Composable ColumnScope.() -> Unit) {
    if (LocalCanvasFills.current) {
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(spacing), content = content)
    } else {
        content()
    }
}
