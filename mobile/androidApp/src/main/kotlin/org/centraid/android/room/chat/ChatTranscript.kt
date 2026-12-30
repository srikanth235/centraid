package org.centraid.android.room.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomChatMessage
import centraid.core.v1.RoomChatStarter
import centraid.core.v1.RoomChatThread
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.Surface
import org.centraid.android.kit.rememberInsetPress
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.rememberLargestText
import org.centraid.android.kit.rememberReducedMotion
import org.centraid.android.kit.kitBorderedCard
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/**
 * The canvas. An empty chat is the greeting at the top and the starters just above the composer.
 * Otherwise the messages: a new question goes to the top of the viewport and holds there while its
 * answer grows. Streamed text follows the bottom only for a reader who went there; otherwise the
 * Latest key offers the way down.
 */
@Composable
internal fun ChatTranscript(thread: RoomChatThread, env: ChatEnv, modifier: Modifier = Modifier, latestLift: Dp = 0.dp) {
    val body = chatBody(thread)
    val questionKey = thread.messages.lastOrNull { it.mine }?.key
    var seenQuestion by remember { mutableStateOf(questionKey) }
    if (ChatBody.MESSAGES !in body) {
        ChatEmptyCanvas(thread, body, env, modifier)
        return
    }
    val scroll = rememberScrollState()
    val scope = rememberCoroutineScope()
    val reduced = rememberReducedMotion()
    val density = LocalDensity.current
    val messages = thread.messages
    val lastQuestion = messages.indexOfLast { it.mine }
    val head = if (lastQuestion > 0) messages.subList(0, lastQuestion) else emptyList()
    val tail = if (lastQuestion >= 0) messages.subList(lastQuestion, messages.size) else messages
    val last = messages.last()
    var viewportPx by remember { mutableIntStateOf(0) }
    var tailPx by remember { mutableIntStateOf(0) }
    var tailTop by remember { mutableIntStateOf(0) }
    var tailKey by remember { mutableStateOf<String?>(null) }
    var pinned by remember { mutableStateOf(false) }
    var following by remember { mutableStateOf(true) }
    var placing by remember { mutableStateOf(false) }
    var seenFirst by remember { mutableStateOf(messages.first().key) }
    var seenHeight by remember { mutableIntStateOf(0) }

    LaunchedEffect(Unit) {
        if (questionKey != seenQuestion) return@LaunchedEffect
        snapshotFlow { scroll.maxValue }.first { it > 0 }
        if (!pinned) scroll.scrollTo(scroll.maxValue)
    }
    LaunchedEffect(scroll) {
        snapshotFlow { scroll.value }.collect { value ->
            if (scroll.isScrollInProgress && !placing) following = value >= scroll.maxValue - AT_BOTTOM_PX
        }
    }
    LaunchedEffect(questionKey) {
        if (questionKey == null || questionKey == seenQuestion) return@LaunchedEffect
        seenQuestion = questionKey
        pinned = true
        following = false
        snapshotFlow { tailKey == questionKey && scroll.maxValue >= tailTop }.first { it }
        placing = true
        try {
            if (reduced) scroll.scrollTo(tailTop) else scroll.animateScrollTo(tailTop)
        } finally {
            placing = false
        }
    }
    LaunchedEffect(last.text.length, last.streaming) {
        if (last.streaming && following && !scroll.isScrollInProgress) scroll.scrollTo(scroll.maxValue)
    }
    val first = messages.first().key
    LaunchedEffect(first, scroll.maxValue) {
        if (seenFirst != first && messages.any { it.key == seenFirst }) {
            scroll.scrollTo((scroll.value + scroll.maxValue - seenHeight).coerceAtLeast(0))
        }
        seenHeight = scroll.maxValue
        seenFirst = first
    }
    val farBelow by remember { derivedStateOf { offersLatest(hidden = tailTop + tailPx - (scroll.value + viewportPx), viewport = viewportPx) } }
    val spacer = if (pinned) with(density) { (viewportPx - tailPx - 2 * EDGE.roundToPx()).coerceAtLeast(0).toDp() } else 0.dp

    Box(modifier.fillMaxSize().onSizeChanged { viewportPx = it.height }) {
        Column(
            Modifier.fillMaxSize().verticalScroll(scroll).padding(horizontal = KitGeometry.GUTTER, vertical = EDGE),
        ) {
            thread.earlier?.let { ChatButtons(listOf(it), env.onTap, Modifier.padding(bottom = 16.dp)) }
            if (head.isNotEmpty()) {
                Column(verticalArrangement = Arrangement.spacedBy(16.dp)) { ChatMessages(head, env) }
            }
            Column(
                Modifier
                    .padding(top = if (head.isNotEmpty()) 16.dp else 0.dp)
                    .onSizeChanged { tailPx = it.height }
                    .onGloballyPositioned {
                        tailTop = it.positionInParent().y.toInt()
                        tailKey = questionKey
                    },
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) { ChatMessages(tail, env) }
            Spacer(Modifier.height(spacer))
        }
        if (farBelow && thread.latest_label.isNotEmpty()) {
            val press = rememberInsetPress()
            Box(
                Modifier
                    .align(Alignment.BottomCenter)
                    .padding(bottom = 4.dp + latestLift)
                    .size(CHAT_TARGET)
                    .then(press.button { scope.launch { scroll.animateScrollTo(scroll.maxValue) } })
                    .semantics { contentDescription = thread.latest_label }
                    .testTag("chat-latest"),
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    Modifier.size(40.dp).kitBorderedCard(CircleShape).then(press.face()),
                    contentAlignment = Alignment.Center,
                ) { CentraidIcon(iconKey = "ArrowDown", tint = Surface.ink, size = 18.dp) }
            }
        }
    }
}

@Composable
private fun ChatMessages(messages: List<RoomChatMessage>, env: ChatEnv) = messages.forEach { message ->
    key(message.key) { ChatMessageView(remember(message) { message }, env) }
}

private const val AT_BOTTOM_PX = 16
private val EDGE = 8.dp

/** The key to the latest covers the page, so it stands only over more than a third of a page unread. */
internal fun offersLatest(hidden: Int, viewport: Int): Boolean = viewport > 0 && hidden * 3 > viewport

@Composable
private fun ChatEmptyCanvas(thread: RoomChatThread, body: List<ChatBody>, env: ChatEnv, modifier: Modifier) {
    val settingUp = thread.setup != null
    val greeting: @Composable () -> Unit = {
        thread.greeting?.takeIf { ChatBody.GREETING in body }?.let { greeting ->
            Column(
                Modifier.fillMaxWidth().padding(top = if (settingUp) 32.dp else 0.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    greeting.title,
                    color = Surface.ink,
                    fontSize = 26.sp,
                    lineHeight = 33.sp,
                    fontWeight = FontWeight.SemiBold,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.semantics { heading() },
                )
                if (greeting.line.isNotEmpty()) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        CentraidIcon(iconKey = "Lock", tint = Surface.meta, size = 12.dp)
                        Text(greeting.line, color = Surface.meta, fontSize = 13.sp, lineHeight = 18.sp)
                    }
                }
            }
        }
    }
    val starters = ChatBody.STARTERS in body
    if (settingUp) {
        Column(modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)) {
            greeting()
            if (starters) ChatStarterGrid(thread.starters, env.onTap, Modifier.padding(top = 24.dp))
        }
        return
    }
    Column(modifier.fillMaxSize().padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)) {
        Box(Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()), contentAlignment = Alignment.Center) { greeting() }
        if (starters) ChatStarterGrid(thread.starters, env.onTap, Modifier.padding(top = 16.dp, bottom = 8.dp))
    }
}

/** Two cards to a row; a lone last one leaves the cell beside it empty. */
@Composable
private fun ChatStarterGrid(starters: List<RoomChatStarter>, onTap: (String) -> Unit, modifier: Modifier) {
    val columns = if (rememberLargestText()) 1 else 2
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        starters.chunked(columns).forEach { row ->
            Row(Modifier.fillMaxWidth().height(IntrinsicSize.Max), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                row.forEach { ChatStarterCard(it, onTap, Modifier.weight(1f).fillMaxHeight()) }
                repeat(columns - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

@Composable
private fun ChatStarterCard(starter: RoomChatStarter, onTap: (String) -> Unit, modifier: Modifier) {
    val live = starter.selector_id.isNotEmpty()
    Column(
        modifier
            .alpha(if (live) 1f else 0.45f)
            .kitBorderedCard(borderColor = Surface.line)
            .heightIn(min = CHAT_TARGET)
            .then(if (live) Modifier.clickable(role = Role.Button) { onTap(starter.selector_id) }.testTag(starter.selector_id) else Modifier)
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(7.dp)) {
            Box(Modifier.padding(top = 6.dp).size(8.dp).clip(CircleShape).background(appAccent(starter.app_key).fill))
            Text(starter.title, color = Surface.ink, fontSize = 14.sp, lineHeight = 19.sp, fontWeight = FontWeight.SemiBold)
        }
        if (starter.meta.isNotEmpty()) {
            Text(starter.meta, color = Surface.meta, fontSize = 13.sp, lineHeight = 18.sp, modifier = Modifier.padding(start = 15.dp))
        }
    }
}
