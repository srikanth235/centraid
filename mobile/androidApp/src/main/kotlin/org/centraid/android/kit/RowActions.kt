package org.centraid.android.kit

import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.animation.core.AnimationSpec
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.spring
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.offset
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.hideFromAccessibility
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.constrain
import androidx.compose.ui.unit.dp
import kotlin.math.abs
import kotlin.math.ceil
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

/**
 * ONE ACTION ON A ROW (#1173, the Swipe board): Details, Flag, Delete. The swipe shows the
 * actions that are not [menuOnly] and the long-press menu lists them all, so a row that can be swiped can be reached without a swipe too.
 * The labels are the machine's (`KitWords.DETAILS`, `FLAG`, `DELETE`); what each does is the
 * screen's own event, so [onPress] sends it.
 */
public data class KitRowAction(
    val id: String,
    val label: String,
    val tone: Tone = Tone.Neutral,
    /** In the long-press menu only, not behind the swipe (Move up, Move down, Move to project). */
    val menuOnly: Boolean = false,
    /** A full swipe performs it: only the move to the trash, which Undo and the trash cover. */
    val fullSwipe: Boolean = false,
    /** The glyph above the label on the swipe key and before it in the menu; empty draws the label alone. */
    val icon: String = "",
    val enabled: Boolean = true,
    val opensSubmenu: Boolean = false,
    val onPress: () -> Unit,
) {
    public enum class Tone {
        /** Details: a quiet graphite fill. */
        Neutral,

        /** Flag: the state's amber, because a flag says "look at this". */
        Amber,

        /** Delete: the state's red. */
        Red,
    }
}

/**
 * The long-press menu in the order the menu itself gives. An action of the same name takes its place in that order;
 * one the menu leaves out stays first, except a red one, which goes last.
 */
internal fun menuOrdered(actions: List<KitRowAction>, labels: List<String>): List<KitRowAction> {
    val (listed, extra) = actions.partition { it.label in labels }
    val (last, first) = extra.partition { it.tone == KitRowAction.Tone.Red }
    return first + listed.sortedBy { labels.indexOf(it.label) } + last
}

/** A row a long press lifts, to drag it to a new place. */
public class RowLift(val onDrag: (Float) -> Unit, val onDrop: () -> Unit)

private val ACTION_WIDTH = 76.dp
private const val FULL_SWIPE = 0.6f
private const val OPEN_AT = 0.3f
private const val FLING = 600f

private class RowOffset(private val scope: CoroutineScope) {
    var value by mutableFloatStateOf(0f)
        private set
    private var settle: Job? = null

    fun dragTo(target: Float) {
        settle?.cancel()
        value = target
    }

    fun settleTo(target: Float, spec: AnimationSpec<Float>) {
        settle?.cancel()
        settle = scope.launch {
            animate(value, target, animationSpec = spec) { next, _ -> value = next }
        }
    }
}

/** The ground a row slides over: white in a card, tonal in Android's grouped lists. */
public val LocalRowGround: androidx.compose.runtime.ProvidableCompositionLocal<Color?> =
    androidx.compose.runtime.compositionLocalOf { null }

/**
 * A ROW WITH ITS ACTIONS BEHIND IT. A short drag toward the start edge reveals them; a drag most
 * of the way across moves the row to the trash (behaviour.md; iOS does the same). A long press opens the same actions as a menu. A row with no
 * actions is drawn as it is.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
public fun KitSwipeRow(
    actions: List<KitRowAction>,
    modifier: Modifier = Modifier,
    onTap: (() -> Unit)? = null,
    /** False where a long press does something else (it lifts a row to reorder it). */
    menuOnLongPress: Boolean = true,
    /** Long press and drag moves the row; long press alone still opens the menu. */
    lift: RowLift? = null,
    menuActions: List<KitRowAction> = actions,
    content: @Composable () -> Unit,
) {
    if (actions.isEmpty()) {
        Box(modifier) { content() }
        return
    }
    val swipeActions = actions.filterNot { it.menuOnly }
    val density = LocalDensity.current
    val reveal = with(density) { (ACTION_WIDTH * swipeActions.size).toPx() }
    val scope = rememberCoroutineScope()
    val offset = remember { RowOffset(scope) }
    var width by remember { mutableIntStateOf(0) }
    val full = swipeActions.lastOrNull { it.fullSwipe }
    // THE SETTLE under a finger lifted or a row tapped shut: a spring, or a snap with animations off.
    val settle = motion(spring<Float>())
    var menu by remember { mutableStateOf(false) }
    val graphite = appAccent("locker").fill
    Box(modifier.onSizeChanged { width = it.width }) {
        // THE ACTIONS sit behind the row, at the end edge; Delete is the one nearest it.
        Row(Modifier.matchParentSize(), horizontalArrangement = Arrangement.End) {
            swipeActions.forEach { action ->
                val fill = when (action.tone) {
                    KitRowAction.Tone.Neutral -> graphite
                    KitRowAction.Tone.Amber -> StateColor.Amber.fill
                    KitRowAction.Tone.Red -> StateColor.Red.fill
                }
                Box(
                    Modifier
                        .layout { measurable, constraints ->
                            val share = ceil(maxOf(reveal, -offset.value) / swipeActions.size).toInt()
                            val key = measurable.measure(constraints.constrain(Constraints.fixedWidth(share)))
                            layout(key.width, key.height) { key.place(0, 0) }
                        }
                        .fillMaxHeight()
                        .clipToBounds()
                        .background(fill)
                        .clickable {
                            offset.settleTo(0f, settle)
                            action.onPress()
                        }
                        .testTag("row-action-${action.id}")
                        // BEHIND THE ROW, NOT ON IT: while the row is shut these keys are covered, so a screen reader
                        // would land on a button nobody can see (and read the same word once per row). Its actions are
                        // the row's own custom actions below, and the row's long press is the same menu.
                        .semantics {
                            role = Role.Button
                            if (offset.value > -1f) hideFromAccessibility()
                        },
                    contentAlignment = Alignment.Center,
                ) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        if (action.icon.isNotEmpty()) CentraidIcon(iconKey = action.icon, tint = Color.White, size = 20.dp)
                        Text(action.label, style = kitTextStyle(KitType.Meta), color = Color.White, maxLines = 2, textAlign = TextAlign.Center)
                    }
                }
            }
        }
        Box(
            Modifier
                .offset { IntOffset(offset.value.roundToInt(), 0) }
                .background(LocalRowGround.current ?: Surface.card)
                // EVERY ACTION BY NAME FOR A SCREEN READER: the swipe is a gesture it does not make.
                .semantics { customActions = menuActions.filter { it.enabled }.map { action -> CustomAccessibilityAction(action.label) { action.onPress(); true } } }
                .draggable(
                    orientation = Orientation.Horizontal,
                    enabled = swipeActions.isNotEmpty(),
                    state = rememberDraggableState { delta ->
                        val limit = if (full == null) reveal else maxOf(reveal, width.toFloat())
                        offset.dragTo((offset.value + delta).coerceIn(-limit, 0f))
                    },
                    onDragStopped = { velocity ->
                        if (full != null && width > 0 && offset.value < -maxOf(width * FULL_SWIPE, reveal)) {
                            offset.settleTo(0f, settle)
                            full.onPress()
                        } else {
                            val opens = if (abs(velocity) > FLING) velocity < 0f else offset.value < -reveal * OPEN_AT
                            offset.settleTo(if (opens) -reveal else 0f, settle)
                        }
                    },
                )
                .then(
                    if (lift == null) {
                        Modifier.combinedClickable(
                            onClick = {
                                if (offset.value != 0f) offset.settleTo(0f, settle) else onTap?.invoke()
                            },
                            onLongClick = if (menuOnLongPress) ({ menu = true }) else null,
                        )
                    } else {
                        Modifier
                            .clickable {
                                if (offset.value != 0f) offset.settleTo(0f, settle) else onTap?.invoke()
                            }
                            .pointerInput(lift) {
                                var moved = 0f
                                detectDragGesturesAfterLongPress(
                                    onDragStart = { moved = 0f },
                                    onDrag = { change, amount ->
                                        change.consume()
                                        moved += kotlin.math.abs(amount.y)
                                        lift.onDrag(amount.y)
                                    },
                                    onDragEnd = {
                                        lift.onDrop()
                                        if (moved < viewConfiguration.touchSlop) menu = true
                                    },
                                    onDragCancel = { lift.onDrop() },
                                )
                            }
                    },
                ),
        ) {
            content()
            KitMenu(expanded = menu, onDismissRequest = { menu = false }, modifier = Modifier.menuTestIds(), containerColor = Surface.card) {
                val apart = menuActions.indexOfFirst { it.tone == KitRowAction.Tone.Red }
                menuActions.forEachIndexed { index, action ->
                    if (index > 0 && index == apart) KitMenuDivider()
                    KitMenuAction(
                        label = action.label,
                        icon = action.icon,
                        destructive = action.tone == KitRowAction.Tone.Red,
                        enabled = action.enabled,
                        opens = action.opensSubmenu,
                        onClick = {
                            menu = false
                            action.onPress()
                        },
                        modifier = Modifier.testTag("row-menu-${action.id}"),
                    )
                }
            }
        }
    }
}
