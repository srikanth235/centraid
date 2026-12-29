package org.centraid.android.room

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridItemInfo
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomPdfPageTile
import centraid.core.v1.RoomPdfPages
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.PdfFiles
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.decodeContentPicture
import org.centraid.android.kit.rememberLargestText
import org.centraid.android.kit.rememberPdfFiles
import org.centraid.android.theme.centraidType

private val TILE_HEIGHT = 146.dp
private val PICTURE = 104.dp

/** A page held by a finger: which one, where the finger is in the grid, and how far it has gone. */
private data class HeldPage(val index: Int, val finger: Offset, val moved: Offset)

/**
 * Where a page dropped at [finger] would stand among [tiles], as a place in 0..[count]; null where it would not move.
 */
internal fun droppedPage(tiles: List<PageBox>, finger: Offset, from: Int, count: Int, rightToLeft: Boolean): Int? {
    val under = tiles.minByOrNull { it.distance(finger) } ?: return null
    val far = (finger.x > under.left + under.width / 2f) != rightToLeft
    val place = (under.index + if (far) 1 else 0).coerceAtMost(count)
    return place.takeIf { it != from && it != from + 1 }
}

internal data class PageBox(val index: Int, val left: Float, val top: Float, val width: Float, val height: Float) {
    fun distance(point: Offset): Float {
        val dx = maxOf(left - point.x, 0f, point.x - left - width)
        val dy = maxOf(top - point.y, 0f, point.y - top - height)
        return dx * dx + dy * dy
    }
}

private fun LazyGridState.boxes(): List<PageBox> = layoutInfo.visibleItemsInfo.map(LazyGridItemInfo::box)

private fun LazyGridItemInfo.box() =
    PageBox(index, offset.x.toFloat(), offset.y.toFloat(), size.width.toFloat(), size.height.toFloat())

/** The pages of a PDF as pictures: a tap picks one, a hold drags it to another place. */
@Composable
internal fun RoomPdfPagesBlock(
    grid: RoomPdfPages,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
) {
    val files = rememberPdfFiles()
    val state = rememberLazyGridState()
    val columns = if (rememberLargestText()) 2 else 3
    val rightToLeft = LocalLayoutDirection.current == LayoutDirection.Rtl
    val haptics = LocalHapticFeedback.current
    val edge = with(LocalDensity.current) { 64.dp.toPx() }
    val now by rememberUpdatedState(grid)
    val change by rememberUpdatedState(onChange)
    var held by remember { mutableStateOf<HeldPage?>(null) }
    var seq by remember { mutableStateOf(0L) }

    fun landing(page: HeldPage): Int? = droppedPage(state.boxes(), page.finger, page.index, now.pages.size, rightToLeft)

    LaunchedEffect(held != null) {
        while (held != null) {
            androidx.compose.runtime.withFrameNanos { }
            val finger = held?.finger ?: break
            val height = state.layoutInfo.viewportSize.height - state.layoutInfo.afterContentPadding
            val push = when {
                finger.y < edge -> finger.y - edge
                finger.y > height - edge -> finger.y - (height - edge)
                else -> 0f
            }
            if (push != 0f) {
                val gone = state.scrollBy(push.coerceIn(-edge, edge) / 6f)
                held = held?.let { it.copy(moved = it.moved + Offset(0f, gone)) }
            }
        }
    }

    LazyVerticalGrid(
        columns = GridCells.Fixed(columns),
        state = state,
        contentPadding = PaddingValues(16.dp, 10.dp, 16.dp, LocalCanvasFoot.current + 16.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
        modifier = modifier
            .fillMaxWidth()
            .testTag("pdf-pages")
            .pointerInput(state) {
                val lead = 16.dp.toPx()
                detectDragGesturesAfterLongPress(
                    onDragStart = { at ->
                        val finger = Offset(at.x - lead, at.y - state.layoutInfo.beforeContentPadding)
                        val box = state.boxes().firstOrNull { it.distance(finger) == 0f }
                        if (box != null && now.pages.getOrNull(box.index)?.move_selector_id?.isNotEmpty() == true) {
                            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                            held = HeldPage(box.index, finger, Offset.Zero)
                        }
                    },
                    onDrag = { pointer, amount ->
                        held?.let {
                            pointer.consume()
                            held = it.copy(finger = it.finger + amount, moved = it.moved + amount)
                        }
                    },
                    onDragCancel = { held = null },
                    onDragEnd = {
                        val page = held
                        held = null
                        val place = page?.let(::landing)
                        val move = page?.let { now.pages.getOrNull(it.index)?.move_selector_id }
                        if (place != null && move != null) {
                            seq += 1
                            change(RoomChange(selector_id = move, seq = seq, option = now.pages.getOrNull(place)?.selector_id.orEmpty()))
                        }
                    },
                )
            },
    ) {
        itemsIndexed(grid.pages, key = { _, tile -> tile.selector_id }) { index, tile ->
            val lifted = held?.takeIf { it.index == index }
            val ink = Surface.ink
            Box(
                Modifier
                    .zIndex(if (lifted != null) 1f else 0f)
                    .graphicsLayer {
                        translationX = lifted?.moved?.x ?: 0f
                        translationY = lifted?.moved?.y ?: 0f
                        shadowElevation = if (lifted != null) 8.dp.toPx() else 0f
                        shape = RoundedCornerShape(12.dp)
                    }
                    .drawWithContent {
                        drawContent()
                        val place = held?.let(::landing) ?: return@drawWithContent
                        val before = place == index
                        val after = place == index + 1 && place == now.pages.size
                        if (before || after) {
                            val x = if (before != rightToLeft) -5.dp.toPx() else size.width + 5.dp.toPx()
                            drawLine(ink, Offset(x, 8.dp.toPx()), Offset(x, size.height - 8.dp.toPx()), 2.dp.toPx())
                        }
                    },
            ) { PageTile(tile, files, onTap) }
        }
        grid.add?.let { add ->
            item(key = "pages-add") { AddPages(add.icon, add.label, add.selector_id, onTap) }
        }
        if (grid.caption.isNotEmpty()) {
            item(key = "pages-caption", span = { GridItemSpan(maxLineSpan) }) {
                KitText(
                    grid.caption,
                    KitType.Meta,
                    Surface.body,
                    Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp).testTag("pdf-pages-caption"),
                    textAlign = TextAlign.Center,
                )
            }
        }
    }
}

@Composable
private fun AddPages(icon: String, label: String, selector: String, onTap: (String) -> Unit) {
    val line = Surface.meta
    Column(
        Modifier
            .fillMaxWidth()
            .heightIn(min = TILE_HEIGHT)
            .clip(RoundedCornerShape(12.dp))
            .drawBehind {
                drawRoundRect(
                    line,
                    cornerRadius = CornerRadius(12.dp.toPx()),
                    style = Stroke(1.5.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(5.dp.toPx(), 4.dp.toPx()))),
                )
            }
            .clickable(role = Role.Button) { onTap(selector) }
            .testTag(selector),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
    ) {
        CentraidIcon(icon, tint = Surface.ink, size = 22.dp)
        KitText(label, KitType.Key, Surface.ink, textAlign = TextAlign.Center)
    }
}

@Composable
private fun PageTile(tile: RoomPdfPageTile, files: PdfFiles, onTap: (String) -> Unit) {
    val accent = appAccent("")
    Box(
        Modifier
            .fillMaxWidth()
            .heightIn(min = TILE_HEIGHT)
            .clip(RoundedCornerShape(12.dp))
            .then(if (tile.picked) Modifier.background(Surface.fill) else Modifier)
            .selectable(selected = tile.picked, role = Role.Checkbox) { onTap(tile.selector_id) }
            .semantics(mergeDescendants = true) {
                contentDescription = tile.file_?.alt.orEmpty()
                customActions = tile.moves.map { move ->
                    CustomAccessibilityAction(move.label) {
                        onTap(move.selector_id)
                        true
                    }
                }
            }
            .testTag(tile.selector_id),
    ) {
        Column(
            Modifier.fillMaxWidth().heightIn(min = TILE_HEIGHT).padding(vertical = 8.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.Bottom),
        ) {
            PagePicture(tile, files)
            Text(
                tile.label,
                style = centraidType(if (tile.picked) "annotLabelOn" else "annotLabel"),
                color = if (tile.picked) Surface.ink else Surface.body,
            )
        }
        if (tile.picked) {
            Box(
                Modifier.align(Alignment.TopEnd).padding(6.dp).size(24.dp).background(accent.fill, CircleShape),
                contentAlignment = Alignment.Center,
            ) { CentraidIcon("Check", tint = accent.onFill, size = 14.dp) }
        }
    }
}

@Composable
private fun PagePicture(tile: RoomPdfPageTile, files: PdfFiles) {
    val image = rememberPageImage(tile, files)
    val natural = image?.let { Size(it.width.toFloat(), it.height.toFloat()) } ?: Size(210f, 297f)
    val scale = PICTURE.value / maxOf(natural.width, natural.height)
    val lying = DpSize((natural.width * scale).dp, (natural.height * scale).dp)
    val shown = if (tile.quarters % 2 == 1) DpSize(lying.height, lying.width) else lying
    Box(
        Modifier.size(shown).shadow(3.dp, RoundedCornerShape(3.dp)).clip(RoundedCornerShape(3.dp)).background(Color.White),
        contentAlignment = Alignment.Center,
    ) {
        if (image == null) {
            Spacer(Modifier)
        } else {
            Image(
                bitmap = image,
                contentDescription = null,
                contentScale = ContentScale.FillBounds,
                modifier = Modifier.requiredSize(lying).rotate(tile.quarters * 90f),
            )
        }
    }
}

@Composable
private fun rememberPageImage(tile: RoomPdfPageTile, files: PdfFiles): ImageBitmap? {
    val file = tile.file_ ?: return null
    val resolver = LocalRoomPhotoContentResolver.current
    val content = androidx.compose.ui.platform.LocalContext.current.contentResolver
    val longest = with(LocalDensity.current) { PICTURE.roundToPx() }
    return produceState<ImageBitmap?>(null, file.ref, file.content_hash, tile.page, longest) {
        val pdf = file.media_type == "application/pdf"
        val path = if (file.content_hash.isNotEmpty()) {
            resolver.documentFile(file.content_hash)
        } else {
            resolver.resolve(listOf(file.ref))[file.ref]
        } ?: return@produceState
        value = if (pdf) files.image(path, tile.page, longest) else decodeContentPicture(content, path, longest)
    }.value
}
