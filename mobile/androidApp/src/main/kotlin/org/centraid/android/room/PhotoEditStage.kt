package org.centraid.android.room

import android.graphics.Paint
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.scrollBy
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.constrainHeight
import androidx.compose.ui.unit.constrainWidth
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomPhotoCrop
import centraid.core.v1.RoomPhotoCropped
import centraid.core.v1.RoomPhotoHistogram
import centraid.core.v1.RoomPhotoMeasured
import centraid.core.v1.RoomPhotoStage
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.FilmFacts
import org.centraid.android.kit.FilmSurface
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.KitWords
import org.centraid.android.kit.LocalFilmPreview
import org.centraid.android.kit.PhotoColours
import org.centraid.android.kit.PhotoEditJobs
import org.centraid.android.kit.PhotoEditPlan
import org.centraid.android.kit.PhotoEditPreview
import org.centraid.android.kit.PhotoPreviewPixels
import org.centraid.android.kit.PhotoSize
import org.centraid.android.kit.Surface
import org.centraid.android.kit.drawMarks
import org.centraid.android.kit.filmUri
import org.centraid.android.kit.hueColor
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.rememberFilmPreview
import org.centraid.android.theme.centraidColor
import org.centraid.design.CentraidScale

private const val MOST_EDGE = 1600
private const val LEAST_CROP = 0.05f
private val LEAST_STAGE = 240.dp

internal fun isPhotoStage(block: RoomBlock): Boolean = block.photo_crop?.let { it.slider == null && it.trim == null } == true

/** The stage takes what the page's other blocks leave of it; the page scrolls once that is too little. */
@Composable
internal fun PhotoEditPage(blocks: List<RoomBlock>, foot: Dp, block: @Composable (RoomBlock, Modifier) -> Unit) {
    val writing by PhotoEditJobs.writing.collectAsState(false)
    val view = LocalView.current
    DisposableEffect(view, writing) {
        view.keepScreenOn = writing
        onDispose { view.keepScreenOn = false }
    }
    CompositionLocalProvider(LocalFilmPreview provides rememberFilmPreview()) { PhotoEditColumn(blocks, foot, block) }
}

@Composable
private fun PhotoEditColumn(blocks: List<RoomBlock>, foot: Dp, block: @Composable (RoomBlock, Modifier) -> Unit) {
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val page = constraints.maxHeight
        Layout(
            content = { blocks.forEach { one -> Box(propagateMinConstraints = true) { block(one, Modifier) } } },
            modifier = Modifier.verticalScroll(rememberScrollState()).testTag("room-scroll-content"),
        ) { parts, limits ->
            val free = limits.copy(minHeight = 0)
            val at = blocks.indexOfFirst(::isPhotoStage)
            val rest = parts.mapIndexed { index, part -> if (index == at) null else part.measure(free) }
            val used = rest.sumOf { it?.height ?: 0 } + foot.roundToPx()
            val tall = max(page - used, LEAST_STAGE.roundToPx())
            val stage = parts[at].measure(limits.copy(minHeight = tall, maxHeight = tall))
            layout(limits.maxWidth, tall + used) {
                var top = 0
                rest.forEach { part ->
                    val shown = part ?: stage
                    shown.placeRelative(0, top)
                    top += shown.height
                }
            }
        }
    }
}

@Composable
internal fun PhotoEditBlock(
    crop: RoomPhotoCrop,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
    modifier: Modifier = Modifier,
) {
    val slider = crop.slider
    val trim = crop.trim
    when {
        slider != null -> PhotoSliderCard(slider, crop.selector_id, onCanvas, modifier)
        trim != null -> FilmStrip(trim, crop.selector_id, onTap, onCanvas, modifier)
        else -> PhotoEditStage(crop, onTap, onChange, onCanvas, modifier)
    }
}

/** Where the photo lies on the stage: the frame the member sees, and the whole turned photo it is cut from. */
internal data class PhotoEditPlace(val frame: Rect, val whole: Rect) {
    companion object {
        fun of(crop: RoomPhotoCrop, stage: Size, inset: Float): PhotoEditPlace {
            val cropping = crop.stage == RoomPhotoStage.ROOM_PHOTO_STAGE_CROP
            val aspect = if (cropping) crop.aspect_milli else crop.finished_aspect_milli
            val shape = if (aspect > 0) aspect / 1000f else 1f
            val edge = if (cropping) inset else 0f
            val width = min(max(stage.width - edge * 2, 1f), max(stage.height - edge * 2, 1f) * shape)
            val size = Size(width, width / shape)
            val frame = Rect(Offset((stage.width - size.width) / 2, (stage.height - size.height) / 2), size)
            if (cropping) return PhotoEditPlace(frame, frame)
            val wide = size.width * 1000 / max(crop.crop_w_milli, 1)
            val high = size.height * 1000 / max(crop.crop_h_milli, 1)
            val corner = frame.topLeft - Offset(wide * crop.crop_x_milli / 1000, high * crop.crop_y_milli / 1000)
            return PhotoEditPlace(frame, Rect(corner, Size(wide, high)))
        }
    }
}

/** The photo being edited, drawn by the same steps as the copy that is saved. */
@Composable
private fun PhotoEditStage(
    crop: RoomPhotoCrop,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
    modifier: Modifier,
) {
    val density = LocalDensity.current
    var holding by remember { mutableStateOf(false) }
    val bare = holding && crop.compare != null
    Column(
        modifier.fillMaxWidth().padding(vertical = 8.dp).testTag("block-photo-crop"),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        BoxWithConstraints(
            Modifier
                .weight(1f)
                .heightIn(min = LEAST_STAGE)
                .fillMaxWidth()
                .padding(horizontal = KitGeometry.GUTTER)
                .clip(RoundedCornerShape(CentraidScale.cardRadius.dp))
                .background(centraidColor("stage"))
                .messageAnchor(),
        ) {
            val high = if (constraints.hasBoundedHeight) constraints.maxHeight else constraints.minHeight
            val stage = Size(constraints.maxWidth.toFloat(), high.toFloat())
            val place = PhotoEditPlace.of(crop, stage, with(density) { 12.dp.toPx() })
            CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
                PhotoEditPicture(crop, place, stage, bare, onCanvas)
                when {
                    crop.stage == RoomPhotoStage.ROOM_PHOTO_STAGE_CROP -> PhotoCropFrame(crop, place.frame, onCanvas)
                    crop.stage == RoomPhotoStage.ROOM_PHOTO_STAGE_DRAW -> PhotoDrawLayer(crop, place.frame, onTap, onChange, onCanvas)
                    crop.cut != null -> FilmTouch(crop, place.frame)
                    else -> Box(
                        Modifier
                            .fillMaxSize()
                            .pointerInput(Unit) {
                                detectTapGestures(
                                    onPress = {
                                        holding = true
                                        tryAwaitRelease()
                                        holding = false
                                    },
                                )
                            }
                            .semantics { contentDescription = crop.photo?.alt.orEmpty() }
                            .testTag(crop.selector_id),
                    )
                }
                StageCorners(crop, place.frame, bare, onTap)
            }
        }
        if (crop.hint.isNotEmpty()) {
            Box(Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER).clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
                KitText(crop.hint, KitType.Meta, Surface.meta, textAlign = TextAlign.Center)
            }
        }
    }
}

@Composable
private fun PhotoEditPicture(crop: RoomPhotoCrop, place: PhotoEditPlace, stage: Size, bare: Boolean, onCanvas: (RoomCanvasEvent) -> Unit) {
    val preview = rememberEditPreview(crop, max(stage.width, stage.height).roundToInt(), onCanvas)
    val colours = remember(crop.colours, bare) { if (bare) PhotoColours.NONE else PhotoColours.of(crop.colours) }
    LaunchedEffect(preview, colours) { preview.show(colours) }
    val plan = remember(crop) { PhotoEditPlan.of(crop, whole = crop.stage == RoomPhotoStage.ROOM_PHOTO_STAGE_CROP) }
    val empty = hueColor(crop.photo?.hue_key.orEmpty())
    val paint = remember { Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG) }
    Canvas(Modifier.fillMaxSize().clearAndSetSemantics {}) {
        val frame = place.frame
        clipRect(frame.left, frame.top, frame.right, frame.bottom) {
            val pixels = preview.pixels
            val image = preview.image
            if (image == null || pixels == null) {
                drawRect(empty, frame.topLeft, frame.size)
            } else {
                val whole = place.whole
                val matrix = plan.onto(pixels.size, whole.left, whole.top, whole.width, whole.height)
                drawIntoCanvas { it.nativeCanvas.drawBitmap(image, matrix, paint) }
            }
            if (!bare && crop.stage != RoomPhotoStage.ROOM_PHOTO_STAGE_DRAW) drawing(crop, frame)
        }
    }
    if (crop.cut != null) FilmPicture(crop, plan, place, colours)
}

/** The playing video over its still, moved by the same steps: the stage clips it, the plan turns and cuts it. */
@Composable
private fun FilmPicture(crop: RoomPhotoCrop, plan: PhotoEditPlan, place: PhotoEditPlace, colours: PhotoColours) {
    val film = LocalFilmPreview.current ?: return
    LaunchedEffect(film, colours) { film.colour(colours) }
    LaunchedEffect(film, film.facts, crop.cut) { crop.cut?.let(film::keep) }
    LaunchedEffect(film, crop.play_label.isEmpty()) { if (crop.play_label.isEmpty()) film.pause() }
    val player = film.player ?: return
    val whole = place.whole
    val sideways = plan.quarters % 2 == 1
    val upright = PhotoSize(
        (if (sideways) whole.height else whole.width).roundToInt().coerceAtLeast(1),
        (if (sideways) whole.width else whole.height).roundToInt().coerceAtLeast(1),
    )
    val frame = place.frame
    val matrix = plan.onto(upright, whole.left, whole.top, whole.width, whole.height)
    FilmSurface(
        player,
        Modifier
            .drawWithContent {
                clipRect(frame.left, frame.top, frame.right, frame.bottom) {
                    drawIntoCanvas {
                        val canvas = it.nativeCanvas
                        canvas.save()
                        canvas.concat(matrix)
                        this@drawWithContent.drawContent()
                        canvas.restore()
                    }
                }
            }
            .layout { content, limits ->
                val shown = content.measure(Constraints.fixed(upright.width, upright.height))
                layout(limits.constrainWidth(shown.width), limits.constrainHeight(shown.height)) { shown.place(0, 0) }
            }
            .clearAndSetSemantics {},
    )
}

/** The picture plays or stops where it is touched; its key stays for a screen reader while it plays. */
@Composable
private fun FilmTouch(crop: RoomPhotoCrop, frame: Rect) {
    val film = LocalFilmPreview.current ?: return
    val plays = crop.play_label.isNotEmpty() && film.player != null
    Box(
        Modifier
            .fillMaxSize()
            .pointerInput(film, plays) { detectTapGestures(onTap = { if (plays) film.toggle() }) }
            .semantics { contentDescription = crop.photo?.alt.orEmpty() }
            .testTag(crop.selector_id),
    )
    if (!plays) return
    Box(
        Modifier
            .offset {
                IntOffset((frame.center.x - 32.dp.toPx()).roundToInt(), (frame.center.y - 32.dp.toPx()).roundToInt())
            }
            .size(64.dp)
            .clip(CircleShape)
            .clickable(role = Role.Button, onClick = film::toggle)
            .semantics { contentDescription = if (film.playing) KitWords.PAUSE else crop.play_label }
            .testTag("${crop.selector_id}-play"),
        contentAlignment = Alignment.Center,
    ) {
        if (!film.playing) {
            Box(Modifier.fillMaxSize().background(Surface.card.copy(alpha = 0.9f)), contentAlignment = Alignment.Center) {
                CentraidIcon("Play", tint = Surface.ink, size = 26.dp)
            }
        }
    }
}

private fun DrawScope.drawing(crop: RoomPhotoCrop, frame: Rect) = drawIntoCanvas {
    val canvas = it.nativeCanvas
    canvas.save()
    canvas.translate(frame.left, frame.top)
    drawMarks(crop.drawing, canvas, frame.width, frame.height)
    canvas.restore()
}

/** Reads the photo once, tells the core its size and its brightness, and keeps the colours up to date. */
@Composable
private fun rememberEditPreview(crop: RoomPhotoCrop, stage: Int, onCanvas: (RoomCanvasEvent) -> Unit): PhotoEditPreview {
    val resolver = LocalRoomPhotoContentResolver.current
    val media = LocalContext.current.contentResolver
    val ref = crop.photo?.ref.orEmpty()
    val preview = remember(resolver.scopeKey, ref) { PhotoEditPreview() }
    val edge = min(stage, MOST_EDGE)
    val told by rememberUpdatedState(onCanvas)
    val film = LocalFilmPreview.current
    val filmed = crop.cut != null
    LaunchedEffect(preview, edge > 0) {
        if (edge <= 0 || resolver.scopeKey.isEmpty() || !shouldResolvePhotoReference(ref)) return@LaunchedEffect
        if (filmed) {
            val uri = resolver.resolveVideo(ref)?.let(::filmUri)
            launch { preview.loaded(uri?.let { PhotoPreviewPixels.load(media, it.toString(), edge) }) }
            uri?.let { film?.open(it) }?.let {
                told(RoomCanvasEvent(selector_id = crop.selector_id, photo_measured = it.measured()))
            }
            return@LaunchedEffect
        }
        val path = resolver.resolve(listOf(ref))[ref]
        coroutineScope {
            val size = async { path?.let { PhotoPreviewPixels.measured(media, it) } }
            preview.loaded(path?.let { PhotoPreviewPixels.load(media, it, edge) })
            size.await()?.let {
                told(RoomCanvasEvent(selector_id = crop.selector_id, photo_measured = RoomPhotoMeasured(width = it.width, height = it.height)))
            }
        }
    }
    LaunchedEffect(preview, preview.pixels) { preview.keepUp() }
    LaunchedEffect(preview, crop.histogram_wanted, preview.pixels, preview.failed) {
        if (!crop.histogram_wanted || (preview.pixels == null && !preview.failed)) return@LaunchedEffect
        val counts = withContext(Dispatchers.Default) { preview.pixels?.brightness() ?: List(256) { 0 } }
        told(RoomCanvasEvent(selector_id = crop.selector_id, photo_histogram = RoomPhotoHistogram(counts = counts)))
    }
    return preview
}

@Composable
private fun StageCorners(crop: RoomPhotoCrop, frame: Rect, bare: Boolean, onTap: (String) -> Unit) {
    if (crop.badge.isNotEmpty() && !bare) {
        PhotoStagePill(
            crop.badge,
            modifier = Modifier.offset {
                IntOffset((frame.left + 12.dp.toPx()).roundToInt(), (frame.top + 12.dp.toPx()).roundToInt())
            },
        )
    }
    crop.compare?.let { key ->
        PhotoStageKey(
            key, onTap,
            Modifier.offset {
                IntOffset((frame.right - 56.dp.toPx()).roundToInt(), (frame.top + 8.dp.toPx()).roundToInt())
            },
        )
    }
}

/** A word on the photo itself ("Fixed", "Live"). */
@Composable
internal fun PhotoStagePill(label: String, modifier: Modifier = Modifier, icon: String = "") {
    Row(
        modifier
            .heightIn(min = 28.dp)
            .background(Surface.card, CircleShape)
            .padding(start = if (icon.isEmpty()) 12.dp else 9.dp, end = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon.isNotEmpty()) CentraidIcon(icon, tint = Surface.ink, size = 18.dp)
        Text(label, style = kitTextStyle(KitType.Meta), fontWeight = FontWeight.SemiBold, color = Surface.ink, maxLines = 1)
    }
}

/** A round key on the photo itself. */
@Composable
internal fun PhotoStageKey(action: RoomAction, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    Box(
        modifier
            .size(48.dp)
            .clip(CircleShape)
            .clickable(enabled = action.enabled, role = Role.Button) { onTap(action.selector_id) }
            .semantics { contentDescription = action.label }
            .testTag(action.selector_id),
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(44.dp).background(Surface.card, CircleShape), contentAlignment = Alignment.Center) {
            CentraidIcon(action.icon, tint = Surface.ink, size = 18.dp)
        }
    }
}

private fun FilmFacts.measured() = RoomPhotoMeasured(
    width = upright.width,
    height = upright.height,
    length_ms = lengthMs,
    high_dynamic_range = highDynamicRange,
    standard_range_only = standardRangeOnly,
    silent = silent,
)

private sealed interface CropGrip {
    data object Inside : CropGrip
    data class Corner(val right: Boolean, val bottom: Boolean) : CropGrip
}

private fun Rect.within(across: Float, down: Float): Rect {
    val left = (left + across).coerceIn(0f, max(1 - width, 0f))
    val top = (top + down).coerceIn(0f, max(1 - height, 0f))
    return Rect(Offset(left, top), size)
}

private fun Rect.sized(by: Float): Rect {
    val least = max(LEAST_CROP / width, LEAST_CROP / height)
    val scale = by.coerceAtLeast(least).coerceAtMost(min(1 / width, 1 / height))
    val size = Size(width * scale, height * scale)
    return Rect(Offset(center.x - size.width / 2, center.y - size.height / 2), size).within(0f, 0f)
}

/** The opposite corner stays where it is. */
private fun Rect.pulled(corner: CropGrip.Corner, travel: Offset): Rect {
    val across = if (corner.right) travel.x else -travel.x
    val down = if (corner.bottom) travel.y else -travel.y
    val wanted = max((width + across) / width, (height + down) / height)
    val least = max(LEAST_CROP / width, LEAST_CROP / height)
    val widest = (if (corner.right) 1 - left else right) / width
    val highest = (if (corner.bottom) 1 - top else bottom) / height
    val scale = wanted.coerceAtLeast(least).coerceAtMost(min(widest, highest))
    val size = Size(width * scale, height * scale)
    return Rect(
        Offset(if (corner.right) left else right - size.width, if (corner.bottom) top else bottom - size.height), size,
    )
}

/** The crop over the whole turned photo: dragged to move it, pinched or pulled by a corner to resize it, in its shape. */
@Composable
private fun PhotoCropFrame(crop: RoomPhotoCrop, frame: Rect, onCanvas: (RoomCanvasEvent) -> Unit) {
    val kept = Rect(
        Offset(crop.crop_x_milli / 1000f, crop.crop_y_milli / 1000f),
        Size(max(crop.crop_w_milli, 1) / 1000f, max(crop.crop_h_milli, 1) / 1000f),
    )
    var grip by remember { mutableStateOf<CropGrip>(CropGrip.Inside) }
    var travel by remember { mutableStateOf(Offset.Zero) }
    var pinch by remember { mutableFloatStateOf(1f) }
    val shown = when (val grip = grip) {
        is CropGrip.Corner -> kept.pulled(grip, travel)
        CropGrip.Inside -> if (pinch == 1f && travel == Offset.Zero) kept else kept.sized(pinch).within(travel.x, travel.y)
    }
    fun onStage(part: Rect) = Rect(
        Offset(frame.left + part.left * frame.width, frame.top + part.top * frame.height),
        Size(part.width * frame.width, part.height * frame.height),
    )
    fun send(part: Rect) {
        fun milli(value: Float) = max(0, (value * 1000).roundToInt())
        onCanvas(
            RoomCanvasEvent(
                selector_id = crop.selector_id,
                photo_crop = RoomPhotoCropped(
                    crop_x_milli = milli(part.left),
                    crop_y_milli = milli(part.top),
                    crop_w_milli = milli(part.width),
                    crop_h_milli = milli(part.height),
                ),
            ),
        )
    }
    val finish by rememberUpdatedState {
        val part = shown
        grip = CropGrip.Inside
        travel = Offset.Zero
        pinch = 1f
        if (part != kept) send(part)
    }
    val now by rememberUpdatedState(kept)
    val area by rememberUpdatedState(frame)
    Canvas(
        Modifier
            .fillMaxSize()
            .pointerInput(Unit) {
                awaitEachGesture {
                    val first = awaitFirstDown(requireUnconsumed = false)
                    grip = taken(first.position, now, area, 28.dp.toPx())
                    do {
                        val event = awaitPointerEvent()
                        if (event.changes.count { it.pressed } > 1 && grip != CropGrip.Inside) {
                            grip = CropGrip.Inside
                            travel = Offset.Zero
                        }
                        val pan = event.calculatePan()
                        pinch = max(pinch * event.calculateZoom(), LEAST_CROP)
                        travel += Offset(pan.x / area.width, pan.y / area.height)
                        event.changes.forEach { it.consume() }
                    } while (event.changes.any { it.pressed })
                    finish()
                }
            }
            .onKeyEvent { press ->
                val next = when (press.key) {
                    Key.DirectionLeft -> now.within(-0.02f, 0f)
                    Key.DirectionRight -> now.within(0.02f, 0f)
                    Key.DirectionUp -> now.within(0f, -0.02f)
                    Key.DirectionDown -> now.within(0f, 0.02f)
                    Key.Plus, Key.Equals, Key.NumPadAdd -> now.sized(1.1f)
                    Key.Minus, Key.NumPadSubtract -> now.sized(1 / 1.1f)
                    else -> null
                }
                if (next != null && press.type == KeyEventType.KeyDown) send(next)
                next != null
            }
            .focusable()
            .semantics {
                contentDescription = listOf(crop.photo?.alt.orEmpty(), crop.hint).filter(String::isNotEmpty).joinToString(". ")
                stateDescription = "${(shown.width * 100).roundToInt()} × ${(shown.height * 100).roundToInt()}%"
                val larger = max(kept.width, kept.height)
                progressBarRangeInfo = ProgressBarRangeInfo(larger, LEAST_CROP..1f)
                setProgress { wanted ->
                    send(now.sized(wanted / max(now.width, now.height)))
                    true
                }
                scrollBy { x, y ->
                    send(now.within(x / area.width, y / area.height))
                    true
                }
            }
            .testTag(crop.selector_id),
    ) { cropFrame(frame, onStage(shown)) }
}

private fun taken(at: Offset, kept: Rect, frame: Rect, most: Float): CropGrip {
    val left = frame.left + kept.left * frame.width
    val top = frame.top + kept.top * frame.height
    val wide = kept.width * frame.width
    val high = kept.height * frame.height
    val reach = min(most, min(wide, high) / 3)
    val right = abs(at.x - left - wide) < reach
    val bottom = abs(at.y - top - high) < reach
    if (!right && abs(at.x - left) >= reach) return CropGrip.Inside
    if (!bottom && abs(at.y - top) >= reach) return CropGrip.Inside
    return CropGrip.Corner(right, bottom)
}

private fun DrawScope.cropFrame(frame: Rect, shown: Rect) {
    val shade = Path().apply {
        fillType = PathFillType.EvenOdd
        addRect(frame)
        addRect(shown)
    }
    drawPath(shade, Color.Black.copy(alpha = 0.5f))
    drawRect(Color.White, shown.topLeft, shown.size, style = Stroke(1.dp.toPx()))
    val thirds = Color.White.copy(alpha = 0.6f)
    for (third in listOf(1f / 3, 2f / 3)) {
        val x = shown.left + shown.width * third
        val y = shown.top + shown.height * third
        drawLine(thirds, Offset(x, shown.top), Offset(x, shown.bottom), 0.5.dp.toPx())
        drawLine(thirds, Offset(shown.left, y), Offset(shown.right, y), 0.5.dp.toPx())
    }
    val arm = 18.dp.toPx()
    val corners = Path()
    for ((corner, way) in listOf(
        shown.topLeft to Offset(1f, 1f),
        shown.topRight to Offset(-1f, 1f),
        shown.bottomLeft to Offset(1f, -1f),
        shown.bottomRight to Offset(-1f, -1f),
    )) {
        corners.moveTo(corner.x + way.x * arm, corner.y)
        corners.lineTo(corner.x, corner.y)
        corners.lineTo(corner.x, corner.y + way.y * arm)
    }
    drawPath(corners, Color.White, style = Stroke(3.dp.toPx(), cap = StrokeCap.Square))
}
