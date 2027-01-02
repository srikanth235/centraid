package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCalendarBar
import centraid.core.v1.RoomCalendarDay
import centraid.core.v1.RoomCalendarGrid
import centraid.core.v1.RoomCalendarItem
import centraid.core.v1.RoomCalendarView
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomOption
import centraid.core.v1.RoomCanvasEvent
import org.centraid.android.theme.CentraidTheme
import java.time.LocalDate
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class CalendarYearMonthTargetTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun weekSlotNamesTheDateAndHourAndCreatesAtThatExactTime() {
        val day = RoomCalendarDay(day = "2026-11-02", label = "Monday November 2", in_scope = true)
        val emitted = mutableListOf<RoomCanvasEvent>()
        rule.setContent {
            CentraidTheme(dark = false) {
                CalendarGridCanvas(
                    grid = RoomCalendarGrid(view = RoomCalendarView.ROOM_CALENDAR_VIEW_WEEK, days = listOf(day)),
                    onTap = {},
                    onCanvas = emitted::add,
                )
            }
        }
        val slot = rule.onNodeWithTag("calendar-slot-2026-11-02-10")
        val semantics = slot.fetchSemanticsNode().config
        val description = semantics[SemanticsProperties.ContentDescription].single()
        assertTrue(description.contains(day.label) && description.contains("10"))
        assertFalse(SemanticsActions.OnClick in semantics)
        assertTrue(semantics[SemanticsActions.OnLongClick].label.orEmpty().contains(day.label))
        slot.performSemanticsAction(SemanticsActions.OnLongClick)
        val created = requireNotNull(emitted.single().calendar_create)
        assertEquals(day.day, created.day)
        assertEquals(600, created.minute)
    }

    @Test
    fun dayHourOnlyCreatesOnHold() {
        val day = RoomCalendarDay(day = "2026-11-02", label = "Monday November 2", in_scope = true)
        val emitted = mutableListOf<RoomCanvasEvent>()
        rule.setContent {
            CentraidTheme(dark = false) {
                CalendarGridCanvas(
                    grid = RoomCalendarGrid(view = RoomCalendarView.ROOM_CALENDAR_VIEW_DAY, days = listOf(day)),
                    onTap = {},
                    onCanvas = emitted::add,
                )
            }
        }
        val slot = rule.onNodeWithTag("calendar-slot-2026-11-02-10")
        assertFalse(SemanticsActions.OnClick in slot.fetchSemanticsNode().config)
        slot.performSemanticsAction(SemanticsActions.OnLongClick)
        val created = requireNotNull(emitted.single().calendar_create)
        assertEquals(day.day, created.day)
        assertEquals(600, created.minute)
        assertFalse(created.all_day)
    }

    @Test
    fun monthHoldLetsRustSuggestTheTime() {
        val day = RoomCalendarDay(day = "2026-11-02", label = "Monday November 2", in_scope = true)
        val emitted = mutableListOf<RoomCanvasEvent>()
        rule.setContent {
            CentraidTheme(dark = false) {
                CalendarGridCanvas(
                    grid = RoomCalendarGrid(view = RoomCalendarView.ROOM_CALENDAR_VIEW_MONTH, days = listOf(day)),
                    onTap = {},
                    onCanvas = emitted::add,
                )
            }
        }
        rule.onNodeWithTag("calendar-day-2026-11-02").performSemanticsAction(SemanticsActions.OnLongClick)
        val created = requireNotNull(emitted.single().calendar_create)
        assertEquals(day.day, created.day)
        assertEquals(0, created.minute)
        assertFalse(created.all_day)
    }

    @Test
    fun everyEmptyHourOfTheDayCanBeHeldInDayThreeDaysAndWeek() {
        val day = RoomCalendarDay(day = "2026-11-02", label = "Monday November 2", in_scope = true)
        val view = mutableStateOf(RoomCalendarView.ROOM_CALENDAR_VIEW_DAY)
        val emitted = mutableListOf<RoomCanvasEvent>()
        rule.setContent {
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalCanvasFills provides true) {
                    CalendarGridCanvas(
                        grid = RoomCalendarGrid(view = view.value, days = listOf(day), now_minute = 1440),
                        onTap = {},
                        onCanvas = emitted::add,
                    )
                }
            }
        }
        for (shown in listOf(
            RoomCalendarView.ROOM_CALENDAR_VIEW_DAY,
            RoomCalendarView.ROOM_CALENDAR_VIEW_THREE_DAYS,
            RoomCalendarView.ROOM_CALENDAR_VIEW_WEEK,
        )) {
            rule.runOnIdle { view.value = shown }
            for (hour in listOf(22, 5)) {
                rule.onNodeWithTag("calendar-slot-${day.day}-$hour").performScrollTo().performTouchInput { longClick() }
                assertEquals("$shown", hour * 60, emitted.removeAt(0).calendar_create?.minute)
            }
        }
    }

    @Test
    fun aLongAllDayTitleEndsInAnEllipsisAndTheGridOfManyDaysHasNoDots() {
        val title = "Expense the October train pass"
        val days = (2..4).map { RoomCalendarDay(day = "2026-11-0$it", dot_hue_keys = listOf("red")) }
        val item = RoomCalendarItem(title = title, selector_id = "pass", all_day = true)
        val view = mutableStateOf(RoomCalendarView.ROOM_CALENDAR_VIEW_THREE_DAYS)
        rule.setContent {
            CentraidTheme(dark = false) {
                CalendarGridCanvas(
                    grid = RoomCalendarGrid(view = view.value, days = days, bars = listOf(RoomCalendarBar(item = item, span = 1))),
                    onTap = {},
                    onCanvas = {},
                )
            }
        }
        for (shown in listOf(RoomCalendarView.ROOM_CALENDAR_VIEW_THREE_DAYS, RoomCalendarView.ROOM_CALENDAR_VIEW_WEEK)) {
            rule.runOnIdle { view.value = shown }
            val lines = mutableListOf<TextLayoutResult>()
            rule.onNodeWithText(title, useUnmergedTree = true).performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(lines) }
            assertEquals("$shown", 1, lines.single().lineCount)
            assertTrue("$shown", lines.single().isLineEllipsized(0))
            rule.onNodeWithTag("calendar-dots-2026-11-02", useUnmergedTree = true).assertDoesNotExist()
        }
    }

    @Test
    fun anAllDayBarRunsOverItsDaysAndTheOverflowIsUnderItsDay() {
        val days = (2..4).map {
            RoomCalendarDay(day = "2026-11-0$it", label = "Monday November $it", more_label = if (it == 3) "+1" else "")
        }
        fun bar(id: String, column: Int, span: Int, row: Int) = RoomCalendarBar(
            item = RoomCalendarItem(title = id, selector_id = id, all_day = true),
            column = column,
            span = span,
            row = row,
        )
        val tapped = mutableListOf<String>()
        rule.setContent {
            CentraidTheme(dark = false) {
                CalendarGridCanvas(
                    grid = RoomCalendarGrid(
                        view = RoomCalendarView.ROOM_CALENDAR_VIEW_THREE_DAYS,
                        days = days,
                        bars = listOf(bar("birthday", 0, 1, 0), bar("visit", 1, 2, 0), bar("fair", 1, 1, 1)),
                    ),
                    onTap = tapped::add,
                    onCanvas = {},
                )
            }
        }
        val birthday = rule.onNodeWithTag("birthday").fetchSemanticsNode().boundsInRoot
        val visit = rule.onNodeWithTag("visit").fetchSemanticsNode().boundsInRoot
        val fair = rule.onNodeWithTag("fair").fetchSemanticsNode().boundsInRoot
        assertTrue(visit.width > birthday.width * 1.9f)
        assertEquals(visit.left, fair.left, 1f)
        assertTrue(fair.top >= visit.bottom)
        rule.onNodeWithTag("visit").performClick()
        assertEquals(listOf("visit"), tapped)
        rule.onNodeWithText("+1", useUnmergedTree = true).assertIsDisplayed()
    }

    @Test
    fun monthCardIsOneAccessibleTargetThatOpensItsFirstRealDay() {
        val days = yearDays()
        val emitted = mutableListOf<RoomCanvasEvent>()
        rule.setContent {
            CentraidTheme(dark = false) {
                CalendarGridCanvas(
                    grid = RoomCalendarGrid(
                        view = RoomCalendarView.ROOM_CALENDAR_VIEW_YEAR,
                        create_selector_id = "cal/grid",
                        days = days,
                    ),
                    onTap = {},
                    onCanvas = emitted::add,
                )
            }
        }

        val month = rule.onNodeWithTag("calendar-month-2026-11-01")
        month.assertHasClickAction().assertContentDescriptionEquals("November 2026")
        assertEquals(0, rule.onAllNodesWithTag("calendar-day-2026-11-02").fetchSemanticsNodes().size)
        month.performClick()

        assertEquals("cal/grid", emitted.single().selector_id)
        assertEquals("2026-11-01", emitted.single().calendar_day?.day)
    }

    @Test
    fun narrowYearUsesTwoCardsPerRowSoTwoDigitDatesFit() {
        val days = yearDays()
        rule.setContent {
            CentraidTheme(dark = false) {
                Column(Modifier.width(320.dp).verticalScroll(rememberScrollState())) {
                    CalendarGridCanvas(
                        grid = RoomCalendarGrid(view = RoomCalendarView.ROOM_CALENDAR_VIEW_YEAR, days = days),
                        onTap = {},
                        onCanvas = {},
                    )
                }
            }
        }
        fun monthTop(month: String) = rule.onNodeWithTag("calendar-month-2026-$month-01")
            .fetchSemanticsNode().boundsInRoot.top
        assertEquals(monthTop("01"), monthTop("02"))
        assertTrue(monthTop("03") > monthTop("01"))
    }

    @Test
    fun largestTextShowsFullMonthHeadingsInSingleColumnCards() {
        val days = yearDays()
        rule.setContent {
            CompositionLocalProvider(LocalDensity provides Density(rule.density.density, 2f)) {
                CentraidTheme(dark = false) {
                    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
                        CalendarGridCanvas(
                            grid = RoomCalendarGrid(view = RoomCalendarView.ROOM_CALENDAR_VIEW_YEAR, days = days),
                            onTap = {},
                            onCanvas = {},
                        )
                    }
                }
            }
        }

        rule.onNodeWithTag("calendar-month-2026-11-01")
            .performScrollTo()
            .assertIsDisplayed()
            .assertHasClickAction()
            .assertContentDescriptionEquals("November 2026")
        for (month in 1..12) {
            val first = LocalDate.of(2026, month, 1).toString()
            rule.onNodeWithTag("calendar-month-$first").assertHasClickAction()
        }
    }

    @Test
    fun largestTextStacksCalendarViewChoicesWithoutTruncatingMonth() {
        val changes = mutableListOf<RoomChange>()
        rule.setContent {
            CompositionLocalProvider(LocalDensity provides Density(rule.density.density, 2f)) {
                CentraidTheme(dark = false) {
                    RoomChoiceBlock(
                        choice = RoomChoice(
                            selector_id = "calendar/view",
                            style = RoomChoiceStyle.ROOM_CHOICE_STYLE_SEGMENTED,
                            options = listOf(
                                RoomOption(id = "day", label = "Day"),
                                RoomOption(id = "week", label = "Week"),
                                RoomOption(id = "month", label = "Month", selected = true),
                                RoomOption(id = "list", label = "List"),
                            ),
                        ),
                        onChange = changes::add,
                    )
                }
            }
        }

        val optionIds = listOf("day", "week", "month", "list")
        val bounds = optionIds.map { id ->
            val node = rule.onNodeWithTag("kit-segment-$id")
                .assertIsDisplayed()
                .assertHasClickAction()
            node.fetchSemanticsNode().boundsInRoot
        }
        val rootWidth = rule.onRoot().fetchSemanticsNode().boundsInRoot.width
        bounds.forEach { target ->
            assertTrue("segment should use the full row width", target.width >= rootWidth * 0.8f)
            assertTrue("segment should meet the 44dp target minimum", target.height / rule.density.density >= 44f)
        }
        assertTrue(
            "segments should stack as separate rows",
            bounds.zipWithNext().all { (first, next) -> next.top > first.top },
        )

        rule.onNodeWithTag("kit-segment-month")
            .assertContentDescriptionEquals("Month")
            .performClick()
        rule.onNodeWithTag("kit-segment-day").performClick()
        rule.onNodeWithTag("kit-segment-week").performClick()
        rule.onNodeWithTag("kit-segment-list").performClick()

        assertEquals(listOf("month", "day", "week", "list"), changes.map { it.option })
        assertEquals(listOf(1L, 2L, 3L, 4L), changes.map { it.seq })
        assertEquals(listOf("calendar/view"), changes.map { it.selector_id }.distinct())
    }

    private fun yearDays() = (1..12).flatMap { month ->
        val first = LocalDate.of(2026, month, 1)
        (1..first.lengthOfMonth()).map { number ->
            val date = first.withDayOfMonth(number)
            RoomCalendarDay(
                day = date.toString(),
                label = "${date.dayOfWeek.name.take(3)} $number ${date.month.name.take(3)}",
                month_label = if (number == 1) "${date.month.name.lowercase().replaceFirstChar { it.uppercase() }} 2026" else "",
                in_scope = true,
            )
        }
    }
}
