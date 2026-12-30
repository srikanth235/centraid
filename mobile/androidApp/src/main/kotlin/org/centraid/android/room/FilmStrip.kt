package org.centraid.android.room

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.systemGestureExclusion
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomVideoTrim
import centraid.core.v1.RoomVideoTrimmed
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.LocalFilmPreview
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.kitTextStyle

private val HIGH = 56.dp
private val GRIP = 16.dp
private val REACH = 28.dp
private val TILE = 45.dp
private const val HOP_MS = 100L
private const val SECOND_MS = 1000f

private enum class FilmHandle { Start, End }

private data class FilmSpan(val start: Long, val end: Long)

/** What a finger holds: a handle, or the playhead when [handle] is null. */
private data class FilmHold(val handle: FilmHandle?, val slip: Float, val span: FilmSpan)

/** Where the strip's times lie. The handles lie outside the times they stand for, so they never cover each other. */
private class FilmTrack(width: Float, val grip: Float, private val lengthMs: Long) {
    private val long = max(width - grip * 2, 1f)

    fun at(ms: Long): Float = grip + long * ms / max(lengthMs, 1)

    fun time(at: Float): Long = (((at - grip) / long).coerceIn(0f, 1f).toDouble() * lengthMs).toLong()
}

/** The video as a row of its frames, with a handle at each end of the part that is kept. */
@Composable
internal fun FilmStrip(
    trim: RoomVideoTrim,
    selector: String,
    onTap: (String) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
    modifier: Modifier = Modifier,
) {
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
        Column(
            modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp).testTag(selector),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            BoxWithConstraints(Modifier.fillMaxWidth().height(HIGH).clip(RoundedCornerShape(10.dp))) {
                FilmTiles(max(1, (maxWidth / TILE).roundToInt()))
                if (trim.length_ms > 0) FilmWindow(trim, selector, constraints.maxWidth.toFloat(), onTap, onCanvas)
            }
            if (trim.length_ms > 0) FilmTimes(trim)
        }
    }
}

@Composable
private fun FilmTiles(count: Int) {
    val film = LocalFilmPreview.current
    val edge = with(LocalDensity.current) { (HIGH * 2).roundToPx() }
    LaunchedEffect(film, film?.facts, count) { film?.fill(count, edge) }
    val frames = film?.frames.orEmpty()
    Row(Modifier.fillMaxSize().clearAndSetSemantics {}) {
        repeat(count) { at ->
            Box(Modifier.weight(1f).fillMaxHeight().background(Surface.fill)) {
                frames.getOrNull(at)?.let {
                    Image(remember(it) { it.asImageBitmap() }, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
                }
            }
        }
    }
}

@Composable
private fun FilmWindow(
    trim: RoomVideoTrim,
    selector: String,
    width: Float,
    onTap: (String) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
) {
    val film by rememberUpdatedState(LocalFilmPreview.current)
    val density = LocalDensity.current
    var hold by remember { mutableStateOf<FilmHold?>(null) }
    val now by rememberUpdatedState(trim)
    val told by rememberUpdatedState(onCanvas)
    val shown = hold?.span ?: FilmSpan(trim.start_ms, trim.end_ms)
    val track = remember(width, density, trim.length_ms) { FilmTrack(width, with(density) { GRIP.toPx() }, trim.length_ms) }
    val fill = appAccent().fill
    fun send(span: FilmSpan, moving: Boolean) = told(
        RoomCanvasEvent(
            selector_id = selector,
            video_trimmed = RoomVideoTrimmed(start_ms = span.start, end_ms = span.end, moving = moving),
        ),
    )
    Canvas(
        Modifier
            .fillMaxSize()
            .systemGestureExclusion()
            .clearAndSetSemantics {}
            .pointerInput(track, selector) {
                awaitEachGesture {
                    val first = awaitFirstDown()
                    var held = taken(first.position.x, FilmSpan(now.start_ms, now.end_ms), track, REACH.toPx())
                    var sent = held.span
                    fun move(to: Float) {
                        held = held.moved(track.time(to - held.slip), now)
                        hold = held
                        when (held.handle) {
                            FilmHandle.Start -> film?.show(held.span.start)
                            FilmHandle.End -> film?.showBefore(held.span.end)
                            null -> film?.show(track.time(to).coerceIn(held.span.start, held.span.end))
                        }
                        if (abs(held.span.start - sent.start) >= HOP_MS || abs(held.span.end - sent.end) >= HOP_MS) {
                            sent = held.span
                            send(sent, moving = true)
                        }
                    }
                    first.consume()
                    move(first.position.x)
                    drag(first.id) {
                        it.consume()
                        move(it.position.x)
                    }
                    if (held.handle != null) send(held.span, moving = false)
                    hold = null
                }
            },
    ) {
        window(track.at(shown.start) - track.grip, track.at(shown.end) + track.grip, track.grip, fill)
        val at = film?.positionMs
        if (at != null && at in shown.start..shown.end) {
            val left = Offset(track.at(at) - 1.5.dp.toPx(), 0f)
            drawRoundRect(Color.White, left, Size(3.dp.toPx(), size.height), CornerRadius(2.dp.toPx()))
        }
    }
    FilmGrip(trim, FilmHandle.Start, selector, track.at(shown.start) - track.grip, onTap)
    FilmGrip(trim, FilmHandle.End, selector, track.at(shown.end), onTap)
}

private fun taken(at: Float, span: FilmSpan, track: FilmTrack, reach: Float): FilmHold {
    val start = track.at(span.start)
    val end = track.at(span.end)
    val toStart = abs(at - (start - track.grip / 2))
    val toEnd = abs(at - (end + track.grip / 2))
    return when {
        min(toStart, toEnd) >= reach -> FilmHold(null, 0f, span)
        toStart < toEnd -> FilmHold(FilmHandle.Start, at - start, span)
        else -> FilmHold(FilmHandle.End, at - end, span)
    }
}

private fun FilmHold.moved(to: Long, trim: RoomVideoTrim): FilmHold {
    val shortest = min(trim.shortest_ms, trim.length_ms)
    return when (handle) {
        FilmHandle.Start -> copy(span = span.copy(start = min(to, max(0, span.end - shortest))))
        FilmHandle.End -> copy(span = span.copy(end = min(max(to, span.start + shortest), trim.length_ms)))
        null -> this
    }
}

private fun DrawScope.window(left: Float, right: Float, grip: Float, fill: Color) {
    val dim = Color.Black.copy(alpha = 0.5f)
    drawRect(dim, Offset.Zero, Size(max(left, 0f), size.height))
    drawRect(dim, Offset(right, 0f), Size(max(size.width - right, 0f), size.height))
    val border = Path().apply {
        fillType = PathFillType.EvenOdd
        addRoundRect(RoundRect(Rect(left, 0f, right, size.height), CornerRadius(10.dp.toPx())))
        addRect(Rect(left + grip, 4.dp.toPx(), max(right - grip, left + grip), size.height - 4.dp.toPx()))
    }
    drawPath(border, fill)
}

/** A handle as a screen reader and a keyboard hold it: a second at a time. */
@Composable
private fun FilmGrip(trim: RoomVideoTrim, handle: FilmHandle, selector: String, left: Float, onTap: (String) -> Unit) {
    val start = handle == FilmHandle.Start
    val at = (if (start) trim.start_ms else trim.end_ms).toFloat()
    val earlier = if (start) trim.start_earlier else trim.end_earlier
    val later = if (start) trim.start_later else trim.end_later
    val seconds = (trim.length_ms / SECOND_MS).roundToInt()
    var focused by remember { mutableStateOf(false) }
    val step by rememberUpdatedState { forward: Boolean ->
        val key = (if (forward) later else earlier)?.takeIf { it.enabled }
        if (key != null) onTap(key.selector_id)
        key != null
    }
    Box(
        Modifier
            .offset { IntOffset(left.roundToInt(), 0) }
            .width(GRIP)
            .fillMaxHeight()
            .onKeyEvent { press ->
                if (press.key != Key.DirectionLeft && press.key != Key.DirectionRight) return@onKeyEvent false
                if (press.type == KeyEventType.KeyDown) step(press.key == Key.DirectionRight)
                true
            }
            .onFocusChanged { focused = it.isFocused }
            .then(if (focused) Modifier.border(2.dp, Color.White, RoundedCornerShape(10.dp)) else Modifier)
            .focusable()
            .semantics {
                contentDescription = if (start) trim.start_name else trim.end_name
                stateDescription = if (start) trim.start_spoken else trim.end_spoken
                progressBarRangeInfo = ProgressBarRangeInfo(at, 0f..trim.length_ms.toFloat(), max(seconds - 1, 0))
                setProgress { wanted -> wanted != at && step(wanted > at) }
            }
            .testTag("$selector-${if (start) "start" else "end"}"),
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FilmTimes(trim: RoomVideoTrim) {
    FlowRow(Modifier.fillMaxWidth().padding(horizontal = 2.dp), horizontalArrangement = Arrangement.SpaceBetween) {
        KitText(trim.start_label, KitType.Meta, Surface.meta, Modifier.clearAndSetSemantics {})
        Text(trim.kept_label, style = kitTextStyle(KitType.Meta), fontWeight = FontWeight.SemiBold, color = Surface.ink)
        KitText(trim.end_label, KitType.Meta, Surface.meta, Modifier.clearAndSetSemantics {})
    }
}
