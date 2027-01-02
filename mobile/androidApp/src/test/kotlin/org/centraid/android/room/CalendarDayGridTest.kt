package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCalendarBar
import centraid.core.v1.RoomCalendarDay
import centraid.core.v1.RoomCalendarGrid
import centraid.core.v1.RoomCalendarItem
import centraid.core.v1.RoomCalendarView
import java.util.Locale
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class CalendarDayGridTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun yearOrdersMonthsAndRealDaysAndSkipsInvalidDates() {
        val days = listOf("2024-02-29", "2025-01-01", "2024-02-01", "2024-02-30", "2024-01-31")
        val months = calendarYearMonths(days.map { RoomCalendarDay(day = it) })
        assertEquals(
            listOf(listOf("2024-01-31"), listOf("2024-02-01", "2024-02-29"), listOf("2025-01-01")),
            months.map { month -> month.map { it.day } },
        )
    }

    @Test
    fun clockReusesLabelsAcrossOpeningsAndKeepsBothHourCyclesSeparate() {
        val twelve = calendarClock(Locale.US, twentyFourHour = false)
        val twentyFour = calendarClock(Locale.US, twentyFourHour = true)
        assertSame(twelve, calendarClock(Locale.US, twentyFourHour = false))
        assertEquals("12:00 AM", twelve.time(0))
        assertEquals("12:05 PM", twelve.time(725))
        assertEquals("12:05", twelve.badge(725))
        assertEquals("00:05", twentyFour.badge(5))
        assertEquals("1 PM", twelve.marks[13].spoken)
        assertEquals("00:05", twentyFour.time(5))
        assertEquals("13:00", twentyFour.marks[13].spoken)
    }

    @Test
    fun currentTimeSpansTheGutterAndTracksSlotGeometryInEitherDirection() {
        val day = RoomCalendarDay(
            day = "2026-11-02",
            today = true,
            items = listOf(RoomCalendarItem(title = "Meeting", selector_id = "event", start_minute = 900, end_minute = 960)),
        )
        val grid = RoomCalendarGrid(view = RoomCalendarView.ROOM_CALENDAR_VIEW_DAY, days = listOf(day), now_minute = 931)
        val direction = mutableStateOf(LayoutDirection.Ltr)
        val taps = mutableListOf<String>()
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(
                    LocalDensity provides Density(2.15f, 1.2f),
                    LocalLayoutDirection provides direction.value,
                    LocalCanvasFills provides true,
                ) {
                    CalendarGridCanvas(grid, onTap = { taps.add(it) }, onCanvas = {})
                }
            }
        }
        fun bounds(tag: String) = rule.onNodeWithTag(tag).assertIsDisplayed().fetchSemanticsNode().boundsInRoot
        for (layout in listOf(LayoutDirection.Ltr, LayoutDirection.Rtl)) {
            rule.runOnIdle { direction.value = layout }
            val slot = bounds("calendar-slot-${day.day}-15")
            val line = bounds("calendar-now-line")
            assertEquals(slot.top + slot.height * 31 / 60, line.center.y, 0.51f)
            assertTrue(line.width > slot.width)
            val clock = bounds("calendar-now-time")
            assertEquals(line.center.y, clock.center.y, 0f)
            if (layout == LayoutDirection.Ltr) {
                assertEquals(slot.right, line.right, 0f)
                assertTrue(clock.right <= slot.left)
            } else {
                assertEquals(slot.left, line.left, 0f)
                assertTrue(clock.left >= slot.right)
            }
            for (hour in listOf(14, 15, 16, 17)) {
                val ruleY = bounds("calendar-slot-${day.day}-$hour").top
                assertEquals(ruleY, bounds("calendar-hour-$hour").center.y, 0.51f)
            }
            rule.onNodeWithTag("event").performTouchInput { click() }
        }
        rule.runOnIdle { assertEquals(listOf("event", "event"), taps) }
    }

    @Test
    fun dayAndThreeDaysStartEveryEventAtOneStripAndTheClockFitsInIt() {
        val birthday = RoomCalendarItem(title = "Ana’s birthday", selector_id = "all", all_day = true)
        val meeting = RoomCalendarItem(title = "Meeting", selector_id = "event", start_minute = 900, end_minute = 960)
        val today = RoomCalendarDay(day = "2026-11-02", today = true, items = listOf(birthday, meeting))
        val rest = listOf("2026-11-03", "2026-11-04").map { RoomCalendarDay(day = it) }
        val day = RoomCalendarGrid(
            view = RoomCalendarView.ROOM_CALENDAR_VIEW_DAY,
            days = listOf(today),
            now_minute = 1439,
            all_day_label = "all-day",
        )
        val three = RoomCalendarGrid(
            view = RoomCalendarView.ROOM_CALENDAR_VIEW_THREE_DAYS,
            days = listOf(today) + rest,
            bars = listOf(RoomCalendarBar(item = birthday, span = 1)),
            now_minute = 1439,
        )
        val shown = mutableStateOf(day)
        val scale = mutableStateOf(1f)
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalDensity provides Density(2f, scale.value)) {
                    key(shown.value, scale.value) { CalendarGridCanvas(shown.value, onTap = {}, onCanvas = {}) }
                }
            }
        }
        fun bounds(tag: String) = rule.onNodeWithTag(tag, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        for (size in listOf(1f, 1.15f, 1.29f)) {
            rule.runOnIdle { scale.value = size; shown.value = day }
            val strip = bounds("event").left
            if (size == 1f) assertEquals(104f, strip, 0.51f) else assertTrue(strip in 104f..120f)
            assertEquals(strip, bounds("all").left, 0.51f)
            assertEquals(bounds("event").right, bounds("all").right, 0.51f)
            val clock = bounds("calendar-now-time")
            assertTrue(clock.left >= 0f)
            assertEquals(strip - 12f, clock.right, 0.51f)
            assertEquals(strip - 12f, bounds("calendar-hour-22").right, 0.51f)
            rule.runOnIdle { shown.value = three }
            assertEquals(strip - 12f, bounds("calendar-now-time").right, 0.51f)
            assertEquals(strip, bounds("event").left, 0.51f)
            assertEquals(strip, bounds("all").left, 0.51f)
            assertEquals(bounds("event").right, bounds("all").right, 1f)
        }
    }

    @Test
    fun currentTimeStaysCenteredAtMidnightAndJustBeforeTheDayEnds() {
        val day = RoomCalendarDay(day = "2026-11-02", today = true)
        val minute = mutableStateOf(0)
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalCanvasFills provides true) {
                    key(minute.value) {
                        CalendarGridCanvas(
                            grid = RoomCalendarGrid(view = RoomCalendarView.ROOM_CALENDAR_VIEW_DAY, days = listOf(day), now_minute = minute.value),
                            onTap = {},
                            onCanvas = {},
                        )
                    }
                }
            }
        }
        fun bounds(tag: String) = rule.onNodeWithTag(tag).assertIsDisplayed().fetchSemanticsNode().boundsInRoot
        val midnight = bounds("calendar-now-line")
        assertEquals(bounds("calendar-slot-${day.day}-0").top, midnight.center.y, 0.51f)
        rule.onNodeWithTag("calendar-hour-0").assertDoesNotExist()
        rule.runOnIdle { minute.value = 1439 }
        val last = bounds("calendar-slot-${day.day}-23")
        val line = bounds("calendar-now-line")
        assertEquals(midnight.height, line.height, 0.51f)
        assertEquals(last.bottom - last.height / 60, line.center.y, 0.51f)
    }

    @Test
    fun tickingAcrossAnHourMovesTheLineWithoutMovingTheViewport() {
        val day = RoomCalendarDay(day = "2026-11-02", today = true)
        val minute = mutableStateOf(719)
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalCanvasFills provides true) {
                    CalendarGridCanvas(
                        grid = RoomCalendarGrid(view = RoomCalendarView.ROOM_CALENDAR_VIEW_DAY, days = listOf(day), now_minute = minute.value),
                        onTap = {},
                        onCanvas = {},
                        modifier = Modifier.height(300.dp),
                    )
                }
            }
        }
        fun bounds(tag: String) = rule.onNodeWithTag(tag).assertIsDisplayed().fetchSemanticsNode().boundsInRoot
        val noon = "calendar-slot-${day.day}-12"
        val ruleY = bounds(noon).top
        assertTrue(bounds("calendar-now-line").center.y < ruleY)
        rule.runOnIdle { minute.value = 720 }
        assertEquals(ruleY, bounds(noon).top, 0f)
        assertEquals(ruleY, bounds("calendar-now-line").center.y, 0.51f)
    }

    @Test
    fun foldedDayKeepsOverlappingEventsTappableInBothDirectionsAndExpandsOnRequest() {
        val allDay = List(45) { RoomCalendarItem(title = "Item $it", selector_id = "all/$it", all_day = true) }
        val day = RoomCalendarDay(
            day = "2026-11-02",
            more_label = "+43",
            items = allDay + listOf(
                RoomCalendarItem(title = "First", selector_id = "first", start_minute = 480, end_minute = 540),
                RoomCalendarItem(title = "Second", selector_id = "second", start_minute = 510, end_minute = 570),
                RoomCalendarItem(title = "Later", selector_id = "later", start_minute = 600, end_minute = 660),
            ),
        )
        val grid = RoomCalendarGrid(view = RoomCalendarView.ROOM_CALENDAR_VIEW_DAY, days = listOf(day))
        val taps = mutableListOf<String>()
        val direction = mutableStateOf(LayoutDirection.Ltr)
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalLayoutDirection provides direction.value) {
                    CalendarGridCanvas(grid, onTap = { taps.add(it) }, onCanvas = {})
                }
            }
        }
        fun bounds(tag: String) = rule.onNodeWithTag(tag).assertIsDisplayed().fetchSemanticsNode().boundsInRoot

        rule.onNodeWithTag("all/1").assertIsDisplayed()
        rule.onNodeWithTag("all/2").assertDoesNotExist()
        assertTrue(bounds("first").right <= bounds("second").left)
        assertTrue(bounds("later").width > bounds("first").width)
        rule.onNodeWithTag("second").performTouchInput { click() }

        rule.runOnIdle { direction.value = LayoutDirection.Rtl }
        assertTrue(bounds("second").right <= bounds("first").left)
        rule.onNodeWithTag("first").performTouchInput { click() }
        rule.runOnIdle { assertEquals(listOf("second", "first"), taps) }

        rule.onNodeWithTag("calendar-all-day-more").performClick()
        rule.onNodeWithTag("all/2").assertIsDisplayed()
        rule.onNodeWithTag("all/44").assertDoesNotExist()
        val lane = rule.onNodeWithTag("calendar-allday-lane").fetchSemanticsNode().config
        assertTrue(SemanticsActions.OnLongClick in lane)
        assertTrue(SemanticsActions.ScrollBy in lane)
        val list = rule.onNodeWithTag("calendar-allday-list", useUnmergedTree = true)
        list.performTouchInput { swipeUp(durationMillis = 550) }
        assertTrue(list.fetchSemanticsNode().config[SemanticsProperties.VerticalScrollAxisRange].value() > 0f)
        list.performScrollToIndex(44)
        rule.onNodeWithTag("all/44").assertIsDisplayed().performClick()
        rule.onNodeWithTag("first").assertIsDisplayed()
        rule.runOnIdle { assertEquals("all/44", taps.last()) }
    }
}
