package org.centraid.android.room.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.hideFromAccessibility
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChatEnded
import centraid.core.v1.RoomChatItem
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomFacts
import centraid.core.v1.RoomTone
import org.centraid.android.kit.AppMark
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitType
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.StatusChipView
import org.centraid.android.kit.Surface
import org.centraid.android.kit.grown
import org.centraid.android.kit.kitCard
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.navigationChevron
import org.centraid.android.room.GrowingDot
import org.centraid.android.room.RoomFactsBlock
import org.centraid.android.room.RoomRichText
import org.centraid.android.room.isWords

@Composable
internal fun ChatLooking(looking: String) {
    Row(
        Modifier.fillMaxWidth().semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }.testTag("chat-looking"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        CircularProgressIndicator(
            Modifier.size(14.dp).clearAndSetSemantics { },
            color = Surface.ink,
            trackColor = Surface.border,
            strokeWidth = 2.dp,
        )
        ChatText(looking, KitType.Meta, Surface.meta)
    }
}

@Composable
internal fun ChatTalk(message: RoomChatMessage, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    val words = kitTextStyle(KitType.Row).copy(fontSize = 18.sp, lineHeight = 26.sp).asWritten()
    val last = message.parts.lastOrNull()
    Column(
        modifier
            .fillMaxWidth()
            .semantics(mergeDescendants = true) { if (message.streaming) hideFromAccessibility() }
            .testTag("chat-talk"),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        message.parts.forEach { part ->
            val copy = part.copy_code
            if (copy != null) ChatCode(part.code, copy, onTap)
            else RoomRichText(part.prose, onTap, words = words, growing = message.streaming && part === last)
        }
        if (message.streaming && last?.prose?.lastOrNull()?.isWords() != true) GrowingDot()
    }
}

@Composable
private fun ChatCode(code: String, copy: RoomAction, onTap: (String) -> Unit) {
    Column(
        Modifier.fillMaxWidth().background(Surface.fill, RoundedCornerShape(12.dp)).padding(start = 12.dp, end = 12.dp, top = 8.dp, bottom = 10.dp),
    ) {
        Row(
            Modifier
                .align(Alignment.End)
                .zIndex(1f)
                .slimTarget(18.dp)
                .clickable(enabled = copy.enabled, role = Role.Button) { onTap(copy.selector_id) }
                .testTag(copy.selector_id)
                .widthIn(min = CHAT_TARGET),
            horizontalArrangement = Arrangement.spacedBy(4.dp, Alignment.End),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            CentraidIcon(iconKey = copy.icon, tint = Surface.meta, size = 14.dp.grown())
            ChatText(copy.label, KitType.Meta, Surface.meta)
        }
        CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
            Text(
                code,
                style = kitTextStyle(KitType.Meta).copy(fontFamily = FontFamily.Monospace, lineHeight = 19.5.sp),
                color = Surface.ink,
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ChatStatus(chips: List<RoomChip>) {
    FlowRow(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        chips.forEach { chip ->
            if (chip.icon.isEmpty()) {
                StatusChipView(chip)
            } else {
                val color = if (chip.tone == RoomTone.ROOM_TONE_WARNING) StateColor.Red.text else Surface.meta
                Row(Modifier.padding(vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    CentraidIcon(iconKey = chip.icon, tint = color, size = 14.dp)
                    Text(chip.label, color = color, fontSize = 14.sp)
                }
            }
        }
    }
}

@Composable
internal fun ChatItems(items: List<RoomChatItem>, onTap: (String) -> Unit) {
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(Surface.fill).testTag("chat-items"),
    ) {
        items.forEachIndexed { index, item ->
            if (index > 0) Box(Modifier.fillMaxWidth().height(1.dp).background(Surface.line))
            ChatItemRow(item, onTap)
        }
    }
}

@Composable
private fun ChatItemRow(item: RoomChatItem, onTap: (String) -> Unit) {
    Column(
        Modifier
            .fillMaxWidth()
            .then(if (item.selector_id.isNotEmpty()) Modifier.clickable(role = Role.Button) { onTap(item.selector_id) }.testTag(item.selector_id) else Modifier)
            .alpha(if (item.gone) 0.6f else 1f),
    ) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = CHAT_TARGET).padding(12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (item.app_key.isEmpty()) Box(Modifier.size(32.dp).kitCard(RoundedCornerShape(9.dp))) else AppMark(item.app_key, size = 32.dp)
            Column(Modifier.weight(1f)) {
                Text(item.title, color = if (item.gone) Surface.meta else Surface.ink, fontSize = 15.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold)
                if (item.meta.isNotEmpty()) {
                    Text(item.meta, color = Surface.meta, fontSize = 13.sp, lineHeight = 18.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                }
            }
            if (item.selector_id.isNotEmpty()) CentraidIcon(LocalLayoutDirection.current.navigationChevron(back = false), tint = Surface.meta, size = 16.dp)
        }
        item.secret?.let { Box(Modifier.padding(start = 12.dp, end = 12.dp, bottom = 12.dp)) { RoomFactsBlock(RoomFacts(facts = listOf(it), reveal_label = item.reveal_label, hide_label = item.hide_label, copy_label = item.copy_label), onTap) } }
    }
}

@Composable
internal fun ChatEnded(ended: RoomChatEnded, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    if (!ended.failed) return ChatText(ended.label, KitType.Meta, Surface.meta, modifier.testTag("chat-ended"))
    Row(Modifier.fillMaxWidth().testTag("chat-ended"), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        CentraidIcon(iconKey = "AlertCircle", tint = StateColor.Red.text, size = 16.dp.grown())
        ChatText(ended.label, KitType.Subtitle, StateColor.Red.text, modifier.weight(1f, fill = false))
        ended.retry?.let { ChatPill(it, onTap) }
    }
}
