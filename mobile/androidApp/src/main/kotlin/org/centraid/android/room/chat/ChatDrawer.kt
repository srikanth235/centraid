package org.centraid.android.room.chat

import org.centraid.android.kit.navigationFootPadding
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.ui.layout.layout
import org.centraid.android.room.appRoomBackSelector
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.min
import androidx.compose.ui.unit.sp
import centraid.core.v1.Room
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomSearch
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitWords
import org.centraid.android.kit.Surface
import org.centraid.android.kit.rememberReducedMotion
import org.centraid.android.room.NextPageFoot
import org.centraid.android.room.RoomBlockView
import org.centraid.android.room.RoomRowBlock
import org.centraid.android.room.RoomDropdownMenu
import org.centraid.android.room.RoomPlaceholder
import org.centraid.android.room.RoomStatusLineSlot
import org.centraid.android.room.searchHighlighted
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSection
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import org.centraid.android.room.rememberRoomText

private val DRAWER_WIDTH = 320.dp

/**
 * The list of chats, over the Chat room from the leading edge: a scrim behind, the panel 320 dp
 * wide at most. The scrim, system back and a swipe all close it; focus moves into it and, with
 * animations off, it simply appears.
 */
@Composable
internal fun RoomChatDrawer(room: Room, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit, onDismissed: () -> Unit) {
    val closeSelector = room.header_?.back?.selector_id.orEmpty()
    val close: () -> Unit = { if (closeSelector.isNotEmpty()) onTap(closeSelector) else onDismissed() }
    BackHandler { appRoomBackSelector(room)?.let(onTap) ?: onDismissed() }
    val reduced = rememberReducedMotion()
    val slide = remember { Animatable(if (reduced) 1f else 0f) }
    LaunchedEffect(Unit) { if (!reduced) slide.animateTo(1f, tween(200)) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
    val top = WindowInsets.safeDrawing.getTop(LocalDensity.current)
    BoxWithConstraints(Modifier.fillMaxSize().fromScreenTop(top).testTag("room-drawer")) {
        val width = min(DRAWER_WIDTH, maxWidth * 0.85f)
        val widthPx = with(LocalDensity.current) { width.roundToPx() }
        Box(
            Modifier
                .fillMaxSize()
                .background(Color.Black.copy(alpha = 0.32f * slide.value))
                .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, onClick = close)
                .clearAndSetSemantics {}
                .testTag("drawer-scrim"),
        )
        Column(
            Modifier
                .width(width)
                .fillMaxHeight()
                .offset { IntOffset((-(1f - slide.value) * widthPx).toInt(), 0) }
                .shadow(16.dp)
                .background(Surface.page)
                .padding(top = with(LocalDensity.current) { top.toDp() })
                .navigationFootPadding()
                .semantics { paneTitle = room.header_?.title.orEmpty() },
        ) {
            Box(
                Modifier
                    .focusRequester(focus)
                    .focusable()
                    .semantics {
                        heading()
                        contentDescription = room.header_?.title.orEmpty()
                    },
            )
            Box(Modifier.padding(top = 12.dp))
            room.search?.let { search ->
                DrawerSearch(search, onTap, onChange)
                val state = room.header_?.subtitle.orEmpty()
                if (search.open_ && state.isNotEmpty()) {
                    KitText(state, KitType.Meta, Surface.meta, Modifier.padding(start = 12.dp).testTag("search-state"))
                }
            }
            room.status_line?.let { line ->
                if (line.refused && line.action_label.isEmpty()) DrawerRefusal(line.sentence) else RoomStatusLineSlot(line, onTap, Modifier.padding(top = 8.dp))
            }
            DrawerList(room, onTap, onChange)
        }
    }
}

/** The page stands below the status bar; the drawer and its shade cover the screen from its top. */
private fun Modifier.fromScreenTop(inset: Int): Modifier = layout { measurable, constraints ->
    val height = constraints.maxHeight + inset
    val placeable = measurable.measure(constraints.copy(minHeight = height, maxHeight = height))
    layout(placeable.width, constraints.maxHeight) { placeable.place(0, -inset) }
}

@Composable
private fun DrawerList(room: Room, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit) {
    when {
        room.ready == null -> RoomPlaceholder(room, onTap)
        else -> {
            val blocks = room.ready?.blocks.orEmpty()
            val search = room.search?.takeIf { it.open_ }
            val footIndex = blocks.indexOfLast { it.actions != null }.takeIf { index ->
                index >= 0 && blocks[index].actions!!.actions.all { it.quiet }
            } ?: -1
            Column(Modifier.fillMaxSize().testTag("drawer-list")) {
                LazyColumn(Modifier.weight(1f), contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 8.dp)) {
                    drawerItems("recent", search?.recent.orEmpty(), { it.selector_id }) { _, row ->
                        RoomRowBlock(row, onTap, hairline = false)
                    }
                    drawerItems("container", search?.containers.orEmpty(), { it.selector_id }) { _, row ->
                        RoomRowBlock(row, onTap, hairline = false)
                    }
                    drawerItems("block", blocks, {
                        it.section?.selector_id ?: it.row?.selector_id ?: it.actions?.actions?.firstOrNull()?.selector_id.orEmpty()
                    }) { index, block ->
                        when {
                            index == footIndex -> Unit
                            block.actions != null -> block.actions!!.actions.forEach { DrawerAction(it, bold = !it.quiet, onTap) }
                            block.section != null -> DrawerSection(block.section!!, onTap)
                            else -> RoomBlockView(block, onTap, onChange)
                        }
                    }
                    search?.ask?.let { ask ->
                        item(key = "drawer-ask-" + ask.selector_id) {
                            DrawerAction(RoomAction(selector_id = ask.selector_id, label = ask.title, icon = "NewChat", enabled = true), bold = true, onTap)
                        }
                    }
                }
                if (footIndex >= 0) blocks[footIndex].actions!!.actions.forEach { DrawerAction(it, bold = false, onTap) }
            }
        }
    }
}

private fun <T> LazyListScope.drawerItems(
    group: String,
    items: List<T>,
    selector: (T) -> String,
    content: @Composable (Int, T) -> Unit,
) {
    val occurrences = mutableMapOf<String, Int>()
    val keys = items.map {
        val id = selector(it)
        val occurrence = occurrences.getOrDefault(id, 0)
        occurrences[id] = occurrence + 1
        "$group/$occurrence/$id"
    }
    itemsIndexed(items, key = { index, _ -> keys[index] }) { index, item -> content(index, item) }
}

@Composable
private fun DrawerAction(action: RoomAction, bold: Boolean, onTap: (String) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = CHAT_TARGET)
            .clickable(enabled = action.enabled, role = Role.Button) { onTap(action.selector_id) }
            .padding(horizontal = KitGeometry.GUTTER + 6.dp, vertical = 8.dp)
            .testTag(action.selector_id),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        val icon = action.icon.ifEmpty { "Compose" }
        CentraidIcon(icon, tint = if (bold) Surface.ink else Surface.meta, size = 18.dp)
        Text(
            action.label,
            color = if (bold) Surface.ink else Surface.meta,
            fontSize = 16.sp,
            fontWeight = if (bold) FontWeight.SemiBold else FontWeight.Normal,
        )
    }
}

@Composable
private fun DrawerSection(section: RoomSection, onTap: (String) -> Unit) {
    Column(Modifier.fillMaxWidth().padding(top = 12.dp)) {
        if (section.heading.isNotEmpty()) {
            Text(
                section.heading,
                color = Surface.meta,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.padding(horizontal = KitGeometry.GUTTER + 6.dp, vertical = 6.dp).semantics { heading() },
            )
        }
        section.blocks.forEach { block -> block.row?.let { DrawerRow(it, onTap) } }
        NextPageFoot(section.next_page_selector_id, section.next_page_failed, onTap)
    }
}

@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
private fun DrawerRow(row: RoomRow, onTap: (String) -> Unit) {
    var menuOpen by remember(row.selector_id) { mutableStateOf(false) }
    Box(Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER)) {
        Column(
            Modifier
                .fillMaxWidth()
                .heightIn(min = CHAT_TARGET)
                .clip(RoundedCornerShape(16.dp))
                .then(if (row.current) Modifier.background(Surface.fill) else Modifier)
                .combinedClickable(
                    role = Role.Button,
                    onClick = { onTap(row.selector_id) },
                    onLongClick = { if (row.menu != null) menuOpen = true },
                )
                .padding(horizontal = 6.dp, vertical = 13.dp)
                .testTag(row.selector_id)
                .semantics { selected = row.current },
        ) {
            Text(
                searchHighlighted(row.title, row.title_highlights, Surface.ink),
                color = Surface.ink,
                fontSize = 16.sp,
                lineHeight = 22.sp,
                maxLines = 2,
            )
            if (row.meta.isNotEmpty()) {
                Text(
                    searchHighlighted(row.meta, row.meta_highlights, Surface.ink),
                    color = Surface.meta, fontSize = 14.sp, lineHeight = 18.sp,
                )
            }
        }
        row.menu?.let { RoomDropdownMenu(it, menuOpen, { menuOpen = false }) { id -> menuOpen = false; onTap(id) } }
    }
}

@Composable
private fun DrawerSearch(search: RoomSearch, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit) {
    val state = rememberRoomText(search.selector_id, search.term, search.accepted_seq, onChange)
    var term by remember { mutableStateOf(state.value) }
    fun edit(next: String) {
        state.onEdit(next)?.let { (text, seq) ->
            onChange(RoomChange(selector_id = search.selector_id, seq = seq, text = text))
        }
    }
    LaunchedEffect(search.open_) {
        if (search.open_) edit(term) else term = search.term
    }
    LaunchedEffect(state.value) { term = state.value }
    val focus = LocalFocusManager.current
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER, vertical = 4.dp)
            .heightIn(min = CHAT_TARGET)
            .clip(CircleShape)
            .background(Surface.fill)
            .padding(start = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        CentraidIcon("Search", tint = Surface.meta, size = 16.dp)
        Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
            if (term.isEmpty()) Text(search.placeholder, color = Surface.meta, fontSize = 16.sp, maxLines = 1)
            BasicTextField(
                value = term,
                onValueChange = { next ->
                    term = next
                    if (search.open_) edit(next)
                },
                singleLine = true,
                keyboardOptions = if (search.verbatim) KeyboardOptions(autoCorrectEnabled = false) else KeyboardOptions.Default,
                textStyle = LocalTextStyle.current.copy(color = Surface.ink, fontSize = 16.sp),
                cursorBrush = SolidColor(Surface.ink),
                modifier = Modifier
                    .fillMaxWidth()
                    .onFocusChanged { if (it.isFocused && !search.open_) onTap(search.selector_id) }
                    .testTag(search.selector_id.ifEmpty { "drawer-search" }),
            )
        }
        if (search.open_ && search.close_selector_id.isNotEmpty()) {
            ChatGlyphKey("X", KitWords.CLOSE_SEARCH, search.close_selector_id, Surface.meta, glyph = 16.dp) {
                focus.clearFocus()
                onTap(search.close_selector_id)
            }
        }
    }
}

/** A change to the chats that was refused (ChatsError): a strip under the search field, never a floating pill. */
@Composable
private fun DrawerRefusal(sentence: String) {
    Row(
        Modifier
            .fillMaxWidth()
            .padding(start = KitGeometry.GUTTER, end = KitGeometry.GUTTER, top = 4.dp)
            .background(Surface.fill, RoundedCornerShape(12.dp))
            .padding(horizontal = 12.dp, vertical = 10.dp)
            .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }
            .testTag("chat-drawer-refusal"),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CentraidIcon(iconKey = "AlertCircle", tint = StateColor.Red.text, size = 16.dp)
        Text(sentence, color = Surface.ink, fontSize = 14.sp, modifier = Modifier.weight(1f))
    }
}
