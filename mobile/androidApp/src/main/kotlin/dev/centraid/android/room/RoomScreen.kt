package dev.centraid.android.room

import dev.centraid.android.kit.BandKey
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import centraid.core.v1.RoomCrumb
import dev.centraid.android.kit.rememberLargestText
import kotlinx.coroutines.launch
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.navigationBars
import dev.centraid.android.kit.AppMark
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
import dev.centraid.android.theme.centraidDark
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.draw.drawBehind
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.rememberUpdatedState
import dev.centraid.android.session.AppSession
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.pointerInput
import dev.centraid.android.kit.rememberReducedMotion
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import centraid.core.v1.Room
import centraid.core.v1.RoomBack
import centraid.core.v1.RoomBand
import centraid.core.v1.RoomBlock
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
import dev.centraid.android.room.chat.RoomChatDrawer
import dev.centraid.android.room.chat.RoomChatLayout
import centraid.core.v1.RoomSearch
import centraid.core.v1.RoomSelection
import centraid.core.v1.RoomStatusLine
import centraid.core.v1.StatusLine as StatusLineMessage
import dev.centraid.android.kit.StatusLine
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import dev.centraid.android.kit.AppBand
import dev.centraid.android.kit.AppBandTab
import dev.centraid.android.kit.BandPolicy
import dev.centraid.android.kit.BandSearchKey
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.FailureView
import dev.centraid.android.kit.TITLE_MAX_LINES
import dev.centraid.android.kit.TITLE_TOP_PAD
import dev.centraid.android.kit.TitleBackKey
import dev.centraid.design.CentraidGeometry
import dev.centraid.android.kit.HeaderAddKey
import dev.centraid.android.kit.HeaderKey
import dev.centraid.android.kit.IconKey
import dev.centraid.android.kit.InkButton
import centraid.core.v1.RoomPhotoZoom
import centraid.core.v1.RoomPhotoZoomed
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitLink
import dev.centraid.android.kit.SearchClearKey
import dev.centraid.android.kit.KitPillButton
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.KitWords
import dev.centraid.android.kit.LocalBandSearchKey
import dev.centraid.android.kit.LocalContentImageCacheScope
import dev.centraid.android.kit.clearContentImageCacheScope
import dev.centraid.android.kit.LocalAppAccentId
import dev.centraid.android.kit.LocalBandHazeState
import dev.centraid.android.kit.LocalBandOpaqueFallback
import dev.centraid.android.kit.rememberHighTextContrast
import dev.centraid.android.kit.RowSkeleton
import dev.centraid.android.kit.SecureWindow
import dev.centraid.android.kit.sheetPolicy
import dev.centraid.android.kit.SheetRoom
import dev.centraid.android.kit.sheetScrim
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.rememberUpdatedState
import dev.centraid.android.kit.StageScheme
import dev.centraid.android.kit.StageKey
import dev.centraid.android.kit.StateColor
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import dev.centraid.android.kit.bandFloor
import dev.centraid.android.kit.bandGround
import dev.centraid.android.kit.bandStrip
import dev.centraid.android.kit.navigationFootPadding
import dev.centraid.android.kit.kitCard
import dev.centraid.android.kit.kitTextStyle
import dev.centraid.android.kit.menuTestIds
import dev.centraid.android.kit.readableColumn
import dev.centraid.android.theme.centraidColor
import dev.centraid.android.theme.centraidType
import androidx.compose.runtime.CompositionLocalProvider
import dev.chrisbanes.haze.HazeState
import dev.chrisbanes.haze.hazeSource
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import dev.centraid.design.CentraidScale

/** Said over the page in front when no room could say it. */
internal val LocalNotice = compositionLocalOf<RoomStatusLine?> { null }

internal val LocalSearchPhotoPaths = compositionLocalOf { emptyMap<String, String>() }

@Composable
private fun rememberSearchPhotoPaths(room: Room): Map<String, String> {
    val blocks = room.ready?.blocks.orEmpty()
    // The resolver accepts only the latest lookup in a room, so all rows share one batch.
    val refs = remember(blocks) {
        blocks.asSequence()
            .flatMap { block -> sequenceOf(block) + block.section?.blocks.orEmpty().asSequence() }
            .flatMap { block ->
                sequenceOf(block.row?.mark) + block.trash?.rows.orEmpty().asSequence().map { it.mark }
            }
            .mapNotNull { it?.thumb?.ref }
            .filter(::shouldResolvePhotoReference)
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
    }
    return paths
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
    val canCaptureBackdrop = !room.secure && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && !rememberHighTextContrast()
    val hazeState = remember(room.key, room.secure, canCaptureBackdrop) {
        if (canCaptureBackdrop) HazeState(initialBlurEnabled = true) else null
    }
    CompositionLocalProvider(
        LocalContentImageCacheScope provides cacheScope,
        LocalSearchPhotoPaths provides rememberSearchPhotoPaths(room),
        LocalAppAccentId provides room.hue_key,
        LocalBandHazeState provides hazeState,
        LocalBandOpaqueFallback provides room.secure,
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
                RoomStandardLayout(room, onTap, onChange, onScrolled, onCanvas, modifier)
            }
        }
    }
}

internal fun appRoomBackSelector(room: Room): String? =
    room.selection?.takeIf { it.on }?.done_selector_id?.takeIf { it.isNotEmpty() }
        ?: visibleWayOut(room)
        ?: room.band?.home_selector_id?.takeIf { it.isNotEmpty() }
        ?: room.band?.tabs?.firstOrNull()?.takeIf { room.kind == RoomKind.ROOM_KIND_CHAT && !it.selected }?.selector_id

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
    val hasBar = showBand || room.selection?.on == true || room.search?.open_ == true || room.foot != null || room.action_bar != null
    val listState = rememberRoomListState()
    val photoAway = remember(room.key) { mutableStateOf(false) }
    val photoDate = remember(room.key) { mutableStateOf("") }
    var photoHeaderInset by remember { mutableStateOf(PHOTO_HEADER_INSET) }
    val photoLibrary = room.ready?.blocks?.firstOrNull()?.photo_grid?.let { it.library && it.viewer == null } == true
    val readyBlocks = room.ready?.blocks.orEmpty()
    val capturing = readyBlocks.any { top ->
        top.section?.blocks?.any { it.form?.fields?.firstOrNull()?.info_selector_id == "capture/info" } == true ||
            top.form?.fields?.firstOrNull()?.info_selector_id == "capture/info"
    }
    val hasWidgets = remember(readyBlocks) { readyBlocks.any { it.widgets != null } }
    val search = room.search?.takeIf { it.open_ }
    val recents = search?.recent.orEmpty()
    val containers = search?.containers.orEmpty()
    val ask = search?.ask
    val anchors = remember(recents, containers, readyBlocks, ask?.selector_id) {
        buildList {
            recents.mapTo(this) { it.selector_id }
            containers.mapTo(this) { it.selector_id }
            readyBlocks.mapTo(this) { it.selectorIdOf() }
            ask?.let { add(it.selector_id) }
        }
    }
    var footerHeightPx by remember(room.key) { mutableIntStateOf(0) }
    var captureHeightPx by remember(room.key) { mutableIntStateOf(0) }
    val density = LocalDensity.current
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
        val index = anchors.indexOf(place.anchor_selector_id)
        if (index >= 0) {
            listState.scrollToItem(index)
            if (place.anchor_fraction_milli > 0) {
                val item = listState.layoutInfo.visibleItemsInfo.firstOrNull { it.key == place.anchor_selector_id }
                if (item != null) {
                    val offset = item.size.toLong() * place.anchor_fraction_milli.coerceAtMost(999) / 1000
                    listState.scrollToItem(index, offset.toInt())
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
    val washTone = appAccent()
    val statusTop = WindowInsets.statusBars.getTop(density).toFloat()
    val wash = washTone.tint ?: washTone.wash(centraidDark())
    CompositionLocalProvider(
        LocalPhotoScrollAway provides photoAway,
        LocalPhotoScrollDate provides photoDate,
        LocalHeaderGround provides when {
            !photoLibrary -> HeaderGround.Page
            PhotoLibraryChrome.underHeader -> HeaderGround.Photos
            else -> HeaderGround.LibraryPage
        },
        LocalPhotoHeaderInset provides photoHeaderInset,
        LocalLockupTurn provides { pull.degrees },
        LocalOnPlainPage provides roomOnPlainPage(room),
    ) {
    Column(
        modifier
            .fillMaxSize()
            .then(if (capturing) Modifier.onSizeChanged { captureHeightPx = it.height } else Modifier)
            .background(roomGround(room))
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
            .testTag("room-${room.key.ifEmpty { room.kind.name.lowercase() }}"),
    ) {
        val viewerOwnsChrome = room.ready?.blocks?.firstOrNull()?.photo_grid?.viewer?.owns_chrome == true
        val headerSave = if (isEditor) explicitSaveOf(readyBlocks) else null
        val headerContent: @Composable () -> Unit = {
            room.header_?.takeIf { !viewerOwnsChrome }?.let { header ->
                if (headerSave != null) {
                    RoomSheetHeader(header.title, headerSave, header.back?.selector_id.orEmpty(), onTap)
                } else {
                    val writing = readyBlocks.firstNotNullOfOrNull { it.note_editor }?.takeIf { !it.read_only && !it.body_only }
                    val shown = room.selection?.takeIf { it.on && it.done_selector_id.isNotEmpty() }
                        ?.let { selectingHeader(header, it) }
                        ?: writing?.let { header.copy(title = "", subtitle = it.autosave?.label.orEmpty()) }
                        ?: header
                    RoomHeaderSlot(
                        kind = room.kind,
                        header = if (photoLibrary && photoAway.value && photoDate.value.isNotEmpty()) {
                            shown.copy(subtitle = photoDate.value)
                        } else {
                            shown
                        },
                        onTap = onTap,
                        search = room.search?.takeIf { !it.open_ && room.band == null && room.selection?.on != true },
                        compactTitle = compactCapture,
                        heroLed = readyBlocks.firstOrNull()?.hero?.let { it.leading || !it.carded } == true,
                        appMark = room.hue_key.takeIf { room.kind == RoomKind.ROOM_KIND_APP_PLACE }.orEmpty(),
                    )
                }
                header.filter?.chip?.let { chip -> RoomFilterChipBar(chip, onTap) }
            }
        }
        if (!photoLibrary) headerContent()

        Box(
            Modifier
                .weight(1f)
                .fillMaxWidth()
                .nestedScroll(pull)
                .then(if (fullWidthCanvas) Modifier else Modifier.readableColumn()),
        ) {
            when {
                room.ready == null -> RoomPlaceholder(room, onTap)
                else -> {
                    LazyColumn(
                        state = listState,
                        contentPadding = PaddingValues(
                            top = if (photoLibrary) 0.dp else 6.dp,
                            bottom = when {
                                photoLibrary -> 0.dp
                                capturing -> 12.dp
                                hasBar -> with(density) { footerHeightPx.toDp() } + FOOT_REST
                                else -> with(density) { footerHeightPx.toDp() } + 24.dp
                            },
                        ),
                        modifier = Modifier
                            .fillMaxSize()
                            .padding(bottom = if (capturing) with(density) { footerHeightPx.toDp() } else 0.dp)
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
                            key = { idx, block -> anchors[recents.size + containers.size + idx].ifEmpty { "block-$idx" } },
                            contentType = { _, block ->
                                when {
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
                            if (block.section?.pinned == true || (block.facts != null && readyBlocks.getOrNull(index - 1)?.hero?.carded == true)) {
                                // Drawn at the foot, or inside the card of the head above it.
                            } else if (block.hero?.carded == true) {
                                Column(Modifier.padding(horizontal = KitGeometry.GUTTER).padding(bottom = 8.dp).kitCard()) {
                                    CompositionLocalProvider(LocalBlockInCard provides true) {
                                        RoomHeroBlock(block.hero!!, onTap)
                                        after?.let { RoomFactsBlock(it, onTap) }
                                    }
                                }
                            } else if (row != null && row.box_hue.isNotEmpty()) {
                                RoomRowBlock(row, onTap, hairline = false)
                            } else if (row != null) {
                                // Neighbouring loose rows read as one grouped card.
                                val first = readyBlocks.getOrNull(index - 1)?.row.let { it == null || it.box_hue.isNotEmpty() }
                                val last = readyBlocks.getOrNull(index + 1)?.row.let { it == null || it.box_hue.isNotEmpty() }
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
                                CompositionLocalProvider(LocalCanvasFills provides true) {
                                    RoomBlockView(block, onTap = onTap, onChange = onChange, modifier = Modifier.fillParentMaxHeight(), onCanvas = onCanvas)
                                }
                            } else {
                                RoomBlockView(
                                    block,
                                    onTap = onTap,
                                    onChange = onChange,
                                    modifier = if (block.intro != null && readyBlocks.size == 1) {
                                        Modifier.heightIn(min = with(density) { listState.layoutInfo.viewportSize.height.toDp() })
                                    } else if (photoLibrary && index == 0) {
                                        Modifier.fillParentMaxHeight()
                                    } else {
                                        Modifier.padding(bottom = 8.dp)
                                    },
                                    onCanvas = onCanvas,
                                    bringIntoViewBottomInset = if (capturing) 0.dp else with(density) { footerHeightPx.toDp() },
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
            val lead = recents.size + containers.size
            val letters = remember(readyBlocks, lead) {
                readyBlocks.mapIndexedNotNull { index, block ->
                    block.section?.takeIf { it.rail }?.let { it.heading to lead + index }
                }
            }
            if (letters.size > 1 && !rememberLargestText()) {
                RoomIndexRail(letters, listState, Modifier.align(Alignment.CenterEnd))
            }
            if (!photoLibrary && listState.canScrollBackward) {
                // WHAT SCROLLS UNDER THE HEADER FADES INTO IT (#1284), never a hard cut at its edge.
                val ground = roomGround(room)
                Box(
                    Modifier
                        .align(Alignment.TopCenter)
                        .fillMaxWidth()
                        .height(24.dp)
                        .background(androidx.compose.ui.graphics.Brush.verticalGradient(listOf(ground, ground.copy(alpha = 0f))))
                        .testTag("room-header-fade"),
                )
            }
            if (!photoLibrary && hasBar && footerHeightPx > 0) {
                val ground = roomGround(room)
                Column(
                    Modifier
                        .align(Alignment.BottomCenter)
                        .fillMaxWidth()
                        .then(LocalBandHazeState.current?.let { Modifier.hazeSource(it, zIndex = 1f) } ?: Modifier)
                        .testTag("room-foot-fade"),
                ) {
                    Box(Modifier.fillMaxWidth().height(32.dp).background(Brush.verticalGradient(listOf(ground.copy(alpha = 0f), ground))))
                    Box(Modifier.fillMaxWidth().height(with(density) { footerHeightPx.toDp() }).background(ground))
                }
            }
            if (photoLibrary) {
                val scrim by animateFloatAsState(
                    if (PhotoLibraryChrome.underHeader) 1f else 0f,
                    if (rememberReducedMotion()) snap() else tween(150),
                    label = "photo-header-ground",
                )
                Box(
                    Modifier
                        .align(Alignment.TopCenter)
                        .fillMaxWidth()
                        .drawBehind {
                            drawRect(
                                Brush.verticalGradient(PHOTO_HEADER_GROUND.map { Color.Black.copy(alpha = it * scrim) }),
                            )
                        }
                        .padding(bottom = 48.dp),
                ) {
                    Column(
                        Modifier
                            .onSizeChanged { photoHeaderInset = with(density) { it.height.toDp() } }
                            .statusBarsPadding(),
                    ) { headerContent() }
                }
            }
            RoomMessage(room, onTap, Modifier.align(Alignment.BottomCenter).padding(bottom = with(density) { footerHeightPx.toDp() }))
            Column(
                Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .readableColumn()
                    .bandStrip()
                    .onSizeChanged { footerHeightPx = it.height }
                    .navigationFootPadding()
                    .testTag("room-glass-footer"),
            ) {
                readyBlocks.filter { it.section?.pinned == true }.forEach { pinned ->
                    if (pinned.section?.ruled == true) {
                        Column(Modifier.fillMaxWidth().background(roomGround(room))) {
                            RoomHairline()
                            RoomBlockView(pinned, onTap = onTap, onChange = onChange, onCanvas = onCanvas)
                        }
                    } else {
                        RoomBlockView(pinned, onTap = onTap, onChange = onChange, onCanvas = onCanvas)
                    }
                }
                when {
                    room.selection?.on == true -> RoomSelectionSlot(room.selection!!, onTap)
                    room.search?.open_ == true -> RoomSearchSlot(
                        room.search!!,
                        onTap,
                        onChange,
                        hintsBelow = room.kind == RoomKind.ROOM_KIND_HOME,
                    )
                    room.foot != null -> {
                        val worded = room.foot_caption.isNotEmpty() || room.foot_note.isNotEmpty()
                        RoomFoot(room, onTap, if (worded) Modifier.background(roomGround(room)) else Modifier)
                    }
                    room.action_bar != null -> RoomActionBarSlot(room.action_bar!!, onTap)
                    showBand -> {
                        val zoom = room.ready?.blocks?.firstOrNull()?.photo_grid
                            ?.takeIf { it.viewer == null && it.zoom != RoomPhotoZoom.ROOM_PHOTO_ZOOM_UNSPECIFIED }?.zoom
                        if (photoAway.value && zoom != null) {
                            RoomCollapsedPhotosBand(room.band!!, zoom, onTap, onCanvas)
                        } else {
                            RoomBandSlot(room.band!!, onTap, locked = readyBlocks.any { it.wall != null })
                        }
                    }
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
        scrimColor = sheetScrim,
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
    Column(modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp)) {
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
            .navigationBarsPadding()
            .padding(bottom = 16.dp)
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
        val headerMark = room.header_?.mark
        if (sheetSave != null) {
            RoomSheetHeader(title, sheetSave, dismissSelector, onTap)
        } else if (headerMark != null && title.isNotEmpty() && dismissSelector.isNotEmpty()) {
            RoomSheetMarkHeader(title, headerMark, dismissSelector, room.header_?.back?.label.orEmpty(), onTap)
        } else if (dismissSelector.isNotEmpty() && !room.header_?.keys.isNullOrEmpty()) {
            RoomKeyedSheetHeader(
                room.header_?.title.orEmpty(),
                room.header_?.back?.label.orEmpty(),
                dismissSelector,
                room.header_?.keys.orEmpty(),
                onTap,
            )
        } else if (title.isNotEmpty() && dismissSelector.isNotEmpty()) {
            RoomSheetHeader(
                title,
                RoomExplicitSave(cancel_selector_id = dismissSelector, cancel_label = room.header_?.back?.label.orEmpty()),
                dismissSelector,
                onTap,
            )
        } else if (title.isNotEmpty()) {
            KitText(
                title,
                KitType.Section,
                Surface.ink,
                Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp).semantics { heading() },
            )
        }
        val scroll = if (blocks.any { it.photo_grid?.in_page == false || fillsPage(it) }) Modifier else Modifier.verticalScroll(rememberScrollState())
        val short = blocks.size in 1..3 && blocks.all { it.prose != null || it.row != null || it.facts != null || it.empty != null || it.confirm != null }
        Box(Modifier.weight(1f, fill = false)) {
        Column(
            scroll,
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (room.ready == null) RoomPlaceholder(room, onTap)
            CompositionLocalProvider(LocalSaveInHeader provides (sheetSave != null), LocalOnPlainPage provides roomOnPlainPage(room)) {
                blocks.forEachIndexed { index, block ->
                    val after = blocks.getOrNull(index + 1)?.facts
                    if (block.facts != null && blocks.getOrNull(index - 1)?.hero?.carded == true) {
                        return@forEachIndexed
                    }
                    if (block.hero?.carded == true) {
                        Column(Modifier.padding(horizontal = KitGeometry.GUTTER).kitCard()) {
                            CompositionLocalProvider(LocalBlockInCard provides true) {
                                RoomHeroBlock(block.hero!!, onTap)
                                after?.let { RoomFactsBlock(it, onTap) }
                            }
                        }
                    } else {
                        RoomBlockView(block, onTap = onTap, onChange = onChange, onCanvas = onCanvas)
                    }
                }
            }
        }
        if (!short) RoomMessage(room, onTap, Modifier.align(Alignment.BottomCenter))
        }
        if (short) RoomMessage(room, onTap)
        RoomFoot(room, onTap)
    }
}

/** Kept clear below a page's last row, so it never rests in the fade above the bar. */
private val FOOT_REST = 40.dp

private val PHOTO_HEADER_GROUND = listOf(0.8f, 0.55f, 0.2f, 0f)

internal enum class HeaderGround { Page, LibraryPage, Photos }

internal val LocalHeaderGround = androidx.compose.runtime.compositionLocalOf { HeaderGround.Page }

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
) {
    val inline = kind == RoomKind.ROOM_KIND_PUSHED_PAGE ||
        kind == RoomKind.ROOM_KIND_EDITOR ||
        (kind == RoomKind.ROOM_KIND_SYSTEM_PLACE && header.back != null)
    val editor = kind == RoomKind.ROOM_KIND_EDITOR
    val small = header.small && kind == RoomKind.ROOM_KIND_PUSHED_PAGE
    // A pushed page's title shares the back key's row (behaviour.md); a hero leads with the title itself.
    val titleBeside = !compactTitle && inline && !editor && header.back != null &&
        header.lockup == null && header.lead == null
    val overPhotos = LocalHeaderGround.current == HeaderGround.Photos
    val inLibrary = LocalHeaderGround.current != HeaderGround.Page
    val titleRung = when {
        editor || compactTitle || small -> KitType.Section
        inline || kind == RoomKind.ROOM_KIND_APP_PLACE -> KitType.AppTitle
        else -> KitType.Title
    }
    val pageLine = titleRung == KitType.AppTitle && !inLibrary
    var titleWraps by remember(header.title) { mutableStateOf(false) }
    var lineWraps by remember(header.subtitle, header.crumbs_caption) { mutableStateOf(false) }
    val titleLines = if (inLibrary) 1 else if (rememberLargestText()) Int.MAX_VALUE else TITLE_MAX_LINES
    // AT THE LARGEST TEXT a worded key stands under the title's lines, so the title keeps its width.
    val wordsBelow = kind == RoomKind.ROOM_KIND_APP_PLACE && rememberLargestText()
    Row(
        modifier
            .fillMaxWidth()
            .readableColumn()
            .padding(
                start = if (inline && header.back != null) 4.dp else KitGeometry.GUTTER,
                end = KitGeometry.GUTTER,
            )
            .heightIn(
                min = if (header.subtitle.isEmpty() && header.lead == null && !titleBeside && header.lockup == null) HEADER_ROW_COMPACT else KitGeometry.HEADER_ROW_MIN,
            )
            .testTag("room-header"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        header.back?.let { back ->
            if (editor && back.label == KitWords.DONE) {
                KitLink(
                    label = back.label,
                    onClick = { onTap(back.selector_id) },
                    modifier = Modifier.testTag(back.selector_id.ifEmpty { "room-back" }),
                )
            } else if (editor) {
                IconKey(
                    iconKey = "X",
                    label = KitWords.backTo(back.label),
                    testTag = back.selector_id.ifEmpty { "room-back" },
                    bordered = false,
                    onPress = { onTap(back.selector_id) },
                )
            } else if (small) {
                IconKey(
                    iconKey = "ChevronLeft",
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
                )
            }
            if (header.crumbs.isNotEmpty()) RoomCrumbs(header.crumbs, onTap)
            val lead = header.lead
            val line = when {
                lead != null -> lead.label
                header.crumbs.isEmpty() -> header.subtitle
                else -> header.crumbs_caption
            }
            if (line.isNotEmpty()) {
                Row(
                    Modifier.then(
                        if (lead == null) {
                            Modifier
                        } else {
                            Modifier
                                .clickable(enabled = lead.enabled, role = Role.Button) { onTap(lead.selector_id) }
                                .semantics(mergeDescendants = true) { contentDescription = lead.a11y_label.ifEmpty { lead.label } }
                                .testTag(lead.selector_id.ifEmpty { "header-lead" })
                        },
                    ),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    KitText(
                        line,
                        if (pageLine) KitType.Subtitle else KitType.Meta,
                        if (overPhotos) Color.White else if (pageLine) Surface.body else Surface.meta,
                        maxLines = if (rememberLargestText()) Int.MAX_VALUE else if (inLibrary) 1 else 2,
                        onTextLayout = { lineWraps = it.lineCount > 1 },
                    )
                    if (lead != null) CentraidIcon(lead.icon.ifEmpty { "ChevronDown" }, tint = if (pageLine) Surface.body else Surface.meta, size = 14.dp)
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
            if (wordsBelow) {
                header.keys.filter { it.role == RoomKeyRole.ROOM_KEY_ROLE_WORD }.forEach { RoomKeyButton(it, onTap) }
            }
        }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
            search?.let {
                HeaderKey("Search", it.placeholder, it.selector_id) { onTap(it.selector_id) }
            }
            header.filter?.let { filter ->
                RoomFilterSlot(filter, onTap)
            }
            header.keys.filterNot { wordsBelow && it.role == RoomKeyRole.ROOM_KEY_ROLE_WORD }.forEach { key ->
                RoomKeyButton(key, onTap)
            }
        }
    }
}

private val HEADER_ROW_COMPACT = 64.dp

private val APP_MARKS = setOf("calendar", "docs", "health", "money", "notes", "people", "photos", "reminders", "locker")

@Composable
private fun RoomFilterChipBar(chip: RoomChip, onTap: (String) -> Unit) {
    val ink = appAccent("")
    Row(Modifier.fillMaxWidth().readableColumn().padding(horizontal = KitGeometry.GUTTER, vertical = 2.dp)) {
        Row(
            Modifier
                .clip(CircleShape)
                .background(ink.fill)
                .clickable(role = Role.Button) { onTap(chip.remove_selector_id) }
                .heightIn(min = 36.dp)
                .padding(horizontal = 14.dp)
                .testTag(chip.remove_selector_id),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            KitText(chip.label, KitType.Meta, ink.onFill)
            CentraidIcon("X", tint = ink.onFill, size = 12.dp)
        }
    }
}

@Composable
private fun RoomActionBarSlot(bar: RoomActionBar, onTap: (String) -> Unit) {
    Box(Modifier.fillMaxWidth().bandFloor(), contentAlignment = Alignment.Center) {
        Row(
            Modifier.bandGround(CircleShape).padding(horizontal = 8.dp, vertical = 4.dp).testTag("room-action-bar"),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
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
                    onPress = { onTap(key.selector_id) },
                )
            }
        }
    }
}

@Composable
internal fun RoomKeyButton(key: RoomKey, onTap: (String) -> Unit) {
    var menuOpen by remember { mutableStateOf(false) }
    val ink = appAccent("")
    val inLibrary = LocalHeaderGround.current != HeaderGround.Page
    Box {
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
                enabled = key.enabled,
            ) { onTap(key.selector_id) }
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
            iconKey = "SortFilter",
            label = KitWords.FILTER,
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
            SheetRoom(title = filters.title, onDismiss = { sheetOpen = false }, expanded = true) {
                RoomMenuBlock(filters.copy(title = ""), onTap = { id ->
                    if (id == filter.clear_selector_id) sheetOpen = false
                    onTap(id)
                })
            }
        }
    }
}

/** Scrolled away from the newest photo: the zoom switch takes the tabs' place between Home and Search. */
@Composable
private fun RoomCollapsedPhotosBand(
    band: RoomBand,
    zoom: RoomPhotoZoom,
    onTap: (String) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = BandPolicy.BAND_INSET.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (band.home_selector_id.isNotEmpty()) {
            BandKey("Home", KitWords.BAND_HOME, band.home_selector_id, onPress = { onTap(band.home_selector_id) })
        }
        Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
            PhotoZoomBar(zoom, inset = 0.dp) { chosen ->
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
        if (band.search_selector_id.isNotEmpty()) {
            BandKey("Search", KitWords.SEARCH, "band-search", onPress = { onTap(band.search_selector_id) })
        }
    }
}

@Composable
internal fun RoomBandSlot(
    band: RoomBand,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    locked: Boolean = false,
) {
    if (band.home_selector_id.isEmpty() && band.more == null && band.more_selector_id.isEmpty()) {
        dev.centraid.android.kit.HomeBand(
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

/** Lies over the page and above its bar, and never moves either. */
@Composable
internal fun RoomMessage(room: Room, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    roomMessage(room)?.let { RoomStatusLineSlot(it, onTap, modifier.readableColumn()) }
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
        onAct = line.action_selector_id.takeIf { it.isNotEmpty() }?.let { id -> { onTap(id) } },
    )
}

@Composable
internal fun RoomSearchHints(search: RoomSearch) {
    if (search.feedback.isNotEmpty()) {
        KitText(search.feedback, KitType.Meta, Surface.meta, Modifier.padding(start = 12.dp).testTag("search-feedback"))
    }
    if (search.corrected.isNotEmpty()) {
        KitText(
            search.corrected,
            KitType.Meta,
            Surface.meta,
            Modifier
                .padding(start = 12.dp)
                .testTag("search-corrected"),
        )
    }
}

@Composable
internal fun RoomSearchSlot(
    search: RoomSearch,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
    hintsBelow: Boolean = false,
) {
    val textState = remember(search.selector_id) { RoomTextState(search.term, search.accepted_seq) }
    var term by remember(search.selector_id) { mutableStateOf(search.term) }
    LaunchedEffect(search.selector_id, search.term, search.accepted_seq) {
        if (textState.onRustUpdate(search.term, search.accepted_seq)) term = textState.value
    }
    val focus = remember { FocusRequester() }
    LaunchedEffect(search.open_) {
        if (search.open_) runCatching { focus.requestFocus() }
    }
    Column(
        modifier
            .fillMaxWidth()
            .padding(horizontal = BandPolicy.BAND_INSET.dp, vertical = 6.dp)
            .bandFloor()
            .testTag("room-search"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (!hintsBelow) RoomSearchHints(search)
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
                        value = term,
                        onValueChange = { next ->
                            term = next
                            textState.onEdit(next)?.let { (text, seq) ->
                                onChange(RoomChange(selector_id = search.selector_id, seq = seq, text = text))
                            }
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
                    SearchClearKey {
                        term = ""
                        textState.onEdit("")?.let { (text, seq) ->
                            onChange(RoomChange(selector_id = search.selector_id, seq = seq, text = text))
                        }
                    }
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
        if (hintsBelow) RoomSearchHints(search)
    }
}

/** While selecting, the keys are "…" and Done; an icon bar's count is said in the bar alone. */
private fun selectingHeader(header: RoomHeader, selection: RoomSelection): RoomHeader = header.copy(
    subtitle = selection.label.takeIf { !selection.icon_bar && it.isNotEmpty() && it != header.title } ?: header.subtitle,
    filter = null,
    keys = listOfNotNull(
        selection.more?.let { more ->
            RoomKey(
                selector_id = more.selector_id,
                role = RoomKeyRole.ROOM_KEY_ROLE_MENU,
                icon = "MoreHoriz",
                label = KitWords.BAND_MORE,
                enabled = true,
                menu = more,
            )
        },
        RoomKey(
            selector_id = selection.done_selector_id,
            role = if (selection.icon_bar) RoomKeyRole.ROOM_KEY_ROLE_TOOL else RoomKeyRole.ROOM_KEY_ROLE_VERB,
            icon = if (selection.icon_bar) "X" else "",
            label = KitWords.DONE,
            enabled = true,
        ),
    ),
)

@Composable
internal fun RoomSelectionSlot(
    selection: RoomSelection,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (selection.icon_bar) {
        Row(
            modifier
                .fillMaxWidth()
                .padding(horizontal = BandPolicy.BAND_INSET.dp, vertical = 6.dp)
                .bandFloor()
                .bandGround(RoundedCornerShape(BandPolicy.BAND_RADIUS.dp))
                .padding(horizontal = 8.dp)
                .testTag("room-selection"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            val first = selection.actions.firstOrNull()
            if (first != null) {
                IconKey(first.icon, first.label, first.selector_id, enabled = first.enabled) { onTap(first.selector_id) }
            } else {
                Spacer(Modifier.size(KitGeometry.ROW_MIN))
            }
            Text(
                selection.label,
                style = kitTextStyle(KitType.Meta).copy(fontWeight = FontWeight.SemiBold),
                color = Surface.ink,
                maxLines = 1,
                textAlign = TextAlign.Center,
                modifier = Modifier.weight(1f),
            )
            val last = selection.actions.takeIf { it.size > 1 }?.last()
            if (last != null) {
                IconKey(last.icon, last.label, last.selector_id, enabled = last.enabled) { onTap(last.selector_id) }
            } else {
                Spacer(Modifier.size(KitGeometry.ROW_MIN))
            }
        }
        return
    }
    // The count leads, then each verb's glyph over its word, with Move to trash at the trailing edge.
    Row(
        modifier
            .fillMaxWidth()
            .padding(horizontal = BandPolicy.BAND_INSET.dp, vertical = 6.dp)
            .bandFloor()
            .bandGround(RoundedCornerShape(BandPolicy.BAND_RADIUS.dp))
            .padding(horizontal = 8.dp, vertical = 6.dp)
            .testTag("room-selection"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        val (away, keep) = selection.actions.partition { it.destructive }
        Text(
            selection.label,
            style = kitTextStyle(KitType.Meta).copy(fontWeight = FontWeight.SemiBold),
            color = Surface.ink,
            maxLines = 1,
            modifier = Modifier.padding(horizontal = 6.dp),
        )
        keep.forEach { SelectionVerb(it, onTap) }
        Spacer(Modifier.weight(1f))
        away.forEach { SelectionVerb(it, onTap) }
    }
}

@Composable
private fun SelectionVerb(action: RoomMenuItem, onTap: (String) -> Unit) {
    val tint = when {
        !action.enabled -> Surface.meta
        action.destructive -> StateColor.Red.text
        else -> Surface.ink
    }
    Column(
        Modifier
            .heightIn(min = KitGeometry.ROW_MIN)
            .widthIn(min = KitGeometry.ROW_MIN)
            .clip(RoundedCornerShape(12.dp))
            .clickable(enabled = action.enabled) { onTap(action.selector_id) }
            .semantics { role = Role.Button }
            .padding(horizontal = 8.dp, vertical = 4.dp)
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

private fun RoomBlock.selectorIdOf(): String = when {
    section != null -> section!!.selector_id
    row != null -> row!!.selector_id
    choice != null -> choice!!.selector_id
    figure != null -> figure!!.selector_id
    media != null -> media!!.selector_id
    menu != null -> menu!!.selector_id
    earlier_versions != null -> earlier_versions!!.selector_id
    origin != null -> origin!!.selector_id
    note_editor != null -> note_editor!!.selector_id
    chart != null -> chart!!.selector_id
    else -> ""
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
internal fun rememberRoomListState() = rememberLazyListState(
    cacheWindow = remember { LazyLayoutCacheWindow(ahead = 160.dp, behind = 160.dp) },
)

private fun fillsPage(block: RoomBlock): Boolean =
    block.note_editor?.read_only == false ||
        block.photo_grid?.viewer != null ||
        block.calendar_grid?.view == RoomCalendarView.ROOM_CALENDAR_VIEW_DAY ||
        block.calendar_grid?.view == RoomCalendarView.ROOM_CALENDAR_VIEW_WEEK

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
