package org.centraid.android.room

import org.centraid.android.glance.LocalWidgetWall
import org.centraid.android.glance.WidgetWall
import org.centraid.android.glance.widgetWall
import org.centraid.android.kit.BandKey
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import centraid.core.v1.RoomCrumb
import org.centraid.android.kit.rememberLargestText
import kotlinx.coroutines.launch
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.navigationBars
import org.centraid.android.kit.AppMark
import centraid.core.v1.RoomChip
import centraid.core.v1.RoomActionBar
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.lazy.layout.LazyLayoutCacheWindow
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ModalBottomSheetProperties
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import org.centraid.android.theme.centraidDark
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.draw.drawBehind
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.rememberUpdatedState
import org.centraid.android.session.AppSession
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.pointerInput
import org.centraid.android.kit.rememberReducedMotion
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.SubcomposeLayout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.Room
import centraid.core.v1.RoomBack
import centraid.core.v1.RoomBand
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomCalendarView
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomFilterMenu
import centraid.core.v1.RoomExplicitSave
import centraid.core.v1.RoomHeader
import centraid.core.v1.RoomKey
import centraid.core.v1.RoomKeyRole
import centraid.core.v1.RoomMenuItem
import centraid.core.v1.RoomKind
import org.centraid.android.room.chat.RoomChatDrawer
import org.centraid.android.room.chat.RoomChatLayout
import centraid.core.v1.RoomSearch
import centraid.core.v1.RoomSelection
import centraid.core.v1.RoomStatusLine
import centraid.core.v1.StatusLine as StatusLineMessage
import org.centraid.android.kit.StatusLine
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import org.centraid.android.kit.AppBand
import org.centraid.android.kit.AppBandTab
import org.centraid.android.kit.BandPolicy
import org.centraid.android.kit.BandSearchKey
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.FailureView
import org.centraid.android.kit.TITLE_MAX_LINES
import org.centraid.android.kit.TITLE_TOP_PAD
import org.centraid.android.kit.TitleBackKey
import org.centraid.design.CentraidGeometry
import org.centraid.android.kit.HeaderAddKey
import org.centraid.android.kit.HeaderKey
import org.centraid.android.kit.IconKey
import org.centraid.android.kit.InkButton
import centraid.core.v1.RoomPhotoZoom
import centraid.core.v1.RoomPhotoZoomed
import org.centraid.android.kit.DISABLED_KEY_ALPHA
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitLink
import org.centraid.android.kit.SearchClearKey
import org.centraid.android.kit.KitPillButton
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.OneLineIfClose
import org.centraid.android.kit.KitWords
import org.centraid.android.kit.LocalBandSearchKey
import org.centraid.android.kit.LocalContentImageCacheScope
import org.centraid.android.kit.clearContentImageCacheScope
import org.centraid.android.kit.LocalAppAccentId
import org.centraid.android.kit.LocalBandHazeState
import org.centraid.android.kit.LocalBandOpaqueFallback
import org.centraid.android.kit.rememberHighTextContrast
import org.centraid.android.kit.RowSkeleton
import org.centraid.android.kit.SecureWindow
import org.centraid.android.kit.sheetPolicy
import org.centraid.android.kit.SheetRoom
import org.centraid.android.kit.sheetScrim
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.rememberUpdatedState
import org.centraid.android.kit.StageScheme
import org.centraid.android.room.chat.chatPhotoRefs
import org.centraid.android.kit.StageKey
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.rememberInsetPress
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.bandFloor
import org.centraid.android.kit.bandGround
import org.centraid.android.kit.bandStrip
import org.centraid.android.kit.navigationFootPadding
import org.centraid.android.kit.kitCard
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.menuTestIds
import org.centraid.android.kit.readableColumn
import org.centraid.android.theme.centraidColor
import org.centraid.android.theme.centraidType
import androidx.compose.runtime.CompositionLocalProvider
import dev.chrisbanes.haze.HazeState
import dev.chrisbanes.haze.hazeSource
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import org.centraid.design.CentraidScale

/** Said over the page in front when no room could say it. */
internal val LocalNotice = compositionLocalOf<RoomStatusLine?> { null }

internal val LocalSearchPhotoPaths = compositionLocalOf { emptyMap<String, String>() }

@Composable
private fun rememberSearchPhotoPaths(room: Room): Map<String, String> {
    val blocks = room.ready?.blocks.orEmpty()
    // The resolver accepts only the latest lookup in a room, so all rows share one batch.
    val refs = remember(blocks, room.avatars) {
        blocks.asSequence()
            .flatMap { block -> sequenceOf(block) + block.section?.blocks.orEmpty().asSequence() }
            .flatMap { block ->
                sequenceOf(block.row?.mark) + block.trash?.rows.orEmpty().asSequence().map { it.mark }
            }
            .mapNotNull { it?.thumb?.ref }
            .plus(blocks.flatMap { it.chat_thread?.messages.orEmpty() }.flatMap(::chatPhotoRefs))
            .filter(::shouldResolvePhotoReference)
            .plus(room.avatars)
            .distinct()
            .toList()
    }
    val resolver = LocalRoomPhotoContentResolver.current
    var paths by remember(resolver.scopeKey) { mutableStateOf(emptyMap<String, String>()) }
    LaunchedEffect(resolver.scopeKey, refs) {
        val retained = paths.filterKeys(refs.toSet()::contains)
        val missing = refs.filterNot(retained::containsKey)
        paths = if (resolver.scopeKey.isNotEmpty() && missing.isNotEmpty()) {
            retained + resolver.resolve(missing)
        } else {
            retained
        }
        // A restored phone still has these to fetch.
        if (resolver.scopeKey.isNotEmpty()) {
            room.avatars.filterNot(paths::containsKey).forEach { hash ->
                resolver.documentFile(hash)?.let { paths = paths + (hash to it) }
            }
        }
    }
    return paths
}

@Composable
internal fun PhotoLibraryStage(content: @Composable () -> Unit, header: @Composable () -> Unit) {
    SubcomposeLayout(Modifier.fillMaxSize()) { constraints ->
        val top = subcompose("header", header).single().measure(constraints.copy(minHeight = 0))
        // The shade overlaps the grid. Only the header above it reserves space.
        val inset = (top.height - PHOTO_HEADER_FADE.roundToPx()).coerceAtLeast(0).toDp()
        val grid = subcompose("grid") {
            CompositionLocalProvider(LocalPhotoHeaderInset provides inset, content = content)
        }.single().measure(constraints)
        layout(grid.width, grid.height) {
            grid.place(0, 0)
            top.place(0, 0)
        }
    }
}

@Composable
internal fun RoomPlaceholder(room: Room, onTap: (String) -> Unit) {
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
    }
}

@Composable
internal fun RoomView(
    room: Room,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    onScrolled: (anchorSelectorId: String, fractionMilli: Int) -> Unit = { _, _ -> },
    onCanvas: (RoomCanvasEvent) -> Unit = {},
    modifier: Modifier = Modifier,
    inlineSheet: Boolean = false,
    onDismissed: () -> Unit = {},
) {
    val cacheScope = LocalRoomPhotoContentResolver.current.scopeKey.takeIf { !room.secure }.orEmpty()
    DisposableEffect(cacheScope) {
        onDispose { clearContentImageCacheScope(cacheScope) }
    }
    val solidPlates = room.secure || room.kind == RoomKind.ROOM_KIND_CHAT || room.ready?.blocks.orEmpty().any { it.photo_grid != null }
    val canCaptureBackdrop = !solidPlates && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && !rememberHighTextContrast()
    val editing = remember(room.key) { InlineEditing() }
    val hazeState = remember(room.key, canCaptureBackdrop) {
        if (canCaptureBackdrop) HazeState(initialBlurEnabled = true) else null
    }
    CompositionLocalProvider(
        LocalInlineEditing provides editing,
        LocalContentImageCacheScope provides cacheScope,
        LocalSearchPhotoPaths provides rememberSearchPhotoPaths(room),
        LocalAppAccentId provides room.hue_key,
        LocalBandHazeState provides hazeState,
        LocalBandOpaqueFallback provides solidPlates,
    ) {
        if (room.secure) SecureWindow(secure = true)
        val backSelector = appRoomBackSelector(room)
        val holdsBack = room.kind == RoomKind.ROOM_KIND_SHEET || explicitSaveOf(room.ready?.blocks.orEmpty()) != null
        BackHandler(enabled = backSelector != null || holdsBack) { backSelector?.let(onTap) ?: onDismissed() }

        when (room.kind) {
            RoomKind.ROOM_KIND_STAGE -> RoomStageLayout(room, onTap, onChange, onCanvas, modifier, onDismissed)
            RoomKind.ROOM_KIND_CHAT -> RoomChatLayout(room, onTap, onChange, modifier)
            RoomKind.ROOM_KIND_DRAWER -> RoomChatDrawer(room, onTap, onChange, onDismissed)
            RoomKind.ROOM_KIND_SHEET -> if (inlineSheet) {
                RoomSheetBody(room, onTap, onChange, onCanvas, modifier)
            } else {
                RoomSheetModal(room, onTap, onChange, onCanvas, modifier, onDismissed)
            }
            else -> CompositionLocalProvider(
                LocalSaveInHeader provides (
                    room.kind == RoomKind.ROOM_KIND_EDITOR && explicitSaveOf(room.ready?.blocks.orEmpty()) != null
                    ),
            ) {
                RoomStandardLayout(room, onTap, onChange, onScrolled, onCanvas, modifier.finishOnBlankTap(editing))
            }
        }
    }
}

internal fun appRoomBackSelector(room: Room): String? =
    room.selection?.takeIf { it.on }?.done_selector_id?.takeIf { it.isNotEmpty() }
        ?: room.search?.takeIf { it.open_ }?.close_selector_id?.takeIf { it.isNotEmpty() }
        ?: openPhotoDetails(room)
        ?: visibleWayOut(room)
        ?: room.band?.home_selector_id?.takeIf { it.isNotEmpty() }
        ?: room.band?.tabs?.firstOrNull()?.takeIf { room.kind == RoomKind.ROOM_KIND_CHAT && !it.selected }?.selector_id

private fun openPhotoDetails(room: Room): String? =
    room.ready?.blocks?.firstNotNullOfOrNull { it.photo_grid?.viewer }
        ?.takeIf { it.details_open && it.info != null }?.current?.selector_id?.takeIf { it.isNotEmpty() }

private fun visibleWayOut(room: Room): String? {
    val back = room.header_?.back?.selector_id?.takeIf { it.isNotEmpty() }
    val save = explicitSaveOf(room.ready?.blocks.orEmpty())
    val cancel = save?.takeIf { it.saved_label.isEmpty() }?.cancel_selector_id?.takeIf { it.isNotEmpty() }
    val cancelInHeader = room.kind == RoomKind.ROOM_KIND_EDITOR || room.kind == RoomKind.ROOM_KIND_SHEET
    return if (cancelInHeader) cancel ?: back else back ?: cancel
}

@Composable
private fun RoomStandardLayout(
    room: Room,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    onScrolled: (String, Int) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
    modifier: Modifier,
) {
    val isEditor = room.kind == RoomKind.ROOM_KIND_EDITOR
    val showBand = !isEditor && room.band != null && room.selection?.on != true && room.search?.open_ != true
    val pinned = room.ready?.blocks.orEmpty().mapNotNull { it.section }.filter { it.pinned }
    val hasBar = showBand || room.selection?.on == true || room.search?.open_ == true || room.foot != null || room.action_bar != null ||
        room.timer != null || room.float_bar != null || pinned.any { !it.ruled }
    val solidFoot = room.foot != null || room.action_bar?.labelled == false || pinned.any { it.ruled }
    val walled = room.isWall
    val listState = key(walled) { rememberRoomListState(dense = room.key == "notes") }
    val photoAway = remember(room.key) { mutableStateOf(false) }
    val photoDate = remember(room.key) { mutableStateOf("") }
    val photoLibrary = room.ready?.blocks?.firstOrNull()?.photo_grid?.let { it.library && it.viewer == null } == true
    val libraryLine = if (photoLibrary) room.ready?.blocks?.firstNotNullOfOrNull { it.banner } else null
    val blocks = room.ready?.blocks.orEmpty()
    val docColumns = if (rememberLargestText()) 1 else DOC_COLUMNS
    // A saved fraction of an entire section needs its original height. New rows have their own anchors.
    val wholeSectionAnchor = room.restore?.takeIf { it.anchor_fraction_milli > 0 }?.anchor_selector_id
    val items = remember(blocks, libraryLine, docColumns, wholeSectionAnchor) {
        val content = if (libraryLine != null) blocks.filter { it.banner == null } else blocks
        roomListItems(content, docColumns, wholeSectionAnchor)
    }
    val readyBlocks = remember(items) { items.map { it.block } }
    val introPage = readyBlocks.singleOrNull()?.intro != null
    val captureItem = remember(readyBlocks) {
        readyBlocks.indexOfFirst { top ->
            val form = top.form ?: top.section?.blocks?.lastOrNull()?.form
            form?.fields?.firstOrNull()?.info_selector_id == "capture/info"
        }
    }
    val capturing = captureItem >= 0
    val hasWidgets = remember(readyBlocks) { readyBlocks.any { it.widgets != null } }
    val search = room.search?.takeIf { it.open_ }
    val recents = search?.recent.orEmpty()
    val containers = search?.containers.orEmpty()
    val ask = search?.ask
    val anchors = remember(recents, containers, items, ask?.selector_id) {
        buildList {
            recents.mapTo(this) { it.selector_id }
            containers.mapTo(this) { it.selector_id }
            val used = toHashSet()
            items.mapTo(this) { item -> item.anchor.takeIf(used::add).orEmpty() }
            ask?.let { add(it.selector_id) }
        }
    }
    var footerHeightPx by remember(room.key) { mutableIntStateOf(0) }
    var captureHeightPx by remember(room.key) { mutableIntStateOf(0) }
    var messageHeightPx by remember(room.key) { mutableIntStateOf(0) }
    val toolbarHeight = remember(room.key) { mutableIntStateOf(0) }
    val noteHistory = remember(room.key) { mutableStateOf<NoteHistory?>(null) }
    val worksOnPhoto = readyBlocks.any(::isPhotoStage)
    val messageAnchor = if (worksOnPhoto) remember(room.key) { CanvasMessageAnchor() } else null
    val density = LocalDensity.current
    val canvasFoot = if (hasBar && readyBlocks.any { it.note_editor == null && it.photo_grid == null && fillsPage(it) }) {
        with(density) { footerHeightPx.toDp() } + FOOT_REST
    } else {
        0.dp
    }
    // Keep space for the title, its due preview and Notes above the keyboard and Undo.
    val compactCapture = capturing && captureHeightPx > 0 && with(density) {
        (captureHeightPx - footerHeightPx).toDp() < 188.dp + 48.dp * fontScale
    }
    val fullWidthCanvas = readyBlocks.any { block ->
        block.photo_grid != null ||
            (block.calendar_grid != null && block.calendar_grid!!.view != RoomCalendarView.ROOM_CALENDAR_VIEW_LIST)
    }

    LaunchedEffect(room.restore, anchors) {
        val place = room.restore ?: return@LaunchedEffect
        if (place.anchor_selector_id.isEmpty()) return@LaunchedEffect
        val index = roomAnchorIndex(place.anchor_selector_id, anchors, items, recents.size + containers.size)
        if (index >= 0) {
            listState.scrollToItem(index)
            if (place.anchor_fraction_milli > 0) {
                val item = listState.layoutInfo.visibleItemsInfo.firstOrNull { it.index == index }
                if (item != null) {
                    val offset = item.size.toLong() * place.anchor_fraction_milli.coerceAtMost(999) / 1000
                    listState.scrollToItem(index, offset.toInt())
                }
            }
        }
    }

    if (capturing) {
        val index = recents.size + containers.size + captureItem
        LaunchedEffect(listState, index) {
            androidx.compose.runtime.withFrameNanos { }
            if (listState.layoutInfo.visibleItemsInfo.none { it.index == index }) {
                listState.scrollToItem(index)
            }
            // Return can grow the same section without changing the keyboard or footer.
            snapshotFlow {
                val layout = listState.layoutInfo
                val item = layout.visibleItemsInfo.firstOrNull { it.index == index } ?: return@snapshotFlow null
                (layout.viewportEndOffset - layout.afterContentPadding) to item.size
            }.filterNotNull().distinctUntilChanged().collect { (bottom, height) ->
                if (bottom <= 0) return@collect
                val item = listState.layoutInfo.visibleItemsInfo.firstOrNull { it.index == index }
                if (item != null && item.offset + height > bottom) {
                    listState.scrollToItem(index, (height - bottom).coerceAtLeast(0))
                }
            }
        }
    }

    LaunchedEffect(listState, anchors) {
        snapshotFlow {
            if (listState.isScrollInProgress) return@snapshotFlow null
            val index = listState.firstVisibleItemIndex
            val selector = anchors.getOrNull(index)?.takeIf(String::isNotEmpty) ?: return@snapshotFlow null
            val item = listState.layoutInfo.visibleItemsInfo.firstOrNull { it.index == index && it.key == selector }
                ?: return@snapshotFlow null
            // A fractional heading position must not be mistaken for a saved whole-section fraction.
            val entry = items.getOrNull(index - recents.size - containers.size)
            if (entry?.group != null && entry.block.section != null) return@snapshotFlow selector to 0
            val offset = listState.firstVisibleItemScrollOffset.coerceIn(0, item.size)
            val fraction = offset.toLong() * 1000 / item.size.coerceAtLeast(1)
            selector to fraction.coerceAtMost(999).toInt()
        }
            .filterNotNull()
            .distinctUntilChanged()
            .collect { (selector, fraction) -> onScrolled(selector, fraction) }
    }

    val pullPx = with(density) { PULL_TURN_FULL.toPx() }
    val reduced = rememberReducedMotion()
    val pull = remember(room.key, pullPx, reduced) {
        LockupPull(pullPx, enabled = !reduced && room.header_?.lockup != null) { !listState.canScrollBackward }
    }
    val roundHero = room.ready?.blocks?.take(2)?.any { it.hero?.mark?.initials?.round == true } == true
    val wall = remember { WidgetWall() }
        .takeIf { room.ready?.blocks?.firstOrNull()?.widget_preview != null }
    val washTone = appAccent()
    val statusTop = WindowInsets.statusBars.getTop(density).toFloat()
    val wash = washTone.tint ?: washTone.wash(centraidDark())
    CompositionLocalProvider(
        LocalMessageAnchor provides messageAnchor,
        LocalPhotoScrollAway provides photoAway,
        LocalPhotoScrollDate provides photoDate,
        LocalHeaderGround provides when {
            !photoLibrary -> HeaderGround.Page
            PhotoLibraryChrome.overPhotos -> HeaderGround.Photos
            else -> HeaderGround.LibraryPage
        },
        LocalLockupTurn provides { pull.degrees },
        LocalWidgetWall provides wall,
    ) {
    Column(
        modifier
            .fillMaxSize()
            .then(if (capturing) Modifier.onSizeChanged { captureHeightPx = it.height } else Modifier)
            .then(if (LocalWindowGround.current == roomGround()) Modifier else Modifier.background(roomGround()))
            .then(
                if (roundHero) {
                    Modifier.drawBehind {
                        val reach = 420.dp.toPx()
                        val gone = if (listState.firstVisibleItemIndex > 0) reach else listState.firstVisibleItemScrollOffset.toFloat()
                        val alpha = (1f - gone / reach).coerceIn(0f, 1f)
                        if (alpha > 0f) {
                            drawRect(
                                Brush.verticalGradient(listOf(wash.copy(alpha = wash.alpha * alpha), Color.Transparent), startY = -statusTop, endY = reach),
                                topLeft = androidx.compose.ui.geometry.Offset(0f, -statusTop),
                                size = androidx.compose.ui.geometry.Size(size.width, reach + statusTop),
                            )
                        }
                    }
                } else {
                    Modifier
                },
            )
            .widgetWall(wall, centraidDark(), statusTop)
            .testTag("room-${room.key.ifEmpty { room.kind.name.lowercase() }}"),
    ) {
        val viewerOwnsChrome = room.ready?.blocks?.firstOrNull()?.photo_grid?.viewer?.owns_chrome == true
        val headerSave = if (isEditor) explicitSaveOf(readyBlocks) else null
        val headerContent: @Composable () -> Unit = {
            room.header_?.takeIf { !viewerOwnsChrome }?.let { header ->
                if (headerSave != null) {
                    RoomSheetHeader(header.title, headerSave, header.back?.selector_id.orEmpty(), onTap)
                } else {
                    val writing = readyBlocks.firstNotNullOfOrNull { it.note_editor }?.takeIf { !it.read_only }
                    val save = writing?.autosave
                    val shown = writing?.let { header.copy(subtitle = save?.takeIf { it.reload_label.isEmpty() }?.label.orEmpty()) }
                        ?: header
                    RoomHeaderSlot(
                        kind = room.kind,
                        header = shown,
                        onTap = onTap,
                        search = room.search?.takeIf { !it.open_ && room.band == null && room.selection?.on != true },
                        compactTitle = compactCapture,
                        capturing = capturing,
                        writing = writing != null,
                        history = noteHistory.value,
                        notSaved = save?.notSaved() == true,
                        heroLed = readyBlocks.firstOrNull()?.hero?.let { it.leading || !it.carded } == true,
                        appMark = room.hue_key.takeIf { room.kind == RoomKind.ROOM_KIND_APP_PLACE && room.selection?.on != true }.orEmpty(),
                    )
                }
                header.filter?.chip?.let { chip -> RoomFilterChipBar(chip, onTap) }
            }
        }
        if (!photoLibrary && !introPage) headerContent()

        Box(
            Modifier
                .weight(1f)
                .fillMaxWidth()
                .nestedScroll(pull)
                .then(if (messageAnchor == null) Modifier else Modifier.onGloballyPositioned(messageAnchor::placePage))
                .then(if (fullWidthCanvas) Modifier else Modifier.readableColumn()),
        ) {
            val scrollContent: @Composable () -> Unit = {
                when {
                    room.ready == null -> RoomPlaceholder(room, onTap)
                    photoLibrary && readyBlocks.size == 1 && search == null -> {
                        Box(Modifier.fillMaxSize().testTag("room-scroll-content")) {
                            RoomBlockView(
                                readyBlocks.single(), onTap, onChange, Modifier.fillMaxSize(),
                                onCanvas = onCanvas,
                                bringIntoViewBottomInset = with(density) { footerHeightPx.toDp() },
                            )
                        }
                    }
                    viewerOwnsChrome -> CompositionLocalProvider(
                        LocalPageToolbarHeight provides toolbarHeight,
                        LocalBandHazeState provides null,
                    ) {
                        Box(Modifier.fillMaxSize().testTag("room-scroll-content")) {
                            RoomBlockView(readyBlocks.single(), onTap, onChange, Modifier.fillMaxSize(), onCanvas = onCanvas)
                        }
                    }
                    worksOnPhoto -> CompositionLocalProvider(LocalBandHazeState provides null) {
                        PhotoEditPage(readyBlocks, foot = with(density) { footerHeightPx.toDp() }) { block, shape ->
                            RoomBlockView(block, onTap = onTap, onChange = onChange, modifier = shape, onCanvas = onCanvas)
                        }
                    }
                    else -> {
                        LazyColumn(
                            state = listState,
                            contentPadding = PaddingValues(
                                top = if (photoLibrary) 0.dp else 6.dp,
                                bottom = when {
                                    photoLibrary || introPage || canvasFoot > 0.dp -> 0.dp
                                    capturing -> with(density) { (footerHeightPx + messageHeightPx).toDp() } + CAPTURE_CLEARANCE
                                    hasBar -> with(density) { footerHeightPx.toDp() } + FOOT_REST
                                    else -> with(density) { footerHeightPx.toDp() } + PAGE_REST
                                },
                            ),
                            modifier = Modifier
                                .fillMaxSize()
                                .testTag("room-scroll-content")
                                .then(LocalBandHazeState.current?.let { Modifier.hazeSource(it) } ?: Modifier),
                        ) {
                            itemsIndexed(
                                recents,
                                key = { idx, row -> row.selector_id.ifEmpty { "search-recent-$idx" } },
                            ) { _, row ->
                                Box(Modifier.padding(bottom = 8.dp)) { RoomRowBlock(row, onTap, hairline = false) }
                            }
                            itemsIndexed(
                                containers,
                                key = { idx, row -> row.selector_id.ifEmpty { "search-container-$idx" } },
                            ) { _, row ->
                                Box(Modifier.padding(horizontal = KitGeometry.GUTTER).padding(bottom = 8.dp).kitCard()) {
                                    RoomRowBlock(row, onTap, hairline = false)
                                }
                            }
                            itemsIndexed(
                                readyBlocks,
                                key = { idx, _ -> anchors[recents.size + containers.size + idx].ifEmpty { idx } },
                                contentType = { idx, block ->
                                    when {
                                        items[idx].cards.isNotEmpty() -> "doc-cards"
                                        block.row != null -> "row"
                                        block.section != null -> "section"
                                        block.prose != null -> "prose"
                                        else -> null
                                    }
                                },
                            ) { index, block ->
                                val prose = block.prose
                                val row = block.row
                                val after = readyBlocks.getOrNull(index + 1)?.facts
                                val item = items[index]
                                if (item.group != null) {
                                    RoomSectionItem(item, docColumns, onTap, onChange)
                                } else if (block.section?.pinned == true || (block.facts != null && readyBlocks.getOrNull(index - 1)?.hero?.carded == true)) {
                                    // Drawn at the foot, or inside the card of the head above it.
                                } else if (block.hero?.carded == true) {
                                    Column(Modifier.padding(horizontal = KitGeometry.GUTTER).padding(bottom = 8.dp).kitCard()) {
                                        CompositionLocalProvider(LocalBlockInCard provides true) {
                                            RoomHeroBlock(block.hero!!, onTap, onChange = onChange)
                                            after?.let { RoomFactsBlock(it, onTap, onChange = onChange) }
                                        }
                                    }
                                } else if (row != null && block.looseRow == null) {
                                    RoomRowBlock(row, onTap, hairline = false)
                                } else if (row != null) {
                                    val first = readyBlocks.getOrNull(index - 1)?.looseRow == null
                                    val last = readyBlocks.getOrNull(index + 1)?.looseRow == null
                                    GroupedRow(
                                        first = first,
                                        last = last,
                                        modifier = Modifier
                                            .padding(horizontal = KitGeometry.GUTTER)
                                            .padding(bottom = if (last) 8.dp else GROUP_GAP),
                                    ) {
                                        RoomRowBlock(row, onTap, hairline = false)
                                    }
                                } else if (prose != null && hasWidgets) {
                                    RoomProseBlock(prose, onTap, modifier = Modifier.padding(bottom = 8.dp), card = true)
                                } else if (fillsPage(block)) {
                                    CompositionLocalProvider(
                                        LocalCanvasFills provides true,
                                        LocalCanvasFoot provides canvasFoot,
                                        LocalPageToolbarHeight provides toolbarHeight,
                                        LocalNoteHistory provides noteHistory,
                                        LocalBandHazeState provides null,
                                    ) {
                                        RoomBlockView(block, onTap = onTap, onChange = onChange, modifier = Modifier.fillParentMaxHeight(), onCanvas = onCanvas)
                                    }
                                } else {
                                    RoomBlockView(
                                        block,
                                        onTap = onTap,
                                        onChange = onChange,
                                        modifier = if (introPage || (photoLibrary && index == 0)) {
                                            Modifier.fillParentMaxHeight()
                                        } else {
                                            Modifier.padding(bottom = 8.dp)
                                        },
                                        onCanvas = onCanvas,
                                        bringIntoViewBottomInset = with(density) { footerHeightPx.toDp() },
                                    )
                                }
                            }
                            if (ask != null) {
                                // A key that follows the results: a stable one would hold the list at this last row as they arrive.
                                item(key = "search-ask-${readyBlocks.size}-${ask.selector_id}") {
                                    Box(Modifier.padding(horizontal = KitGeometry.GUTTER).kitCard()) {
                                        RoomRowBlock(ask, onTap, hairline = false)
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if (photoLibrary) {
                val scrim by animateFloatAsState(
                    if (PhotoLibraryChrome.underHeader) 1f else 0f,
                    if (rememberReducedMotion()) snap() else tween(150),
                    label = "photo-header-ground",
                )
                PhotoLibraryStage(content = scrollContent) {
                    Box(
                        Modifier
                            .fillMaxWidth()
                            .photoHeaderShade(roomGround().takeIf { PhotoLibraryChrome.dated }) { scrim },
                    ) {
                        Column(Modifier.statusBarsPadding()) {
                            headerContent()
                            libraryLine?.let { line ->
                                var height by remember { mutableStateOf(0.dp) }
                                if (photoAway.value) {
                                    Spacer(Modifier.height(height))
                                } else {
                                    RoomBannerBlock(line, Modifier.onSizeChanged { height = with(density) { it.height.toDp() } }, onTap)
                                }
                            }
                        }
                    }
                }
            } else {
                scrollContent()
            }
            val lead = recents.size + containers.size
            val letters = remember(readyBlocks, lead) {
                readyBlocks.mapIndexedNotNull { index, block ->
                    block.section?.takeIf { it.rail }?.let { it.heading to lead + index }
                }
            }
            if (letters.size > 1 && !rememberLargestText()) {
                RoomIndexRail(letters, listState, Modifier.align(Alignment.CenterEnd))
            }
            if (!photoLibrary && wall == null && listState.canScrollBackward) {
                // WHAT SCROLLS UNDER THE HEADER FADES INTO IT (#1284), never a hard cut at its edge.
                val ground = roomGround()
                Box(
                    Modifier
                        .align(Alignment.TopCenter)
                        .fillMaxWidth()
                        .height(HEADER_FADE)
                        .background(androidx.compose.ui.graphics.Brush.verticalGradient(listOf(ground, ground.copy(alpha = 0f))))
                        .testTag("room-header-fade"),
                )
            }
            val zoom = readyBlocks.firstOrNull()?.photo_grid
                ?.takeIf { photoLibrary && showBand && it.zoom != RoomPhotoZoom.ROOM_PHOTO_ZOOM_UNSPECIFIED }?.zoom
            if (zoom != null) {
                Box(
                    Modifier
                        .align(Alignment.BottomCenter)
                        .fillMaxWidth()
                        .readableColumn()
                        .padding(bottom = with(density) { footerHeightPx.toDp() })
                        .graphicsLayer {
                            translationY = if (photoAway.value) 0f else size.height + footerHeightPx
                        }
                        .bandStrip(),
                ) {
                    PhotoZoomBar(zoom) { chosen ->
                        if (chosen != zoom) {
                            onCanvas(
                                RoomCanvasEvent(
                                    selector_id = "photo-grid-zoom",
                                    photo_zoom = RoomPhotoZoomed(zoom = chosen),
                                ),
                            )
                        }
                    }
                }
            }
            val overToolbar = if (toolbarHeight.intValue > 0) PAGE_REST else 0.dp
            Box(
                Modifier
                    .align(Alignment.BottomCenter)
                    .then(if (messageAnchor == null) Modifier else Modifier.offset { messageAnchor.offset(footerHeightPx, messageHeightPx) })
                    .padding(bottom = with(density) { (footerHeightPx + toolbarHeight.intValue).toDp() } + overToolbar)
                    .onSizeChanged { messageHeightPx = it.height },
            ) { RoomMessage(room, onTap) }
            Column(
                Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .readableColumn()
                    .bandStrip()
                    .then(if (solidFoot) Modifier.background(roomGround()) else Modifier)
                    .onSizeChanged { footerHeightPx = it.height }
                    .navigationFootPadding()
                    .testTag("room-glass-footer"),
            ) {
                readyBlocks.filter { it.section?.pinned == true }.forEach { pinned ->
                    if (pinned.section?.ruled == true) {
                        Column(Modifier.fillMaxWidth()) {
                            RoomHairline()
                            RoomBlockView(pinned, onTap = onTap, onChange = onChange, onCanvas = onCanvas)
                        }
                    } else {
                        RoomBlockView(pinned, onTap = onTap, onChange = onChange, onCanvas = onCanvas)
                    }
                }
                room.timer?.let { RoomTimerCard(it, onTap) }
                // The keyboard leaves room only for the bar that goes with typing.
                val typing = WindowInsets.ime.getBottom(density) > 0
                room.float_bar?.let { RoomFloatBarSlot(it, onTap, onChange) }
                when {
                    room.selection?.on == true -> RoomSelectionSlot(room.selection!!, onTap)
                    room.search?.open_ == true -> RoomSearchSlot(
                        room.search!!,
                        onTap,
                        onChange,
                    )
                    room.foot != null -> RoomFoot(room, onTap)
                    room.action_bar?.labelled == true -> if (!typing) RoomToolBarSlot(room.action_bar!!, onTap)
                    room.action_bar != null -> RoomActionBarSlot(room.action_bar!!, onTap)
                    showBand -> RoomBandSlot(
                        remember(room.band) { room.band!! },
                        onTap,
                        locked = readyBlocks.any { it.wall != null },
                    )
                }
            }
        }
    }
    }
}

@Composable
private fun RoomStageLayout(
    room: Room,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
    modifier: Modifier,
    onDismissed: () -> Unit,
) {
    val closeSelector = room.header_?.back?.selector_id.orEmpty()
    val close by rememberUpdatedState<() -> Unit> {
        if (closeSelector.isEmpty()) onDismissed() else onTap(closeSelector)
    }
    BackHandler(enabled = appRoomBackSelector(room) == null, onBack = close)
    Box(
        modifier
            .fillMaxSize()
            .background(centraidColor("stage"))
            .navigationFootPadding()
            .pointerInput(closeSelector) {
                var drag = 0f
                detectVerticalDragGestures(
                    onDragEnd = {
                        if (drag > 120f) close()
                        drag = 0f
                    },
                    onDragCancel = { drag = 0f },
                    onVerticalDrag = { _, delta -> drag += delta },
                )
            }
            .testTag("room-stage"),
    ) {
        Column(
            Modifier.fillMaxSize(),
            verticalArrangement = Arrangement.Center,
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            if (room.ready == null) StageScheme(true) { RoomPlaceholder(room, onTap) }
            room.ready?.blocks?.forEach { block ->
                RoomBlockView(
                    block,
                    onTap = onTap,
                    onChange = onChange,
                    onCanvas = onCanvas,
                    modifier = if (block.photo_grid?.viewer != null) Modifier.weight(1f) else Modifier,
                )
            }
        }
        // The photo viewer has its own bar; a second close key would sit on its menu.
        val viewer = room.ready?.blocks?.firstNotNullOfOrNull { it.photo_grid?.viewer }
        if (viewer?.title.isNullOrEmpty()) {
            StageKey(
                iconKey = "X",
                label = KitWords.DISMISS,
                onClick = close,
                modifier = Modifier
                    .align(if (viewer?.slideshow == true) Alignment.TopStart else Alignment.TopEnd)
                    .statusBarsPadding()
                    .padding(12.dp)
                    .testTag(closeSelector.ifEmpty { "stage-dismiss" }),
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun RoomSheetModal(
    room: Room,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
    modifier: Modifier,
    onDismissed: () -> Unit = {},
) {
    val dismissSelector = room.header_?.back?.selector_id.orEmpty()
    ModalBottomSheet(
        onDismissRequest = { if (dismissSelector.isNotEmpty()) onTap(dismissSelector) else onDismissed() },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = Surface.sheet,
        contentColor = Surface.ink,
        scrimColor = sheetScrim,
        contentWindowInsets = { WindowInsets.safeDrawing.only(WindowInsetsSides.Top).union(WindowInsets.ime) },
        properties = ModalBottomSheetProperties(
            securePolicy = sheetPolicy(room.secure),
            shouldDismissOnBackPress = false,
        ),
    ) {
        BackHandler { appRoomBackSelector(room)?.let(onTap) ?: onDismissed() }
        RoomSheetBody(room, onTap, onChange, onCanvas, modifier)
    }
}

@Composable
internal fun RoomFoot(room: Room, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    val foot = room.foot ?: return
    Column(modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER, vertical = 12.dp)) {
        if (room.foot_caption.isNotEmpty()) {
            KitText(
                room.foot_caption,
                if (room.foot_intro) KitType.Key else KitType.Meta,
                if (room.foot_intro) Surface.ink else Surface.meta,
                Modifier.fillMaxWidth().padding(bottom = 8.dp).testTag("room-foot-caption"),
            )
        }
        if (room.foot_intro && room.foot_note.isNotEmpty()) {
            KitText(
                room.foot_note,
                KitType.Row,
                Surface.meta,
                Modifier.fillMaxWidth().padding(bottom = 12.dp).testTag("room-foot-note"),
            )
        }
        InkButton(
            label = foot.label,
            enabled = foot.enabled,
            testTag = foot.selector_id,
            iconKey = foot.icon,
            onPress = { onTap(foot.selector_id) },
        )
        if (!room.foot_intro && room.foot_note.isNotEmpty()) {
            KitText(
                room.foot_note,
                KitType.Meta,
                Surface.meta,
                Modifier.fillMaxWidth().padding(top = 8.dp).testTag("room-foot-note"),
            )
        }
    }
}

@Composable
internal fun RoomSheetBody(
    room: Room,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit = {},
    modifier: Modifier = Modifier,
) {
    Column(
        modifier
            .fillMaxWidth()
            .background(Surface.sheet)
            .semantics { testTagsAsResourceId = true }
            .testTag("room-sheet"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        // A confirm block or a leading hero draws its own title.
        val blocks = room.ready?.blocks.orEmpty()
        val sheetSave = explicitSaveOf(room.ready?.blocks.orEmpty())
        val selfTitled = blocks.any { it.confirm?.title?.isNotEmpty() == true } ||
            (blocks.firstOrNull()?.hero != null && sheetSave == null)
        val title = if (selfTitled) "" else room.header_?.title.orEmpty()
        val dismissSelector = room.header_?.back?.selector_id.orEmpty()
        val verb = room.header_?.keys?.firstOrNull { it.role == RoomKeyRole.ROOM_KEY_ROLE_VERB }
        val close = room.header_?.back?.let {
            RoomExplicitSave(
                cancel_selector_id = it.selector_id,
                cancel_label = it.label,
                save_label = verb?.label.orEmpty(),
                save_selector_id = verb?.selector_id.orEmpty(),
                save_enabled = verb?.enabled == true,
            )
        }
        val headerSave = sheetSave ?: close
        if (headerSave != null) {
            RoomSheetHeader(title, headerSave, dismissSelector, onTap, room.header_?.mark)
        } else if (title.isNotEmpty()) {
            KitText(
                title,
                KitType.Section,
                Surface.ink,
                Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp).semantics { heading() },
            )
        }
        val filled = blocks.any { it.photo_grid?.in_page == false || fillsPage(it) }
        val short = blocks.size in 1..3 && blocks.all { it.prose != null || it.row != null || it.facts != null || it.empty != null || it.confirm != null }
        val rowsRest = !short && room.foot == null && roomMessage(room) == null
        Column(
            Modifier
                .weight(1f, fill = false)
                .then(if (filled) Modifier else Modifier.verticalScroll(rememberScrollState()))
                .then(if (rowsRest) Modifier.sheetRest() else Modifier),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (room.ready == null) RoomPlaceholder(room, onTap)
            val options = blocks.singleOrNull()?.section?.blocks ?: blocks
            val choiceSheet = options.all { it.row != null && !it.row!!.picking } &&
                options.count { it.row?.selected == true } == 1
            CompositionLocalProvider(
                LocalChoiceSheet provides choiceSheet,
                LocalSaveInHeader provides (sheetSave != null),
                LocalPhotoHeaderInset provides 0.dp,
            ) {
                blocks.forEachIndexed { index, block ->
                    val after = blocks.getOrNull(index + 1)?.facts
                    if (block.facts != null && blocks.getOrNull(index - 1)?.hero?.carded == true) {
                        return@forEachIndexed
                    }
                    if (block.hero?.carded == true) {
                        Column(Modifier.padding(horizontal = KitGeometry.GUTTER).kitCard()) {
                            CompositionLocalProvider(LocalBlockInCard provides true) {
                                RoomHeroBlock(block.hero!!, onTap, onChange = onChange)
                                after?.let { RoomFactsBlock(it, onTap, onChange = onChange) }
                            }
                        }
                    } else if (block.looseRow != null) {
                        if (blocks.getOrNull(index - 1)?.looseRow != null) return@forEachIndexed
                        val run = blocks.drop(index).map { it.looseRow }.takeWhile { it != null }.filterNotNull()
                        Column(
                            Modifier.padding(horizontal = KitGeometry.GUTTER),
                            verticalArrangement = Arrangement.spacedBy(GROUP_GAP),
                        ) {
                            run.forEachIndexed { at, row ->
                                GroupedRow(first = at == 0, last = at == run.lastIndex) { RoomRowBlock(row, onTap, hairline = false) }
                            }
                        }
                    } else {
                        RoomBlockView(block, onTap = onTap, onChange = onChange, onCanvas = onCanvas)
                    }
                }
            }
        }
        RoomMessage(room, onTap)
        RoomFoot(room, onTap)
        if (!rowsRest) Spacer(Modifier.navigationBarsPadding().padding(bottom = 8.dp))
    }
}

@Composable
private fun Modifier.sheetRest(): Modifier = navigationBarsPadding().padding(bottom = 16.dp)

/** A row outside any section: with its neighbours it reads as one grouped card, on a page and in a sheet. */
private val RoomBlock.looseRow: RoomRow?
    get() = row?.takeIf { it.box_hue.isEmpty() }

private val FOOT_REST = 40.dp
private val CAPTURE_CLEARANCE = 32.dp

private val PAGE_REST = 24.dp

/** Even behind the words, and fading only below them: dark over edge-to-edge photos, [page] over dated ones. */
internal fun Modifier.photoHeaderShade(page: Color? = null, strength: () -> Float): Modifier = drawBehind {
    val shade = page?.copy(alpha = strength()) ?: Color.Black.copy(alpha = PHOTO_HEADER_SHADE * strength())
    val words = size.height - PHOTO_HEADER_FADE.toPx()
    val fade = if (page == null) PHOTO_HEADER_FADE else HEADER_FADE
    drawRect(shade, size = Size(size.width, words))
    drawRect(
        Brush.verticalGradient(listOf(shade, shade.copy(alpha = 0f)), startY = words, endY = words + fade.toPx()),
        topLeft = Offset(0f, words),
        size = Size(size.width, fade.toPx()),
    )
}.padding(bottom = PHOTO_HEADER_FADE)

private const val PHOTO_HEADER_SHADE = 0.7f

private val PHOTO_KEY_EDGE = Color.White.copy(alpha = 0.5f)

private val HEADER_FADE = 24.dp

internal val PHOTO_HEADER_FADE = 80.dp

internal enum class HeaderGround { Page, LibraryPage, Photos }

internal val LocalHeaderGround = androidx.compose.runtime.compositionLocalOf { HeaderGround.Page }

// Only this line tracks the scrolling month. Updating it must not rebuild the header and its keys.
@Composable
private fun HeaderLine(line: String, followsGrid: Boolean, content: @Composable (String) -> Unit) {
    val date = if (followsGrid && LocalPhotoScrollAway.current?.value == true) LocalPhotoScrollDate.current?.value else null
    val text = date?.takeIf { it.isNotEmpty() } ?: line
    if (text.isNotEmpty()) content(text)
}

@Composable
internal fun RoomHeaderSlot(
    kind: RoomKind,
    header: RoomHeader,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    search: RoomSearch? = null,
    heroLed: Boolean = false,
    appMark: String = "",
    compactTitle: Boolean = false,
    capturing: Boolean = false,
    writing: Boolean = false,
    history: NoteHistory? = null,
    notSaved: Boolean = false,
) {
    val inline = kind == RoomKind.ROOM_KIND_PUSHED_PAGE ||
        kind == RoomKind.ROOM_KIND_EDITOR ||
        (kind == RoomKind.ROOM_KIND_SYSTEM_PLACE && header.back != null)
    val editor = kind == RoomKind.ROOM_KIND_EDITOR
    val closes = editor && !writing
    val small = header.small && kind == RoomKind.ROOM_KIND_PUSHED_PAGE
    // A pushed page's title shares the back key's row (behaviour.md); a hero leads with the title itself.
    val titleBeside = !compactTitle && inline && !editor && header.back != null &&
        header.lockup == null && header.lead == null
    val overPhotos = LocalHeaderGround.current == HeaderGround.Photos
    val inLibrary = LocalHeaderGround.current != HeaderGround.Page
    val titleRung = when {
        editor -> KitType.SheetTitle
        compactTitle || small -> KitType.Section
        inline || kind == RoomKind.ROOM_KIND_APP_PLACE || kind == RoomKind.ROOM_KIND_HOME -> KitType.AppTitle
        else -> KitType.Title
    }
    val pageLine = titleRung == KitType.AppTitle && !inLibrary
    var titleWraps by remember(header.title) { mutableStateOf(false) }
    var lineWraps by remember(header.subtitle, header.crumbs_caption) { mutableStateOf(false) }
    val titleLines = if (rememberLargestText()) Int.MAX_VALUE else if (inLibrary) 1 else TITLE_MAX_LINES
    // AT THE LARGEST TEXT a worded key stands under the title's lines, so the title keeps its width.
    val largest = rememberLargestText()
    val standsBelow: (RoomKey) -> Boolean = {
        largest && kind == RoomKind.ROOM_KIND_APP_PLACE &&
            (it.role == RoomKeyRole.ROOM_KEY_ROLE_WORD || it.role == RoomKeyRole.ROOM_KEY_ROLE_VERB)
    }
    Row(
        modifier
            .fillMaxWidth()
            .readableColumn()
            .padding(
                start = if (inline && header.back != null && !closes) 4.dp else KitGeometry.GUTTER,
                end = KitGeometry.GUTTER,
            )
            .heightIn(min = KitGeometry.HEADER_ROW_MIN)
            .testTag("room-header"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        header.back?.let { back ->
            if (closes) {
                IconKey(
                    iconKey = "X",
                    label = KitWords.backTo(back.label),
                    testTag = back.selector_id.ifEmpty { "room-back" },
                    onPress = { onTap(back.selector_id) },
                )
            } else {
                TitleBackKey(
                    KitWords.backTo(back.label),
                    back.selector_id.ifEmpty { "room-back" },
                    titleBeside && (titleWraps || lineWraps),
                    titleRung,
                ) { onTap(back.selector_id) }
            }
        }
        val lockup = header.lockup
        if (lockup != null) {
            RoomLockupView(header.title, lockup, onTap, Modifier.weight(1f))
        } else if (titleBeside && heroLed) {
            Spacer(Modifier.weight(1f))
        } else {
            if (appMark in APP_MARKS) {
                AppMark(
                    appMark,
                    size = 28.dp,
                    filled = true,
                    radius = CentraidGeometry.APP_HEADER_TILE_RADIUS.dp,
                    modifier = Modifier.padding(end = 8.dp),
                )
            }
            Column(
                Modifier.weight(1f).padding(vertical = if (titleBeside) TITLE_TOP_PAD else 0.dp),
                horizontalAlignment = if (editor) Alignment.CenterHorizontally else Alignment.Start,
            ) {
            if (header.title.isNotEmpty()) {
                KitText(
                    header.title,
                    titleRung,
                    if (overPhotos) Color.White else Surface.ink,
                    Modifier.semantics { heading() },
                    maxLines = titleLines,
                    onTextLayout = { titleWraps = it.lineCount > 1 },
                    autoSize = OneLineIfClose(titleRung.size.sp),
                )
            }
            if (header.crumbs.isNotEmpty()) RoomCrumbs(header.crumbs, onTap)
            val lead = header.lead
            val withStatus = lead != null && header.subtitle.isNotEmpty()
            val line = when {
                lead != null && !withStatus -> lead.label
                header.crumbs.isEmpty() -> header.subtitle
                else -> header.crumbs_caption
            }
            HeaderLine(line, inLibrary && header.crumbs.isEmpty()) { subtitle ->
                val tint = if (overPhotos) Color.White else if (notSaved) StateColor.Red.text else if (pageLine) Surface.body else Surface.meta
                Row(
                    Modifier.then(
                        if (lead == null) {
                            Modifier
                        } else {
                            Modifier
                                .clickable(enabled = lead.enabled, role = Role.Button) { onTap(lead.selector_id) }
                                .semantics(mergeDescendants = true) {
                                    if (!withStatus) contentDescription = lead.a11y_label.ifEmpty { lead.label }
                                }
                                .testTag(lead.selector_id.ifEmpty { "header-lead" })
                        },
                    ),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    KitText(
                        subtitle,
                        if (pageLine) KitType.Subtitle else KitType.Meta,
                        tint,
                        if (withStatus) Modifier.weight(1f, fill = false) else Modifier,
                        maxLines = if (rememberLargestText() || withStatus) Int.MAX_VALUE else if (inLibrary) 1 else 2,
                        onTextLayout = { lineWraps = it.lineCount > 1 },
                    )
                    if (lead != null) {
                        if (withStatus) KitText(lead.label, KitType.Meta, tint, Modifier.padding(start = 6.dp))
                        CentraidIcon(lead.icon.ifEmpty { "ChevronDown" }, tint = tint, size = 14.dp)
                    }
                    if (header.subtitle_clear_selector_id.isNotEmpty()) {
                        IconKey(
                            iconKey = "X",
                            label = KitWords.DISMISS,
                            testTag = header.subtitle_clear_selector_id,
                            bordered = false,
                            onPress = { onTap(header.subtitle_clear_selector_id) },
                        )
                    }
                }
            }
            header.keys.filter(standsBelow).forEach { RoomKeyButton(it, onTap = onTap) }
        }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
            search?.let {
                HeaderKey("Search", it.placeholder, it.selector_id) { onTap(it.selector_id) }
            }
            header.filter?.let { filter ->
                RoomFilterSlot(filter, onTap)
            }
            history?.let { NoteHistoryKeys(it) }
            header.keys.filterNot(standsBelow).forEach { key ->
                RoomKeyButton(key, capturing = capturing, onTap = onTap)
            }
        }
    }
}


private val APP_MARKS = setOf("calendar", "docs", "health", "money", "notes", "people", "photos", "reminders", "locker")

@Composable
private fun RoomFilterChipBar(chip: RoomChip, onTap: (String) -> Unit) {
    val ink = appAccent("")
    val press = rememberInsetPress()
    Row(Modifier.fillMaxWidth().readableColumn().padding(horizontal = KitGeometry.GUTTER)) {
        Box(
            Modifier
                .then(press.button { onTap(chip.remove_selector_id) })
                .heightIn(min = 48.dp)
                .testTag(chip.remove_selector_id),
            contentAlignment = Alignment.Center,
        ) {
            Row(
                press.face(filled = true)
                    .background(ink.fill)
                    .heightIn(min = 36.dp)
                    .padding(horizontal = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                KitText(chip.label, KitType.Meta, ink.onFill)
                CentraidIcon("X", tint = ink.onFill, size = 12.dp)
            }
        }
    }
}

@Composable
private fun RoomActionBarSlot(bar: RoomActionBar, onTap: (String) -> Unit) {
    Column(Modifier.fillMaxWidth()) {
        RoomHairline()
        Row(
            Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER, vertical = 4.dp).testTag("room-action-bar"),
            horizontalArrangement = Arrangement.SpaceAround,
        ) {
            bar.keys.forEach { key ->
                IconKey(
                    iconKey = key.icon,
                    label = key.label,
                    testTag = key.selector_id,
                    bordered = false,
                    tint = when {
                        key.destructive -> StateColor.Red.text
                        key.on -> appAccent("").fill
                        else -> Surface.ink
                    },
                    solid = key.on,
                    onPress = { onTap(key.selector_id) },
                )
            }
        }
    }
}

@Composable
internal fun RoomKeyButton(key: RoomKey, capturing: Boolean = false, onTap: (String) -> Unit) {
    var menuOpen by remember { mutableStateOf(false) }
    val ink = appAccent("")
    val ground = LocalHeaderGround.current
    val inLibrary = ground != HeaderGround.Page
    val add = key.role == RoomKeyRole.ROOM_KEY_ROLE_ADD
    val touch = when {
        !key.enabled -> Modifier
        capturing && add -> Modifier.editorTouch(saving = true)
        add || key.role == RoomKeyRole.ROOM_KEY_ROLE_WORD -> Modifier.editorTouch(saving = false)
        else -> Modifier
    }
    Box(touch) {
        if (key.role == RoomKeyRole.ROOM_KEY_ROLE_WORD || (inLibrary && key.role != RoomKeyRole.ROOM_KEY_ROLE_ADD)) {
            Box(
                Modifier
                    .heightIn(min = KitGeometry.ROW_MIN)
                    .widthIn(min = KitGeometry.ROW_MIN)
                    .bandGround(CircleShape)
                    .clip(CircleShape)
                    .clickable(enabled = key.enabled) { if (key.menu != null) menuOpen = true else onTap(key.selector_id) }
                    .padding(horizontal = 12.dp)
                    .testTag(key.selector_id.ifEmpty { "header-key" })
                    .clearAndSetSemantics {
                        contentDescription = key.label.ifEmpty { KitWords.BAND_MORE }
                        role = Role.Button
                    },
                contentAlignment = Alignment.Center,
            ) {
                if (key.role == RoomKeyRole.ROOM_KEY_ROLE_VERB || key.role == RoomKeyRole.ROOM_KEY_ROLE_WORD) {
                    KitText(key.label, KitType.Row, Surface.ink)
                } else {
                    CentraidIcon(key.icon.ifEmpty { "MoreHoriz" }, tint = Surface.ink, size = 18.dp)
                }
            }
        } else when (key.role) {
            RoomKeyRole.ROOM_KEY_ROLE_ADD -> HeaderAddKey(
                iconKey = key.icon,
                label = key.label,
                testTag = key.selector_id.ifEmpty { "header-add" },
                modifier = if (ground == HeaderGround.Photos) Modifier.border(1.dp, PHOTO_KEY_EDGE, CircleShape) else Modifier,
                enabled = key.enabled,
            ) { if (key.menu != null) menuOpen = true else onTap(key.selector_id) }
            RoomKeyRole.ROOM_KEY_ROLE_VERB -> KitPillButton(
                label = key.label,
                enabled = key.enabled,
                testTag = key.selector_id.ifEmpty { "header-verb" },
                onPress = { onTap(key.selector_id) },
            )
            else -> HeaderKey(
                iconKey = key.icon.ifEmpty { "MoreHoriz" },
                label = key.label.ifEmpty { KitWords.BAND_MORE },
                testTag = key.selector_id.ifEmpty { "header-key" },
                enabled = key.enabled,
                onPress = {
                    if (key.menu != null) menuOpen = true else onTap(key.selector_id)
                },
            )
        }
        key.menu?.let { menu ->
            RoomDropdownMenu(
                menu = menu,
                expanded = menuOpen,
                onDismiss = { menuOpen = false },
                onTap = { id ->
                    menuOpen = false
                    onTap(id)
                },
            )
        }
    }
}

@Composable
internal fun RoomFilterSlot(
    filter: RoomFilterMenu,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    var open by remember { mutableStateOf(false) }
    var sheetOpen by remember { mutableStateOf(false) }
    val opensSheetItself = filter.filters != null && filter.menu?.sections.isNullOrEmpty()
    LaunchedEffect(Unit) {
        AppSession.devShell.collect { name ->
            if (name == "shell:filter") {
                AppSession.devShell.value = null
                if (opensSheetItself) sheetOpen = true else open = true
            }
        }
    }
    Box(modifier) {
        HeaderKey(
            iconKey = "Sliders",
            label = filter.accessibility_label,
            testTag = filter.menu?.selector_id?.ifEmpty { "room-filter" } ?: "room-filter",
            active = filter.filtering,
            state = if (filter.filtering) filter.chip?.label.orEmpty() else "",
        ) { if (opensSheetItself) sheetOpen = true else open = true }
        filter.menu?.let { menu ->
            RoomDropdownMenu(
                menu = menu,
                expanded = open,
                onDismiss = { open = false },
                onTap = { id ->
                    open = false
                    val item = menu.sections.flatMap { it.items }.firstOrNull { it.selector_id == id }
                    if (item?.opens_filters == true) sheetOpen = true else onTap(id)
                },
            )
        }
        val filters = filter.filters
        if (sheetOpen && filters != null) {
            SheetRoom(title = "", onDismiss = { sheetOpen = false }, expanded = true, scrolls = false) {
                RoomSheetHeader(
                    title = filters.title,
                    save = RoomExplicitSave(
                        save_label = filter.show_label,
                        save_selector_id = "filter-show",
                        save_enabled = true,
                    ),
                    cancelFallback = "filter-close",
                    onTap = { sheetOpen = false },
                )
                Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState())) {
                    RoomMenuBlock(filters.copy(title = ""), onTap = { id ->
                        if (id == filter.clear_selector_id) sheetOpen = false
                        onTap(id)
                    })
                }
            }
        }
    }
}

/** Scrolled away from the newest photo: the zoom switch takes the tabs' place between Home and Search. */
@Composable
internal fun RoomBandSlot(
    band: RoomBand,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    locked: Boolean = false,
) {
    if (band.home_selector_id.isEmpty() && band.more == null && band.more_selector_id.isEmpty()) {
        org.centraid.android.kit.HomeBand(
            tabs = band.tabs.map { tab ->
                centraid.core.v1.ShellBandTab(
                    tab = tab.selector_id,
                    label = tab.label,
                    spoken = tab.label,
                    icon_key = tab.icon,
                    selected = tab.selected,
                )
            },
            onSelect = { selectorId -> onTap(selectorId) },
            modifier = modifier,
            searchKey = band.search_selector_id.takeIf { it.isNotEmpty() }?.let { id ->
                BandSearchKey(KitWords.SEARCH) { onTap(id) }
            },
        )
        return
    }
    var moreOpen by remember { mutableStateOf(false) }
    val tabs = band.tabs.map { tab ->
        AppBandTab(
            key = tab.selector_id,
            label = tab.label,
            iconKey = tab.icon,
            selected = tab.selected,
        )
    }
    val searchKey = band.search_selector_id.takeIf { it.isNotEmpty() }?.let { id ->
        BandSearchKey(KitWords.SEARCH) { onTap(id) }
    }
    val onMore: (() -> Unit)? = when {
        band.more != null -> ({ moreOpen = true })
        band.more_selector_id.isNotEmpty() -> ({ onTap(band.more_selector_id) })
        else -> null
    }
    val latestMore by rememberUpdatedState(onMore)
    LaunchedEffect(Unit) {
        AppSession.devShell.collect { name ->
            if (name == "shell:more" && latestMore != null) {
                AppSession.devShell.value = null
                latestMore?.invoke()
            }
        }
    }
    CompositionLocalProvider(LocalBandSearchKey provides searchKey) {
        AppBand(
            app = "room",
            tabs = tabs,
            onSelect = { selectorId -> onTap(selectorId) },
            onHome = { if (band.home_selector_id.isNotEmpty()) onTap(band.home_selector_id) },
            onMore = onMore,
            homeSelectorId = band.home_selector_id,
            moreSelectorId = band.more_selector_id.ifEmpty { band.more?.selector_id.orEmpty() },
            tabSelectorId = { it.key },
            locked = locked,
            modifier = modifier,
        )
    }
    if (moreOpen && band.more != null) {
        SheetRoom(title = band.more!!.title.ifEmpty { KitWords.BAND_MORE }, onDismiss = { moreOpen = false }, expanded = true) {
            RoomMenuBlock(
                menu = band.more!!,
                onTap = { id ->
                    moreOpen = false
                    onTap(id)
                },
            )
        }
    }
}

/** Lies over a page and above its bar, and never moves either. A sheet is no taller than its rows, so there it stands below them. */
@Composable
internal fun RoomMessage(room: Room, onTap: (String) -> Unit) {
    roomMessage(room)?.let { RoomStatusLineSlot(it, onTap, Modifier.readableColumn()) }
}

@Composable
internal fun roomMessage(room: Room): RoomStatusLine? = LocalNotice.current ?: room.status_line?.takeIf { it.sentence.isNotEmpty() }

@Composable
internal fun RoomStatusLineSlot(
    line: RoomStatusLine,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    StatusLine(
        StatusLineMessage(
            sentence = line.sentence,
            action_label = line.action_label,
            refused = line.refused,
            kind = line.kind,
            seq = line.seq,
        ),
        modifier,
        actTag = line.action_selector_id,
        offerDismiss = line === LocalNotice.current,
        onAct = line.action_selector_id.takeIf { it.isNotEmpty() }?.let { id -> { onTap(id) } },
    )
}

@Composable
internal fun RoomSearchSlot(
    search: RoomSearch,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
) {
    val textState = rememberRoomText(search.selector_id, search.term, search.accepted_seq, onChange)
    val term = textState.value
    var input by remember(search.selector_id) { mutableStateOf(TextFieldValue(term, TextRange(term.length))) }
    if (input.text != term) input = TextFieldValue(term, TextRange(term.length))
    fun edit(next: String) {
        textState.onEdit(next)?.let { (text, seq) ->
            onChange(RoomChange(selector_id = search.selector_id, seq = seq, text = text))
        }
    }
    val focus = remember { FocusRequester() }
    LaunchedEffect(search.open_, search.selector_id) {
        if (search.open_ && term.isEmpty()) runCatching { focus.requestFocus() }
    }
    Column(
        modifier
            .fillMaxWidth()
            .padding(horizontal = BandPolicy.BAND_INSET.dp, vertical = 6.dp)
            .bandFloor()
            .testTag("room-search"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                Modifier
                    .weight(1f)
                    .height(BandPolicy.SEARCH_HEIGHT.dp)
                    .bandGround(CircleShape)
                    .clip(CircleShape)
                    .padding(horizontal = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                CentraidIcon("Search", tint = Surface.meta, size = 16.dp)
                if (search.scope_label.isNotEmpty()) {
                    KitText(search.scope_label, KitType.Meta, Surface.meta, Modifier.testTag("search-scope"))
                }
                Box(Modifier.weight(1f).padding(horizontal = 8.dp)) {
                    if (term.isEmpty() && search.placeholder.isNotEmpty()) {
                        KitText(search.placeholder, KitType.Row, Surface.meta, maxLines = 1)
                    }
                    BasicTextField(
                        value = input,
                        onValueChange = { value ->
                            input = value
                            if (value.text != term) edit(value.text)
                        },
                        singleLine = true,
                        keyboardOptions = if (search.verbatim) {
                            androidx.compose.foundation.text.KeyboardOptions(
                                capitalization = androidx.compose.ui.text.input.KeyboardCapitalization.None,
                                autoCorrectEnabled = false,
                            )
                        } else {
                            androidx.compose.foundation.text.KeyboardOptions.Default
                        },
                        textStyle = kitTextStyle(KitType.Row).copy(color = Surface.ink),
                        cursorBrush = SolidColor(Surface.ink),
                        modifier = Modifier
                            .fillMaxWidth()
                            .focusRequester(focus)
                            .testTag(search.selector_id.ifEmpty { "room-search-field" }),
                    )
                }
                if (term.isNotEmpty()) {
                    SearchClearKey { edit("") }
                }
            }
            if (search.close_selector_id.isNotEmpty()) {
                IconKey(
                    iconKey = "X",
                    label = KitWords.CLOSE_SEARCH,
                    testTag = search.close_selector_id,
                    onPress = { onTap(search.close_selector_id) },
                )
            }
        }
    }
}

@Composable
internal fun RoomSelectionSlot(
    selection: RoomSelection,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier
            .fillMaxWidth()
            .padding(horizontal = BandPolicy.BAND_INSET.dp, vertical = 6.dp)
            .bandFloor()
            .bandGround(RoundedCornerShape(BandPolicy.BAND_RADIUS.dp))
            .padding(horizontal = 8.dp, vertical = 6.dp)
            .testTag("room-selection"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        selection.actions.forEach { SelectionVerb(it, onTap, Modifier.weight(1f)) }
    }
}

@Composable
private fun SelectionVerb(action: RoomMenuItem, onTap: (String) -> Unit, modifier: Modifier) {
    val tint = if (action.destructive && action.enabled) StateColor.Red.text else Surface.ink
    Column(
        modifier
            .alpha(if (action.enabled) 1f else DISABLED_KEY_ALPHA)
            .heightIn(min = KitGeometry.ROW_MIN)
            .clip(RoundedCornerShape(12.dp))
            .clickable(enabled = action.enabled) { onTap(action.selector_id) }
            .semantics { role = Role.Button }
            .padding(vertical = 4.dp)
            .testTag(action.selector_id),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        if (action.icon.isNotEmpty()) {
            CentraidIcon(iconKey = action.icon, tint = tint, size = BandPolicy.BAND_ICON_SIZE.dp)
        }
        Text(
            action.label,
            style = centraidType("band", scales = false),
            color = tint,
            maxLines = 1,
            modifier = Modifier.padding(top = BandPolicy.BAND_LABEL_GAP.dp),
        )
    }
}

/** People's A to Z: a letter per section down the trailing edge; a tap or a drag scrolls to it. */
@Composable
private fun RoomIndexRail(letters: List<Pair<String, Int>>, list: LazyListState, modifier: Modifier = Modifier) {
    val scope = rememberCoroutineScope()
    var height by remember { mutableIntStateOf(0) }
    val jump: (Float) -> Unit = { y ->
        if (height > 0) {
            val at = (y / height * letters.size).toInt().coerceIn(0, letters.lastIndex)
            scope.launch { list.scrollToItem(letters[at].second) }
        }
    }
    Column(
        modifier
            .onSizeChanged { height = it.height }
            .pointerInput(letters) { detectTapGestures { jump(it.y) } }
            .pointerInput(letters) { detectVerticalDragGestures { change, _ -> jump(change.position.y) } }
            .width(KitGeometry.GUTTER)
            .testTag("room-index-rail"),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        letters.forEach { (letter, index) ->
            KitText(
                letter,
                KitType.Badge,
                appAccent().text,
                Modifier.semantics {
                    role = Role.Button
                    onClick(label = KitWords.JUMP_TO_SECTION) {
                        scope.launch { list.scrollToItem(index) }
                        true
                    }
                },
                maxLines = 1,
            )
        }
    }
}

@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
internal fun rememberRoomListState(dense: Boolean = false) = rememberLazyListState(
    cacheWindow = remember(dense) {
        val distance = if (dense) 480.dp else 160.dp
        LazyLayoutCacheWindow(ahead = distance, behind = distance)
    },
)

private fun fillsPage(block: RoomBlock): Boolean =
    block.note_editor?.read_only == false ||
        block.pdf_pages != null ||
        block.pdf_page != null ||
        block.photo_grid?.viewer != null ||
        block.calendar_grid?.view == RoomCalendarView.ROOM_CALENDAR_VIEW_DAY ||
        block.calendar_grid?.view == RoomCalendarView.ROOM_CALENDAR_VIEW_WEEK ||
        block.calendar_grid?.view == RoomCalendarView.ROOM_CALENDAR_VIEW_THREE_DAYS

/** Where the page sits, outermost first; every crumb but this page goes there. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RoomCrumbs(crumbs: List<RoomCrumb>, onTap: (String) -> Unit) {
    FlowRow(verticalArrangement = Arrangement.Center) {
        crumbs.forEachIndexed { index, crumb ->
            if (index > 0) KitText("›", KitType.Meta, Surface.meta, Modifier.padding(horizontal = 2.dp).align(Alignment.CenterVertically))
            if (crumb.selector_id.isEmpty()) {
                KitText(crumb.label, KitType.Meta, Surface.ink, Modifier.align(Alignment.CenterVertically))
            } else {
                KitLink(label = crumb.label, onClick = { onTap(crumb.selector_id) }, dense = true, modifier = Modifier.testTag(crumb.selector_id))
            }
        }
    }
}

/** How far a pull on Home goes for the lockup mark's full quarter turn. */
private val PULL_TURN_FULL = 120.dp
