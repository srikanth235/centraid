package org.centraid.android.room

import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.LocalIndication
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.positionOnScreen
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import androidx.core.view.drawToBitmap
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomField
import centraid.core.v1.RoomForm
import centraid.core.v1.RoomGlyph
import centraid.core.v1.RoomItemPick
import centraid.core.v1.RoomMoment
import centraid.core.v1.RoomMomentKind
import centraid.core.v1.RoomOption
import centraid.core.v1.RoomToggle
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.PressHighlight
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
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
class RoomFormPressTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val changes = mutableListOf<RoomChange>()
    private val taps = mutableListOf<String>()
    private lateinit var view: View

    private fun show(form: RoomForm) {
        rule.setContent {
            view = LocalView.current
            CentraidTheme(dark = false) {
                CompositionLocalProvider(LocalIndication provides PressHighlight(Color.Magenta)) {
                    RoomFormBlock(form, taps::add, changes::add)
                }
            }
        }
    }

    private fun checkPress(id: String) {
        val row = rule.onNodeWithTag(id)
        val bounds = row.fetchSemanticsNode().boundsInRoot
        val card = rule.onNodeWithTag("block-form").fetchSemanticsNode().boundsInRoot
        assertEquals(card.left, bounds.left, 1f)
        assertEquals(card.right, bounds.right, 1f)
        row.performTouchInput { down(Offset(3.dp.toPx(), centerY)) }
        val held = rule.runOnIdle { view.drawToBitmap() }
        for (x in card.left.toInt() + 1 until card.right.toInt() - 1) {
            assertEquals("pressed pixel at x=$x", Color.Magenta.toArgb(), held.getPixel(x, bounds.center.y.toInt()))
        }
        row.performTouchInput { cancel() }
        assertTrue(changes.isEmpty() && taps.isEmpty())
    }

    private fun checkMenu(icon: Boolean) {
        val choice = RoomChoice(
            selector_id = "field/calendar/choice",
            label = "Calendar",
            style = RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU,
            options = listOf(RoomOption(id = "home", label = "Home", selected = true), RoomOption(id = "work", label = "Work")),
        )
        val glyph = if (icon) RoomGlyph(icon = "CalendarBlank", hue_key = "app.calendar") else null
        show(RoomForm(fields = listOf(RoomField(selector_id = "field/calendar", choice = choice, icon = glyph)), stacked = icon))
        checkPress(choice.selector_id)
        val row = rule.onNodeWithTag(choice.selector_id)
        row.performTouchInput { click(Offset(if (icon) 28.dp.toPx() else 2.dp.toPx(), centerY)) }
        val option = rule.onNodeWithTag("field/calendar/choice-work")
        val trigger = row.fetchSemanticsNode().layoutInfo.coordinates
        val menu = option.fetchSemanticsNode().layoutInfo.coordinates
        rule.runOnIdle {
            val inset = with(rule.density) { ((if (icon) 12.dp else KitGeometry.CARD_INSET) + 16.dp).toPx() }
            assertEquals(trigger.positionOnScreen().x + trigger.size.width - inset, menu.positionOnScreen().x + menu.size.width, 2f)
        }
        option.performClick()
        assertEquals(choice.selector_id, changes.single().selector_id)
        assertEquals("work", changes.single().option)
    }

    @Test fun flatMenuCoversTheCardAndKeepsItsArrowAnchor() = checkMenu(false)

    @Test fun stackedMenuIncludesTheGlyphAndKeepsItsArrowAnchor() = checkMenu(true)

    @Test
    fun aPressInTheDateOrTimeHitPaddingHighlightsOnlyTheRoundedValue() {
        val moment = RoomMoment(
            kind = RoomMomentKind.ROOM_MOMENT_KIND_DAY_TIME,
            value_ = "2026-12-29T09:15",
            day_label = "Today",
            time_label = "9:15 AM",
        )
        show(RoomForm(fields = listOf(RoomField(selector_id = "when", label = "Date", moment = moment))))
        val minimum = with(rule.density) { 48.dp.toPx() }
        val idle = rule.runOnIdle { view.drawToBitmap() }
        for (id in listOf("when-day", "when-time")) {
            val key = rule.onNodeWithTag(id).assertHasClickAction()
            val bounds = key.fetchSemanticsNode().boundsInRoot
            assertTrue(id, bounds.width >= minimum && bounds.height >= minimum)
            key.performTouchInput { down(Offset(centerX, 1.dp.toPx())) }
            val held = rule.runOnIdle { view.drawToBitmap() }
            val x = bounds.center.x.toInt()
            val y = bounds.center.y.toInt()
            val left = bounds.left.toInt()
            val top = bounds.top.toInt()
            val bottom = bounds.bottom.toInt()
            val highlight = Color.Magenta.toArgb()
            assertEquals(id, highlight, held.getPixel(x, y))
            assertEquals(id, highlight, held.getPixel(left + 2, y))
            val faceTop = (top..y).first { held.getPixel(x, it) == highlight }
            assertTrue(id, faceTop > top + 1)
            assertEquals(id, idle.getPixel(left + 2, faceTop + 2), held.getPixel(left + 2, faceTop + 2))
            for (edge in listOf(top + 1, bottom - 2)) {
                assertEquals(id, idle.getPixel(x, edge), held.getPixel(x, edge))
            }
            key.performTouchInput { cancel() }
            held.recycle()
        }
        idle.recycle()
        assertTrue(changes.isEmpty() && taps.isEmpty())
    }

    @Test
    fun singlePickAndDisclosureCoverTheInsetsWhileClearAndSwitchStayIndependent() {
        val pick = RoomField(selector_id = "field/pick", label = "Person", item = RoomItemPick(display = "Jasper"))
        val clear = pick.copy(selector_id = "field/other", item = RoomItemPick(display = "Ruby", clear_selector_id = "clear"))
        val more = RoomField(selector_id = "field/more", label = "More", toggle = RoomToggle(disclosure = true))
        val toggle = RoomField(selector_id = "field/flag", label = "Enable", toggle = RoomToggle())
        show(RoomForm(fields = listOf(pick, clear, more, toggle)))
        checkPress(pick.selector_id)
        checkPress(more.selector_id)
        rule.onNodeWithTag(pick.selector_id).assertHasClickAction().performTouchInput { click(Offset(2.dp.toPx(), centerY)) }
        rule.onNodeWithTag("clear").performClick()
        assertEquals(listOf("field/pick", "clear"), taps)
        rule.onNodeWithTag(more.selector_id).performTouchInput { click(Offset(right - 2.dp.toPx(), centerY)) }
        rule.onNodeWithTag("field/flag-switch").performClick()
        assertEquals(listOf("field/more", "field/flag"), changes.map { it.selector_id })
    }

    @Test
    fun aValueAtTheEndSharesTheLabelsLineAndDropsUnderItWhenItDoesNotFit() {
        val alerts = RoomField(
            selector_id = "field/alerts",
            label = "Alerts",
            item = RoomItemPick(display = "1 day before", value_at_end = true),
        )
        val long = alerts.copy(
            selector_id = "field/long",
            hint = "This alert time has passed.",
            item = RoomItemPick(display = "At 09:00, 2 weeks before and 9 more alerts after it", value_at_end = true),
        )
        show(RoomForm(fields = listOf(alerts, long)))
        checkPress(alerts.selector_id)
        fun bounds(text: String) = rule.onNodeWithText(text, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val label = rule.onAllNodesWithText("Alerts", useUnmergedTree = true).fetchSemanticsNodes().map { it.boundsInRoot }
        val value = bounds(alerts.item!!.display)
        assertEquals(label[0].center.y, value.center.y, 2f)
        assertTrue(value.left > view.width / 2f)
        assertTrue(bounds(long.item!!.display).top >= label[1].bottom - 1f)
        assertTrue(bounds(long.hint).top >= bounds(long.item!!.display).bottom)
        rule.onNodeWithTag(alerts.selector_id).performClick()
        rule.onNodeWithTag(long.selector_id).performClick()
        assertEquals(listOf("field/alerts", "field/long"), taps)
    }
}
