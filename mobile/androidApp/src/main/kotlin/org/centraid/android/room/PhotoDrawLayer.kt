package org.centraid.android.room

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomPhotoCrop
import centraid.core.v1.RoomPhotoDrawTool
import centraid.core.v1.RoomPhotoDrawing
import centraid.core.v1.RoomPhotoDrawn
import centraid.core.v1.RoomPhotoMark
import centraid.core.v1.RoomPhotoPath
import centraid.core.v1.RoomPhotoPoint
import centraid.core.v1.RoomPhotoResized
import centraid.core.v1.RoomPhotoStroke
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.MARK_LINE_HEIGHT
import org.centraid.android.kit.MARK_UNITS
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.boxOf
import org.centraid.android.kit.drawMarks

/** Twice as wide as the core's eraser reaches to either side. */
private const val ERASER_WIDTH = 240
private const val LEAST_WORDS = 50f

private sealed interface DrawGrip {
    data object None : DrawGrip
    data object Draw : DrawGrip
    data object Erase : DrawGrip
    data class Move(val mark: String, val centre: Offset) : DrawGrip
    data class Resize(val mark: String, val centre: Offset, val size: Int) : DrawGrip
}

private sealed interface DrawHeld {
    data class Moved(val mark: String, val by: Offset) : DrawHeld
    data class Resized(val mark: String, val size: Int) : DrawHeld
}

/** Places go to the core in ten-thousandths of the finished frame; what the finger draws stays until the core answers. */
@Stable
private class DrawHand : PdfTouches {
    lateinit var drawing: RoomPhotoDrawing
    lateinit var send: (RoomPhotoDrawn) -> Unit
    lateinit var leaveField: () -> Unit
    var frame by mutableStateOf(Rect.Zero)
    var dp = 1f
    var path by mutableStateOf(emptyList<Offset>())
    var held by mutableStateOf<DrawHeld?>(null)
    var released by mutableIntStateOf(0)
    private var grip: DrawGrip = DrawGrip.None
    private var start = Offset.Zero
    private var travelled = false

    private val typing get() = drawing.marks.any { it.words?.entry != null }
    private val chosen get() = drawing.marks.firstOrNull { it.selected }

    fun shown(): List<RoomPhotoMark> {
        val marks = drawing.marks.filter { it.words?.entry == null }.map(::drawn)
        if (path.isEmpty()) return marks
        val points = path.flatMap { listOf(it.x.roundToInt(), it.y.roundToInt()) }
        val pen = drawing.pen
        val live = if (drawing.tool == RoomPhotoDrawTool.ROOM_PHOTO_DRAW_TOOL_ERASER || pen == null) {
            RoomPhotoMark(rgb = 0xffffff, opacity_percent = 60, stroke = RoomPhotoStroke(width = ERASER_WIDTH, points = points))
        } else {
            pen.copy(stroke = RoomPhotoStroke(width = pen.stroke?.width ?: 0, points = points))
        }
        return marks + live
    }

    private fun drawn(mark: RoomPhotoMark): RoomPhotoMark = when (val held = held) {
        is DrawHeld.Moved -> if (held.mark != mark.id) mark else mark.moved(held.by)
        is DrawHeld.Resized -> if (held.mark != mark.id) mark else mark.copy(words = mark.words?.copy(size = held.size))
        null -> mark
    }

    private fun RoomPhotoMark.moved(by: Offset): RoomPhotoMark {
        val across = by.x.roundToInt()
        val down = by.y.roundToInt()
        return copy(
            words = words?.let { it.copy(x = it.x + across, y = it.y + down) },
            stroke = stroke?.let { line ->
                line.copy(points = line.points.mapIndexed { at, part -> part + if (at % 2 == 0) across else down })
            },
        )
    }

    fun box(mark: RoomPhotoMark): Rect {
        val box = boxOf(drawn(mark), frame.width, frame.height) ?: return Rect.Zero
        return Rect(box.x - box.halfWidth, box.y - box.halfHeight, box.x + box.halfWidth, box.y + box.halfHeight)
            .translate(frame.topLeft)
    }

    private fun units(at: Offset) =
        Offset((at.x - frame.left) / frame.width * MARK_UNITS, (at.y - frame.top) / frame.height * MARK_UNITS)

    private fun place(at: Offset) =
        Offset(frame.left + at.x / MARK_UNITS * frame.width, frame.top + at.y / MARK_UNITS * frame.height)

    private fun told() = RoomPhotoPath(points = path.flatMap { listOf(it.x.roundToInt(), it.y.roundToInt()) })

    fun settle() {
        path = emptyList()
        held = null
    }

    override fun down(at: Offset) {
        settle()
        start = at
        travelled = false
        grip = gripAt(at)
    }

    private fun gripAt(at: Offset): DrawGrip {
        if (typing) return DrawGrip.None
        chosen?.let { mark ->
            val shown = box(mark)
            val words = mark.words
            if (words != null && (at - shown.bottomRight).getDistance() < 30f * dp) {
                return DrawGrip.Resize(mark.id, shown.center, words.size)
            }
            val across = max(8f * dp, 24f * dp - shown.width / 2)
            val down = max(8f * dp, 24f * dp - shown.height / 2)
            val reach = Rect(shown.left - across, shown.top - down, shown.right + across, shown.bottom + down)
            if (reach.contains(at)) return DrawGrip.Move(mark.id, shown.center)
        }
        return when (drawing.tool) {
            RoomPhotoDrawTool.ROOM_PHOTO_DRAW_TOOL_PEN, RoomPhotoDrawTool.ROOM_PHOTO_DRAW_TOOL_MARKER ->
                if (drawing.pen == null) DrawGrip.None else DrawGrip.Draw
            RoomPhotoDrawTool.ROOM_PHOTO_DRAW_TOOL_ERASER -> DrawGrip.Erase
            else -> DrawGrip.None
        }
    }

    override fun drag(points: List<Offset>) {
        val now = points.last()
        val draws = grip == DrawGrip.Draw || grip == DrawGrip.Erase
        if (!travelled) {
            if ((now - start).getDistance() <= (if (grip == DrawGrip.Draw) 2f else 6f) * dp) return
            travelled = true
            if (draws) path = listOf(units(start))
        }
        when (val grip = grip) {
            DrawGrip.None -> Unit
            DrawGrip.Draw, DrawGrip.Erase -> {
                val added = ArrayList<Offset>()
                points.forEach { point ->
                    if ((point - place(added.lastOrNull() ?: path.last())).getDistance() > dp) added += units(point)
                }
                if (added.isNotEmpty()) path = path + added
            }
            is DrawGrip.Move -> {
                val by = now - start
                held = DrawHeld.Moved(grip.mark, Offset(by.x / frame.width * MARK_UNITS, by.y / frame.height * MARK_UNITS))
            }
            is DrawGrip.Resize -> {
                val by = (now - grip.centre).getDistance() / max((start - grip.centre).getDistance(), 1f)
                held = DrawHeld.Resized(grip.mark, (grip.size * by).coerceIn(LEAST_WORDS, MARK_UNITS).roundToInt())
            }
        }
    }

    override fun up(at: Offset) {
        if (travelled) finish() else tap(at)
        grip = DrawGrip.None
        released++
    }

    override fun lost() {
        settle()
        grip = DrawGrip.None
    }

    /** The core may answer by changing nothing, so what the finger drew does not wait for a change. */
    suspend fun letGo() {
        delay(700)
        if (grip == DrawGrip.None) settle()
    }

    private fun finish() {
        when (val grip = grip) {
            DrawGrip.None -> Unit
            DrawGrip.Draw -> send(RoomPhotoDrawn(draw = told()))
            DrawGrip.Erase -> send(RoomPhotoDrawn(erase = told()))
            is DrawGrip.Move -> (held as? DrawHeld.Moved)?.let { send(RoomPhotoDrawn(move = point(units(grip.centre) + it.by, grip.mark))) }
            is DrawGrip.Resize -> (held as? DrawHeld.Resized)?.let { send(RoomPhotoDrawn(resize = RoomPhotoResized(mark_id = it.mark, size = it.size))) }
        }
    }

    /** Chooses with the text tool or while a mark is chosen; a pen leaves a dot, an eraser wipes one place. */
    private fun tap(at: Offset) {
        when {
            typing || chosen != null || drawing.tool == RoomPhotoDrawTool.ROOM_PHOTO_DRAW_TOOL_TEXT -> {
                if (typing) leaveField()
                send(RoomPhotoDrawn(tap = point(units(at), markAt(at))))
            }
            grip == DrawGrip.Draw -> {
                path = listOf(units(at))
                send(RoomPhotoDrawn(draw = told()))
            }
            grip == DrawGrip.Erase -> {
                path = listOf(units(at))
                send(RoomPhotoDrawn(erase = told()))
            }
        }
    }

    /** The mark under a finger, each at least a finger wide; the top one when two are as near. */
    private fun markAt(at: Offset): String = drawing.marks.asReversed().mapNotNull { mark ->
        val shown = box(mark)
        val across = maxOf(shown.left - at.x, 0f, at.x - shown.right)
        val down = maxOf(shown.top - at.y, 0f, at.y - shown.bottom)
        val near = across <= max(6f * dp, 24f * dp - shown.width / 2) && down <= max(6f * dp, 24f * dp - shown.height / 2)
        if (near) mark.id to across + down else null
    }.minByOrNull { it.second }?.first.orEmpty()

    private fun point(at: Offset, mark: String) = RoomPhotoPoint(mark_id = mark, x = at.x.roundToInt(), y = at.y.roundToInt())
}

/** The drawing on the finished frame and the finger that draws it. */
@Composable
internal fun PhotoDrawLayer(
    crop: RoomPhotoCrop,
    frame: Rect,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
) {
    val hand = remember { DrawHand() }
    val focus = LocalFocusManager.current
    val drawing = crop.drawing ?: RoomPhotoDrawing()
    hand.drawing = drawing
    hand.send = { onCanvas(RoomCanvasEvent(selector_id = crop.selector_id, photo_drawn = it)) }
    hand.leaveField = { focus.clearFocus() }
    hand.dp = LocalDensity.current.density
    if (hand.frame != frame) hand.frame = frame
    LaunchedEffect(drawing.marks) { hand.settle() }
    LaunchedEffect(hand.released) { if (hand.released > 0) hand.letGo() }
    val accent = appAccent().fill
    val chosen = drawing.marks.firstOrNull { it.selected && it.words?.entry == null }
    val label = listOf(crop.photo?.alt.orEmpty(), crop.hint).filter(String::isNotEmpty).joinToString(". ")
    Canvas(
        Modifier
            .fillMaxSize()
            .pointerInput(Unit) { readTouches { hand } }
            .semantics { contentDescription = label }
            .testTag(crop.selector_id),
    ) {
        clipRect(frame.left, frame.top, frame.right, frame.bottom) {
            drawIntoCanvas {
                val canvas = it.nativeCanvas
                canvas.save()
                canvas.translate(frame.left, frame.top)
                drawMarks(hand.shown(), canvas, frame.width, frame.height)
                canvas.restore()
            }
        }
        chosen?.let { outline(hand.box(it), corner = it.words != null, accent) }
    }
    drawing.marks.filter { it.words?.entry == null }.forEach { SpokenMark(it, hand, onTap) }
    chosen?.let { DrawRemoveKey(it, hand, onTap) }
    drawing.marks.firstOrNull { it.words?.entry != null }?.let { DrawEntry(it, frame, onTap, onChange) }
}

private fun DrawScope.outline(box: Rect, corner: Boolean, accent: Color) {
    val shown = box.inflate(4.dp.toPx())
    drawRect(Color.Black.copy(alpha = 0.4f), shown.topLeft, shown.size, style = Stroke(3.dp.toPx()))
    drawRect(Color.White, shown.topLeft, shown.size, style = Stroke(1.5.dp.toPx()))
    if (corner) {
        drawCircle(Color.White, 11.dp.toPx(), shown.bottomRight)
        drawCircle(accent, 9.dp.toPx(), shown.bottomRight)
    }
}

@Composable
private fun SpokenMark(mark: RoomPhotoMark, hand: DrawHand, onTap: (String) -> Unit) {
    val density = LocalDensity.current
    val shown = hand.box(mark)
    val least = 12f * density.density
    Spacer(
        Modifier
            .offset { IntOffset(shown.left.roundToInt(), shown.top.roundToInt()) }
            .size(with(density) { max(shown.width, least).toDp() }, with(density) { max(shown.height, least).toDp() })
            .semantics {
                contentDescription = mark.a11y_label
                role = Role.Button
                selected = mark.selected
                onClick {
                    onTap(mark.selector_id)
                    true
                }
                mark.remove?.let { remove ->
                    customActions = listOf(
                        CustomAccessibilityAction(remove.label) {
                            onTap(remove.selector_id)
                            true
                        },
                    )
                }
            }
            .testTag(mark.selector_id),
    )
}

@Composable
private fun DrawRemoveKey(mark: RoomPhotoMark, hand: DrawHand, onTap: (String) -> Unit) {
    val remove = mark.remove ?: return
    Box(
        Modifier
            .offset {
                val shown = hand.box(mark).inflate(4.dp.toPx())
                // Beside a short mark, so that it covers neither the words nor the corner.
                val clear = if (shown.height < 40.dp.toPx()) 12.dp.toPx() else 0f
                val edge = 14.dp.toPx()
                val half = 24.dp.toPx()
                IntOffset(
                    (min(shown.right + clear, hand.frame.right - edge) - half).roundToInt(),
                    (max(shown.top - clear, hand.frame.top + edge) - half).roundToInt(),
                )
            }
            .size(48.dp)
            .clip(CircleShape)
            .clickable(role = Role.Button) { onTap(remove.selector_id) }
            .semantics { contentDescription = remove.label }
            .testTag(remove.selector_id),
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(24.dp).background(Color.Black, CircleShape), contentAlignment = Alignment.Center) {
            CentraidIcon("X", tint = Color.White, size = 12.dp)
        }
    }
}

@Composable
private fun DrawEntry(mark: RoomPhotoMark, frame: Rect, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit) {
    val words = mark.words ?: return
    val field = words.entry ?: return
    val density = LocalDensity.current
    val size = words.size * max(frame.width, frame.height) / MARK_UNITS
    val centre = Offset(frame.left + words.x / MARK_UNITS * frame.width, frame.top + words.y / MARK_UNITS * frame.height)
    val style = with(density) {
        TextStyle(
            color = paperColor(mark.rgb),
            fontFamily = FontFamily.Default,
            fontWeight = FontWeight.Bold,
            fontSize = size.toSp(),
            lineHeight = (size * MARK_LINE_HEIGHT).toSp(),
            textAlign = TextAlign.Center,
        )
    }
    InPlaceEntry(
        field, style, hint = paperColor(mark.rgb).copy(alpha = 0.6f), onTap = onTap, onChange = onChange,
        modifier = Modifier
            .layout { part, limits ->
                val placed = part.measure(limits.copy(minHeight = 0))
                layout(placed.width, placed.height) {
                    placed.place((centre.x - placed.width / 2f).roundToInt(), (centre.y - placed.height / 2f).roundToInt())
                }
            }
            .width(with(density) { frame.width.toDp() }),
    )
}
