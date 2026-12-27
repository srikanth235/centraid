package org.centraid.android.room

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.clip
import org.centraid.android.kit.kitCard
import org.centraid.design.CentraidScale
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
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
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
import org.centraid.android.kit.ContentImage
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.hueColor
import org.centraid.android.theme.centraidColor
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.roundToInt
import kotlin.math.sin

private data class CropBox(val x: Float, val y: Float, val w: Float, val h: Float)

private const val CROP_MIN_HEIGHT_DP = 240
private const val CROP_ARM_DP = 18
private const val STRAIGHTEN_LIMIT = 15

/**
 * THE PHOTO EDITOR'S CROP, the fifth canvas (owner ruling 2026-12-01): the photo as Rust turned and
 * flipped it, a crop frame the member drags to move and pinches to resize, keeping its shape, and a
 * straighten slider. Each gesture sends one `photo_crop` event when it ends; Rust keeps the frame
 * inside the photo and answers with the frame it kept.
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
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
    val committed = CropBox(
        x = crop.crop_x_milli / 1000f,
        y = crop.crop_y_milli / 1000f,
        w = max(crop.crop_w_milli, 1) / 1000f,
        h = max(crop.crop_h_milli, 1) / 1000f,
    )

    fun send(milli: CropBox, tilt: Int) {
        onCanvas(
            RoomCanvasEvent(
                selector_id = crop.selector_id,
                photo_crop = RoomPhotoCropped(
                    crop_x_milli = max(0, (milli.x * 1000).roundToInt()),
                    crop_y_milli = max(0, (milli.y * 1000).roundToInt()),
                    crop_w_milli = max(0, (milli.w * 1000).roundToInt()),
                    crop_h_milli = max(0, (milli.h * 1000).roundToInt()),
                    straighten = tilt,
                ),
            ),
        )
    }

    Column(
        modifier.fillMaxWidth().padding(vertical = 8.dp).testTag("block-photo-crop"),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (!crop.slider_only) BoxWithConstraints(Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER)) {
            val widthPx = constraints.maxWidth.toFloat()
            val inset = with(density) { 12.dp.toPx() }
            val minHeight = with(density) { CROP_MIN_HEIGHT_DP.dp.toPx() }
            // The controls under the canvas stay on screen.
            val tallest = with(density) { (LocalConfiguration.current.screenHeightDp * 0.45f).dp.toPx() }
            val heightPx = max(minHeight, (widthPx - inset * 2) / aspect + inset * 2).coerceAtMost(max(minHeight, tallest))
            val room = Pair(max(widthPx - inset * 2, 1f), max(heightPx - inset * 2, 1f))
            var frameW = room.first
            var frameH = frameW / aspect
            if (frameH > room.second) {
                frameH = room.second
                frameW = frameH * aspect
            }
            val frame = CropBox((widthPx - frameW) / 2, (heightPx - frameH) / 2, frameW, frameH)

            fun live(): CropBox {
                val base = CropBox(
                    x = frame.x + committed.x * frame.w,
                    y = frame.y + committed.y * frame.h,
                    w = committed.w * frame.w,
                    h = committed.h * frame.h,
                )
                val scale = minOf(pinch, frame.w / max(base.w, 1f), frame.h / max(base.h, 1f))
                val width = base.w * scale
                val height = base.h * scale
                val originX = (base.x + base.w / 2 - width / 2 + dragX).coerceIn(frame.x, max(frame.x, frame.x + frame.w - width))
                val originY = (base.y + base.h / 2 - height / 2 + dragY).coerceIn(frame.y, max(frame.y, frame.y + frame.h - height))
                return CropBox(originX, originY, width, height)
            }

            fun finish() {
                val now = live()
                val milli = CropBox(
                    x = (now.x - frame.x) / frame.w,
                    y = (now.y - frame.y) / frame.h,
                    w = now.w / frame.w,
                    h = now.h / frame.h,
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
                    .clip(RoundedCornerShape(CentraidScale.cardRadius.dp))
                    .background(centraidColor("stage"))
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
                    .messageAnchor()
                    .testTag(crop.selector_id),
            ) {
                CropPhoto(crop, aspect, straighten, path, frame, density.density)
                Canvas(Modifier.fillMaxWidth().height(with(density) { heightPx.toDp() })) {
                    val shade = Color.Black.copy(alpha = 0.5f)
                    val cropRight = shown.x + shown.w
                    val cropBottom = shown.y + shown.h
                    drawRect(shade, Offset(frame.x, frame.y), Size(frame.w, shown.y - frame.y))
                    drawRect(shade, Offset(frame.x, cropBottom), Size(frame.w, frame.y + frame.h - cropBottom))
                    drawRect(shade, Offset(frame.x, shown.y), Size(shown.x - frame.x, shown.h))
                    drawRect(shade, Offset(cropRight, shown.y), Size(frame.x + frame.w - cropRight, shown.h))
                    drawRect(Color.White, Offset(shown.x, shown.y), Size(shown.w, shown.h), style = Stroke(width = 1.dp.toPx()))
                    val thirds = Color.White.copy(alpha = 0.6f)
                    for (third in listOf(1f / 3, 2f / 3)) {
                        val lineX = shown.x + shown.w * third
                        val lineY = shown.y + shown.h * third
                        drawLine(thirds, Offset(lineX, shown.y), Offset(lineX, shown.y + shown.h), strokeWidth = 0.5.dp.toPx())
                        drawLine(thirds, Offset(shown.x, lineY), Offset(shown.x + shown.w, lineY), strokeWidth = 0.5.dp.toPx())
                    }
                    val arm = CROP_ARM_DP.dp.toPx()
                    val corners = listOf(
                        Triple(shown.x, shown.y, Offset(1f, 1f)),
                        Triple(shown.x + shown.w, shown.y, Offset(-1f, 1f)),
                        Triple(shown.x, shown.y + shown.h, Offset(1f, -1f)),
                        Triple(shown.x + shown.w, shown.y + shown.h, Offset(-1f, -1f)),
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
        if (!crop.slider_only && crop.hint.isNotEmpty()) {
            Box(Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER), contentAlignment = Alignment.Center) {
                KitText(crop.hint, KitType.Meta, Surface.meta)
            }
        }
        if (crop.straighten_label.isNotEmpty()) Column(
            Modifier
                .fillMaxWidth()
                .padding(horizontal = KitGeometry.GUTTER)
                .kitCard()
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            KitText(crop.straighten_label, KitType.Row, Surface.ink)
            Slider(
                value = straighten,
                onValueChange = { straighten = it.roundToInt().toFloat() },
                onValueChangeFinished = { send(committed, straighten.roundToInt()) },
                valueRange = -STRAIGHTEN_LIMIT.toFloat()..STRAIGHTEN_LIMIT.toFloat(),
                steps = STRAIGHTEN_LIMIT * 2 - 1,
                thumb = {
                    Box(
                        Modifier
                            .size(28.dp)
                            .background(Surface.card, CircleShape)
                            .border(1.dp, Surface.border, CircleShape),
                    )
                },
                // Straighten has its zero in the middle, so the fill grows from there.
                track = {
                    val fill = appAccent().fill
                    val rail = Surface.border
                    Canvas(Modifier.fillMaxWidth().height(4.dp)) {
                        val y = size.height / 2f
                        val mid = size.width / 2f
                        val at = mid + mid * straighten / STRAIGHTEN_LIMIT
                        drawLine(rail, Offset(0f, y), Offset(size.width, y), size.height, StrokeCap.Round)
                        drawLine(fill, Offset(mid, y), Offset(at, y), size.height, StrokeCap.Round)
                    }
                },
                modifier = Modifier
                    .semantics { contentDescription = crop.straighten_label }
                    .testTag("${crop.selector_id}-straighten"),
            )
        }
    }
}

/** The turned photo fitted in [frame]: a tilted photo grows until it still covers its frame. */
@Composable
private fun CropPhoto(crop: RoomPhotoCrop, aspect: Float, straighten: Float, path: String?, frame: CropBox, scale: Float) {
    val sideways = crop.quarters % 2 == 1
    val tilt = (crop.quarters % 4).toFloat() * 90f + straighten
    val radians = abs(straighten) * Math.PI.toFloat() / 180f
    val cover = cos(radians) + sin(radians) * max(aspect, 1f / aspect)
    val frameW = frame.w / scale
    val frameH = frame.h / scale
    Box(
        Modifier
            .offset { IntOffset(frame.x.roundToInt(), frame.y.roundToInt()) }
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
