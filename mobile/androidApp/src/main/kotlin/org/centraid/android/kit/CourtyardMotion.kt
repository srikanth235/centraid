package org.centraid.android.kit

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * EVERY COURTYARD MOTION, IN ONE TABLE (#1273). Each is 600 ms or less, plays once per event (the
 * loader and the thinking breath repeat only while the wait lasts), never delays the member, and
 * is a plain change under reduced motion (see [motion] and [rememberReducedMotion]).
 */
internal object CourtyardTiming {
    /** The launch: each room lands in [LAUNCH_ROOM_MS], 60 ms after the one before, the last at [LAUNCH_TOTAL_MS]. */
    const val LAUNCH_STAGGER_MS: Int = 60
    const val LAUNCH_ROOM_MS: Int = 420
    const val LAUNCH_TOTAL_MS: Int = LAUNCH_STAGGER_MS * 3 + LAUNCH_ROOM_MS

    /** The mark glides from the launch's place up into the screen's lockup. */
    const val HANDOFF_MS: Int = 480

    /** A room that becomes lit fills in. */
    const val FILL_IN_MS: Int = 500

    /** The courtyard loader: one trip round the four rooms. */
    const val LOADER_CYCLE_MS: Int = 1600

    /** Home's pull-to-turn: the full turn, and the snap back on release. */
    const val PULL_TURN_DEGREES: Float = 90f
    const val PULL_SNAP_MS: Int = 250

    /** The longest any of them may run. */
    const val LIMIT_MS: Int = 600

    val all: List<Int> = listOf(
        LAUNCH_TOTAL_MS, HANDOFF_MS, FILL_IN_MS,
        PULL_SNAP_MS,
    )

    /** How lit room [room] is at [phase] (0..1 round one cycle) while the loader runs: a bright head that travels A to D, its trail fading behind. */
    fun loaderGlow(room: Int, phase: Float): Float {
        val count = CourtyardRooms.COUNT
        val behind = ((phase * count - room) % count + count) % count
        return (1f - behind / LOADER_TRAIL).coerceAtLeast(0f)
    }

    /** The turn a pull of [pull] pixels makes, to at most [PULL_TURN_DEGREES], over a pull of [full] pixels. */
    fun turn(pull: Float, full: Float): Float =
        if (full <= 0f) 0f else (pull / full).coerceIn(0f, 1f) * PULL_TURN_DEGREES

    private const val LOADER_TRAIL: Float = 1.5f
}

/** A room's fill-less look while it is the only one lit (the loader's still frame, under reduced motion). */
private const val STILL_ROOM: Int = 0

/**
 * THE COURTYARD LOADER (#1273) for a LONG wait only (a restore, a model download, an import, a vault opening): the
 * rooms light one at a time going round, one trip in [CourtyardTiming.LOADER_CYCLE_MS]. Reduced motion
 * draws the still mark with one room lit. A short wait keeps the system spinner.
 */
@Composable
internal fun CourtyardLoader(
    modifier: Modifier = Modifier,
    size: Dp = 40.dp,
    description: String = "",
) {
    val reduced = rememberReducedMotion()
    val named = if (description.isNotEmpty()) {
        Modifier.clearAndSetSemantics { contentDescription = description }
    } else {
        Modifier
    }
    if (reduced) {
        CourtyardCanvas(modifier.then(named), size) { room ->
            if (room == STILL_ROOM) RoomPaint(CourtyardRooms.Look.Lit) else RoomPaint(CourtyardRooms.Look.Neutral)
        }
    } else {
        val phase = rememberLoop(CourtyardTiming.LOADER_CYCLE_MS)
        CourtyardCanvas(modifier.then(named), size) { room ->
            val glow = CourtyardTiming.loaderGlow(room, phase.value)
            RoomPaint(if (glow > 0f) CourtyardRooms.Look.Lit else CourtyardRooms.Look.Neutral, fill = glow)
        }
    }
}

@Composable
private fun rememberLoop(periodMs: Int): State<Float> =
    rememberInfiniteTransition(label = "courtyard").animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(periodMs, easing = LinearEasing), RepeatMode.Restart),
        label = "phase",
    )
