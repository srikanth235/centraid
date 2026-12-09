package dev.centraid.android.kit

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull

/**
 * THE LAUNCH HAND-OFF (#1273). The system splash ends on the assembled mark, centred on the page
 * colour; while the core opens this draws that same mark in that same place, and the moment the
 * first screen is up it glides up and shrinks into that screen's lockup mark (Welcome's, or the
 * Home lockup's tile), the page colour fading away under it: no cut. It plays only on a cold open,
 * never blocks a touch and never holds the screen: a core that opens early ends it early.
 */
@Stable
internal class LaunchHandoff(playing: Boolean) {
    var playing: Boolean by mutableStateOf(playing)
        private set

    /** The lockup mark the first screen drew, in the root's coordinates; null until one reports. */
    var target: Rect? by mutableStateOf(null)
        private set

    /** True while the target mark must stay unseen, the overlay standing in for it. */
    val hidesTarget: Boolean get() = playing

    fun report(bounds: Rect) {
        target = bounds
    }

    fun finish() {
        playing = false
    }
}

internal val LocalLaunchHandoff = compositionLocalOf { LaunchHandoff(playing = false) }

/**
 * Marks a screen's lockup mark as where the launch mark lands. With [hidden] the mark is unseen
 * until the overlay arrives (Welcome's, which the overlay becomes); without it the mark stays as it
 * is (the Home lockup's tile, which the overlay melts into).
 */
@Composable
internal fun Modifier.launchTarget(hidden: Boolean): Modifier {
    val handoff = LocalLaunchHandoff.current
    return this
        .onGloballyPositioned { if (handoff.playing) handoff.report(it.boundsInRoot()) }
        .alpha(if (hidden && handoff.hidesTarget) 0f else 1f)
}

/**
 * THE OVERLAY: the launch mark and the page colour over the first screen, [ready] once the core has
 * opened and the screen is composing. The glide takes [CourtyardTiming.HANDOFF_MS], a plain fade
 * under reduced motion.
 */
@Composable
internal fun LaunchOverlay(handoff: LaunchHandoff, ready: Boolean) {
    if (!handoff.playing) return
    val glide = remember { Animatable(0f) }
    val spec = motion(tween<Float>(CourtyardTiming.HANDOFF_MS, easing = GLIDE))
    LaunchedEffect(ready) {
        if (!ready) return@LaunchedEffect
        withTimeoutOrNull(TARGET_WAIT_MS) { snapshotFlow { handoff.target }.first { it != null } }
        glide.animateTo(1f, spec)
        handoff.finish()
    }
    val page = Surface.page
    Box(Modifier.fillMaxSize().alpha(1f - glide.value).background(page))
    val aimed = handoff.target
    Box(
        Modifier
            .fillMaxSize()
            .graphicsLayer {
                val progress = glide.value
                if (aimed == null) {
                    alpha = 1f - progress
                    translationY = -LIFT.toPx() * progress
                } else {
                    val from = MARK_SIZE.toPx()
                    val to = aimed.width
                    val scale = (from + (to - from) * progress) / from
                    scaleX = scale
                    scaleY = scale
                    translationX = (aimed.center.x - size.width / 2f) * progress
                    translationY = (aimed.center.y - size.height / 2f) * progress
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        CentraidMark(size = MARK_SIZE)
    }
}

/** Where the launch mark waits for the first screen to report its lockup, at most. */
private const val TARGET_WAIT_MS: Long = 120

private val MARK_SIZE = 128.dp
private val LIFT = 24.dp
private val GLIDE = CubicBezierEasing(0.2f, 0f, 0f, 1f)
