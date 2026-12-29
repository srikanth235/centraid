package org.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomRow
import org.centraid.android.kit.RowLift
import org.centraid.android.kit.Surface
import kotlin.math.abs

/**
 * Where a dragged row lands: the selector of the movable row it now stands before, "" when it is
 * last, or null when it did not leave its place.
 */
internal fun droppedBefore(ids: List<String>, heights: List<Int>, from: Int, dragged: Float): String? {
    val tops = heights.runningFold(0) { sum, height -> sum + height }
    val centre = tops[from] + heights[from] / 2f + dragged
    val others = ids.indices.filter { it != from }
    val to = others.count { tops[it] + heights[it] / 2f < centre }
    if (to == from) return null
    return others.drop(to).firstOrNull { ids[it].isNotEmpty() }?.let { ids[it] }.orEmpty()
}

/** A group of rows where the ones Rust marks movable can be dragged to another place. */
@Composable
internal fun ReorderRows(
    rows: List<RoomRow>,
    onChange: (RoomChange) -> Unit,
    rowSpacing: Dp = GROUP_GAP,
    row: @Composable (Int, RowLift?) -> Unit,
) {
    if (rows.none { it.move_selector_id.isNotEmpty() }) {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(rowSpacing)) {
            rows.indices.forEach { row(it, null) }
        }
        return
    }
    val heights = remember(rows.size) { mutableStateListOf<Int>().apply { repeat(rows.size) { add(0) } } }
    var lifted by remember { mutableIntStateOf(-1) }
    var dragged by remember { mutableFloatStateOf(0f) }
    var seq by remember { mutableIntStateOf(0) }
    val inCard = LocalBlockInCard.current
    val rightToLeft = LocalLayoutDirection.current == LayoutDirection.Rtl
    val now by rememberUpdatedState(rows)
    val change by rememberUpdatedState(onChange)

    fun drop(index: Int) {
        val ids = now.map { if (it.move_selector_id.isEmpty()) "" else it.selector_id }
        val before = droppedBefore(ids, heights.toList(), index, dragged) ?: return
        seq += 1
        change(RoomChange(selector_id = now[index].move_selector_id, seq = seq.toLong(), option = before))
    }

    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(rowSpacing)) {
        rows.forEachIndexed { index, item ->
            val lift = remember(item.selector_id) { RowLift() }.takeIf { item.move_selector_id.isNotEmpty() }
            Box(
                Modifier
                    .onSizeChanged { if (index < heights.size) heights[index] = it.height }
                    .zIndex(if (lifted == index) 1f else 0f)
                    .then(
                        if (lift == null) {
                            Modifier
                        } else {
                            Modifier.pointerInput(index, lift, item.move_grip, rightToLeft) {
                                dragsRow(
                                    grip = if (item.move_grip) ROW_GRIP.toPx() else 0f,
                                    rightToLeft = rightToLeft,
                                    onDrag = { delta ->
                                        if (lifted != index) dragged = 0f
                                        lifted = index
                                        dragged += delta
                                    },
                                    onDrop = { still ->
                                        if (still) lift.menu = true else if (lifted == index) drop(index)
                                        lifted = -1
                                    },
                                    onCancel = { lifted = -1 },
                                )
                            }
                        },
                    ),
            ) {
                Box(
                    Modifier
                        .graphicsLayer { translationY = if (lifted == index) dragged else 0f }
                        .then(if (lifted == index && inCard) Modifier.background(Surface.card) else Modifier),
                ) { row(index, lift) }
            }
        }
    }
}

internal val ROW_GRIP = 40.dp

/**
 * A finger that moves a row: at once from the row's first [grip] pixels, from elsewhere after a hold. This belongs on
 * a box that stays where it is; on one that follows the finger, every second move looks like no move.
 */
private suspend fun PointerInputScope.dragsRow(
    grip: Float,
    rightToLeft: Boolean,
    onDrag: (Float) -> Unit,
    onDrop: (still: Boolean) -> Unit,
    onCancel: () -> Unit,
) = awaitEachGesture {
    val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
    val start = if (rightToLeft) size.width - down.position.x else down.position.x
    val lifts = withTimeoutOrNull(viewConfiguration.longPressTimeoutMillis) {
        var lifts: Boolean? = null
        while (lifts == null) {
            val finger = awaitPointerEvent(PointerEventPass.Initial).changes.firstOrNull { it.id == down.id }
            val way = finger?.let { it.position - down.position } ?: Offset.Zero
            if (finger?.pressed != true) lifts = false
            else if (way.getDistance() > viewConfiguration.touchSlop) lifts = start < grip && abs(way.y) > abs(way.x)
        }
        lifts
    } ?: true
    if (!lifts) return@awaitEachGesture
    var moved = 0f
    var dropped = false
    try {
        while (!dropped) {
            val finger = awaitPointerEvent(PointerEventPass.Initial).changes.firstOrNull { it.id == down.id } ?: break
            val delta = finger.positionChange().y
            finger.consume()
            dropped = !finger.pressed
            moved += abs(delta)
            if (delta != 0f) onDrag(delta)
        }
    } finally {
        if (dropped) onDrop(moved < viewConfiguration.touchSlop) else onCancel()
    }
}
