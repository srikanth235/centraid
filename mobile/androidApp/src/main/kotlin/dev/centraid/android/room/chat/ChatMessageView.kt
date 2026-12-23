package dev.centraid.android.room.chat

import android.content.Intent
import android.speech.tts.TextToSpeech
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import dev.centraid.android.kit.appAccent
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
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
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChatEdit
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatVersions
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.KitMenu
import dev.centraid.android.kit.KitMenuItem
import dev.centraid.android.kit.SheetRoom
import dev.centraid.android.kit.Surface
import dev.centraid.android.room.RoomTextState

/** What a message needs from the thread around it. */
internal class ChatEnv(
    val onTap: (String) -> Unit,
    val onChange: (RoomChange) -> Unit,
    val reader: ChatReader,
    val dictating: Boolean,
)

/** The state of one message's long-press menu and the sheet it can open. */
internal class ChatMenuState {
    var open by mutableStateOf(false)
    var selecting by mutableStateOf(false)
}

@Composable
internal fun ChatMessageView(message: RoomChatMessage, env: ChatEnv, modifier: Modifier = Modifier) {
    val menu = remember(message.key) { ChatMenuState() }
    Column(
        modifier.fillMaxWidth().alpha(if (message.dimmed) 0.4f else 1f),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        chatParts(message).forEach { part ->
            when (part) {
                ChatPart.QUESTION -> ChatQuestion(message, env, menu)
                ChatPart.EDIT -> message.edit?.let { ChatEditField(it, env) }
                ChatPart.VERSIONS -> message.versions?.let { ChatVersions(it, env.onTap) }
                ChatPart.WORK -> message.work?.let { ChatWorkLine(message.key, it) }
                ChatPart.ANSWER -> ChatAnswer(message, env, menu)
                ChatPart.STATUS -> ChatStatus(message.chips)
                ChatPart.SOURCES -> ChatSources(message.items, env.onTap)
                ChatPart.CHANGE -> message.change?.let { ChatChangeView(it, env.onTap) }
                ChatPart.ENDED -> message.ended?.let { ChatEnded(it, env.onTap) }
                ChatPart.REPLY_CHIPS -> ChatChips(message.reply_chips, env.onTap)
                ChatPart.ACTIONS -> ChatActions(message, env, menu)
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ChatQuestion(message: RoomChatMessage, env: ChatEnv, menu: ChatMenuState) {
    BoxWithConstraints(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) {
        val limit = maxWidth * 0.78f
        Box {
        Text(
            message.text,
            color = Surface.ink,
            fontSize = 16.sp,
            lineHeight = 24.sp,
            modifier = Modifier
                .widthIn(max = limit)
                .background(Surface.fill, RoundedCornerShape(20.dp, 20.dp, 6.dp, 20.dp))
                .combinedClickable(onClick = {}, onLongClick = { menu.open = true })
                .padding(horizontal = 14.dp, vertical = 10.dp)
                .testTag("chat-question"),
        )
        ChatMessageMenu(message, env, menu)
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
        listOf("ChevronLeft" to versions.earlier, "ChevronRight" to versions.later).forEachIndexed { index, (icon, action) ->
            if (index == 1) Text(versions.label, color = Surface.meta, fontSize = 13.sp)
            ChatGlyphKey(
                icon = icon,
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
    val state = remember(edit.text_selector_id) { RoomTextState(draft?.value_.orEmpty(), draft?.accepted_seq ?: 0L) }
    var text by remember(edit.text_selector_id) { mutableStateOf(state.value) }
    LaunchedEffect(draft?.value_, draft?.accepted_seq) {
        if (draft != null && state.onRustUpdate(draft.value_, draft.accepted_seq)) text = state.value
    }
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
            value = text,
            onValueChange = { next ->
                state.onEdit(next, draft?.max_chars ?: 0)?.let { (value, seq) ->
                    text = value
                    env.onChange(RoomChange(selector_id = edit.text_selector_id, seq = seq, text = value))
                }
            },
            textStyle = LocalTextStyle.current.copy(color = Surface.ink, fontSize = 16.sp, lineHeight = 24.sp),
            cursorBrush = SolidColor(Surface.ink),
            modifier = Modifier.fillMaxWidth().focusRequester(focus).testTag("chat-edit-field"),
        )
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically) {
            edit.cancel?.let { cancel ->
                ChatLinkKey(cancel.label, cancel.selector_id, Surface.meta, cancel.enabled) { env.onTap(cancel.selector_id) }
            }
            edit.send?.let { send ->
                val shell = appAccent("")
                Box(
                    Modifier
                        .heightIn(min = CHAT_TARGET)
                        .clickable(enabled = send.enabled, role = Role.Button) { env.onTap(send.selector_id) }
                        .testTag(send.selector_id),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        send.label,
                        color = if (send.enabled) shell.onFill else Surface.meta,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier
                            .background(if (send.enabled) shell.fill else Surface.border, CircleShape)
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

/** Long-press and the More key open the same menu; Select text opens a plain sheet. */
@Composable
internal fun ChatMessageMenu(message: RoomChatMessage, env: ChatEnv, menu: ChatMenuState) {
    val context = LocalContext.current
    val canRead = env.reader.ready && !env.dictating && message.text.length <= TextToSpeech.getMaxSpeechInputLength()
    val reading = env.reader.key == message.key
    val entries = chatMenu(message, canRead, reading)
    KitMenu(expanded = menu.open && entries.isNotEmpty(), onDismissRequest = { menu.open = false }) {
        entries.forEach { entry ->
            val (label, icon) = when (entry) {
                is ChatMenuEntry.Core -> entry.action.label to entry.action.icon
                is ChatMenuEntry.SelectText -> entry.label to "Lines"
                is ChatMenuEntry.ReadAloud -> entry.label to if (entry.reading) "Stop" else "Volume"
                is ChatMenuEntry.Share -> entry.label to "Share"
            }
            KitMenuItem(
                text = { Text(label) },
                leadingIcon = if (icon.isNotEmpty()) {
                    { CentraidIcon(iconKey = icon, tint = Surface.ink, size = 18.dp) }
                } else {
                    null
                },
                enabled = (entry as? ChatMenuEntry.Core)?.action?.enabled ?: true,
                modifier = Modifier.testTag("chat-menu-" + entry::class.simpleName),
                onClick = {
                    menu.open = false
                    when (entry) {
                        is ChatMenuEntry.Core -> env.onTap(entry.action.selector_id)
                        is ChatMenuEntry.SelectText -> menu.selecting = true
                        is ChatMenuEntry.ReadAloud -> env.reader.toggle(message)
                        is ChatMenuEntry.Share -> context.startActivity(
                            Intent.createChooser(
                                Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, message.text),
                                null,
                            ),
                        )
                    }
                },
            )
        }
    }
    if (menu.selecting) {
        SheetRoom(title = message.select_text_label, onDismiss = { menu.selecting = false }, expanded = true) {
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
