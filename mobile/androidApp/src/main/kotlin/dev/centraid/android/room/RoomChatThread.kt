package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import dev.centraid.android.kit.rememberLargestText
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChatBanner
import centraid.core.v1.RoomChatChange
import centraid.core.v1.RoomChatChangeField
import centraid.core.v1.RoomChatChangeState
import centraid.core.v1.RoomTone
import centraid.core.v1.RoomChatChangeStep
import centraid.core.v1.RoomChatComposer
import centraid.core.v1.RoomChatItem
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatPhase
import centraid.core.v1.RoomChatSetup
import centraid.core.v1.RoomChatThread
import centraid.core.v1.RoomFacts
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.CourtyardLoader
import dev.centraid.android.kit.ThinkingMark
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.StateColor
import dev.centraid.android.kit.StatusChipView
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import kotlinx.coroutines.launch
import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import java.util.Locale
import androidx.core.content.ContextCompat
import dev.centraid.android.kit.ChatDictation

/**
 * Chat's conversation (`PartChatThread`, `Chat*` boards): the member's words in ink bubbles, answers
 * that grow while they stream, item and change cards, the model's setup while it cannot answer yet,
 * and the composer pinned at the foot. Rust states every word and selector.
 */
@Composable
internal fun RoomChatThreadBlock(
    thread: RoomChatThread,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
) {
    val transcriptScroll = rememberScrollState()
    val searchScroll = rememberScrollState()
    val scroll = if (thread.searching) searchScroll else transcriptScroll
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val dictation = remember { ChatDictation(context) }
    val reader = remember(context) { ChatReader() }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(context, lifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP) {
                reader.stop()
                dictation.stop()
            }
        }
        lifecycle.addObserver(observer)
        reader.start(context)
        onDispose {
            lifecycle.removeObserver(observer)
            reader.close()
        }
    }
    LaunchedEffect(dictation.listening) { if (dictation.listening) reader.stop() }
    DisposableEffect(Unit) { onDispose { dictation.stop() } }
    val atBottom = scroll.value >= scroll.maxValue - 8
    val last = thread.messages.lastOrNull()
    var wasSearching by remember { mutableStateOf(false) }
    LaunchedEffect(last?.key, thread.searching) {
        if (thread.searching) scroll.scrollTo(0)
        else if (!wasSearching) scroll.animateScrollTo(scroll.maxValue)
        wasSearching = thread.searching
    }
    val first = thread.messages.firstOrNull()?.key
    var previousFirst by remember { mutableStateOf(first) }
    var previousHeight by remember { mutableIntStateOf(0) }
    LaunchedEffect(first, scroll.maxValue) {
        if (thread.searching) return@LaunchedEffect
        if (previousFirst != first && thread.messages.any { it.key == previousFirst }) {
            scroll.scrollTo((scroll.value + scroll.maxValue - previousHeight).coerceAtLeast(0))
        }
        previousHeight = scroll.maxValue
        previousFirst = first
    }
    LaunchedEffect(last?.text) { if (!thread.searching && !wasSearching && atBottom && last?.streaming == true) scroll.scrollTo(scroll.maxValue) }
    Column(modifier.fillMaxWidth()) {
        Box(Modifier.weight(1f).fillMaxWidth()) {
            Column(
                Modifier
                    .fillMaxWidth()
                    .verticalScroll(scroll)
                    .padding(horizontal = KitGeometry.GUTTER, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                if (dictation.listening) {
                    ChatListening(thread.composer?.listening_label.orEmpty(), dictation.level, dictation.transcript)
                } else {
                    thread.setup?.let { ChatSetup(it, onTap) }
                }
                if (thread.intro.isNotEmpty()) Text(thread.intro, color = Surface.meta, fontSize = 15.sp)
                thread.earlier?.let { ChatReplyChips(listOf(it), onTap) }
                thread.messages.forEach { message -> ChatMessage(message, onTap, reader, dictation.listening) }
            }
            if (!atBottom && thread.latest_label.isNotEmpty() && thread.messages.isNotEmpty()) {
                Box(
                    Modifier
                        .align(Alignment.BottomCenter)
                        .padding(bottom = 8.dp)
                        .size(40.dp)
                        .clip(CircleShape)
                        .background(Surface.card)
                        .border(1.dp, Surface.border, CircleShape)
                        .clickable { scope.launch { scroll.animateScrollTo(scroll.maxValue) } }
                        .semantics { contentDescription = thread.latest_label }
                        .testTag("chat-latest"),
                    contentAlignment = Alignment.Center,
                ) {
                    CentraidIcon(iconKey = "ArrowDown", tint = Surface.ink, size = 18.dp)
                }
            }
        }
        Column(
            Modifier.padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            thread.banner?.let { ChatBanner(it, onTap) }
            thread.composer?.let { ChatComposerArea(it, dictation, reader, last, thread.searching, onTap, onChange) }
        }
    }
}

@Composable
private fun ChatBanner(banner: RoomChatBanner, onTap: (String) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(Surface.card)
            .border(1.dp, Surface.border, RoundedCornerShape(16.dp))
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Column(Modifier.weight(1f)) {
            Text(banner.title, color = Surface.ink, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            if (banner.meta.isNotEmpty()) Text(banner.meta, color = Surface.meta, fontSize = 13.sp)
        }
        banner.action?.let { ChatPillButton(it, onTap) }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ChatReplyChips(choices: List<RoomAction>, onTap: (String) -> Unit) {
    if (choices.isNotEmpty()) {
        val chip: @Composable (RoomAction) -> Unit = { suggestion ->
            Text(
                suggestion.label,
                color = Surface.ink,
                fontSize = 13.sp,
                modifier = Modifier
                    .clip(CircleShape)
                    .background(Surface.card)
                    .border(1.dp, Surface.border, CircleShape)
                    .clickable(enabled = suggestion.enabled) { onTap(suggestion.selector_id) }
                    .testTag(suggestion.selector_id)
                    .heightIn(min = 48.dp)
                    .wrapContentHeight(Alignment.CenterVertically)
                    .padding(horizontal = 12.dp, vertical = 7.dp),
            )
        }
        if (rememberLargestText()) {
            FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                choices.forEach { chip(it) }
            }
        } else {
            Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                choices.forEach { chip(it) }
            }
        }
    }
}

@Composable
private fun ChatComposerArea(
    composer: RoomChatComposer,
    dictation: ChatDictation,
    reader: ChatReader,
    last: RoomChatMessage?,
    searching: Boolean,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
) {
    val draft = composer.draft
    val textState = remember(composer.text_selector_id) { RoomTextState(draft?.value_.orEmpty(), draft?.accepted_seq ?: 0L) }
    var text by remember(composer.text_selector_id) { mutableStateOf(textState.value) }
    LaunchedEffect(draft?.value_, draft?.accepted_seq) {
        if (draft != null && textState.onRustUpdate(draft.value_, draft.accepted_seq)) text = textState.value
    }
    var voice by remember { mutableStateOf(false) }
    var voiceFailed by remember { mutableStateOf(false) }
    var waiting by remember { mutableStateOf(false) }
    var previous by remember { mutableStateOf<String?>(null) }
    var session by remember { mutableIntStateOf(0) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    fun endVoice(failed: Boolean = false) {
        session++
        voice = false
        waiting = false
        voiceFailed = failed
        dictation.stop()
        reader.stop()
    }
    DisposableEffect(lifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP) endVoice()
        }
        lifecycle.addObserver(observer)
        onDispose {
            lifecycle.removeObserver(observer)
            endVoice()
        }
    }
    if (!voice) ChatReplyChips(composer.suggestions, onTap)
    composer.editing?.let { editing ->
        Row(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(16.dp))
                .background(Surface.fill)
                .padding(start = 14.dp, top = 6.dp, bottom = 6.dp, end = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text(editing.title, color = Surface.ink, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                if (editing.body.isNotEmpty()) Text(editing.body, color = Surface.meta, fontSize = 13.sp)
            }
            Box(
                Modifier
                    .size(44.dp)
                    .clip(CircleShape)
                    .clickable { onTap(editing.cancel_selector_id) }
                    .testTag(editing.cancel_selector_id)
                    .semantics { contentDescription = editing.cancel_label },
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon(iconKey = "X", tint = Surface.ink, size = 16.dp)
            }
        }
    }
    if (composer.attachments.isNotEmpty()) {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) { composer.attachments.forEach { StatusChipView(it) } }
    }
    val onText: (String) -> Unit = { next ->
        textState.onEdit(next)?.let { (value, seq) ->
            text = value
            onChange(RoomChange(selector_id = composer.text_selector_id, seq = seq, text = value))
        }
    }
    val context = LocalContext.current
    fun listen() {
        val ticket = session
        previous = last?.key
        dictation.start({}, onFinal = { spoken ->
            if (voice && ticket == session) {
                if (!lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED) || spoken.isNullOrBlank() || spoken.codePointCount(0, spoken.length) > 4000 || text.isNotEmpty()) {
                    endVoice(true)
                } else {
                    waiting = true
                    onText(spoken)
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
    LaunchedEffect(last?.key, last?.streaming, composer.note, voice, waiting, searching, pending) {
        if (!voice) return@LaunchedEffect
        if (searching || pending || composer.note.isNotEmpty() || composer.editing != null || composer.attachments.isNotEmpty()) {
            endVoice()
            return@LaunchedEffect
        }
        if (!waiting || last == null || last.key == previous || last.mine || last.streaming) return@LaunchedEffect
        waiting = false
        if (last.change != null || last.notice.isNotEmpty() || last.chips.isNotEmpty() || last.text.isBlank()) {
            endVoice()
        } else {
            val ticket = session
            reader.toggle(last) { completed ->
                if (voice && ticket == session) {
                    if (completed && text.isEmpty() && lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) listen() else endVoice(!completed)
                }
            }
        }
    }
    if (voiceFailed) Text(composer.voice_error, color = Surface.meta, fontSize = 13.sp)
    if (voice || (reader.ready && dictation.available && !dictation.listening && text.isBlank() &&
            !composer.streaming && composer.editing == null && composer.attachments.isEmpty() && !pending && !searching && composer.note.isEmpty())) {
        Text(
            if (voice) composer.end_voice_label else composer.voice_label,
            color = Surface.ink, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
            modifier = Modifier.clip(CircleShape).background(Surface.fill).clickable {
                if (voice) {
                    if (composer.streaming) onTap(composer.stop_selector_id)
                    endVoice()
                } else {
                    voice = true
                    voiceFailed = false
                    reader.stop()
                    if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
                        listen()
                    } else requestVoice.launch(Manifest.permission.RECORD_AUDIO)
                }
            }.testTag("chat-voice").heightIn(min = 48.dp).wrapContentHeight().padding(horizontal = 16.dp),
        )
    }
    val askMicrophone = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) dictation.start(onText)
    }
    if (!voice) ChatComposer(
        composer = composer,
        text = text,
        onText = onText,
        onTap = onTap,
        listening = dictation.listening,
        onDictate = if (composer.dictate_label.isNotEmpty() && dictation.available) {
            {
                when {
                    dictation.listening -> dictation.stop()
                    ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED ->
                        dictation.start(onText)
                    else -> askMicrophone.launch(Manifest.permission.RECORD_AUDIO)
                }
            }
        } else {
            null
        },
        onStopListening = dictation::stop,
    )
}

@Composable
private fun ChatComposer(
    composer: RoomChatComposer,
    text: String,
    onText: (String) -> Unit,
    onTap: (String) -> Unit,
    listening: Boolean,
    onDictate: (() -> Unit)?,
    onStopListening: () -> Unit,
) {
    val shell = appAccent("")
    val canSend = composer.enabled && (text.isNotBlank() || composer.attachments.isNotEmpty())
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(
            Modifier
                .fillMaxWidth()
                .heightIn(min = 56.dp)
                .clip(RoundedCornerShape(28.dp))
                .background(Surface.fill)
                .padding(6.dp),
            verticalAlignment = Alignment.Bottom,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            if (composer.attach_selector_id.isNotEmpty()) {
                RoundKey("Plus", Surface.ink, Surface.fill, composer.attach_label, "chat-attach", composer.enabled) {
                    onTap(composer.attach_selector_id)
                }
            }
            Box(Modifier.weight(1f).heightIn(min = 44.dp).padding(start = 4.dp), contentAlignment = Alignment.CenterStart) {
                if (text.isEmpty()) Text(composer.placeholder, color = Surface.meta, fontSize = 16.sp)
                BasicTextField(
                    value = text,
                    onValueChange = onText,
                    enabled = composer.enabled,
                    maxLines = 6,
                    textStyle = TextStyle(color = Surface.ink, fontSize = 16.sp),
                    cursorBrush = SolidColor(Surface.ink),
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                    keyboardActions = KeyboardActions(onSend = {
                        if (canSend && !composer.streaming) onTap(composer.send_selector_id)
                    }),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("chat-field")
                        .semantics { contentDescription = composer.placeholder },
                )
            }
            if (onDictate != null) {
                RoundKey("Mic", Surface.ink, androidx.compose.ui.graphics.Color.Transparent, composer.dictate_label, "chat-dictate", composer.enabled, onDictate)
            }
            if (listening) {
                RoundKey("Stop", shell.onFill, Surface.tile, composer.stop_label, "chat-stop", true, onStopListening)
            } else if (composer.streaming && composer.stop_selector_id.isNotEmpty()) {
                RoundKey("Stop", shell.onFill, Surface.tile, composer.stop_label, "chat-stop", true) {
                    onTap(composer.stop_selector_id)
                }
            } else {
                RoundKey(
                    "ArrowUp",
                    if (canSend) shell.onFill else Surface.meta,
                    if (canSend) shell.fill else Surface.border,
                    composer.send_label,
                    "chat-send",
                    canSend,
                ) { onTap(composer.send_selector_id) }
            }
        }
        if (composer.note.isNotEmpty()) {
            Text(composer.note, color = Surface.meta, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 8.dp))
        }
    }
}

@Composable
private fun RoundKey(
    icon: String,
    tint: androidx.compose.ui.graphics.Color,
    fill: androidx.compose.ui.graphics.Color,
    label: String,
    tag: String,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    Box(
        Modifier
            .size(44.dp)
            .clip(CircleShape)
            .background(fill)
            .clickable(enabled = enabled, onClick = onClick)
            .testTag(tag)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        CentraidIcon(iconKey = icon, tint = tint, size = 18.dp)
    }
}

@OptIn(ExperimentalFoundationApi::class, ExperimentalLayoutApi::class)
@Composable
private fun ChatMessage(message: RoomChatMessage, onTap: (String) -> Unit, reader: ChatReader, listening: Boolean) {
    val shell = appAccent("")
    if (message.streaming) {
        Row(
            Modifier.testTag("chat-thinking"),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ThinkingMark(thinking = true, size = 20.dp)
            Text(message.activity, color = Surface.meta, fontSize = 13.sp)
        }
    } else if (message.activity_steps.isNotEmpty()) {
        var expanded by remember(message.key) { mutableStateOf(false) }
        Column {
            Row(
                Modifier.clickable { expanded = !expanded }.heightIn(min = 48.dp).testTag("chat-activity"),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(message.activity_label, color = Surface.meta, fontSize = 13.sp)
                CentraidIcon(iconKey = if (expanded) "ChevronUp" else "ChevronDown", tint = Surface.meta, size = 16.dp)
            }
            if (expanded) {
                message.activity_steps.forEach { step -> Text(step, color = Surface.meta, fontSize = 14.sp) }
            }
        }
    }
    if (message.highlight.isNotEmpty()) {
        val highlightColor = StateColor.Amber.tint
        val marked = buildAnnotatedString {
            append(message.text)
            var start = message.text.indexOf(message.highlight, ignoreCase = true)
            while (start >= 0) {
                val end = start + message.highlight.length
                addStyle(SpanStyle(background = highlightColor, fontWeight = FontWeight.Bold), start, end)
                start = message.text.indexOf(message.highlight, end, ignoreCase = true)
            }
        }
        SelectionContainer { Text(marked, color = Surface.ink, fontSize = 16.sp) }
    } else if (message.mine) {
        var menuOpen by remember { mutableStateOf(false) }
        Box(Modifier.fillMaxWidth().padding(start = 64.dp), contentAlignment = Alignment.CenterEnd) {
            Text(
                message.text,
                color = shell.onFill,
                fontSize = 16.sp,
                modifier = Modifier
                    .clip(RoundedCornerShape(20.dp, 20.dp, 6.dp, 20.dp))
                    .background(shell.fill)
                    .combinedClickable(onClick = {}, onLongClick = { menuOpen = true })
                    .padding(horizontal = 14.dp, vertical = 10.dp),
            )
            DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                message.actions.forEach { action ->
                    DropdownMenuItem(
                        text = { Text(action.label) },
                        enabled = action.enabled,
                        onClick = {
                            menuOpen = false
                            onTap(action.selector_id)
                        },
                    )
                }
            }
        }
    } else if (message.parts.isNotEmpty()) {
        message.parts.forEach { part ->
            val copy = part.copy_code
            when {
                copy != null -> Column(Modifier.fillMaxWidth().background(Surface.fill, RoundedCornerShape(12.dp)).padding(12.dp)) {
                    SelectionContainer {
                        Text(part.code, color = Surface.ink, fontFamily = FontFamily.Monospace, modifier = Modifier.horizontalScroll(rememberScrollState()))
                    }
                    ChatReplyChips(listOf(copy), onTap)
                }
                part.rows.isNotEmpty() -> SelectionContainer {
                    Column(Modifier.horizontalScroll(rememberScrollState()).background(Surface.fill, RoundedCornerShape(12.dp)).padding(12.dp)) {
                        part.rows.forEachIndexed { index, row ->
                            Row {
                                row.cells.forEach { cell ->
                                    Text(
                                        cell,
                                        color = Surface.ink,
                                        fontWeight = if (index == 0) FontWeight.SemiBold else FontWeight.Normal,
                                        modifier = Modifier.width(148.dp).padding(6.dp),
                                    )
                                }
                            }
                        }
                    }
                }
                else -> SelectionContainer { RoomRichText(part.prose, onTap) }
            }
        }
    } else if (message.text.isNotEmpty()) {
        Text(message.text, color = Surface.ink, fontSize = 16.sp, lineHeight = 23.sp, modifier = Modifier.padding(end = 24.dp))
    }
    val end = if (message.mine) Arrangement.spacedBy(6.dp, Alignment.End) else Arrangement.spacedBy(6.dp)
    if (message.chips.isNotEmpty()) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = end) {
            message.chips.forEach { chip ->
                if (chip.icon.isEmpty()) {
                    StatusChipView(chip)
                } else {
                    val color = if (chip.tone == RoomTone.ROOM_TONE_WARNING) StateColor.Red.text else Surface.meta
                    Row(Modifier.padding(vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        CentraidIcon(iconKey = chip.icon, tint = color, size = 14.dp)
                        Text(chip.label, color = color, fontSize = 15.sp)
                    }
                }
            }
        }
    }
    message.items.forEach { ChatItemCard(it, onTap) }
    message.change?.let { ChatChangeCard(it, onTap) }
    ChatReplyChips(message.reply_chips, onTap)
    if (message.notice.isNotEmpty()) {
        Text(
            message.notice,
            color = Surface.meta,
            fontSize = 13.sp,
            textAlign = if (message.mine) TextAlign.End else TextAlign.Start,
            modifier = Modifier.fillMaxWidth(),
        )
    }
    if (message.actions.isNotEmpty()) {
        FlowRow(
            Modifier.fillMaxWidth().offset(x = if (message.mine) 12.dp else (-12).dp),
            horizontalArrangement = if (message.mine) Arrangement.spacedBy(4.dp, Alignment.End) else Arrangement.spacedBy(4.dp),
        ) {
            if (message.read_aloud_label.isNotEmpty() && reader.ready && !listening && message.text.length <= TextToSpeech.getMaxSpeechInputLength()) {
                val reading = message.key == reader.key
                RoundKey(if (reading) "Stop" else "Play", Surface.meta, androidx.compose.ui.graphics.Color.Transparent,
                    if (reading) message.stop_reading_label else message.read_aloud_label,
                    "read-" + message.key, true) { reader.toggle(message) }
            }
            message.actions.forEach { action ->
                Box(
                    Modifier
                        .size(44.dp)
                        .clickable(enabled = action.enabled) { onTap(action.selector_id) }
                        .semantics { contentDescription = action.label }
                        .testTag(action.selector_id),
                    contentAlignment = Alignment.Center,
                ) {
                    CentraidIcon(iconKey = action.icon, tint = Surface.meta, size = 18.dp)
                }
            }
        }
    }
}

@Composable
private fun ChatListening(label: String, level: Float, transcript: String) {
    val shape = listOf(0.25f, 0.55f, 0.85f, 0.4f, 0.7f, 0.95f, 0.5f, 0.3f, 0.65f, 0.45f)
    val shell = appAccent("")
    Column(
        Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, top = 160.dp).testTag("chat-listening"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Text(label, color = Surface.meta, fontSize = 15.sp)
        Row(Modifier.height(40.dp), horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
            shape.forEach { height ->
                Box(
                    Modifier
                        .width(4.dp)
                        .height((40f * height * level.coerceAtLeast(0.15f)).coerceAtLeast(6f).dp)
                        .clip(RoundedCornerShape(2.dp))
                        .background(shell.fill),
                )
            }
        }
        if (transcript.isNotEmpty()) Text(transcript, color = Surface.ink, fontSize = 20.sp, textAlign = TextAlign.Center)
    }
}

@Composable
private fun ChatChangeCard(change: RoomChatChange, onTap: (String) -> Unit) {
    val shell = appAccent("")
    val done = change.state == RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_DONE
    val interactive = change.state == RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_PROPOSED ||
        change.state == RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_NEEDS_INPUT
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(Surface.card)
            .border(1.dp, Surface.border, RoundedCornerShape(16.dp))
            .padding(horizontal = 14.dp, vertical = 12.dp),
    ) {
        Text(change.heading.uppercase(), color = Surface.meta, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 0.4.sp)
        change.steps.forEach { step -> ChatChangeStep(step, done, onTap) }
        if (change.fields.isNotEmpty()) ChatChangeFields(change.fields, onTap)
        if (change.remaining.isNotEmpty()) Text(change.remaining, color = Surface.meta, fontSize = 13.sp)
        if (interactive && change.actions.isNotEmpty()) {
            Row(Modifier.fillMaxWidth().padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                change.actions.forEachIndexed { index, action ->
                    val primary = index == 0
                    val fill = when {
                        !primary -> Surface.card
                        !action.enabled -> Surface.border
                        change.destructive || action.destructive -> StateColor.Red.fill
                        else -> shell.fill
                    }
                    val textColor = when {
                        !primary -> Surface.ink
                        !action.enabled -> Surface.meta
                        else -> shell.onFill
                    }
                    Text(
                        action.label,
                        color = textColor,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold,
                        textAlign = TextAlign.Center,
                        modifier = Modifier
                            .weight(1f)
                            .clip(CircleShape)
                            .background(fill)
                            .then(if (primary) Modifier else Modifier.border(1.dp, Surface.border, CircleShape))
                            .clickable(enabled = action.enabled) { onTap(action.selector_id) }
                            .testTag(action.selector_id)
                            .padding(vertical = 10.dp),
                    )
                }
            }
        }
        if (interactive) {
            change.open_editor?.takeIf { it.label.isNotEmpty() }?.let { editor ->
                Text(
                    editor.label,
                    color = Surface.ink,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                    textAlign = TextAlign.Center,
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 8.dp)
                        .clip(CircleShape)
                        .background(Surface.card)
                        .border(1.dp, Surface.border, CircleShape)
                        .clickable(enabled = editor.enabled) { onTap(editor.selector_id) }
                        .testTag(editor.selector_id)
                        .padding(vertical = 8.dp),
                )
            }
        }
        if (change.note.isNotEmpty()) {
            Text(
                change.note,
                color = if (change.state == RoomChatChangeState.ROOM_CHAT_CHANGE_STATE_NOT_DONE) StateColor.Red.text else Surface.meta,
                fontSize = 13.sp,
                modifier = Modifier.padding(top = 10.dp),
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ChatChangeFields(fields: List<RoomChatChangeField>, onTap: (String) -> Unit) {
    Column(
        Modifier.fillMaxWidth().padding(top = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            fields.forEach { field ->
                val attention = field.missing || field.ambiguous
                val text = when {
                    field.label.isNotEmpty() && field.value_.isNotEmpty() -> "${field.label}: ${field.value_}"
                    field.label.isNotEmpty() -> field.label
                    else -> field.value_
                }
                val action = field.action
                Text(
                    text,
                    color = if (attention) StateColor.Amber.text else Surface.ink,
                    fontSize = 13.sp,
                    fontWeight = if (attention) FontWeight.SemiBold else FontWeight.Normal,
                    modifier = Modifier
                        .clip(CircleShape)
                        .background(if (attention) StateColor.Amber.tint else Surface.fill)
                        .border(1.dp, if (attention) StateColor.Amber.fill else Surface.line, CircleShape)
                        .then(
                            if (action != null) {
                                Modifier
                                    .clickable(enabled = action.enabled) { onTap(action.selector_id) }
                                    .testTag(action.selector_id)
                            } else {
                                Modifier
                            },
                        )
                        .padding(horizontal = 10.dp, vertical = 5.dp),
                )
            }
        }
        fields.forEach { field ->
            if (field.question.isNotEmpty() || field.choices.isNotEmpty()) {
                val attention = field.missing || field.ambiguous
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (field.question.isNotEmpty()) {
                        Text(
                            field.question,
                            color = if (attention) StateColor.Amber.text else Surface.meta,
                            fontSize = 13.sp,
                        )
                    }
                    if (field.choices.isNotEmpty()) {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            field.choices.forEach { choice ->
                                Text(
                                    choice.label,
                                    color = Surface.ink,
                                    fontSize = 13.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    modifier = Modifier
                                        .clip(CircleShape)
                                        .background(Surface.card)
                                        .border(1.dp, Surface.border, CircleShape)
                                        .clickable(enabled = choice.enabled) { onTap(choice.selector_id) }
                                        .testTag(choice.selector_id)
                                        .heightIn(min = 36.dp)
                                        .wrapContentHeight(Alignment.CenterVertically)
                                        .padding(horizontal = 12.dp, vertical = 6.dp),
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ChatChangeStep(step: RoomChatChangeStep, done: Boolean, onTap: (String) -> Unit) {
    Column(Modifier.padding(top = 8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            if (done) {
                Box(Modifier.size(20.dp).clip(CircleShape).background(StateColor.Green.fill), contentAlignment = Alignment.Center) {
                    CentraidIcon(iconKey = "Check", tint = appAccent("").onFill, size = 12.dp)
                }
            } else {
                Box(Modifier.size(20.dp).border(1.6.dp, Surface.meta, CircleShape))
            }
            Column(Modifier.weight(1f)) {
                Text(step.title, color = Surface.ink, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                if (step.meta.isNotEmpty()) Text(step.meta, color = Surface.meta, fontSize = 13.sp)
                if (step.changes.isNotEmpty()) Text(step.changes, color = Surface.ink, fontSize = 14.sp)
            }
            step.undo?.let { ChatPillButton(it, onTap) }
        }
        if (step.note.isNotEmpty()) Text(step.note, color = StateColor.Red.text, fontSize = 13.sp)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ChatSetup(setup: RoomChatSetup, onTap: (String) -> Unit) {
    val shell = appAccent("")
    val progressPhase = setup.phase == RoomChatPhase.ROOM_CHAT_PHASE_DOWNLOADING ||
        setup.phase == RoomChatPhase.ROOM_CHAT_PHASE_PAUSED ||
        setup.phase == RoomChatPhase.ROOM_CHAT_PHASE_WAITING_WIFI
    Column(
        Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, top = 72.dp).testTag("chat-setup"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (setup.icon.isNotEmpty()) {
            val warn = setup.icon == "AlertTriangle"
            Box(Modifier.size(56.dp).clip(CircleShape).background(if (warn) StateColor.Amber.tint else Surface.fill), contentAlignment = Alignment.Center) {
                CentraidIcon(iconKey = setup.icon, tint = if (warn) StateColor.Amber.text else Surface.ink, size = 24.dp)
            }
        }
        if (setup.phase == RoomChatPhase.ROOM_CHAT_PHASE_CHECKING) CircularProgressIndicator(color = Surface.meta)
        Text(setup.title, color = Surface.ink, fontSize = 22.sp, fontWeight = FontWeight.Bold, textAlign = TextAlign.Center)
        setup.progress?.let { progress ->
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                if (progress.courtyard) {
                    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                        CourtyardLoader(size = 48.dp, description = progress.label)
                    }
                } else {
                    Box(Modifier.fillMaxWidth().height(4.dp).clip(CircleShape).background(Surface.line)) {
                        Box(
                            Modifier
                                .fillMaxWidth(progress.fraction_milli.coerceIn(0, 1000) / 1000f)
                                .fillMaxHeight()
                                .background(Surface.ink),
                        )
                    }
                }
                Row(Modifier.fillMaxWidth()) {
                    Text(progress.label, color = Surface.meta, fontSize = 13.sp, modifier = Modifier.weight(1f))
                    Text(progress.percent_label, color = Surface.meta, fontSize = 13.sp)
                }
            }
        }
        if (setup.body.isNotEmpty()) {
            Text(setup.body, color = Surface.meta, fontSize = if (progressPhase) 13.sp else 15.sp, textAlign = TextAlign.Center)
        }
        if (setup.note.isNotEmpty()) Text(setup.note, color = Surface.meta, fontSize = 13.sp, textAlign = TextAlign.Center)
        setup.ask?.let { ask ->
            ModalBottomSheet(
                onDismissRequest = {},
                sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
                containerColor = Surface.page,
            ) {
                Column(
                    Modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, bottom = 24.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Text(ask.title, color = Surface.ink, fontSize = 22.sp, fontWeight = FontWeight.Bold)
                    if (ask.body.isNotEmpty()) Text(ask.body, color = Surface.meta, fontSize = 15.sp)
                    Spacer(Modifier.height(8.dp))
                    ask.actions.forEachIndexed { index, action -> SetupButton(action, index == 0, onTap, outlined = true) }
                }
            }
        }
        Spacer(Modifier.height(4.dp))
        if (setup.phase == RoomChatPhase.ROOM_CHAT_PHASE_WAITING_WIFI) {
            setup.actions.forEach { action -> SetupButton(action, false, onTap) }
        } else if (progressPhase) {
            setup.actions.forEach { action ->
                Text(
                    action.label,
                    color = Surface.ink,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold,
                    textAlign = TextAlign.Center,
                    modifier = Modifier
                        .widthIn(min = 160.dp)
                        .clip(CircleShape)
                        .background(Surface.card)
                        .border(1.dp, Surface.border, CircleShape)
                        .clickable(enabled = action.enabled) { onTap(action.selector_id) }
                        .testTag(action.selector_id)
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                )
            }
        } else {
            setup.actions.forEachIndexed { index, action -> SetupButton(action, index == 0, onTap) }
        }
    }
}

@Composable
private fun SetupButton(action: RoomAction, primary: Boolean, onTap: (String) -> Unit, outlined: Boolean = false) {
    val shell = appAccent("")
    Text(
        action.label,
        color = if (primary) shell.onFill else if (outlined) Surface.ink else appAccent("calendar").text,
        fontSize = 15.sp,
        fontWeight = FontWeight.SemiBold,
        textAlign = TextAlign.Center,
        modifier = (
            if (primary) Modifier.fillMaxWidth().clip(CircleShape).background(shell.fill)
            else if (outlined) Modifier.fillMaxWidth().clip(CircleShape).background(Surface.card).border(1.dp, Surface.border, CircleShape)
            else Modifier
        )
            .clickable(enabled = action.enabled) { onTap(action.selector_id) }
            .testTag(action.selector_id)
            .padding(horizontal = 8.dp, vertical = 14.dp),
    )
}

@Composable
private fun ChatPillButton(action: RoomAction, onTap: (String) -> Unit) {
    Row(
        Modifier
            .clip(CircleShape)
            .background(Surface.card)
            .border(1.dp, Surface.border, CircleShape)
            .clickable(enabled = action.enabled) { onTap(action.selector_id) }
            .testTag(action.selector_id)
            .padding(horizontal = 14.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (action.icon.isNotEmpty()) {
            CentraidIcon(iconKey = action.icon, tint = Surface.ink, size = 16.dp, modifier = Modifier.semantics { contentDescription = action.label })
        } else {
            Text(action.label, color = Surface.ink, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
        }
    }
}

@Composable
private fun ChatItemCard(item: RoomChatItem, onTap: (String) -> Unit) {
    val accent = appAccent(item.app_key)
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(Surface.fill)
            .then(if (item.selector_id.isNotEmpty()) Modifier.clickable { onTap(item.selector_id) }.testTag(item.selector_id) else Modifier)
            .alpha(if (item.gone) 0.6f else 1f)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier
                    .width(4.dp)
                    .fillMaxHeight()
                    .clip(RoundedCornerShape(2.dp))
                    .background(if (item.app_key.isEmpty()) Surface.line else accent.fill),
            )
            Column(Modifier.weight(1f).padding(start = 10.dp)) {
                Text(item.title, color = if (item.gone) Surface.meta else Surface.ink, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                if (item.meta.isNotEmpty()) Text(item.meta, color = Surface.meta, fontSize = 13.sp)
            }
            if (item.app_label.isNotEmpty()) {
                Text(item.app_label, color = accent.text, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
            }
        }
        item.secret?.let { RoomFactsBlock(RoomFacts(facts = listOf(it)), onTap) }
    }
}

private class ChatReader {
    private var engine: TextToSpeech? = null
    private var serial = 0L
    private var completion: ((Boolean) -> Unit)? = null
    var key by mutableStateOf<String?>(null)
        private set
    var ready by mutableStateOf(false)
        private set

    fun start(context: android.content.Context) {
        val main = android.os.Handler(android.os.Looper.getMainLooper())
        engine = TextToSpeech(context.applicationContext) { status ->
            main.post {
                val tts = engine ?: return@post
                if (status != TextToSpeech.SUCCESS) return@post
                val voice = tts.voices?.firstOrNull {
                    it.locale.language == Locale.getDefault().language &&
                        !it.isNetworkConnectionRequired && TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED !in it.features.orEmpty()
                } ?: return@post
                if (tts.setVoice(voice) != TextToSpeech.SUCCESS) return@post
                tts.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
                    override fun onStart(id: String?) = Unit
                    override fun onDone(id: String?) {
                        main.post { finish(id, true) }
                    }
                    override fun onStop(id: String?, interrupted: Boolean) {
                        main.post { finish(id, false) }
                    }
                    @Deprecated("Legacy callback")
                    override fun onError(id: String?) { main.post { finish(id, false) } }
                })
                ready = true
            }
        }
    }

    private fun finish(id: String?, ok: Boolean) {
        if (id != serial.toString()) return
        key = null
        val callback = completion
        completion = null
        callback?.invoke(ok)
    }

    fun toggle(message: RoomChatMessage, done: ((Boolean) -> Unit)? = null) {
        val same = key == message.key
        stop()
        if (!same && ready && engine?.speak(message.text, TextToSpeech.QUEUE_FLUSH, null, serial.toString()) == TextToSpeech.SUCCESS) {
            key = message.key
            completion = done
        } else done?.invoke(false)
    }

    fun stop() {
        val callback = completion
        completion = null
        callback?.invoke(false)
        serial++
        key = null
        engine?.stop()
    }

    fun close() {
        stop()
        ready = false
        engine?.shutdown()
        engine = null
    }
}
