package dev.centraid.android.kit

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import kotlin.math.cos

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

    /** Home's setup card settles closed: the rooms pulse once, then the card folds away. */
    const val SETTLE_PULSE_MS: Int = 240
    const val COLLAPSE_MS: Int = 280
    const val PULSE_GROWTH: Float = 0.08f

    /** The unlock: the rooms step out [DOORS_STEP_DP] and back. */
    const val DOORS_OUT_MS: Int = 200
    const val DOORS_BACK_MS: Int = 250
    const val DOORS_STEP_DP: Int = 2

    /** The courtyard loader: one trip round the four rooms. */
    const val LOADER_CYCLE_MS: Int = 600

    /** The assistant thinking: one breath, each room [BREATH_STAGGER_MS] after the one before. */
    const val BREATH_MS: Int = 600
    const val BREATH_STAGGER_MS: Int = 150

    /** Home's pull-to-turn: the full turn, and the snap back on release. */
    const val PULL_TURN_DEGREES: Float = 90f
    const val PULL_SNAP_MS: Int = 250

    /** The longest any of them may run. */
    const val LIMIT_MS: Int = 600

    val all: List<Int> = listOf(
        LAUNCH_TOTAL_MS, HANDOFF_MS, FILL_IN_MS, SETTLE_PULSE_MS + COLLAPSE_MS, DOORS_OUT_MS + DOORS_BACK_MS,
        LOADER_CYCLE_MS, BREATH_MS, PULL_SNAP_MS,
    )

    /** How lit room [room] is at [phase] (0..1 round one cycle) while the loader runs: a bright head that travels A to D, its trail fading behind. */
    fun loaderGlow(room: Int, phase: Float): Float {
        val count = CourtyardRooms.COUNT
        val behind = ((phase * count - room) % count + count) % count
        return (1f - behind / LOADER_TRAIL).coerceAtLeast(0f)
    }

    /** How full room [room]'s colour is at [phase] (0..1 round one breath): each room breathes [BREATH_STAGGER_MS] after the one before. */
    fun breath(room: Int, phase: Float): Float {
        val shifted = phase - room * BREATH_STAGGER_MS.toFloat() / BREATH_MS
        val wrapped = shifted - kotlin.math.floor(shifted)
        return BREATH_LOW + (1f - BREATH_LOW) * (0.5f + 0.5f * cos(2.0 * PI * wrapped).toFloat())
    }

    /** The turn a pull of [pull] pixels makes, to at most [PULL_TURN_DEGREES], over a pull of [full] pixels. */
    fun turn(pull: Float, full: Float): Float =
        if (full <= 0f) 0f else (pull / full).coerceIn(0f, 1f) * PULL_TURN_DEGREES

    private const val BREATH_LOW: Float = 0.45f
    private const val LOADER_TRAIL: Float = 1.5f
}

/** A room's fill-less look while it is the only one lit (the loader's still frame, under reduced motion). */
private const val STILL_ROOM: Int = 0

/**
 * THE COURTYARD LOADER (#1273) for a LONG wait only (a restore, a model download, an import): the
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

/**
 * THE ASSISTANT'S AVATAR (#1273): the whole mark, its rooms breathing in order while it [thinking]
 * and settling when it is done. Reduced motion draws the mark still.
 */
@Composable
internal fun ThinkingMark(thinking: Boolean, modifier: Modifier = Modifier, size: Dp = 22.dp) {
    val reduced = rememberReducedMotion()
    if (!thinking || reduced) {
        CourtyardCanvas(modifier, size) { RoomPaint(CourtyardRooms.Look.Lit) }
    } else {
        val phase = rememberLoop(CourtyardTiming.BREATH_MS)
        CourtyardCanvas(modifier, size) { room ->
            RoomPaint(CourtyardRooms.Look.Lit, alpha = CourtyardTiming.breath(room, phase.value))
        }
    }
}

/**
 * THE UNLOCK (#1273): on each change of [opens] after the first the four rooms step out [CourtyardTiming.DOORS_STEP_DP]
 * and back, like doors opening. Reduced motion changes nothing.
 */
@Composable
internal fun DoorsOpenMark(opens: Int, modifier: Modifier = Modifier, size: Dp = 32.dp) {
    val step = remember { Animatable(0f) }
    val first = remember { opens }
    val out = motion(tween<Float>(CourtyardTiming.DOORS_OUT_MS, easing = FastOutSlowInEasing))
    val back = motion(tween<Float>(CourtyardTiming.DOORS_BACK_MS, easing = FastOutSlowInEasing))
    LaunchedEffect(opens) {
        if (opens != first) {
            step.animateTo(1f, out)
            step.animateTo(0f, back)
        }
    }
    CourtyardCanvas(modifier, size) {
        RoomPaint(CourtyardRooms.Look.Lit, out = (CourtyardTiming.DOORS_STEP_DP * step.value).dp)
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
