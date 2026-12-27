package org.centraid.android.room

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomCalendarDay
import centraid.core.v1.RoomCalendarGrid
import centraid.core.v1.RoomCalendarItem
import centraid.core.v1.RoomCalendarView
import centraid.core.v1.RoomCategoryGrid
import centraid.core.v1.RoomCategoryTile
import centraid.core.v1.RoomDocCard
import centraid.core.v1.RoomDocCards
import centraid.core.v1.RoomGlyph
import centraid.core.v1.RoomHealthMetric
import centraid.core.v1.RoomHealthMetrics
import centraid.core.v1.RoomInitials
import centraid.core.v1.RoomMark
import centraid.core.v1.RoomPhotoGrid
import centraid.core.v1.RoomPhotoSection
import centraid.core.v1.RoomPhotoShelf
import centraid.core.v1.RoomPhotoShelves
import centraid.core.v1.RoomPhotoTile
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSwipe
import centraid.core.v1.RoomWidget
import centraid.core.v1.RoomWidgetRow
import centraid.core.v1.RoomWidgetSize
import centraid.core.v1.RoomWidgetState
import centraid.core.v1.RoomWidgets
import org.centraid.android.kit.Surface
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class RoomCardPressTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val taps = mutableListOf<String>()
    private lateinit var view: View
    private lateinit var frame: Bitmap

    private fun inBothThemes(content: @Composable () -> Unit, check: () -> Unit) {
        val dark = mutableStateOf(false)
        rule.setContent {
            view = LocalView.current
            CentraidTheme(dark = dark.value) {
                Column(Modifier.fillMaxSize().background(Surface.page)) { content() }
            }
        }
        frame = rule.runOnIdle { Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888) }
        try {
            for (night in listOf(false, true)) {
                rule.runOnIdle { dark.value = night }
                rule.waitForIdle()
                rule.mainClock.autoAdvance = false
                check()
                rule.mainClock.autoAdvance = true
            }
        } finally {
            rule.mainClock.autoAdvance = true
            frame.recycle()
        }
    }

    private fun sample(bounds: Rect): List<List<Int>> = rule.runOnIdle {
        view.draw(Canvas(frame))
        val left = bounds.left.toInt()
        val right = bounds.right.toInt()
        val middle = bounds.center.y.toInt()
        val columns = listOf(left + 4, left + 44, bounds.center.x.toInt(), right - 4)
        columns.map { x -> (-6..6).map { dy -> frame.getPixel(x, middle + dy) } } +
            listOf(listOf(frame.getPixel(left + 1, bounds.top.toInt() + 1)))
    }

    private fun quickTaps(id: String, tag: String = id, rounded: Boolean = true) {
        val node = rule.onNodeWithTag(tag).assertIsDisplayed()
        val bounds = node.fetchSemanticsNode().boundsInRoot
        val idle = sample(bounds)
        for (leading in listOf(true, false)) {
            node.performTouchInput {
                val edge = 4.dp.toPx()
                click(Offset(if (leading) edge else width - edge, centerY))
            }
            rule.mainClock.advanceTimeByFrame()
            val pressed = sample(bounds)
            val label = "$id from " + if (leading) "start" else "end"
            listOf("leading edge", "mark", "middle", "trailing edge").forEachIndexed { index, region ->
                assertNotEquals("$label, $region", idle[index], pressed[index])
            }
            if (rounded) assertEquals("$label, outside rounded corner", idle.last(), pressed.last())
            rule.mainClock.advanceTimeBy(200)
            assertEquals("$label, release", idle, sample(bounds))
            assertEquals("$label, dispatched action", listOf(id), taps)
            taps.clear()
        }
    }

    @Test
    fun everyHomeWidgetTintsToBothEdgesOnTheFirstFrame() {
        val rows = listOf(
            listOf("calendar", "reminders"), listOf("photos"),
            listOf("money", "health", "people"), listOf("locker", "notes", "docs"),
        )
        val widgets = RoomWidgets(
            rows = rows.map { RoomWidgetRow(widget_keys = it) },
            widgets = rows.flatMap { row ->
                row.map { app ->
                    RoomWidget(
                        widget_key = app, app_key = app, name = app.replaceFirstChar { it.uppercase() },
                        selector_id = "home/$app", state = RoomWidgetState.ROOM_WIDGET_STATE_EMPTY,
                        invite = "Open", size = when (row.size) {
                            1 -> RoomWidgetSize.ROOM_WIDGET_SIZE_LARGE
                            2 -> RoomWidgetSize.ROOM_WIDGET_SIZE_MEDIUM
                            else -> RoomWidgetSize.ROOM_WIDGET_SIZE_SMALL
                        },
                    )
                }
            },
        )
        inBothThemes(
            content = { RoomWidgetsBlock(widgets, taps::add) },
            check = { widgets.widgets.forEach { quickTaps(it.selector_id) } },
        )
    }

    @Test
    fun scrollingRowsIncludeSettingsIconsPeopleInitialsAndSwipeableContent() {
        fun mark(icon: String) = RoomMark(glyph = RoomGlyph(icon = icon, hue_key = "graphite"))
        val trash = RoomSwipe(selector_id = "trash", label = "Move to trash", icon = "Trash")
        val rows = listOf(
            RoomRow(selector_id = "settings/apps", title = "Connected apps", mark = mark("Smartphone"), chevron = true),
            RoomRow(selector_id = "locker/login", title = "Example", mark = mark("Lock"), chevron = true),
            RoomRow(selector_id = "people/contact", title = "Ari Lee", mark = RoomMark(initials = RoomInitials(text = "AL", round = true))),
            RoomRow(selector_id = "notes/entry", title = "Journal", snippet = "Sunday walk", swipe = trash),
            RoomRow(selector_id = "money/tx", title = "Market", trailing = "₹100", swipe = trash),
            RoomRow(selector_id = "reminders/inbox", title = "Inbox", trailing = "2", mark = mark("Inbox")),
        )
        inBothThemes(
            content = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    rows.forEach { row ->
                        GroupedRow(true, true, Modifier.testTag("card/${row.selector_id}")) {
                            RoomRowBlock(row, taps::add, hairline = false)
                        }
                    }
                }
            },
            check = { rows.forEach { quickTaps(it.selector_id, "card/${it.selector_id}") } },
        )
    }

    @Test
    fun documentCardsPhotoShelvesHealthMetricsAndReminderTilesShowQuickTaps() {
        val docs = RoomDocCards(cards = listOf(RoomDocCard(selector_id = "doc", title = "Guide", badge = "PDF")))
        val shelves = RoomPhotoShelves(shelves = listOf(RoomPhotoShelf(selector_id = "album", title = "Weekend")))
        val metrics = RoomHealthMetrics(metrics = listOf(
            RoomHealthMetric(selector_id = "steps", label = "Steps", value_ = "500", wide = true),
            RoomHealthMetric(selector_id = "weight", label = "Weight", value_ = "70", unit = "kg"),
        ))
        val today = RoomCategoryTile(selector_id = "today", label = "Today", count_label = "2", glyph = RoomGlyph(icon = "Calendar"))
        inBothThemes(
            content = {
                RoomDocCardsBlock(docs, taps::add)
                RoomPhotoShelvesBlock(shelves, taps::add)
                RoomHealthMetricsBlock(metrics, taps::add)
                RoomCategoryGridBlock(RoomCategoryGrid(tiles = listOf(today)), taps::add)
            },
            check = {
                quickTaps("doc")
                quickTaps("album", rounded = false)
                quickTaps("steps")
                quickTaps("weight")
                quickTaps("today")
            },
        )
    }

    @Test
    fun aLibraryTileShowsThePressWithoutStartingSelection() {
        val section = RoomPhotoSection(tiles = listOf(RoomPhotoTile(selector_id = "photo")))
        val grid = RoomPhotoGrid(library = true, sections = listOf(section))
        inBothThemes(
            content = { PhotoGridCanvas(grid, taps::add, onChange = {}, onCanvas = {}) },
            check = { quickTaps("photo", rounded = false) },
        )
    }

    @Test
    fun aCalendarEventShowsFeedbackAcrossTheTimeBlock() {
        val event = RoomCalendarItem(title = "Walk", selector_id = "event", start_minute = 480, end_minute = 540)
        val day = RoomCalendarDay(day = "2026-11-02", items = listOf(event))
        val grid = RoomCalendarGrid(view = RoomCalendarView.ROOM_CALENDAR_VIEW_DAY, days = listOf(day))
        inBothThemes(
            content = { CalendarGridCanvas(grid, taps::add, onCanvas = {}) },
            check = { quickTaps("event") },
        )
    }
}
