package dev.centraid.android.room

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.Velocity
import centraid.core.v1.HapticKind
import dev.centraid.android.kit.CourtyardMarkView
import dev.centraid.android.kit.CourtyardTiming
import dev.centraid.android.kit.hapticOf
import dev.centraid.android.kit.launchTarget
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomLockup
import centraid.core.v1.RoomTone
import dev.centraid.android.kit.StateColor
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.rememberLargestText
import dev.centraid.android.theme.centraidColor
import dev.centraid.android.theme.centraidType

@Composable
internal fun RoomLockupView(
    name: String,
    lockup: RoomLockup,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val largest = rememberLargestText()
    val view = LocalView.current
    val sendLanded = rememberUpdatedState(onTap)
    LaunchedEffect(lockup.landed_selector_id) {
        if (lockup.landed_selector_id.isNotEmpty()) {
            view.performHapticFeedback(hapticOf(HapticKind.HAPTIC_KIND_SUCCESS))
            sendLanded.value(lockup.landed_selector_id)
        }
    }
    val turn = LocalLockupTurn.current
    Row(
        modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        CourtyardMarkView(
            lockup.courtyard,
            Modifier
                .launchTarget(hidden = false)
                .graphicsLayer { rotationZ = turn() }
                .clickable(enabled = lockup.courtyard_selector_id.isNotEmpty()) { onTap(lockup.courtyard_selector_id) }
                .testTag(lockup.courtyard_selector_id.ifEmpty { "home/courtyard" }),
            size = 40.dp,
            fillIn = true,
            description = lockup.courtyard_label,
        )
        Column(Modifier.weight(1f)) {
            Text(
                name,
                style = centraidType("title").copy(fontSize = 22.sp, lineHeight = 28.sp, fontWeight = FontWeight.Medium),
                color = Surface.ink,
                maxLines = if (largest) Int.MAX_VALUE else 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.semantics { heading() },
            )
            if (lockup.status.isNotEmpty()) {
                val loud = lockup.status_tone == RoomTone.ROOM_TONE_SEAM || lockup.status_tone == RoomTone.ROOM_TONE_WARNING
                val door = Modifier
                    .heightIn(min = 18.dp)
                    .then(
                        if (lockup.status_selector_id.isNotEmpty()) {
                            Modifier.clickable { onTap(lockup.status_selector_id) }
                        } else {
                            Modifier
                        },
                    )
                    .testTag(lockup.status_selector_id.ifEmpty { "home/status" })
                val state: @Composable () -> Unit = {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Box(
                            Modifier
                                .size(8.dp)
                                .clip(CircleShape)
                                .background(when {
                                        loud -> StateColor.Amber.text
                                        lockup.status_tone == RoomTone.ROOM_TONE_PENDING -> Surface.meta
                                        else -> StateColor.Green.text
                                    }),
                        )
                        Text(lockup.status, style = centraidType("mono"), color = if (loud) Surface.ink else Surface.meta)
                    }
                }
                val verb: @Composable () -> Unit = {
                    if (lockup.status_verb.isNotEmpty()) {
                        Text(lockup.status_verb, style = centraidType("mono"), color = Surface.ink, fontWeight = FontWeight.Bold, maxLines = 1, softWrap = false)
                    }
                }
                if (largest) {
                    Column(door) {
                        state()
                        verb()
                    }
                } else {
                    Row(door, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        state()
                        if (lockup.status_verb.isNotEmpty()) {
                            Text("·", style = centraidType("mono"), color = Surface.meta)
                            verb()
                        }
                    }
                }
            }
        }
    }
}

/** How far Home's lockup mark is turned, in degrees, read in the draw phase: 0 where there is no pull. */
internal val LocalLockupTurn = compositionLocalOf<() -> Float> { { 0f } }

/**
 * PULL TO TURN (#1273): a downward drag on Home's list, past its top, turns the lockup mark by up to
 * 90 degrees with the finger and snaps it back on release. It consumes nothing, so the list's own
 * overscroll and scrolling are as they were, and a member who turned animations off gets no turn.
 */
internal class LockupPull(private val fullPx: Float, private val enabled: Boolean, private val atTop: () -> Boolean) :
    NestedScrollConnection {
    private var pull by mutableFloatStateOf(0f)

    val degrees: Float get() = CourtyardTiming.turn(pull, fullPx)

    override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
        if (!enabled || source != NestedScrollSource.UserInput) return Offset.Zero
        if (available.y > 0f && atTop()) {
            pull = (pull + available.y).coerceAtMost(fullPx)
        } else if (available.y < 0f && pull > 0f) {
            pull = (pull + available.y).coerceAtLeast(0f)
        }
        return Offset.Zero
    }

    override suspend fun onPreFling(available: Velocity): Velocity {
        release()
        return Velocity.Zero
    }

    override suspend fun onPostFling(consumed: Velocity, available: Velocity): Velocity {
        release()
        return Velocity.Zero
    }

    private suspend fun release() {
        if (pull <= 0f) return
        animate(pull, 0f, animationSpec = tween(CourtyardTiming.PULL_SNAP_MS, easing = FastOutSlowInEasing)) { value, _ ->
            pull = value
        }
    }
}
