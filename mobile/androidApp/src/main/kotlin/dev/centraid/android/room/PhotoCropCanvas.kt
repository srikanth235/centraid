package dev.centraid.android.room

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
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
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomPhotoCrop
import centraid.core.v1.RoomPhotoCropped
import dev.centraid.android.kit.ContentImage
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import dev.centraid.android.kit.hueColor
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.roundToInt
import kotlin.math.sin

private const val CROP_MIN_HEIGHT_DP = 240
private const val CROP_ARM_DP = 18
private const val STRAIGHTEN_LIMIT = 15

/**
 * THE PHOTO EDITOR'S CROP, the fifth canvas (owner ruling 2026-12-01): the photo as Rust turned and
 * flipped it, a crop frame the member drags to move and pinches to resize, keeping its shape, and a
 * straighten slider. Each gesture sends one `photo_crop` event when it ends; Rust keeps the frame
 * inside the photo and answers with the frame it kept.
 */
@Composable
internal fun PhotoCropCanvas(crop: RoomPhotoCrop, onCanvas: (RoomCanvasEvent) -> Unit, modifier: Modifier = Modifier) {
    val density = LocalDensity.current
    val resolver = LocalRoomPhotoContentResolver.current
    val photoRef = crop.photo?.ref.orEmpty()
    var path by remember(photoRef) { mutableStateOf<String?>(null) }
    LaunchedEffect(resolver.scopeKey, photoRef) {
        if (resolver.scopeKey.isNotEmpty() && shouldResolvePhotoReference(photoRef)) {
            path = resolver.resolve(listOf(photoRef))[photoRef]
        }
    }
    var dragX by remember { mutableFloatStateOf(0f) }
    var dragY by remember { mutableFloatStateOf(0f) }
    var pinch by remember { mutableFloatStateOf(1f) }
    var adjusting by remember { mutableStateOf(false) }
    var straighten by remember(crop.straighten) { mutableFloatStateOf(crop.straighten.toFloat()) }

    val aspect = if (crop.aspect_milli > 0) crop.aspect_milli / 1000f else 1f
    val committed = Rect(
        left = crop.crop_x_milli / 1000f,
        top = crop.crop_y_milli / 1000f,
        right = (crop.crop_x_milli + max(crop.crop_w_milli, 1)) / 1000f,
        bottom = (crop.crop_y_milli + max(crop.crop_h_milli, 1)) / 1000f,
    )

    fun send(milli: Rect, tilt: Int) {
        onCanvas(
            RoomCanvasEvent(
                selector_id = crop.selector_id,
                photo_crop = RoomPhotoCropped(
                    crop_x_milli = max(0, (milli.left * 1000).roundToInt()),
                    crop_y_milli = max(0, (milli.top * 1000).roundToInt()),
                    crop_w_milli = max(0, (milli.width * 1000).roundToInt()),
                    crop_h_milli = max(0, (milli.height * 1000).roundToInt()),
                    straighten = tilt,
                ),
            ),
        )
    }

    Column(
        modifier.fillMaxWidth().padding(vertical = 8.dp).testTag("block-photo-crop"),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (crop.hint.isNotEmpty()) {
            KitText(crop.hint, KitType.Meta, Surface.meta, Modifier.padding(horizontal = KitGeometry.GUTTER))
        }
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            val widthPx = constraints.maxWidth.toFloat()
            val inset = with(density) { KitGeometry.GUTTER.toPx() }
            val minHeight = with(density) { CROP_MIN_HEIGHT_DP.dp.toPx() }
            val heightPx = max(minHeight, (widthPx - inset * 2) / aspect + inset * 2)
            val room = Pair(max(widthPx - inset * 2, 1f), max(heightPx - inset * 2, 1f))
            var frameW = room.first
            var frameH = frameW / aspect
            if (frameH > room.second) {
                frameH = room.second
                frameW = frameH * aspect
            }
            val frame = Rect(
                left = (widthPx - frameW) / 2,
                top = (heightPx - frameH) / 2,
                right = (widthPx + frameW) / 2,
                bottom = (heightPx + frameH) / 2,
            )

            fun live(): Rect {
                val base = Rect(
                    left = frame.left + committed.left * frame.width,
                    top = frame.top + committed.top * frame.height,
                    right = frame.left + committed.right * frame.width,
                    bottom = frame.top + committed.bottom * frame.height,
                )
                val scale = minOf(pinch, frame.width / max(base.width, 1f), frame.height / max(base.height, 1f))
                val width = base.width * scale
                val height = base.height * scale
                val left = (base.center.x - width / 2 + dragX).coerceIn(frame.left, max(frame.left, frame.right - width))
                val top = (base.center.y - height / 2 + dragY).coerceIn(frame.top, max(frame.top, frame.bottom - height))
                return Rect(left, top, left + width, top + height)
            }

            fun finish() {
                val now = live()
                val milli = Rect(
                    left = (now.left - frame.left) / frame.width,
                    top = (now.top - frame.top) / frame.height,
                    right = (now.right - frame.left) / frame.width,
                    bottom = (now.bottom - frame.top) / frame.height,
                )
                dragX = 0f
                dragY = 0f
                pinch = 1f
                adjusting = false
                send(milli, straighten.roundToInt())
            }

            val finishNow by rememberUpdatedState { finish() }
            val shown = live()
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(with(density) { heightPx.toDp() })
                    .pointerInput(Unit) {
                        awaitEachGesture {
                            awaitFirstDown(requireUnconsumed = false)
                            do {
                                val event = awaitPointerEvent()
                                val zoom = event.calculateZoom()
                                val pan = event.calculatePan()
                                if (zoom != 1f || pan != Offset.Zero) {
                                    adjusting = true
                                    dragX += pan.x
                                    dragY += pan.y
                                    pinch = max(pinch * zoom, 0.05f)
                                    event.changes.forEach { it.consume() }
                                }
                            } while (event.changes.any { it.pressed })
                            if (adjusting) finishNow()
                        }
                    }
                    .semantics {
                        contentDescription = crop.photo?.alt.orEmpty()
                        stateDescription = crop.hint
                    }
                    .testTag(crop.selector_id),
            ) {
                CropPhoto(crop, aspect, straighten, path, frame, density.density)
                Canvas(Modifier.fillMaxWidth().height(with(density) { heightPx.toDp() })) {
                    val shade = Path().apply {
                        fillType = PathFillType.EvenOdd
                        addRect(frame)
                        addRect(shown)
                    }
                    drawPath(shade, Color.Black.copy(alpha = 0.5f))
                    drawRect(Color.White, shown.topLeft, shown.size, style = Stroke(width = 1.dp.toPx()))
                    if (adjusting) {
                        val thirds = Color.White.copy(alpha = 0.6f)
                        for (third in listOf(1f / 3, 2f / 3)) {
                            val x = shown.left + shown.width * third
                            val y = shown.top + shown.height * third
                            drawLine(thirds, Offset(x, shown.top), Offset(x, shown.bottom), strokeWidth = 0.5.dp.toPx())
                            drawLine(thirds, Offset(shown.left, y), Offset(shown.right, y), strokeWidth = 0.5.dp.toPx())
                        }
                    }
                    val arm = CROP_ARM_DP.dp.toPx()
                    val corners = listOf(
                        Triple(shown.left, shown.top, Offset(1f, 1f)),
                        Triple(shown.right, shown.top, Offset(-1f, 1f)),
                        Triple(shown.left, shown.bottom, Offset(1f, -1f)),
                        Triple(shown.right, shown.bottom, Offset(-1f, -1f)),
                    )
                    for ((x, y, direction) in corners) {
                        val corner = Path().apply {
                            moveTo(x + direction.x * arm, y)
                            lineTo(x, y)
                            lineTo(x, y + direction.y * arm)
                        }
                        drawPath(corner, Color.White, style = Stroke(width = 3.dp.toPx(), cap = StrokeCap.Square))
                    }
                }
            }
        }
        Column(
            Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            KitText(crop.straighten_label, KitType.Meta, Surface.body)
            Slider(
                value = straighten,
                onValueChange = { straighten = it.roundToInt().toFloat() },
                onValueChangeFinished = { send(committed, straighten.roundToInt()) },
                valueRange = -STRAIGHTEN_LIMIT.toFloat()..STRAIGHTEN_LIMIT.toFloat(),
                steps = STRAIGHTEN_LIMIT * 2 - 1,
                colors = SliderDefaults.colors(
                    thumbColor = appAccent().fill,
                    activeTrackColor = appAccent().fill,
                ),
                modifier = Modifier
                    .semantics { contentDescription = crop.straighten_label }
                    .testTag("${crop.selector_id}-straighten"),
            )
        }
    }
}

/** The turned photo fitted in [frame]: a tilted photo grows until it still covers its frame. */
@Composable
private fun CropPhoto(crop: RoomPhotoCrop, aspect: Float, straighten: Float, path: String?, frame: Rect, scale: Float) {
    val sideways = crop.quarters % 2 == 1
    val tilt = (crop.quarters % 4).toFloat() * 90f + straighten
    val radians = abs(straighten) * Math.PI.toFloat() / 180f
    val cover = cos(radians) + sin(radians) * max(aspect, 1f / aspect)
    val frameW = frame.width / scale
    val frameH = frame.height / scale
    Box(
        Modifier
            .offset { IntOffset(frame.left.roundToInt(), frame.top.roundToInt()) }
            .size(frameW.dp, frameH.dp)
            .clipToBounds(),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier
                .size((if (sideways) frameH else frameW).dp, (if (sideways) frameW else frameH).dp)
                .graphicsLayer {
                    scaleX = (if (crop.flip_horizontal) -1f else 1f) * cover
                    scaleY = cover
                    rotationZ = tilt
                }
                .clipToBounds()
                .background(hueColor(crop.photo?.hue_key.orEmpty())),
        ) {
            if (!path.isNullOrEmpty()) ContentImage(path = path)
        }
    }
}
