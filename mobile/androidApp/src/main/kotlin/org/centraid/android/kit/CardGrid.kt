package org.centraid.android.kit

import androidx.compose.foundation.layout.height
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp

/**
 * WHETHER TEXT IS AT A SIZE WHERE LAYOUTS REFLOW (#1173, the LargeText board): a font scale of 1.3
 * and every scale above it, up to the root's cap (`CentraidTheme`). The point where a card that
 * shared a row with another no longer has room for its words.
 */
@Composable
public fun rememberLargestText(): Boolean = LocalDensity.current.fontScale >= LARGEST_TEXT_SCALE

private const val LARGEST_TEXT_SCALE: Float = 1.3f

/** A symbol beside words grows with them, up to twice its size. */
@Composable
public fun Dp.grown(): Dp = this * LocalDensity.current.fontScale.coerceIn(1f, 2f)

/** The largest scale a fixed grid draws at: the Android counterpart of iOS's `xxxLarge` hold (#1202). */
private const val GRID_TEXT_SCALE: Float = 1.3f

/**
 * A FIXED GRID HOLDS ITS TEXT AT THE LARGEST NORMAL SIZE (#1202, owner ruling 17): a grid whose
 * columns, gutter or row height are fixed by the hour or the weekday (the calendar's week strip,
 * hour grid and month) stops growing with the system font scale, so seven days fit; the lists
 * around it keep scaling. Content passes through unchanged at and under the held scale.
 */
@Composable
public fun HoldGridText(content: @Composable () -> Unit) {
    val held = heldGridDensity()
    if (LocalDensity.current == held) {
        content()
    } else {
        CompositionLocalProvider(LocalDensity provides held) { content() }
    }
}

@Composable
public fun heldGridDensity(): Density {
    val density = LocalDensity.current
    return if (density.fontScale <= GRID_TEXT_SCALE) density else Density(density.density, GRID_TEXT_SCALE)
}
