package org.centraid.android.room

import org.centraid.android.kit.appAccent
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitDragOrCancellation
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomPhotoZoom
import centraid.core.v1.RoomPhotoStripItem
import org.centraid.android.kit.ContentImage
import org.centraid.android.kit.TILE_IMAGE_MAX_DIMENSION
import org.centraid.android.kit.KitType
import org.centraid.android.kit.KitText
import org.centraid.android.kit.Surface
import org.centraid.android.kit.kitTextStyle
import kotlin.math.roundToInt

/** The pure parts of the Photos grid's touch behaviours, so they are tested without a screen. */
internal object PhotoIndicatorMath {
    /** A heading leaves before it reaches the title and count drawn over the grid. */
    fun headingAlpha(top: Float, headerInset: Float, fade: Float): Float =
        ((top - headerInset + fade) / fade).coerceIn(0f, 1f)

    /** Prefix sums for layout-item photo counts, including the zero-count start. */
    fun countPrefix(counts: List<Int>): List<Int> = buildList(counts.size + 1) {
        add(0)
        counts.forEach { add(last() + it) }
    }

    /** The photo, counted from the oldest of the whole library, a finger [fraction] down the track stands for. */
    fun libraryIndex(fraction: Float, total: Int): Int {
        if (total <= 0) return 0
        return (fraction * total).toInt().coerceIn(0, total - 1)
    }

    /** The thumb's top and height as fractions of the track, for a view whose top photo is [topFromOldest]. */
    fun thumb(topFromOldest: Int, visible: Int, total: Int): Pair<Float, Float> {
        if (total <= 0) return 0f to 1f
        val height = (visible.toFloat() / total).coerceIn(0.02f, 1f)
        val top = (topFromOldest.toFloat() / total).coerceIn(0f, 1f - height)
        return top to height
    }

    /** The index of the layout item that holds the photo [fromNewest] places in from the newest, or null past what is loaded. */
    fun itemFor(fromNewest: Int, counts: List<Int>, prefix: List<Int> = countPrefix(counts)): Int? {
        if (fromNewest !in 0 until prefix.last()) return null
        var low = 0
        var high = counts.size
        while (low < high) {
            val mid = (low + high) ushr 1
            if (prefix[mid + 1] <= fromNewest) low = mid + 1 else high = mid
        }
        return low
    }
}

/** What one pinch does to the zoom level: the levels run Years, Months, All, and a pinch in steps toward Years. */
internal object PhotoPinchMath {
    private val order = listOf(
        RoomPhotoZoom.ROOM_PHOTO_ZOOM_YEARS,
        RoomPhotoZoom.ROOM_PHOTO_ZOOM_MONTHS,
        RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL,
    )

    fun step(ratio: Float, zoom: RoomPhotoZoom): RoomPhotoZoom? {
        val at = order.indexOf(if (zoom == RoomPhotoZoom.ROOM_PHOTO_ZOOM_UNSPECIFIED) RoomPhotoZoom.ROOM_PHOTO_ZOOM_ALL else zoom)
        if (at < 0) return null
        val next = when {
            ratio < 0.8f -> at - 1
            ratio > 1.25f -> at + 1
            else -> at
        }
        return order.getOrNull(next)?.takeIf { next != at }
    }
}

internal object PhotoRunMath {
    fun run(ids: List<String>, from: Int, to: Int): List<String> {
        if (from !in ids.indices || to !in ids.indices) return emptyList()
        return ids.subList(minOf(from, to), maxOf(from, to) + 1)
    }
}

/**
 * A drag across tiles in Select mode: the first tile decides whether the run picks or unpicks, and
 * dragging back over a tile puts it as it was.
 */
internal class PhotoRunDrag(val ids: List<String>, val start: Int, val target: Boolean) {
    private val original = HashMap<String, Boolean>()
    private var applied: Set<String> = emptySet()

    /** The picks to send now that the finger is over [current]. */
    fun advance(current: Int, selected: (String) -> Boolean): List<Pair<List<String>, Boolean>> {
        val now = PhotoRunMath.run(ids, start, current).toSet()
        val added = ids.filter { it in now && it !in applied }
        val removed = ids.filter { it in applied && it !in now }
        added.forEach { original[it] = selected(it) }
        applied = now
        val sends = mutableListOf<Pair<List<String>, Boolean>>()
        val toTarget = added.filter { original[it] != target }
        if (toTarget.isNotEmpty()) sends += toTarget to target
        for (restore in listOf(true, false)) {
            val back = removed.filter { (original[it] ?: !target) == restore }
            if (back.isNotEmpty()) sends += back to restore
        }
        return sends
    }
}

/**
 * The scroll indicator at the trailing edge of the Library: a thin thumb for the view's place in the
 * whole library, which can be dragged. The core says how many photos there are; this reports where
 * the finger is, as a place counted from the oldest photo.
 */
@Composable
internal fun PhotoScrollIndicator(
    total: Int,
    topFromOldest: Int,
    visible: Int,
    a11yLabel: String,
    onDragging: (Boolean) -> Unit,
    onPosition: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    var heightPx by remember { mutableStateOf(0) }
    var heldAt by remember(total) { mutableStateOf<Float?>(null) }
    val reportPosition by rememberUpdatedState(onPosition)
    val reportDrag by rememberUpdatedState(onDragging)
    val shown by rememberUpdatedState(visible)
    val minThumb = with(LocalDensity.current) { 28.dp.toPx() }
    // A short thumb even in a small library, where its true share would be most of the rail.
    val maxThumb = with(LocalDensity.current) { 64.dp.toPx() }
    Box(
        modifier
            .fillMaxHeight()
            .width(36.dp)
            .onSizeChanged { heightPx = it.height }
            .semantics { contentDescription = a11yLabel }
            .pointerInput(total) {
                awaitEachGesture {
                    val down = awaitFirstDown()
                    reportDrag(true)
                    fun reach(y: Float) {
                        val (_, h) = PhotoIndicatorMath.thumb(0, shown, total)
                        val thumbPx = (h * heightPx).coerceIn(minThumb, maxOf(minThumb, maxThumb))
                        val fraction = ((y - thumbPx / 2) / maxOf(heightPx - thumbPx, 1f)).coerceIn(0f, 1f)
                        if (heldAt == fraction) return
                        heldAt = fraction
                        reportPosition(PhotoIndicatorMath.libraryIndex(fraction, total))
                    }
                    try {
                        reach(down.position.y)
                        down.consume()
                        var pointer = down.id
                        while (true) {
                            val change = awaitDragOrCancellation(pointer) ?: break
                            reach(change.position.y)
                            change.consume()
                            if (!change.pressed) break
                            pointer = change.id
                        }
                    } finally {
                        heldAt = null
                        reportDrag(false)
                    }
                }
            }
            .testTag("photo-scrubber"),
    ) {
        val (top, height) = PhotoIndicatorMath.thumb(topFromOldest, visible, total)
        val thumbPx = (height * heightPx).coerceIn(minThumb, maxOf(minThumb, maxThumb))
        val travel = maxOf(heightPx - thumbPx, 0f)
        val y = (heldAt?.let { it * travel } ?: minOf(top * heightPx, travel)).roundToInt()
        val held = heldAt != null
        Box(
            Modifier
                .align(Alignment.TopEnd)
                .offset { IntOffset(0, y) }
                .padding(end = 3.dp)
                .width(if (held) 8.dp else 4.dp)
                .height(with(LocalDensity.current) { thumbPx.toDp() })
                .clip(RoundedCornerShape(50))
                .background(Surface.ink.copy(alpha = if (held) 0.6f else 0.35f)),
        )
    }
}

/**
 * The viewer's strip of neighbours: the current photo larger and ringed. A tap jumps; dragging along
 * it scrubs.
 */
@Composable
internal fun PhotoStrip(
    items: List<RoomPhotoStripItem>,
    resolvedPaths: Map<String, String>,
    onPage: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val small = 44.dp
    val smallHeight = 50.dp
    val large = 56.dp
    val largeHeight = 62.dp
    val gap = 4.dp
    val density = LocalDensity.current
    val smallPx = with(density) { small.toPx() }
    val largePx = with(density) { large.toPx() }
    val gapPx = with(density) { gap.toPx() }
    val currentAt = items.indexOfFirst { it.current }.coerceAtLeast(0)
    BoxWithConstraints(modifier.height(largeHeight).testTag("photo-viewer-strip")) {
        val viewportPx = with(density) { maxWidth.toPx() }
        val before = currentAt * (smallPx + gapPx)
        val shift = viewportPx / 2 - before - largePx / 2
        Row(
            Modifier
                .offset { IntOffset(shift.roundToInt(), 0) }
                .wrapContentWidth(Alignment.Start, unbounded = true)
                .pointerInput(items) {
                    awaitEachGesture {
                        val down = awaitFirstDown(requireUnconsumed = false)
                        fun at(x: Float): RoomPhotoStripItem? {
                            var left = 0f
                            for (item in items) {
                                val w = if (item.current) largePx else smallPx
                                if (x >= left && x < left + w + gapPx) return item
                                left += w + gapPx
                            }
                            return null
                        }
                        drag(down.id) { change ->
                            val item = at(change.position.x)
                            if (item != null && !item.current) onPage(item.index)
                            change.consume()
                        }
                    }
                },
            horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(gap),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            items.forEach { item ->
                val side = if (item.current) large else small
                val ref = item.thumb?.ref.orEmpty()
                val path = remember(ref, resolvedPaths[ref]) {
                    ref.takeIf { it.isNotEmpty() && java.io.File(it).isAbsolute } ?: resolvedPaths[ref]
                }
                val tint = resolveCanvasHueColor(item.thumb?.hue_key.orEmpty(), Surface.fill)
                Box(
                    Modifier
                        .width(side)
                        .height(if (item.current) largeHeight else smallHeight)
                        .clip(RoundedCornerShape(6.dp))
                        .background(tint.copy(alpha = 0.28f))
                        .then(
                            if (item.current) Modifier.border(2.5.dp, appAccent("photos").fill, RoundedCornerShape(6.dp)) else Modifier,
                        )
                        .clickable(enabled = !item.current) { onPage(item.index) }
                        .semantics {
                            contentDescription = item.thumb?.alt.orEmpty()
                            selected = item.current
                        },
                ) {
                    if (path != null) ContentImage(path, maxDimension = TILE_IMAGE_MAX_DIMENSION)
                }
            }
        }
    }
}
