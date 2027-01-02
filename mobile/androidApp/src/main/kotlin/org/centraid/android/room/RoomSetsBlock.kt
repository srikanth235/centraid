package org.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomCheck
import centraid.core.v1.RoomCheckState
import centraid.core.v1.RoomField
import centraid.core.v1.RoomSetRow
import centraid.core.v1.RoomSets
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.rememberLargestText

private val NUMBER_WIDTH = 28.dp
private val BOX = RoundedCornerShape(10.dp)

@Composable
internal fun RoomSetsBlock(
    sets: RoomSets,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
    bringIntoViewBottomInset: Dp = 0.dp,
) {
    val largest = rememberLargestText()
    Column(
        modifier.fillMaxWidth().padding(horizontal = if (largest) 14.dp else 10.dp, vertical = 4.dp).testTag("block-sets"),
        verticalArrangement = Arrangement.spacedBy(if (largest) 12.dp else 0.dp),
    ) {
        if (!largest) SetHeading(sets.columns)
        sets.rows.forEach { row ->
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                if (largest) {
                    LargeSet(row, sets.columns, onTap, onChange, bringIntoViewBottomInset)
                } else {
                    SetLine(row, onTap, onChange, bringIntoViewBottomInset)
                }
                row.boxes.map { it.error }.filter { it.isNotEmpty() }.forEach { KitText(it, KitType.Meta, StateColor.Red.text) }
            }
        }
    }
}

@Composable
private fun SetHeading(columns: List<String>) {
    Row(Modifier.fillMaxWidth().clearAndSetSemantics { }, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        columns.forEachIndexed { index, words ->
            val place = when (index) {
                0 -> Modifier.width(NUMBER_WIDTH)
                columns.lastIndex -> Modifier.width(KitGeometry.ROW_MIN)
                else -> Modifier.weight(1f)
            }
            KitText(words, KitType.Meta, Surface.meta, place, maxLines = 1, textAlign = TextAlign.Center)
        }
    }
}

@Composable
private fun SetLine(row: RoomSetRow, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit, inset: Dp) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        KitText(row.label, KitType.Row, Surface.meta, Modifier.width(NUMBER_WIDTH).clearAndSetSemantics { }, textAlign = TextAlign.Center)
        KitText(row.last, KitType.Row, Surface.meta, Modifier.weight(1f).said(row.last_a11y), textAlign = TextAlign.Center)
        row.boxes.forEach { NumberBox(it, onTap, onChange, inset) }
        SetTick(row, onTap)
    }
}

@Composable
private fun LargeSet(row: RoomSetRow, columns: List<String>, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit, inset: Dp) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Column(Modifier.weight(1f)) {
            KitText("${columns.getOrElse(0) { "" }} ${row.label}", KitType.Key, Surface.ink, Modifier.clearAndSetSemantics { })
            if (row.last.isNotEmpty()) {
                KitText("${columns.getOrElse(1) { "" }}: ${row.last}", KitType.Row, Surface.meta, Modifier.said(row.last_a11y))
            }
        }
        SetTick(row, onTap)
    }
    Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        row.boxes.forEachIndexed { index, box ->
            Column(Modifier.weight(1f)) {
                KitText(columns.getOrElse(index + 2) { "" }, KitType.Meta, Surface.meta, Modifier.clearAndSetSemantics { })
                Row { NumberBox(box, onTap, onChange, inset) }
            }
        }
    }
}

private fun Modifier.said(words: String): Modifier =
    clearAndSetSemantics { if (words.isNotEmpty()) contentDescription = words }

@Composable
private fun SetTick(row: RoomSetRow, onTap: (String) -> Unit) {
    val state = if (row.ticked) RoomCheckState.ROOM_CHECK_STATE_ON else RoomCheckState.ROOM_CHECK_STATE_OFF
    RoomCheckView(RoomCheck(state = state, selector_id = row.tick_selector_id), onTap, description = row.tick_a11y)
}

@Composable
private fun RowScope.NumberBox(field: RoomField, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit, inset: Dp) {
    val text = field.text ?: return
    Box(
        Modifier
            .weight(1f)
            .heightIn(min = 40.dp)
            .background(Surface.fill, BOX)
            .then(if (field.error.isEmpty()) Modifier else Modifier.border(1.5.dp, StateColor.Red.text, BOX))
            .padding(horizontal = 4.dp),
        contentAlignment = Alignment.Center,
    ) {
        CompositionLocalProvider(LocalFlatFields provides true, LocalLabelHidden provides true) {
            RoomTextField(field.copy(error = ""), text, onChange, onTap, bringIntoViewBottomInset = inset, centred = true)
        }
    }
}
