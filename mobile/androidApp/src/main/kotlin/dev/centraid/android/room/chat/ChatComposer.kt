package dev.centraid.android.room.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChatComposer
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.KitMenu
import dev.centraid.android.kit.KitMenuItem
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import dev.centraid.android.room.RoomTextState
import kotlinx.coroutines.delay

/** The draft as the member sees it, kept in step with the draft Rust holds. */
internal class ChatDraft(val value: () -> String, val set: (String) -> Unit)

@Composable
internal fun rememberChatDraft(composer: RoomChatComposer, onChange: (RoomChange) -> Unit): ChatDraft {
    val draft = composer.draft
    val state = remember(composer.text_selector_id) { RoomTextState(draft?.value_.orEmpty(), draft?.accepted_seq ?: 0L) }
    var text by remember(composer.text_selector_id) { mutableStateOf(state.value) }
    LaunchedEffect(draft?.value_, draft?.accepted_seq) {
        if (draft != null && state.onRustUpdate(draft.value_, draft.accepted_seq)) text = state.value
    }
    return remember(composer.text_selector_id, text) {
        ChatDraft(
            value = { text },
            set = { next ->
                state.onEdit(next)?.let { (value, seq) ->
                    text = value
                    onChange(RoomChange(selector_id = composer.text_selector_id, seq = seq, text = value))
                }
            },
        )
    }
}

/** The composer: `+`, the field, and one round key that is Send, Stop or Dictate. */
@Composable
internal fun ChatComposerBar(
    composer: RoomChatComposer,
    draft: ChatDraft,
    canDictate: Boolean,
    canVoice: Boolean,
    onTap: (String) -> Unit,
    onDictate: () -> Unit,
    onVoice: () -> Unit,
) {
    val shell = appAccent("")
    val text = draft.value()
    val key = composerKey(composer)
    val sendable = canSend(composer, text)
    val plus = plusEntries(composer, canVoice)
    var plusOpen by remember { mutableStateOf(false) }
    Row(
        Modifier
            .fillMaxWidth()
            .capsule()
            .alpha(if (composer.enabled) 1f else 0.5f),
        verticalAlignment = Alignment.Bottom,
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        if (plus.isNotEmpty()) {
            Box {
                ChatGlyphKey(
                    icon = "Plus",
                    label = if (ChatPlus.PHOTO in plus) composer.attach_label else composer.voice_label,
                    tag = "chat-plus",
                    tint = Surface.ink,
                    enabled = composer.enabled,
                    fill = Surface.fill,
                ) {
                    if (plus.size == 1) plusAct(plus.single(), composer, onTap, onVoice) else plusOpen = true
                }
                KitMenu(expanded = plusOpen, onDismissRequest = { plusOpen = false }) {
                    plus.forEach { entry ->
                        KitMenuItem(
                            text = { Text(if (entry == ChatPlus.PHOTO) composer.attach_label else composer.voice_label) },
                            leadingIcon = { CentraidIcon(if (entry == ChatPlus.PHOTO) "Image" else "Mic", tint = Surface.ink, size = 18.dp) },
                            modifier = Modifier.testTag(if (entry == ChatPlus.PHOTO) "chat-attach" else "chat-voice"),
                            onClick = {
                                plusOpen = false
                                plusAct(entry, composer, onTap, onVoice)
                            },
                        )
                    }
                }
            }
        }
        Box(Modifier.weight(1f).heightIn(min = CHAT_TARGET).padding(start = if (plus.isEmpty()) 12.dp else 4.dp), contentAlignment = Alignment.CenterStart) {
            if (text.isEmpty()) Text(composer.placeholder, color = Surface.meta, fontSize = 16.sp)
            BasicTextField(
                value = text,
                onValueChange = draft.set,
                enabled = composer.enabled,
                maxLines = 6,
                textStyle = TextStyle(color = Surface.ink, fontSize = 16.sp, lineHeight = 22.sp),
                cursorBrush = SolidColor(Surface.ink),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                keyboardActions = KeyboardActions(onSend = { if (sendable && !composer.streaming) onTap(composer.send_selector_id) }),
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(vertical = 6.dp)
                    .testTag("chat-field")
                    .semantics { contentDescription = composer.placeholder },
            )
        }
        if (micShown(composer)) {
            ChatGlyphKey("Mic", composer.dictate_label, "chat-dictate", Surface.ink, enabled = composer.enabled && canDictate, glyph = 20.dp, onClick = onDictate)
        }
        when (key) {
            ComposerKey.STOP -> ChatGlyphKey("Stop", composer.stop_label, "chat-stop", shell.onFill, fill = shell.fill, glyph = 18.dp) {
                onTap(composer.stop_selector_id)
            }
            ComposerKey.SEND -> ChatGlyphKey(
                icon = "ArrowUp",
                label = composer.send_label,
                tag = "chat-send",
                tint = if (sendable) shell.onFill else Surface.meta,
                enabled = sendable,
                fill = if (sendable) shell.fill else Surface.fill,
                glyph = 18.dp,
            ) { onTap(composer.send_selector_id) }
        }
    }
}

private fun plusAct(entry: ChatPlus, composer: RoomChatComposer, onTap: (String) -> Unit, onVoice: () -> Unit) {
    when (entry) {
        ChatPlus.PHOTO -> if (composer.attach_selector_id.isNotEmpty()) onTap(composer.attach_selector_id)
        ChatPlus.VOICE -> onVoice()
    }
}

/** While dictating the composer is Cancel, the waveform, the elapsed time and Accept. */
@Composable
internal fun ChatDictationBar(composer: RoomChatComposer, level: Float, onCancel: () -> Unit, onAccept: () -> Unit) {
    val shell = appAccent("")
    val seconds by produceState(0, Unit) {
        while (true) {
            delay(1000)
            value += 1
        }
    }
    Row(
        Modifier.fillMaxWidth().capsule().testTag("chat-dictation"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        ChatGlyphKey("X", composer.dictate_cancel_label, "chat-dictate-cancel", Surface.ink, onClick = onCancel)
        ChatWave(level, Modifier.weight(1f))
        Text("%d:%02d".format(seconds / 60, seconds % 60), color = Surface.meta, fontSize = 15.sp)
        ChatGlyphKey("Check", composer.dictate_accept_label, "chat-dictate-accept", shell.onFill, fill = shell.fill, glyph = 18.dp, onClick = onAccept)
    }
}

@Composable
internal fun ChatWave(level: Float, modifier: Modifier = Modifier, bars: Int = 24) {
    val shell = appAccent("")
    Row(modifier.height(32.dp), horizontalArrangement = Arrangement.spacedBy(3.dp, Alignment.CenterHorizontally), verticalAlignment = Alignment.CenterVertically) {
        repeat(bars) { index ->
            val shape = SHAPE[index % SHAPE.size]
            Box(
                Modifier
                    .width(3.dp)
                    .height((30f * shape * level.coerceAtLeast(0.15f)).coerceAtLeast(4f).dp)
                    .clip(RoundedCornerShape(2.dp))
                    .background(shell.fill),
            )
        }
    }
}

private val SHAPE = listOf(0.25f, 0.55f, 0.85f, 0.4f, 0.7f, 0.95f, 0.5f, 0.3f, 0.65f, 0.45f)

@Composable
internal fun ChatAttachments(composer: RoomChatComposer, onTap: (String) -> Unit) {
    if (composer.attachments.isEmpty()) return
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        composer.attachments.forEach { chip ->
            Row(
                Modifier.clip(CircleShape).border(1.dp, Surface.border, CircleShape).padding(start = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(chip.label, color = Surface.ink, fontSize = 13.sp)
                if (chip.remove_selector_id.isNotEmpty()) {
                    ChatGlyphKey("X", chip.label, chip.remove_selector_id, Surface.meta, glyph = 14.dp) { onTap(chip.remove_selector_id) }
                } else {
                    Box(Modifier.size(12.dp))
                }
            }
        }
    }
}

/** The composer's light raised capsule. */
@Composable
internal fun Modifier.capsule(): Modifier = this
    .heightIn(min = 56.dp)
    .shadow(6.dp, RoundedCornerShape(28.dp), clip = false)
    .background(Surface.card, RoundedCornerShape(28.dp))
    .border(1.dp, Surface.border, RoundedCornerShape(28.dp))
    .padding(4.dp)
