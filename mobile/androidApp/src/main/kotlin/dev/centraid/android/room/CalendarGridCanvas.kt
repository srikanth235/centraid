package dev.centraid.android.room

import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.draw.drawBehind
import dev.centraid.android.theme.centraidColor
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.ui.layout.onSizeChanged
import android.os.Build
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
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
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCalendarCreateAt
import centraid.core.v1.RoomCalendarDay
import centraid.core.v1.RoomCalendarGrid
import centraid.core.v1.RoomCalendarItem
import centraid.core.v1.RoomCalendarItemKind
import centraid.core.v1.RoomCalendarPickDay
import centraid.core.v1.RoomCalendarView
import centraid.core.v1.RoomCanvasEvent
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.HoldGridText
import dev.centraid.android.kit.KitBadge
import dev.centraid.android.kit.KitChip
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.StateColor
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import dev.centraid.android.kit.kitCard
import dev.centraid.android.kit.kitTextStyle
import dev.centraid.android.kit.listColor
import dev.centraid.android.kit.rememberLargestText
import dev.centraid.design.KitWords
import java.text.DateFormatSymbols
import java.time.LocalDate
import java.util.Locale
import kotlin.math.max
import kotlin.math.min

private const val DEFAULT_START_HOUR = 8
private const val DEFAULT_END_HOUR = 18
private val HOUR_ROW_HEIGHT = 56.dp
private val DAY_EVENT_MIN_HEIGHT = 30.dp
private val COMPACT_HOUR_ROW_HEIGHT = 88.dp

private const val OVERDUE_ROWS_SHOWN = 3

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

    Box(modifier.fillMaxWidth()) {
    Column(
        Modifier
            .fillMaxWidth()
            .testTag("canvas-calendar-grid"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        CalendarControlStrip(grid = grid, onTap = onTap)

        when (grid.view) {
            RoomCalendarView.ROOM_CALENDAR_VIEW_DAY -> CalendarDayView(
                grid = grid,
                onTap = onTap,
                onPickDay = onPickDay,
                onCreateAt = onCreateAt,
            )
            RoomCalendarView.ROOM_CALENDAR_VIEW_WEEK -> CalendarWeekView(
                grid = grid,
                onTap = onTap,
                onPickDay = onPickDay,
                onCreateAt = onCreateAt,
            )
            RoomCalendarView.ROOM_CALENDAR_VIEW_MONTH -> CalendarMonthView(
                grid = grid,
                onPickDay = onPickDay,
                onCreateAt = onCreateAt,
            )
            RoomCalendarView.ROOM_CALENDAR_VIEW_LIST -> CalendarListView(
                grid = grid,
                onTap = onTap,
                onPickDay = onPickDay,
            )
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
    }
}

@Composable
private fun CalendarControlStrip(
    grid: RoomCalendarGrid,
    onTap: (String) -> Unit,
) {
    if (grid.view_label.isEmpty()) return
    val largest = rememberLargestText()
    var menuOpen by remember { mutableStateOf(false) }
    Column(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER)
            .testTag("calendar-controls"),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        val year = grid.view == RoomCalendarView.ROOM_CALENDAR_VIEW_YEAR
        if (year) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                CalendarRoundKey(grid.prev_label, "ChevronLeft", grid.prev_selector_id, onTap)
                Text(
                    grid.days.firstOrNull()?.day.orEmpty().take(4),
                    style = kitTextStyle(KitType.Title),
                    color = Surface.ink,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.weight(1f).semantics { heading() },
                )
                CalendarRoundKey(grid.next_label, "ChevronRight", grid.next_selector_id, onTap)
            }
        }
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Box {
                val shape = RoundedCornerShape(percent = 50)
                Row(
                    Modifier
                        .heightIn(min = KitGeometry.ROW_MIN)
                        .clip(shape)
                        .background(Surface.card)
                        .border(KitGeometry.HAIRLINE, Surface.border, shape)
                        .clickable { menuOpen = true }
                        .padding(horizontal = 14.dp)
                        .testTag(grid.view_menu?.selector_id?.ifEmpty { "calendar-view" } ?: "calendar-view")
                        .semantics(mergeDescendants = true) {
                            role = Role.Button
                            contentDescription = grid.view_label
                        },
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    KitText(grid.view_label, KitType.Row, Surface.ink, maxLines = 1)
                    CentraidIcon("ChevronDown", tint = Surface.meta, size = 14.dp)
                }
                grid.view_menu?.let { menu ->
                    RoomDropdownMenu(
                        menu = menu,
                        expanded = menuOpen,
                        onDismiss = { menuOpen = false },
                        onTap = { id ->
                            menuOpen = false
                            onTap(id)
                        },
                    )
                }
            }
            // The year's hint ("Tap a month to open it") sits beside the view control.
            if (grid.view == RoomCalendarView.ROOM_CALENDAR_VIEW_YEAR && grid.range_label.isNotEmpty() && !largest) {
                KitText(grid.range_label, KitType.Meta, Surface.meta, Modifier.weight(1f).padding(horizontal = 8.dp), maxLines = 1)
            } else {
                Spacer(Modifier.weight(1f))
            }
            if (grid.today_selector_id.isNotEmpty()) {
                CalendarRoundKey(grid.today_label.ifEmpty { KitWords.TODAY }, "", grid.today_selector_id, onTap)
            }
            if (!year) {
                CalendarRoundKey(grid.prev_label, "ChevronLeft", grid.prev_selector_id, onTap)
                CalendarRoundKey(grid.next_label, "ChevronRight", grid.next_selector_id, onTap)
            }
        }
        if (grid.range_label.isNotEmpty() && (grid.view != RoomCalendarView.ROOM_CALENDAR_VIEW_YEAR || largest)) {
            KitText(grid.range_label, KitType.Meta, Surface.meta, maxLines = if (largest) Int.MAX_VALUE else 1)
        }
        if (grid.days.isEmpty() && grid.empty_line.isNotEmpty()) {
            KitText(grid.empty_line, KitType.Row, Surface.meta, Modifier.padding(vertical = 16.dp))
        }
    }
}

@Composable
internal fun CalendarRoundKey(
    label: String,
    icon: String,
    selectorId: String,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (selectorId.isEmpty()) return
    val shape = RoundedCornerShape(percent = 50)
    Box(
        modifier
            .heightIn(min = KitGeometry.ROW_MIN)
            .widthIn(min = KitGeometry.ROW_MIN)
            .clip(shape)
            .background(Surface.card)
            .border(KitGeometry.HAIRLINE, Surface.border, shape)
            .clickable { onTap(selectorId) }
            .padding(horizontal = if (icon.isEmpty()) 16.dp else 0.dp)
            .testTag(selectorId)
            .semantics(mergeDescendants = true) {
                role = Role.Button
                contentDescription = label
            },
        contentAlignment = Alignment.Center,
    ) {
        if (icon.isEmpty()) {
            KitText(label, KitType.Row, Surface.ink, maxLines = 1)
        } else {
            CentraidIcon(icon, tint = Surface.ink, size = 16.dp)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class, ExperimentalFoundationApi::class)
@Composable
private fun CalendarDayView(
    grid: RoomCalendarGrid,
    onTap: (String) -> Unit,
    onPickDay: (String) -> Unit,
    onCreateAt: (String, Int, Boolean) -> Unit,
) {
    val activeDay = grid.days.firstOrNull { it.selected }
        ?: grid.days.firstOrNull { it.today }
        ?: grid.days.firstOrNull()
        ?: return

    val allDayItems = activeDay.items.filter { it.all_day }
    val timedItems = activeDay.items.filter { !it.all_day }
    val (startHour, endHour) = computeHourWindow(listOf(activeDay), grid.now_minute)

    val pageScrolls = rememberLargestText()
    Column(
        Modifier
            .fillMaxWidth()
            .then(if (pageScrolls) Modifier.verticalScroll(rememberScrollState()) else Modifier)
            .testTag("calendar-view-day"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (grid.strip.isNotEmpty()) {
            CalendarDayStrip(days = grid.strip, onPickDay = onPickDay, modifier = Modifier.stepSwipe(grid, onTap))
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
            val stacked = rememberLargestText()
            val label = grid.all_day_label.ifEmpty { KitWords.ALL_DAY }
            val chips: @Composable (Modifier) -> Unit = { chipModifier ->
                Column(chipModifier, verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    allDayItems.forEach { item ->
                        CalendarAllDayChip(item = item, onTap = onTap)
                    }
                }
            }
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = KitGeometry.GUTTER)
                    .combinedClickable(
                        onClick = {},
                        onLongClick = { onCreateAt(activeDay.day, 0, true) },
                    )
                    .testTag("calendar-allday-lane"),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                if (stacked) {
                    KitText(label, KitType.Meta, Surface.meta)
                    chips(Modifier.fillMaxWidth())
                } else {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        KitText(
                            label,
                            KitType.Meta,
                            Surface.meta,
                            Modifier.width(44.dp).heightIn(min = KitGeometry.ROW_MIN),
                            maxLines = 1,
                        )
                        chips(Modifier.weight(1f))
                    }
                }
            }
            RoomHairline()
        }

        if (grid.overdue.isNotEmpty()) {
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = KitGeometry.GUTTER)
                    .testTag("calendar-overdue-group"),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = KitGeometry.ROW_MIN)
                        .then(
                            if (grid.overdue_selector_id.isEmpty()) Modifier
                            else Modifier.clickable { onTap(grid.overdue_selector_id) }.testTag(grid.overdue_selector_id),
                        )
                        .semantics(mergeDescendants = true) { heading() },
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        grid.overdue_label,
                        style = kitTextStyle(KitType.Row).copy(fontWeight = FontWeight.SemiBold),
                        color = Surface.meta,
                        modifier = Modifier.weight(1f),
                    )
                    KitText(grid.overdue.size.toString(), KitType.Meta, Surface.meta)
                    CentraidIcon("ChevronRight", tint = Surface.meta, size = 14.dp)
                }
                val rows: @Composable (IntRange) -> Unit = { shown ->
                    shown.forEach { idx ->
                        CalendarItemRow(item = grid.overdue[idx], onTap = onTap)
                        if (idx < grid.overdue.lastIndex) RoomHairline()
                    }
                }
                if (pageScrolls) {
                    rows(grid.overdue.indices)
                } else {
                    val first = minOf(grid.overdue.size, OVERDUE_ROWS_SHOWN)
                    val density = LocalDensity.current
                    var firstHeight by remember { mutableIntStateOf(0) }
                    val share = LocalConfiguration.current.screenHeightDp.dp * 0.42f
                    val whole = if (firstHeight > 0) with(density) { firstHeight.toDp() } else KitGeometry.ROW_MIN * first
                    Column(
                        Modifier
                            .heightIn(max = minOf(whole, share))
                            .verticalScroll(rememberScrollState()),
                    ) {
                        Column(Modifier.onSizeChanged { firstHeight = it.height }) { rows(0 until first) }
                        rows(first until grid.overdue.size)
                    }
                }
            }
        }

        if (pageScrolls) {
            Column(Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER)) {
                timedItems.sortedBy { it.start_minute }.forEachIndexed { idx, item ->
                    CalendarItemRow(item = item, onTap = onTap)
                    if (idx < timedItems.lastIndex) RoomHairline()
                }
            }
        } else {
            val openingHour = if (activeDay.today && grid.now_minute in 1..1439) {
                grid.now_minute / 60 - 1
            } else {
                (timedItems.minOfOrNull { it.start_minute } ?: (8 * 60)) / 60 - 1
            }
            FillScroll(opensAt = HOUR_ROW_HEIGHT * max(openingHour - startHour, 0)) {
                CalendarSingleDayTimeGrid(
                    day = activeDay,
                    timedItems = timedItems,
                    startHour = startHour,
                    endHour = endHour,
                    nowMinute = if (activeDay.today) grid.now_minute else null,
                    onTap = onTap,
                    onCreateAt = onCreateAt,
                )
            }
        }
    }
}

@Composable
private fun CalendarDayStrip(
    days: List<RoomCalendarDay>,
    onPickDay: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val accent = appAccent("calendar")
    HoldGridText {
        Row(
            modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp)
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
                            role = Role.Button
                            selected = day.selected
                            contentDescription = day.label.ifEmpty { day.day }
                        },
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    if (parts.first.isNotEmpty()) {
                        KitText(parts.first, KitType.Badge, if (day.weekend) Surface.meta else Surface.ink, maxLines = 1)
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
                            style = kitTextStyle(KitType.Row).copy(
                                fontWeight = if (day.today || day.selected) FontWeight.SemiBold else FontWeight.Normal,
                            ),
                            color = when {
                                day.today -> Color.White
                                day.in_scope && !day.weekend -> Surface.ink
                                else -> Surface.meta
                            },
                            maxLines = 1,
                        )
                    }
                    Row(Modifier.height(5.dp), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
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
private fun CalendarSingleDayTimeGrid(
    day: RoomCalendarDay,
    timedItems: List<RoomCalendarItem>,
    startHour: Int,
    endHour: Int,
    nowMinute: Int?,
    onTap: (String) -> Unit,
    onCreateAt: (String, Int, Boolean) -> Unit,
) {
    val hours = (startHour until endHour).toList()
    val totalHeight = HOUR_ROW_HEIGHT * hours.size
    val eventMinHeight = DAY_EVENT_MIN_HEIGHT * LocalDensity.current.fontScale.coerceAtLeast(1f)
    val minimumMinutes = kotlin.math.ceil(eventMinHeight / HOUR_ROW_HEIGHT * 60).toInt()
    val layouts = layoutTimedItems(timedItems, minimumMinutes)
    val hourMarks = rememberCalendarHourMarks()

    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp),
    ) {
        HoldGridText {
            Column(Modifier.width(46.dp)) {
                hours.forEach { hour ->
                    Box(
                        Modifier
                            .height(HOUR_ROW_HEIGHT)
                            .fillMaxWidth()
                            .padding(end = 6.dp),
                        contentAlignment = Alignment.TopEnd,
                    ) {
                        CalendarHourMarkText(hourMarks[hour])
                    }
                }
            }
        }

        BoxWithConstraints(
            Modifier
                .weight(1f)
                .height(totalHeight),
        ) {
            val columnWidth = maxWidth
            Column(Modifier.fillMaxWidth()) {
                hours.forEach { hour ->
                    Box(
                        Modifier
                            .fillMaxWidth()
                            .height(HOUR_ROW_HEIGHT)
                            .hourSlot(day, hour, hourMarks[hour], onCreateAt),
                    ) {
                        RoomHairline()
                    }
                }
            }

            layouts.forEach { placed ->
                val topDp = minuteToDp(placed.item.start_minute, startHour, HOUR_ROW_HEIGHT)
                val durationMin = max(placed.item.end_minute - placed.item.start_minute, 30)
                val heightDp = (HOUR_ROW_HEIGHT * (durationMin / 60f)).coerceAtLeast(eventMinHeight)
                val laneWidth = columnWidth / placed.laneCount
                val leftDp = laneWidth * placed.lane

                CalendarTimedBlock(
                    item = placed.item,
                    compact = placed.laneCount > 2,
                    onTap = onTap,
                    modifier = Modifier
                        .offset(x = leftDp, y = topDp)
                        .width((laneWidth - 3.dp).coerceAtLeast(24.dp))
                        .height(heightDp),
                )
            }

            if (nowMinute != null && nowMinute in (startHour * 60)..(endHour * 60)) {
                val nowY = minuteToDp(nowMinute, startHour, HOUR_ROW_HEIGHT)
                CalendarNowLine(
                    modifier = Modifier
                        .fillMaxWidth()
                        .offset(y = (nowY - 8.dp).coerceAtLeast(0.dp)),
                    minute = nowMinute,
                )
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun CalendarWeekView(
    grid: RoomCalendarGrid,
    onTap: (String) -> Unit,
    onPickDay: (String) -> Unit,
    onCreateAt: (String, Int, Boolean) -> Unit,
) {
    val days = grid.days
    if (days.isEmpty()) return
    val (startHour, endHour) = computeHourWindow(days, grid.now_minute)
    val hours = (startHour until endHour).toList()
    val totalHeight = COMPACT_HOUR_ROW_HEIGHT * hours.size
    val hourMarks = rememberCalendarHourMarks()
    val anyAllDay = days.any { day -> day.items.any { it.all_day } }

    val pageScrolls = rememberLargestText()
    Column(
        Modifier
            .fillMaxWidth()
            .then(if (pageScrolls) Modifier.verticalScroll(rememberScrollState()) else Modifier)
            .testTag("calendar-view-week"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(Modifier.fillMaxWidth().padding(start = 38.dp, end = 8.dp).stepSwipe(grid, onTap)) {
            CalendarDayStrip(days = days, onPickDay = onPickDay)
        }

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
        } else if (anyAllDay) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(start = 38.dp, end = 8.dp)
                    .testTag("calendar-week-allday"),
                horizontalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                days.forEach { day ->
                    val allDay = day.items.filter { it.all_day }
                    Column(
                        Modifier
                            .weight(1f)
                            .combinedClickable(
                                onClick = { onPickDay(day.day) },
                                onLongClick = { onCreateAt(day.day, 0, true) },
                            ),
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        allDay.take(2).forEach { item ->
                            CalendarCompactPill(item = item, onTap = onTap)
                        }
                        if (day.more_label.isNotEmpty()) {
                            KitText(day.more_label, KitType.Badge, Surface.meta)
                        }
                    }
                }
            }
        }

        if (!pageScrolls) FillScroll {
            Row(Modifier.fillMaxWidth().padding(start = 4.dp, end = 8.dp)) {
                HoldGridText {
                    Column(Modifier.width(34.dp)) {
                        hours.forEach { hour ->
                            Box(
                                Modifier
                                    .height(COMPACT_HOUR_ROW_HEIGHT)
                                    .fillMaxWidth()
                                    .padding(end = 4.dp),
                                contentAlignment = Alignment.TopEnd,
                            ) {
                                CalendarHourMarkText(hourMarks[hour])
                            }
                        }
                    }
                }

                Row(Modifier.weight(1f).height(totalHeight)) {
                    days.forEach { day ->
                        val timed = day.items.filter { !it.all_day }
                        val layouts = layoutTimedItems(timed)
                        BoxWithConstraints(
                            Modifier
                                .weight(1f)
                                .fillMaxHeight()
                                .border(width = 0.5.dp, color = Surface.line),
                        ) {
                            val colWidth = maxWidth
                            Column(Modifier.fillMaxWidth()) {
                                hours.forEach { hour ->
                                    Box(
                                        Modifier
                                            .fillMaxWidth()
                                            .height(COMPACT_HOUR_ROW_HEIGHT)
                                            .hourSlot(day, hour, hourMarks[hour], onCreateAt),
                                    ) {
                                        RoomHairline()
                                    }
                                }
                            }

                            layouts.forEach { placed ->
                                val topDp = minuteToDp(placed.item.start_minute, startHour, COMPACT_HOUR_ROW_HEIGHT)
                                val durationMin = max(placed.item.end_minute - placed.item.start_minute, 30)
                                val heightDp = (COMPACT_HOUR_ROW_HEIGHT * (durationMin / 60f)).coerceAtLeast(24.dp)
                                val laneW = colWidth / placed.laneCount
                                val leftDp = laneW * placed.lane

                                CalendarTimedBlock(
                                    item = placed.item,
                                    compact = true,
                                    vertical = laneW < 38.dp || (placed.item.kind == RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_TASK && heightDp > laneW),
                                    onTap = onTap,
                                    modifier = Modifier
                                        .offset(x = leftDp, y = topDp)
                                        .width((laneW - 2.dp).coerceAtLeast(14.dp))
                                        .height(heightDp),
                                )
                            }

                            if (day.today && grid.now_minute in (startHour * 60)..(endHour * 60)) {
                                val nowY = minuteToDp(grid.now_minute, startHour, COMPACT_HOUR_ROW_HEIGHT)
                                CalendarNowLine(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .offset(y = (nowY - 4.dp).coerceAtLeast(0.dp)),
                                )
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
    val accent = appAccent("calendar")
    val orderedDays = grid.days.sortedBy { runCatching { LocalDate.parse(it.day) }.getOrNull() }
    val weeks = calendarWeeks(orderedDays, grid.first_weekday)
    val weekdays = grid.weekday_header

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
                        color = if (idx >= 5) Surface.meta.copy(alpha = 0.7f) else Surface.meta,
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

@Composable
private fun CalendarListView(
    grid: RoomCalendarGrid,
    onTap: (String) -> Unit,
    onPickDay: (String) -> Unit,
) {
    val accent = appAccent("calendar")
    val visibleDays = grid.days.filter { it.items.isNotEmpty() || it.today || it.selected }
        .ifEmpty { grid.days }

    Column(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER)
            .testTag("calendar-view-list"),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        visibleDays.forEach { day ->
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                KitText(
                    text = day.label.ifEmpty { day.day },
                    rung = KitType.Group,
                    color = if (day.today) accent.text else Surface.meta,
                    modifier = Modifier
                        .clickable { onPickDay(day.day) }
                        .testTag("calendar-day-${day.day}")
                        .semantics { heading() },
                )
                if (day.items.isNotEmpty()) {
                    Column(Modifier.fillMaxWidth().kitCard().padding(horizontal = 12.dp, vertical = 4.dp)) {
                        day.items.forEachIndexed { idx, item ->
                            CalendarItemRow(item = item, onTap = onTap)
                            if (idx < day.items.lastIndex) RoomHairline()
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun CalendarYearView(
    grid: RoomCalendarGrid,
    onPickDay: (String) -> Unit,
) {
    val monthsPerRow = if (rememberLargestText()) 1 else 3
    val months = grid.days.sortedBy { runCatching { LocalDate.parse(it.day) }.getOrNull() }
        .groupBy { runCatching { LocalDate.parse(it.day).withDayOfMonth(1) }.getOrNull() }
        .filterKeys { it != null }
        .entries

    HoldGridText {
        Column(
            Modifier
                .fillMaxWidth()
                .padding(horizontal = KitGeometry.GUTTER)
                .testTag("calendar-view-year"),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            months.chunked(monthsPerRow).forEach { rowMonths ->
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    rowMonths.forEach { (_, monthDays) ->
                        val firstDay = monthDays.minByOrNull { it.day } ?: return@forEach
                        val monthTitle = firstDay.month_label.ifEmpty { monthLabel(firstDay) }
                        Column(
                            Modifier
                                .weight(1f)
                                .clip(RoundedCornerShape(14.dp))
                                .background(Surface.card)
                                .border(KitGeometry.HAIRLINE, Surface.border, RoundedCornerShape(14.dp))
                                .heightIn(min = KitGeometry.ROW_MIN)
                                .clickable { onPickDay(firstDay.day) }
                                .testTag("calendar-month-${firstDay.day}")
                                .semantics(mergeDescendants = true) {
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
                                        KitText(initial, KitType.Badge, Surface.meta, maxLines = 1)
                                    }
                                }
                            }
                            calendarWeeks(monthDays.sortedBy { it.day }, grid.first_weekday).forEach { week ->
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
                                                style = kitTextStyle(KitType.Badge).copy(
                                                    fontFamily = FontFamily.Monospace,
                                                    fontWeight = if (day.today) FontWeight.Bold else null,
                                                ),
                                                color = when {
                                                    day.today -> appAccent().fill
                                                    day.in_scope -> Surface.meta
                                                    else -> Surface.meta.copy(alpha = 0.4f)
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
    val itemColor = resolveCalendarItemColor(item)
    val isTask = item.kind == RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_TASK
    val shape = RoundedCornerShape(8.dp)
    // A reminder and a tentative event are an outline; an event is a tinted block with its calendar's bar.
    val dashed = isTask || item.tentative
    val edge = if (item.overdue) StateColor.Red.fill else itemColor

    val isShort = (item.end_minute - item.start_minute).let { it in 1..44 }
    Row(
        modifier
            .clip(shape)
            .then(
                if (dashed) {
                    Modifier.background(Surface.page.copy(alpha = 0.9f)).drawBehind {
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
                    Modifier.background(itemColor.copy(alpha = if (item.done) 0.08f else 0.14f))
                },
            )
            .clickable(enabled = item.selector_id.isNotEmpty()) { onTap(item.selector_id) }
            .testTag(item.selector_id.ifEmpty { "calendar-item-${item.title}" })
            .semantics(mergeDescendants = true) {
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
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                if (isTask) {
                    CalendarTaskCircle(item, if (item.overdue) StateColor.Red.fill else itemColor, onTap)
                } else if (item.kind == RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_PERSON_DATE) {
                    CentraidIcon("Gift", tint = itemColor, size = 11.dp)
                }
                Text(
                    text = item.title,
                    style = kitTextStyle(if (compact) KitType.Badge else KitType.Meta).copy(
                        fontWeight = FontWeight.SemiBold,
                        textDecoration = if (item.done) TextDecoration.LineThrough else TextDecoration.None,
                    ),
                    color = if (item.done) Surface.meta else calendarHueText(item),
                    maxLines = if (isShort && !rememberLargestText()) 1 else 3,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                if (!compact && isShort && item.time_label.isNotEmpty()) {
                    Text(
                        text = item.time_label,
                        style = kitTextStyle(KitType.Badge),
                        color = if (item.overdue) StateColor.Red.text else Surface.meta,
                        maxLines = 1,
                    )
                }
            }
            if (!compact && !isShort && item.time_label.isNotEmpty()) {
                Text(
                    text = if (item.detail.isEmpty()) item.time_label else "${item.time_label} · ${item.detail}",
                    style = kitTextStyle(KitType.Badge),
                    color = if (item.overdue) StateColor.Red.text else calendarHueText(item).copy(alpha = 0.85f),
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

@Composable
private fun CalendarCompactPill(
    item: RoomCalendarItem,
    onTap: (String) -> Unit,
) {
    val itemColor = resolveCalendarItemColor(item)
    Box(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(4.dp))
            .background(itemColor.copy(alpha = 0.18f))
            .clickable(enabled = item.selector_id.isNotEmpty()) { onTap(item.selector_id) }
            .padding(horizontal = 3.dp, vertical = 2.dp)
            .testTag(item.selector_id.ifEmpty { "calendar-pill-${item.title}" }),
    ) {
        Text(
            text = item.title,
            style = kitTextStyle(KitType.Badge),
            color = calendarHueText(item),
            maxLines = if (rememberLargestText()) 4 else 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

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
    Box(
        Modifier
            .then(
                if (target.isEmpty()) {
                    Modifier
                } else {
                    Modifier
                        .clickable(role = Role.Checkbox) { onTap(target) }
                        .testTag(item.check_selector_id.ifEmpty { "calendar-projected-${item.title}" })
                        .semantics {
                            contentDescription = item.title
                            toggleableState = ToggleableState(done)
                        }
                },
            )
            .size(size)
            .clip(CircleShape)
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

@Composable
private fun CalendarNowLine(modifier: Modifier = Modifier, minute: Int? = null) {
    val ink = appAccent("calendar")
    Row(
        modifier.testTag("calendar-now-line"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (minute != null) {
            val hours = minute / 60
            val twentyFourHour = android.text.format.DateFormat.is24HourFormat(LocalContext.current)
            val shown = if (twentyFourHour) hours else (hours + 11) % 12 + 1
            val half = if (twentyFourHour) "" else " " + java.text.DateFormatSymbols.getInstance().amPmStrings[if (hours % 24 < 12) 0 else 1]
            KitText(
                (if (twentyFourHour) "%02d:%02d" else "%d:%02d").format(shown, minute % 60) + half,
                KitType.Badge,
                ink.onFill,
                Modifier.clip(CircleShape).background(ink.fill).padding(horizontal = 6.dp),
                maxLines = 1,
            )
        } else {
            Box(Modifier.size(8.dp).clip(CircleShape).background(ink.fill))
        }
        Box(Modifier.weight(1f).height(1.5.dp).background(ink.fill))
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

private fun computeHourWindow(days: List<RoomCalendarDay>, nowMinute: Int): Pair<Int, Int> {
    var start = DEFAULT_START_HOUR
    var end = DEFAULT_END_HOUR
    days.forEach { day ->
        day.items
            .filter { !it.all_day && !it.overdue && (it.start_minute > 0 || it.end_minute > 0) }
            .forEach { item ->
                start = min(start, item.start_minute / 60)
                val endHour = (max(item.end_minute, item.start_minute + 30) + 59) / 60
                end = max(end, endHour)
            }
    }
    if (nowMinute in 1..1439) {
        start = min(start, nowMinute / 60)
        end = max(end, (nowMinute / 60) + 1)
    }
    return start.coerceIn(0, 22) to end.coerceIn(start + 2, 24)
}

private fun minuteToDp(minute: Int, startHour: Int, hourHeight: Dp): Dp {
    val offsetMinutes = (minute - startHour * 60).coerceAtLeast(0)
    return hourHeight * (offsetMinutes / 60f)
}

internal fun slotTime(day: RoomCalendarDay, mark: CalendarHourMark): String =
    day.label.ifEmpty { day.day } + ", " + mark.spoken

private fun slotLabel(day: RoomCalendarDay, mark: CalendarHourMark): String =
    KitWords.createCalendarEventAt(day.label.ifEmpty { day.day }, mark.spoken)

internal data class CalendarHourMark(val hour: String, val ampm: String) {
    val spoken: String get() = "$hour $ampm".trimEnd()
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

@Composable
private fun rememberCalendarHourMarks(): List<CalendarHourMark> {
    val context = LocalContext.current
    val locale = LocalConfiguration.current.locales[0]
    val twentyFourHour = android.text.format.DateFormat.is24HourFormat(context)
    return remember(locale, twentyFourHour) {
        val (am, pm) = DateFormatSymbols.getInstance(locale).amPmStrings.let { it[0] to it[1] }
        calendarHourMarks(twentyFourHour, am, pm, noonWord(locale, pm))
    }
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
private fun CalendarHourMarkText(mark: CalendarHourMark) {
    Row {
        KitText(mark.hour, KitType.Hour, Surface.meta, Modifier.alignByBaseline(), maxLines = 1)
        if (mark.ampm.isNotEmpty()) {
            KitText(mark.ampm, KitType.Ampm, Surface.meta, Modifier.alignByBaseline(), maxLines = 1)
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
                KitText(
                    item.title,
                    KitType.Cell,
                    if (day.in_scope) Surface.ink else Surface.meta.copy(alpha = 0.65f),
                    maxLines = 1,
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
private fun resolveCalendarItemColor(item: RoomCalendarItem): Color {
    val fallback = when (item.kind) {
        RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_TASK -> appAccent("reminders").fill
        RoomCalendarItemKind.ROOM_CALENDAR_ITEM_KIND_PERSON_DATE -> appAccent("people").fill
        else -> appAccent("calendar").fill
    }
    return resolveCanvasHueColor(item.hue_key, fallback)
}

@Composable
internal fun resolveCanvasHueColor(hueKey: String, fallback: Color): Color = listColor(hueKey) ?: when (hueKey.lowercase()) {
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
    else -> fallback
}

/** A horizontal swipe on the week strip steps to the previous or next period, as the board's strip does. */
private fun Modifier.stepSwipe(grid: RoomCalendarGrid, onTap: (String) -> Unit): Modifier =
    pointerInput(grid.prev_selector_id, grid.next_selector_id) {
        var travelled = 0f
        detectHorizontalDragGestures(
            onDragStart = { travelled = 0f },
            onDragEnd = {
                if (travelled < -120f && grid.next_selector_id.isNotEmpty()) onTap(grid.next_selector_id)
                if (travelled > 120f && grid.prev_selector_id.isNotEmpty()) onTap(grid.prev_selector_id)
            },
        ) { _, amount -> travelled += amount }
    }
