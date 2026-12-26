package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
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
import androidx.compose.ui.unit.LayoutDirection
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
        assertEquals("1 PM", twelve.marks[13].spoken)
        assertEquals("00:05", twentyFour.time(5))
        assertEquals("13:00", twentyFour.marks[13].spoken)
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
