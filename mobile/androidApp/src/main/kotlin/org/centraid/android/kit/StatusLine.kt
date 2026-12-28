package org.centraid.android.kit

import android.view.accessibility.AccessibilityManager
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.animateOffsetAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.dropShadow
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.shadow.Shadow
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import centraid.core.v1.StatusKind
import centraid.core.v1.StatusLine as StatusLineMessage
import kotlinx.coroutines.delay
import org.centraid.android.theme.centraidColor
import org.centraid.android.theme.centraidDark
import org.centraid.design.CentraidGeometry

private val StatusSentenceInset = 10.dp
private val StatusVerbInset = 6.dp
private val StatusCornerLimit = 26.dp

/** Matched to KitStatusPill on iOS. The shadow is independent of Android's elevation light source. */
@Composable
internal fun Modifier.kitStatusPill(acts: Boolean, refused: Boolean): Modifier {
    val shape = RoundedCornerShape(if (refused) 12.dp else StatusCornerLimit)
    val shadow = Shadow(
        radius = 12.dp,
        color = Color.Black.copy(alpha = if (centraidDark()) 0.50f else 0.12f),
        offset = DpOffset(0.dp, 6.dp),
    )
    return heightIn(min = KitGeometry.ROW_MIN)
        .dropShadow(shape, shadow)
        .background(Surface.card, shape)
        .border(CentraidGeometry.HAIRLINE.dp, Surface.border, shape)
        .padding(start = 16.dp, end = if (acts) StatusVerbInset else 16.dp)
}

/**
 * WHEN A DONE-LINE GOES (ruling R4): Rust says which lines are done-lines ([StatusKind]); only
 * those fade, after `CentraidGeometry.STATUS_FADE_SECONDS`, and not while a screen reader is on,
 * since TalkBack's focus on the line cannot be read from Compose. A refusal, a failure and
 * progress never fade.
 */
public fun statusLineFades(kind: StatusKind, screenReaderOn: Boolean): Boolean =
    kind == StatusKind.STATUS_KIND_DONE && !screenReaderOn

/**
 * THE MESSAGE THAT WENT, by itself or by a swipe. Kept while a page covers this one, so it does not
 * come back with the page.
 */
@Composable
private fun rememberGoneMessage(message: String, kind: StatusKind): MutableState<String?> {
    val manager = LocalContext.current.getSystemService(AccessibilityManager::class.java)
    val screenReaderOn by produceState(manager?.isTouchExplorationEnabled == true, manager) {
        val listener = AccessibilityManager.TouchExplorationStateChangeListener { value = it }
        manager?.addTouchExplorationStateChangeListener(listener)
        value = manager?.isTouchExplorationEnabled == true
        awaitDispose { manager?.removeTouchExplorationStateChangeListener(listener) }
    }
    val gone = rememberSaveable { mutableStateOf<String?>(null) }
    LaunchedEffect(message, kind, screenReaderOn) {
        if (gone.value == message) return@LaunchedEffect
        gone.value = null
        if (statusLineFades(kind, screenReaderOn)) {
            delay(CentraidGeometry.STATUS_FADE_SECONDS * 1000L)
            gone.value = message
        }
    }
    return gone
}

/** Track the drag at the original hit box so the finger and the message move together. */
@Composable
internal fun Modifier.statusDismissible(key: Any?, onDismiss: () -> Unit): Modifier {
    val density = LocalDensity.current
    val dismiss by rememberUpdatedState(onDismiss)
    var drag by remember(key) { mutableStateOf(Offset.Zero) }
    var dragging by remember(key) { mutableStateOf(false) }
    val offset by animateOffsetAsState(
        drag,
        if (dragging) snap() else motion(tween(200, easing = LinearOutSlowInEasing)),
        label = "Status position",
    )
    return pointerInput(key, density) {
        detectDragGestures(
            onDragStart = { dragging = true; drag = Offset.Zero },
            onDragEnd = {
                if (statusLineSwipeDismisses(drag.x / density.density, drag.y / density.density)) dismiss()
                dragging = false
                drag = Offset.Zero
            },
            onDragCancel = { dragging = false; drag = Offset.Zero },
        ) { change, amount ->
            change.consume()
            drag += amount
        }
    }.semantics {
        customActions = listOf(CustomAccessibilityAction(KitWords.DISMISS) { dismiss(); true })
    }.graphicsLayer {
        translationX = offset.x
        translationY = offset.y
        val distance = maxOf(offset.y, kotlin.math.abs(offset.x) / 2f)
        alpha = 1f - (distance / 120.dp.toPx()).coerceAtMost(0.6f)
        compositingStrategy = CompositingStrategy.ModulateAlpha
    }
}

/** The swipe that dismisses a status line, in dp: down or sideways; an upward drag or a nudge does not. */
public fun statusLineSwipeDismisses(dxDp: Float, dyDp: Float): Boolean =
    dyDp >= 28f || kotlin.math.abs(dxDp) >= 56f

@Composable
public fun StatusLine(status: String, modifier: Modifier = Modifier) {
    if (status.isNotEmpty()) {
        StatusHost(StatusLineMessage(sentence = status), modifier, "room-status")
    }
}

@Composable
public fun StatusLine(
    line: StatusLineMessage?,
    modifier: Modifier = Modifier,
    actTag: String = "room-status-act",
    offerDismiss: Boolean = false,
    onAct: (() -> Unit)? = null,
) {
    if (line == null || line.sentence.isEmpty()) return
    StatusHost(line, modifier, "room-status-line", actTag, offerDismiss, onAct)
}

@Composable
public fun ProgressStatusLine(
    sentence: String,
    modifier: Modifier = Modifier,
    permille: Int? = null,
    refused: Boolean = false,
    actionLabel: String = "",
    onAct: () -> Unit = {},
    onDismiss: () -> Unit = {},
    testTag: String = "room-progress-line",
    leadingIcon: String = "",
) {
    if (sentence.isEmpty()) return
    StatusHost(
        StatusLineMessage(sentence = sentence, refused = refused, action_label = actionLabel),
        modifier, testTag, "$testTag-act", onAct = onAct, permille = permille, leadingIcon = leadingIcon,
        onDismiss = onDismiss,
    )
}

/** Shared by plain messages, room actions, retained-share notices and import progress. */
@Composable
private fun StatusHost(
    line: StatusLineMessage,
    modifier: Modifier,
    tag: String,
    actTag: String = "room-status-act",
    offerDismiss: Boolean = false,
    onAct: (() -> Unit)? = null,
    permille: Int? = null,
    leadingIcon: String = "",
    onDismiss: (() -> Unit)? = null,
) {
    val message = "${line.seq} ${line.kind} ${line.sentence} ${line.action_label}"
    var gone by rememberGoneMessage(message, line.kind)
    var manuallyHidden by remember(message) { mutableStateOf(false) }
    val hide = {
        manuallyHidden = true
        gone = message
        onDismiss?.invoke()
        Unit
    }
    val dismiss = offerDismiss && line.action_label.isEmpty() && onAct == null
    val label = if (dismiss) KitWords.DISMISS else line.action_label
    val act = if (dismiss) hide else onAct
    val hasAction = label.isNotEmpty() && act != null
    val largest = rememberLargestText()
    val below = hasAction && (largest || statusVerbStandsBelow(label))
    val verbTag = if (dismiss) "room-status-dismiss" else actTag
    AnimatedVisibility(
        visible = gone != message,
        modifier = modifier,
        enter = motionEnter(fadeIn()),
        exit = motionExit(fadeOut(tween(if (manuallyHidden) 200 else 250, easing = LinearOutSlowInEasing))),
    ) {
        Box(Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER), contentAlignment = Alignment.Center) {
            val scroll = if (largest) Modifier.heightIn(max = 220.dp).verticalScroll(rememberScrollState()) else Modifier
            Column(
                Modifier
                    .padding(bottom = 8.dp)
                    .testTag(tag)
                    .statusDismissible(message, hide)
                    .kitStatusPill(acts = hasAction && !below, refused = line.refused)
                    .then(scroll),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (leadingIcon.isNotEmpty()) {
                        CentraidIcon(iconKey = leadingIcon, tint = StateColor.Green.text, size = 18.dp)
                        Spacer(Modifier.width(10.dp))
                    }
                    KitText(
                        line.sentence, KitType.Row, Surface.ink,
                        Modifier.weight(1f, fill = permille != null).padding(vertical = if (largest) 8.dp else StatusSentenceInset),
                    )
                    if (hasAction && !below) UndoPill(label, act, verbTag)
                }
                if (below) UndoPill(label, act, verbTag, below = true)
                if (permille != null) {
                    KitProgressBar(
                        label = line.sentence, fraction = permille.coerceIn(0, 1000) / 1000f, ink = "textSoft",
                        modifier = Modifier.padding(bottom = StatusSentenceInset),
                    )
                }
            }
        }
    }
}

/** A key of a few words has no room beside the sentence. */
internal fun statusVerbStandsBelow(label: String): Boolean = label.length > 14

/** UNDO, a small filled ink pill at the capsule's trailing end. */
@Composable
internal fun UndoPill(label: String, onClick: () -> Unit, tag: String, below: Boolean = false) {
    // Keep the larger touch area but draw feedback inside the visible pill.
    val interaction = remember { MutableInteractionSource() }
    Box(
        Modifier
            .heightIn(min = KitGeometry.ROW_MIN)
            .clickable(interactionSource = interaction, indication = null, onClick = onClick)
            .padding(start = if (below) 0.dp else 12.dp)
            .padding(vertical = if (below) 8.dp else 0.dp)
            .testTag(tag)
            .semantics { role = Role.Button },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier
                .testTag("$tag-pill")
                .clip(RoundedCornerShape(StatusCornerLimit))
                .background(Surface.ink)
                .indication(interaction, filledHighlight())
                .heightIn(min = 32.dp)
                .padding(horizontal = 14.dp, vertical = if (below) 4.dp else 0.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                label,
                style = kitTextStyle(KitType.Action),
                color = centraidColor("onAccent"),
                maxLines = if (below) Int.MAX_VALUE else 1,
                softWrap = below,
            )
        }
    }
}
