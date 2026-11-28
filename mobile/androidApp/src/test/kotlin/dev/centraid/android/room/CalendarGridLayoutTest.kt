package dev.centraid.android.room

import centraid.core.v1.RoomCalendarDay
import centraid.core.v1.RoomCalendarItem
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class CalendarGridLayoutTest {
    @Test
    fun november2026PadsBeforeSundayAndAfterMondayWithoutInventingDates() {
        val days = (1..30).map { day ->
            val date = "2026-11-${day.toString().padStart(2, '0')}"
            RoomCalendarDay(day = date, label = "weekday $day Nov", in_scope = true)
        }

        val weeks = calendarWeeks(days)

        assertEquals(6, weeks.size)
        assertNull(weeks.first().first())
        assertNull(weeks.first()[5])
        assertEquals("2026-11-01", weeks.first()[6]?.day)
        assertEquals("2026-11-30", weeks[5][0]?.day)
        assertNull(weeks[5][1])
        assertEquals(30, weeks.flatten().filterNotNull().size)
        assertEquals("weekday" to "1", splitDayHeader(days.first()))
    }

    @Test
    fun monthLabelsFollowActualDatesInsteadOfRustMonthText() {
        val days = listOf(
            RoomCalendarDay(day = "2026-11-01", label = "Sun 1 Nov", in_scope = true),
            RoomCalendarDay(day = "2026-11-02", label = "Mon 2 Nov", in_scope = true),
            RoomCalendarDay(day = "2026-11-03", label = "Tue 3 Nov", in_scope = true),
            RoomCalendarDay(day = "2026-11-04", label = "Wed 4 Nov", in_scope = true),
            RoomCalendarDay(day = "2026-11-05", label = "Thu 5 Nov", in_scope = true),
            RoomCalendarDay(day = "2026-11-06", label = "Fri 6 Nov", in_scope = true),
            RoomCalendarDay(day = "2026-11-07", label = "Sat 7 Nov", in_scope = true),
        )

        assertEquals(listOf("Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"), calendarWeekdayLabels(days))
        assertEquals("Sun", splitDayHeader(days.first()).first)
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
}
