package org.centraid.android.room

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListLayoutInfo
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.SaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.hideFromAccessibility
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import centraid.core.v1.ContentUrl
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomMediaKind
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoPaged
import centraid.core.v1.RoomPhotoRunPicked
import centraid.core.v1.RoomPhotoScrubbed
import centraid.core.v1.RoomPhotoTile
import centraid.core.v1.RoomPhotoTileKind
import centraid.core.v1.RoomPhotoVerb
import centraid.core.v1.RoomPhotoViewer
import centraid.core.v1.RoomPhotoZoom
import centraid.core.v1.RoomPhotoZoomed
import centraid.core.v1.RoomShown
import centraid.core.v1.RoomTransition
import kotlin.math.abs
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.isActive
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.ContentImage
import org.centraid.android.kit.HeaderKey
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitSegmented
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.KitWords
import org.centraid.android.kit.LibraryThumbnails
import org.centraid.android.kit.LibraryTile
import org.centraid.android.kit.LivePhotoBar
import org.centraid.android.kit.LivePhotoStage
import org.centraid.android.kit.MediaPlayback
import org.centraid.android.kit.MediaTransport
import org.centraid.android.kit.PlayKey
import org.centraid.android.kit.PosterImage
import org.centraid.android.kit.StageKey
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.TILE_IMAGE_MAX_DIMENSION
import org.centraid.android.kit.VideoStage
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.bandFloor
import org.centraid.android.kit.bandGround
import org.centraid.android.kit.clearContentImageCachePath
import org.centraid.android.kit.holdToPlay
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.navigationFootPadding
import org.centraid.android.kit.rememberLivePhoto
import org.centraid.android.kit.rememberMediaPlayback
import org.centraid.android.kit.rememberStoredPoster
import org.centraid.android.theme.centraidColor

private val GRID_GAP = 2.dp
private const val ROWS_AHEAD = 8
private const val PHOTO_DISMISS_PULL_PX = 300f
private const val LIBRARY_EDGE = 288

internal suspend fun RoomPhotoViewer.runSlideshow(pageTo: (Int) -> Unit) {
    if (!slideshow || slideshow_interval_ms <= 0 || count < 2) return
    while (currentCoroutineContext().isActive) {
        delay(slideshow_interval_ms.toLong())
        pageTo((index + 1) % count)
    }
}

internal fun thumbnailRows(first: Int?, last: Int?, size: Int): IntRange {
    if (first == null || last == null || size == 0) return IntRange.EMPTY
    return (first - 1).coerceAtLeast(0)..(last + 1).coerceAtMost(size - 1)
}


internal data class RoomPhotoContentResolver(
    val scopeKey: String,
    val thumbnails: LibraryThumbnails? = null,
    val resolveVideo: suspend (String) -> String? = { null },
    val videoPlayback: @Composable (String) -> MediaPlayback = { rememberMediaPlayback(it) },
    val livePhotoPlace: suspend (String) -> ContentUrl? = { null },
    /** A strip's covers: resolved beside the grid's thumbs and another strip's, none cancelling the others; null uses [resolve]. */
    val coversResolver: (suspend (List<String>) -> Map<String, String>)? = null,
    val documentFile: suspend (String) -> String? = { null },
    /** The grid's tiles: a restore's stand-in is the thumbnail, not the preview; null uses [resolve]. */
    val tileResolver: (suspend (List<String>) -> Map<String, String>?)? = null,
    val resolve: suspend (List<String>) -> Map<String, String>,
) {
    suspend fun resolveCovers(refs: List<String>): Map<String, String> = (coversResolver ?: resolve)(refs)

    suspend fun resolveTiles(refs: List<String>): Map<String, String>? =
        if (tileResolver != null) tileResolver.invoke(refs) else resolve(refs)
}

internal val LocalRoomPhotoContentResolver = staticCompositionLocalOf {
    RoomPhotoContentResolver("") { emptyMap() }
}

/** The file a room's thumb names, resolved through the room's content door; null until it comes. */
@Composable
internal fun rememberResolvedPath(ref: String?): String? {
    val wanted = ref?.takeIf(::shouldResolvePhotoReference) ?: return null
    val resolver = LocalRoomPhotoContentResolver.current
    if (resolver.scopeKey.isEmpty()) return null
    var path by remember(resolver.scopeKey, wanted) { mutableStateOf<String?>(null) }
    LaunchedEffect(resolver.scopeKey, wanted) {
        path = resolver.resolve(listOf(wanted))[wanted]
    }
    return path
}

/**
 * The refs whose original is still coming back, so the path drawn for them is the preview standing
 * in. A ref that leaves this set is resolved again, which is how the original replaces its preview.
 */
internal fun comingRefs(grid: RoomPhotoGrid): Set<String> = buildSet {
    grid.sections.forEach { section ->
        section.tiles.forEach { tile ->
            if (tile.original_coming) tile.thumb?.ref?.takeIf(String::isNotEmpty)?.let(::add)
        }
    }
    grid.viewer?.takeIf { it.original_note.isNotEmpty() }?.current?.thumb?.ref
        ?.takeIf(String::isNotEmpty)?.let(::add)
}

internal val LocalRoomPhotoGridStateHolder = compositionLocalOf<SaveableStateHolder?> { null }

/** Keeps only photo-grid scroll state for instances that remain on a Rust-owned room stack. */
internal class PhotoGridStateOwners {
    private data class Owner(val tab: String, val instance: Long, val depth: Int)
    private data class Seen(val instance: Long, val revision: Long)

    private val owners = linkedMapOf<String, Owner>()
    private val latestByTab = mutableMapOf<String, Seen>()

    @Synchronized
    fun register(key: String, tab: String, instance: Long, depth: Int) {
        owners[key] = Owner(tab, instance, depth)
    }

    @Synchronized
    fun apply(shown: RoomShown): List<String> {
        val tab = shown.tab.ifEmpty { "home" }
        val seen = latestByTab[tab]
        if (seen != null && seen.instance == shown.instance && shown.revision <= seen.revision) return emptyList()
        latestByTab[tab] = Seen(shown.instance, shown.revision)

        val removed = when (shown.transition) {
            RoomTransition.ROOM_TRANSITION_POP -> owners.filterValues { it.tab == tab && it.depth > shown.depth }.keys
            RoomTransition.ROOM_TRANSITION_REPLACE -> owners.filterValues { it.tab == tab && it.instance != shown.instance }.keys
            else -> emptySet()
        }
        removed.forEach(owners::remove)
        return removed.toList()
    }

    @Synchronized
    fun size(): Int = owners.size
}

private val URI_SCHEME = Regex("^[A-Za-z][A-Za-z0-9+.-]*://")

internal fun shouldResolvePhotoReference(ref: String): Boolean =
    ref.isNotBlank() && !java.io.File(ref).isAbsolute &&
        !URI_SCHEME.containsMatchIn(ref) &&
        !ref.startsWith("file:", ignoreCase = true) && !ref.startsWith("content:", ignoreCase = true)

@Composable
internal fun PhotoGridCanvas(
    grid: RoomPhotoGrid,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
    modifier: Modifier = Modifier,
    footerInset: Dp = 0.dp,
) {
    val resolver = LocalRoomPhotoContentResolver.current
    val stateHolder = LocalRoomPhotoGridStateHolder.current
    val viewer = grid.viewer
    val refs = remember(grid.sections, viewer) {
        buildList {
            grid.sections.forEach { section ->
                section.tiles.mapNotNullTo(this) { tile -> tile.thumb?.ref?.takeIf(String::isNotEmpty) }
            }
            viewer?.current?.thumb?.ref?.takeIf(String::isNotEmpty)?.let(::add)
            viewer?.strip?.mapNotNullTo(this) { item -> item.thumb?.ref?.takeIf(String::isNotEmpty) }
        }.distinct()
    }
    val coming = remember(grid.sections, viewer) { comingRefs(grid) }
    val resolvedPaths = remember(resolver.scopeKey) { androidx.compose.runtime.mutableStateMapOf<String, String>() }
    val answered = remember(resolver.scopeKey, resolver.thumbnails) { HashSet<String>() }
    var resolvedComing by remember(resolver.scopeKey) { mutableStateOf<Set<String>>(emptySet()) }
    var resolvedInViewer by remember(resolver.scopeKey) { mutableStateOf(viewer != null) }
    LaunchedEffect(resolver.scopeKey, refs, coming, viewer != null) {
        val wanted = refs.toHashSet()
        answered.retainAll(wanted)
        // A tile's stand-in is the thumbnail and the viewer's the preview, so a stand-in resolved in one
        // is asked for again in the other.
        val landed = if (resolvedInViewer != (viewer != null)) resolvedComing else resolvedComing - coming
        resolvedInViewer = viewer != null
        answered.removeAll(landed)
        resolvedPaths.filterKeys { it !in wanted || it in landed }.values.distinct().forEach { path ->
            clearContentImageCachePath(resolver.scopeKey, path)
        }
        resolvedPaths.keys.filter { it !in wanted || it in landed }.forEach { resolvedPaths.remove(it) }
        resolvedComing = coming
    }

    if (viewer != null) {
        val viewerRefs = refs.filter(::shouldResolvePhotoReference)
        LaunchedEffect(resolver.scopeKey, resolver.thumbnails, viewerRefs, coming) {
            if (resolver.scopeKey.isNotEmpty()) {
                val asked = viewerRefs.filter { resolvedPaths[it].isNullOrEmpty() || it !in answered }
                if (asked.isNotEmpty()) {
                    val resolved = resolver.resolve(asked).filterKeys { it in asked }
                    answered.addAll(resolved.keys)
                    resolvedPaths.putAll(resolved)
                }
            }
        }
        PhotoViewerCanvas(
            viewer = viewer,
            resolvedPaths = resolvedPaths.toMap(),
            onTap = onTap,
            onChange = onChange,
            onCanvas = onCanvas,
            modifier = modifier,
        )
        return
    }

    val resolverScope = LocalRoomPhotoContentResolver.current.scopeKey
    val columns = photoGridColumns(grid.zoom)

    val vaultTiles = remember(resolver.scopeKey, grid.library) {
        if (grid.library && resolver.scopeKey.isNotEmpty()) LibraryThumbnails() else null
    }
    androidx.compose.runtime.DisposableEffect(vaultTiles) {
        onDispose { vaultTiles?.close() }
    }
    BoxWithConstraints(
        modifier.fillMaxWidth().testTag("canvas-photo-grid"),
    ) {
        val pageDp = when {
            grid.next_page_selector_id.isNotEmpty() || !constraints.hasBoundedHeight -> 0f
            else -> (maxHeight - LocalPhotoHeaderInset.current - footerInset).value
        }
        val rows = remember(grid.sections, maxWidth, columns, grid.library, pageDp) {
            if (columns == photoGridColumns(RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL) || (!grid.library && grid.sections.none { it.heading.isNotEmpty() })) {
                val flat = grid.sections.flatMap { section -> section.tiles.map { it to section.date } }
                val dateOf = flat.associate { it.first.selector_id to it.second }
                val packed = packFlowRows(
                    tiles = flat.map { it.first },
                    containerWidthDp = maxWidth.value,
                    columns = columns,
                    gapDp = GRID_GAP.value,
                    fillsFrom = if (grid.library) pageDp else null,
                ).mapIndexed { index, row ->
                    val first = row.tiles.first().selector_id
                    PhotoGridLayoutItem.Tiles("photo-row-${first.ifEmpty { "$index" }}", row, dateOf[first].orEmpty())
                }
                return@remember if (grid.library) packed.asReversed() else packed
            }
            val seen = HashMap<String, Int>()
            val perSection = grid.sections.mapIndexed { sectionIndex, section ->
                val base = section.date.ifEmpty { "$sectionIndex" }
                val nth = seen.merge(base, 1, Int::plus)!!
                val key = if (nth == 1) base else "$base-$nth"
                val heading = section.heading.takeIf { it.isNotEmpty() }
                    ?.let { PhotoGridLayoutItem.Heading("photo-section-$key", it, section.date, section.note) }
                val tiles = packSquareRows(
                    tiles = section.tiles,
                    containerWidthDp = maxWidth.value,
                    columns = columns,
                    gapDp = GRID_GAP.value,
                ).mapIndexed { rowIndex, row ->
                    PhotoGridLayoutItem.Tiles("photo-section-$key-row-$rowIndex", row, section.date)
                }
                listOfNotNull(heading) + tiles
            }
            if (grid.library) perSection.asReversed().flatMap { it.asReversed() } else perSection.flatten()
        }
        val photoGrid: @Composable () -> Unit = {
            val state = rememberRoomListState(dense = grid.library)
            val motion = remember(state) { PhotoMotion() }
            LaunchedEffect(state, grid.library) { if (grid.library) motion.track(state) }
            val awayState = LocalPhotoScrollAway.current
            val dateState = LocalPhotoScrollDate.current
            val counts = remember(rows) { rows.map { (it as? PhotoGridLayoutItem.Tiles)?.row?.tiles?.size ?: 0 } }
            val total = grid.scrubber?.total ?: remember(counts) { counts.sum() }
            val uniform = columns == photoGridColumns(RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL)
            val window = remember(counts, grid.newer_count, total, columns) {
                PhotoWindow(
                    counts, grid.newer_count ?: 0, total,
                    if (grid.newer_count != null && uniform) columns else 0,
                )
            }
            val currentWindow by rememberUpdatedState(window)
            val send by rememberUpdatedState(onCanvas)
            fun centerOn(target: Int) {
                send(RoomCanvasEvent(
                    selector_id = "photo-grid-scrub",
                    photo_scrub = RoomPhotoScrubbed(position = target + 1),
                ))
            }
            LaunchedEffect(state, window.newer) {
                androidx.compose.runtime.snapshotFlow {
                    window.newer > 0 || state.firstVisibleItemIndex > 0 || state.firstVisibleItemScrollOffset > 80
                }.collect { awayState?.value = it }
            }
            androidx.compose.runtime.DisposableEffect(Unit) {
                onDispose {
                    awayState?.value = false
                    PhotoLibraryChrome.underHeader = false
                    PhotoLibraryChrome.dated = false
                    dateState?.value = ""
                }
            }
            val currentRows by rememberUpdatedState(rows)
            var pendingFromNewest by remember(grid.scrubber != null) { mutableStateOf<Int?>(null) }
            var dragging by remember { mutableStateOf(false) }
            var previous by remember(state) { mutableStateOf(window) }
            var previousColumns by remember(state) { mutableStateOf(columns) }
            SideEffect {
                if (grid.library && pendingFromNewest == null &&
                    (previousColumns != columns || (!uniform && previous.newer != window.newer))
                ) {
                    val anchor = previous.before(state.firstVisibleItemIndex)
                    window.itemFor(anchor)?.let {
                        state.requestScrollToItem(it, state.firstVisibleItemScrollOffset)
                    }
                }
                previous = window
                previousColumns = columns
            }
            val headerInset = LocalPhotoHeaderInset.current
            val headerInsetPx = with(LocalDensity.current) { headerInset.toPx() }
            if (grid.library) {
                SideEffect { PhotoLibraryChrome.dated = columns != photoGridColumns(RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL) }
                LaunchedEffect(state, headerInsetPx) {
                    snapshotFlow { state.layoutInfo.reachesUnder(headerInsetPx) }
                        .collect { PhotoLibraryChrome.underHeader = it }
                }
                LaunchedEffect(state, rows, window, headerInsetPx) {
                    snapshotFlow {
                        // The library is reversed. Skip rows whose bottom is behind the header.
                        val info = state.layoutInfo
                        val edge = info.viewportEndOffset - headerInsetPx
                        val first = info.visibleItemsInfo.lastOrNull { it.offset < edge }
                        first?.let { rows.getOrNull(it.index - window.firstRow)?.date }.orEmpty()
                    }.collect { dateState?.value = it }
                }
            }
            val nextPage = rememberNextPageAsk(grid.next_page_selector_id, grid.next_page_failed, onTap)
            val unread = grid.next_page_failed.isNotEmpty()
            LaunchedEffect(state, window, nextPage, unread, grid.scrubber != null) {
                if (grid.library && grid.scrubber != null && !unread) {
                    if (grid.newer_count == null) {
                        if (grid.next_page_selector_id.isNotEmpty()) centerOn(0)
                    } else if (window.loaded < total) {
                        val target = snapshotFlow {
                            val info = state.layoutInfo
                            val visible = info.visibleItemsInfo
                            if (pendingFromNewest != null || dragging || visible.isEmpty() ||
                                info.totalItemsCount != window.rowCount ||
                                (!uniform && (state.isScrollInProgress || rows.getOrNull(visible.first().index)?.key != visible.first().key))
                            ) null else window.request(
                                visible.first().index, visible.last().index, state.isScrollInProgress,
                            )
                        }.filterNotNull().first()
                        centerOn(target)
                    }
                } else {
                    snapshotFlow {
                        val info = state.layoutInfo
                        val last = info.visibleItemsInfo.lastOrNull()?.index
                        last != null && info.totalItemsCount == rows.size && last >= rows.size - ROWS_AHEAD
                    }.collect { near -> if (near) nextPage.nearEnd() }
                }
            }
            LaunchedEffect(state, window) {
                snapshotFlow { pendingFromNewest to dragging }.collectLatest { (pending, held) ->
                    val target = pending?.coerceAtMost(total - 1) ?: return@collectLatest
                    val at = window.itemFor(target)
                    if (at != null) {
                        state.scrollToItem(at)
                        pendingFromNewest = null
                    } else {
                        if (held) delay(80)
                        centerOn(target)
                    }
                }
            }
            LaunchedEffect(resolver.scopeKey, resolver.thumbnails, state, rows, window.firstRow) {
                snapshotFlow {
                    val visible = state.layoutInfo.visibleItemsInfo
                    thumbnailRows(
                        visible.firstOrNull()?.index?.minus(window.firstRow),
                        visible.lastOrNull()?.index?.minus(window.firstRow),
                        rows.size,
                    )
                }
                .map { indices ->
                    indices.asSequence()
                        .mapNotNull { rows.getOrNull(it) as? PhotoGridLayoutItem.Tiles }
                        .flatMap { it.row.tiles.asSequence() }
                        .mapNotNull { it.thumb?.ref?.takeIf(::shouldResolvePhotoReference) }
                        .distinct()
                        .toList()
                }
                .distinctUntilChanged()
                .conflate()
                .collect { visibleRefs ->
                    if (resolver.scopeKey.isEmpty()) return@collect
                    val asked = visibleRefs.filter { resolvedPaths[it].isNullOrEmpty() || it !in answered }
                    if (asked.isNotEmpty()) {
                        val resolved = resolver.resolveTiles(asked) ?: return@collect
                        answered.addAll(asked)
                        if (grid.library && resolver.thumbnails != null) {
                            asked.forEach { resolver.thumbnails.reconcile(it, resolved[it]) }
                        }
                        resolvedPaths.putAll(asked.associateWith { resolved[it].orEmpty() })
                    }
                }
            }
            val footerHeight = (if (unread) 60.dp else 0.dp) + 60.dp
            val estimatedContentHeight = remember(rows, footerHeight) { (rows.sumOf { item ->
            when (item) {
                is PhotoGridLayoutItem.Heading -> 46.0
                is PhotoGridLayoutItem.Tiles -> item.row.sideDp.toDouble() + GRID_GAP.value.toDouble()
            }
            }.dp + footerHeight + 80.dp).coerceAtLeast(120.dp) }
            val inPageHeight = remember(rows) {
                rows.sumOf { item ->
                    if (item is PhotoGridLayoutItem.Tiles) item.row.sideDp.toDouble() else 0.0
                }.dp + GRID_GAP * (rows.size - 1).coerceAtLeast(0)
            }
            val viewportHeight = if (grid.library && maxHeight != Dp.Infinity) maxHeight else LocalConfiguration.current.screenHeightDp.dp
            val library = grid.library
            val selecting = grid.selecting
            val selectingNow by rememberUpdatedState(selecting)
            var heldRef by remember(resolverScope) { mutableStateOf<String?>(null) }
            val selectId = grid.select_selector_id
            val startSelection: ((String) -> Unit)? = if (!selecting && selectId.isNotBlank()) {
                { ref ->
                    heldRef = ref
                    send(
                        RoomCanvasEvent(
                            selector_id = selectId,
                            photo_run = RoomPhotoRunPicked(photo_ids = listOf(ref), picked = true),
                        ),
                    )
                }
            } else null
            val pageFailure = grid.next_page_failed
            val nextSelector = grid.next_page_selector_id
            Box(Modifier.fillMaxWidth()) {
            LazyColumn(
            state = state,
            userScrollEnabled = !grid.in_page,
            reverseLayout = library,
            contentPadding = if (library) {
                PaddingValues(top = headerInset, bottom = footerInset + 8.dp)
            } else {
                PaddingValues(0.dp)
            },
            modifier = Modifier
                .fillMaxWidth()
                .height(
                    when {
                        library -> viewportHeight
                        grid.in_page -> inPageHeight
                        else -> estimatedContentHeight.coerceAtMost(viewportHeight)
                    },
                )
                .pointerInput(grid.zoom) {
                    awaitEachGesture {
                        awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                        if (selectingNow) return@awaitEachGesture
                        var start = 0f
                        var ratio = 1f
                        while (true) {
                            val event = awaitPointerEvent(PointerEventPass.Initial)
                            if (event.changes.none { it.pressed }) break
                            val touches = event.changes.filter { it.pressed }
                            if (touches.size >= 2) {
                                touches.forEach { it.consume() }
                                val span = (touches[0].position - touches[1].position).getDistance()
                                if (start == 0f) start = span
                                if (start > 0f) ratio = span / start
                            }
                        }
                        PhotoPinchMath.step(ratio, grid.zoom)?.let { next ->
                            onCanvas(
                                RoomCanvasEvent(
                                    selector_id = "photo-grid-zoom",
                                    photo_zoom = RoomPhotoZoomed(zoom = next),
                                ),
                            )
                        }
                    }
                }
                .pointerInput(resolverScope, library) {
                    awaitEachGesture {
                        val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                        val wasSelecting = selectingNow
                        heldRef = null
                        var change = down
                        while ((change.position - down.position).getDistance() < viewConfiguration.touchSlop) {
                            val event = awaitPointerEvent(PointerEventPass.Initial)
                            change = event.changes.singleOrNull { it.pressed } ?: return@awaitEachGesture
                            if (change.id != down.id) return@awaitEachGesture
                        }
                        val delta = change.position - down.position
                        if (abs(delta.x) < abs(delta.y) || (!wasSelecting && heldRef == null)) return@awaitEachGesture
                        val rows = currentRows
                        val rowOffset = currentWindow.firstRow
                        val flat = (if (library) rows.asReversed() else rows)
                            .filterIsInstance<PhotoGridLayoutItem.Tiles>()
                            .flatMap { it.row.tiles }
                        val refs = flat.map { it.thumb?.ref.orEmpty() }
                        fun tileAt(point: androidx.compose.ui.geometry.Offset): Int? {
                            val item = state.layoutInfo.itemAt(point.y) ?: return null
                            val row = (rows.getOrNull(item - rowOffset) as? PhotoGridLayoutItem.Tiles)?.row ?: return null
                            val column = (point.x * columns / size.width).toInt()
                            return row.tiles.getOrNull(column)?.let { refs.indexOf(it.thumb?.ref.orEmpty()) }
                        }
                        val start = if (wasSelecting) {
                            tileAt(down.position) ?: return@awaitEachGesture
                        } else {
                            refs.indexOf(heldRef).takeIf { it >= 0 } ?: return@awaitEachGesture
                        }
                        val run = PhotoRunDrag(refs, start, target = !wasSelecting || !flat[start].selected)
                        val selected = flat.filter { it.selected }.mapTo(mutableSetOf()) { it.thumb?.ref.orEmpty() }
                        if (!wasSelecting) selected += refs[start]
                        while (change.pressed) {
                            change.consume()
                            val at = tileAt(change.position)
                            if (at != null) run.advance(at, selected::contains).forEach { (ids, picked) ->
                                send(
                                    RoomCanvasEvent(
                                        selector_id = "photo-grid-run",
                                        photo_run = RoomPhotoRunPicked(photo_ids = ids, picked = picked),
                                    ),
                                )
                            }
                            change = awaitPointerEvent(PointerEventPass.Initial)
                                .changes.firstOrNull { it.id == down.id } ?: break
                        }
                    }
                }
                .testTag("photo-grid-lazy-list"),
            verticalArrangement = Arrangement.spacedBy(GRID_GAP),
            ) {
            items(
                count = window.rowCount,
                key = { row -> rows.getOrNull(row - window.firstRow)?.key ?: "photo-gap-$row" },
                contentType = { row -> rows.getOrNull(row - window.firstRow) is PhotoGridLayoutItem.Heading },
            ) { row ->
                when (val item = rows.getOrNull(row - window.firstRow)) {
                    null -> Spacer(Modifier.height(((rows.firstOrNull() as? PhotoGridLayoutItem.Tiles)?.row?.sideDp ?: 1f).dp))
                    is PhotoGridLayoutItem.Heading -> KitText(
                        text = item.text,
                        rung = if (item.note) KitType.Meta else KitType.Section,
                        color = if (item.note) Surface.meta else Surface.ink,
                        maxLines = if (item.note) 2 else 1,
                        modifier = Modifier
                            .padding(start = KitGeometry.GUTTER, end = KitGeometry.GUTTER, top = if (item.note) 0.dp else HEADING_GAP)
                            .graphicsLayer {
                                if (library) {
                                    val top = state.layoutInfo.topOf(item.key) ?: return@graphicsLayer
                                    alpha = PhotoIndicatorMath.headingAlpha(top + HEADING_GAP.toPx(), headerInsetPx, 12.dp.toPx())
                                }
                            }
                            .semantics { heading() },
                    )
                    is PhotoGridLayoutItem.Tiles -> Row(
                        Modifier.fillMaxWidth().height(item.row.sideDp.dp),
                        horizontalArrangement = Arrangement.spacedBy(GRID_GAP),
                    ) {
                        item.row.tiles.forEach { tile ->
                            PhotoTileCell(
                                tile = tile,
                                paths = resolvedPaths,
                                motion = motion,
                                thumbnails = resolver.thumbnails.takeIf { library && !tile.original_coming },
                                vaultTiles = vaultTiles.takeUnless { tile.original_coming },
                                onTap = onTap,
                                onSelect = startSelection,
                                selecting = selecting,
                                modifier = Modifier.weight(1f).fillMaxHeight(),
                            )
                        }
                        repeat(columns - item.row.tiles.size) { Spacer(Modifier.weight(1f)) }
                    }
                }
            }
            if (unread) {
                item(key = "photo-unread") { NextPageFailed(nextSelector, pageFailure, onTap) }
            }
            }
            val scrubber = grid.scrubber
            if (grid.library && scrubber != null && !grid.selecting) {
                Box(
                    Modifier.matchParentSize().padding(top = headerInset + 8.dp, bottom = 96.dp),
                    contentAlignment = Alignment.CenterEnd,
                ) {
                    LibraryScrollIndicator(
                        state = state,
                        window = window,
                        label = scrubber.a11y_label,
                        onDragging = { held ->
                            dragging = held
                            if (held) awayState?.value = true
                        },
                        onPosition = { fromOldest -> pendingFromNewest = total - 1 - fromOldest },
                    )
                }
            }
            }
        }
        if (stateHolder != null && resolver.scopeKey.isNotEmpty()) {
            stateHolder.SaveableStateProvider(resolver.scopeKey, photoGrid)
        } else {
            photoGrid()
        }
    }
}

@Composable
private fun LibraryScrollIndicator(
    state: androidx.compose.foundation.lazy.LazyListState,
    window: PhotoWindow,
    label: String,
    onDragging: (Boolean) -> Unit,
    onPosition: (Int) -> Unit,
) {
    if (window.loaded >= window.total && !state.canScrollForward && !state.canScrollBackward) return
    val shown by remember(state, window) {
        derivedStateOf {
            val info = state.layoutInfo.visibleItemsInfo
            val end = window.before((info.lastOrNull()?.index ?: 0) + 1)
            window.total - end to (end - window.before(info.firstOrNull()?.index ?: 0)).coerceAtLeast(0)
        }
    }
    PhotoScrollIndicator(window.total, shown.first, shown.second, label, onDragging, onPosition)
}

internal val LocalPhotoScrollDate = androidx.compose.runtime.compositionLocalOf<androidx.compose.runtime.MutableState<String>?> { null }

internal val LocalPhotoHeaderInset = androidx.compose.runtime.compositionLocalOf { PHOTO_HEADER_INSET }

internal val PHOTO_HEADER_INSET = 84.dp

internal object PhotoLibraryChrome {
    var underHeader by mutableStateOf(false)
    var dated by mutableStateOf(false)
    val overPhotos: Boolean get() = underHeader && !dated
}

internal val LocalPhotoScrollAway = androidx.compose.runtime.compositionLocalOf<androidx.compose.runtime.MutableState<Boolean>?> { null }

/** The row drawn at [y] in the list's own frame, asked of the layout itself so a scroll leaves nothing stale. */
internal fun LazyListLayoutInfo.itemAt(y: Float): Int? {
    val fromStart = viewportStartOffset + if (reverseLayout) viewportSize.height - y else y
    return visibleItemsInfo.firstOrNull { fromStart >= it.offset && fromStart < it.offset + it.size }?.index
}

private val HEADING_GAP = 22.dp

private fun LazyListLayoutInfo.topOf(key: Any): Float? =
    visibleItemsInfo.firstOrNull { it.key == key }?.let { (viewportEndOffset - it.offset - it.size).toFloat() }

internal fun LazyListLayoutInfo.reachesUnder(headerInset: Float): Boolean {
    val top = visibleItemsInfo.lastOrNull() ?: return false
    return viewportEndOffset - top.offset - top.size < headerInset - 1
}

private sealed class PhotoGridLayoutItem(val key: String) {
    abstract val date: String
    class Heading(key: String, val text: String, override val date: String, val note: Boolean = false) : PhotoGridLayoutItem(key)
    class Tiles(key: String, val row: SquareRow, override val date: String) : PhotoGridLayoutItem(key)
}

@Composable
internal fun PhotoZoomBar(
    zoom: RoomPhotoZoom,
    onSelect: (RoomPhotoZoom) -> Unit,
) {
    val selectedKey = when (zoom) {
        RoomPhotoZoom.ROOM_PHOTO_ZOOM_YEARS -> "years"
        RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS -> "months"
        else -> "all"
    }
    Box(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER, vertical = 4.dp)
            .testTag("photo-zoom-bar"),
        contentAlignment = Alignment.Center,
    ) {
        KitSegmented(
            options = listOf(
                "years" to KitWords.PHOTO_YEARS,
                "months" to KitWords.PHOTO_MONTHS,
                "all" to KitWords.PHOTO_ALL,
            ),
            selected = selectedKey,
            onSelect = { key ->
                val mapped = when (key) {
                    "years" -> RoomPhotoZoom.ROOM_PHOTO_ZOOM_YEARS
                    "months" -> RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS
                    else -> RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL
                }
                onSelect(mapped)
            },
        )
    }
}

internal enum class PickMark { None, Open, Chosen, Existing }

internal fun pickMark(selecting: Boolean, selected: Boolean, existing: Boolean): PickMark = when {
    existing -> PickMark.Existing
    !selecting -> PickMark.None
    selected -> PickMark.Chosen
    else -> PickMark.Open
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun PhotoTileCell(
    tile: RoomPhotoTile,
    paths: Map<String, String>,
    motion: PhotoMotion,
    thumbnails: LibraryThumbnails?,
    vaultTiles: LibraryThumbnails?,
    onTap: (String) -> Unit,
    onSelect: ((String) -> Unit)?,
    modifier: Modifier = Modifier,
    selecting: Boolean = false,
) {
    val ref = tile.thumb?.ref.orEmpty()
    val resolvedPath = remember(paths, ref) { derivedStateOf { paths[ref] } }.value
    val imagePath = remember(ref, resolvedPath) {
        ref.takeIf { it.isNotEmpty() && java.io.File(it).isAbsolute } ?: resolvedPath
    }
    val spoken = tile.a11y_label.ifEmpty { tile.thumb?.alt.orEmpty() }
    val mark = pickMark(selecting, tile.selected, tile.existing)
    val enabled = tile.selector_id.isNotEmpty() && !tile.existing

    Box(
        modifier
            .then(if (imagePath.isNullOrEmpty()) Modifier.background(Surface.fill) else Modifier)
            .combinedClickable(
                enabled = enabled,
                onLongClickLabel = KitWords.SELECT,
                onLongClick = if (enabled && onSelect != null && ref.isNotBlank()) {
                    { onSelect(ref) }
                } else null,
                onClick = { onTap(tile.selector_id) },
            )
            .testTag(tile.selector_id.ifEmpty { "photo-tile" })
            .semantics(mergeDescendants = true) {
                role = Role.Button
                selected = tile.selected
                if (spoken.isNotEmpty()) contentDescription = spoken
            },
        contentAlignment = Alignment.Center,
    ) {
        val tag = if (tile.kind == RoomPhotoTileKind.ROOM_PHOTO_TILE_KIND_VIDEO) {
            "photo-video-thumbnail"
        } else {
            "photo-image-thumbnail"
        }
        val movie = resolvedPath?.takeIf { it.startsWith("file://") }
        val poster = movie?.let { rememberStoredPoster(it, motion::beforeRead) }
        val fromLibrary = imagePath?.startsWith("content:") ?: (thumbnails?.peek(ref, LIBRARY_EDGE) != null)
        if (movie != null) {
            if (poster != null) PosterImage(poster, Modifier.testTag(tag))
            else CentraidIcon(iconKey = "Play", tint = Surface.meta, size = 24.dp)
        } else if (thumbnails != null && fromLibrary) {
            LibraryTile(thumbnails, ref, imagePath, LIBRARY_EDGE, Modifier.testTag(tag), motion::beforeRead)
        } else if (vaultTiles != null && resolvedPath?.startsWith("/") == true && shouldResolvePhotoReference(ref)) {
            LibraryTile(vaultTiles, ref, resolvedPath, TILE_IMAGE_MAX_DIMENSION, Modifier.testTag(tag), motion::beforeRead)
        } else if (!imagePath.isNullOrEmpty()) {
            ContentImage(imagePath, Modifier.testTag(tag), maxDimension = TILE_IMAGE_MAX_DIMENSION)
        } else {
            val icon = when (tile.kind) {
                RoomPhotoTileKind.ROOM_PHOTO_TILE_KIND_VIDEO -> "Play"
                RoomPhotoTileKind.ROOM_PHOTO_TILE_KIND_SCAN -> "FileText"
                else -> "Image"
            }
            CentraidIcon(iconKey = icon, tint = Surface.meta, size = 24.dp)
        }

        val duration = tile.duration_label.ifEmpty { poster?.duration.orEmpty() }
        if (tile.kind == RoomPhotoTileKind.ROOM_PHOTO_TILE_KIND_VIDEO && duration.isNotEmpty()) {
            val pictured = if (movie != null) poster != null else fromLibrary || !imagePath.isNullOrEmpty()
            Box(
                Modifier
                    .align(Alignment.BottomEnd)
                    .padding(start = 6.dp, top = 6.dp, bottom = 6.dp, end = if (tile.original_coming) 36.dp else 6.dp),
            ) {
                Text(
                    duration,
                    style = kitTextStyle(KitType.Badge).copy(
                        fontWeight = FontWeight.SemiBold,
                        shadow = Shadow(Color.Black.copy(alpha = 0.5f), Offset(0f, 2f), 6f).takeIf { pictured },
                    ),
                    color = if (pictured) Color.White else Surface.meta,
                    maxLines = 1,
                )
            }
        }

        if (tile.badge.isNotEmpty()) {
            Box(
                Modifier
                    .align(Alignment.BottomEnd)
                    .padding(4.dp)
                    .background(Surface.card, CircleShape)
                    .padding(horizontal = 6.dp, vertical = 2.dp),
            ) {
                Text(
                    tile.badge,
                    style = kitTextStyle(KitType.Badge).copy(fontWeight = FontWeight.SemiBold),
                    color = Surface.ink,
                    maxLines = 1,
                )
            }
        }

        if (tile.starred) {
            Box(
                Modifier
                    .align(Alignment.BottomStart)
                    .padding(6.dp)
                    .testTag("${tile.selector_id}-starred"),
            ) {
                CentraidIcon("Star", tint = Color.Black.copy(alpha = 0.4f), size = 14.dp, solid = true, modifier = Modifier.offset(y = 1.dp))
                CentraidIcon("Star", tint = Color.White, size = 14.dp, solid = true)
            }
        }

        if (tile.original_coming) {
            Box(
                Modifier
                    .align(Alignment.BottomEnd)
                    .padding(6.dp)
                    .size(22.dp)
                    .clip(CircleShape)
                    .background(Surface.card.copy(alpha = 0.8f))
                    .testTag("${tile.selector_id}-original-coming"),
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon("ArrowDown", tint = Surface.ink, size = 12.dp)
            }
        }

        if (mark == PickMark.Existing) {
            Box(Modifier.matchParentSize().background(Surface.page.copy(alpha = 0.55f)).testTag("${tile.selector_id}-existing"))
            Box(
                Modifier
                    .align(Alignment.TopEnd)
                    .padding(6.dp)
                    .size(22.dp)
                    .clip(CircleShape)
                    .background(Color.White),
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon("Check", tint = Surface.meta, size = 13.dp)
            }
        }
        if (mark == PickMark.Chosen) {
            Box(Modifier.matchParentSize().border(4.dp, appAccent("photos").fill).testTag("${tile.selector_id}-frame"))
        }
        if (mark == PickMark.Open) {
            Box(
                Modifier
                    .align(Alignment.TopEnd)
                    .padding(6.dp)
                    .size(22.dp)
                    .border(2.dp, Color.White, CircleShape),
            )
        }
        if (tile.selected) {
            Box(
                Modifier
                    .align(Alignment.TopEnd)
                    .padding(6.dp)
                    .size(22.dp)
                    .clip(CircleShape)
                    .background(appAccent("photos").fill)
                    .border(1.5.dp, Color.White, CircleShape)
                    .testTag("${tile.selector_id}-selected"),
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon("Check", tint = appAccent("photos").onFill, size = 13.dp)
            }
        }
    }
}

/** The viewer with its controls hidden is black to the screen's edges: the activity paints the bars to match. */
internal object PhotoViewerChrome {
    var hidden by mutableStateOf(false)

    fun barsHidden(chromeHidden: Boolean, detailsOpen: Boolean, slideshow: Boolean): Boolean =
        chromeHidden && !detailsOpen && !slideshow

    fun showsStrip(chromeHidden: Boolean, detailsOpen: Boolean, slideshow: Boolean, neighbours: Int): Boolean =
        !slideshow && !chromeHidden && !detailsOpen && neighbours > 1
}

@Composable
private fun PhotoViewerCanvas(
    viewer: RoomPhotoViewer,
    resolvedPaths: Map<String, String>,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
    modifier: Modifier = Modifier,
) {
    val viewerSelectorId = viewer.tile_selector_id.ifEmpty { "photo_grid" }
    val detailsOpen = viewer.details_open && viewer.info != null
    var menuOpen by remember(viewerSelectorId) { mutableStateOf(false) }
    var scale by remember(viewerSelectorId, viewer.index) { mutableFloatStateOf(1f) }
    var pan by remember(viewerSelectorId, viewer.index) { mutableStateOf(Offset.Zero) }
    var pull by remember(viewerSelectorId, viewer.index) { mutableFloatStateOf(0f) }
    var chromeHidden by remember(viewerSelectorId) { mutableStateOf(false) }
    LaunchedEffect(detailsOpen) { if (detailsOpen) chromeHidden = false }
    val barsHidden = PhotoViewerChrome.barsHidden(chromeHidden, detailsOpen, viewer.slideshow)
    SideEffect { PhotoViewerChrome.hidden = barsHidden }
    DisposableEffect(Unit) { onDispose { PhotoViewerChrome.hidden = false } }

    val pageTo: (Int) -> Unit = { target ->
        if (viewer.count > 0 && target in 0 until viewer.count && target != viewer.index) {
            onCanvas(
                RoomCanvasEvent(
                    selector_id = viewerSelectorId,
                    photo_page = RoomPhotoPaged(index = target),
                ),
            )
        }
    }

    var held by remember(viewerSelectorId) { mutableStateOf(false) }
    if (viewer.slideshow && viewer.count > 1 && !held) {
        val lifecycle = LocalLifecycleOwner.current.lifecycle
        val advance by rememberUpdatedState(pageTo)
        LaunchedEffect(lifecycle, viewerSelectorId, viewer.index, viewer.count, viewer.slideshow_interval_ms) {
            lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
                viewer.runSlideshow { advance(it) }
            }
        }
    }

    val toggleDetails: () -> Unit = { viewer.current?.let { onTap(it.selector_id) } }

    // The details are read on the page's own ground, so the black stage never sits behind them.
    val ground = if (viewer.slideshow) centraidColor("stage") else if (chromeHidden && !detailsOpen) Color.Black else Surface.page
    val current = viewer.current
    val ref = current?.thumb?.ref.orEmpty()
    val imagePath = remember(ref, resolvedPaths[ref]) {
        ref.takeIf { it.isNotEmpty() && java.io.File(it).isAbsolute } ?: resolvedPaths[ref]
    }
    val mediaTint = resolveCanvasHueColor(current?.thumb?.hue_key.orEmpty(), Surface.fill)
    val resolver = LocalRoomPhotoContentResolver.current
    var videoPath by remember(resolver.scopeKey, ref) { mutableStateOf<String?>(null) }
    LaunchedEffect(resolver.scopeKey, ref) {
        if (current?.kind == RoomMediaKind.ROOM_MEDIA_KIND_VIDEO && ref.isNotEmpty() && resolver.scopeKey.isNotEmpty()) {
            videoPath = resolver.resolveVideo(ref)
        }
    }
    val video = videoPath?.let { resolver.videoPlayback(it) }
    val live = viewer.live.takeIf { !viewer.slideshow }
    val clip = rememberLivePhoto(live, ref, resolver.livePhotoPlace)
    val showTransport = video != null && !video.failed && !viewer.slideshow && (!chromeHidden || detailsOpen)

    val density = LocalDensity.current
    var barFoot by remember { mutableStateOf(0.dp) }
    var screen by remember { mutableStateOf(IntSize.Zero) }
    val photoShape = (current?.aspect_milli ?: 0).takeIf { it > 0 }?.let { it / 1000f } ?: 1f
    val toolbarHeight = LocalPageToolbarHeight.current
    DisposableEffect(toolbarHeight) { onDispose { toolbarHeight.intValue = 0 } }

    Box(
        modifier
            .fillMaxSize()
            .graphicsLayer {
                translationY = pull
                alpha = 1f - (pull / 1500f).coerceAtMost(0.4f)
            }
            .background(ground)
            .onSizeChanged { screen = it }
            .testTag(if (viewer.slideshow) "photo-viewer-slideshow" else "photo-viewer"),
    ) {
        Box(
            Modifier
                .then(
                    if (detailsOpen) {
                        Modifier.padding(top = barFoot).fillMaxWidth().height(STAGE_OVER_INFO).clipToBounds()
                    } else {
                        Modifier.fillMaxSize()
                    },
                )
                .pointerInput(viewerSelectorId, viewer.index) {
                    detectTapGestures(
                        onTap = { if (viewer.slideshow) held = !held else if (!detailsOpen) chromeHidden = !chromeHidden },
                        onDoubleTap = {
                            if (scale > 1.05f) {
                                scale = 1f
                                pan = Offset.Zero
                            } else {
                                scale = 2.2f
                            }
                        },
                    )
                }
                .transformable(
                    state = rememberTransformableState { zoomChange, panChange, _ ->
                        scale = (scale * zoomChange).coerceIn(1f, 4f)
                        pan = if (scale > 1.02f) pan + panChange else Offset.Zero
                    },
                    canPan = { scale > 1.02f },
                )
                .pointerInput(viewerSelectorId, viewer.index, viewer.count) {
                    var dragX = 0f
                    detectHorizontalDragGestures(
                        onDragStart = { dragX = 0f },
                        onDragEnd = {
                            if (scale <= 1.02f) {
                                if (dragX < -80f) pageTo(viewer.index + 1)
                                else if (dragX > 80f) pageTo(viewer.index - 1)
                            }
                            dragX = 0f
                        },
                        onHorizontalDrag = { _, delta -> dragX += delta },
                    )
                }
                .pointerInput(viewerSelectorId, detailsOpen, viewer.info != null, viewer.slideshow) {
                    if (viewer.slideshow) return@pointerInput
                    var dragY = 0f
                    detectVerticalDragGestures(
                        onDragStart = { dragY = 0f },
                        onDragEnd = {
                            val pulled = pull
                            pull = 0f
                            if (viewer.info != null) {
                                if (dragY < -70f && !detailsOpen) toggleDetails()
                                else if (dragY > 70f && detailsOpen) toggleDetails()
                            }
                            if (pulled > PHOTO_DISMISS_PULL_PX && !detailsOpen &&
                                viewer.close_selector_id.isNotEmpty() && scale <= 1.02f
                            ) {
                                onTap(viewer.close_selector_id)
                            }
                            dragY = 0f
                        },
                        onDragCancel = { pull = 0f },
                        onVerticalDrag = { _, delta ->
                            dragY += delta
                            if (!detailsOpen && scale <= 1.02f) pull = dragY.coerceAtLeast(0f)
                        },
                    )
                }
                .then(if (clip != null && clip.ready && !detailsOpen) Modifier.holdToPlay(clip) else Modifier)
                .semantics {
                    if (viewer.slideshow) {
                        onClick(if (held) KitWords.PLAY else KitWords.PAUSE) {
                            held = !held
                            true
                        }
                    }
                }
                .testTag("photo-viewer-stage"),
            contentAlignment = Alignment.Center,
        ) {
            Box(
                Modifier
                    .fillMaxSize()
                    .graphicsLayer(
                        scaleX = scale,
                        scaleY = scale,
                        translationX = pan.x,
                        translationY = pan.y,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                if (video?.failed == true) {
                    KitText(
                        KitWords.VIEWER_UNREADABLE,
                        KitType.Row,
                        Surface.ink,
                        Modifier.overPhoto(RoundedCornerShape(16.dp)).padding(KitGeometry.CARD_INSET).testTag("photo-video-error"),
                    )
                } else if (video != null) {
                    VideoStage(video)
                } else if (imagePath != null && !imagePath.startsWith("file://")) {
                    ContentImage(imagePath, fit = true, revision = resolver.thumbnails)
                } else {
                    val icon = when (current?.kind) {
                        RoomMediaKind.ROOM_MEDIA_KIND_VIDEO -> "Play"
                        RoomMediaKind.ROOM_MEDIA_KIND_SCAN, RoomMediaKind.ROOM_MEDIA_KIND_FILE -> "FileText"
                        else -> "Image"
                    }
                    CentraidIcon(iconKey = icon, tint = mediaTint, size = 48.dp)
                }
                if (clip != null) LivePhotoStage(clip, Modifier.aspectRatio(photoShape))
            }

            if (viewer.slideshow && held) PlayKey("photo-slideshow-play") { held = false }
        }

        Column(Modifier.fillMaxSize()) {
            if (viewer.slideshow) {
                Box(
                    Modifier
                        .fillMaxWidth()
                        .statusBarsPadding()
                        .padding(horizontal = KitGeometry.GUTTER, vertical = 12.dp)
                        .heightIn(min = KitGeometry.ROW_MIN),
                    contentAlignment = Alignment.Center,
                ) {
                    if (viewer.count > 0) {
                        KitText("${viewer.index + 1} / ${viewer.count}", KitType.Meta, Color.White)
                    }
                    Row(Modifier.align(Alignment.CenterEnd), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (viewer.index > 0) {
                            StageKey("ChevronLeft", KitWords.PHOTO_PREVIOUS, onClick = { pageTo(viewer.index - 1) })
                        }
                        if (viewer.count > 0 && viewer.index + 1 < viewer.count) {
                            StageKey("ChevronRight", KitWords.PHOTO_NEXT, onClick = { pageTo(viewer.index + 1) })
                        }
                    }
                }
            } else {
                if (viewer.title.isNotEmpty() && !chromeHidden) {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .onSizeChanged { barFoot = with(density) { it.height.toDp() } }
                            .statusBarsPadding()
                            .padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)
                            .testTag("photo-viewer-bar"),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        HeaderKey(
                            iconKey = "ChevronLeft",
                            label = KitWords.BACK,
                            testTag = viewer.close_selector_id.ifEmpty { "photo-viewer-close" },
                            onPress = { onTap(viewer.close_selector_id) },
                        )
                        Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                            if (!detailsOpen) Column(
                                Modifier
                                    .bandGround(RoundedCornerShape(24.dp))
                                    .padding(horizontal = 16.dp, vertical = 6.dp)
                                    .testTag("photo-viewer-date"),
                                horizontalAlignment = Alignment.CenterHorizontally,
                            ) {
                                Text(
                                    viewer.title,
                                    style = kitTextStyle(KitType.Key),
                                    color = Surface.ink,
                                    textAlign = TextAlign.Center,
                                    maxLines = 2,
                                    modifier = Modifier.semantics { heading() },
                                )
                                if (viewer.subtitle.isNotEmpty()) {
                                    KitText(viewer.subtitle, KitType.Meta, Surface.meta, maxLines = 1)
                                }
                            }
                        }
                        val menu = viewer.menu
                        if (menu != null) {
                            Box {
                                HeaderKey(
                                    iconKey = "MoreHoriz",
                                    label = KitWords.BAND_MORE,
                                    testTag = menu.selector_id.ifEmpty { "photo-viewer-menu" },
                                    onPress = { menuOpen = true },
                                )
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
                        } else {
                            Spacer(Modifier.width(KitGeometry.HEADER_KEY))
                        }
                    }
                }
            }

            if (live != null && !chromeHidden && !detailsOpen) {
                // On the photo's own top edge, or under the bar when the photo reaches behind it.
                val photoTop = with(density) { ((screen.height - minOf(screen.height.toFloat(), screen.width / photoShape)) / 2f).toDp() }
                LivePhotoBar(live, clip?.ready == true, onTap, Modifier.padding(top = (photoTop + 8.dp - barFoot).coerceAtLeast(0.dp)))
            }
            Spacer(if (detailsOpen) Modifier.height(STAGE_OVER_INFO) else Modifier.weight(1f))
            Column(
                if (detailsOpen) {
                    Modifier.weight(1f).padding(top = 10.dp)
                } else {
                    Modifier
                        .fillMaxWidth()
                        .navigationFootPadding()
                        .onSizeChanged { toolbarHeight.intValue = it.height }
                        .bandFloor()
                },
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (video != null && showTransport) {
                    MediaTransport(video, "photo-video", modifier = if (detailsOpen) Modifier else Modifier.overPhoto(CircleShape))
                } else if (!detailsOpen && !viewer.slideshow && !chromeHidden && !current?.duration_label.isNullOrEmpty()) {
                    KitText(
                        current.duration_label,
                        KitType.Badge,
                        Surface.ink,
                        Modifier.align(Alignment.End).overPhoto(CircleShape).padding(horizontal = 10.dp, vertical = 4.dp),
                    )
                }
                if (PhotoViewerChrome.showsStrip(chromeHidden, detailsOpen, viewer.slideshow, viewer.strip.size)) {
                    PhotoStrip(
                        items = viewer.strip,
                        resolvedPaths = resolvedPaths,
                        onPage = pageTo,
                    )
                }
                if (viewer.slideshow) {
                    if (current != null && current.caption.isNotEmpty()) {
                        KitText(
                            text = current.caption,
                            rung = KitType.Meta,
                            color = Color.White.copy(alpha = 0.85f),
                            modifier = Modifier.padding(horizontal = KitGeometry.GUTTER),
                        )
                    }
                } else if (detailsOpen || !chromeHidden) {
                    if (live != null && clip?.ready == true && !detailsOpen && live.hold_hint.isNotEmpty()) {
                        KitText(
                            live.hold_hint,
                            KitType.Meta,
                            Surface.meta,
                            Modifier
                                .align(Alignment.CenterHorizontally)
                                .bandGround(CircleShape)
                                .padding(horizontal = 14.dp, vertical = 6.dp)
                                .semantics { hideFromAccessibility() },
                            textAlign = TextAlign.Center,
                        )
                    }
                    PhotoViewerNotes(viewer, detailsOpen, onTap)
                }
                if (detailsOpen) {
                    Box(Modifier.weight(1f)) {
                        CompositionLocalProvider(LocalCanvasFoot provides TOOLBAR_KEY + TOOLBAR_GAP) {
                            Column(Modifier.fillMaxSize()) {
                                FillScroll { PhotoViewerInfoPanel(viewer, onTap, onChange, onCanvas) }
                            }
                        }
                        Box(
                            Modifier
                                .align(Alignment.BottomCenter)
                                .background(ground)
                                .navigationFootPadding()
                                .onSizeChanged { toolbarHeight.intValue = it.height }
                                .bandFloor(),
                        ) {
                            PhotoViewerToolbar(viewer.toolbar, onTap)
                        }
                    }
                } else if (!viewer.slideshow && !chromeHidden) {
                    PhotoViewerToolbar(viewer.toolbar, onTap)
                }
            }
        }
    }
}

/** What the photo says of itself above its keys: the caption, and that its original is elsewhere. */
@Composable
private fun PhotoViewerNotes(viewer: RoomPhotoViewer, detailsOpen: Boolean, onTap: (String) -> Unit) {
    val caption = viewer.current?.caption.orEmpty().takeIf { !detailsOpen }.orEmpty()
    val live = viewer.live
    if (caption.isEmpty() && viewer.original_note.isEmpty() && viewer.original_error.isEmpty() && live?.note.isNullOrEmpty()) return
    Column(
        if (detailsOpen) {
            Modifier.padding(horizontal = KitGeometry.GUTTER)
        } else {
            Modifier.fillMaxWidth().overPhoto(RoundedCornerShape(16.dp)).padding(horizontal = KitGeometry.CARD_INSET, vertical = 10.dp)
        },
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (caption.isNotEmpty()) KitText(caption, KitType.Meta, Surface.ink)
        if (viewer.original_note.isNotEmpty()) AwayNote(viewer.original_note, viewer.original_load, onTap)
        if (viewer.original_error.isNotEmpty()) {
            KitText(viewer.original_error, KitType.Meta, StateColor.Red.text, Modifier.testTag("photo-viewer-original-error"))
        }
        if (live != null && live.note.isNotEmpty()) AwayNote(live.note, live.get_, onTap)
        if (live != null && live.error.isNotEmpty()) KitText(live.error, KitType.Meta, StateColor.Red.text)
    }
}

/** What is not on this phone, with the key that brings it. */
@Composable
private fun AwayNote(note: String, get: RoomAction?, onTap: (String) -> Unit) {
    Row(
        Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        KitText(note, KitType.Meta, Surface.meta, Modifier.weight(1f))
        get?.let {
            Text(
                it.label,
                style = kitTextStyle(KitType.Meta).copy(fontWeight = FontWeight.SemiBold),
                color = Surface.ink,
                modifier = Modifier
                    .clickable { onTap(it.selector_id) }
                    .padding(vertical = 14.dp)
                    .testTag(it.selector_id),
            )
        }
    }
}

/** A plate over a photo: the card's own colour, so that words read on any picture. */
@Composable
private fun Modifier.overPhoto(shape: Shape): Modifier = padding(horizontal = KitGeometry.GUTTER).bandGround(shape)

/**
 * THE TOOLBAR IN THREE GROUPS: the first verb alone in a circle at the leading edge, the ones
 * between in one pill, the last alone in a circle at the trailing edge.
 */
@Composable
private fun PhotoViewerToolbar(verbs: List<RoomPhotoVerb>, onTap: (String) -> Unit) {
    val middle = if (verbs.size > 2) verbs.subList(1, verbs.size - 1) else emptyList()
    Row(
        Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        verbs.firstOrNull()?.let { ToolbarKey(it, onTap, Modifier.bandGround(CircleShape)) }
        if (middle.isNotEmpty()) {
            Row(
                Modifier.bandGround(CircleShape).padding(horizontal = 8.dp).testTag("photo-viewer-toolbar-pill"),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                middle.forEach { ToolbarKey(it, onTap) }
            }
        }
        if (verbs.size > 1) {
            ToolbarKey(verbs.last(), onTap, Modifier.bandGround(CircleShape))
        }
    }
}

private val STAGE_OVER_INFO = 240.dp
private val TOOLBAR_KEY = 52.dp
private val TOOLBAR_GAP = 24.dp

@Composable
private fun ToolbarKey(verb: RoomPhotoVerb, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    val action = verb.action ?: return
    val tint = when {
        !action.enabled -> centraidColor("textDisabled")
        action.destructive -> StateColor.Red.text
        verb.on -> appAccent("photos").text
        else -> Surface.ink
    }
    Box(
        modifier
            .size(TOOLBAR_KEY)
            .clip(CircleShape)
            .clickable(enabled = action.enabled) { onTap(action.selector_id) }
            .semantics {
                contentDescription = action.label
                selected = verb.on
            }
            .testTag(action.selector_id),
        contentAlignment = Alignment.Center,
    ) {
        CentraidIcon(iconKey = action.icon, tint = tint, size = 22.dp, solid = verb.on && action.icon == "Star")
    }
}

internal data class SquareRow(
    val sideDp: Float,
    val tiles: List<RoomPhotoTile>,
)

/** Equal squares: the zoom level only changes how many fit across. */
internal fun photoGridColumns(zoom: RoomPhotoZoom): Int = when (zoom) {
    RoomPhotoZoom.ROOM_PHOTO_ZOOM_YEARS -> 7
    RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS -> 5
    else -> 4
}

/**
 * One continuous run of rows, every one full but one. A Library taller than [fillsFrom], which opens at
 * its foot, has the partial row at the top, where the oldest are; every other run has it last.
 */
internal fun packFlowRows(
    tiles: List<RoomPhotoTile>,
    containerWidthDp: Float,
    columns: Int,
    gapDp: Float,
    fillsFrom: Float?,
): List<SquareRow> {
    if (tiles.isEmpty() || containerWidthDp <= 0f) return emptyList()
    val side = kotlin.math.floor((containerWidthDp - gapDp * (columns - 1)) / columns)
    val lines = (tiles.size + columns - 1) / columns
    val lead = if (fillsFrom != null && lines * (side + gapDp) > fillsFrom) tiles.size % columns else 0
    val head = if (lead > 0) listOf(tiles.take(lead)) else emptyList()
    return (head + tiles.drop(lead).chunked(columns)).map { SquareRow(sideDp = side, tiles = it) }
}

internal fun packSquareRows(
    tiles: List<RoomPhotoTile>,
    containerWidthDp: Float,
    columns: Int,
    gapDp: Float,
): List<SquareRow> {
    if (tiles.isEmpty() || containerWidthDp <= 0f) return emptyList()
    val side = kotlin.math.floor((containerWidthDp - gapDp * (columns - 1)) / columns)
    return tiles.chunked(columns).map { SquareRow(sideDp = side, tiles = it) }
}
