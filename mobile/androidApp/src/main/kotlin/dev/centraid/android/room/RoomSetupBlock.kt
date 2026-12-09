package dev.centraid.android.room

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import centraid.core.v1.HapticKind
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomSetup
import centraid.core.v1.RoomSetupStep
import dev.centraid.android.kit.CourtyardMarkView
import dev.centraid.android.kit.CourtyardRooms
import dev.centraid.android.kit.CourtyardTiming
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.OutlineButton
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.CourtyardBar
import dev.centraid.android.kit.appAccent
import dev.centraid.android.kit.hapticOf
import dev.centraid.android.kit.kitCard
import dev.centraid.android.kit.kitTextStyle
import dev.centraid.android.kit.motion
import dev.centraid.android.kit.rememberLargestText

/**
 * HOME'S SETUP CARD, "Finish your courtyard" (#1273, `FirstHome` board): the mark fills one room per
 * step, a step is a bar marker, its title and what it holds once done, or a pill that does it. Rust
 * decides every step's state and words. A room that becomes lit fills in and lands a success haptic
 * (room B's is the lockup's landing, so it is left to that); reduced motion is the plain change. When
 * all four are in Rust sets `settle_selector_id`: the rooms pulse once, the card folds away, and the
 * selector is sent, so the core stops drawing the card for good.
 */
@Composable
internal fun RoomSetupBlock(setup: RoomSetup, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    val view = LocalView.current
    val seen = remember { mutableIntStateOf(setup.mark?.lit ?: 0) }
    val lit = setup.mark?.lit ?: 0
    LaunchedEffect(lit) {
        if (CourtyardRooms.newlyLit(seen.intValue, lit) and CourtyardRooms.B.inv() != 0) {
            view.performHapticFeedback(hapticOf(HapticKind.HAPTIC_KIND_SUCCESS))
        }
        seen.intValue = lit
    }
    val open = remember { Animatable(1f) }
    val pulse = remember { Animatable(0f) }
    val rise = motion(tween<Float>(CourtyardTiming.SETTLE_PULSE_MS / 2, easing = FastOutSlowInEasing))
    val fall = motion(tween<Float>(CourtyardTiming.SETTLE_PULSE_MS / 2, easing = FastOutSlowInEasing))
    val fold = motion(tween<Float>(CourtyardTiming.COLLAPSE_MS, easing = FastOutSlowInEasing))
    val latestTap = rememberUpdatedState(onTap)
    LaunchedEffect(setup.settle_selector_id) {
        if (setup.settle_selector_id.isEmpty()) return@LaunchedEffect
        pulse.animateTo(1f, rise)
        pulse.animateTo(0f, fall)
        open.animateTo(0f, fold)
        latestTap.value(setup.settle_selector_id)
    }
    val largest = rememberLargestText()
    Column(
        modifier
            .fillMaxWidth()
            .collapse(open.value)
            .padding(horizontal = KitGeometry.GUTTER)
            .kitCard()
            .padding(start = 16.dp, end = 16.dp, top = 20.dp, bottom = 8.dp)
            .testTag("block-setup"),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
            CourtyardMarkView(
                setup.mark,
                Modifier.graphicsLayer {
                    val grow = 1f + CourtyardTiming.PULSE_GROWTH * pulse.value
                    scaleX = grow
                    scaleY = grow
                },
                size = 84.dp,
                fillIn = true,
            )
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    setup.title,
                    style = kitTextStyle(KitType.Section),
                    color = Surface.ink,
                    modifier = Modifier.semantics { heading() },
                )
                if (setup.body.isNotEmpty()) {
                    Text(setup.body, style = kitTextStyle(KitType.Meta), color = Surface.body)
                }
                if (setup.mark_label.isNotEmpty()) {
                    Text(setup.mark_label, style = kitTextStyle(KitType.Meta), color = Surface.meta, modifier = Modifier.padding(top = 2.dp))
                }
            }
        }
        Column(Modifier.padding(top = 14.dp)) {
            setup.steps.forEachIndexed { at, step -> SetupStep(step, at, largest, onTap) }
        }
    }
}

@Composable
private fun SetupStep(step: RoomSetupStep, at: Int, largest: Boolean, onTap: (String) -> Unit) {
    val action = step.action?.takeIf { !step.done }
    Box(Modifier.fillMaxWidth().height(KitGeometry.HAIRLINE).background(Surface.line))
    val titleInk = if (step.done || action != null) Surface.ink else Surface.meta
    Row(
        Modifier
            .fillMaxWidth()
            .padding(vertical = if (action != null) 8.dp else 11.dp)
            .testTag("setup-step-$at"),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        step.room?.let { CourtyardBar(it) }
        if (largest) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(step.title, style = kitTextStyle(KitType.Row), color = titleInk)
                if (step.detail.isNotEmpty()) Text(step.detail, style = kitTextStyle(KitType.Meta), color = Surface.meta)
            }
        } else {
            Text(step.title, style = kitTextStyle(KitType.Row), color = titleInk, modifier = Modifier.weight(1f))
            if (step.detail.isNotEmpty()) {
                Text(step.detail, style = kitTextStyle(KitType.Meta), color = Surface.meta, maxLines = 1)
            }
        }
        if (action != null) SetupPill(action, at, onTap)
    }
}

@Composable
private fun SetupPill(action: RoomAction, at: Int, onTap: (String) -> Unit) {
    val tag = action.selector_id.ifEmpty { "setup-action-$at" }
    if (action.quiet) {
        OutlineButton(label = action.label, testTag = tag, enabled = action.enabled) { onTap(action.selector_id) }
        return
    }
    val accent = appAccent("")
    Box(
        Modifier
            .minimumInteractiveComponentSize()
            .heightIn(min = 36.dp)
            .clip(RoundedCornerShape(percent = 50))
            .background(if (action.enabled) accent.fill else Surface.fill)
            .clickable(enabled = action.enabled) { onTap(action.selector_id) }
            .padding(horizontal = 16.dp)
            .testTag(tag)
            .semantics { role = Role.Button },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            action.label,
            style = kitTextStyle(KitType.Meta).copy(fontWeight = FontWeight.SemiBold),
            color = if (action.enabled) accent.onFill else Surface.meta,
            maxLines = 1,
        )
    }
}

/** The card's height and opacity follow [open] (1 open, 0 shut): the short collapse when Rust drops the card. */
private fun Modifier.collapse(open: Float): Modifier =
    if (open >= 1f) {
        this
    } else {
        this
            .clipToBounds()
            .alpha(open)
            .layout { measurable, constraints ->
                val placeable = measurable.measure(constraints)
                layout(placeable.width, (placeable.height * open).toInt()) { placeable.placeRelative(0, 0) }
            }
    }
