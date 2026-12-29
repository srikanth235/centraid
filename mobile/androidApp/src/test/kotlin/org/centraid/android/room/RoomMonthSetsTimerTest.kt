package org.centraid.android.room

import android.graphics.Bitmap
import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import androidx.core.view.drawToBitmap
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomDayMark
import centraid.core.v1.RoomField
import centraid.core.v1.RoomKey
import centraid.core.v1.RoomMonth
import centraid.core.v1.RoomMonthDay
import centraid.core.v1.RoomSetRow
import centraid.core.v1.RoomSets
import centraid.core.v1.RoomText
import centraid.core.v1.RoomTextKind
import centraid.core.v1.RoomTimer
import org.centraid.android.kit.Surface
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

private data class Look(val dark: Boolean = false, val scale: Float = 1f, val rtl: Boolean = false)

private val LOOKS = listOf(Look(), Look(dark = true), Look(scale = 2f), Look(rtl = true))

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w411dp-h891dp-xhdpi", sdk = [34])
class RoomMonthSetsTimerTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val taps = mutableListOf<String>()
    private var look by mutableStateOf(Look())
    private lateinit var view: View

    private fun show(content: @Composable () -> Unit) = rule.setContent {
        view = LocalView.current
        val density = LocalDensity.current.density
        CompositionLocalProvider(
            LocalDensity provides Density(density, look.scale),
            LocalLayoutDirection provides if (look.rtl) LayoutDirection.Rtl else LayoutDirection.Ltr,
        ) {
            CentraidTheme(dark = look.dark) { Column(Modifier.fillMaxSize().background(Surface.page)) { content() } }
        }
    }

    private fun each(check: (Look) -> Unit) = LOOKS.forEach {
        look = it
        rule.waitForIdle()
        check(it)
    }

    private fun bounds(tag: String): Rect = rule.onNodeWithTag(tag).fetchSemanticsNode().boundsInRoot

    private fun drawn(): Bitmap = rule.runOnIdle { view.drawToBitmap() }

    private fun Bitmap.near(tag: String, dx: Float, dy: Float): Int {
        val at = bounds(tag).center
        return getPixel((at.x + dx).toInt(), (at.y + dy).toInt())
    }

    private val marks = mapOf(
        3 to RoomDayMark.ROOM_DAY_MARK_FILLED,
        27 to RoomDayMark.ROOM_DAY_MARK_DASHED,
    )

    private val month = RoomMonth(
        title = "November 2026",
        earlier = RoomAction(selector_id = "month/earlier", label = "October 2026", icon = "ChevronLeft"),
        later = RoomAction(selector_id = "month/later", label = "December 2026", icon = "ChevronRight"),
        weekdays = listOf("M", "T", "W", "T", "F", "S", "S"),
        lead = 6,
        days = (1..30).map { day ->
            RoomMonthDay(
                selector_id = "day/$day",
                label = "$day",
                a11y_label = "$day November",
                mark = marks[day] ?: RoomDayMark.ROOM_DAY_MARK_UNSPECIFIED,
                today = day == 26,
            )
        },
    )

    @Test
    fun aMonthOpensItsDaysMirrorsAndMarksThemByShape() {
        show { RoomMonthBlock(month, taps::add) }
        each { now ->
            val first = bounds("day/1")
            val second = bounds("day/2")
            assertTrue("the second starts the next week, $now", second.top >= first.bottom)
            assertEquals("the week starts at the reading edge, $now", now.rtl, second.left > first.left)
            assertEquals("back stands before forward, $now", now.rtl, bounds("month/earlier").left > bounds("month/later").left)
            val picture = drawn()
            val edge = 12f * 2
            val plain = picture.near("day/10", edge, edge)
            assertNotEquals("a filled day is filled, $now", plain, picture.near("day/3", edge, edge))
            assertEquals("a dashed day is an outline, $now", plain, picture.near("day/27", 0f, edge))
            assertNotEquals("today stands out, $now", plain, picture.near("day/26", 0f, edge))
        }
        rule.onNodeWithTag("day/27").assertContentDescriptionEquals("27 November").assertHasClickAction().performClick()
        rule.onNodeWithTag("month/earlier").assertContentDescriptionEquals("October 2026").performClick()
        assertEquals(listOf("day/27", "month/earlier"), taps)
    }

    private fun box(id: String, said: String, value: String) = RoomField(
        selector_id = id,
        label = said,
        text = RoomText(value_ = value, kind = RoomTextKind.ROOM_TEXT_KIND_NUMBER),
    )

    private fun sets(ticked: Boolean) = RoomSets(
        columns = listOf("Set", "Last", "kg", "Reps", "Done"),
        rows = (1..2).map { set ->
            RoomSetRow(
                label = "$set",
                last = "102.5 × 12",
                last_a11y = "Last time, 102.5 kilograms, 12 times",
                boxes = listOf(
                    box("kg/$set", "Set $set, weight in kilograms", "102.25"),
                    box("reps/$set", "Set $set, repeats", "12"),
                ),
                tick_selector_id = "tick/$set",
                ticked = ticked && set == 1,
                tick_a11y = "Set $set done",
            )
        },
    )

    @Test
    fun aSetKeepsItsNumbersWholeAndATickKeepsTheKeyboard() {
        var ticked by mutableStateOf(false)
        show {
            RoomSetsBlock(sets(ticked), onTap = { taps.add(it); ticked = !ticked }, onChange = {})
        }
        each { now ->
            val weight = bounds("kg/1-input")
            val times = bounds("reps/1-input")
            val tick = bounds("tick/1")
            if (now.scale > 1.3f) {
                assertTrue("the boxes take a line of their own, $now", weight.top >= tick.bottom)
            } else {
                assertEquals("one line, $now", tick.center.y, weight.center.y, 2f)
            }
            assertEquals("the reading order mirrors, $now", now.rtl, weight.left > times.left)
            assertTrue("the next set is below, $now", bounds("kg/2-input").top >= weight.bottom)
            rule.onNodeWithTag("kg/1-input").assertContentDescriptionEquals("Set 1, weight in kilograms")
            rule.onNodeWithTag("reps/2-input").assertContentDescriptionEquals("Set 2, repeats")
        }
        look = Look()
        rule.onAllNodesWithContentDescription("Last time, 102.5 kilograms, 12 times").assertCountEquals(2)
        rule.onNodeWithTag("kg/1-input").performClick().assertIsFocused()
        val before = bounds("tick/1")
        rule.onNodeWithTag("tick/1").assertContentDescriptionEquals("Set 1 done").assertIsOff().performClick()
        rule.onNodeWithTag("tick/1").assertIsOn()
        rule.onNodeWithTag("kg/1-input").assertIsFocused()
        assertEquals("the page stays where it is", before, bounds("tick/1"))
        assertEquals(listOf("tick/1"), taps)
    }

    private val timer = RoomTimer(
        label = "Rest",
        ends_at_ms = 90_000,
        total_seconds = 120,
        keys = listOf("less" to "15 seconds less", "more" to "15 seconds more", "skip" to "Skip the rest").map { (id, said) ->
            RoomKey(selector_id = id, label = if (id == "skip") "Skip" else "15", a11y_label = said)
        },
        left_a11y = "Rest, {time} left",
        ended_selector_id = "ended",
    )

    @Test
    fun aRestIsCountedFromItsEndAndEndsOnce() {
        var clock by mutableLongStateOf(20_500)
        show { RoomTimerCard(timer, taps::add, now = { clock }) }
        each { now ->
            rule.onNodeWithTag("room-timer-left").assertContentDescriptionEquals("Rest, 1 minute, 10 seconds left")
            val bar = bounds("room-timer")
            listOf("less", "more", "skip").forEach { key ->
                rule.onNodeWithTag(key).assertHasClickAction()
                val at = bounds(key)
                assertTrue("$key fits, $now", at.left >= bar.left && at.right <= bar.right && at.bottom <= bar.bottom)
            }
            assertEquals("the keys mirror, $now", now.rtl, bounds("less").left > bounds("skip").left)
        }
        rule.onNodeWithTag("skip").performClick()
        assertEquals(listOf("skip"), taps)
        clock = 90_000
        rule.mainClock.advanceTimeBy(5_000)
        assertEquals(listOf("skip", "ended"), taps)
        rule.onNodeWithTag("room-timer-left").assertContentDescriptionEquals("Rest, 0 seconds left")
    }

    @Test
    fun theTimeLeftRoundsUpAndNeverGoesBelowNothing() {
        assertEquals(1, secondsLeft(10_000, 9_999))
        assertEquals(1, secondsLeft(10_000, 9_000))
        assertEquals(0, secondsLeft(10_000, 10_000))
        assertEquals(0, secondsLeft(10_000, 60_000))
        assertEquals("1:05", timeLeft(65))
    }
}
