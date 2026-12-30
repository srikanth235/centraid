package org.centraid.android.room.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatChange
import centraid.core.v1.RoomChatChangeField
import centraid.core.v1.RoomChatChangeRow
import centraid.core.v1.RoomMark
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.InkButton
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.grown
import org.centraid.android.kit.hueColor
import org.centraid.android.kit.kitBorderedCard
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.room.RoomDropdownMenu
import org.centraid.android.room.RoomHairline
import org.centraid.android.room.RoomMarkView

@Composable
internal fun ChatChangeCard(change: RoomChatChange, onTap: (String) -> Unit) {
    val one = oneChange(change)
    if (one == null) ChatChangeList(change, onTap) else ChatChangeOne(one, change, onTap)
}

@Composable
private fun ChatChangeOne(row: RoomChatChangeRow, change: RoomChatChange, onTap: (String) -> Unit) {
    Column(
        Modifier.fillMaxWidth().kitBorderedCard(RoundedCornerShape(20.dp), Surface.line).padding(14.dp).testTag("chat-change"),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(
                Modifier.weight(1f).testTag("chat-change-title").clearAndSetSemantics { contentDescription = row.a11y_label },
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                ChatChangeMark(row.mark, Modifier.padding(top = 1.dp))
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(row.title, style = kitTextStyle(KitType.SheetTitle).copy(fontSize = 19.sp, lineHeight = 24.7.sp), color = Surface.ink)
                    ChatMove(row)
                    row.details.forEach { KitText(it, KitType.Subtitle, Surface.meta) }
                }
            }
            change.dismiss?.let { ChatDismiss(it, onTap) }
        }
        if (change.fields.isNotEmpty()) ChatFields(change, onTap)
        change.confirm?.let { ChatConfirm(it, onTap) }
    }
}

@Composable
private fun ChatChangeList(change: RoomChatChange, onTap: (String) -> Unit) {
    Column(Modifier.fillMaxWidth().kitBorderedCard(borderColor = Surface.line).testTag("chat-change")) {
        change.rows.forEachIndexed { index, row ->
            if (index > 0) RoomHairline()
            ChatChangeRow(row, onTap)
        }
        if (change.remaining.isNotEmpty()) {
            RoomHairline()
            KitText(change.remaining, KitType.Subtitle, Surface.meta, Modifier.padding(horizontal = 14.dp, vertical = 12.dp))
        }
        if (change.fields.isNotEmpty()) {
            RoomHairline()
            Box(Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) { ChatFields(change, onTap) }
        }
        change.confirm?.let {
            RoomHairline()
            Box(Modifier.padding(start = 12.dp, end = 12.dp, top = 10.dp, bottom = 12.dp)) { ChatConfirm(it, onTap) }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ChatChangeRow(row: RoomChatChangeRow, onTap: (String) -> Unit) {
    val choosing = row.selector_id.isNotEmpty()
    Box(
        if (choosing) {
            Modifier
                .toggleable(value = !row.left_out, role = Role.Checkbox) { onTap(row.selector_id) }
                .testTag(row.selector_id)
                .semantics { contentDescription = row.a11y_label }
        } else {
            Modifier.semantics(mergeDescendants = true) { contentDescription = row.a11y_label }
        },
    ) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(horizontal = 14.dp, vertical = 8.dp).clearAndSetSemantics { },
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (choosing) ChatTick(!row.left_out) else ChatChangeMark(row.mark)
            Column(Modifier.weight(1f)) {
                FlowRow(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    itemVerticalAlignment = Alignment.CenterVertically,
                ) {
                    KitText(row.title, KitType.Row, if (row.left_out) Surface.meta else Surface.ink, Modifier.padding(end = 12.dp))
                    ChatMove(row)
                }
                row.details.forEach { KitText(it, KitType.Subtitle, Surface.meta) }
            }
        }
    }
}

@Composable
private fun ChatTick(kept: Boolean) {
    val side = Modifier.size(22.dp.grown())
    if (kept) {
        Box(side.background(Surface.ink, CircleShape), contentAlignment = Alignment.Center) {
            CentraidIcon("Check", tint = Surface.page, size = 14.dp.grown())
        }
    } else {
        Box(side.border(2.dp, Surface.stroke, CircleShape))
    }
}

@Composable
private fun ChatChangeMark(mark: RoomMark?, modifier: Modifier = Modifier) {
    if (mark == null) return
    Box(modifier.size(22.dp.grown()).wrapContentSize(unbounded = true)) { RoomMarkView(mark, onTap = {}, size = 22.dp) }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ChatMove(row: RoomChatChangeRow) {
    if (row.before.isEmpty() && row.after.isEmpty()) return
    val arrow = if (LocalLayoutDirection.current == LayoutDirection.Rtl) "ArrowLeft" else "ArrowRight"
    FlowRow(horizontalArrangement = Arrangement.spacedBy(5.dp), itemVerticalAlignment = Alignment.CenterVertically) {
        if (row.before.isNotEmpty()) KitText(row.before, KitType.Subtitle, Surface.meta)
        if (row.before.isNotEmpty() && row.after.isNotEmpty()) CentraidIcon(arrow, tint = Surface.meta, size = 13.dp.grown())
        if (row.after.isNotEmpty()) {
            Text(
                row.after,
                style = kitTextStyle(KitType.Subtitle).copy(fontWeight = FontWeight.SemiBold),
                color = if (row.left_out) Surface.meta else Surface.ink,
            )
        }
    }
}

@Composable
internal fun ChatDismiss(dismiss: RoomAction, onTap: (String) -> Unit) {
    val hang = Modifier.layout { measurable, _ ->
        val side = CHAT_TARGET.roundToPx()
        val up = 10.dp.roundToPx()
        val key = measurable.measure(Constraints.fixed(side, side))
        layout(side - 12.dp.roundToPx(), side - 2 * up) { key.placeRelative(0, -up) }
    }
    ChatGlyphKey(
        icon = dismiss.icon.ifEmpty { "X" },
        label = dismiss.label,
        tag = dismiss.selector_id,
        tint = Surface.body,
        enabled = dismiss.enabled,
        glyph = 18.dp,
        modifier = hang,
    ) { onTap(dismiss.selector_id) }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ChatFields(change: RoomChatChange, onTap: (String) -> Unit) {
    val mark = change.rows.firstOrNull()?.mark
    val hue = listOf(mark?.check?.hue_key, mark?.glyph?.hue_key, mark?.initials?.hue_key, mark?.dot?.hue_key).firstOrNull { !it.isNullOrEmpty() }
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        change.fields.forEach { ChatField(it, hue, onTap) }
    }
}

@Composable
private fun ChatField(field: RoomChatChangeField, hue: String?, onTap: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    val menu = field.menu
    val opens = menu != null || field.selector_id.isNotEmpty()
    val tag = menu?.selector_id ?: field.selector_id
    Box {
        Row(
            Modifier
                .heightIn(min = CHAT_TARGET)
                .clip(CircleShape)
                .background(Surface.page)
                .then(if (opens) Modifier.clickable(role = Role.Button) { if (menu != null) open = true else onTap(field.selector_id) } else Modifier)
                .testTag(tag.ifEmpty { "chat-field" })
                .semantics(mergeDescendants = true) {
                    contentDescription = listOf(field.a11y_label, field.label).filter(String::isNotEmpty).distinct().joinToString()
                }
                .padding(horizontal = 14.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(7.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (field.icon.isNotEmpty()) CentraidIcon(field.icon, tint = hue?.let { hueColor(it) } ?: Surface.meta, size = 16.dp.grown())
            KitText(field.label, KitType.Action, if (field.missing) Surface.body else Surface.ink, Modifier.weight(1f, fill = false))
            if (opens) CentraidIcon("ChevronDown", tint = Surface.meta, size = 13.dp.grown())
        }
        if (menu != null) {
            RoomDropdownMenu(menu = menu, expanded = open, onDismiss = { open = false }, onTap = { id ->
                open = false
                onTap(id)
            })
        }
    }
}

@Composable
private fun ChatConfirm(confirm: RoomAction, onTap: (String) -> Unit) {
    InkButton(confirm.label, destructive = confirm.destructive, testTag = confirm.selector_id, enabled = confirm.enabled) { onTap(confirm.selector_id) }
}
