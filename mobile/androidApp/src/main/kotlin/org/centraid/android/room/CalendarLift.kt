package org.centraid.android.room

import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import centraid.core.v1.HapticKind
import centraid.core.v1.RoomCalendarDay
import centraid.core.v1.RoomCalendarItem
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitType
import org.centraid.android.kit.Surface
import org.centraid.android.kit.hapticOf
import org.centraid.android.kit.kitTextStyle
import org.centraid.design.KitWords
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

private const val DAY = 24 * 60
private const val STEP = 15

/** A place in the grid: a column and the minute of its day. */
internal data class CalendarSpot(val column: Int, val minute: Int)

/** The columns events stand in: where they start and end, and how tall an hour is, all in one unit. */
internal data class CalendarColumnsPlan(
    val leading: Float,
    val across: Float,
    val count: Int,
    val hour: Float,
    val least: Float,
) {
    fun column(x: Float): Int = floor((x - leading) / max(across, 1f)).toInt()

    /** Where an event starts when a finger holding it [grab] below its top is at [point]. */
    fun spot(point: Offset, grab: Float): CalendarSpot = CalendarSpot(
        column = column(point.x).coerceIn(0, max(count - 1, 0)),
        minute = (((point.y - grab) / hour * 60 / STEP).roundToInt() * STEP).coerceIn(0, DAY - STEP),
    )

    /** The event under [point] that answers a hold, with its column and the top of its block. */
    fun under(point: Offset, columns: List<List<PlacedCalendarItem>>): CalendarHeld? {
        val column = column(point.x)
        val x = point.x - leading - across * column
        return columns.getOrNull(column)?.firstNotNullOfOrNull { placed ->
            val lane = across / placed.laneCount
            val top = hour * placed.item.start_minute / 60
            val height = max(hour * max(placed.item.end_minute - placed.item.start_minute, 30) / 60, least)
            val inside = x >= lane * placed.lane && x < lane * (placed.lane + 1) && point.y >= top && point.y < top + height
            if (inside && placed.item.menu != null) CalendarHeld(placed.item, column, top) else null
        }
    }
}

internal data class CalendarHeld(val item: RoomCalendarItem, val column: Int, val top: Float)

/** How far a page moves in one second while a finger is [distance] from its edge. */
internal fun calendarScrollSpeed(distance: Float, zone: Float, fastest: Float): Float =
    if (distance >= zone) 0f else fastest * min((zone - distance) / zone, 1f)

/** An event as it reads at another start. */
internal fun retimed(item: RoomCalendarItem, minute: Int, clock: CalendarClock): RoomCalendarItem = item.copy(
    start_minute = minute,
    end_minute = min(minute + item.length_minutes, DAY),
    time_label = "${clock.time(minute)} – ${clock.time((minute + item.length_minutes) % DAY)}",
    detail = "",
)

/**
 * The event a hold has lifted. Only what draws the lift reads it, so moving it leaves the grid as
 * it is.
 */
internal class CalendarLift {
    var item by mutableStateOf<RoomCalendarItem?>(null)
        private set
    var spot by mutableStateOf(CalendarSpot(0, 0))
        private set
    var menuItem by mutableStateOf<RoomCalendarItem?>(null)
    var landed by mutableIntStateOf(0)
        private set
    private var start = CalendarSpot(0, 0)
    private var landing = false

    fun hold(item: RoomCalendarItem, column: Int) {
        start = CalendarSpot(column, item.start_minute)
        spot = start
        landing = false
        this.item = item
    }

    /** Whether the event is over another place now. */
    fun move(next: CalendarSpot): Boolean {
        if (item == null || landing || next == spot) return false
        spot = next
        return true
    }

    /** What a finished drag moved, held where it landed until the grid has it there too. */
    fun land(): Pair<RoomCalendarItem, CalendarSpot>? {
        val held = item
        if (held == null || spot == start) {
            clear()
            return null
        }
        landing = true
        landed += 1
        return held to spot
    }

    /** The grid was drawn again: what landed is in it now, and what is gone cannot be held. */
    fun redrawn(days: List<RoomCalendarDay>) {
        val held = item?.selector_id ?: return
        if (landing || days.none { day -> day.items.any { it.selector_id == held } }) clear()
    }

    fun clear() {
        item = null
        landing = false
    }
}

internal val LocalCalendarLift = compositionLocalOf<CalendarLift?> { null }

/**
 * The hours of one or more days, whose timed events can be held: the ones that may move lift and
 * follow the finger, and a hold that ends where it began opens the event's menu.
 */
@Composable
internal fun CalendarLiftGrid(
    columns: List<List<PlacedCalendarItem>>,
    leading: Dp,
    hour: Dp,
    least: Dp,
    above: Dp,
    scroll: ScrollState,
    onTap: (String) -> Unit,
    onMoved: (RoomCalendarItem, CalendarSpot) -> Unit,
    modifier: Modifier,
    block: @Composable (RoomCalendarItem, Modifier) -> Unit,
    content: @Composable () -> Unit,
) {
    val lift = LocalCalendarLift.current
    val rightToLeft = LocalLayoutDirection.current == LayoutDirection.Rtl
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val foot = LocalCanvasFoot.current
    val shown by rememberUpdatedState(columns)
    val moved by rememberUpdatedState(onMoved)
    val hold = if (lift == null) Modifier else Modifier.pointerInput(lift, leading, hour, least, columns.size, rightToLeft, foot) {
        val across = (size.width - leading.toPx()) / max(columns.size, 1)
        val plan = CalendarColumnsPlan(leading.toPx(), across, columns.size, hour.toPx(), least.toPx())
        fun placed(change: PointerInputChange): Offset =
            if (rightToLeft) Offset(size.width - change.position.x, change.position.y) else change.position
        val zone = 44.dp.toPx()
        val fastest = 320.dp.toPx()
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            val held = plan.under(placed(down), shown) ?: return@awaitEachGesture
            val left = withTimeoutOrNull(viewConfiguration.longPressTimeoutMillis) {
                while (true) {
                    val change = awaitPointerEvent(PointerEventPass.Final).changes.firstOrNull { it.id == down.id }
                    val near = change != null && (change.position - down.position).getDistance() <= viewConfiguration.touchSlop
                    if (change == null || !change.pressed || !near) break
                }
                true
            }
            if (left != null) return@awaitEachGesture
            var at = placed(down)
            val grab = at.y - held.top
            var scrolling: Job? = null
            var away = false
            if (held.item.movable) {
                lift.hold(held.item, held.column)
                view.performHapticFeedback(hapticOf(HapticKind.HAPTIC_KIND_UNSPECIFIED))
                scrolling = scope.launch {
                    var last = withFrameNanos { it }
                    while (isActive) {
                        val now = withFrameNanos { it }
                        val seconds = (now - last) / 1e9f
                        last = now
                        if (!away) continue
                        val y = at.y + above.toPx() - scroll.value
                        val up = calendarScrollSpeed(y, zone, fastest)
                        val on = calendarScrollSpeed(scroll.viewportSize - foot.toPx() - y, zone, fastest)
                        val went = if (on == up) 0f else scroll.scrollBy((on - up) * seconds)
                        if (went != 0f) {
                            at = at.copy(y = at.y + went)
                            if (lift.move(plan.spot(at, grab))) view.performHapticFeedback(hapticOf(HapticKind.HAPTIC_KIND_SELECTION))
                        }
                    }
                }
            } else {
                lift.menuItem = held.item
            }
            var lifted = false
            try {
                while (true) {
                    val change = awaitPointerEvent(PointerEventPass.Initial).changes.firstOrNull { it.id == down.id } ?: break
                    change.consume()
                    if (!change.pressed) {
                        lifted = true
                        break
                    }
                    at = placed(change)
                    away = away || (change.position - down.position).getDistance() > viewConfiguration.touchSlop
                    if (away && lift.move(plan.spot(at, grab))) view.performHapticFeedback(hapticOf(HapticKind.HAPTIC_KIND_SELECTION))
                }
            } finally {
                scrolling?.cancel()
                if (!lifted) lift.clear()
            }
            if (!held.item.movable) return@awaitEachGesture
            val kept = lift.item
            val landed = lift.land()
            if (landed == null) lift.menuItem = kept else moved(landed.first, landed.second)
        }
    }
    Box(modifier.then(hold)) {
        content()
        if (lift != null) CalendarLiftLayer(lift, columns, leading, hour, least, onTap, block)
    }
}

/** The lifted event over the grid, with its time at the edge and a line across, and a held event's menu. */
@Composable
private fun BoxScope.CalendarLiftLayer(
    lift: CalendarLift,
    columns: List<List<PlacedCalendarItem>>,
    leading: Dp,
    hour: Dp,
    least: Dp,
    onTap: (String) -> Unit,
    block: @Composable (RoomCalendarItem, Modifier) -> Unit,
) {
    LaunchedEffect(lift.landed) {
        if (lift.landed == 0) return@LaunchedEffect
        delay(1_000)
        lift.clear()
    }
    BoxWithConstraints(Modifier.matchParentSize()) {
        val across = (maxWidth - leading) / max(columns.size, 1)
        lift.item?.let { item ->
            val clock = rememberCalendarClock()
            val spot = lift.spot
            val top = hour * (spot.minute / 60f)
            val shown = retimed(item, spot.minute, clock)
            val height = (hour * ((shown.end_minute - spot.minute) / 60f)).coerceAtLeast(least)
            Box(Modifier.testTag("calendar-lift").clearAndSetSemantics { }) {
                CompositionLocalProvider(LocalCalendarLift provides null) {
                    block(
                        shown,
                        Modifier
                            .offset(x = leading + across * spot.column, y = top)
                            .width((across - 3.dp).coerceAtLeast(14.dp))
                            .height(height)
                            .shadow(12.dp, RoundedCornerShape(8.dp)),
                    )
                }
                CalendarMovingLine(clock, spot.minute, top, leading)
            }
        }
        lift.menuItem?.let { item ->
            val column = columns.indexOfFirst { day -> day.any { it.item.selector_id == item.selector_id } }.coerceAtLeast(0)
            Box(
                Modifier
                    .offset(x = leading + across * column, y = hour * (item.start_minute / 60f))
                    .width(across)
                    .height((hour * ((item.end_minute - item.start_minute) / 60f)).coerceAtLeast(least)),
            ) {
                RoomDropdownMenu(
                    menu = item.menu!!,
                    expanded = true,
                    onDismiss = { lift.menuItem = null },
                    onTap = { id -> lift.menuItem = null; onTap(id) },
                )
            }
        }
    }
}

/** What is moving and to when, over the bottom bar. */
@Composable
internal fun CalendarLiftLine(lift: CalendarLift, days: List<RoomCalendarDay>, modifier: Modifier = Modifier) {
    val item = lift.item ?: return
    val day = days.getOrNull(lift.spot.column) ?: return
    val clock = rememberCalendarClock()
    val from = lift.spot.minute
    val line = KitWords.movingEvent(
        title = "",
        day = day.label,
        from = clock.time(from),
        to = clock.time((from + item.length_minutes) % DAY),
    )
    val shape = RoundedCornerShape(20.dp)
    Text(
        text = buildAnnotatedString {
            append(item.title)
            withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) { append(line) }
        },
        style = kitTextStyle(KitType.Row),
        color = Surface.ink,
        textAlign = TextAlign.Center,
        maxLines = 2,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier
            .padding(horizontal = KitGeometry.GUTTER)
            .shadow(8.dp, shape)
            .background(Surface.card, shape)
            .border(KitGeometry.HAIRLINE, Surface.border, shape)
            .padding(horizontal = 16.dp, vertical = 10.dp)
            .testTag("calendar-moving")
            .clearAndSetSemantics { },
    )
}
