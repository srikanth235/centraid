package org.centraid.android.room

import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.draw.drawBehind
import org.centraid.android.theme.centraidColor
import androidx.compose.ui.platform.LocalDensity
import android.os.Build
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.key
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.layout.layout
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCalendarCreateAt
import centraid.core.v1.RoomCalendarDay
import centraid.core.v1.RoomCalendarGrid
import centraid.core.v1.RoomCalendarItem
import centraid.core.v1.RoomCalendarItemKind
import centraid.core.v1.RoomCalendarMoved
import centraid.core.v1.RoomCalendarPickDay
import centraid.core.v1.RoomCalendarView
import centraid.core.v1.RoomCanvasEvent
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.HoldGridText
import org.centraid.android.kit.heldGridDensity
import org.centraid.android.kit.KitBadge
import org.centraid.android.kit.KitChip
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.listColor
import org.centraid.android.kit.rememberInsetPress
import org.centraid.android.kit.rememberLargestText
import org.centraid.android.kit.kitBorderedCard
import org.centraid.design.KitWords
import java.text.DateFormatSymbols
import java.time.LocalDate
import java.util.Locale
import kotlin.math.max
import kotlin.math.roundToInt

private const val DAY_MINUTES = 24 * 60
private val HOURS = 0 until 24
private val HOUR_ROW_HEIGHT = 56.dp
private val GRID_EDGE = 18.dp
private val STRIP = 52.dp
private val LABEL_GAP = 6.dp
private val BADGE_INSET = 6.dp
private val LANE_GAP = 3.dp
private val DAY_EVENT_MIN_HEIGHT = 30.dp
private val COMPACT_HOUR_ROW_HEIGHT = 88.dp


@Composable
internal fun CalendarGridCanvas(
    grid: RoomCalendarGrid,
    onTap: (String) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
    modifier: Modifier = Modifier,
) {
    val canvasSelectorId = grid.create_selector_id.ifEmpty { "calendar_grid" }
    val onPickDay: (String) -> Unit = { day ->
        if (day.isNotEmpty()) {
            onCanvas(
                RoomCanvasEvent(
                    selector_id = canvasSelectorId,
                    calendar_day = RoomCalendarPickDay(day = day),
                ),
            )
        }
    }
    val onCreateAt: (String, Int, Boolean) -> Unit = { day, minute, allDay ->
        if (day.isNotEmpty()) {
            onCanvas(
                RoomCanvasEvent(
                    selector_id = canvasSelectorId,
                    calendar_create = RoomCalendarCreateAt(
                        day = day,
                        minute = minute.coerceIn(0, 1439),
                        all_day = allDay,
                    ),
                ),
            )
        }
    }

    val stepActions = buildList {
        if (grid.prev_selector_id.isNotEmpty()) {
            add(CustomAccessibilityAction(grid.prev_label) { onTap(grid.prev_selector_id); true })
        }
        if (grid.next_selector_id.isNotEmpty()) {
            add(CustomAccessibilityAction(grid.next_label) { onTap(grid.next_selector_id); true })
        }
    }
    val shownDays = if (grid.view == RoomCalendarView.ROOM_CALENDAR_VIEW_DAY) listOfNotNull(grid.activeDay()) else grid.days
    val lift = remember { CalendarLift() }
    LaunchedEffect(grid) { lift.redrawn(grid.days) }
    val onMoved: (RoomCalendarItem, CalendarSpot) -> Unit = { item, spot ->
        shownDays.getOrNull(spot.column)?.let { day ->
            onCanvas(
                RoomCanvasEvent(
                    selector_id = canvasSelectorId,
                    calendar_move = RoomCalendarMoved(
                        item = item.selector_id,
                        day = day.day,
                        minute = spot.minute,
                        from_minute = item.start_minute,
                    ),
                ),
            )
        }
    }
    CompositionLocalProvider(LocalStepActions provides stepActions, LocalCalendarLift provides lift) {
    Box(modifier, propagateMinConstraints = true) {
    Column(
        Modifier
            .fillMaxWidth()
            .stepSwipe(grid, onTap)
            .testTag("canvas-calendar-grid"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        when (grid.view) {
            RoomCalendarView.ROOM_CALENDAR_VIEW_DAY -> CalendarDayView(
                grid = grid,
                onTap = onTap,
                onPickDay = onPickDay,
                onCreateAt = onCreateAt,
                onMoved = onMoved,
            )
            RoomCalendarView.ROOM_CALENDAR_VIEW_WEEK,
            RoomCalendarView.ROOM_CALENDAR_VIEW_THREE_DAYS,
            -> CalendarColumnsView(
                grid = grid,
                onTap = onTap,
                onPickDay = onPickDay,
                onCreateAt = onCreateAt,
                onMoved = onMoved,
            )
            RoomCalendarView.ROOM_CALENDAR_VIEW_MONTH -> CalendarMonthView(
                grid = grid,
                onPickDay = onPickDay,
                onCreateAt = onCreateAt,
            )
            RoomCalendarView.ROOM_CALENDAR_VIEW_LIST -> Unit
            RoomCalendarView.ROOM_CALENDAR_VIEW_YEAR -> CalendarYearView(
                grid = grid,
                onPickDay = onPickDay,
            )
            else -> CalendarMonthView(
                grid = grid,
                onPickDay = onPickDay,
                onCreateAt = onCreateAt,
            )
        }
    }
    CalendarLiftLine(
        lift,
        shownDays,
        Modifier.align(Alignment.BottomCenter).wrapContentSize().padding(bottom = LocalCanvasFoot.current + 12.dp),
    )
    }
    }
}

private fun RoomCalendarGrid.activeDay(): RoomCalendarDay? =
    days.firstOrNull { it.selected } ?: days.firstOrNull { it.today } ?: days.firstOrNull()

private val LocalStepActions = compositionLocalOf<List<CustomAccessibilityAction>> { emptyList() }

@OptIn(ExperimentalLayoutApi::class, ExperimentalFoundationApi::class)
@Composable
private fun CalendarDayView(
    grid: RoomCalendarGrid,
    onTap: (String) -> Unit,
    onPickDay: (String) -> Unit,
    onCreateAt: (String, Int, Boolean) -> Unit,
    onMoved: (RoomCalendarItem, CalendarSpot) -> Unit,
) {
    val activeDay = grid.activeDay() ?: return

    val (allDayItems, timedItems) = remember(activeDay.items) { activeDay.items.partition { it.all_day } }

    val pageScrolls = rememberLargestText()
    Column(
        Modifier
            .fillMaxWidth()
            .then(if (pageScrolls) Modifier.verticalScroll(rememberScrollState()) else Modifier)
            .testTag("calendar-view-day"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (grid.strip.isNotEmpty()) {
            CalendarDayStrip(days = grid.strip, onPickDay = onPickDay)
            RoomHairline()
        } else if (activeDay.label.isNotEmpty()) {
            KitText(
                text = activeDay.label,
                rung = KitType.Group,
                color = if (activeDay.today) appAccent("calendar").text else Surface.meta,
                modifier = Modifier
                    .padding(horizontal = KitGeometry.GUTTER)
                    .semantics { heading() },
            )
        }

        if (allDayItems.isNotEmpty()) {
            val label = grid.all_day_label.ifEmpty { KitWords.ALL_DAY }
            var unfolded by remember(activeDay.day) { mutableStateOf(false) }
            val folded = activeDay.more_label.isNotEmpty() && !unfolded
            val chips: @Composable (Modifier) -> Unit = { chipModifier ->
                val spacing = 6.dp
                if (!pageScrolls && !folded && allDayItems.size > 3) {
                    key(activeDay.day) {
                        val counts = remember(allDayItems) { allDayItems.groupingBy { it.selector_id }.eachCount() }
                        LazyColumn(
                            chipModifier
                                .heightIn(max = KitGeometry.ROW_MIN * 3 + spacing * 2)
                                .testTag("calendar-allday-list"),
                            verticalArrangement = Arrangement.spacedBy(spacing),
                        ) {
                            items(
                                count = allDayItems.size,
                                key = { index ->
                                    allDayItems[index].selector_id.takeIf { it.isNotEmpty() && counts[it] == 1 } ?: index
                                },
                            ) { index ->
                                CalendarAllDayChip(item = allDayItems[index], onTap = onTap)
                            }
                        }
                    }
                } else {
                    Column(chipModifier, verticalArrangement = Arrangement.spacedBy(spacing)) {
                        val visible = if (folded) allDayItems.take(2) else allDayItems
                        visible.forEach { item ->
                            CalendarAllDayChip(item = item, onTap = onTap)
                        }
                        if (folded) {
                            Box(
                                Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 48.dp)
                                    .clickable(role = Role.Button) { unfolded = true }
                                    .padding(horizontal = 8.dp)
                                    .testTag("calendar-all-day-more"),
                                contentAlignment = Alignment.CenterStart,
                            ) {
                                KitText(activeDay.more_label, KitType.Meta, Surface.meta)
                            }
                        }
                    }
                }
            }
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(start = if (pageScrolls) KitGeometry.GUTTER else 0.dp, end = KitGeometry.GUTTER)
                    .combinedClickable(
                        onClick = {},
                        onLongClick = { onCreateAt(activeDay.day, 0, true) },
                    )
                    .testTag("calendar-allday-lane"),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                if (pageScrolls) {
                    KitText(label, KitType.Meta, Surface.meta)
                    chips(Modifier.fillMaxWidth())
                } else {
                    Row {
                        HoldGridText {
                            Box(
                                Modifier.width(calendarStripWidth()).padding(end = LABEL_GAP).height(KitGeometry.ROW_MIN),
                                contentAlignment = Alignment.CenterEnd,
                            ) {
                                KitText(label, KitType.Badge, Surface.meta, maxLines = 1)
                            }
                        }
                        chips(Modifier.weight(1f))
                    }
                }
            }
            RoomHairline()
        }

        if (grid.overdue_label.isNotEmpty()) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .clickable(role = Role.Button) { onTap(grid.overdue_selector_id) }
                    .heightIn(min = 48.dp)
                    .padding(horizontal = KitGeometry.GUTTER)
                    .testTag(grid.overdue_selector_id),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                KitText(grid.overdue_label, KitType.Row, Surface.ink, Modifier.weight(1f))
                CentraidIcon("ChevronRight", tint = Surface.meta, size = 14.dp)
            }
            RoomHairline()
        }

        if (pageScrolls) {
            Column(Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER)) {
                timedItems.sortedBy { it.start_minute }.forEachIndexed { idx, item ->
                    CalendarItemRow(item = item, onTap = onTap)
                    if (idx < timedItems.lastIndex) RoomHairline()
                }
            }
        } else {
            val openingHour = remember(activeDay.day) { openingHour(listOf(activeDay), grid.now_minute) }
            // Slots round to whole pixels individually. Use their actual stride everywhere.
            val hourHeight = with(LocalDensity.current) { HOUR_ROW_HEIGHT.roundToPx().toDp() }
            val scroll = rememberScrollState()
            FillScroll(opensAt = hourHeight * openingHour, state = scroll) {
                CalendarSingleDayTimeGrid(
                    day = activeDay,
                    timedItems = timedItems,
                    hourHeight = hourHeight,
                    nowMinute = if (activeDay.today) grid.now_minute else null,
                    scroll = scroll,
                    onTap = onTap,
                    onCreateAt = onCreateAt,
                    onMoved = onMoved,
                )
            }
        }
    }
}

@Composable
private fun CalendarDayStrip(
    days: List<RoomCalendarDay>,
    onPickDay: (String) -> Unit,
    modifier: Modifier = Modifier.padding(horizontal = 12.dp),
    dots: Boolean = true,
) {
    val steps = LocalStepActions.current
    val accent = appAccent("calendar")
    val meta = Surface.meta
    val ink = Surface.ink
    HoldGridText {
        val numberStyle = kitTextStyle(KitType.Row)
        Row(
            modifier
                .fillMaxWidth()
                .testTag("calendar-day-strip"),
        ) {
            days.forEach { day ->
                val parts = splitDayHeader(day)
                Column(
                    Modifier
                        .weight(1f)
                        .clip(RoundedCornerShape(10.dp))
                        .clickable { onPickDay(day.day) }
                        .padding(vertical = 4.dp)
                        .testTag("calendar-day-${day.day}")
                        .semantics(mergeDescendants = true) {
                            customActions = steps
                            role = Role.Button
                            selected = day.selected
                            contentDescription = day.label.ifEmpty { day.day }
                        },
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    if (parts.first.isNotEmpty()) {
                        KitText(parts.first, KitType.Badge, if (day.weekend) meta else ink, maxLines = 1)
                    }
                    Box(
                        Modifier
                            .size(32.dp)
                            .clip(CircleShape)
                            .background(
                                when {
                                    day.today -> accent.fill
                                    day.selected -> Surface.fill
                                    else -> Color.Transparent
                                },
                            ),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = parts.second,
                            style = numberStyle.copy(
                                fontWeight = if (day.today || day.selected) FontWeight.SemiBold else FontWeight.Normal,
                            ),
                            color = when {
                                day.today -> Color.White
                                day.in_scope && !day.weekend -> ink
                                else -> meta
                            },
                            maxLines = 1,
                        )
                    }
                    if (dots) Row(Modifier.height(5.dp).testTag("calendar-dots-${day.day}"), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                        day.dot_hue_keys.take(3).forEach { hue ->
                            Box(
                                Modifier
                                    .size(5.dp)
                                    .clip(CircleShape)
                                    .background(resolveCanvasHueColor(hue, accent.fill)),
                            )
                        }
                    }
                }
            }
        }
    }
}

private fun Modifier.hourSlot(
    day: RoomCalendarDay,
    hour: Int,
    mark: CalendarHourMark,
    onCreateAt: (String, Int, Boolean) -> Unit,
): Modifier {
    val create = { onCreateAt(day.day, hour * 60, false) }
    return pointerInput(day.day, hour, onCreateAt) {
        detectTapGestures(onLongPress = { create() })
    }.semantics {
        contentDescription = slotTime(day, mark)
        onLongClick(label = slotLabel(day, mark)) {
            create()
            true
        }
    }.testTag("calendar-slot-${day.day}-$hour")
}

@Composable
private fun CalendarHourSlots(
    day: RoomCalendarDay,
    marks: List<CalendarHourMark>,
    height: Dp,
    onCreateAt: (String, Int, Boolean) -> Unit,
) {
    val line = Surface.line
    val slot = Modifier.fillMaxWidth().height(height).drawBehind {
        drawLine(line, Offset.Zero, Offset(size.width, 0f), KitGeometry.HAIRLINE.toPx())
    }
    Column(Modifier.fillMaxWidth()) {
        HOURS.forEach { hour ->
            Spacer(slot.hourSlot(day, hour, marks[hour], onCreateAt))
        }
    }
}

@Composable
private fun CalendarSingleDayTimeGrid(
    day: RoomCalendarDay,
    timedItems: List<RoomCalendarItem>,
    hourHeight: Dp,
    nowMinute: Int?,
    scroll: ScrollState,
    onTap: (String) -> Unit,
    onCreateAt: (String, Int, Boolean) -> Unit,
    onMoved: (RoomCalendarItem, CalendarSpot) -> Unit,
) {
    val eventMinHeight = DAY_EVENT_MIN_HEIGHT * LocalDensity.current.fontScale.coerceAtLeast(1f)
    val minimumMinutes = kotlin.math.ceil(eventMinHeight / hourHeight * 60).toInt()
    val layouts = remember(timedItems, minimumMinutes) { layoutTimedItems(timedItems, minimumMinutes) }
    val clock = rememberCalendarClock()

    val strip = calendarStripWidth()
    val column = Modifier.fillMaxWidth().padding(start = strip).height(hourHeight * HOURS.count())
    CalendarLiftGrid(
        columns = listOf(layouts),
        leading = strip,
        hour = hourHeight,
        least = eventMinHeight,
        above = GRID_EDGE,
        scroll = scroll,
        onTap = onTap,
        onMoved = onMoved,
        modifier = Modifier.fillMaxWidth().padding(end = KitGeometry.GUTTER - LANE_GAP, top = GRID_EDGE, bottom = GRID_EDGE),
        block = { item, place -> CalendarTimedBlock(item, compact = false, onTap = {}, modifier = place) },
    ) {
        HoldGridText {
            Box(Modifier.width(strip)) {
                CalendarHourGutter(clock.marks, hourHeight, LABEL_GAP, nowMinute)
            }
        }
        Box(column) {
            CalendarHourSlots(day, clock.marks, hourHeight, onCreateAt)
        }
        if (nowMinute != null && nowMinute in 0 until DAY_MINUTES) {
            CalendarNowLine(
                y = minuteToDp(nowMinute, hourHeight),
                strip = strip,
            ) {
                HoldGridText { CalendarNowBadge(clock, nowMinute, Modifier.width(strip)) }
            }
        }
        Box(column) {
            layouts.forEach { placed ->
                val topDp = minuteToDp(placed.item.start_minute, hourHeight)
                val durationMin = max(placed.item.end_minute - placed.item.start_minute, 30)
                val heightDp = (hourHeight * (durationMin / 60f)).coerceAtLeast(eventMinHeight)
                CalendarTimedBlock(
                    item = placed.item,
                    compact = placed.laneCount > 2,
                    onTap = onTap,
                    modifier = Modifier
                        .layout { measurable, bounds ->
                            val lane = bounds.maxWidth.toDp() / placed.laneCount
                            val width = (lane - LANE_GAP).coerceAtLeast(24.dp).roundToPx().coerceAtMost(bounds.maxWidth)
                            val block = measurable.measure(bounds.copy(minWidth = width, maxWidth = width))
                            layout(bounds.maxWidth, block.height) {
                                block.placeRelative((lane * placed.lane).roundToPx(), topDp.roundToPx())
                            }
                        }
                        .height(heightDp),
                )
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun CalendarColumnsView(
    grid: RoomCalendarGrid,
    onTap: (String) -> Unit,
    onPickDay: (String) -> Unit,
    onCreateAt: (String, Int, Boolean) -> Unit,
    onMoved: (RoomCalendarItem, CalendarSpot) -> Unit,
) {
    val days = grid.days
    if (days.isEmpty()) return
    val wide = grid.view == RoomCalendarView.ROOM_CALENDAR_VIEW_THREE_DAYS
    val gutter = if (wide) calendarStripWidth() else 38.dp

    val pageScrolls = rememberLargestText()
    Column(
        Modifier
            .fillMaxWidth()
            .then(if (pageScrolls) Modifier.verticalScroll(rememberScrollState()) else Modifier)
            .testTag(if (wide) "calendar-view-three" else "calendar-view-week"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        CalendarDayStrip(days, onPickDay, Modifier.padding(start = gutter, end = 8.dp), dots = false)

        if (pageScrolls) {
            days.filter { it.items.isNotEmpty() }.forEach { day ->
                Column(Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER)) {
                    KitText(
                        text = day.label,
                        rung = KitType.Group,
                        color = if (day.today) appAccent("calendar").text else Surface.meta,
                        modifier = Modifier.semantics { heading() },
                    )
                    val rows = day.items.sortedWith(compareBy({ !it.all_day }, { it.start_minute }))
                    rows.forEachIndexed { idx, item ->
                        CalendarItemRow(item = item, onTap = onTap)
                        if (idx < rows.lastIndex) RoomHairline()
                    }
                }
            }
        } else if (grid.bars.isNotEmpty()) {
            CalendarAllDayBars(
                grid = grid,
                wide = wide,
                onTap = onTap,
                onPickDay = onPickDay,
                onCreateAt = onCreateAt,
                modifier = Modifier.padding(start = gutter, end = 8.dp),
            )
            if (wide) RoomHairline()
        }

        val hourHeight = with(LocalDensity.current) {
            (if (wide) HOUR_ROW_HEIGHT else COMPACT_HOUR_ROW_HEIGHT).roundToPx().toDp()
        }
        val openingHour = remember(wide, days.first().day) { openingHour(days, grid.now_minute) }
        val columns = remember(days) { days.map { day -> layoutTimedItems(day.items.filter { !it.all_day }) } }
        val scroll = rememberScrollState()
        if (!pageScrolls) FillScroll(opensAt = hourHeight * openingHour, state = scroll) {
            val clock = rememberCalendarClock()
            val hourMarks = clock.marks
            val now = grid.now_minute.takeIf { minute ->
                wide && days.any { it.today } && minute in 0 until DAY_MINUTES
            }
            CalendarLiftGrid(
                columns = columns,
                leading = gutter,
                hour = hourHeight,
                least = if (wide) 28.dp else 24.dp,
                above = GRID_EDGE,
                scroll = scroll,
                onTap = onTap,
                onMoved = onMoved,
                modifier = Modifier.fillMaxWidth().padding(end = 8.dp, top = GRID_EDGE, bottom = GRID_EDGE),
                block = { item, place -> CalendarTimedBlock(item, compact = !wide, onTap = {}, modifier = place) },
            ) {
            Row(Modifier.fillMaxWidth()) {
                HoldGridText {
                    Box(Modifier.width(gutter)) {
                        CalendarHourGutter(hourMarks, hourHeight, if (wide) LABEL_GAP else 4.dp, now)
                        if (now != null) {
                            CalendarNowBadge(clock, now, Modifier.centerOnRule(minuteToDp(now, hourHeight)))
                        }
                    }
                }

                Row(Modifier.weight(1f).height(hourHeight * HOURS.count())) {
                    days.zip(columns).forEach { (day, layouts) ->
                        BoxWithConstraints(
                            Modifier
                                .weight(1f)
                                .fillMaxHeight()
                                .border(width = 0.5.dp, color = Surface.line),
                        ) {
                            val colWidth = maxWidth
                            CalendarHourSlots(day, hourMarks, hourHeight, onCreateAt)

                            if (day.today && grid.now_minute in 0 until DAY_MINUTES) {
                                CalendarNowLine(y = minuteToDp(grid.now_minute, hourHeight))
                            }

                            layouts.forEach { placed ->
                                val topDp = minuteToDp(placed.item.start_minute, hourHeight)
                                val durationMin = max(placed.item.end_minute - placed.item.start_minute, 30)
                                val heightDp = (hourHeight * (durationMin / 60f)).coerceAtLeast(if (wide) 28.dp else 24.dp)
                                val laneW = colWidth / placed.laneCount
                                val leftDp = laneW * placed.lane

                                CalendarTimedBlock(
                                    item = placed.item,
                                    compact = !wide || placed.laneCount > 1,
                                    vertical = laneW < 38.dp || (placed.item.kind == RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_TASK && heightDp > laneW),
                                    onTap = onTap,
                                    modifier = Modifier
                                        .offset(x = leftDp, y = topDp)
                                        .width((laneW - 2.dp).coerceAtLeast(14.dp))
                                        .height(heightDp),
                                )
                            }
                        }
                    }
                }
            }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun CalendarMonthView(
    grid: RoomCalendarGrid,
    onPickDay: (String) -> Unit,
    onCreateAt: (String, Int, Boolean) -> Unit,
) {
    val steps = LocalStepActions.current
    val accent = appAccent("calendar")
    val orderedDays = grid.days.sortedBy { runCatching { LocalDate.parse(it.day) }.getOrNull() }
    val weeks = calendarWeeks(orderedDays, grid.first_weekday)
    val weekdays = grid.weekday_header
    val weekendColumns = weekendColumns(weeks)

    HoldGridText {
        Column(
            Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp)
                .testTag("calendar-view-month"),
        ) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(bottom = 4.dp),
            ) {
                weekdays.forEachIndexed { idx, letter ->
                    Text(
                        text = letter,
                        style = kitTextStyle(KitType.Meta),
                        color = if (idx in weekendColumns) Surface.meta.copy(alpha = 0.7f) else Surface.meta,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.weight(1f),
                    )
                }
            }

            val namesEvents = monthCellNamesEvents(rememberLargestText())
            weeks.forEach { week ->
                Row(Modifier.fillMaxWidth()) {
                    week.forEach dayCell@{ day ->
                        if (day == null) {
                            Spacer(Modifier.weight(1f).heightIn(min = 70.dp))
                            return@dayCell
                        }
                        val dayNum = day.number_label.ifEmpty { extractDayNumber(day) }
                        Column(
                            Modifier
                                .weight(1f)
                                .heightIn(min = if (namesEvents) 96.dp else 56.dp)
                                .combinedClickable(
                                    onClick = { onPickDay(day.day) },
                                    onLongClickLabel = KitWords.createCalendarEvent(day.day),
                                    onLongClick = { onCreateAt(day.day, 0, false) },
                                )
                                .testTag("calendar-day-${day.day}")
                                .semantics(mergeDescendants = true) {
                                    customActions = steps
                                    role = Role.Button
                                    selected = day.selected
                                    contentDescription = calendarDayDescription(day)
                                },
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            RoomHairline()
                            Spacer(Modifier.height(6.dp))
                            Box(
                                Modifier
                                    .size(34.dp)
                                    .clip(CircleShape)
                                    .background(
                                        when {
                                            day.today -> accent.fill
                                            day.selected -> Surface.fill
                                            else -> Color.Transparent
                                        },
                                    ),
                                contentAlignment = Alignment.Center,
                            ) {
                                Text(
                                    text = dayNum,
                                    style = kitTextStyle(KitType.Row).copy(
                                        fontWeight = if (day.today || day.selected) FontWeight.SemiBold else FontWeight.Normal,
                                    ),
                                    color = when {
                                        day.today -> Color.White
                                        day.in_scope -> Surface.ink
                                        else -> Surface.meta.copy(alpha = 0.65f)
                                    },
                                    maxLines = 1,
                                )
                            }
                            Spacer(Modifier.height(4.dp))
                            if (namesEvents) {
                                MonthCellLines(day)
                            } else {
                                Box(
                                    Modifier
                                        .size(5.dp)
                                        .clip(CircleShape)
                                        .background(if (day.dot_hue_keys.isEmpty()) Color.Transparent else Surface.meta),
                                )
                            }
                        }
                    }
                    repeat(7 - week.size) {
                        Spacer(Modifier.weight(1f))
                    }
                }
            }
        }
    }
}

internal fun calendarYearMonths(days: List<RoomCalendarDay>): List<List<RoomCalendarDay>> =
    days.mapNotNull { day -> runCatching { LocalDate.parse(day.day) }.getOrNull()?.let { it to day } }
        .sortedBy { it.first }
        .groupBy({ it.first.withDayOfMonth(1) }, { it.second })
        .values.toList()

@Composable
private fun CalendarYearView(
    grid: RoomCalendarGrid,
    onPickDay: (String) -> Unit,
) {
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val badge = kitTextStyle(KitType.Badge).copy(fontFeatureSettings = "tnum", fontWeight = FontWeight.Bold)
        val measurer = rememberTextMeasurer()
        // Each card needs seven whole two-digit dates, including the bold current day.
        val dateWidth = with(LocalDensity.current) {
            (measurer.measure("28", badge, maxLines = 1).size.width + 1).toDp()
        }
        val card = 16.dp + dateWidth * 7
        val available = maxWidth - KitGeometry.GUTTER * 2
        val monthsPerRow = when {
            rememberLargestText() -> 1
            available >= card * 3 + 16.dp -> 3
            available >= card * 2 + 8.dp -> 2
            else -> 1
        }
        CalendarYearCards(grid, monthsPerRow, onPickDay)
    }
}

@Composable
private fun CalendarYearCards(
    grid: RoomCalendarGrid,
    monthsPerRow: Int,
    onPickDay: (String) -> Unit,
) {
    val steps = LocalStepActions.current
    val rows = remember(grid.days, monthsPerRow) { calendarYearMonths(grid.days).chunked(monthsPerRow) }

    HoldGridText {
        val normal = kitTextStyle(KitType.Badge).copy(fontFeatureSettings = "tnum", fontWeight = null)
        val bold = normal.copy(fontWeight = FontWeight.Bold)
        val meta = Surface.meta
        val muted = meta.copy(alpha = 0.4f)
        val accent = appAccent().fill
        Column(
            Modifier
                .fillMaxWidth()
                .padding(horizontal = KitGeometry.GUTTER)
                .testTag("calendar-view-year"),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            rows.forEach { rowMonths ->
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    rowMonths.forEach { monthDays ->
                        val firstDay = monthDays.first()
                        val monthTitle = firstDay.month_label.ifEmpty { monthLabel(firstDay) }
                        Column(
                            Modifier
                                .weight(1f)
                                .kitBorderedCard(RoundedCornerShape(14.dp))
                                .heightIn(min = KitGeometry.ROW_MIN)
                                .clickable { onPickDay(firstDay.day) }
                                .testTag("calendar-month-${firstDay.day}")
                                .semantics(mergeDescendants = true) {
                                    customActions = steps
                                    role = Role.Button
                                    selected = monthDays.any { it.selected }
                                    contentDescription = monthTitle
                                }
                                .padding(8.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            KitText(text = monthTitle, rung = KitType.Action, color = Surface.ink, maxLines = 1)
                            Row(Modifier.fillMaxWidth().clearAndSetSemantics { }) {
                                grid.weekday_header.forEach { initial ->
                                    Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                                        KitText(initial, KitType.Badge, meta, maxLines = 1)
                                    }
                                }
                            }
                            calendarWeeks(monthDays, grid.first_weekday).forEach { week ->
                                Row(Modifier.fillMaxWidth()) {
                                    week.forEach dayCell@{ day ->
                                        if (day == null) {
                                            Spacer(Modifier.weight(1f))
                                            return@dayCell
                                        }
                                        Box(
                                            Modifier.weight(1f).clearAndSetSemantics { },
                                            contentAlignment = Alignment.Center,
                                        ) {
                                            Text(
                                                text = extractDayNumber(day),
                                                style = if (day.today) bold else normal,
                                                color = when {
                                                    day.today -> accent
                                                    day.in_scope -> meta
                                                    else -> muted
                                                },
                                                maxLines = 1,
                                            )
                                        }
                                    }
                                    repeat(7 - week.size) { Spacer(Modifier.weight(1f)) }
                                }
                            }
                        }
                    }
                    repeat(monthsPerRow - rowMonths.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}

@Composable
private fun CalendarTimedBlock(
    item: RoomCalendarItem,
    compact: Boolean,
    onTap: (String) -> Unit,
    vertical: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val steps = LocalStepActions.current + menuActions(item, onTap)
    val lift = LocalCalendarLift.current
    val itemColor = resolveCalendarItemColor(item)
    val isTask = item.kind == RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_TASK
    val shape = RoundedCornerShape(8.dp)
    // A reminder and a tentative event are an outline; an event is a tinted block with its calendar's bar.
    val dashed = isTask || item.tentative
    val edge = if (item.overdue) StateColor.Red.fill else itemColor

    val isShort = (item.end_minute - item.start_minute).let { it in 1..44 }
    Row(
        modifier
            .graphicsLayer { alpha = if (lift?.item?.selector_id == item.selector_id) 0.35f else 1f }
            .clip(shape)
            .then(
                if (dashed) {
                    Modifier.background(Surface.page).drawBehind {
                        val width = 1.dp.toPx()
                        drawRoundRect(
                            edge,
                            topLeft = Offset(width / 2, width / 2),
                            size = Size(size.width - width, size.height - width),
                            cornerRadius = CornerRadius(8.dp.toPx()),
                            style = Stroke(width, pathEffect = PathEffect.dashPathEffect(floatArrayOf(3.dp.toPx(), 2.dp.toPx()))),
                        )
                    }
                } else {
                    Modifier.background(itemColor.copy(alpha = if (item.done) 0.08f else 0.14f).compositeOver(Surface.page))
                },
            )
            .clickable(enabled = item.selector_id.isNotEmpty()) { onTap(item.selector_id) }
            .testTag(item.selector_id.ifEmpty { "calendar-item-${item.title}" })
            .semantics(mergeDescendants = true) {
                customActions = steps
                role = Role.Button
                if (item.a11y_label.isNotEmpty()) contentDescription = item.a11y_label
            },
    ) {
        if (!dashed) Box(
            Modifier
                .width(3.dp)
                .fillMaxHeight()
                .background(if (item.overdue) StateColor.Red.fill else itemColor),
        )
        if (vertical) {
            Column(Modifier.weight(1f).padding(vertical = 2.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                if (isTask) CalendarTaskCircle(item, if (item.overdue) StateColor.Red.fill else itemColor, onTap)
                Text(
                    item.title,
                    style = kitTextStyle(KitType.Badge).copy(
                        fontWeight = FontWeight.SemiBold,
                        textDecoration = if (item.done) TextDecoration.LineThrough else TextDecoration.None,
                    ),
                    color = if (item.done) Surface.meta else calendarHueText(item),
                    overflow = TextOverflow.Ellipsis,
                    maxLines = 1,
                    modifier = Modifier.weight(1f).fillMaxWidth().layout { measurable, bounds ->
                        val text = measurable.measure(Constraints.fixed(bounds.maxHeight, bounds.maxWidth))
                        layout(bounds.maxWidth, bounds.maxHeight) {
                            text.placeWithLayer((bounds.maxWidth - text.width) / 2, (bounds.maxHeight - text.height) / 2) {
                                rotationZ = 90f
                            }
                        }
                    },
                )
            }
            return@Row
        }
        Column(
            Modifier
                .weight(1f)
                .padding(horizontal = if (compact) 4.dp else 8.dp, vertical = 3.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Row(
                Modifier.weight(1f, fill = false),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                if (isTask) {
                    CalendarTaskCircle(item, if (item.overdue) StateColor.Red.fill else itemColor, onTap)
                } else if (item.kind == RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_PERSON_DATE) {
                    CentraidIcon("Gift", tint = itemColor, size = 11.dp)
                }
                val style = kitTextStyle(if (compact) KitType.Cell else KitType.Meta).copy(
                    fontWeight = FontWeight.SemiBold,
                    textDecoration = if (item.done) TextDecoration.LineThrough else TextDecoration.None,
                )
                val ink = if (item.done) Surface.meta else calendarHueText(item)
                if (compact) {
                    CalendarShortTitle(item.title, style, ink, Modifier.weight(1f))
                } else if (isShort) {
                    CalendarShortLine(item, style, ink, Modifier.weight(1f))
                } else {
                    Text(
                        text = item.title,
                        style = style,
                        color = ink,
                        maxLines = 3,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
            if (!compact && !isShort && item.time_label.isNotEmpty()) {
                Text(
                    text = if (item.detail.isEmpty()) item.time_label else "${item.time_label} · ${item.detail}",
                    style = kitTextStyle(KitType.Badge),
                    color = if (item.overdue) StateColor.Red.text else calendarHueText(item),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (!compact && !isShort && item.tentative) {
                KitBadge(label = KitWords.CALENDAR_STATE_TENTATIVE, state = StateColor.Amber)
            }
        }
    }
}

@Composable
private fun CalendarAllDayChip(
    item: RoomCalendarItem,
    onTap: (String) -> Unit,
) {
    val itemColor = resolveCalendarItemColor(item)
    val isTask = item.kind == RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_TASK
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = KitGeometry.ROW_MIN)
            .clip(RoundedCornerShape(6.dp))
            .background(itemColor.copy(alpha = 0.14f))
            .clickable(enabled = item.selector_id.isNotEmpty()) { onTap(item.selector_id) }
            .padding(horizontal = 8.dp, vertical = 5.dp)
            .testTag(item.selector_id.ifEmpty { "calendar-allday-${item.title}" })
            .semantics(mergeDescendants = true) {
                role = Role.Button
                if (item.a11y_label.isNotEmpty()) contentDescription = item.a11y_label
            },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        if (isTask) {
            CalendarTaskCircle(item, if (item.overdue) StateColor.Red.fill else itemColor, onTap)
        } else if (item.kind == RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_PERSON_DATE) {
            CentraidIcon("Gift", tint = itemColor, size = 12.dp)
        } else {
            Box(Modifier.width(3.dp).height(14.dp).clip(RoundedCornerShape(1.5.dp)).background(itemColor))
        }
        Text(
            text = item.title,
            style = kitTextStyle(KitType.Meta).copy(
                textDecoration = if (item.done) TextDecoration.LineThrough else TextDecoration.None,
            ),
            color = if (item.done) Surface.meta else calendarHueText(item),
            modifier = Modifier.weight(1f),
        )
        if (item.tentative) {
            Box(Modifier.size(6.dp).clip(CircleShape).background(StateColor.Amber.fill))
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun CalendarAllDayBars(
    grid: RoomCalendarGrid,
    wide: Boolean,
    onTap: (String) -> Unit,
    onPickDay: (String) -> Unit,
    onCreateAt: (String, Int, Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    Box(modifier.fillMaxWidth().testTag("calendar-all-day-bars")) {
        Row(Modifier.matchParentSize()) {
            grid.days.forEach { day ->
                Box(
                    Modifier
                        .weight(1f)
                        .fillMaxHeight()
                        .combinedClickable(
                            onClick = { onPickDay(day.day) },
                            onLongClick = { onCreateAt(day.day, 0, true) },
                        ),
                )
            }
        }
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            grid.bars.groupBy { it.row }.toSortedMap().values.forEach { bars ->
                Row(Modifier.fillMaxWidth()) {
                    var column = 0
                    bars.sortedBy { it.column }.forEach { bar ->
                        val item = bar.item ?: return@forEach
                        if (bar.column > column) Spacer(Modifier.weight((bar.column - column).toFloat()))
                        column = bar.column + bar.span
                        CalendarBar(item, wide, onTap, Modifier.weight(bar.span.toFloat()))
                    }
                    if (column < grid.days.size) Spacer(Modifier.weight((grid.days.size - column).toFloat()))
                }
            }
            if (grid.days.any { it.more_label.isNotEmpty() }) {
                Row(Modifier.fillMaxWidth()) {
                    grid.days.forEach { day ->
                        KitText(
                            day.more_label,
                            KitType.Badge,
                            Surface.meta,
                            Modifier.weight(1f).padding(horizontal = 4.dp),
                            textAlign = TextAlign.Center,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun CalendarBar(
    item: RoomCalendarItem,
    wide: Boolean,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val itemColor = resolveCalendarItemColor(item)
    Box(
        modifier
            .padding(end = 2.dp)
            .clip(RoundedCornerShape(if (wide) 6.dp else 4.dp))
            .background(itemColor.copy(alpha = 0.18f))
            .clickable(enabled = item.selector_id.isNotEmpty()) { onTap(item.selector_id) }
            .padding(horizontal = if (wide) 6.dp else 3.dp, vertical = if (wide) 5.dp else 2.dp)
            .testTag(item.selector_id.ifEmpty { "calendar-bar-${item.title}" })
            .semantics(mergeDescendants = true) {
                role = Role.Button
                if (item.a11y_label.isNotEmpty()) contentDescription = item.a11y_label
            },
    ) {
        KitText(item.title, if (wide) KitType.Meta else KitType.Cell, calendarHueText(item), maxLines = 1)
    }
}

/** A title and the same without its last word, and so on down to its first. */
internal fun calendarTitleCuts(title: String): List<String> {
    val words = title.split(' ').filter { it.isNotEmpty() }
    return words.indices.reversed().map { words.take(it + 1).joinToString(" ") }
}

/** One line of as many whole words as the column holds; the first alone may shrink to fit. */
@Composable
private fun CalendarShortTitle(title: String, style: TextStyle, color: Color, modifier: Modifier = Modifier) {
    val measurer = rememberTextMeasurer()
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val room = constraints.maxWidth
        val (words, size) = remember(title, style, room) {
            val cuts = calendarTitleCuts(title)
            val width = { cut: String -> measurer.measure(cut, style, maxLines = 1, softWrap = false).size.width }
            val whole = cuts.firstOrNull { width(it) <= room }
            val first = cuts.lastOrNull() ?: title
            if (whole != null) whole to style.fontSize
            else first to style.fontSize * (room.toFloat() / width(first).coerceAtLeast(1)).coerceIn(0.75f, 1f)
        }
        Text(words, style = style.copy(fontSize = size), color = color, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun CalendarShortLine(item: RoomCalendarItem, style: TextStyle, color: Color, modifier: Modifier = Modifier) {
    val measurer = rememberTextMeasurer()
    val timeStyle = kitTextStyle(KitType.Badge)
    val gap = with(LocalDensity.current) { 4.dp.roundToPx() }
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val room = constraints.maxWidth
        val both = remember(item.title, item.time_label, style, timeStyle, room) {
            val width = { words: String, look: TextStyle -> measurer.measure(words, look, maxLines = 1, softWrap = false).size.width }
            width(item.title, style) + gap + width(item.time_label, timeStyle) <= room
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(
                text = item.title,
                style = style,
                color = color,
                maxLines = if (rememberLargestText()) 3 else 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (both && item.time_label.isNotEmpty()) {
                Text(
                    text = item.time_label,
                    style = timeStyle,
                    color = if (item.overdue) StateColor.Red.text else Surface.meta,
                    maxLines = 1,
                )
            }
        }
    }
}

/** An event's menu as a screen reader's actions. */
private fun menuActions(item: RoomCalendarItem, onTap: (String) -> Unit): List<CustomAccessibilityAction> =
    item.menu?.sections.orEmpty()
        .flatMap { it.items }
        .flatMap { entry -> entry.submenu.ifEmpty { listOf(entry) } }
        .map { entry -> CustomAccessibilityAction(entry.label) { onTap(entry.selector_id); true } }

@Composable
private fun CalendarItemRow(
    item: RoomCalendarItem,
    onTap: (String) -> Unit,
) {
    val itemColor = resolveCalendarItemColor(item)
    val isTask = item.kind == RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_TASK
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = KitGeometry.ROW_MIN)
            .clickable(enabled = item.selector_id.isNotEmpty()) { onTap(item.selector_id) }
            .padding(vertical = 8.dp)
            .testTag(item.selector_id.ifEmpty { "calendar-row-${item.title}" })
            .semantics(mergeDescendants = true) {
                customActions = menuActions(item, onTap)
                role = Role.Button
                if (item.a11y_label.isNotEmpty()) contentDescription = item.a11y_label
            },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        when {
            isTask -> CalendarTaskCircle(
                item,
                if (item.overdue) StateColor.Red.fill else itemColor,
                onTap,
                size = 18.dp,
            )
            item.kind == RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_PERSON_DATE ->
                CentraidIcon("Gift", tint = itemColor, size = 18.dp)
            else -> Box(
                Modifier
                    .width(4.dp)
                    .height(28.dp)
                    .clip(RoundedCornerShape(2.dp))
                    .background(itemColor),
            )
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                text = item.title,
                style = kitTextStyle(KitType.Row).copy(
                    textDecoration = if (item.done) TextDecoration.LineThrough else TextDecoration.None,
                ),
                color = if (item.done) Surface.meta else Surface.ink,
                maxLines = if (rememberLargestText()) Int.MAX_VALUE else 2,
                overflow = TextOverflow.Ellipsis,
            )
            val under = listOf(item.time_label, item.detail).filter { it.isNotEmpty() }.joinToString(" · ")
            if (under.isNotEmpty()) {
                KitText(
                    text = under,
                    rung = KitType.Meta,
                    color = if (item.overdue) StateColor.Red.text else Surface.meta,
                    maxLines = 1,
                )
            }
        }
        if (item.tentative) {
            KitBadge(label = KitWords.CALENDAR_STATE_TENTATIVE, state = StateColor.Amber)
        }
    }
}

@Composable
private fun CalendarTaskCircle(
    item: RoomCalendarItem,
    color: Color,
    onTap: (String) -> Unit,
    size: Dp = 14.dp,
) {
    val done = item.done
    val target = if (item.projected) item.selector_id else item.check_selector_id
    val press = rememberInsetPress()
    Box(
        Modifier
            .then(
                if (target.isEmpty()) {
                    Modifier
                } else {
                    press.button(role = Role.Checkbox) { onTap(target) }
                        .testTag(item.check_selector_id.ifEmpty { "calendar-projected-${item.title}" })
                        .semantics {
                            contentDescription = item.title
                            toggleableState = ToggleableState(done)
                        }
                },
            )
            .size(size)
            .then(press.face(filled = done))
            .then(
                when {
                    done -> Modifier.background(color)
                    item.projected -> Modifier.drawBehind {
                        val width = 1.5.dp.toPx()
                        drawCircle(
                            color,
                            radius = (this.size.minDimension - width) / 2,
                            style = Stroke(width, pathEffect = PathEffect.dashPathEffect(floatArrayOf(3.dp.toPx(), 2.dp.toPx()))),
                        )
                    }
                    else -> Modifier.border(1.5.dp, color, CircleShape)
                },
            ),
        contentAlignment = Alignment.Center,
    ) {
        if (done) {
            CentraidIcon("Check", tint = Color.White, size = size * 0.65f)
        }
    }
}

private fun Modifier.centerOnRule(y: Dp): Modifier = layout { measurable, bounds ->
    val mark = measurable.measure(bounds)
    layout(mark.width, mark.height) {
        mark.placeRelative(0, (y.toPx() - mark.height / 2f).roundToInt())
    }
}

@Composable
private fun CalendarNowBadge(clock: CalendarClock, minute: Int, modifier: Modifier = Modifier) {
    val ink = appAccent("calendar")
    val (shown, spoken) = remember(clock, minute) { clock.badge(minute) to clock.time(minute) }
    Box(modifier.fillMaxWidth().padding(end = LABEL_GAP), contentAlignment = Alignment.CenterEnd) {
        KitText(
            shown,
            KitType.Badge,
            ink.onFill,
            Modifier.testTag("calendar-now-time").semantics { contentDescription = spoken }
                .clip(CircleShape).background(ink.fill).padding(horizontal = BADGE_INSET),
            maxLines = 1,
        )
    }
}

/** Where a lifted event would start, as the clock says it and a line across the hours. */
@Composable
internal fun CalendarMovingLine(clock: CalendarClock, minute: Int, y: Dp, leading: Dp) {
    CalendarNowLine(y, leading) {
        HoldGridText { CalendarNowBadge(clock, minute, Modifier.width(leading)) }
    }
}

@Composable
private fun CalendarNowLine(y: Dp, strip: Dp = 0.dp, badge: (@Composable () -> Unit)? = null) {
    val ink = appAccent("calendar")
    Box(
        Modifier.fillMaxWidth().centerOnRule(y).testTag("calendar-now-line").drawBehind {
            val from = strip.toPx()
            val (left, right) = if (layoutDirection == LayoutDirection.Rtl) 0f to size.width - from else from to size.width
            drawLine(ink.fill, Offset(left, center.y), Offset(right, center.y), 1.5.dp.toPx())
        },
    ) {
        if (badge != null) badge() else Box(Modifier.size(8.dp).clip(CircleShape).background(ink.fill))
    }
}

/**
 * From the edge of the screen to where events start, in Day and Three days. The now badge is the
 * widest thing in it, so larger text widens it by what the badge needs.
 */
@Composable
internal fun calendarStripWidth(): Dp {
    val measurer = rememberTextMeasurer()
    val style = kitTextStyle(KitType.Badge)
    val density = heldGridDensity()
    return remember(style, density) {
        val clock = measurer.measure("00:00", style, maxLines = 1, softWrap = false, density = density).size.width
        with(density) { maxOf(STRIP, clock.toDp() + BADGE_INSET * 2 + LABEL_GAP) }
    }
}

internal data class PlacedCalendarItem(
    val item: RoomCalendarItem,
    val lane: Int,
    val laneCount: Int,
)

internal fun layoutTimedItems(items: List<RoomCalendarItem>, minimumMinutes: Int = 30): List<PlacedCalendarItem> {
    val sorted = items.sortedWith(compareBy<RoomCalendarItem>({ it.start_minute }, { it.end_minute }, { it.selector_id }))
    val laneEnds = mutableListOf<Int>()
    val cluster = mutableListOf<Pair<RoomCalendarItem, Int>>()
    val placements = ArrayList<PlacedCalendarItem>(items.size)
    var clusterEnd = 0
    fun flush() {
        for ((item, lane) in cluster) placements.add(PlacedCalendarItem(item, lane, laneEnds.size))
        cluster.clear()
        laneEnds.clear()
    }

    for (item in sorted) {
        if (item.start_minute >= clusterEnd) flush()
        val end = max(item.end_minute, item.start_minute + minimumMinutes)
        val lane = laneEnds.indexOfFirst { it <= item.start_minute }.takeIf { it >= 0 } ?: laneEnds.size
        if (lane == laneEnds.size) laneEnds.add(end) else laneEnds[lane] = end
        cluster.add(item to lane)
        clusterEnd = max(clusterEnd, end)
    }
    flush()
    return placements
}

/** Read once for a day: a live clock crossing an hour must not scroll away from the member’s place. */
private fun openingHour(days: List<RoomCalendarDay>, nowMinute: Int): Int {
    val minute = if (days.any { it.today } && nowMinute in 0 until DAY_MINUTES) {
        nowMinute
    } else {
        days.flatMap { it.items }.filter { !it.all_day }.minOfOrNull { it.start_minute } ?: (8 * 60)
    }
    return max(minute / 60 - 1, 0)
}

private fun minuteToDp(minute: Int, hourHeight: Dp): Dp = hourHeight * (minute.coerceAtLeast(0) / 60f)

internal fun slotTime(day: RoomCalendarDay, mark: CalendarHourMark): String =
    day.label.ifEmpty { day.day } + ", " + mark.spoken

private fun slotLabel(day: RoomCalendarDay, mark: CalendarHourMark): String =
    KitWords.createCalendarEventAt(day.label.ifEmpty { day.day }, mark.spoken)

internal data class CalendarHourMark(val hour: String, val ampm: String) {
    val spoken: String = if (ampm.isEmpty()) hour else "$hour $ampm"
}

/** The gutter's hours as Apple's Calendar draws them: "5 AM" and the noon word, or "05:00" on a 24-hour clock. */
internal fun calendarHourMarks(twentyFourHour: Boolean, am: String, pm: String, noon: String): List<CalendarHourMark> =
    (0 until 24).map { hour ->
        when {
            twentyFourHour -> CalendarHourMark("${hour.toString().padStart(2, '0')}:00", "")
            hour == 12 -> CalendarHourMark(noon, "")
            else -> CalendarHourMark(((hour + 11) % 12 + 1).toString(), if (hour < 12) am else pm)
        }
    }

internal class CalendarClock(private val locale: Locale, twentyFourHour: Boolean) {
    private val periods = if (twentyFourHour) null else DateFormatSymbols.getInstance(locale).amPmStrings
    val marks = if (periods == null) {
        calendarHourMarks(true, "", "", "")
    } else {
        calendarHourMarks(false, periods[0], periods[1], noonWord(locale, periods[1]))
    }

    fun time(minute: Int): String {
        val hour = minute / 60
        if (periods == null) return "%02d:%02d".format(locale, hour, minute % 60)
        val half = periods[if (hour % 24 < 12) 0 else 1]
        return "%d:%02d %s".format(locale, (hour + 11) % 12 + 1, minute % 60, half)
    }

    /** The now badge: the hours beside it say which half of the day it is. */
    fun badge(minute: Int): String =
        if (periods == null) time(minute) else "%d:%02d".format(locale, (minute / 60 + 11) % 12 + 1, minute % 60)
}

private val calendarClocks by lazy { android.util.LruCache<Pair<Locale, Boolean>, CalendarClock>(2) }

internal fun calendarClock(locale: Locale, twentyFourHour: Boolean): CalendarClock {
    val key = locale to twentyFourHour
    return calendarClocks.get(key) ?: CalendarClock(locale, twentyFourHour).also { calendarClocks.put(key, it) }
}

@Composable
internal fun rememberCalendarClock(): CalendarClock {
    val locale = LocalConfiguration.current.locales[0]
    val twentyFourHour = android.text.format.DateFormat.is24HourFormat(LocalContext.current)
    return remember(locale, twentyFourHour) { calendarClock(locale, twentyFourHour) }
}

private fun noonWord(locale: Locale, pm: String): String {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return "12 $pm"
    val noon = android.icu.util.Calendar.getInstance(android.icu.util.TimeZone.GMT_ZONE, locale).apply {
        clear()
        set(2001, 0, 1, 12, 0)
    }
    val word = android.icu.text.SimpleDateFormat("B", locale)
        .apply { timeZone = android.icu.util.TimeZone.GMT_ZONE }
        .format(noon.time)
    return word.takeIf { it.isNotBlank() && it.none(Char::isDigit) }
        ?.replaceFirstChar { it.titlecase(locale) }
        ?: "12 $pm"
}

@Composable
private fun CalendarHourGutter(
    marks: List<CalendarHourMark>,
    height: Dp,
    endPadding: Dp,
    nowMinute: Int? = null,
) {
    val color = Surface.meta
    val hourStyle = kitTextStyle(KitType.Hour)
    val periodStyle = kitTextStyle(KitType.Ampm)
    Column(Modifier.fillMaxWidth().padding(end = endPadding), horizontalAlignment = Alignment.End) {
        HOURS.forEach { hour ->
            Box(Modifier.height(height)) {
                if (nowMinute == null || nowMinute - hour * 60 !in -24..24) {
                    Row(Modifier.centerOnRule(0.dp).testTag("calendar-hour-$hour")) {
                        val mark = marks[hour]
                        Text(
                            mark.hour, Modifier.alignByBaseline(), color = color, style = hourStyle,
                            overflow = TextOverflow.Ellipsis, maxLines = 1,
                        )
                        if (mark.ampm.isNotEmpty()) {
                            Text(
                                mark.ampm, Modifier.alignByBaseline(), color = color, style = periodStyle,
                                overflow = TextOverflow.Ellipsis, maxLines = 1,
                            )
                        }
                    }
                }
            }
        }
    }
}

internal fun splitDayHeader(day: RoomCalendarDay): Pair<String, String> =
    day.weekday_initial to day.number_label.ifEmpty { extractDayNumber(day) }

internal fun calendarDayDescription(day: RoomCalendarDay): String =
    day.a11y_label.ifEmpty { day.label.ifEmpty { day.day } }

/**
 * Adds display-only blanks before the first day, weeks starting on the ISO weekday Rust says.
 * Every nonblank cell retains its real Rust date/selector.
 */
internal fun calendarWeeks(days: List<RoomCalendarDay>, firstWeekday: Int): List<List<RoomCalendarDay?>> {
    if (days.isEmpty()) return emptyList()
    val first = runCatching { LocalDate.parse(days.first().day) }.getOrNull() ?: return days.chunked(7).map { it.map { day -> day } }
    val start = firstWeekday.takeIf { it in 1..7 } ?: 1
    val cells = List((first.dayOfWeek.value - start + 7) % 7) { null } + days
    val padded = cells + List((7 - cells.size % 7) % 7) { null }
    return padded.chunked(7)
}

internal fun weekendColumns(weeks: List<List<RoomCalendarDay?>>): Set<Int> =
    (0..6).filter { column -> weeks.any { it.getOrNull(column)?.weekend == true } }.toSet()

private fun monthLabel(firstDay: RoomCalendarDay): String =
    firstDay.label.trim().split(Regex("\\s+")).lastOrNull()?.takeIf { it.any(Char::isLetter) }.orEmpty()

private fun extractDayNumber(day: RoomCalendarDay): String {
    val fromIso = day.day.split("-").lastOrNull()?.toIntOrNull()
    if (fromIso != null) return fromIso.toString()
    val digits = day.label.filter(Char::isDigit).toIntOrNull()
    return digits?.toString() ?: day.label
}

/** A Month cell names its events, and falls back to one dot at the largest text (owner, 2026-12-04). */
internal fun monthCellNamesEvents(largestText: Boolean): Boolean = !largestText

@Composable
private fun MonthCellLines(day: RoomCalendarDay) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 2.dp).clearAndSetSemantics {},
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        day.items.take(day.month_shown).forEach { item ->
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                Box(
                    Modifier
                        .size(width = 2.dp, height = 11.dp)
                        .clip(RoundedCornerShape(1.dp))
                        .background(resolveCalendarItemColor(item)),
                )
                CalendarShortTitle(
                    item.title,
                    kitTextStyle(KitType.Cell),
                    if (day.in_scope) Surface.ink else Surface.meta.copy(alpha = 0.65f),
                )
            }
        }
        if (day.more_label.isNotEmpty()) {
            KitText(day.more_label, KitType.Cell, Surface.meta, Modifier.padding(start = 5.dp), maxLines = 1)
        }
    }
}

private val DEEP_TEXT_HUES = setOf(
    "calendar", "reminders", "notes", "people", "docs", "money", "locker", "health", "photos",
    "rose", "ochre", "forest", "teal", "slate", "indigo", "violet",
    "blue", "mustard", "petrol", "graphite", "raspberry", "orchid",
)

@Composable
private fun calendarHueText(item: RoomCalendarItem): Color {
    val key = item.hue_key.lowercase().removePrefix("app.")
    val name = when {
        key in DEEP_TEXT_HUES -> key
        key == "green" || key == "income" -> "green"
        key == "red" || key == "expense" || key == "net" -> "red"
        key == "amber" || key == "warning" -> "amber"
        item.kind == RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_TASK -> "reminders"
        item.kind == RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_PERSON_DATE -> "people"
        else -> "calendar"
    }
    return centraidColor("textDeep" + name.replaceFirstChar(Char::uppercaseChar))
}

@Composable
private fun resolveCalendarItemColor(item: RoomCalendarItem): Color =
    canvasHueColor(item.hue_key) ?: when (item.kind) {
        RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_TASK -> appAccent("reminders").fill
        RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_PERSON_DATE -> appAccent("people").fill
        else -> appAccent("calendar").fill
    }

@Composable
internal fun resolveCanvasHueColor(hueKey: String, fallback: Color): Color = canvasHueColor(hueKey) ?: fallback

@Composable
private fun canvasHueColor(hueKey: String): Color? = listColor(hueKey) ?: when (hueKey.lowercase()) {
    "calendar" -> appAccent("calendar").fill
    "docs" -> appAccent("docs").fill
    "health" -> appAccent("health").fill
    "locker" -> appAccent("locker").fill
    "money" -> appAccent("money").fill
    "notes" -> appAccent("notes").fill
    "people" -> appAccent("people").fill
    "photos" -> appAccent("photos").fill
    "reminders" -> appAccent("reminders").fill
    "green" -> StateColor.Green.fill
    "red" -> StateColor.Red.fill
    "amber" -> StateColor.Amber.fill
    "rose", "ochre", "forest", "teal", "slate" -> centraidColor("c" + hueKey.lowercase().replaceFirstChar(Char::uppercaseChar))
    else -> null
}

/** A sideways swipe steps one period back or on; vertical drags stay with the scrolling around it. */
private fun Modifier.stepSwipe(grid: RoomCalendarGrid, onTap: (String) -> Unit): Modifier =
    pointerInput(grid.prev_selector_id, grid.next_selector_id) {
        val reach = 56.dp.toPx()
        var travelled = 0f
        detectHorizontalDragGestures(
            onDragStart = { travelled = 0f },
            onDragEnd = {
                if (travelled < -reach && grid.next_selector_id.isNotEmpty()) onTap(grid.next_selector_id)
                if (travelled > reach && grid.prev_selector_id.isNotEmpty()) onTap(grid.prev_selector_id)
            },
        ) { _, amount -> travelled += amount }
    }
