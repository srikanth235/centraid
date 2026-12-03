package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.saveable.SaveableStateHolder
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomMediaKind
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoPaged
import centraid.core.v1.RoomPhotoTile
import centraid.core.v1.RoomPhotoTileKind
import centraid.core.v1.RoomPhotoViewer
import centraid.core.v1.RoomPhotoZoom
import androidx.compose.material3.Text
import androidx.compose.ui.text.font.FontWeight
import dev.centraid.android.kit.kitTextStyle
import centraid.core.v1.RoomPhotoZoomed
import centraid.core.v1.RoomShown
import centraid.core.v1.RoomTransition
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.ContentImage
import dev.centraid.android.kit.IconKey
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitLink
import dev.centraid.android.kit.KitSegmented
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.KitWords
import dev.centraid.android.kit.StageKey
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import dev.centraid.android.kit.kitCard
import dev.centraid.android.theme.centraidColor
import dev.centraid.design.CentraidScale
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map

private val GRID_GAP = 2.dp

internal data class RoomPhotoContentResolver(
    val scopeKey: String,
    val resolve: suspend (List<String>) -> Map<String, String>,
)

internal val LocalRoomPhotoContentResolver = staticCompositionLocalOf {
    RoomPhotoContentResolver("", { emptyMap() })
}

/** The file a room's thumb names, resolved through the room's content door; null until it comes. */
@Composable
internal fun rememberResolvedPath(ref: String?): String? {
    val resolver = LocalRoomPhotoContentResolver.current
    val wanted = ref?.takeIf(::shouldResolvePhotoReference)
    var path by remember(resolver.scopeKey, wanted) { mutableStateOf<String?>(null) }
    LaunchedEffect(resolver.scopeKey, wanted) {
        if (resolver.scopeKey.isNotEmpty() && wanted != null) path = resolver.resolve(listOf(wanted))[wanted]
    }
    return path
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
        }.distinct()
    }
    var resolvedPaths by remember(resolver.scopeKey) { mutableStateOf<Map<String, String>>(emptyMap()) }
    LaunchedEffect(resolver.scopeKey, refs) {
        resolvedPaths = resolvedPaths.filterKeys(refs.toHashSet()::contains)
    }

    if (viewer != null) {
        val currentRef = viewer.current?.thumb?.ref.orEmpty()
        LaunchedEffect(resolver.scopeKey, currentRef) {
            if (resolver.scopeKey.isNotEmpty() && shouldResolvePhotoReference(currentRef)) {
                val resolved = resolver.resolve(listOf(currentRef))
                if (currentRef in refs) resolvedPaths = resolvedPaths + resolved.filterKeys { it == currentRef }
            }
        }
        PhotoViewerCanvas(
            viewer = viewer,
            resolvedPaths = resolvedPaths,
            onTap = onTap,
            onChange = onChange,
            onCanvas = onCanvas,
            modifier = modifier,
        )
        return
    }

    val targetRowHeight = when (grid.zoom) {
        RoomPhotoZoom.ROOM_PHOTO_ZOOM_YEARS -> 84.dp
        RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS -> 112.dp
        else -> 140.dp
    }

    BoxWithConstraints(
        modifier.fillMaxWidth().testTag("canvas-photo-grid"),
    ) {
        val rows = remember(grid.sections, maxWidth, targetRowHeight) {
            grid.sections.flatMapIndexed { sectionIndex, section ->
                buildList {
                    if (section.heading.isNotEmpty()) {
                        add(PhotoGridLayoutItem.Heading("photo-section-$sectionIndex", section.heading))
                    }
                    if (section.day.isNotEmpty()) {
                        add(PhotoGridLayoutItem.Day("photo-section-$sectionIndex-day", section.day))
                    }
                    packJustifiedRows(
                        tiles = section.tiles,
                        containerWidthDp = maxWidth.value,
                        targetRowHeightDp = targetRowHeight.value,
                        gapDp = GRID_GAP.value,
                    ).forEachIndexed { rowIndex, row ->
                        add(PhotoGridLayoutItem.Tiles("photo-section-$sectionIndex-row-$rowIndex", row))
                    }
                }
            }
        }
        val photoGrid: @Composable () -> Unit = {
            val state = rememberLazyListState()
            LaunchedEffect(resolver.scopeKey, state, rows) {
                snapshotFlow { state.layoutInfo.visibleItemsInfo.map { it.key.toString() } }
                .distinctUntilChanged()
                .map { visibleKeys ->
                    val visible = visibleKeys.toHashSet()
                    rows.asSequence()
                        .filterIsInstance<PhotoGridLayoutItem.Tiles>()
                        .filter { it.key in visible }
                        .flatMap { it.row.cells.asSequence() }
                        .mapNotNull { it.tile.thumb?.ref?.takeIf(::shouldResolvePhotoReference) }
                        .distinct()
                        .toList()
                }
                .distinctUntilChanged()
                .collect { visibleRefs ->
                    if (resolver.scopeKey.isEmpty()) return@collect
                    val missing = visibleRefs.filterNot(resolvedPaths::containsKey)
                    if (missing.isNotEmpty()) {
                        val resolved = resolver.resolve(missing)
                        resolvedPaths = resolvedPaths + resolved.filterKeys { it in missing }
                    }
                }
            }
            val footerHeight = (if (grid.next_page_selector_id.isNotEmpty()) 60.dp else 0.dp) + 60.dp
            val estimatedContentHeight = (rows.sumOf { item ->
            when (item) {
                is PhotoGridLayoutItem.Heading -> 46.0
                is PhotoGridLayoutItem.Day -> 34.0
                is PhotoGridLayoutItem.Tiles -> item.row.heightDp.toDouble() + GRID_GAP.value.toDouble()
            }
            }.dp + footerHeight + 32.dp).coerceAtLeast(120.dp)
            val viewportHeight = LocalConfiguration.current.screenHeightDp.dp
            Box(Modifier.fillMaxWidth()) {
            LazyColumn(
            state = state,
            modifier = Modifier
                .fillMaxWidth()
                .height(estimatedContentHeight.coerceAtMost(viewportHeight))
                .testTag("photo-grid-lazy-list"),
            verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
            items(rows, key = PhotoGridLayoutItem::key) { item ->
                when (item) {
                    is PhotoGridLayoutItem.Heading -> KitText(
                        text = item.text,
                        rung = KitType.Section,
                        color = Surface.ink,
                        maxLines = 1,
                        modifier = Modifier
                            .padding(start = KitGeometry.GUTTER, end = KitGeometry.GUTTER, top = 12.dp)
                            .semantics { heading() },
                    )
                    is PhotoGridLayoutItem.Day -> Text(
                        text = item.text,
                        style = kitTextStyle(KitType.Meta).copy(fontWeight = FontWeight.SemiBold),
                        color = Surface.meta,
                        modifier = Modifier.padding(horizontal = KitGeometry.GUTTER).semantics { heading() },
                    )
                    is PhotoGridLayoutItem.Tiles -> Row(
                        Modifier.fillMaxWidth().height(item.row.heightDp.dp),
                        horizontalArrangement = Arrangement.spacedBy(GRID_GAP),
                    ) {
                        item.row.cells.forEach { cell ->
                            PhotoTileCell(
                                tile = cell.tile,
                                resolvedPaths = resolvedPaths,
                                onTap = onTap,
                                modifier = Modifier.width(cell.widthDp.dp).height(item.row.heightDp.dp),
                            )
                        }
                    }
                }
            }
            if (grid.next_page_selector_id.isNotEmpty()) {
                item(key = "photo-more") {
                    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                        KitLink(
                            label = KitWords.SHOW_MORE,
                            onClick = { onTap(grid.next_page_selector_id) },
                            modifier = Modifier.testTag(grid.next_page_selector_id),
                        )
                    }
                }
            }
            }
            if (grid.zoom != RoomPhotoZoom.ROOM_PHOTO_ZOOM_UNSPECIFIED) {
                Box(Modifier.matchParentSize().padding(bottom = 12.dp), contentAlignment = Alignment.BottomCenter) {
                    PhotoZoomBar(
                        zoom = grid.zoom,
                        onSelect = { chosen ->
                            if (chosen != grid.zoom) {
                                onCanvas(
                                    RoomCanvasEvent(
                                        selector_id = "photo-grid-zoom",
                                        photo_zoom = RoomPhotoZoomed(zoom = chosen),
                                    ),
                                )
                            }
                        },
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

private sealed class PhotoGridLayoutItem(val key: String) {
    class Heading(key: String, val text: String) : PhotoGridLayoutItem(key)
    class Day(key: String, val text: String) : PhotoGridLayoutItem(key)
    class Tiles(key: String, val row: JustifiedRow) : PhotoGridLayoutItem(key)
}

@Composable
private fun PhotoZoomBar(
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

@Composable
private fun PhotoTileCell(
    tile: RoomPhotoTile,
    resolvedPaths: Map<String, String>,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val accent = appAccent("photos")
    val tint = resolveCanvasHueColor(tile.thumb?.hue_key.orEmpty(), Surface.fill)
    val ref = tile.thumb?.ref.orEmpty()
    val imagePath = remember(ref, resolvedPaths[ref]) {
        ref.takeIf { it.isNotEmpty() && java.io.File(it).isAbsolute } ?: resolvedPaths[ref]
    }
    val scrim = centraidColor("stage").copy(alpha = 0.72f)
    val spoken = tile.a11y_label.ifEmpty { tile.thumb?.alt.orEmpty() }

    Box(
        modifier
            .background(tint.copy(alpha = 0.28f))
            .clickable(enabled = tile.selector_id.isNotEmpty()) { onTap(tile.selector_id) }
            .testTag(tile.selector_id.ifEmpty { "photo-tile" })
            .semantics(mergeDescendants = true) {
                role = Role.Button
                selected = tile.selected
                if (spoken.isNotEmpty()) contentDescription = spoken
            },
        contentAlignment = Alignment.Center,
    ) {
        if (imagePath != null) {
            ContentImage(imagePath)
        } else {
            val icon = when (tile.kind) {
                RoomPhotoTileKind.ROOM_PHOTO_TILE_KIND_VIDEO -> "Play"
                RoomPhotoTileKind.ROOM_PHOTO_TILE_KIND_SCAN -> "FileText"
                else -> "Image"
            }
            CentraidIcon(iconKey = icon, tint = tint, size = 24.dp)
        }

        if (tile.kind == RoomPhotoTileKind.ROOM_PHOTO_TILE_KIND_VIDEO && tile.duration_label.isNotEmpty()) {
            Box(
                Modifier
                    .align(Alignment.BottomEnd)
                    .padding(6.dp)
                    .clip(RoundedCornerShape(6.dp))
                    .background(scrim)
                    .padding(horizontal = 6.dp, vertical = 2.dp),
            ) {
                KitText(tile.duration_label, KitType.Badge, Color.White)
            }
        }

        if (tile.starred) {
            Box(
                Modifier
                    .align(Alignment.BottomStart)
                    .padding(6.dp)
                    .size(22.dp)
                    .clip(CircleShape)
                    .background(scrim)
                    .testTag("${tile.selector_id}-starred"),
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon("Star", tint = Color.White, size = 12.dp, solid = true)
            }
        }

        if (tile.selected) {
            Box(
                Modifier
                    .align(Alignment.TopEnd)
                    .padding(6.dp)
                    .size(24.dp)
                    .clip(CircleShape)
                    .background(accent.fill)
                    .border(1.5.dp, Color.White, CircleShape)
                    .testTag("${tile.selector_id}-selected"),
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon("Check", tint = Color.White, size = 13.dp)
            }
        }
    }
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
    var detailsOpen by remember(viewerSelectorId, viewer.details_open) { mutableStateOf(viewer.details_open) }
    var menuOpen by remember(viewerSelectorId) { mutableStateOf(false) }
    var scale by remember(viewerSelectorId, viewer.index) { mutableFloatStateOf(1f) }
    var pan by remember(viewerSelectorId, viewer.index) { mutableStateOf(Offset.Zero) }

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

    val ground = if (viewer.slideshow) centraidColor("stage") else Surface.page
    val fg = if (viewer.slideshow) Color.White else Surface.ink
    val current = viewer.current
    val ratio = ((current?.aspect_milli?.takeIf { it > 0 } ?: 1333) / 1000f).coerceIn(0.6f, 2.2f)
    val ref = current?.thumb?.ref.orEmpty()
    val imagePath = remember(ref, resolvedPaths[ref]) {
        ref.takeIf { it.isNotEmpty() && java.io.File(it).isAbsolute } ?: resolvedPaths[ref]
    }
    val mediaTint = resolveCanvasHueColor(current?.thumb?.hue_key.orEmpty(), Surface.fill)

    Column(
        modifier
            .fillMaxWidth()
            .background(ground)
            .testTag(if (viewer.slideshow) "photo-viewer-slideshow" else "photo-viewer"),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (viewer.slideshow) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                if (viewer.count > 0) {
                    KitText("${viewer.index + 1} / ${viewer.count}", KitType.Meta, Color.White)
                } else {
                    Spacer(Modifier.width(1.dp))
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (viewer.index > 0) {
                        StageKey("ChevronLeft", KitWords.PHOTO_PREVIOUS, onClick = { pageTo(viewer.index - 1) })
                    }
                    if (viewer.count > 0 && viewer.index + 1 < viewer.count) {
                        StageKey("ChevronRight", KitWords.PHOTO_NEXT, onClick = { pageTo(viewer.index + 1) })
                    }
                }
            }
        } else {
            if (viewer.title.isNotEmpty()) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)
                        .testTag("photo-viewer-bar"),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconKey(
                        iconKey = "X",
                        label = KitWords.DISMISS,
                        testTag = viewer.close_selector_id.ifEmpty { "photo-viewer-close" },
                        onPress = { onTap(viewer.close_selector_id) },
                    )
                    Column(Modifier.weight(1f), horizontalAlignment = Alignment.CenterHorizontally) {
                        Text(
                            viewer.title,
                            style = kitTextStyle(KitType.Row).copy(fontWeight = FontWeight.SemiBold),
                            color = Surface.ink,
                            maxLines = 1,
                            modifier = Modifier.semantics { heading() },
                        )
                        if (viewer.subtitle.isNotEmpty()) {
                            KitText(viewer.subtitle, KitType.Meta, Surface.meta, maxLines = 1)
                        }
                    }
                    val menu = viewer.menu
                    if (menu != null) {
                        Box {
                            IconKey(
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
                        Spacer(Modifier.width(44.dp))
                    }
                }
            }
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = KitGeometry.GUTTER, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                KitText(
                    text = if (viewer.count > 0) {
                        KitWords.photoCounter((viewer.index + 1).toString(), viewer.count.toString())
                    } else "",
                    rung = KitType.Meta,
                    color = Surface.meta,
                    modifier = Modifier.testTag("photo-viewer-counter"),
                )
                Row(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (viewer.index > 0) {
                        IconKey(
                            iconKey = "ChevronLeft",
                            label = KitWords.PHOTO_PREVIOUS,
                            testTag = "photo-viewer-prev",
                            bordered = false,
                            onPress = { pageTo(viewer.index - 1) },
                        )
                    }
                    if (viewer.count > 0 && viewer.index + 1 < viewer.count) {
                        IconKey(
                            iconKey = "ChevronRight",
                            label = KitWords.PHOTO_NEXT,
                            testTag = "photo-viewer-next",
                            bordered = false,
                            onPress = { pageTo(viewer.index + 1) },
                        )
                    }
                    viewer.toolbar.forEach { verb ->
                        val action = verb.action ?: return@forEach
                        val tint = if (verb.on) appAccent("photos").text else Surface.ink
                        Box(
                            Modifier
                                .size(44.dp)
                                .clickable { onTap(action.selector_id) }
                                .semantics {
                                    contentDescription = action.label
                                    selected = verb.on
                                }
                                .testTag(action.selector_id),
                            contentAlignment = Alignment.Center,
                        ) {
                            CentraidIcon(iconKey = action.icon, tint = tint, size = 22.dp)
                        }
                    }
                }
            }
        }

        Box(
            Modifier
                .fillMaxWidth()
                .padding(horizontal = if (viewer.slideshow) 0.dp else KitGeometry.GUTTER)
                .then(
                    if (detailsOpen) {
                        Modifier.height(220.dp)
                    } else {
                        Modifier.aspectRatio(ratio)
                    },
                )
                .clip(RoundedCornerShape(if (viewer.slideshow) 0.dp else CentraidScale.cardRadius.dp))
                .background(mediaTint.copy(alpha = 0.25f))
                .pointerInput(viewerSelectorId, viewer.index) {
                    detectTapGestures(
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
                .pointerInput(viewerSelectorId, viewer.index) {
                    detectTransformGestures { _, panChange, zoomChange, _ ->
                        val nextScale = (scale * zoomChange).coerceIn(1f, 4f)
                        scale = nextScale
                        pan = if (nextScale > 1.02f) pan + panChange else Offset.Zero
                    }
                }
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
                .pointerInput(viewerSelectorId, detailsOpen, viewer.details.size) {
                    var dragY = 0f
                    detectVerticalDragGestures(
                        onDragStart = { dragY = 0f },
                        onDragEnd = {
                            if (!viewer.slideshow && viewer.details.isNotEmpty()) {
                                if (dragY < -70f && !detailsOpen) detailsOpen = true
                                else if (dragY > 70f && detailsOpen) detailsOpen = false
                            }
                            dragY = 0f
                        },
                        onVerticalDrag = { _, delta -> dragY += delta },
                    )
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
                if (imagePath != null) {
                    ContentImage(imagePath)
                } else {
                    val icon = when (current?.kind) {
                        RoomMediaKind.ROOM_MEDIA_KIND_VIDEO -> "Play"
                        RoomMediaKind.ROOM_MEDIA_KIND_SCAN, RoomMediaKind.ROOM_MEDIA_KIND_FILE -> "FileText"
                        else -> "Image"
                    }
                    CentraidIcon(iconKey = icon, tint = mediaTint, size = 48.dp)
                }
            }

            if (current != null && current.duration_label.isNotEmpty()) {
                Box(
                    Modifier
                        .align(Alignment.BottomEnd)
                        .padding(10.dp)
                        .clip(RoundedCornerShape(6.dp))
                        .background(centraidColor("stage").copy(alpha = 0.72f))
                        .padding(horizontal = 8.dp, vertical = 3.dp),
                ) {
                    KitText(current.duration_label, KitType.Badge, Color.White)
                }
            }
        }

        if (current != null && current.caption.isNotEmpty()) {
            KitText(
                text = current.caption,
                rung = KitType.Meta,
                color = if (viewer.slideshow) fg.copy(alpha = 0.85f) else Surface.meta,
                modifier = Modifier.padding(horizontal = KitGeometry.GUTTER),
            )
        }

        if (!viewer.slideshow && detailsOpen && viewer.details.isNotEmpty()) {
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = KitGeometry.GUTTER)
                    .kitCard()
                    .padding(vertical = 8.dp)
                    .testTag("photo-viewer-details"),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                viewer.details.forEach { block ->
                    RoomBlockView(
                        block = block,
                        onTap = onTap,
                        onChange = onChange,
                        onCanvas = onCanvas,
                    )
                }
            }
        }
    }
}

private data class JustifiedCell(
    val tile: RoomPhotoTile,
    val widthDp: Float,
)

private data class JustifiedRow(
    val heightDp: Float,
    val cells: List<JustifiedCell>,
)

private fun packJustifiedRows(
    tiles: List<RoomPhotoTile>,
    containerWidthDp: Float,
    targetRowHeightDp: Float,
    gapDp: Float,
): List<JustifiedRow> {
    if (tiles.isEmpty() || containerWidthDp <= 0f) return emptyList()
    val rows = mutableListOf<JustifiedRow>()
    val current = mutableListOf<Pair<RoomPhotoTile, Float>>()
    var sumAspect = 0f

    fun flushRow(justify: Boolean) {
        if (current.isEmpty()) return
        val totalGap = gapDp * (current.size - 1)
        val availWidth = (containerWidthDp - totalGap).coerceAtLeast(1f)
        val rowHeight = if (justify && sumAspect > 0f) {
            (availWidth / sumAspect).coerceIn(targetRowHeightDp * 0.65f, targetRowHeightDp * 1.45f)
        } else {
            targetRowHeightDp
        }
        val cells = current.map { (tile, aspect) ->
            JustifiedCell(tile = tile, widthDp = (aspect * rowHeight).coerceAtLeast(24f))
        }
        rows.add(JustifiedRow(heightDp = rowHeight, cells = cells))
        current.clear()
        sumAspect = 0f
    }

    tiles.forEach { tile ->
        val aspect = ((tile.aspect_milli.takeIf { it > 0 } ?: 1000) / 1000f).coerceIn(0.45f, 2.5f)
        current.add(tile to aspect)
        sumAspect += aspect
        val totalGap = gapDp * (current.size - 1)
        val idealWidth = sumAspect * targetRowHeightDp + totalGap
        if (idealWidth >= containerWidthDp) {
            flushRow(justify = true)
        }
    }
    flushRow(justify = false)
    return rows
}
