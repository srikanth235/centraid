package org.centraid.android.room.chat

import android.speech.tts.TextToSpeech
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.hideFromAccessibility
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomChatEnded
import centraid.core.v1.RoomChatItem
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatPart
import centraid.core.v1.RoomChatWork
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomFacts
import centraid.core.v1.RoomTone
import org.centraid.android.kit.AppMark
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitWords
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.StatusChipView
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.room.RoomFactsBlock
import org.centraid.android.room.RoomRichText

@Composable
internal fun ChatWorkLine(key: String, work: RoomChatWork) {
    var open by remember(key) { mutableStateOf(false) }
    val expandable = work.steps.isNotEmpty() && !work.running
    Column(Modifier.fillMaxWidth()) {
        Row(
            Modifier
                .heightIn(min = if (expandable) CHAT_TARGET else 0.dp)
                .then(if (expandable) Modifier.clickable(role = Role.Button) { open = !open } else Modifier)
                .testTag("chat-work"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(7.dp),
        ) {
            if (work.running) {
                CircularProgressIndicator(Modifier.size(14.dp), color = Surface.ink, trackColor = Surface.border, strokeWidth = 2.dp)
            } else {
                CentraidIcon(iconKey = "Layers", tint = Surface.meta, size = 14.dp)
            }
            Text(work.label, color = Surface.meta, fontSize = 13.sp, lineHeight = 18.sp, modifier = Modifier.weight(1f, fill = false))
            if (expandable) {
                CentraidIcon(iconKey = if (open) "ChevronUp" else "ChevronRight", tint = Surface.meta, size = 12.dp)
            }
        }
        if (open) {
            Column(Modifier.padding(start = 21.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                work.steps.forEach { step -> Text(step, color = Surface.meta, fontSize = 13.sp, lineHeight = 18.sp) }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun ChatAnswer(message: RoomChatMessage, env: ChatEnv, menu: ChatMenuState) {
    var streamed by remember(message.key) { mutableStateOf(message.streaming) }
    if (message.streaming) streamed = true
    val announce = streamed && !message.streaming
    Box {
    ChatMessageMenu(message, env, menu)
    Column(
        Modifier
            .fillMaxWidth()
            .combinedClickable(onClick = {}, onLongClick = { menu.open = true })
            .semantics {
                if (message.streaming) hideFromAccessibility() else if (announce) liveRegion = LiveRegionMode.Polite
            }
            .testTag("chat-answer"),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (message.parts.isEmpty()) {
            Row(verticalAlignment = Alignment.Bottom) {
                Text(message.text, color = Surface.ink, fontSize = 16.sp, lineHeight = 24.sp, modifier = Modifier.weight(1f, fill = false))
                if (message.streaming) {
                    Box(Modifier.padding(start = 4.dp, bottom = 8.dp).size(8.dp).clip(CircleShape).background(Surface.ink))
                }
            }
        } else {
            message.parts.forEach { part ->
                val copy = part.copy_code
                when {
                    copy != null -> Column(
                        Modifier.fillMaxWidth().background(Surface.fill, RoundedCornerShape(12.dp)).padding(horizontal = 12.dp).padding(bottom = 12.dp),
                    ) {
                        Row(
                            Modifier
                                .align(Alignment.End)
                                .heightIn(min = CHAT_TARGET)
                                .clickable(enabled = copy.enabled, role = Role.Button) { env.onTap(copy.selector_id) }
                                .testTag(copy.selector_id)
                                .padding(horizontal = 4.dp),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CentraidIcon(iconKey = copy.icon, tint = Surface.meta, size = 14.dp)
                            Text(copy.label, color = Surface.meta, fontSize = 14.sp)
                        }
                        Text(
                            part.code,
                            color = Surface.ink,
                            fontFamily = FontFamily.Monospace,
                            modifier = Modifier.horizontalScroll(rememberScrollState()),
                        )
                    }
                    part.rows.isNotEmpty() -> ChatTable(part)
                    else -> RoomRichText(part.prose, env.onTap)
                }
            }
        }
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

/** The vault items an answer named, in one card: one row each, the app's colour on its chip. */
@Composable
internal fun ChatSources(items: List<RoomChatItem>, onTap: (String) -> Unit) {
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(Surface.fill).testTag("chat-sources"),
    ) {
        items.forEachIndexed { index, item ->
            if (index > 0) Box(Modifier.fillMaxWidth().height(1.dp).background(Surface.line))
            ChatSourceRow(item, onTap)
        }
    }
}

@Composable
private fun ChatSourceRow(item: RoomChatItem, onTap: (String) -> Unit) {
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
            ChatSourceMark(item)
            Column(Modifier.weight(1f)) {
                Text(item.title, color = if (item.gone) Surface.meta else Surface.ink, fontSize = 15.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold)
                if (item.meta.isNotEmpty()) {
                    Text(item.meta, color = Surface.meta, fontSize = 13.sp, lineHeight = 18.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                }
            }
            if (item.selector_id.isNotEmpty()) CentraidIcon(iconKey = "ChevronRight", tint = Surface.meta, size = 16.dp)
        }
        item.secret?.let { Box(Modifier.padding(start = 12.dp, end = 12.dp, bottom = 12.dp)) { RoomFactsBlock(RoomFacts(facts = listOf(it), reveal_label = item.reveal_label, hide_label = item.hide_label, copy_label = item.copy_label), onTap) } }
    }
}

@Composable
private fun ChatSourceMark(item: RoomChatItem) {
    val accent = appAccent(item.app_key)
    if (item.app_key == "people" && item.title.isNotBlank()) {
        val initials = item.title.trim().split(' ').filter { it.isNotEmpty() }.take(2).joinToString("") { it.take(1).uppercase() }
        Box(
            Modifier.size(32.dp).clip(RoundedCornerShape(9.dp)).background(accent.tint ?: Surface.card),
            contentAlignment = Alignment.Center,
        ) { Text(initials, color = accent.text, fontSize = 12.sp, fontWeight = FontWeight.SemiBold) }
    } else if (item.app_key.isEmpty()) {
        Box(Modifier.size(32.dp).clip(RoundedCornerShape(9.dp)).background(Surface.card))
    } else {
        AppMark(item.app_key, size = 32.dp)
    }
}

@Composable
internal fun ChatEnded(ended: RoomChatEnded, onTap: (String) -> Unit) {
    val color = if (ended.failed) StateColor.Red.text else Surface.meta
    Row(Modifier.fillMaxWidth().testTag("chat-ended"), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        CentraidIcon(iconKey = if (ended.failed) "AlertCircle" else "Stop", tint = color, size = 16.dp)
        Text(ended.label, color = color, fontSize = 14.sp, modifier = Modifier.weight(1f, fill = false))
        ended.retry?.let { ChatPill(it, onTap) }
    }
}

/** Under the latest finished answer: Copy, Read aloud, Try again, More; icons only, 48 dp targets. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ChatActions(message: RoomChatMessage, env: ChatEnv) {
    val canRead = message.read_aloud_label.isNotEmpty() && env.reader.ready && !env.dictating &&
        message.text.length <= TextToSpeech.getMaxSpeechInputLength()
    val reading = env.reader.key == message.key
    val (copy, rest) = message.actions.partition { it.icon == "Copy" }
    FlowRow(Modifier.fillMaxWidth().offset(x = (-12).dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        copy.forEach { ChatGlyphKey(it.icon, it.label, it.selector_id, Surface.meta, enabled = it.enabled) { env.onTap(it.selector_id) } }
        if (canRead) {
            ChatGlyphKey(
                icon = if (reading) "Stop" else "Volume",
                label = if (reading) message.stop_reading_label else message.read_aloud_label,
                tag = "read-" + message.key,
                tint = Surface.meta,
            ) { env.reader.toggle(message) }
        }
        rest.forEach { ChatGlyphKey(it.icon, it.label, it.selector_id, Surface.meta, enabled = it.enabled) { env.onTap(it.selector_id) } }
        if (message.menu.isNotEmpty()) {
            // Card-only replies may have actions without an answer paragraph to host a menu.
            Box {
                val more = remember(message.key) { ChatMenuState() }
                ChatGlyphKey("MoreHoriz", KitWords.BAND_MORE, "chat-more-" + message.key, Surface.meta) { more.open = true }
                ChatMessageMenu(message, env, more)
            }
        }
    }
}

@Composable
private fun ChatTable(part: RoomChatPart) {
    val right = part.right_columns.toSet()
    val wide = (part.rows.firstOrNull()?.cells?.size ?: 0) > 3
    val shares = columnShares(part.rows.map { it.cells })
    val shape = RoundedCornerShape(12.dp)
    Column(
        Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(Surface.card)
            .border(1.dp, Surface.line, shape)
            .then(if (wide) Modifier.horizontalScroll(rememberScrollState()) else Modifier),
    ) {
        part.rows.forEachIndexed { index, row ->
            if (index > 0) Box(Modifier.fillMaxWidth().height(1.dp).background(Surface.line))
            Row(if (wide) Modifier else Modifier.fillMaxWidth()) {
                row.cells.forEachIndexed { column, cell ->
                    Text(
                        cell,
                        color = Surface.ink,
                        fontWeight = if (index == 0) FontWeight.SemiBold else FontWeight.Normal,
                        textAlign = if (column in right) TextAlign.End else TextAlign.Start,
                        modifier = (if (wide) Modifier.width(148.dp) else Modifier.weight(shares[column]))
                            .padding(horizontal = 12.dp, vertical = 10.dp),
                    )
                }
            }
        }
    }
}
