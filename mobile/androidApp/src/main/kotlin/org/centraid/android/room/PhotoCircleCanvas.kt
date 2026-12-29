package org.centraid.android.room

import android.content.ContentResolver
import android.net.Uri
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.scrollBy
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomPhotoCircle
import centraid.core.v1.RoomPhotoCropped
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.hueColor
import org.centraid.android.kit.renderOrientedPageBitmap
import org.centraid.android.theme.centraidColor
import org.centraid.design.CentraidScale
import java.io.File
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

private const val STAGE_HEIGHT_DP = 420
private const val CIRCLE_DP = 280
private const val SHOWN_PIXELS = 4_000_000L
private val PREVIEWS_DP = listOf(96, 48, 32)

/** The square of a photo a circle shows, measured in the photo's smaller sides. */
internal data class PhotoCircleCut(val photo: Size, val least: Float, val side: Float, val middle: Offset) {
    /** The photo dragged by [travel] and pinched by [pinch], under a circle [across] pixels wide. */
    fun moved(travel: Offset, pinch: Float, across: Float): PhotoCircleCut {
        val next = copy(side = side / max(pinch, 0.01f)).inside()
        return next.copy(middle = next.middle - travel * (next.side / max(across, 1f))).inside()
    }

    fun inside(): PhotoCircleCut {
        val kept = side.coerceIn(least, 1f)
        val half = kept / 2
        return copy(
            side = kept,
            middle = Offset(middle.x.coerceIn(half, photo.width - half), middle.y.coerceIn(half, photo.height - half)),
        )
    }

    fun cropped(): RoomPhotoCropped {
        fun milli(part: Float) = max(0, (part * 1000).roundToInt())
        return RoomPhotoCropped(
            crop_x_milli = milli((middle.x - side / 2) / photo.width),
            crop_y_milli = milli((middle.y - side / 2) / photo.height),
            crop_w_milli = milli(side / photo.width),
            crop_h_milli = milli(side / photo.height),
        )
    }

    companion object {
        fun of(width: Int, height: Int, circle: RoomPhotoCircle): PhotoCircleCut {
            val smaller = max(min(width, height), 1).toFloat()
            val photo = Size(max(width / smaller, 1f), max(height / smaller, 1f))
            val least = (circle.least_milli / 1000f).coerceIn(0.05f, 1f)
            if (circle.crop_w_milli <= 0 || circle.crop_h_milli <= 0) {
                return PhotoCircleCut(photo, least, 1f, Offset(photo.width / 2, photo.height / 2))
            }
            val w = circle.crop_w_milli / 1000f
            val h = circle.crop_h_milli / 1000f
            val middle = Offset(
                (circle.crop_x_milli / 1000f + w / 2) * photo.width,
                (circle.crop_y_milli / 1000f + h / 2) * photo.height,
            )
            return PhotoCircleCut(photo, least, if (photo.width < photo.height) w else h, middle).inside()
        }
    }
}

/**
 * A photo under a circle that stays where it is: the member drags the photo and pinches it, and it
 * always fills the circle.
 */
@Composable
internal fun PhotoCircleCanvas(circle: RoomPhotoCircle, onCanvas: (RoomCanvasEvent) -> Unit, modifier: Modifier = Modifier) {
    val image = rememberCirclePhoto(circle)
    var travel by remember { mutableStateOf(Offset.Zero) }
    var pinch by remember { mutableFloatStateOf(1f) }
    // Where the last gesture left the photo, until the room answers with it.
    var left by remember(circle) { mutableStateOf<PhotoCircleCut?>(null) }
    val kept = PhotoCircleCut.of(image?.width ?: 1, image?.height ?: 1, circle)
    val resting = left ?: kept

    val settle by rememberUpdatedState { cut: PhotoCircleCut ->
        travel = Offset.Zero
        pinch = 1f
        if (image != null && (circle.crop_w_milli == 0 || cut.cropped() != kept.cropped())) {
            left = cut
            onCanvas(RoomCanvasEvent(selector_id = circle.selector_id, photo_crop = cut.cropped()))
        }
    }
    LaunchedEffect(image) {
        if (image != null && circle.crop_w_milli == 0) settle(PhotoCircleCut.of(image.width, image.height, circle))
    }

    Column(
        modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER).padding(top = 14.dp).testTag("block-photo-circle"),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        BoxWithConstraints(Modifier.fillMaxWidth().height(STAGE_HEIGHT_DP.dp).clip(RoundedCornerShape(CentraidScale.cardRadius.dp))) {
            val across = with(LocalDensity.current) { min(CIRCLE_DP.dp.toPx(), constraints.maxWidth - 40.dp.toPx()) }
            val now by rememberUpdatedState(resting)
            val empty = hueColor(circle.photo?.hue_key.orEmpty())
            val percent = (100 / resting.side).roundToInt()
            Canvas(
                Modifier
                    .fillMaxSize()
                    .background(centraidColor("stage"))
                    .pointerInput(across) {
                        awaitEachGesture {
                            awaitFirstDown(requireUnconsumed = false).consume()
                            do {
                                val event = awaitPointerEvent()
                                pinch *= event.calculateZoom()
                                travel += event.calculatePan()
                                event.changes.forEach { it.consume() }
                            } while (event.changes.any { it.pressed })
                            settle(now.moved(travel, pinch, across))
                        }
                    }
                    .onKeyEvent { press ->
                        val hop = across / 24
                        val next = when (press.key) {
                            Key.DirectionLeft -> now.moved(Offset(-hop, 0f), 1f, across)
                            Key.DirectionRight -> now.moved(Offset(hop, 0f), 1f, across)
                            Key.DirectionUp -> now.moved(Offset(0f, -hop), 1f, across)
                            Key.DirectionDown -> now.moved(Offset(0f, hop), 1f, across)
                            Key.Plus, Key.Equals, Key.NumPadAdd -> now.moved(Offset.Zero, 1.1f, across)
                            Key.Minus, Key.NumPadSubtract -> now.moved(Offset.Zero, 1 / 1.1f, across)
                            else -> null
                        }
                        if (next != null && press.type == KeyEventType.KeyDown) settle(next)
                        next != null
                    }
                    .focusable()
                    .semantics {
                        contentDescription = listOf(circle.photo?.alt.orEmpty(), circle.hint).filter(String::isNotEmpty).joinToString(". ")
                        stateDescription = "${circle.size_label} $percent%"
                        progressBarRangeInfo = ProgressBarRangeInfo(1 / resting.side, 1f..1 / resting.least)
                        setProgress { wanted ->
                            settle(now.moved(Offset.Zero, wanted * now.side, across))
                            true
                        }
                        scrollBy { x, y ->
                            settle(now.moved(Offset(-x, -y), 1f, across))
                            true
                        }
                    }
                    .testTag(circle.selector_id),
            ) {
                drawCut(image, resting.moved(travel, pinch, across), across, empty)
                val hole = Path().apply {
                    fillType = PathFillType.EvenOdd
                    addRect(Rect(Offset.Zero, size))
                    addOval(Rect(center, across / 2))
                }
                drawPath(hole, Color.Black.copy(alpha = 0.5f))
                drawCircle(Color.White, across / 2 - 1.dp.toPx(), center, style = Stroke(2.dp.toPx()))
            }
        }
        KitText(circle.hint, KitType.Meta, Surface.meta, Modifier.padding(top = 10.dp).clearAndSetSemantics {})
        val across = with(LocalDensity.current) { CIRCLE_DP.dp.toPx() }
        val empty = hueColor(circle.photo?.hue_key.orEmpty())
        Row(
            Modifier.padding(top = 26.dp).clearAndSetSemantics {},
            horizontalArrangement = Arrangement.spacedBy(28.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            PREVIEWS_DP.forEach { side ->
                Canvas(Modifier.size(side.dp).clip(CircleShape)) {
                    drawCut(image, resting.moved(travel, pinch, across), size.width, empty)
                }
            }
        }
    }
}

/** The photo placed so that [cut] fills a circle [across] pixels wide in the middle of what it is drawn over. */
private fun DrawScope.drawCut(image: ImageBitmap?, cut: PhotoCircleCut, across: Float, empty: Color) {
    val unit = across / cut.side
    val corner = Offset(center.x - cut.middle.x * unit, center.y - cut.middle.y * unit)
    val whole = Size(cut.photo.width * unit, cut.photo.height * unit)
    if (image == null) {
        drawRect(empty, corner, whole)
    } else {
        drawImage(
            image,
            dstOffset = IntOffset(corner.x.roundToInt(), corner.y.roundToInt()),
            dstSize = IntSize(whole.width.roundToInt(), whole.height.roundToInt()),
            filterQuality = FilterQuality.Medium,
        )
    }
}

@Composable
private fun rememberCirclePhoto(circle: RoomPhotoCircle): ImageBitmap? {
    val resolver = LocalRoomPhotoContentResolver.current
    val media = LocalContext.current.contentResolver
    val photo = circle.photo
    var image by remember(photo) { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(resolver.scopeKey, photo) {
        if (photo == null || resolver.scopeKey.isEmpty()) return@LaunchedEffect
        val path = if (photo.content_hash.isEmpty()) {
            resolver.resolve(listOf(photo.ref))[photo.ref]
        } else {
            resolver.documentFile(photo.content_hash)
        }
        if (path != null) image = withContext(Dispatchers.IO) { uprightPhoto(media, path) }
    }
    return image
}

private fun uprightPhoto(media: ContentResolver, path: String): ImageBitmap? = runCatching {
    if (path.startsWith("content:")) {
        renderOrientedPageBitmap(media, Uri.parse(path), SHOWN_PIXELS)
    } else {
        renderOrientedPageBitmap(File(path), SHOWN_PIXELS)
    }.asImageBitmap()
}.getOrNull()
