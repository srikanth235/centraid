package org.centraid.android.room

import centraid.core.v1.RoomCalendarDay
import centraid.core.v1.RoomCalendarItem
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.assertNull
import org.junit.Test

class CalendarGridLayoutTest {
    @Test
    fun aWeekTitleIsCutBetweenWords() {
        assertEquals(listOf("Coffee with Leo", "Coffee with", "Coffee"), calendarTitleCuts("Coffee with  Leo"))
        assertEquals(listOf("Dentist"), calendarTitleCuts("Dentist"))
        assertEquals(emptyList<String>(), calendarTitleCuts(""))
    }

    @Test
    fun overlappingEventsReuseLanesAndUnrelatedEventsRegainFullWidth() {
        val layout = layoutTimedItems(
            listOf(
                RoomCalendarItem(selector_id = "d", start_minute = 720, end_minute = 780),
                RoomCalendarItem(selector_id = "b", start_minute = 570, end_minute = 660),
                RoomCalendarItem(selector_id = "c", start_minute = 600, end_minute = 660),
                RoomCalendarItem(selector_id = "a", start_minute = 540, end_minute = 600),
            ),
        )
        assertEquals(listOf("a", "b", "c", "d"), layout.map { it.item.selector_id })
        assertEquals(listOf(0, 1, 0, 0), layout.map { it.lane })
        assertEquals(listOf(2, 2, 2, 1), layout.map { it.laneCount })
    }

    @Test
    fun minimumDrawnHeightKeepsShortEventsFromCoveringTheirNeighbours() {
        val items = listOf(
            RoomCalendarItem(start_minute = 900, end_minute = 930),
            RoomCalendarItem(start_minute = 930, end_minute = 990),
        )
        assertEquals(listOf(1, 1), layoutTimedItems(items, minimumMinutes = 30).map { it.laneCount })
        assertEquals(listOf(2, 2), layoutTimedItems(items, minimumMinutes = 44).map { it.laneCount })
    }

    @Test
    fun november2026PadsBeforeSundayAndAfterMondayWithoutInventingDates() {
        val days = (1..30).map { day ->
            val date = "2026-11-${day.toString().padStart(2, '0')}"
            RoomCalendarDay(day = date, label = "weekday $day Nov", in_scope = true)
        }

        val weeks = calendarWeeks(days, firstWeekday = 1)

        assertEquals(6, weeks.size)
        assertNull(weeks.first().first())
        assertNull(weeks.first()[5])
        assertEquals("2026-11-01", weeks.first()[6]?.day)
        assertEquals("2026-11-30", weeks[5][0]?.day)
        assertNull(weeks[5][1])
        assertEquals(30, weeks.flatten().filterNotNull().size)
    }

    @Test
    fun aSundayFirstGridPadsFromSunday() {
        val days = (1..30).map { day ->
            RoomCalendarDay(day = "2026-11-${day.toString().padStart(2, '0')}", in_scope = true)
        }

        val weeks = calendarWeeks(days, firstWeekday = 7)

        assertEquals(5, weeks.size)
        assertEquals("2026-11-01", weeks.first().first()?.day)
        assertEquals("2026-11-29", weeks[4][0]?.day)
        assertEquals("2026-11-30", weeks[4][1]?.day)
    }

    @Test
    fun weekendLettersFollowTheDaysWhateverDayTheWeekStartsOn() {
        val days = (1..30).map { day ->
            val date = java.time.LocalDate.of(2026, 11, day)
            RoomCalendarDay(day = date.toString(), in_scope = true, weekend = date.dayOfWeek.value >= 6)
        }

        assertEquals(setOf(5, 6), weekendColumns(calendarWeeks(days, firstWeekday = 1)))
        assertEquals(setOf(0, 6), weekendColumns(calendarWeeks(days, firstWeekday = 7)))
    }

    @Test
    fun hourMarksReadLikeApplesCalendar() {
        val twelve = calendarHourMarks(twentyFourHour = false, am = "AM", pm = "PM", noon = "Noon")
        assertEquals(CalendarHourMark("12", "AM"), twelve[0])
        assertEquals(CalendarHourMark("5", "AM"), twelve[5])
        assertEquals(CalendarHourMark("Noon", ""), twelve[12])
        assertEquals(CalendarHourMark("5", "PM"), twelve[17])
        val twentyFour = calendarHourMarks(twentyFourHour = true, am = "AM", pm = "PM", noon = "Noon")
        assertEquals(CalendarHourMark("05:00", ""), twentyFour[5])
        assertEquals(CalendarHourMark("12:00", ""), twentyFour[12])
    }

    @Test
    fun dayHeadersUseRustsFinishedInitialAndNumber() {
        val day = RoomCalendarDay(day = "2026-11-29", label = "Sun 29 Nov", number_label = "29", weekday_initial = "S")

        assertEquals("S" to "29", splitDayHeader(day))
    }

    @Test
    fun calendarCellDescriptionKeepsEventNames() {
        val day = RoomCalendarDay(
            day = "2026-11-02",
            label = "Mon 2 Nov",
            a11y_label = "Mon 2 Nov, Dentist appointment, 3 more",
            items = listOf(RoomCalendarItem(a11y_label = "Dentist appointment")),
            more_count = 0,
        )

        assertEquals("Mon 2 Nov, Dentist appointment, 3 more", calendarDayDescription(day))
    }

    @Test
    fun aMonthCellNamesItsEventsUntilTheLargestText() {
        assertTrue(monthCellNamesEvents(largestText = false))
        assertFalse(monthCellNamesEvents(largestText = true))
    }
}
