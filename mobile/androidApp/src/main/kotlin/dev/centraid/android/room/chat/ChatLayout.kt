package dev.centraid.android.room.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import centraid.core.v1.Room
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChatThread
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKey
import centraid.core.v1.RoomKeyRole
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.ChatDictation
import dev.centraid.android.kit.FailureView
import dev.centraid.android.kit.IconKey
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitWords
import dev.centraid.android.kit.RowSkeleton
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.bandStrip
import dev.centraid.android.kit.readableColumn
import dev.centraid.android.room.RoomBandSlot
import dev.centraid.android.room.RoomDropdownMenu
import dev.centraid.android.room.RoomStatusLineSlot

/**
 * CHAT, the Chat tab's root: the header, the canvas, the setup card and composer pinned above the
 * shell band, and no band while the keyboard is up. Every word comes from the room.
 */
@Composable
internal fun RoomChatLayout(room: Room, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit, modifier: Modifier = Modifier) {
    val thread = room.ready?.blocks?.firstNotNullOfOrNull { it.chat_thread }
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
            dictation.stop()
        }
    }
    LaunchedEffect(dictation.listening) { if (dictation.listening) reader.stop() }
    val keyboardUp = WindowInsets.ime.getBottom(LocalDensity.current) > 0
    val env = ChatEnv(onTap, onChange, reader, dictation.listening)
    val opener = room.header_?.keys?.firstOrNull { it.role == RoomKeyRole.ROOM_KEY_ROLE_LEADING }?.selector_id.orEmpty()
    Column(modifier.fillMaxSize().background(Surface.plainPage).testTag("room-chat")) {
        room.header_?.let { ChatHeader(it, onTap) }
        var statusPx by remember { mutableIntStateOf(0) }
        Box(Modifier.weight(1f).fillMaxWidth().readableColumn()) {
            when {
                room.loading != null -> RowSkeleton()
                room.failed != null -> {
                    val failed = room.failed!!
                    FailureView(
                        sentence = failed.sentence,
                        remedy = "",
                        onRetry = failed.retry_selector_id.takeIf { it.isNotEmpty() }?.let { id -> { onTap(id) } },
                        retryLabel = failed.retry_label.ifEmpty { KitWords.RETRY },
                    )
                }
                thread != null -> ChatTranscript(thread, env, latestLift = if (room.status_line != null) with(LocalDensity.current) { statusPx.toDp() } else 0.dp)
            }
            room.status_line?.let { line ->
                Box(Modifier.align(Alignment.BottomCenter).onSizeChanged { statusPx = it.height }) { RoomStatusLineSlot(line, onTap) }
            }
            if (opener.isNotEmpty()) ChatEdgeSwipe(Modifier.align(Alignment.CenterStart)) { onTap(opener) }
        }
        thread?.let { ChatFoot(it, env, dictation) }
        if (!keyboardUp) {
            room.band?.let { band ->
                Column(Modifier.fillMaxWidth().readableColumn().bandStrip()) { RoomBandSlot(band, onTap) }
            }
        }
    }
}

@Composable
private fun ChatFoot(thread: RoomChatThread, env: ChatEnv, dictation: ChatDictation) {
    val foot = chatFoot(thread)
    if (foot.isEmpty()) return
    Column(
        Modifier.fillMaxWidth().readableColumn().padding(horizontal = KitGeometry.GUTTER).padding(top = 4.dp, bottom = 8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        foot.forEach { part ->
            when (part) {
                ChatFoot.SETUP -> thread.setup?.let { ChatSetupCard(it, env.onTap) }
                ChatFoot.BANNER -> thread.banner?.let { ChatBannerCard(it, env.onTap) }
                ChatFoot.ERROR -> thread.composer?.let {
                    Text(
                        it.error,
                        color = dev.centraid.android.kit.StateColor.Red.text,
                        fontSize = 13.sp,
                        lineHeight = 18.sp,
                        modifier = Modifier.padding(horizontal = 12.dp).testTag("chat-error"),
                    )
                }
                ChatFoot.COMPOSER -> thread.composer?.let { ChatComposerArea(it, thread.messages.lastOrNull(), env, dictation) }
            }
        }
    }
}

/** A drag in from the leading edge opens the list of chats. */
@Composable
private fun ChatEdgeSwipe(modifier: Modifier, onOpen: () -> Unit) {
    var travelled by remember { mutableFloatStateOf(0f) }
    val threshold = with(LocalDensity.current) { 48.dp.toPx() }
    Box(
        modifier
            .width(20.dp)
            .fillMaxHeight(0.6f)
            .draggable(
                orientation = Orientation.Horizontal,
                state = rememberDraggableState { travelled += it },
                onDragStarted = { travelled = 0f },
                onDragStopped = { if (travelled > threshold) onOpen() },
            ),
    )
}

/** Chats and New chat at the edges, the title between them; a saved chat's title opens its menu. */
@Composable
internal fun ChatHeader(header: RoomHeader, onTap: (String) -> Unit) {
    var menuOpen by remember { mutableStateOf(false) }
    val leading = header.keys.filter { it.role == RoomKeyRole.ROOM_KEY_ROLE_LEADING }
    val trailing = header.keys.filter { it.role != RoomKeyRole.ROOM_KEY_ROLE_LEADING }
    Row(
        Modifier.fillMaxWidth().readableColumn().padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp).testTag("room-header"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        leading.forEach { ChatRoundKey(it, onTap) }
        Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
            if (header.title.isNotEmpty()) {
                val menu = header.title_menu
                Row(
                    Modifier
                        .heightIn(min = KitGeometry.ROW_MIN)
                        .then(if (menu != null) Modifier.clickable(role = Role.Button) { menuOpen = true }.testTag("chat-title") else Modifier),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(
                        header.title,
                        color = Surface.ink,
                        fontSize = 16.sp,
                        lineHeight = 22.sp,
                        fontWeight = FontWeight.SemiBold,
                        textAlign = TextAlign.Center,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false).semantics { heading() },
                    )
                    if (menu != null) CentraidIcon(iconKey = "ChevronDown", tint = Surface.meta, size = 14.dp)
                }
                header.title_menu?.let { menu ->
                    RoomDropdownMenu(menu = menu, expanded = menuOpen, onDismiss = { menuOpen = false }, onTap = { id ->
                        menuOpen = false
                        onTap(id)
                    })
                }
            }
        }
        trailing.forEach { ChatRoundKey(it, onTap) }
    }
}

@Composable
private fun ChatRoundKey(key: RoomKey, onTap: (String) -> Unit) {
    IconKey(
        iconKey = key.icon.ifEmpty { "MoreHoriz" },
        label = key.label,
        testTag = key.selector_id,
        enabled = key.enabled,
        bordered = true,
    ) { onTap(key.selector_id) }
}
