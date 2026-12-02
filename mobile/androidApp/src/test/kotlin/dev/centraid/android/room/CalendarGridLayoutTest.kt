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
}
