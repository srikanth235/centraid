package dev.centraid.android.kit

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import centraid.core.v1.CourtyardMark
import dev.centraid.android.R

/**
 * THE COURTYARD'S ROOMS AS PURE FACTS (#1273): which of the four rooms a [CourtyardMark] draws how.
 * The rooms are A Apps (teal), B Backups (violet), C Chat (gold) and D Data (rose), clockwise from
 * the top, and the masks are bit 0 = A to bit 3 = D. Rust owns every mask; this only reads them.
 */
internal object CourtyardRooms {
    const val A: Int = 1
    const val B: Int = 2
    const val C: Int = 4
    const val D: Int = 8
    const val COUNT: Int = 4
    const val ALL: Int = A or B or C or D

    /** How one room draws: solid, half its colour over the neutral fill, a dashed outline in its colour, or the neutral fill. */
    enum class Look { Lit, Half, Coming, Neutral }

    fun look(lit: Int, half: Int, coming: Int, room: Int): Look = when {
        lit and bit(room) != 0 -> Look.Lit
        half and bit(room) != 0 -> Look.Half
        coming and bit(room) != 0 -> Look.Coming
        else -> Look.Neutral
    }

    fun look(mark: CourtyardMark, room: Int): Look = look(mark.lit, mark.half, mark.coming, room)

    fun bit(room: Int): Int = 1 shl room

    /** The indices, A to D, of the rooms a mask names. */
    fun rooms(mask: Int): List<Int> = (0 until COUNT).filter { mask and bit(it) != 0 }

    /** The room a `bar` marker is: the first bit set in `lit`, `half` or `coming`, else `room`; -1 when none. */
    fun barRoom(mark: CourtyardMark): Int =
        rooms(mark.lit).firstOrNull() ?: rooms(mark.half).firstOrNull() ?: rooms(mark.coming).firstOrNull()
            ?: rooms(mark.room).firstOrNull() ?: -1

    /** The part of room [room]'s rectangle a half-filled room colours: its first half, clockwise (A's left, B's top, C's right, D's bottom). */
    fun halfOf(room: Int, origin: Offset, size: Size): Pair<Offset, Size> = when (room) {
        0 -> origin to Size(size.width / 2f, size.height)
        1 -> origin to Size(size.width, size.height / 2f)
        2 -> Offset(origin.x + size.width / 2f, origin.y) to Size(size.width / 2f, size.height)
        else -> Offset(origin.x, origin.y + size.height / 2f) to Size(size.width, size.height / 2f)
    }

    /** The rooms lit in [after] that were not in [before]: the ones that just filled in. */
    fun newlyLit(before: Int, after: Int): Int = after and before.inv()

    /** The spoken name of the mark when Rust sent none: how many rooms are in. */
    fun litCount(mark: CourtyardMark): Int = rooms(mark.lit).size
}

/** The 120-grid geometry of the mark, from `design/mockups/CourtyardIcon.dc.html`. */
internal object CourtyardGeometry {
    val topLeft: List<Offset> = listOf(Offset(18f, 18f), Offset(78f, 18f), Offset(48f, 78f), Offset(18f, 48f))
    val sizes: List<Size> = listOf(Size(54f, 24f), Size(24f, 54f), Size(54f, 24f), Size(24f, 54f))

    /** Where each room steps out to when the doors open: up, right, down, left. */
    val outward: List<Offset> = listOf(Offset(0f, -1f), Offset(1f, 0f), Offset(0f, 1f), Offset(-1f, 0f))

    const val ROOM_RADIUS: Float = 8f
    const val EXTENT: Float = 92f
    const val ORIGIN: Float = 14f
    const val DASH: Float = 4f
    const val OUTLINE_STROKE: Float = 2f
}

/** How one room is painted this frame: its [look], how far its colour has [fill]ed in, and how far it stands [out] (dp). */
internal class RoomPaint(
    val look: CourtyardRooms.Look,
    val fill: Float = 1f,
    val out: Dp = 0.dp,
    val alpha: Float = 1f,
)

@Composable
private fun roomColors(): List<Color> = listOf(
    colorResource(R.color.centraid_brand_teal),
    colorResource(R.color.centraid_brand_violet),
    colorResource(R.color.centraid_brand_gold),
    colorResource(R.color.centraid_brand_rose),
)

/**
 * THE ONE DRAWING OF THE COURTYARD MARK (#1273). [paint] is asked per room in the draw phase, so an
 * animated value it reads redraws without recomposing; [turn] rotates the whole mark about its
 * centre (Home's pull-to-turn). Brand colours are the `centraid_brand_*` resources; the unlit rooms
 * are the surface fill.
 */
@Composable
internal fun CourtyardCanvas(
    modifier: Modifier = Modifier,
    size: Dp = 32.dp,
    turn: () -> Float = { 0f },
    paint: (Int) -> RoomPaint,
) {
    val colors = roomColors()
    val neutral = unlitTrack()
    Canvas(modifier.size(size).clearAndSetSemantics {}) {
        val factor = this.size.minDimension / CourtyardGeometry.EXTENT
        rotate(turn(), pivot = center) {
            scale(factor, factor, pivot = Offset.Zero) {
                translate(-CourtyardGeometry.ORIGIN, -CourtyardGeometry.ORIGIN) {
                    for (room in 0 until CourtyardRooms.COUNT) {
                        drawRoom(room, paint(room), colors[room], neutral, factor)
                    }
                }
            }
        }
    }
}

private fun DrawScope.drawRoom(
    room: Int,
    paint: RoomPaint,
    color: Color,
    neutral: Color,
    factor: Float,
) {
    val at = CourtyardGeometry.topLeft[room]
    val size = CourtyardGeometry.sizes[room]
    val step = paint.out.toPx() / factor
    val push = CourtyardGeometry.outward[room]
    val origin = Offset(at.x + push.x * step, at.y + push.y * step)
    val radius = CornerRadius(CourtyardGeometry.ROOM_RADIUS, CourtyardGeometry.ROOM_RADIUS)
    val dash = PathEffect.dashPathEffect(floatArrayOf(CourtyardGeometry.DASH, CourtyardGeometry.DASH))
    val stroke = Stroke(width = CourtyardGeometry.OUTLINE_STROKE, pathEffect = dash)
    val inset = CourtyardGeometry.OUTLINE_STROKE / 2f
    val inner = Size(size.width - 2 * inset, size.height - 2 * inset)
    val innerAt = Offset(origin.x + inset, origin.y + inset)
    val innerRadius = CornerRadius(CourtyardGeometry.ROOM_RADIUS - inset, CourtyardGeometry.ROOM_RADIUS - inset)
    when (paint.look) {
        CourtyardRooms.Look.Lit -> {
            if (paint.fill < 1f) {
                drawRoundRect(color.copy(alpha = paint.alpha), innerAt, inner, innerRadius, stroke)
            }
            drawRoundRect(color.copy(alpha = paint.fill * paint.alpha), origin, size, radius)
        }
        CourtyardRooms.Look.Half -> {
            drawRoundRect(neutral.copy(alpha = paint.alpha), origin, size, radius)
            val (at, part) = CourtyardRooms.halfOf(room, origin, size)
            clipRect(at.x, at.y, at.x + part.width, at.y + part.height) {
                drawRoundRect(color.copy(alpha = paint.alpha), origin, size, radius)
            }
        }
        CourtyardRooms.Look.Coming -> drawRoundRect(color.copy(alpha = paint.alpha), innerAt, inner, innerRadius, stroke)
        CourtyardRooms.Look.Neutral -> drawRoundRect(neutral.copy(alpha = paint.alpha), origin, size, radius)
    }
}

/** An unlit room is the fill on a card, as on iOS; on a tonal row, whose ground is the fill, it is the card. */
@Composable
private fun unlitTrack(): Color = if (LocalRowGround.current != null) Surface.card else Surface.fill

/**
 * A ROOM-SHAPED MARKER, one room as a small vertical bar (a step's marker): solid in its colour when
 * lit, its lower half in colour when partly done, a dashed outline in its colour when it is the next
 * step, the neutral fill otherwise.
 */
@Composable
internal fun CourtyardBar(mark: CourtyardMark, modifier: Modifier = Modifier) {
    val room = CourtyardRooms.barRoom(mark)
    val colors = roomColors()
    val color = colors.getOrNull(room)
    val look = if (room >= 0) CourtyardRooms.look(mark, room) else CourtyardRooms.Look.Neutral
    val neutral = unlitTrack()
    Canvas(modifier.size(BAR_WIDTH, BAR_HEIGHT).clearAndSetSemantics {}) {
        val radius = CornerRadius(BAR_RADIUS.toPx(), BAR_RADIUS.toPx())
        val stroke = Stroke(
            width = 2.dp.toPx(),
            pathEffect = PathEffect.dashPathEffect(floatArrayOf(3.dp.toPx(), 3.dp.toPx())),
        )
        val half = stroke.width / 2f
        when {
            look == CourtyardRooms.Look.Lit && color != null -> drawRoundRect(color, cornerRadius = radius)
            look == CourtyardRooms.Look.Coming && color != null -> drawRoundRect(
                color,
                Offset(half, half),
                Size(this.size.width - stroke.width, this.size.height - stroke.width),
                radius,
                stroke,
            )
            look == CourtyardRooms.Look.Half && color != null -> {
                drawRoundRect(neutral, cornerRadius = radius)
                clipRect(top = this.size.height / 2f) { drawRoundRect(color, cornerRadius = radius) }
            }
            else -> drawRoundRect(neutral, cornerRadius = radius)
        }
    }
}

private val BAR_WIDTH = 10.dp
private val BAR_HEIGHT = 22.dp
private val BAR_RADIUS = 4.dp

/**
 * THE MARK RUST SENDS (`CourtyardMark`): the whole mark with rooms lit, half, coming or neutral,
 * or, with `bar`, one room as a marker. [fillIn] animates a room that becomes lit from a dashed
 * outline to solid, and [appear] does the same for the rooms already lit on first draw, once, in [CourtyardTiming.FILL_IN_MS]; a member who turned animations off sees the
 * plain change. A [description] is what the mark says to TalkBack; empty draws it silent.
 */
@Composable
internal fun CourtyardMarkView(
    mark: CourtyardMark?,
    modifier: Modifier = Modifier,
    size: Dp = 32.dp,
    fillIn: Boolean = false,
    appear: Boolean = false,
    description: String = "",
) {
    val shown = mark ?: CourtyardMark(lit = CourtyardRooms.ALL)
    val said = if (description.isNotEmpty()) {
        Modifier.clearAndSetSemantics {
            contentDescription = description
            role = Role.Image
        }
    } else {
        Modifier
    }
    if (shown.bar) {
        CourtyardBar(shown, modifier.then(said))
        return
    }
    val fills = remember { List(CourtyardRooms.COUNT) { Animatable(if (!appear && CourtyardRooms.look(shown, it) == CourtyardRooms.Look.Lit) 1f else 0f) } }
    val animate = fillIn || appear
    if (animate) {
        for (room in 0 until CourtyardRooms.COUNT) {
            val lit = CourtyardRooms.look(shown, room) == CourtyardRooms.Look.Lit
            val spec = motion(tween<Float>(CourtyardTiming.FILL_IN_MS, easing = FastOutSlowInEasing))
            LaunchedEffect(lit) { fills[room].animateTo(if (lit) 1f else 0f, spec) }
        }
    }
    CourtyardCanvas(modifier.then(said), size) { room ->
        val look = CourtyardRooms.look(shown, room)
        if (!animate || look != CourtyardRooms.Look.Lit && fills[room].value == 0f) {
            RoomPaint(look)
        } else {
            RoomPaint(CourtyardRooms.Look.Lit, fill = fills[room].value)
        }
    }
}
