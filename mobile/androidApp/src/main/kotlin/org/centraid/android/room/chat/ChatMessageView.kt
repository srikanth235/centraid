package org.centraid.android.room.chat

import android.content.Intent
import android.speech.tts.TextToSpeech
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import org.centraid.android.kit.appAccent
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.ui.semantics.Role
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChatEdit
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatVersions
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitMenu
import org.centraid.android.kit.KitMenuItem
import org.centraid.android.kit.KitType
import org.centraid.android.kit.SheetRoom
import org.centraid.android.kit.Surface
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.navigationChevron
import org.centraid.android.kit.rememberInsetPress
import org.centraid.android.room.rememberRoomText

/** What a message needs from the thread around it. */
internal class ChatEnv(
    val onTap: (String) -> Unit,
    val onChange: (RoomChange) -> Unit,
    val reader: ChatReader,
    val dictating: Boolean,
)

private class ChatHeld {
    var open by mutableStateOf(false)
    var at by mutableIntStateOf(0)
    var selecting by mutableStateOf(false)
}

private class ChatMenu(val entries: List<ChatMenuEntry>, val held: ChatHeld, val choose: (ChatMenuEntry) -> Unit)

private val CARRIES_THE_MENU = setOf(ChatPart.QUESTION, ChatPart.TALK, ChatPart.LEAD, ChatPart.ENDED)

@Composable
private fun chatMenuFor(message: RoomChatMessage, env: ChatEnv): ChatMenu {
    val context = LocalContext.current
    val held = remember(message.key) { ChatHeld() }
    val canRead = env.reader.ready && !env.dictating && message.text.length <= TextToSpeech.getMaxSpeechInputLength()
    return ChatMenu(chatMenu(message, canRead, reading = env.reader.key == message.key), held) { entry ->
        when (entry) {
            is ChatMenuEntry.Core -> env.onTap(entry.action.selector_id)
            is ChatMenuEntry.SelectText -> held.selecting = true
            is ChatMenuEntry.ReadAloud -> env.reader.toggle(message)
            is ChatMenuEntry.Share -> context.startActivity(
                Intent.createChooser(
                    Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, message.text),
                    null,
                ),
            )
        }
    }
}

@Composable
internal fun ChatMessageView(message: RoomChatMessage, env: ChatEnv, modifier: Modifier = Modifier) {
    val menu = chatMenuFor(message, env)
    val first = remember(message.key) { message.text }
    val parts = chatParts(message)
    val carrier = parts.firstOrNull { it in CARRIES_THE_MENU }
    val said = if (!message.streaming && message.text != first) Modifier.semantics { liveRegion = LiveRegionMode.Polite } else Modifier
    val column: @Composable (Modifier) -> Unit = { held ->
        Column(held.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(if (message.mine || message.ended != null) 8.dp else 12.dp)) {
            parts.forEach { part -> ChatPartView(part, message, env, menu, if (part == carrier) said.chatActions(menu) else said) }
        }
    }
    Box(modifier.fillMaxWidth().alpha(if (message.dimmed) 0.4f else 1f)) {
        if (message.mine) {
            column(Modifier)
        } else {
            column(Modifier.chatHold(menu))
            Box(Modifier.offset { IntOffset(0, menu.held.at) }) { ChatMessageMenu(message, menu) }
        }
    }
}

@Composable
private fun ChatPartView(part: ChatPart, message: RoomChatMessage, env: ChatEnv, menu: ChatMenu, said: Modifier) {
    val reply = message.reply
    when (part) {
        ChatPart.QUESTION -> ChatQuestion(message, menu, said)
        ChatPart.EDIT -> message.edit?.let { ChatEditField(it, env) }
        ChatPart.VERSIONS -> message.versions?.let { ChatVersions(it, env.onTap) }
        ChatPart.LOOKING -> ChatLooking(message.looking)
        ChatPart.TALK -> ChatTalk(message, env.onTap, said)
        ChatPart.LEAD -> reply?.let {
            val dismiss = message.change?.takeIf { change -> oneChange(change) == null }?.dismiss
            if (dismiss == null) {
                ChatLead(it, env.onTap, said)
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Box(Modifier.weight(1f)) { ChatLead(it, env.onTap, said) }
                    ChatDismiss(dismiss, env.onTap)
                }
            }
        }
        ChatPart.STATUS -> ChatStatus(message.chips)
        ChatPart.ITEMS -> ChatItems(message.items, env.onTap)
        ChatPart.CHANGE -> message.change?.let { ChatChangeCard(it, env.onTap) }
        ChatPart.GRAPH -> reply?.graph?.let { ChatGraphCard(it, env.onTap) }
        ChatPart.ROWS -> reply?.let { ChatRows(it, env.onTap) }
        ChatPart.MORE -> reply?.takeIf { it.rows.isEmpty() }?.let { ChatRows(it, env.onTap) }
        ChatPart.ADD -> reply?.takeIf { it.rows.isEmpty() && it.more == null }?.let { ChatRows(it, env.onTap) }
        ChatPart.PHOTOS -> reply?.photos?.let { ChatPhotos(it, env.onTap) }
        ChatPart.FACES -> reply?.let { ChatFaces(it.faces, env.onTap) }
        ChatPart.SOURCE -> reply?.source?.let { ChatSource(it, env.onTap) }
        ChatPart.NOTE -> reply?.let { ChatNote(it.note) }
        ChatPart.BUTTONS -> reply?.let { ChatButtons(it.buttons, env.onTap) }
        ChatPart.ENDED -> message.ended?.let { ChatEnded(it, env.onTap, said) }
    }
}

@Composable
private fun Modifier.chatHold(menu: ChatMenu): Modifier {
    if (menu.entries.isEmpty()) return this
    val haptics = LocalHapticFeedback.current
    return pointerInput(menu.held) {
        detectTapGestures(onLongPress = { at ->
            menu.held.at = at.y.toInt()
            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
            menu.held.open = true
        })
    }
}

private fun Modifier.chatActions(menu: ChatMenu): Modifier = if (menu.entries.isEmpty()) this else semantics {
    onLongClick {
        menu.held.open = true
        true
    }
    customActions = menu.entries.filter { it.enabled }.map { entry ->
        CustomAccessibilityAction(entry.label) {
            menu.choose(entry)
            true
        }
    }
}

@Composable
private fun ChatQuestion(message: RoomChatMessage, menu: ChatMenu, modifier: Modifier) {
    BoxWithConstraints(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) {
        val limit = maxWidth * 0.78f
        Box {
            Text(
                message.text,
                style = kitTextStyle(KitType.Row).copy(lineHeight = 22.sp).asWritten(),
                color = Surface.ink,
                modifier = modifier
                    .widthIn(max = limit)
                    .clip(RoundedCornerShape(20.dp, 20.dp, 4.dp, 20.dp))
                    .background(Surface.fill)
                    .chatHold(menu)
                    .padding(horizontal = 16.dp, vertical = 10.dp)
                    .testTag("chat-question"),
            )
            ChatMessageMenu(message, menu)
        }
    }
}

@Composable
private fun ChatVersions(versions: RoomChatVersions, onTap: (String) -> Unit) {
    Box(Modifier.fillMaxWidth().height(32.dp)) {
    Row(
        Modifier.fillMaxWidth().wrapContentHeight(Alignment.CenterVertically, unbounded = true),
        horizontalArrangement = Arrangement.End,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        listOf(versions.earlier, versions.later).forEachIndexed { index, action ->
            if (index == 1) ChatText(versions.label, KitType.Meta, Surface.meta)
            ChatGlyphKey(
                icon = LocalLayoutDirection.current.navigationChevron(back = index == 0),
                label = action?.label.orEmpty(),
                tag = action?.selector_id?.ifEmpty { null } ?: "chat-version-$index",
                tint = if (action?.enabled == true) Surface.ink else Surface.meta,
                enabled = action?.enabled == true,
                glyph = 18.dp,
                modifier = Modifier.alpha(if (action?.enabled == true) 1f else 0.4f),
            ) { action?.let { env -> onTap(env.selector_id) } }
        }
    }
    }
}

@Composable
private fun ChatEditField(edit: RoomChatEdit, env: ChatEnv) {
    val draft = edit.draft
    val state = rememberRoomText(edit.text_selector_id, draft?.value_.orEmpty(), draft?.accepted_seq ?: 0L, env.onChange)
    val focus = remember { FocusRequester() }
    LaunchedEffect(edit.text_selector_id) { runCatching { focus.requestFocus() } }
    Column(
        Modifier
            .fillMaxWidth()
            .background(Surface.card, RoundedCornerShape(22.dp))
            .border(1.5.dp, Surface.ink, RoundedCornerShape(22.dp))
            .padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 4.dp),
    ) {
        BasicTextField(
            value = state.value,
            onValueChange = { next ->
                state.onEdit(next, draft?.max_chars ?: 0)?.let { (value, seq) ->
                    env.onChange(RoomChange(selector_id = edit.text_selector_id, seq = seq, text = value))
                }
            },
            textStyle = LocalTextStyle.current.copy(color = Surface.ink, fontSize = 16.sp, lineHeight = 24.sp).asWritten(),
            cursorBrush = SolidColor(Surface.ink),
            modifier = Modifier.fillMaxWidth().focusRequester(focus).testTag("chat-edit-field"),
        )
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically) {
            edit.cancel?.let { cancel ->
                ChatLinkKey(cancel.label, cancel.selector_id, Surface.meta, cancel.enabled) { env.onTap(cancel.selector_id) }
            }
            edit.send?.let { send ->
                val shell = appAccent("")
                val press = rememberInsetPress()
                Box(
                    Modifier
                        .heightIn(min = CHAT_TARGET)
                        .then(press.button(send.enabled) { env.onTap(send.selector_id) })
                        .testTag(send.selector_id),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        send.label,
                        color = if (send.enabled) shell.onFill else Surface.meta,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold,
                        modifier = press.face(filled = send.enabled)
                            .background(if (send.enabled) shell.fill else Surface.border)
                            .padding(horizontal = 18.dp, vertical = 8.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun ChatLinkKey(label: String, tag: String, color: Color, enabled: Boolean, onClick: () -> Unit) {
    Box(
        Modifier
            .heightIn(min = CHAT_TARGET)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = 12.dp)
            .testTag(tag),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = if (enabled) color else Surface.meta, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
private fun ChatMessageMenu(message: RoomChatMessage, menu: ChatMenu) {
    val held = menu.held
    KitMenu(expanded = held.open && menu.entries.isNotEmpty(), onDismissRequest = { held.open = false }) {
        menu.entries.forEach { entry ->
            val icon = when (entry) {
                is ChatMenuEntry.Core -> entry.action.icon
                is ChatMenuEntry.SelectText -> "Lines"
                is ChatMenuEntry.ReadAloud -> if (entry.reading) "Stop" else "Volume"
                is ChatMenuEntry.Share -> "Share"
            }
            KitMenuItem(
                text = { Text(entry.label) },
                leadingIcon = if (icon.isNotEmpty()) {
                    { CentraidIcon(iconKey = icon, tint = Surface.ink, size = 18.dp) }
                } else {
                    null
                },
                enabled = entry.enabled,
                modifier = Modifier.testTag("chat-menu-" + entry::class.simpleName),
                onClick = {
                    held.open = false
                    menu.choose(entry)
                },
            )
        }
    }
    if (held.selecting) {
        SheetRoom(title = message.select_text_label, onDismiss = { held.selecting = false }, expanded = true) {
            SelectionContainer {
                Text(
                    message.text,
                    color = Surface.ink,
                    fontSize = 16.sp,
                    lineHeight = 24.sp,
                    modifier = Modifier.padding(horizontal = 20.dp).testTag("chat-select-text"),
                )
            }
        }
    }
}
