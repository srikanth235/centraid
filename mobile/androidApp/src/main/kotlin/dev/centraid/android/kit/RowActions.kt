package dev.centraid.android.kit

import androidx.compose.animation.core.Animatable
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
import androidx.compose.foundation.layout.width
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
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
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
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

private val ACTION_WIDTH = 76.dp

/**
 * A ROW WITH ITS ACTIONS BEHIND IT. Dragging toward the start edge REVEALS them and never
 * performs one: no full swipe, so a slip never deletes (the same rule as iOS's
 * `allowsFullSwipe: false`). A long press opens the same actions as a menu. A row with no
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
    content: @Composable () -> Unit,
) {
    if (actions.isEmpty()) {
        Box(modifier) { content() }
        return
    }
    val swipeActions = actions.filterNot { it.menuOnly }
    val density = LocalDensity.current
    val reveal = with(density) { (ACTION_WIDTH * swipeActions.size).toPx() }
    val offset = remember { Animatable(0f) }
    // THE SETTLE under a finger lifted or a row tapped shut: a spring, or a snap with animations off.
    val settle = motion(spring<Float>())
    val scope = rememberCoroutineScope()
    var menu by remember { mutableStateOf(false) }
    val graphite = appAccent("locker").fill
    Box(modifier) {
        // THE ACTIONS sit behind the row, at the end edge; Delete is the one nearest it.
        Row(Modifier.align(Alignment.CenterEnd).fillMaxHeight()) {
            swipeActions.forEach { action ->
                val fill = when (action.tone) {
                    KitRowAction.Tone.Neutral -> graphite
                    KitRowAction.Tone.Amber -> StateColor.Amber.fill
                    KitRowAction.Tone.Red -> StateColor.Red.fill
                }
                Box(
                    Modifier
                        .width(ACTION_WIDTH)
                        .fillMaxHeight()
                        .background(fill)
                        .clickable {
                            scope.launch { offset.animateTo(0f, settle) }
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
                    Text(action.label, style = kitTextStyle(KitType.Meta), color = Color.White, maxLines = 2, textAlign = TextAlign.Center)
                }
            }
        }
        Box(
            Modifier
                .offset { IntOffset(offset.value.roundToInt(), 0) }
                .background(Surface.card)
                // EVERY ACTION BY NAME FOR A SCREEN READER: the swipe is a gesture it does not make.
                .semantics { customActions = actions.map { action -> CustomAccessibilityAction(action.label) { action.onPress(); true } } }
                .draggable(
                    orientation = Orientation.Horizontal,
                    enabled = swipeActions.isNotEmpty(),
                    state = rememberDraggableState { delta ->
                        scope.launch { offset.snapTo((offset.value + delta).coerceIn(-reveal, 0f)) }
                    },
                    onDragStopped = {
                        scope.launch { offset.animateTo(if (offset.value < -reveal / 2) -reveal else 0f, settle) }
                    },
                )
                .combinedClickable(
                    onClick = {
                        if (offset.value != 0f) scope.launch { offset.animateTo(0f, settle) } else onTap?.invoke()
                    },
                    onLongClick = if (menuOnLongPress) ({ menu = true }) else null,
                ),
        ) {
            content()
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, modifier = Modifier.menuTestIds(), containerColor = Surface.card) {
                actions.forEach { action ->
                    DropdownMenuItem(
                        text = {
                            Text(
                                action.label,
                                color = if (action.tone == KitRowAction.Tone.Red) StateColor.Red.text else Surface.ink,
                            )
                        },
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
