package dev.centraid.android.room.chat

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import centraid.core.v1.RoomChatChangeState
import centraid.core.v1.RoomChatComposer
import centraid.core.v1.RoomChatMessage
import dev.centraid.android.kit.ChatDictation
import dev.centraid.android.kit.Surface

/**
 * Everything the member does at the foot: type, attach, dictate into the draft, or hold a voice
 * chat (listen, send, read the answer aloud, listen again).
 */
@Composable
internal fun ChatComposerArea(
    composer: RoomChatComposer,
    last: RoomChatMessage?,
    env: ChatEnv,
    dictation: ChatDictation,
) {
    val onTap = env.onTap
    val reader = env.reader
    val draft = rememberChatDraft(composer, env.onChange)
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val canDictate = remember(context) { dictation.available }
    var voice by remember { mutableStateOf(false) }
    var voiceFailed by remember { mutableStateOf(false) }
    var waiting by remember { mutableStateOf(false) }
    var previous by remember { mutableStateOf<String?>(null) }
    var session by remember { mutableIntStateOf(0) }
    fun endVoice(failed: Boolean = false) {
        session++
        voice = false
        waiting = false
        voiceFailed = failed
        dictation.stop()
        reader.stop()
    }
    DisposableEffect(lifecycle) {
        val observer = LifecycleEventObserver { _, event -> if (event == Lifecycle.Event.ON_STOP) endVoice() }
        lifecycle.addObserver(observer)
        onDispose {
            lifecycle.removeObserver(observer)
            endVoice()
        }
    }
    fun listen() {
        val ticket = session
        previous = last?.key
        dictation.start({}, onFinal = { spoken ->
            if (voice && ticket == session) {
                if (!lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED) || spoken.isNullOrBlank() ||
                    spoken.codePointCount(0, spoken.length) > 4000 || draft.value().isNotEmpty()
                ) {
                    endVoice(true)
                } else {
                    waiting = true
                    draft.set(spoken)
                    onTap(composer.send_selector_id)
                }
            }
        })
    }
    val requestVoice = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (voice) {
            if (granted) listen() else endVoice(true)
        }
    }
    val pending = last?.change?.state == RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_PROPOSED ||
        last?.change?.state == RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_NEEDS_INPUT
    LaunchedEffect(last?.key, last?.streaming, composer.error, voice, waiting, pending) {
        if (!voice) return@LaunchedEffect
        if (pending || composer.error.isNotEmpty() || composer.attachments.isNotEmpty()) {
            endVoice()
            return@LaunchedEffect
        }
        if (!waiting || last == null || last.key == previous || last.mine || last.streaming) return@LaunchedEffect
        waiting = false
        if (last.change != null || last.ended != null || last.chips.isNotEmpty() || last.text.isBlank()) {
            endVoice()
        } else {
            val ticket = session
            reader.toggle(last) { completed ->
                if (voice && ticket == session) {
                    if (completed && draft.value().isEmpty() && lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) listen() else endVoice(!completed)
                }
            }
        }
    }
    fun startVoice() {
        voice = true
        voiceFailed = false
        reader.stop()
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
            listen()
        } else {
            requestVoice.launch(Manifest.permission.RECORD_AUDIO)
        }
    }
    fun addToDraft(spoken: String) {
        val said = spoken.trim()
        if (said.isEmpty()) return
        val now = draft.value()
        draft.set(if (now.isBlank()) said else now.trimEnd() + " " + said)
    }
    fun dictate() {
        reader.stop()
        dictation.start({}, onFinal = { spoken -> spoken?.let(::addToDraft) })
    }
    val askMicrophone = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) dictate()
    }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (voiceFailed) Text(composer.voice_error, color = Surface.meta, fontSize = 13.sp)
        ChatAttachments(composer, onTap)
        when {
            voice -> {
                if (dictation.listening) ChatVoiceListening(composer.listening_label, dictation.level, dictation.transcript)
                ChatEndVoice(composer.end_voice_label) {
                    if (composer.streaming) onTap(composer.stop_selector_id)
                    endVoice()
                }
            }
            dictation.listening -> ChatDictationBar(
                composer = composer,
                level = dictation.level,
                onCancel = dictation::stop,
                onAccept = {
                    val said = dictation.transcript
                    dictation.stop()
                    addToDraft(said)
                },
            )
            else -> ChatComposerBar(
                composer = composer,
                draft = draft,
                canDictate = canDictate,
                canVoice = reader.ready && canDictate && !pending,
                onTap = onTap,
                onDictate = {
                    if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
                        dictate()
                    } else {
                        askMicrophone.launch(Manifest.permission.RECORD_AUDIO)
                    }
                },
                onVoice = ::startVoice,
            )
        }
    }
}

@Composable
private fun ChatEndVoice(label: String, onClick: () -> Unit) {
    Text(
        label,
        color = Surface.ink,
        fontSize = 15.sp,
        fontWeight = FontWeight.SemiBold,
        textAlign = TextAlign.Center,
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = CHAT_TARGET)
            .wrapContentHeight(Alignment.CenterVertically)
            .clip(CircleShape)
            .capsule()
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 16.dp)
            .testTag("chat-voice"),
    )
}

@Composable
private fun ChatVoiceListening(label: String, level: Float, transcript: String) {
    Column(
        Modifier.fillMaxWidth().padding(vertical = 4.dp).testTag("chat-listening"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(label, color = Surface.meta, fontSize = 14.sp)
        ChatWave(level)
        if (transcript.isNotEmpty()) Text(transcript, color = Surface.ink, fontSize = 18.sp, textAlign = TextAlign.Center)
    }
}
